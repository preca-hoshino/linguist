import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { LayoutGrid, List } from "lucide-react";
import { catalogDetailPath, catalogPath } from "@/features/catalog/navigation";
import type { ModelType } from "@/features/catalog/types";
import { ModelTypeFilterSelect } from "@/features/monitoring/components/model-type-filter-select";
import { LobeIcon } from "@/components/lobe-icon";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { formatInteger } from "../api";
import type { LeaderboardItem, LeaderboardSort } from "../types";
import { RankedModelInfo } from "./ranked-model-info";

interface ModelLeaderboardProps {
  items: LeaderboardItem[];
  sort: LeaderboardSort;
  modelType: ModelType | "";
  loading?: boolean;
  onSortChange: (sort: LeaderboardSort) => void;
  onModelTypeChange: (modelType: ModelType | "") => void;
}

type LeaderboardViewMode = "cards" | "list";
type LeaderboardMetricGroup = "tps" | "ttft" | "latency" | "success";

interface VariantOption {
  value: LeaderboardSort;
  label: string;
}

const METRIC_VARIANTS: Record<LeaderboardMetricGroup, VariantOption[]> = {
  tps: [
    { value: "p50_decode_tps", label: "P50" },
    { value: "weighted_decode_tps", label: "Weighted" },
    { value: "p90_decode_tps", label: "P90" },
    { value: "avg_e2e_tps", label: "E2E" },
  ],
  ttft: [
    { value: "p50_ttft_ms", label: "P50" },
    { value: "p90_ttft_ms", label: "P90" },
    { value: "avg_ttft_ms", label: "Avg" },
  ],
  latency: [
    { value: "avg_total_duration_ms", label: "Avg" },
  ],
  success: [
    { value: "success_rate", label: "Delivered" },
    { value: "http_success_rate", label: "HTTP 2xx" },
  ],
};

function metricGroupForSort(sort: LeaderboardSort): LeaderboardMetricGroup {
  switch (sort) {
    case "p50_ttft_ms":
    case "p90_ttft_ms":
    case "avg_ttft_ms":
      return "ttft";
    case "avg_total_duration_ms":
      return "latency";
    case "success_rate":
    case "http_success_rate":
      return "success";
    default:
      return "tps";
  }
}

function resolveTps(item: LeaderboardItem, sort: LeaderboardSort): { label: string; value: number } {
  switch (sort) {
    case "weighted_decode_tps":
      return { label: "Decode", value: item.weightedDecodeTps ?? item.avgDecodeTps };
    case "p90_decode_tps":
      return { label: "Decode", value: item.p90DecodeTps };
    case "avg_e2e_tps":
      return { label: "E2E", value: item.avgE2eTps };
    case "avg_decode_tps":
      return { label: "Decode", value: item.avgDecodeTps };
    default:
      return { label: "Decode", value: item.p50DecodeTps };
  }
}

function resolveTtft(item: LeaderboardItem, sort: LeaderboardSort): number {
  switch (sort) {
    case "p90_ttft_ms":
      return item.p90TtftMs ?? item.avgTtftMs;
    case "avg_ttft_ms":
      return item.avgTtftMs;
    default:
      return item.p50TtftMs ?? item.avgTtftMs;
  }
}

function resolveSuccess(item: LeaderboardItem, sort: LeaderboardSort): number {
  if (sort === "http_success_rate") {
    return item.httpSuccessRate ?? item.successRate ?? 0;
  }
  return item.successRate ?? 0;
}

function formatTtftCompact(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(2)}s`;
}

function metricScore(item: LeaderboardItem, sort: LeaderboardSort): number {
  const group = metricGroupForSort(sort);
  if (group === "tps") return resolveTps(item, sort).value;
  if (group === "ttft") return resolveTtft(item, sort);
  if (group === "latency") return item.avgTotalDurationMs ?? 0;
  return resolveSuccess(item, sort);
}

function primaryMetric(
  item: LeaderboardItem,
  sort: LeaderboardSort,
): { label: string; value: string; unit: string } {
  const group = metricGroupForSort(sort);
  if (group === "tps") {
    const { label, value } = resolveTps(item, sort);
    return { label, value: value.toFixed(1), unit: "tok/s" };
  }
  if (group === "ttft") {
    const ms = resolveTtft(item, sort);
    if (!Number.isFinite(ms) || ms <= 0) return { label: "TTFT", value: "—", unit: "" };
    if (ms < 1000) return { label: "TTFT", value: String(Math.round(ms)), unit: "ms" };
    return { label: "TTFT", value: (ms / 1000).toFixed(2), unit: "s" };
  }
  if (group === "latency") {
    const ms = item.avgTotalDurationMs ?? 0;
    if (!Number.isFinite(ms) || ms <= 0) return { label: "Avg", value: "—", unit: "" };
    if (ms < 1000) return { label: "Avg", value: String(Math.round(ms)), unit: "ms" };
    return { label: "Avg", value: (ms / 1000).toFixed(2), unit: "s" };
  }
  const pct = resolveSuccess(item, sort);
  return { label: "Success", value: pct.toFixed(1), unit: "%" };
}

export function ModelLeaderboard({
  items,
  sort,
  modelType,
  loading = false,
  onSortChange,
  onModelTypeChange,
}: ModelLeaderboardProps) {
  const { t } = useTranslation();
  const isNonChat = modelType !== "" && modelType !== "chat";
  const [viewMode, setViewMode] = useState<LeaderboardViewMode>("cards");
  const [displayedSort, setDisplayedSort] = useState<LeaderboardSort>(sort);
  const [lastVariantByGroup, setLastVariantByGroup] = useState<
    Record<LeaderboardMetricGroup, LeaderboardSort>
  >({
    tps: "p50_decode_tps",
    ttft: "p50_ttft_ms",
    latency: "avg_total_duration_ms",
    success: "success_rate",
  });
  const scrollRef = useRef<HTMLDivElement>(null);
  const latestSortRef = useRef<LeaderboardSort>(sort);
  latestSortRef.current = sort;

  useEffect(() => {
    setDisplayedSort(latestSortRef.current);
  }, [items]);

  const topItems = items.slice(0, 10);
  const activeGroup = metricGroupForSort(sort);
  const variants = METRIC_VARIANTS[activeGroup];
  const maxScore = topItems.reduce(
    (acc, item) => Math.max(acc, metricScore(item, displayedSort)),
    0,
  );

  useEffect(() => {
    setLastVariantByGroup((prev) =>
      prev[activeGroup] === sort ? prev : { ...prev, [activeGroup]: sort },
    );
  }, [activeGroup, sort]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || viewMode !== "cards") return;
    const handleWheel = (e: WheelEvent) => {
      if (e.deltaY === 0) return;
      const isAtLeft = el.scrollLeft <= 0 && e.deltaY < 0;
      const isAtRight = el.scrollLeft >= el.scrollWidth - el.clientWidth - 1 && e.deltaY > 0;
      if (isAtLeft || isAtRight) return;
      e.preventDefault();
      el.scrollBy({ left: e.deltaY, behavior: "auto" });
    };
    el.addEventListener("wheel", handleWheel, { passive: false });
    return () => {
      el.removeEventListener("wheel", handleWheel);
    };
  }, [viewMode, items.length]);

  const handleGroupChange = (group: string) => {
    const nextGroup = group as LeaderboardMetricGroup;
    onSortChange(lastVariantByGroup[nextGroup]);
  };

  return (
    <Card className="gap-4 py-5">
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
        <div>
          <CardTitle className="text-base font-semibold">
            {t("dashboard.leaderboard.title")}
          </CardTitle>
          <CardDescription className="text-xs">
            {t("dashboard.leaderboard.subtitle")}
          </CardDescription>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <ModelTypeFilterSelect value={modelType} onChange={onModelTypeChange} />

          <Tabs value={activeGroup} onValueChange={handleGroupChange}>
            <TabsList className="h-8">
              {isNonChat ? (
                <TabsTrigger value="latency" className="text-xs">
                  {t("monitoring.performance.kpi.duration")}
                </TabsTrigger>
              ) : (
                <>
                  <TabsTrigger value="tps" className="text-xs">
                    tok/s
                  </TabsTrigger>
                  <TabsTrigger value="ttft" className="text-xs">
                    TTFT
                  </TabsTrigger>
                </>
              )}
              <TabsTrigger value="success" className="text-xs">
                {t("dashboard.leaderboard.successTab")}
              </TabsTrigger>
            </TabsList>
          </Tabs>

          {variants.length > 1 ? (
            <Tabs
              value={sort}
              onValueChange={(v) => {
                onSortChange(v as LeaderboardSort);
              }}
            >
              <TabsList className="h-8">
                {variants.map((variant) => (
                  <TabsTrigger key={variant.value} value={variant.value} className="text-xs">
                    {variant.value === "weighted_decode_tps"
                      ? t("dashboard.leaderboard.weighted")
                      : variant.value === "success_rate"
                        ? t("dashboard.leaderboard.delivered")
                        : variant.value === "avg_ttft_ms" || variant.value === "avg_total_duration_ms"
                          ? t("dashboard.leaderboard.avg")
                          : variant.label}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          ) : null}

          <div className="flex items-center rounded-lg border bg-muted/50 p-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant={viewMode === "cards" ? "secondary" : "ghost"}
                  size="icon-xs"
                  className="size-7"
                  aria-label={t("dashboard.leaderboard.cardsView")}
                  onClick={() => {
                    setViewMode("cards");
                  }}
                >
                  <LayoutGrid className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("dashboard.leaderboard.cardsView")}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant={viewMode === "list" ? "secondary" : "ghost"}
                  size="icon-xs"
                  className="size-7"
                  aria-label={t("dashboard.leaderboard.listView")}
                  onClick={() => {
                    setViewMode("list");
                  }}
                >
                  <List className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("dashboard.leaderboard.listView")}</TooltipContent>
            </Tooltip>
          </div>
        </div>
      </CardHeader>

      <CardContent className="px-5 py-0">
        {loading ? (
          viewMode === "cards" ? (
            <div className="flex gap-4 overflow-hidden pb-2">
              {Array.from({ length: 4 }).map((_, i) => (
                <Skeleton key={i} className="h-[154px] min-w-[264px] shrink-0 rounded-xl" />
              ))}
            </div>
          ) : (
            <div className="space-y-2.5">
              {Array.from({ length: 4 }).map((_, i) => (
                <Skeleton key={i} className="h-14 w-full rounded-lg" />
              ))}
            </div>
          )
        ) : items.length === 0 ? (
          <div className="flex h-32 items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
            {t("dashboard.leaderboard.noSamples")}
          </div>
        ) : viewMode === "cards" ? (
          <div ref={scrollRef} className="flex snap-x gap-3.5 overflow-x-auto pb-1">
            {topItems.map((item, idx) => {
              const primary = primaryMetric(item, displayedSort);

              return (
                <div
                  key={`${item.providerId}/${item.modelId}`}
                  className="flex min-w-[248px] max-w-[276px] shrink-0 snap-start flex-col justify-between gap-2 rounded-xl border bg-muted/20 p-3.5 transition-colors hover:bg-muted/40"
                >
                  <RankedModelInfo
                    modelIcon={item.modelIcon}
                    modelName={item.modelName}
                    modelSlug={item.modelSlug}
                    modelId={item.modelId}
                    providerIcon={item.providerIcon}
                    to={catalogPath("provider-models", {
                      provider_id: item.providerId,
                      edit: item.modelId,
                    })}
                  />

                  <div className="flex items-center justify-between gap-2 border-y border-border/50 py-1.5">
                    <Link
                      to={catalogDetailPath("providers", item.providerId)}
                      className="-mx-1.5 -my-0.5 inline-flex w-fit max-w-[calc(100%+0.75rem)] min-w-0 items-center gap-2 rounded-md px-1.5 py-0.5 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <LobeIcon slug={item.providerIcon} label={item.providerName} size={16} />
                      <span
                        className="truncate text-sm font-medium text-foreground/85"
                        title={item.providerName}
                      >
                        {item.providerName}
                      </span>
                    </Link>
                    <span className="mono shrink-0 text-[11px] text-muted-foreground">
                      {formatInteger(isNonChat ? (item.totalRequests ?? item.requestCount) : item.requestCount)} req
                    </span>
                  </div>

                  <Tooltip>
                    <TooltipTrigger asChild>
                      <div className="flex cursor-default items-baseline justify-between gap-2">
                        <div className="flex items-baseline gap-2">
                          <span className="mono text-base font-bold text-muted-foreground/60">
                            #{idx + 1}
                          </span>
                          <div className="flex items-baseline gap-1">
                            <span className="mono text-xl font-bold tracking-tight text-foreground">
                              {primary.value}
                            </span>
                            <span className="text-xs font-medium text-muted-foreground">
                              {primary.unit}
                            </span>
                          </div>
                        </div>
                        <span className="text-[11px] font-medium text-muted-foreground">
                          {primary.label}
                        </span>
                      </div>
                    </TooltipTrigger>
                    <TooltipContent side="top" className="mono space-y-1 text-xs">
                      {isNonChat ? (
                        <div>
                          {t("dashboard.leaderboard.avg")}:{" "}
                          {formatTtftCompact(item.avgTotalDurationMs ?? 0)}
                        </div>
                      ) : (
                        <>
                          <div>
                            {t("dashboard.leaderboard.decode")}: P50 {item.p50DecodeTps.toFixed(1)} /{" "}
                            {t("dashboard.leaderboard.weighted")}{" "}
                            {(item.weightedDecodeTps ?? item.avgDecodeTps).toFixed(1)} / P90{" "}
                            {item.p90DecodeTps.toFixed(1)} tok/s
                          </div>
                          <div>E2E: {item.avgE2eTps.toFixed(1)} tok/s</div>
                          <div>
                            TTFT: P50 {formatTtftCompact(item.p50TtftMs ?? item.avgTtftMs)} / P90{" "}
                            {formatTtftCompact(item.p90TtftMs ?? item.avgTtftMs)} /{" "}
                            {t("dashboard.leaderboard.avg")} {formatTtftCompact(item.avgTtftMs)}
                          </div>
                        </>
                      )}
                      <div>
                        {t("dashboard.leaderboard.successTab")}:{" "}
                        {t("dashboard.leaderboard.delivered")} {(item.successRate ?? 0).toFixed(1)}% / HTTP 2xx{" "}
                        {(item.httpSuccessRate ?? 0).toFixed(1)}% (
                        {t("dashboard.leaderboard.totalShort", {
                          count: formatInteger(item.totalRequests ?? item.requestCount) as never,
                        })})
                      </div>
                    </TooltipContent>
                  </Tooltip>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="space-y-2">
            {topItems.map((item, idx) => {
              const score = metricScore(item, displayedSort);
              const primary = primaryMetric(item, displayedSort);
              const widthPct =
                maxScore > 0 ? Math.max(6, Math.min(100, (score / maxScore) * 100)) : 0;

              return (
                <div
                  key={`${item.providerId}/${item.modelId}`}
                  className="grid grid-cols-[28px_minmax(0,1.6fr)_auto_auto] items-center gap-3 rounded-lg border bg-muted/20 px-3 py-2 transition-colors hover:bg-muted/35 sm:grid-cols-[28px_minmax(0,1.5fr)_minmax(110px,0.9fr)_auto_auto] lg:grid-cols-[28px_minmax(210px,1.5fr)_minmax(130px,0.9fr)_minmax(120px,1.1fr)_116px_72px]"
                >
                  <span className="mono text-center text-sm font-bold text-muted-foreground/70">
                    #{idx + 1}
                  </span>

                  <div className="min-w-0">
                    <RankedModelInfo
                      modelIcon={item.modelIcon}
                      modelName={item.modelName}
                      modelSlug={item.modelSlug}
                      modelId={item.modelId}
                      providerIcon={item.providerIcon}
                      to={catalogPath("provider-models", {
                        provider_id: item.providerId,
                        edit: item.modelId,
                      })}
                    />
                  </div>

                  <div className="hidden min-w-0 sm:flex">
                    <Link
                      to={catalogDetailPath("providers", item.providerId)}
                      className="-mx-2 -my-1 inline-flex w-fit max-w-[calc(100%+1rem)] min-w-0 items-center gap-2 rounded-md px-2 py-1 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <LobeIcon slug={item.providerIcon} label={item.providerName} size={18} />
                      <span
                        className="truncate text-sm font-medium text-foreground/85"
                        title={item.providerName}
                      >
                        {item.providerName}
                      </span>
                    </Link>
                  </div>

                  <div className="hidden lg:block">
                    <div className="h-2 w-full overflow-hidden rounded-full bg-muted">
                      <div
                        className="h-full rounded-full bg-primary/80 transition-all duration-300"
                        style={{ width: `${widthPct.toFixed(1)}%` }}
                      />
                    </div>
                  </div>

                  <div className="text-end">
                    <div className="mono text-xs font-semibold">
                      {primary.value}{" "}
                      <span className="font-normal text-muted-foreground">{primary.unit}</span>
                    </div>
                    <div className="text-[10px] text-muted-foreground">{primary.label}</div>
                  </div>

                  <div className="text-end">
                    <div className="mono text-xs font-semibold">
                      {formatInteger(isNonChat ? (item.totalRequests ?? item.requestCount) : item.requestCount)}
                    </div>
                    <div className="text-[11px] text-muted-foreground">req</div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </CardContent>
    </Card>
  );
}

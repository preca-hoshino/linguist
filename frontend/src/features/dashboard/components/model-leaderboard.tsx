import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { ChevronRight, LayoutGrid, List } from "lucide-react";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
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
  days: number;
  sort: LeaderboardSort;
  loading?: boolean;
  onDaysChange: (days: number) => void;
  onSortChange: (sort: LeaderboardSort) => void;
}

type LeaderboardViewMode = "cards" | "list";
type LeaderboardMetricGroup = "tps" | "ttft" | "success";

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
  if (group === "ttft") {
    const ttft = resolveTtft(item, sort);
    return ttft > 0 ? 100_000 / ttft : 0;
  }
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
  const pct = resolveSuccess(item, sort);
  return { label: "Success", value: pct.toFixed(1), unit: "%" };
}

function secondarySummary(item: LeaderboardItem, sort: LeaderboardSort): string {
  const group = metricGroupForSort(sort);
  const tps = resolveTps(item, sort);
  const ttft = formatTtftCompact(resolveTtft(item, sort));
  const success = `${resolveSuccess(item, sort).toFixed(1)}%`;

  if (group === "tps") {
    return `TTFT ${ttft} · Success ${success}`;
  }
  if (group === "ttft") {
    return `${tps.label} ${tps.value.toFixed(1)} tok/s · Success ${success}`;
  }
  return `${tps.label} ${tps.value.toFixed(1)} tok/s · TTFT ${ttft}`;
}

export function ModelLeaderboard({
  items,
  days,
  sort,
  loading = false,
  onDaysChange,
  onSortChange,
}: ModelLeaderboardProps) {
  const [viewMode, setViewMode] = useState<LeaderboardViewMode>("cards");
  const [lastVariantByGroup, setLastVariantByGroup] = useState<
    Record<LeaderboardMetricGroup, LeaderboardSort>
  >({
    tps: "p50_decode_tps",
    ttft: "p50_ttft_ms",
    success: "success_rate",
  });
  const scrollRef = useRef<HTMLDivElement>(null);

  const activeGroup = metricGroupForSort(sort);
  const variants = METRIC_VARIANTS[activeGroup];
  const maxScore = items.reduce((acc, item) => Math.max(acc, metricScore(item, sort)), 0);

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
          <CardTitle className="text-base font-semibold">模型速率排行榜</CardTitle>
          <CardDescription className="text-xs">
            流式净生成速率 (<span className="mono">tok/s</span>)、首字延迟 (<span className="mono">TTFT</span>) 与请求成功率
          </CardDescription>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Tabs
            value={String(days)}
            onValueChange={(v) => {
              onDaysChange(Number(v));
            }}
          >
            <TabsList className="h-8">
              <TabsTrigger value="7" className="text-xs">
                7d
              </TabsTrigger>
              <TabsTrigger value="30" className="text-xs">
                30d
              </TabsTrigger>
              <TabsTrigger value="0" className="text-xs">
                All
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <Tabs value={activeGroup} onValueChange={handleGroupChange}>
            <TabsList className="h-8">
              <TabsTrigger value="tps" className="text-xs">
                tok/s
              </TabsTrigger>
              <TabsTrigger value="ttft" className="text-xs">
                TTFT
              </TabsTrigger>
              <TabsTrigger value="success" className="text-xs">
                Success
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <Tabs
            value={sort}
            onValueChange={(v) => {
              onSortChange(v as LeaderboardSort);
            }}
          >
            <TabsList className="h-8">
              {variants.map((variant) => (
                <TabsTrigger key={variant.value} value={variant.value} className="text-xs">
                  {variant.label}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>

          <div className="flex items-center rounded-lg border bg-muted/50 p-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant={viewMode === "cards" ? "secondary" : "ghost"}
                  size="icon-xs"
                  className="size-7"
                  aria-label="Cards view"
                  onClick={() => {
                    setViewMode("cards");
                  }}
                >
                  <LayoutGrid className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>Cards view</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant={viewMode === "list" ? "secondary" : "ghost"}
                  size="icon-xs"
                  className="size-7"
                  aria-label="List view"
                  onClick={() => {
                    setViewMode("list");
                  }}
                >
                  <List className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>List view</TooltipContent>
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
            所选时间窗口内暂无测速样本
          </div>
        ) : viewMode === "cards" ? (
          <div ref={scrollRef} className="flex snap-x gap-4 overflow-x-auto pb-2">
            {items.map((item, idx) => {
              const primary = primaryMetric(item, sort);

              return (
                <div
                  key={`${item.providerId}/${item.modelId}`}
                  className="flex min-w-[264px] max-w-[290px] shrink-0 snap-start flex-col justify-between gap-3 rounded-xl border bg-muted/20 p-4 transition-colors hover:bg-muted/40"
                >
                  <RankedModelInfo
                    modelIcon={item.modelIcon}
                    modelName={item.modelName}
                    modelSlug={item.modelSlug}
                    modelId={item.modelId}
                    providerIcon={item.providerIcon}
                  />

                  <div className="flex items-center justify-between gap-2 border-y border-border/50 py-2">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <LobeIcon slug={item.providerIcon} label={item.providerName} size={14} />
                      <span
                        className="truncate text-xs font-medium text-muted-foreground"
                        title={item.providerName}
                      >
                        {item.providerName}
                      </span>
                    </div>
                    <span className="mono shrink-0 text-[11px] text-muted-foreground">
                      {formatInteger(item.requestCount)} req
                    </span>
                  </div>

                  <div className="flex items-end justify-between gap-2">
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <div className="cursor-default">
                          <div className="flex items-baseline gap-2">
                            <span className="mono text-lg font-bold text-muted-foreground/60">
                              #{idx + 1}
                            </span>
                            <div className="flex items-baseline gap-1">
                              <span className="mono text-2xl font-bold tracking-tight text-foreground">
                                {primary.value}
                              </span>
                              <span className="text-xs font-medium text-muted-foreground">
                                {primary.unit}
                              </span>
                            </div>
                            <span className="text-[11px] font-medium text-muted-foreground">
                              {primary.label}
                            </span>
                          </div>
                          <div className="mono mt-0.5 text-[11px] text-muted-foreground">
                            {secondarySummary(item, sort)}
                          </div>
                        </div>
                      </TooltipTrigger>
                      <TooltipContent side="top" className="mono space-y-1 text-xs">
                        <div>
                          Decode: P50 {item.p50DecodeTps.toFixed(1)} / Weighted{" "}
                          {(item.weightedDecodeTps ?? item.avgDecodeTps).toFixed(1)} / P90{" "}
                          {item.p90DecodeTps.toFixed(1)} tok/s
                        </div>
                        <div>E2E: {item.avgE2eTps.toFixed(1)} tok/s</div>
                        <div>
                          TTFT: P50 {formatTtftCompact(item.p50TtftMs ?? item.avgTtftMs)} / P90{" "}
                          {formatTtftCompact(item.p90TtftMs ?? item.avgTtftMs)} / Avg{" "}
                          {formatTtftCompact(item.avgTtftMs)}
                        </div>
                        <div>
                          Success: Delivered {(item.successRate ?? 0).toFixed(1)}% / HTTP 2xx{" "}
                          {(item.httpSuccessRate ?? 0).toFixed(1)}% (
                          {formatInteger(item.totalRequests ?? item.requestCount)} total)
                        </div>
                      </TooltipContent>
                    </Tooltip>

                    <Tooltip>
                      <TooltipTrigger asChild>
                        <Link
                          to="/data?tab=performance"
                          aria-label={`查看 ${item.modelName} 性能详情`}
                          className="flex size-7 shrink-0 items-center justify-center rounded-full bg-muted/50 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                        >
                          <ChevronRight className="size-4" />
                        </Link>
                      </TooltipTrigger>
                      <TooltipContent>前往性能监控</TooltipContent>
                    </Tooltip>
                  </div>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="space-y-2.5">
            {items.map((item, idx) => {
              const score = metricScore(item, sort);
              const tps = resolveTps(item, sort);
              const ttft = formatTtftCompact(resolveTtft(item, sort));
              const success = resolveSuccess(item, sort);
              const widthPct =
                maxScore > 0 ? Math.max(6, Math.min(100, (score / maxScore) * 100)) : 0;

              return (
                <div
                  key={`${item.providerId}/${item.modelId}`}
                  className="grid grid-cols-[32px_minmax(0,1.5fr)_auto_auto_28px] items-center gap-3 rounded-lg border bg-muted/20 px-3 py-2.5 transition-colors hover:bg-muted/35 sm:grid-cols-[32px_minmax(0,1.4fr)_minmax(100px,0.8fr)_auto_auto_auto_28px] lg:grid-cols-[32px_minmax(200px,1.4fr)_minmax(110px,0.8fr)_minmax(100px,1fr)_96px_84px_82px_28px]"
                >
                  <Badge
                    variant={idx === 0 ? "default" : "outline"}
                    className="mono size-7 justify-center px-0 text-xs"
                  >
                    #{idx + 1}
                  </Badge>

                  <RankedModelInfo
                    modelIcon={item.modelIcon}
                    modelName={item.modelName}
                    modelSlug={item.modelSlug}
                    modelId={item.modelId}
                    providerIcon={item.providerIcon}
                  />

                  <div className="hidden min-w-0 items-center gap-2 sm:flex">
                    <LobeIcon slug={item.providerIcon} label={item.providerName} size={16} />
                    <span
                      className="truncate text-xs font-medium text-muted-foreground"
                      title={item.providerName}
                    >
                      {item.providerName}
                    </span>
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
                      {tps.value.toFixed(1)}{" "}
                      <span className="font-normal text-muted-foreground">tok/s</span>
                    </div>
                    <div className="text-[10px] text-muted-foreground">{tps.label}</div>
                  </div>

                  <div className="hidden text-end sm:block">
                    <div className="mono text-xs font-semibold">{ttft}</div>
                    <div className="text-[10px] text-muted-foreground">TTFT</div>
                  </div>

                  <div className="text-end">
                    <div className="mono text-xs font-semibold">{success.toFixed(1)}%</div>
                    <div className="mono text-[10px] text-muted-foreground">
                      {formatInteger(item.requestCount)} req
                    </div>
                  </div>

                  <Link
                    to="/data?tab=performance"
                    aria-label={`查看 ${item.modelName} 性能详情`}
                    className="flex size-7 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                  >
                    <ChevronRight className="size-4" />
                  </Link>
                </div>
              );
            })}
          </div>
        )}
      </CardContent>
    </Card>
  );
}

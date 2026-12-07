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

function metricScore(item: LeaderboardItem, sort: LeaderboardSort): number {
  switch (sort) {
    case "avg_decode_tps":
      return item.avgDecodeTps;
    case "p50_decode_tps":
      return item.p50DecodeTps;
    case "p90_decode_tps":
      return item.p90DecodeTps;
    case "avg_ttft_ms":
      return item.avgTtftMs > 0 ? 100_000 / item.avgTtftMs : 0;
  }
}

function primaryMetric(
  item: LeaderboardItem,
  sort: LeaderboardSort,
): { label: string; value: string; unit: string } {
  switch (sort) {
    case "avg_decode_tps":
      return { label: "Avg", value: item.avgDecodeTps.toFixed(1), unit: "tok/s" };
    case "p50_decode_tps":
      return { label: "P50", value: item.p50DecodeTps.toFixed(1), unit: "tok/s" };
    case "p90_decode_tps":
      return { label: "P90", value: item.p90DecodeTps.toFixed(1), unit: "tok/s" };
    case "avg_ttft_ms":
      return { label: "TTFT", value: String(Math.round(item.avgTtftMs)), unit: "ms" };
  }
}

function secondaryHint(item: LeaderboardItem, sort: LeaderboardSort): string {
  if (sort === "avg_ttft_ms") {
    return `Avg ${item.avgDecodeTps.toFixed(1)} tok/s`;
  }
  return `TTFT ${Math.round(item.avgTtftMs)}ms`;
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
  const scrollRef = useRef<HTMLDivElement>(null);
  const maxScore = items.reduce((acc, item) => Math.max(acc, metricScore(item, sort)), 0);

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

  return (
    <Card className="gap-4 py-5">
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
        <div>
          <CardTitle className="text-base font-semibold">模型速率排行榜</CardTitle>
          <CardDescription className="text-xs">
            实测净生成速率 (<span className="mono">decode_tps</span>)、首字延迟 TTFT 与样本分布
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
                7天
              </TabsTrigger>
              <TabsTrigger value="30" className="text-xs">
                30天
              </TabsTrigger>
              <TabsTrigger value="0" className="text-xs">
                全部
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
              <TabsTrigger value="avg_decode_tps" className="text-xs">
                Avg tok/s
              </TabsTrigger>
              <TabsTrigger value="p50_decode_tps" className="text-xs">
                P50 tok/s
              </TabsTrigger>
              <TabsTrigger value="p90_decode_tps" className="text-xs">
                P90 tok/s
              </TabsTrigger>
              <TabsTrigger value="avg_ttft_ms" className="text-xs">
                最快 TTFT
              </TabsTrigger>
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
                  aria-label="卡片视图"
                  onClick={() => {
                    setViewMode("cards");
                  }}
                >
                  <LayoutGrid className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>横向卡片视图</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant={viewMode === "list" ? "secondary" : "ghost"}
                  size="icon-xs"
                  className="size-7"
                  aria-label="列表视图"
                  onClick={() => {
                    setViewMode("list");
                  }}
                >
                  <List className="size-3.5" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>紧凑列表视图</TooltipContent>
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
                      {formatInteger(item.requestCount)} 样本
                    </span>
                  </div>

                  <div className="flex items-end justify-between gap-2">
                    <div>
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
                      </div>
                      <div className="mono mt-0.5 text-[11px] text-muted-foreground">
                        {secondaryHint(item, sort)}
                      </div>
                    </div>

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
              const primary = primaryMetric(item, sort);
              const widthPct =
                maxScore > 0 ? Math.max(6, Math.min(100, (score / maxScore) * 100)) : 0;

              return (
                <div
                  key={`${item.providerId}/${item.modelId}`}
                  className="grid grid-cols-[32px_minmax(0,1.6fr)_auto_auto_28px] items-center gap-3 rounded-lg border bg-muted/20 px-3 py-2.5 transition-colors hover:bg-muted/35 sm:grid-cols-[32px_minmax(0,1.5fr)_minmax(100px,0.9fr)_auto_auto_28px] lg:grid-cols-[32px_minmax(210px,1.5fr)_minmax(120px,0.9fr)_minmax(120px,1.1fr)_116px_72px_28px]"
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
                      {primary.label} {primary.value}{" "}
                      <span className="font-normal text-muted-foreground">{primary.unit}</span>
                    </div>
                    <div className="mono text-[10px] text-muted-foreground">
                      {secondaryHint(item, sort)}
                    </div>
                  </div>

                  <div className="text-end">
                    <div className="mono text-xs font-semibold">
                      {formatInteger(item.requestCount)}
                    </div>
                    <div className="text-[11px] text-muted-foreground">样本</div>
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

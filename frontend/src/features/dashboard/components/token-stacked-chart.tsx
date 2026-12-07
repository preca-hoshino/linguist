import { useMemo, useState } from "react";
import { Link } from "react-router";
import { catalogPath } from "@/features/catalog/navigation";
import { StackedBarChart } from "@/features/monitoring/components/charts/stacked-bar-chart";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { cn } from "@/lib/utils";
import { formatTokens, modelColor } from "../api";
import type { DailyMetric, DailyModelDay } from "../types";

interface TokenStackedChartProps {
  daysData: DailyModelDay[];
  daysWindow: number;
  loading?: boolean;
  onDaysWindowChange: (days: number) => void;
}

const METRIC_META: Record<DailyMetric, { label: string; desc: string }> = {
  totalTokens: {
    label: "All",
    desc: "每日各模型输入、输出与缓存 Token 总量堆叠分布",
  },
  inputTokens: {
    label: "Input",
    desc: "每日各模型 Prompt 输入 Token 消耗分布",
  },
  outputTokens: {
    label: "Output",
    desc: "每日各模型 Completion 输出 Token 生成分布",
  },
  cacheReadTokens: {
    label: "Cache",
    desc: "每日各模型 Prompt Cache 命中 Token 分布",
  },
};

interface ModelSeriesInfo {
  key: string;
  providerId: string;
  modelId: string;
  modelName: string;
  color: string;
  total: number;
}

export function TokenStackedChart({
  daysData,
  daysWindow,
  loading = false,
  onDaysWindowChange,
}: TokenStackedChartProps) {
  const [metric, setMetric] = useState<DailyMetric>("totalTokens");
  const [highlightedKey, setHighlightedKey] = useState<string | null>(null);

  const { seriesList, chartPoints, maxDayTotal, grandTotal } = useMemo(() => {
    const totals = new Map<string, ModelSeriesInfo>();
    let peak = 0;
    let totalSum = 0;

    const points = daysData.map((day) => {
      let daySum = 0;
      const values: Record<string, number> = {};
      for (const slice of day.models) {
        const val = slice[metric];
        daySum += val;
        totalSum += val;
        const key = `${slice.providerId}/${slice.modelId}`;
        values[key] = (values[key] ?? 0) + val;
        const prev = totals.get(key);
        if (prev) {
          prev.total += val;
        } else {
          totals.set(key, {
            key,
            providerId: slice.providerId,
            modelId: slice.modelId,
            modelName: slice.modelName,
            color: modelColor(key),
            total: val,
          });
        }
      }
      if (daySum > peak) peak = daySum;
      return {
        label: day.date.slice(5),
        values,
      };
    });

    const sorted = Array.from(totals.values()).sort((a, b) => b.total - a.total);
    return { seriesList: sorted, chartPoints: points, maxDayTotal: peak, grandTotal: totalSum };
  }, [daysData, metric]);

  return (
    <div className="grid gap-4 lg:grid-cols-7">
      <Card className="gap-4 py-5 lg:col-span-4">
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
          <div className="space-y-1">
            <CardTitle className="text-base font-semibold">Token 消耗趋势</CardTitle>
            <CardDescription className="text-xs">
              最近 {daysWindow} 天 · {METRIC_META[metric].desc}
            </CardDescription>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Tabs
              value={String(daysWindow)}
              onValueChange={(v) => {
                onDaysWindowChange(Number(v));
              }}
            >
              <TabsList className="h-8">
                {[7, 14, 30, 90].map((d) => (
                  <TabsTrigger key={d} value={String(d)} className="px-2.5 text-xs">
                    {d}d
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>

            <Tabs
              value={metric}
              onValueChange={(v) => {
                setMetric(v as DailyMetric);
              }}
            >
              <TabsList className="h-8">
                {(Object.keys(METRIC_META) as DailyMetric[]).map((key) => (
                  <TabsTrigger key={key} value={key} className="px-2.5 text-xs">
                    {METRIC_META[key].label}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          </div>
        </CardHeader>

        <CardContent className="px-5 py-0">
          {loading ? (
            <Skeleton className="h-[280px] w-full rounded-lg" />
          ) : daysData.length === 0 || maxDayTotal === 0 ? (
            <div className="flex h-[280px] items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
              暂无按天消耗数据
            </div>
          ) : (
            <StackedBarChart
              height={280}
              showLegend={false}
              highlightedKey={highlightedKey}
              data={chartPoints}
              series={seriesList.map((s) => ({
                key: s.key,
                label: s.modelName,
                color: s.color,
              }))}
              formatValue={formatTokens}
            />
          )}
        </CardContent>
      </Card>

      <Card className="gap-4 py-5 lg:col-span-3">
        <CardHeader className="flex flex-row items-start justify-between gap-2 px-5 py-0">
          <div className="space-y-1">
            <CardTitle className="text-base font-semibold">模型用量分布</CardTitle>
            <CardDescription className="text-xs">
              最近 {daysWindow} 天累计 {formatTokens(grandTotal)} Tokens（{METRIC_META[metric].label}）
            </CardDescription>
          </div>
        </CardHeader>

        <CardContent className="px-5 py-0">
          {loading ? (
            <div className="space-y-3">
              {Array.from({ length: 6 }).map((_, i) => (
                <Skeleton key={i} className="h-9 w-full rounded-md" />
              ))}
            </div>
          ) : seriesList.length === 0 ? (
            <div className="flex h-[280px] items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
              暂无模型用量数据
            </div>
          ) : (
            <div className="max-h-[280px] space-y-1.5 overflow-y-auto pr-1">
              {seriesList.map((s) => {
                const sharePct = grandTotal > 0 ? (s.total / grandTotal) * 100 : 0;
                const isHighlighted = highlightedKey === s.key;
                return (
                  <Link
                    key={s.key}
                    to={catalogPath("provider-models", {
                      provider_id: s.providerId,
                      edit: s.modelId,
                    })}
                    className={cn(
                      "flex items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-sm transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      isHighlighted && "bg-muted/80",
                    )}
                    onMouseEnter={() => {
                      setHighlightedKey(s.key);
                    }}
                    onMouseLeave={() => {
                      setHighlightedKey(null);
                    }}
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <span
                        className="size-2.5 shrink-0 rounded-[2px]"
                        style={{ backgroundColor: s.color }}
                      />
                      <span className="truncate font-medium text-foreground" title={s.modelName}>
                        {s.modelName}
                      </span>
                    </div>

                    <div className="flex shrink-0 items-baseline gap-2">
                      <span className="mono text-xs text-muted-foreground">
                        {sharePct.toFixed(1)}%
                      </span>
                      <span className="mono text-xs font-semibold tabular-nums text-foreground">
                        {formatTokens(s.total)}
                      </span>
                    </div>
                  </Link>
                );
              })}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}

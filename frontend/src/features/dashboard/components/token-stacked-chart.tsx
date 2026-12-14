import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { catalogPath } from "@/features/catalog/navigation";
import { StackedBarChart } from "@/features/monitoring/components/charts/stacked-bar-chart";
import { LobeIcon } from "@/components/lobe-icon";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { cn } from "@/lib/utils";
import { formatTokens, modelColor } from "../api";
import type { DailyMetric, DailyModelDay } from "../types";
import { RankedModelInfo } from "./ranked-model-info";

interface TokenStackedChartProps {
  daysData: DailyModelDay[];
  daysWindow: number;
  loading?: boolean;
  onDaysWindowChange: (days: number) => void;
}

interface ModelSeriesInfo {
  key: string;
  providerId: string;
  providerName: string;
  providerIcon: string;
  modelId: string;
  modelSlug: string;
  modelName: string;
  modelIcon: string;
  color: string;
  total: number;
}

export function TokenStackedChart({
  daysData,
  daysWindow,
  loading = false,
  onDaysWindowChange,
}: TokenStackedChartProps) {
  const { t } = useTranslation();
  const [metric, setMetric] = useState<DailyMetric>("totalTokens");
  const [highlightedKey, setHighlightedKey] = useState<string | null>(null);

  const metricMeta: Record<DailyMetric, { label: string; desc: string }> = {
    totalTokens: {
      label: t("dashboard.tokenTrend.all"),
      desc: t("dashboard.tokenTrend.descAll"),
    },
    inputTokens: {
      label: t("dashboard.tokenTrend.input"),
      desc: t("dashboard.tokenTrend.descInput"),
    },
    outputTokens: {
      label: t("dashboard.tokenTrend.output"),
      desc: t("dashboard.tokenTrend.descOutput"),
    },
    cacheReadTokens: {
      label: t("dashboard.tokenTrend.cache"),
      desc: t("dashboard.tokenTrend.descCache"),
    },
  };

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
            providerName: slice.providerName ?? slice.providerId,
            providerIcon: slice.providerIcon ?? "",
            modelId: slice.modelId,
            modelSlug: slice.modelSlug ?? slice.modelId,
            modelName: slice.modelName,
            modelIcon: slice.modelIcon ?? "",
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
      <Card className="min-w-0 gap-4 overflow-hidden py-5 lg:col-span-4">
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
          <div className="min-w-0 space-y-1">
            <CardTitle className="text-base font-semibold">
              {t("dashboard.tokenTrend.title")}
            </CardTitle>
            <CardDescription className="text-xs">
              {t("dashboard.tokenTrend.subtitle", {
                days: daysWindow,
                desc: metricMeta[metric].desc,
              })}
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
                {(Object.keys(metricMeta) as DailyMetric[]).map((key) => (
                  <TabsTrigger key={key} value={key} className="px-2.5 text-xs">
                    {metricMeta[key].label}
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
              {t("dashboard.tokenTrend.emptyDaily")}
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

      <Card className="min-w-0 gap-4 overflow-hidden py-5 lg:col-span-3">
        <CardHeader className="flex flex-row items-start justify-between gap-2 px-5 py-0">
          <div className="min-w-0 space-y-1">
            <CardTitle className="text-base font-semibold">
              {t("dashboard.tokenTrend.distTitle")}
            </CardTitle>
            <CardDescription className="text-xs">
              {t("dashboard.tokenTrend.distSubtitle", {
                days: daysWindow,
                total: formatTokens(grandTotal),
                metric: metricMeta[metric].label,
              })}
            </CardDescription>
          </div>
        </CardHeader>

        <CardContent className="px-5 py-0">
          {loading ? (
            <div className="space-y-3">
              {Array.from({ length: 5 }).map((_, i) => (
                <Skeleton key={i} className="h-12 w-full rounded-lg" />
              ))}
            </div>
          ) : seriesList.length === 0 ? (
            <div className="flex h-[280px] items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
              {t("dashboard.tokenTrend.emptyDist")}
            </div>
          ) : (
            <div className="max-h-[280px] space-y-2 overflow-y-auto pr-2">
              {seriesList.map((s) => {
                const sharePct = grandTotal > 0 ? (s.total / grandTotal) * 100 : 0;
                const isHighlighted = highlightedKey === s.key;
                return (
                  <div
                    key={s.key}
                    className={cn(
                      "flex items-center gap-3 rounded-lg border bg-muted/20 px-3 py-2 transition-colors hover:bg-muted/35",
                      isHighlighted && "border-primary/40 bg-muted/50",
                    )}
                    onMouseEnter={() => {
                      setHighlightedKey(s.key);
                    }}
                    onMouseLeave={() => {
                      setHighlightedKey(null);
                    }}
                  >
                    <span
                      className="h-8 w-1 shrink-0 rounded-full"
                      style={{ backgroundColor: s.color }}
                    />

                    <div className="min-w-0 flex-1 sm:flex-none sm:max-w-[60%]">
                      <RankedModelInfo
                        modelIcon={s.modelIcon}
                        modelName={s.modelName}
                        modelSlug={s.modelSlug}
                        modelId={s.modelId}
                        providerIcon={s.providerIcon}
                        to={catalogPath("provider-models", {
                          provider_id: s.providerId,
                          edit: s.modelId,
                        })}
                      />
                    </div>

                    <div className="hidden min-w-0 sm:flex sm:flex-1">
                      <Link
                        to={catalogPath("providers", { edit: s.providerId })}
                        className="-mx-2 -my-1 inline-flex w-fit max-w-[calc(100%+1rem)] min-w-0 items-center gap-1.5 rounded-md px-2 py-1 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                      >
                        <LobeIcon slug={s.providerIcon} label={s.providerName} size={16} />
                        <span
                          className="truncate text-sm font-medium text-foreground/85"
                          title={s.providerName}
                        >
                          {s.providerName}
                        </span>
                      </Link>
                    </div>

                    <div className="shrink-0 text-end">
                      <div className="mono text-xs font-semibold tabular-nums text-foreground">
                        {formatTokens(s.total)}
                      </div>
                      <div className="mono text-[11px] tabular-nums text-muted-foreground">
                        {sharePct.toFixed(1)}%
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}

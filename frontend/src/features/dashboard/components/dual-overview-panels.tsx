import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Plug } from "lucide-react";
import { cn } from "@/lib/utils";
import { StackedBarChart } from "@/features/monitoring/components/charts/stacked-bar-chart";
import { useMonitoringColors } from "@/features/monitoring/palette";
import { Skeleton } from "@/components/ui/skeleton";
import { formatInteger, type DailyMcpDay } from "../api";
import { DailySplitCard } from "./daily-split-card";
import { RankedModelInfo } from "./ranked-model-info";

interface ServerTotalItem {
  key: string;
  slug: string;
  label: string;
  icon: string;
  color: string;
  total: number;
}

export function McpDailyCallsChart({
  daysData,
  daysWindow = 30,
  loading = false,
}: {
  daysData: DailyMcpDay[];
  daysWindow?: number;
  loading?: boolean;
}) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [highlightedKey, setHighlightedKey] = useState<string | null>(null);

  const { chartPoints, series, serverTotals, grandTotal } = useMemo(() => {
    const totals = new Map<string, ServerTotalItem>();
    let sum = 0;

    const points = daysData.map((day) => {
      const values: Record<string, number> = {};
      if (day.servers.length > 0) {
        for (const srv of day.servers) {
          const key = srv.serverId;
          values[key] = (values[key] ?? 0) + srv.calls;
          sum += srv.calls;
          const prev = totals.get(key);
          if (prev) {
            prev.total += srv.calls;
          } else {
            totals.set(key, {
              key,
              slug: srv.serverSlug || srv.serverId,
              label: srv.serverName || srv.serverId,
              icon: srv.serverIcon || "mcp",
              color: colors.entity(key),
              total: srv.calls,
            });
          }
        }
      } else if (day.totalCalls > 0) {
        values.__total__ = day.totalCalls;
        sum += day.totalCalls;
        const prev = totals.get("__total__");
        if (prev) {
          prev.total += day.totalCalls;
        } else {
          totals.set("__total__", {
            key: "__total__",
            slug: "",
            label: t("dashboard.mcpDaily.defaultSeries"),
            icon: "mcp",
            color: colors.token("emerald"),
            total: day.totalCalls,
          });
        }
      }
      return {
        label: day.date.slice(5),
        values,
      };
    });

    const sorted = Array.from(totals.values()).sort((a, b) => b.total - a.total);
    return {
      chartPoints: points,
      series: sorted.map((s) => ({ key: s.key, label: s.label, color: s.color })),
      serverTotals: sorted,
      grandTotal: sum,
    };
  }, [daysData, colors, t]);

  return (
    <DailySplitCard
      leftTitle={t("dashboard.mcpDaily.title")}
      leftDescription={t("dashboard.mcpDaily.subtitle", { days: daysWindow })}
      leftContent={
        loading ? (
          <Skeleton className="h-[280px] w-full rounded-lg" />
        ) : chartPoints.length === 0 || grandTotal === 0 ? (
          <div className="flex h-[280px] flex-col items-center justify-center gap-2 rounded-lg border border-dashed text-sm text-muted-foreground">
            <Plug className="size-5 opacity-40" />
            <span>{t("dashboard.mcpDaily.empty")}</span>
          </div>
        ) : (
          <StackedBarChart
            height={280}
            showLegend={false}
            highlightedKey={highlightedKey}
            data={chartPoints}
            series={series}
            formatValue={(v) =>
              t("dashboard.mcpDaily.callsUnit", { count: formatInteger(Math.round(v)) as never })
            }
          />
        )
      }
      rightTitle={t("dashboard.mcpDaily.shareTitle")}
      rightDescription={t("dashboard.mcpDaily.shareSubtitle", { total: formatInteger(grandTotal) })}
      rightContent={
        loading ? (
          <div className="space-y-3">
            {Array.from({ length: 4 }).map((_, i) => (
              <Skeleton key={i} className="h-12 w-full rounded-lg" />
            ))}
          </div>
        ) : serverTotals.length === 0 ? (
          <div className="flex h-[280px] items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground">
            {t("common.noData")}
          </div>
        ) : (
          <div className="max-h-[280px] space-y-2 overflow-y-auto pr-2">
            {serverTotals.map((s) => {
              const pct = grandTotal > 0 ? (s.total / grandTotal) * 100 : 0;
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

                  <div className="min-w-0 flex-1">
                    <RankedModelInfo
                      modelIcon={s.icon}
                      modelName={s.label}
                      modelSlug={s.slug}
                      modelId={s.key}
                      providerIcon="mcp"
                      to={
                        s.key !== "__total__"
                          ? `/mcp-servers?edit=${encodeURIComponent(s.key)}`
                          : undefined
                      }
                    />
                  </div>

                  <div className="shrink-0 text-end">
                    <div className="mono text-xs font-semibold tabular-nums text-foreground">
                      {formatInteger(s.total)}
                    </div>
                    <div className="mono text-[11px] tabular-nums text-muted-foreground">
                      {pct.toFixed(1)}%
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )
      }
    />
  );
}

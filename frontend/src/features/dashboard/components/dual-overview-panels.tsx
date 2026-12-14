import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Plug } from "lucide-react";
import { StackedBarChart } from "@/features/monitoring/components/charts/stacked-bar-chart";
import { useMonitoringColors } from "@/features/monitoring/palette";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { formatInteger, type DailyMcpDay } from "../api";

export function McpDailyCallsChart({
  daysData,
  daysWindow,
  loading = false,
  onDaysWindowChange,
}: {
  daysData: DailyMcpDay[];
  daysWindow: number;
  loading?: boolean;
  onDaysWindowChange: (days: number) => void;
}) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();

  const { chartPoints, series, serverTotals, grandTotal } = useMemo(() => {
    const totals = new Map<string, { key: string; label: string; color: string; total: number }>();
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
              label: srv.serverName || srv.serverId,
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
            label: t("dashboard.mcpDaily.defaultSeries"),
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
    <div className="grid gap-4 lg:grid-cols-7">
      <Card className="min-w-0 gap-4 overflow-hidden py-5 lg:col-span-4">
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
          <div className="min-w-0 space-y-1">
            <CardTitle className="text-base font-semibold">
              {t("dashboard.mcpDaily.title")}
            </CardTitle>
            <CardDescription className="text-xs">
              {t("dashboard.mcpDaily.subtitle", { days: daysWindow })}
            </CardDescription>
          </div>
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
        </CardHeader>
        <CardContent className="px-5 py-0">
          {loading ? (
            <Skeleton className="h-[240px] w-full rounded-lg" />
          ) : chartPoints.length === 0 || grandTotal === 0 ? (
            <div className="flex h-[240px] flex-col items-center justify-center gap-2 rounded-lg border border-dashed text-sm text-muted-foreground">
              <Plug className="size-5 opacity-40" />
              <span>{t("dashboard.mcpDaily.empty")}</span>
            </div>
          ) : (
            <StackedBarChart
              data={chartPoints}
              series={series}
              formatValue={(v) =>
                t("dashboard.mcpDaily.callsUnit", { count: formatInteger(Math.round(v)) as never })
              }
              height={240}
            />
          )}
        </CardContent>
      </Card>

      <Card className="min-w-0 gap-4 overflow-hidden py-5 lg:col-span-3">
        <CardHeader className="flex flex-row items-start justify-between gap-2 px-5 py-0">
          <div className="min-w-0 space-y-1">
            <CardTitle className="text-base font-semibold">
              {t("dashboard.mcpDaily.shareTitle")}
            </CardTitle>
            <CardDescription className="text-xs">
              {t("dashboard.mcpDaily.shareSubtitle", { total: formatInteger(grandTotal) })}
            </CardDescription>
          </div>
        </CardHeader>
        <CardContent className="px-5 py-0">
          {loading ? (
            <div className="space-y-3">
              {Array.from({ length: 4 }).map((_, i) => (
                <Skeleton key={i} className="h-10 w-full rounded-lg" />
              ))}
            </div>
          ) : serverTotals.length === 0 ? (
            <div className="flex h-[240px] items-center justify-center text-sm text-muted-foreground">
              {t("common.noData")}
            </div>
          ) : (
            <div className="space-y-3">
              {serverTotals.map((s) => {
                const pct = grandTotal > 0 ? (s.total / grandTotal) * 100 : 0;
                return (
                  <div key={s.key} className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2 text-xs">
                      <div className="flex min-w-0 items-center gap-2">
                        <span
                          className="size-2.5 shrink-0 rounded-xs"
                          style={{ backgroundColor: s.color }}
                        />
                        <span className="truncate font-medium text-foreground">{s.label}</span>
                      </div>
                      <div className="mono flex shrink-0 items-center gap-2 tabular-nums">
                        <span className="font-semibold text-foreground">
                          {formatInteger(s.total)}
                        </span>
                        <span className="w-11 text-end text-muted-foreground">
                          {pct.toFixed(1)}%
                        </span>
                      </div>
                    </div>
                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                      <div
                        className="h-full rounded-full transition-all"
                        style={{
                          width: `${Math.max(2, pct)}%`,
                          backgroundColor: s.color,
                        }}
                      />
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

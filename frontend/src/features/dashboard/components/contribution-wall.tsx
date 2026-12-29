import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useTheme } from "@/context/theme-provider";
import { money, type BillingDashboard } from "@/features/logs/api";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { formatInteger, formatTokens } from "../api";
import type { ContributionDayCell, WallMetric } from "../types";

interface ContributionWallProps {
  days: ContributionDayCell[];
  billing: BillingDashboard | null;
  loading?: boolean;
}

interface TooltipState {
  x: number;
  y: number;
  dateStr: string;
  data: ContributionDayCell | null;
}

interface GridCell {
  dateStr: string;
  weekIndex: number;
  dayOfWeek: number;
  data: ContributionDayCell | null;
}

const LIGHT_WALL_COLORS = ["#F1F5F9", "#CBD5E1", "#94A3B8", "#475569", "#1E293B"] as const;
const DARK_WALL_COLORS = ["#1E293B", "#334155", "#64748B", "#94A3B8", "#E2E8F0"] as const;

function toIsoDate(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function metricValue(cell: ContributionDayCell | null, metric: Exclude<WallMetric, "cost">): number {
  if (!cell) return 0;
  return cell[metric];
}

function quantileColor(value: number, maxVal: number, palette: readonly string[]): string {
  if (value <= 0 || maxVal <= 0) return palette[0] ?? "#F1F5F9";
  const ratio = value / maxVal;
  if (ratio < 0.2) return palette[1] ?? "#CBD5E1";
  if (ratio < 0.45) return palette[2] ?? "#94A3B8";
  if (ratio < 0.75) return palette[3] ?? "#475569";
  return palette[4] ?? "#1E293B";
}

export function ContributionWall({
  days,
  billing,
  loading = false,
}: ContributionWallProps) {
  const { t, i18n } = useTranslation();
  const { resolvedTheme } = useTheme();
  const wallColors = resolvedTheme === "dark" ? DARK_WALL_COLORS : LIGHT_WALL_COLORS;

  const [metric, setMetric] = useState<WallMetric>("totalTokens");
  const [tooltip, setTooltip] = useState<TooltipState | null>(null);

  const weekdayLabels = useMemo(() => {
    const fmt = new Intl.DateTimeFormat(i18n.language, { weekday: "short" });
    return [1, 3, 5].map((dayIdx) => ({
      idx: dayIdx,
      label: fmt.format(new Date(2023, 0, 1 + dayIdx)),
    }));
  }, [i18n.language]);

  const wallDesc: Record<WallMetric, string> = {
    totalTokens: t("dashboard.wall.descTotalTokens"),
    requestCount: t("dashboard.wall.descRequestCount"),
    cost: t("dashboard.wall.descCost"),
  };

  const currency =
    billing?.displayCurrency || billing?.wallCurrency || billing?.totals[0]?.currency || "";
  const billingDays = useMemo(
    () => new Map(billing?.days.map((day) => [day.date, day]) ?? []),
    [billing],
  );

  const { cells, monthTicks, maxMetric, rangeStart } = useMemo(() => {
    const byDate = new Map<string, ContributionDayCell>();
    for (const item of days) {
      byDate.set(item.date, item);
    }

    const today = billing?.today ? new Date(`${billing.today}T00:00:00`) : new Date();
    today.setHours(0, 0, 0, 0);

    const start = new Date(today);
    start.setDate(today.getDate() - 52 * 7 - today.getDay());
    const firstDay = new Date(today);
    firstDay.setDate(today.getDate() - 364);

    const builtCells: GridCell[] = [];
    const months: { weekIndex: number; label: string }[] = [];
    let prevMonth = -1;
    let peak = 0;

    for (let w = 0; w < 53; w += 1) {
      for (let d = 0; d < 7; d += 1) {
        const cur = new Date(start);
        cur.setDate(start.getDate() + w * 7 + d);
        if (cur > today) continue;

        const iso = toIsoDate(cur);
        const entry = byDate.get(iso) ?? null;
        const costDay = billingDays.get(iso);
        const cost = costDay?.wallAmount;
        const val = metric === "cost" ? Number(cost ?? 0) : metricValue(entry, metric);
        if (val > peak) peak = val;

        if (d === 0 && cur.getMonth() !== prevMonth) {
          prevMonth = cur.getMonth();
          months.push({
            weekIndex: w,
            label: cur.toLocaleDateString(i18n.language, { month: "short" }),
          });
        }

        builtCells.push({
          dateStr: iso,
          weekIndex: w,
          dayOfWeek: d,
          data: entry,
        });
      }
    }

    return {
      cells: builtCells,
      monthTicks: months,
      maxMetric: peak,
      rangeStart: toIsoDate(firstDay),
    };
  }, [days, metric, billingDays, billing?.today, i18n.language]);

  const cellSize = 12;
  const cellGap = 3;
  const step = cellSize + cellGap;
  const leftPad = 32;
  const topPad = 20;
  const svgWidth = leftPad + 53 * step + 8;
  const svgHeight = topPad + 7 * step + 6;
  const tickColor = resolvedTheme === "dark" ? "#94A3B8" : "#64748B";

  return (
    <div>
      <Card className="gap-4 py-4 sm:py-5">
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 px-4 py-0 sm:px-6">
          <div>
            <CardTitle className="text-base font-semibold">{t("dashboard.wall.title")}</CardTitle>
            <CardDescription className="text-xs">{wallDesc[metric]}</CardDescription>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Tabs
              value={metric}
              onValueChange={(v) => {
                setMetric(v as WallMetric);
              }}
            >
              <TabsList className="h-8">
                <TabsTrigger value="totalTokens" className="text-xs">
                  {t("dashboard.wall.tabTokens")}
                </TabsTrigger>
                <TabsTrigger value="requestCount" className="text-xs">
                  {t("dashboard.wall.tabRequests")}
                </TabsTrigger>
                <TabsTrigger value="cost" className="text-xs">
                  {t("dashboard.wall.tabCost")}
                </TabsTrigger>
              </TabsList>
            </Tabs>
          </div>
        </CardHeader>

        <CardContent className="px-4 py-0 sm:px-6">
          {loading ? (
            <Skeleton className="h-[154px] w-full rounded-lg" />
          ) : (
            <>
              <div className="overflow-x-auto pb-1">
                <svg
                  viewBox={`0 0 ${svgWidth} ${svgHeight}`}
                  width="100%"
                  style={{ minWidth: 740, display: "block" }}
                  role="img"
                  aria-label={
                    metric === "cost"
                      ? t("dashboard.wall.ariaCost", { currency })
                      : t("dashboard.wall.ariaTokens")
                  }
                >
                  {monthTicks.map((tick) => (
                    <text
                      key={`${tick.weekIndex}-${tick.label}`}
                      x={leftPad + tick.weekIndex * step}
                      y={12}
                      fontSize={10}
                      fill={tickColor}
                    >
                      {tick.label}
                    </text>
                  ))}

                  {weekdayLabels.map((item) => (
                    <text
                      key={item.idx}
                      x={0}
                      y={topPad + item.idx * step + 10}
                      fontSize={10}
                      fill={tickColor}
                    >
                      {item.label}
                    </text>
                  ))}

                  {cells.map((cell) => {
                    const costDay = billingDays.get(cell.dateStr);
                    const cost = costDay?.wallAmount;
                    const val =
                      metric === "cost" ? Number(cost ?? 0) : metricValue(cell.data, metric);
                    const unavailable = metric === "cost" && Boolean(costDay?.totals.length) && costDay?.wallAmount == null;
                    const fill = unavailable ? "var(--muted-foreground)" : quantileColor(val, maxMetric, wallColors);
                    return (
                      <rect
                        key={cell.dateStr}
                        x={leftPad + cell.weekIndex * step}
                        y={topPad + cell.dayOfWeek * step}
                        width={cellSize}
                        height={cellSize}
                        rx={2.5}
                        fill={fill}
                        fillOpacity={unavailable ? 0.35 : 1}
                        stroke={unavailable ? "var(--foreground)" : undefined}
                        strokeDasharray={unavailable ? "2 1" : undefined}
                        className="cursor-pointer transition-opacity hover:opacity-80"
                        onMouseEnter={(e) => {
                          setTooltip({
                            x: e.clientX,
                            y: e.clientY,
                            dateStr: cell.dateStr,
                            data: cell.data,
                          });
                        }}
                        onMouseMove={(e) => {
                          setTooltip({
                            x: e.clientX,
                            y: e.clientY,
                            dateStr: cell.dateStr,
                            data: cell.data,
                          });
                        }}
                        onMouseLeave={() => {
                          setTooltip(null);
                        }}
                      />
                    );
                  })}
                </svg>
              </div>

              <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span className="mono">
                  {t("dashboard.wall.range53Weeks", { start: rangeStart })}
                </span>
                <div className="flex items-center gap-1.5">
                  <span>{t("dashboard.wall.less")}</span>
                  {wallColors.map((color) => (
                    <span
                      key={color}
                      className="size-2.5 rounded-[2px]"
                      style={{ backgroundColor: color }}
                    />
                  ))}
                  <span>{t("dashboard.wall.more")}</span>
                </div>
              </div>
            </>
          )}
        </CardContent>
      </Card>

      {tooltip ? (
        <div
          className="pointer-events-none fixed z-50 max-w-64 rounded-lg border bg-popover px-3 py-2 text-xs text-popover-foreground shadow-lg"
          style={{
            left: Math.min(tooltip.x + 14, window.innerWidth - 230),
            top: Math.min(tooltip.y + 14, window.innerHeight - 160),
          }}
        >
          <div className="mono mb-1 font-semibold">{tooltip.dateStr}</div>
          {tooltip.dateStr < rangeStart ? (
            <div className="text-muted-foreground">{t("dashboard.wall.outOfRange")}</div>
          ) : metric === "totalTokens" ? (
            tooltip.data && tooltip.data.totalTokens > 0 ? (
              <div className="mono space-y-0.5 text-[11px]">
                <div>
                  {t("dashboard.wall.total")}: {formatTokens(tooltip.data.totalTokens)}
                </div>
                <div>
                  {t("dashboard.wall.input")}: {formatTokens(tooltip.data.inputTokens)}
                </div>
                <div>
                  {t("dashboard.wall.output")}: {formatTokens(tooltip.data.outputTokens)}
                </div>
                <div>
                  {t("dashboard.wall.cacheRate")}:{" "}
                  {tooltip.data.inputTokens > 0
                    ? `${Math.min(100, (tooltip.data.cacheReadTokens / tooltip.data.inputTokens) * 100).toFixed(1)}%`
                    : "0.0%"}
                </div>
              </div>
            ) : (
              <div className="text-[11px] text-muted-foreground">
                {t("dashboard.wall.noTokenUsage")}
              </div>
            )
          ) : metric === "requestCount" ? (
            tooltip.data && tooltip.data.requestCount > 0 ? (
              <div className="mono space-y-0.5 text-[11px]">
                <div>
                  {t("dashboard.wall.requests")}: {formatInteger(tooltip.data.requestCount)}
                </div>
                <div>
                  {t("dashboard.wall.successRate")}:{" "}
                  {typeof tooltip.data.successCount === "number"
                    ? `${Math.min(100, (tooltip.data.successCount / tooltip.data.requestCount) * 100).toFixed(1)}%`
                    : "—"}
                </div>
              </div>
            ) : (
              <div className="text-[11px] text-muted-foreground">
                {t("dashboard.wall.noRequestRecords")}
              </div>
            )
          ) : (
            (() => {
              const costDay = billingDays.get(tooltip.dateStr);
              if (!costDay || (costDay.totals.length === 0 && !costDay.wallAmount)) {
                return (
                  <div className="text-[11px] text-muted-foreground">
                    {t("dashboard.wall.noCostRecords")}
                  </div>
                );
              }
              const costText =
                costDay.wallAmount && currency
                  ? money(costDay.wallAmount, currency)
                  : costDay.totals.map((ct) => money(ct.amount, ct.currency)).join(" · ");
              return (
                <div className="mono text-[11px]">
                  {t("dashboard.wall.costAmount", { amount: costText || "—" })}
                  {costDay.wallAmount == null ? <div className="mt-1 font-sans text-amber-700 dark:text-amber-400">{t("monitoring.fx.unavailableDay")}</div> : null}
                </div>
              );
            })()
          )}
        </div>
      ) : null}
    </div>
  );
}

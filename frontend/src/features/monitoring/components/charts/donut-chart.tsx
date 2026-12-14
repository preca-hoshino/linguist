import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Pie, PieChart, Sector } from "recharts";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { ChartContainer, ChartTooltip, type ChartConfig } from "@/components/ui/chart";
import { useChartExpanded } from "../chart-context";
import { MonitoringTooltipCard } from "./chart-shared";

export interface DonutSlice {
  key: string;
  label: string;
  subLabel?: string;
  leading?: ReactNode;
  value: number;
  color: string;
  icon?: string;
  parentIcon?: string;
}

interface DonutChartProps {
  slices: DonutSlice[];
  centerLabel?: string;
  formatValue?: (v: number) => string;
}

export function DonutChart({
  slices,
  centerLabel,
  formatValue = (v) => v.toFixed(0),
}: DonutChartProps) {
  const { t } = useTranslation();
  const resolvedCenterLabel = centerLabel ?? t("monitoring.tooltipTotal");
  const isExpanded = useChartExpanded();
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);
  const [lockedKey, setLockedKey] = useState<string | null>(null);

  const positive = useMemo(
    () =>
      slices
        .filter((s) => s.value > 0)
        .map((s) => ({
          ...s,
          fill: s.color,
        })),
    [slices],
  );
  const total = useMemo(
    () => positive.reduce((acc, s) => acc + s.value, 0),
    [positive],
  );

  const chartConfig = useMemo<ChartConfig>(() => {
    const cfg: ChartConfig = {};
    for (const s of positive) {
      cfg[s.key] = { label: s.label, color: s.color };
    }
    return cfg;
  }, [positive]);

  const focusedKey = hoveredKey ?? lockedKey;
  const activeSlice = positive.find((s) => s.key === focusedKey);
  const activePct =
    activeSlice && total > 0 ? `${((activeSlice.value / total) * 100).toFixed(1)}%` : null;

  const boxSize = isExpanded ? 224 : 168;
  const innerR = isExpanded ? 72 : 52;
  const outerR = isExpanded ? 98 : 72;

  const toggleLock = (key: string) => {
    setLockedKey((prev) => (prev === key ? null : key));
  };

  return (
    <div
      className={cn(
        "grid grid-cols-1 items-center gap-4",
        isExpanded
          ? "sm:grid-cols-[224px_minmax(0,1fr)] gap-6"
          : "sm:grid-cols-[168px_minmax(0,1fr)]",
      )}
    >
      <div className="relative mx-auto shrink-0" style={{ width: boxSize, height: boxSize }}>
        <ChartContainer
          config={chartConfig}
          className="aspect-square"
          style={{ width: boxSize, height: boxSize }}
        >
          <PieChart>
            <ChartTooltip
              content={({ active, payload }) => {
                if (!active || payload.length === 0) return null;
                const item = payload[0]?.payload as (DonutSlice & { fill: string }) | undefined;
                if (!item) return null;
                const pct = total > 0 ? ((item.value / total) * 100).toFixed(1) : "0.0";
                return (
                  <MonitoringTooltipCard
                    rows={[
                      {
                        key: item.key,
                        label: item.label,
                        color: item.color,
                        value: item.value,
                        formatted: `${formatValue(item.value)} (${pct}%)`,
                      },
                    ]}
                  />
                );
              }}
            />
            <Pie
              data={positive}
              dataKey="value"
              nameKey="label"
              innerRadius={innerR}
              outerRadius={outerR}
              paddingAngle={positive.length > 1 ? 2 : 0}
              cornerRadius={4}
              strokeWidth={0}
              isAnimationActive={false}
              shape={(props) => {
                const payload = props.payload as (DonutSlice & { fill: string }) | undefined;
                const isActive = focusedKey !== null && payload?.key === focusedKey;
                const dimmed = focusedKey !== null && !isActive;
                return (
                  <Sector
                    {...props}
                    outerRadius={isActive ? props.outerRadius + 4 : props.outerRadius}
                    fill={payload?.fill ?? props.fill}
                    fillOpacity={dimmed ? 0.28 : 1}
                    className="cursor-pointer transition-all duration-150"
                  />
                );
              }}
              onMouseEnter={(_, idx) => {
                const target = positive[idx];
                if (target) setHoveredKey(target.key);
              }}
              onMouseLeave={() => {
                setHoveredKey(null);
              }}
              onClick={(_, idx) => {
                const target = positive[idx];
                if (target) toggleLock(target.key);
              }}
            />
          </PieChart>
        </ChartContainer>
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center px-4 text-center">
          <span
            className={cn(
              "truncate text-[11px] text-muted-foreground",
              isExpanded ? "max-w-[132px]" : "max-w-[92px]",
            )}
          >
            {activeSlice ? activeSlice.label : resolvedCenterLabel}
          </span>
          <span className={cn("mono font-semibold tabular-nums", isExpanded ? "text-lg" : "text-sm")}>
            {activeSlice ? formatValue(activeSlice.value) : formatValue(total)}
          </span>
          {activePct ? (
            <span className="mono text-[10px] text-muted-foreground tabular-nums">{activePct}</span>
          ) : null}
        </div>
      </div>

      <div
        className={cn(
          "grid min-w-0 grid-cols-1 gap-2 overflow-y-auto overflow-x-hidden pr-1",
          isExpanded ? "max-h-80" : "max-h-[268px]",
        )}
      >
        {positive.map((a) => {
          const pct = total > 0 ? ((a.value / total) * 100).toFixed(1) : "0.0";
          const isFocused = focusedKey === a.key;
          const isLocked = lockedKey === a.key;
          const showParentBadge = Boolean(a.parentIcon && a.parentIcon !== a.icon);

          if (a.leading) {
            return (
              <div
                key={a.key}
                className={cn(
                  "flex min-w-0 w-full items-center justify-between gap-3 rounded-lg border px-3 py-2 text-xs transition-colors",
                  isFocused
                    ? "border-primary/35 bg-muted/45"
                    : "border-border/60 bg-muted/20 hover:bg-muted/35",
                  lockedKey && !isFocused && "opacity-55",
                )}
                onMouseEnter={() => {
                  setHoveredKey(a.key);
                }}
                onMouseLeave={() => {
                  setHoveredKey(null);
                }}
              >
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  <span
                    className="h-8 w-1 shrink-0 rounded-full"
                    style={{ backgroundColor: a.color }}
                  />
                  <div className="min-w-0 flex-1">{a.leading}</div>
                </div>
                <button
                  type="button"
                  aria-pressed={isLocked}
                  onClick={() => {
                    toggleLock(a.key);
                  }}
                  className="flex shrink-0 items-center gap-2.5 rounded-md px-1.5 py-1 transition-colors hover:bg-muted/70"
                >
                  <span className="mono font-semibold text-foreground tabular-nums">
                    {formatValue(a.value)}
                  </span>
                  <span className="mono min-w-11 text-end text-muted-foreground tabular-nums">
                    {pct}%
                  </span>
                </button>
              </div>
            );
          }

          return (
            <button
              key={a.key}
              type="button"
              aria-pressed={isLocked}
              className={cn(
                "flex min-w-0 w-full items-center justify-between gap-3 rounded-lg border px-3 py-2 text-left text-xs transition-colors",
                isFocused
                  ? "border-border bg-muted font-medium"
                  : "border-border/50 bg-card/40 hover:bg-muted/50",
                lockedKey && !isFocused && "opacity-55",
              )}
              onMouseEnter={() => {
                setHoveredKey(a.key);
              }}
              onMouseLeave={() => {
                setHoveredKey(null);
              }}
              onClick={() => {
                toggleLock(a.key);
              }}
            >
              <span className="flex min-w-0 flex-1 items-center gap-2.5">
                <span
                  className="h-3.5 w-1 shrink-0 rounded-full"
                  style={{ backgroundColor: a.color }}
                />
                {a.icon ? (
                  <span className="relative flex size-7 shrink-0 items-center justify-center rounded-md border border-border/60 bg-background/60">
                    <LobeIcon slug={a.icon} label={a.label} size={16} />
                    {showParentBadge ? (
                      <span className="absolute -right-1 -bottom-1 flex size-3.5 items-center justify-center rounded-full border border-border bg-background shadow-xs">
                        <LobeIcon slug={a.parentIcon ?? ""} label={a.label} size={9} />
                      </span>
                    ) : null}
                  </span>
                ) : null}
                <span className="min-w-0 flex-1" title={a.label}>
                  <span className="block truncate font-medium text-foreground">{a.label}</span>
                  {a.subLabel ? (
                    <span className="mono block truncate text-[11px] font-normal text-muted-foreground">
                      {a.subLabel}
                    </span>
                  ) : null}
                </span>
              </span>
              <span className="flex shrink-0 items-center gap-2.5">
                <span className="mono font-medium text-foreground tabular-nums">
                  {formatValue(a.value)}
                </span>
                <span className="mono min-w-11 text-end text-muted-foreground tabular-nums">
                  {pct}%
                </span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

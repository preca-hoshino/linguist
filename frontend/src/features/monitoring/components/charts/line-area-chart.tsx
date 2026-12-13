import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Area,
  Brush,
  CartesianGrid,
  ComposedChart,
  Line,
  ReferenceLine,
  XAxis,
  YAxis,
} from "recharts";
import { ChartContainer, ChartTooltip, type ChartConfig } from "@/components/ui/chart";
import { useChartExpanded } from "../chart-context";
import {
  InteractiveChartLegend,
  MonitoringTooltipCard,
  type TooltipRowItem,
} from "./chart-shared";

export interface LineSeriesDef {
  key: string;
  label: string;
  color: string;
  area?: boolean;
  dashed?: boolean;
}

export interface LinePoint {
  label: string;
  values: Record<string, number>;
}

export interface LineReferenceDef {
  y: number;
  label?: string;
  color?: string;
}

interface LineAreaChartProps {
  data: LinePoint[];
  series: LineSeriesDef[];
  formatValue?: (v: number) => string;
  height?: number;
  syncId?: string;
  yDomain?: [number | "auto", number | "auto"];
  referenceLines?: LineReferenceDef[];
  showTotalInTooltip?: boolean;
}

export function LineAreaChart({
  data,
  series,
  formatValue = (v) => v.toFixed(1),
  height = 220,
  syncId,
  yDomain,
  referenceLines,
  showTotalInTooltip = false,
}: LineAreaChartProps) {
  const { t } = useTranslation();
  const isExpanded = useChartExpanded();
  const gradientPrefix = useId().replace(/:/g, "");
  const [hidden, setHidden] = useState<Set<string>>(() => new Set());
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);

  const effectiveHeight = isExpanded ? 420 : height;

  const chartConfig = useMemo<ChartConfig>(() => {
    const cfg: ChartConfig = {};
    for (const s of series) {
      cfg[s.key] = { label: s.label, color: s.color };
    }
    return cfg;
  }, [series]);

  const flatData = useMemo(
    () =>
      data.map((pt) => ({
        label: pt.label,
        ...pt.values,
      })),
    [data],
  );

  const visibleSeries = useMemo(
    () => series.filter((s) => !hidden.has(s.key)),
    [series, hidden],
  );

  const toggleSeries = (key: string) => {
    setHidden((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else if (next.size < series.length - 1) next.add(key);
      return next;
    });
  };

  const soloSeries = (key: string) => {
    setHidden((prev) => {
      const isAlreadySolo = prev.size === series.length - 1 && !prev.has(key);
      if (isAlreadySolo) return new Set();
      return new Set(series.filter((s) => s.key !== key).map((s) => s.key));
    });
  };

  const singlePoint = flatData.length <= 1;

  return (
    <div className="space-y-3">
      <ChartContainer
        config={chartConfig}
        className="w-full aspect-auto"
        style={{ height: effectiveHeight }}
      >
        <ComposedChart
          data={flatData}
          syncId={syncId}
          margin={{ top: 8, right: 10, left: 0, bottom: 0 }}
        >
          <defs>
            {visibleSeries
              .filter((s) => s.area)
              .map((s) => (
                <linearGradient
                  key={s.key}
                  id={`${gradientPrefix}-${s.key}`}
                  x1="0"
                  y1="0"
                  x2="0"
                  y2="1"
                >
                  <stop offset="5%" stopColor={s.color} stopOpacity={0.28} />
                  <stop offset="95%" stopColor={s.color} stopOpacity={0.02} />
                </linearGradient>
              ))}
          </defs>
          <CartesianGrid vertical={false} strokeDasharray="3 3" stroke="var(--border)" strokeOpacity={0.65} />
          <XAxis
            dataKey="label"
            tickLine={false}
            axisLine={false}
            tickMargin={8}
            minTickGap={28}
            padding={{ left: 6, right: 6 }}
            fontSize={11}
          />
          <YAxis
            tickLine={false}
            axisLine={false}
            width={56}
            fontSize={11}
            tickCount={5}
            domain={yDomain}
            tickFormatter={(v: number) => formatValue(v)}
          />
          {referenceLines?.map((ref, idx) => (
            <ReferenceLine
              key={`${ref.y}-${idx}`}
              y={ref.y}
              stroke={ref.color ?? "var(--muted-foreground)"}
              strokeDasharray="4 4"
              strokeOpacity={0.65}
              label={
                ref.label
                  ? {
                      value: ref.label,
                      position: "insideTopRight",
                      fontSize: 10,
                      fill: "var(--muted-foreground)",
                    }
                  : undefined
              }
            />
          ))}
          <ChartTooltip
            cursor={{ stroke: "var(--border)", strokeDasharray: "3 3", strokeWidth: 1.5 }}
            content={({ active, payload, label }) => {
              if (!active || payload.length === 0) return null;
              const rows: TooltipRowItem[] = [];
              for (const item of payload) {
                const key = String(item.dataKey ?? item.name ?? "");
                const s = series.find((def) => def.key === key);
                if (!s) continue;
                const num = typeof item.value === "number" ? item.value : Number(item.value);
                if (!Number.isFinite(num)) continue;
                rows.push({
                  key: s.key,
                  label: s.label,
                  color: s.color,
                  value: num,
                  formatted: formatValue(num),
                });
              }
              const sum = rows.reduce((acc, r) => acc + r.value, 0);
              return (
                <MonitoringTooltipCard
                  title={typeof label === "string" || typeof label === "number" ? String(label) : undefined}
                  rows={rows}
                  showTotal={showTotalInTooltip && rows.length > 1}
                  totalLabel={t("monitoring.tooltipTotal")}
                  totalFormatted={formatValue(sum)}
                />
              );
            }}
          />
          {visibleSeries.map((s) => {
            const dimmed = hoveredKey !== null && hoveredKey !== s.key;
            const emphasized = hoveredKey === s.key;
            const strokeOpacity = dimmed ? 0.2 : 1;
            const strokeWidth = emphasized ? 2.6 : 2;
            return s.area ? (
              <Area
                key={s.key}
                type="monotone"
                dataKey={s.key}
                name={s.key}
                stroke={s.color}
                strokeOpacity={strokeOpacity}
                fill={`url(#${gradientPrefix}-${s.key})`}
                fillOpacity={dimmed ? 0.25 : 1}
                strokeWidth={strokeWidth}
                strokeDasharray={s.dashed ? "5 4" : undefined}
                dot={singlePoint ? { r: 3.5, fill: s.color, strokeWidth: 0 } : false}
                activeDot={{ r: 4, fill: s.color, stroke: "var(--card)", strokeWidth: 2 }}
                isAnimationActive={false}
              />
            ) : (
              <Line
                key={s.key}
                type="monotone"
                dataKey={s.key}
                name={s.key}
                stroke={s.color}
                strokeOpacity={strokeOpacity}
                strokeWidth={strokeWidth}
                strokeDasharray={s.dashed ? "5 4" : undefined}
                dot={singlePoint ? { r: 3.5, fill: s.color, strokeWidth: 0 } : false}
                activeDot={{ r: 4, fill: s.color, stroke: "var(--card)", strokeWidth: 2 }}
                isAnimationActive={false}
              />
            );
          })}
          {isExpanded && flatData.length > 6 ? (
            <Brush
              dataKey="label"
              height={24}
              stroke="var(--border)"
              fill="var(--muted)"
              travellerWidth={8}
            />
          ) : null}
        </ComposedChart>
      </ChartContainer>

      {series.length > 1 ? (
        <InteractiveChartLegend
          items={series}
          hiddenKeys={hidden}
          highlightedKey={hoveredKey}
          onHighlight={setHoveredKey}
          onToggle={toggleSeries}
          onSolo={soloSeries}
        />
      ) : null}
    </div>
  );
}

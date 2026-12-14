import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bar, BarChart, Brush, CartesianGrid, XAxis, YAxis } from "recharts";
import { ChartContainer, ChartTooltip, type ChartConfig } from "@/components/ui/chart";
import { useChartExpanded } from "../chart-context";
import {
  InteractiveChartLegend,
  MonitoringTooltipCard,
  type TooltipRowItem,
} from "./chart-shared";

export interface StackedSeriesDef {
  key: string;
  label: string;
  color: string;
}

export interface StackedBarPoint {
  label: string;
  values: Record<string, number>;
}

interface StackedBarChartProps {
  data: StackedBarPoint[];
  series: StackedSeriesDef[];
  formatValue?: (v: number) => string;
  height?: number;
  showLegend?: boolean;
  allowDecimals?: boolean;
  highlightedKey?: string | null;
  syncId?: string;
}

export function StackedBarChart({
  data,
  series,
  formatValue = (v) => v.toFixed(0),
  height = 220,
  showLegend = true,
  allowDecimals = true,
  highlightedKey,
  syncId,
}: StackedBarChartProps) {
  const { t } = useTranslation();
  const isExpanded = useChartExpanded();
  const [internalHighlighted, setInternalHighlighted] = useState<string | null>(null);
  const [hidden, setHidden] = useState<Set<string>>(() => new Set());

  const highlighted = highlightedKey !== undefined ? highlightedKey : internalHighlighted;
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

  return (
    <div className="space-y-3">
      <ChartContainer
        config={chartConfig}
        className="w-full aspect-auto"
        style={{ height: effectiveHeight }}
      >
        <BarChart
          data={flatData}
          syncId={syncId}
          margin={{ top: 8, right: 10, left: 0, bottom: 0 }}
          barCategoryGap="22%"
        >
          <CartesianGrid vertical={false} strokeDasharray="3 3" stroke="var(--border)" strokeOpacity={0.65} />
          <XAxis
            dataKey="label"
            tickLine={false}
            axisLine={false}
            tickMargin={8}
            minTickGap={28}
            fontSize={11}
          />
          <YAxis
            tickLine={false}
            axisLine={false}
            width={56}
            fontSize={11}
            tickCount={5}
            allowDecimals={allowDecimals}
            tickFormatter={(v: number) => formatValue(v)}
          />
          <ChartTooltip
            cursor={{ fill: "var(--muted)", fillOpacity: 0.45 }}
            content={({ active, payload, label }) => {
              if (!active || payload.length === 0) return null;
              const rows: TooltipRowItem[] = [];
              for (const item of payload) {
                const key = String(item.dataKey ?? item.name ?? "");
                const s = series.find((def) => def.key === key);
                if (!s) continue;
                const num = typeof item.value === "number" ? item.value : Number(item.value);
                if (!Number.isFinite(num) || num <= 0) continue;
                rows.push({
                  key: s.key,
                  label: s.label,
                  color: s.color,
                  value: num,
                  formatted: formatValue(num),
                });
              }
              if (rows.length === 0) return null;
              rows.sort((a, b) => b.value - a.value);
              const total = rows.reduce((acc, r) => acc + r.value, 0);
              return (
                <MonitoringTooltipCard
                  title={typeof label === "string" || typeof label === "number" ? String(label) : undefined}
                  rows={rows}
                  showShare={rows.length > 1}
                  showTotal={rows.length > 1}
                  totalLabel={t("monitoring.tooltipTotal")}
                  totalFormatted={formatValue(total)}
                />
              );
            }}
          />
          {visibleSeries.map((s, idx) => {
            const isTop = idx === visibleSeries.length - 1;
            return (
              <Bar
                key={s.key}
                dataKey={s.key}
                name={s.key}
                stackId="stack"
                maxBarSize={38}
                fill={s.color}
                fillOpacity={highlighted && highlighted !== s.key ? 0.22 : 0.92}
                radius={isTop ? [3, 3, 0, 0] : [0, 0, 0, 0]}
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
        </BarChart>
      </ChartContainer>

      {showLegend && series.length > 1 ? (
        <InteractiveChartLegend
          items={series}
          hiddenKeys={hidden}
          highlightedKey={highlighted}
          onHighlight={(k) => {
            if (highlightedKey === undefined) setInternalHighlighted(k);
          }}
          onToggle={toggleSeries}
          onSolo={soloSeries}
        />
      ) : null}
    </div>
  );
}

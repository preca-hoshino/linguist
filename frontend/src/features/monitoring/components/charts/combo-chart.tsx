import { useMemo, useState } from "react";
import { Bar, Brush, CartesianGrid, ComposedChart, Line, XAxis, YAxis } from "recharts";
import { ChartContainer, ChartTooltip, type ChartConfig } from "@/components/ui/chart";
import { useChartExpanded } from "../chart-context";
import {
  InteractiveChartLegend,
  MonitoringTooltipCard,
  type ChartLegendItem,
  type TooltipRowItem,
} from "./chart-shared";

export interface ComboPoint {
  label: string;
  barValue: number;
  lineValue: number;
}

interface ComboChartProps {
  data: ComboPoint[];
  barLabel: string;
  lineLabel: string;
  barColor?: string;
  lineColor?: string;
  formatBar?: (v: number) => string;
  formatLine?: (v: number) => string;
  lineMax?: number;
  height?: number;
  syncId?: string;
}

export function ComboChart({
  data,
  barLabel,
  lineLabel,
  barColor = "oklch(0.75 0.14 22)",
  lineColor = "oklch(0.58 0.21 22)",
  formatBar = (v) => v.toFixed(0),
  formatLine = (v) => `${v.toFixed(1)}%`,
  lineMax,
  height = 220,
  syncId,
}: ComboChartProps) {
  const isExpanded = useChartExpanded();
  const [hidden, setHidden] = useState<Set<string>>(() => new Set());
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);

  const effectiveHeight = isExpanded ? 420 : height;

  const chartConfig = useMemo<ChartConfig>(
    () => ({
      barValue: { label: barLabel, color: barColor },
      lineValue: { label: lineLabel, color: lineColor },
    }),
    [barColor, barLabel, lineColor, lineLabel],
  );

  const legendItems = useMemo<ChartLegendItem[]>(
    () => [
      { key: "barValue", label: barLabel, color: barColor },
      { key: "lineValue", label: lineLabel, color: lineColor },
    ],
    [barColor, barLabel, lineColor, lineLabel],
  );

  const toggleSeries = (key: string) => {
    setHidden((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else if (next.size < 1) next.add(key);
      return next;
    });
  };

  const showBar = !hidden.has("barValue");
  const showLine = !hidden.has("lineValue");

  return (
    <div className="space-y-3">
      <ChartContainer
        config={chartConfig}
        className="w-full aspect-auto"
        style={{ height: effectiveHeight }}
      >
        <ComposedChart
          data={data}
          syncId={syncId}
          margin={{ top: 8, right: 8, left: 0, bottom: 0 }}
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
            yAxisId="left"
            tickLine={false}
            axisLine={false}
            width={50}
            fontSize={11}
            tickCount={5}
            tickFormatter={(v: number) => formatBar(v)}
          />
          <YAxis
            yAxisId="right"
            orientation="right"
            domain={lineMax !== undefined ? [0, lineMax] : ["auto", "auto"]}
            tickLine={false}
            axisLine={false}
            width={50}
            fontSize={11}
            tickCount={5}
            tickFormatter={(v: number) => formatLine(v)}
          />
          <ChartTooltip
            cursor={{ fill: "var(--muted)", fillOpacity: 0.45 }}
            content={({ active, payload, label }) => {
              if (!active || payload.length === 0) return null;
              const rows: TooltipRowItem[] = [];
              for (const item of payload) {
                const key = String(item.dataKey ?? item.name ?? "");
                const num = typeof item.value === "number" ? item.value : Number(item.value);
                if (!Number.isFinite(num)) continue;
                if (key === "barValue") {
                  rows.push({
                    key,
                    label: barLabel,
                    color: barColor,
                    value: num,
                    formatted: formatBar(num),
                  });
                } else if (key === "lineValue") {
                  rows.push({
                    key,
                    label: lineLabel,
                    color: lineColor,
                    value: num,
                    formatted: formatLine(num),
                  });
                }
              }
              return (
                <MonitoringTooltipCard
                  title={typeof label === "string" || typeof label === "number" ? String(label) : undefined}
                  rows={rows}
                />
              );
            }}
          />
          {showBar ? (
            <Bar
              yAxisId="left"
              dataKey="barValue"
              maxBarSize={32}
              fill={barColor}
              fillOpacity={hoveredKey === "lineValue" ? 0.25 : 0.85}
              radius={[3, 3, 0, 0]}
              isAnimationActive={false}
            />
          ) : null}
          {showLine ? (
            <Line
              yAxisId="right"
              type="monotone"
              dataKey="lineValue"
              stroke={lineColor}
              strokeOpacity={hoveredKey === "barValue" ? 0.25 : 1}
              strokeWidth={hoveredKey === "lineValue" ? 2.8 : 2.2}
              dot={data.length <= 1 ? { r: 3.5, fill: lineColor, strokeWidth: 0 } : false}
              activeDot={{ r: 4, fill: lineColor, stroke: "var(--card)", strokeWidth: 2 }}
              isAnimationActive={false}
            />
          ) : null}
          {isExpanded && data.length > 6 ? (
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

      <InteractiveChartLegend
        items={legendItems}
        hiddenKeys={hidden}
        highlightedKey={hoveredKey}
        onHighlight={setHoveredKey}
        onToggle={toggleSeries}
      />
    </div>
  );
}

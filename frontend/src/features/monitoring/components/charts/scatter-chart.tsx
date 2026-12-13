import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  CartesianGrid,
  ReferenceLine,
  Scatter,
  ScatterChart as RechartsScatterChart,
  XAxis,
  YAxis,
  ZAxis,
} from "recharts";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { ChartContainer, ChartTooltip, type ChartConfig } from "@/components/ui/chart";
import { useChartExpanded } from "../chart-context";
import { MonitoringTooltipCard } from "./chart-shared";

export interface ScatterPoint {
  key: string;
  label: string;
  subLabel?: string;
  icon?: string;
  x: number;
  y: number;
  size: number;
  color: string;
}

interface ScatterChartProps {
  points: ScatterPoint[];
  xLabel: string;
  yLabel: string;
  formatX?: (v: number) => string;
  formatY?: (v: number) => string;
  formatSize?: (v: number) => string;
  height?: number;
}

const scatterConfig: ChartConfig = {
  point: { label: "Model" },
};

function median(values: number[]): number | null {
  if (values.length < 2) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) return sorted[mid] ?? null;
  const left = sorted[mid - 1] ?? 0;
  const right = sorted[mid] ?? 0;
  return (left + right) / 2;
}

export function ScatterChart({
  points,
  xLabel,
  yLabel,
  formatX = (v) => `${Math.round(v)}ms`,
  formatY = (v) => `${v.toFixed(1)} t/s`,
  formatSize = (v) => `${Math.round(v)} req`,
  height = 240,
}: ScatterChartProps) {
  const { t } = useTranslation();
  const isExpanded = useChartExpanded();
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);
  const [lockedKey, setLockedKey] = useState<string | null>(null);

  const effectiveHeight = isExpanded ? 420 : height;
  const focusedKey = hoveredKey ?? lockedKey;

  const sortedPoints = useMemo(
    () => [...points].sort((a, b) => b.size - a.size),
    [points],
  );

  const maxZ = useMemo(
    () => points.reduce((acc, p) => Math.max(acc, p.size), 1),
    [points],
  );

  const medianX = useMemo(() => median(points.map((p) => p.x)), [points]);
  const medianY = useMemo(() => median(points.map((p) => p.y)), [points]);

  return (
    <div className="space-y-3">
      <ChartContainer
        config={scatterConfig}
        className="w-full aspect-auto"
        style={{ height: effectiveHeight }}
      >
        <RechartsScatterChart margin={{ top: 14, right: 16, bottom: 8, left: 0 }}>
          <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" strokeOpacity={0.65} />
          <XAxis
            type="number"
            dataKey="x"
            name={xLabel}
            tickLine={false}
            axisLine={false}
            fontSize={11}
            tickFormatter={(v: number) => formatX(v)}
          />
          <YAxis
            type="number"
            dataKey="y"
            name={yLabel}
            tickLine={false}
            axisLine={false}
            width={58}
            fontSize={11}
            tickFormatter={(v: number) => formatY(v)}
          />
          <ZAxis type="number" dataKey="size" domain={[0, maxZ]} range={[80, 520]} />
          {medianX !== null ? (
            <ReferenceLine
              x={medianX}
              stroke="var(--muted-foreground)"
              strokeDasharray="4 4"
              strokeOpacity={0.5}
            />
          ) : null}
          {medianY !== null ? (
            <ReferenceLine
              y={medianY}
              stroke="var(--muted-foreground)"
              strokeDasharray="4 4"
              strokeOpacity={0.5}
            />
          ) : null}
          <ChartTooltip
            cursor={{ strokeDasharray: "3 3", stroke: "var(--border)" }}
            content={({ active, payload }) => {
              if (!active || payload.length === 0) return null;
              const point = payload[0]?.payload as ScatterPoint | undefined;
              if (!point) return null;
              return (
                <MonitoringTooltipCard
                  title={point.subLabel ? `${point.label} · ${point.subLabel}` : point.label}
                  rows={[
                    {
                      key: "x",
                      label: xLabel,
                      color: point.color,
                      value: point.x,
                      formatted: formatX(point.x),
                    },
                    {
                      key: "y",
                      label: yLabel,
                      color: point.color,
                      value: point.y,
                      formatted: formatY(point.y),
                    },
                    {
                      key: "size",
                      label: t("monitoring.requestsLabel"),
                      color: "var(--muted-foreground)",
                      value: point.size,
                      formatted: formatSize(point.size),
                    },
                  ]}
                />
              );
            }}
          />
          <Scatter
            data={sortedPoints}
            isAnimationActive={false}
            shape={(props: unknown) => {
              const p = props as {
                cx?: number;
                cy?: number;
                payload?: ScatterPoint;
              };
              const point = p.payload;
              const baseR = point ? 6 + Math.sqrt(point.size / maxZ) * 10 : 7;
              const isFocused = focusedKey !== null && point?.key === focusedKey;
              const dimmed = focusedKey !== null && !isFocused;
              return (
                <circle
                  cx={p.cx}
                  cy={p.cy}
                  r={isFocused ? baseR + 2.5 : baseR}
                  fill={point?.color ?? "var(--chart-1)"}
                  fillOpacity={dimmed ? 0.22 : isFocused ? 0.95 : 0.78}
                  stroke={isFocused ? "var(--foreground)" : "var(--card)"}
                  strokeWidth={isFocused ? 2 : 1.5}
                  className="cursor-pointer transition-all duration-150"
                  onMouseEnter={() => {
                    if (point) setHoveredKey(point.key);
                  }}
                  onMouseLeave={() => {
                    setHoveredKey(null);
                  }}
                  onClick={() => {
                    if (point) {
                      setLockedKey((prev) => (prev === point.key ? null : point.key));
                    }
                  }}
                />
              );
            }}
          />
        </RechartsScatterChart>
      </ChartContainer>

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap gap-1.5">
          {points.map((pt) => {
            const isFocused = focusedKey === pt.key;
            const isLocked = lockedKey === pt.key;
            return (
              <button
                key={pt.key}
                type="button"
                aria-pressed={isLocked}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-[11px] transition-colors",
                  isFocused ? "border-foreground/30 bg-muted font-medium" : "bg-muted/40 hover:bg-muted",
                  lockedKey && !isFocused && "opacity-50",
                )}
                onMouseEnter={() => {
                  setHoveredKey(pt.key);
                }}
                onMouseLeave={() => {
                  setHoveredKey(null);
                }}
                onClick={() => {
                  setLockedKey((prev) => (prev === pt.key ? null : pt.key));
                }}
              >
                <span className="size-2 shrink-0 rounded-full" style={{ backgroundColor: pt.color }} />
                {pt.icon ? <LobeIcon slug={pt.icon} label={pt.label} size={13} /> : null}
                <span className="max-w-28 truncate">{pt.label}</span>
              </button>
            );
          })}
        </div>
        <p className="text-[11px] text-muted-foreground">
          {t("monitoring.quadrantHint", { x: xLabel, y: yLabel })}
        </p>
      </div>
    </div>
  );
}

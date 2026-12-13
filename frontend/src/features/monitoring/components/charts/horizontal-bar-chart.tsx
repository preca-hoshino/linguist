import { useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useChartExpanded } from "../chart-context";

export interface HorizontalBarItem {
  key: string;
  label: string;
  leading?: ReactNode;
  value: number;
  subLabel?: string;
  color: string;
}

interface HorizontalBarChartProps {
  items: HorizontalBarItem[];
  formatValue?: (v: number) => string;
  maxValue?: number;
  showRank?: boolean;
  showShare?: boolean;
}

function rankBadgeClass(idx: number): string {
  if (idx === 0) {
    return "border-amber-500/40 bg-amber-500/12 text-amber-600 dark:text-amber-400";
  }
  if (idx === 1) {
    return "border-slate-400/40 bg-slate-500/12 text-slate-600 dark:text-slate-300";
  }
  if (idx === 2) {
    return "border-orange-500/35 bg-orange-500/10 text-orange-600 dark:text-orange-400";
  }
  return "border-border/70 bg-muted/60 text-muted-foreground";
}

function RankBadge({ index, compact = false }: { index: number; compact?: boolean }) {
  return (
    <span
      className={cn(
        "mono inline-flex shrink-0 items-center justify-center rounded-md border font-bold tabular-nums",
        compact ? "h-5 min-w-6 px-1 text-[10px]" : "h-6 min-w-7 px-1.5 text-[11px]",
        rankBadgeClass(index),
      )}
    >
      #{index + 1}
    </span>
  );
}

export function HorizontalBarChart({
  items,
  formatValue = (v) => v.toFixed(2),
  maxValue,
  showRank = false,
  showShare = false,
}: HorizontalBarChartProps) {
  const isExpanded = useChartExpanded();
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);

  const computedMax = maxValue ?? (items.reduce((m, item) => Math.max(m, item.value), 0) || 1);
  const total = items.reduce((acc, item) => acc + Math.max(0, item.value), 0);

  return (
    <div
      className={cn(
        "overflow-y-auto",
        isExpanded ? "max-h-[68vh] space-y-3 pr-2" : "max-h-[360px] space-y-2.5 pr-1.5",
      )}
    >
      {items.map((item, idx) => {
        const clampedVal = Math.max(0, item.value);
        const ratio =
          showShare && maxValue === undefined
            ? total > 0
              ? clampedVal / total
              : 0
            : clampedVal / computedMax;
        const pct = item.value <= 0 ? 0 : Math.max(1.5, Math.min(100, ratio * 100));
        const sharePct = total > 0 ? ((clampedVal / total) * 100).toFixed(1) : "0.0";
        const isHovered = hoveredKey === item.key;
        const dimmed = hoveredKey !== null && !isHovered;

        if (item.leading) {
          return (
            <div
              key={item.key}
              className={cn(
                "space-y-2 rounded-lg border bg-muted/20 px-3 py-2.5 transition-all hover:bg-muted/35",
                isHovered && "border-primary/35 bg-muted/45",
                dimmed && "opacity-65",
              )}
              onMouseEnter={() => {
                setHoveredKey(item.key);
              }}
              onMouseLeave={() => {
                setHoveredKey(null);
              }}
            >
              <div className="flex items-center justify-between gap-3">
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  {showRank ? <RankBadge index={idx} /> : null}
                  <div className="min-w-0 flex-1">{item.leading}</div>
                </div>
                <div className="mono shrink-0 text-end">
                  <div className="text-xs font-semibold tabular-nums text-foreground">
                    {formatValue(item.value)}
                  </div>
                  {item.subLabel ? (
                    <div className="text-[11px] tabular-nums text-muted-foreground">
                      {item.subLabel}
                    </div>
                  ) : null}
                </div>
              </div>
              <div className="flex items-center gap-2.5">
                <div className="h-1.5 min-w-0 flex-1 overflow-hidden rounded-full bg-muted">
                  <div
                    className="h-full rounded-full transition-all duration-300"
                    style={{
                      width: `${pct.toFixed(1)}%`,
                      backgroundColor: item.color,
                      opacity: isHovered ? 1 : 0.88,
                    }}
                  />
                </div>
                {showShare ? (
                  <span className="mono w-11 shrink-0 text-end text-[11px] font-medium text-muted-foreground tabular-nums">
                    {sharePct}%
                  </span>
                ) : null}
              </div>
            </div>
          );
        }

        return (
          <Tooltip key={item.key}>
            <TooltipTrigger asChild>
              <div
                className={cn(
                  "space-y-1.5 rounded-md px-2 py-1 transition-all",
                  isHovered && "bg-muted/60",
                  dimmed && "opacity-60",
                )}
                onMouseEnter={() => {
                  setHoveredKey(item.key);
                }}
                onMouseLeave={() => {
                  setHoveredKey(null);
                }}
              >
                <div className="flex items-center justify-between gap-3 text-xs">
                  <div className="flex min-w-0 items-center gap-2">
                    {showRank ? <RankBadge index={idx} compact /> : null}
                    <span className="truncate font-medium text-foreground" title={item.label}>
                      {item.label}
                    </span>
                  </div>
                  <span className="mono shrink-0 font-semibold tabular-nums">
                    {formatValue(item.value)}
                    {item.subLabel ? (
                      <span className="font-normal text-muted-foreground"> · {item.subLabel}</span>
                    ) : null}
                  </span>
                </div>
                <div className="flex items-center gap-2.5">
                  <div className="h-2 min-w-0 flex-1 overflow-hidden rounded-full bg-muted">
                    <div
                      className="h-full rounded-full transition-all duration-300"
                      style={{
                        width: `${pct.toFixed(1)}%`,
                        backgroundColor: item.color,
                        opacity: isHovered ? 1 : 0.88,
                      }}
                    />
                  </div>
                  {showShare ? (
                    <span className="mono w-11 shrink-0 text-end text-[11px] font-medium text-muted-foreground tabular-nums">
                      {sharePct}%
                    </span>
                  ) : null}
                </div>
              </div>
            </TooltipTrigger>
            <TooltipContent side="top" className="text-xs">
              <div className="font-medium">{item.label}</div>
              <div className="mono mt-0.5 text-[11px] text-muted-foreground">
                {formatValue(item.value)}
                {showShare ? ` · ${sharePct}%` : ""}
                {item.subLabel ? ` · ${item.subLabel}` : ""}
              </div>
            </TooltipContent>
          </Tooltip>
        );
      })}
    </div>
  );
}

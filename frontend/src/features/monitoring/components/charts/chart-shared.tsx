import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

export interface ChartLegendItem {
  key: string;
  label: string;
  color: string;
  dashed?: boolean;
}

interface InteractiveChartLegendProps {
  items: ChartLegendItem[];
  hiddenKeys?: ReadonlySet<string>;
  highlightedKey?: string | null;
  onHighlight?: (key: string | null) => void;
  onToggle?: (key: string) => void;
  onSolo?: (key: string) => void;
}

export function InteractiveChartLegend({
  items,
  hiddenKeys,
  highlightedKey = null,
  onHighlight,
  onToggle,
  onSolo,
}: InteractiveChartLegendProps) {
  if (items.length === 0) return null;

  return (
    <div className="flex flex-wrap gap-1.5">
      {items.map((item) => {
        const isHidden = hiddenKeys?.has(item.key) ?? false;
        const isHighlighted = highlightedKey === item.key;

        return (
          <button
            key={item.key}
            type="button"
            aria-pressed={!isHidden}
            onMouseEnter={() => {
              if (!isHidden) onHighlight?.(item.key);
            }}
            onMouseLeave={() => {
              onHighlight?.(null);
            }}
            onClick={(e) => {
              if (e.altKey && onSolo) {
                onSolo(item.key);
              } else {
                onToggle?.(item.key);
              }
            }}
            onDoubleClick={() => {
              onSolo?.(item.key);
            }}
            className={cn(
              "inline-flex h-9 max-w-full items-center gap-2 rounded-lg px-3 text-xs font-medium transition-colors",
              isHidden
                ? "bg-transparent text-muted-foreground line-through decoration-muted-foreground/50 opacity-55 hover:bg-muted/40 hover:opacity-80"
                : isHighlighted
                  ? "bg-accent text-foreground"
                  : "bg-muted/40 text-foreground/90 hover:bg-accent hover:text-foreground",
            )}
          >
            {item.dashed ? (
              <span
                className="inline-block w-3 border-t-2 border-dashed"
                style={{ borderColor: item.color }}
              />
            ) : (
              <span
                className="size-2 shrink-0 rounded-[2px]"
                style={{ backgroundColor: item.color }}
              />
            )}
            <span className="max-w-36 truncate">{item.label}</span>
          </button>
        );
      })}
    </div>
  );
}

export interface TooltipRowItem {
  key: string;
  label: string;
  color: string;
  value: number;
  formatted: string;
}

interface MonitoringTooltipCardProps {
  title?: string;
  rows: TooltipRowItem[];
  showTotal?: boolean;
  totalFormatted?: string;
  totalLabel?: string;
  showShare?: boolean;
}

export function MonitoringTooltipCard({
  title,
  rows,
  showTotal = false,
  totalFormatted,
  totalLabel,
  showShare = false,
}: MonitoringTooltipCardProps) {
  const { t } = useTranslation();
  const resolvedTotalLabel = totalLabel ?? t("monitoring.tooltipTotal");
  if (rows.length === 0) return null;

  const totalValue = rows.reduce((sum, r) => sum + (Number.isFinite(r.value) ? r.value : 0), 0);

  return (
    <div className="grid min-w-44 max-w-72 gap-1.5 rounded-lg border border-border/60 bg-popover/95 px-3 py-2 text-xs text-popover-foreground shadow-lg backdrop-blur-xs">
      {title ? <div className="mono border-b border-border/50 pb-1 font-medium">{title}</div> : null}
      <div className="grid gap-1">
        {rows.map((row) => {
          const share =
            showShare && totalValue > 0 ? `${((row.value / totalValue) * 100).toFixed(1)}%` : null;
          return (
            <div key={row.key} className="flex items-center justify-between gap-4">
              <div className="flex min-w-0 items-center gap-1.5">
                <span
                  className="size-2 shrink-0 rounded-[2px]"
                  style={{ backgroundColor: row.color }}
                />
                <span className="truncate text-muted-foreground">{row.label}</span>
              </div>
              <div className="mono flex shrink-0 items-baseline gap-1.5 font-medium tabular-nums">
                <span>{row.formatted}</span>
                {share ? <span className="text-[10px] text-muted-foreground">({share})</span> : null}
              </div>
            </div>
          );
        })}
      </div>
      {showTotal && totalFormatted ? (
        <div className="mono flex items-center justify-between gap-4 border-t border-border/50 pt-1 font-semibold tabular-nums">
          <span className="text-muted-foreground">{resolvedTotalLabel}</span>
          <span>{totalFormatted}</span>
        </div>
      ) : null}
    </div>
  );
}

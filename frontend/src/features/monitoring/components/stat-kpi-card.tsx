import type { ReactNode } from "react";
import { HelpCircle } from "lucide-react";
import { cn } from "@/lib/utils";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export type StatTone = "default" | "green" | "blue" | "amber" | "red";

const VALUE_TONE_CLASS: Record<StatTone, string> = {
  default: "text-foreground",
  blue: "text-foreground",
  green: "text-foreground",
  amber: "text-amber-600 dark:text-amber-400",
  red: "text-rose-600 dark:text-rose-400",
};

const PROGRESS_TONE_CLASS: Record<StatTone, string> = {
  default: "bg-foreground/75",
  blue: "bg-blue-500 dark:bg-blue-400",
  green: "bg-emerald-500 dark:bg-emerald-400",
  amber: "bg-amber-500 dark:bg-amber-400",
  red: "bg-rose-500 dark:bg-rose-400",
};

export interface StatSplitItem {
  label: string;
  value: string;
  title?: string;
}

export interface StatProgressInfo {
  value: number;
  leftLabel?: ReactNode;
  rightLabel?: ReactNode;
  tone?: StatTone;
}

interface StatKpiCardProps {
  title: string;
  value: string;
  unit?: string;
  exactValue?: string;
  prefix?: ReactNode;
  subValue?: string;
  splitItems?: StatSplitItem[];
  progress?: StatProgressInfo;
  icon?: ReactNode;
  helpText?: string;
  tone?: StatTone;
  loading?: boolean;
}

export function StatKpiCard({
  title,
  value,
  unit,
  exactValue,
  prefix,
  subValue,
  splitItems,
  progress,
  icon,
  helpText,
  tone = "default",
  loading = false,
}: StatKpiCardProps) {
  if (loading) {
    return (
      <Card className="gap-4 py-4 sm:py-5">
        <CardHeader className="flex flex-row items-center justify-between space-y-0 px-4 py-0 sm:px-6">
          <CardTitle className="text-sm font-medium text-muted-foreground">{title}</CardTitle>
          {icon}
        </CardHeader>
        <CardContent className="px-4 py-0 sm:px-6">
          <Skeleton className="h-9 w-28" />
          <Skeleton className="mt-4 h-5 w-44" />
        </CardContent>
      </Card>
    );
  }

  const numberNode = (
    <div className="inline-flex items-baseline gap-1.5">
      {prefix}
      <span
        className={cn(
          "mono text-3xl font-bold tracking-tight tabular-nums",
          VALUE_TONE_CLASS[tone],
        )}
      >
        {value}
      </span>
      {unit ? (
        <span className="mono text-lg font-medium text-muted-foreground">{unit}</span>
      ) : null}
    </div>
  );

  return (
    <Card className="gap-4 py-4 sm:py-5">
      <CardHeader className="flex flex-row items-center justify-between space-y-0 px-4 py-0 sm:px-6">
        <div className="flex min-w-0 items-center gap-1.5">
          <CardTitle className="truncate text-sm font-medium text-muted-foreground">
            {title}
          </CardTitle>
          {helpText ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  className="shrink-0 text-muted-foreground/75 transition-colors hover:text-foreground"
                  aria-label={helpText}
                >
                  <HelpCircle className="size-3.5" />
                </button>
              </TooltipTrigger>
              <TooltipContent className="max-w-xs">{helpText}</TooltipContent>
            </Tooltip>
          ) : null}
        </div>
        {icon ? <span className="shrink-0 text-muted-foreground">{icon}</span> : null}
      </CardHeader>

      <CardContent className="px-4 py-0 sm:px-6">
        {exactValue ? (
          <Tooltip>
            <TooltipTrigger asChild>
              <div className="inline-block cursor-default">{numberNode}</div>
            </TooltipTrigger>
            <TooltipContent className="mono">{exactValue}</TooltipContent>
          </Tooltip>
        ) : (
          numberNode
        )}

        {splitItems && splitItems.length > 0 ? (
          <div className="mt-4 flex items-center gap-3.5 text-left">
            {splitItems.map((item, idx) => (
              <div key={item.label} className="contents">
                {idx > 0 ? <div className="h-6 w-px shrink-0 bg-border" /> : null}
                <div className="flex min-w-0 flex-col gap-0.5 leading-tight" title={item.title}>
                  <span className="truncate text-[10px] text-muted-foreground">{item.label}</span>
                  <span className="mono truncate text-sm font-medium tabular-nums">{item.value}</span>
                </div>
              </div>
            ))}
          </div>
        ) : progress ? (
          <div className="mt-4 flex flex-col gap-1.5">
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
              <div
                className={cn(
                  "h-full rounded-full transition-all duration-300",
                  PROGRESS_TONE_CLASS[progress.tone ?? tone],
                )}
                style={{
                  width: `${Math.max(0, Math.min(100, progress.value)).toFixed(1)}%`,
                }}
              />
            </div>
            {progress.leftLabel || progress.rightLabel ? (
              <div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span className="truncate">{progress.leftLabel}</span>
                <span className="shrink-0">{progress.rightLabel}</span>
              </div>
            ) : null}
          </div>
        ) : subValue ? (
          <p className="mono mt-4 truncate text-xs text-muted-foreground" title={subValue}>
            {subValue}
          </p>
        ) : null}
      </CardContent>
    </Card>
  );
}

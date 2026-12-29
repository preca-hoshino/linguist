import type { ReactNode } from "react";
import { BarChart3, HelpCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

interface ChartCardProps {
  title: string;
  description?: string;
  helpText?: string;
  controls?: ReactNode;
  empty?: boolean;
  emptyText?: string;
  loading?: boolean;
  fullWidth?: boolean;
  span?: 1 | 2 | 3;
  className?: string;
  children: ReactNode;
}

export function ChartCard({
  title,
  description,
  helpText,
  controls,
  empty = false,
  emptyText,
  loading = false,
  fullWidth = false,
  span,
  className,
  children,
}: ChartCardProps) {
  const { t } = useTranslation();

  const spanClass =
    fullWidth || span === 3 ? "col-span-full" : span === 2 ? "md:col-span-2" : "";

  const tip = helpText ?? description;
  const resolvedEmpty = emptyText ?? t("monitoring.emptyChart");

  return (
    <Card className={cn("group min-w-0 gap-4 overflow-hidden py-5", spanClass, className)}>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-2 px-5 py-0">
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-1.5">
            <CardTitle className={cn("font-semibold", fullWidth ? "text-base" : "text-sm")}>
              {title}
            </CardTitle>
            {tip ? (
              <Tooltip>
                <TooltipTrigger asChild>
                  <button
                    type="button"
                    className="shrink-0 text-muted-foreground/75 transition-colors hover:text-foreground"
                    aria-label={tip}
                  >
                    <HelpCircle className="size-3.5" />
                  </button>
                </TooltipTrigger>
                <TooltipContent className="max-w-xs">{tip}</TooltipContent>
              </Tooltip>
            ) : null}
          </div>
          {description ? (
            <CardDescription className="text-xs">{description}</CardDescription>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">{controls}</div>
      </CardHeader>

      <CardContent className="px-5 py-0">
        {loading ? (
          <Skeleton className={cn("w-full rounded-lg", fullWidth ? "h-[240px]" : "h-[220px]")} />
        ) : empty ? (
          <div
            className={cn(
              "flex flex-col items-center justify-center gap-2 rounded-lg border border-dashed text-sm text-muted-foreground",
              fullWidth ? "h-[240px]" : "h-[220px]",
            )}
          >
            <BarChart3 className="size-5 opacity-40" />
            <span>{resolvedEmpty}</span>
          </div>
        ) : (
          children
        )}
      </CardContent>
    </Card>
  );
}

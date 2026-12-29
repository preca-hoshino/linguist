import { useState, type ReactNode } from "react";
import { BarChart3, HelpCircle, Maximize2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { ChartCardContext } from "./chart-context";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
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
  expandable?: boolean;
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
  expandable = true,
  className,
  children,
}: ChartCardProps) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);

  const spanClass =
    fullWidth || span === 3 ? "col-span-full" : span === 2 ? "md:col-span-2" : "";

  const tip = helpText ?? description;
  const resolvedEmpty = emptyText ?? t("monitoring.emptyChart");

  return (
    <>
      <Card className={cn("group/chart min-w-0 gap-4 overflow-hidden py-5", spanClass, className)}>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-5 py-0">
          <div className="min-w-0">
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
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {controls}
            {expandable && !loading && !empty ? (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="rounded-lg text-muted-foreground transition-opacity [@media(hover:hover)]:opacity-0 group-hover/chart:opacity-100 focus-visible:opacity-100"
                title={t("monitoring.expandChart")}
                aria-label={`${t("monitoring.expandChart")} ${title}`}
                onClick={() => {
                  setExpanded(true);
                }}
              >
                <Maximize2 className="size-4" />
              </Button>
            ) : null}
          </div>
          {description ? (
            <CardDescription className="w-full text-xs">{description}</CardDescription>
          ) : null}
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
            <ChartCardContext value={{ isExpanded: false }}>{children}</ChartCardContext>
          )}
        </CardContent>
      </Card>

      {expanded ? (
        <Dialog open={expanded} onOpenChange={setExpanded}>
          <DialogContent className="max-h-[90vh] w-[92vw] max-w-[92vw] overflow-y-auto sm:max-w-5xl">
            <DialogHeader className="flex flex-row flex-wrap items-start justify-between gap-3 pe-10 text-start">
              <div className="min-w-0">
                <DialogTitle className="flex items-center gap-2">
                  <BarChart3 aria-hidden="true" className="size-5 shrink-0 text-muted-foreground" />
                  {title}
                </DialogTitle>
                {tip ? <DialogDescription className="mt-1">{tip}</DialogDescription> : null}
              </div>
              {controls ? <div className="flex flex-wrap items-center gap-1.5">{controls}</div> : null}
            </DialogHeader>
            <div className="pt-2">
              <ChartCardContext value={{ isExpanded: true }}>{children}</ChartCardContext>
            </div>
          </DialogContent>
        </Dialog>
      ) : null}
    </>
  );
}

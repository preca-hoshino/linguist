import { Globe } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { MODEL_TYPE_LIST, MODEL_TYPE_META, normalizeModelType } from "../model-types";
import type { ModelType } from "../types";

export function ModelTypeBadge({
  type,
  compact = false,
  showEndpoint = false,
  className,
}: {
  type: ModelType | null | undefined;
  compact?: boolean;
  showEndpoint?: boolean;
  className?: string;
}) {
  const { t } = useTranslation();
  if (!type) {
    return (
      <span
        className={cn(
          "inline-flex items-center gap-1.5 font-normal whitespace-nowrap text-muted-foreground",
          compact ? "text-[11px]" : "text-xs",
          className,
        )}
      >
        <Globe className={compact ? "size-3 shrink-0" : "size-3.5 shrink-0"} />
        <span>{t("catalogExtras.modelTypes.globalShort")}</span>
      </span>
    );
  }
  const normalized = normalizeModelType(type);
  const meta = MODEL_TYPE_META[normalized];
  const Icon = meta.icon;
  const label = compact
    ? t(`catalogExtras.modelTypes.short.${normalized}` as never)
    : t(`catalogExtras.modelTypes.labels.${normalized}` as never);

  const inline = (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 font-medium whitespace-nowrap",
        meta.textClass,
        compact ? "text-[11px]" : "text-xs",
        className,
      )}
    >
      <Icon className={compact ? "size-3 shrink-0" : "size-3.5 shrink-0"} />
      <span className="truncate">{label}</span>
      {showEndpoint ? (
        <span className="mono text-[11px] font-normal text-muted-foreground">
          {meta.endpointSuffix}
        </span>
      ) : null}
    </span>
  );

  if (normalized === "image") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>{inline}</TooltipTrigger>
        <TooltipContent side="top" className="text-xs">
          <div className="font-medium">
            {t(`catalogExtras.modelTypes.full.${normalized}` as never)}
          </div>
          <div className="mono text-[11px] opacity-80">
            POST /model/&#123;project&#125;{meta.endpointSuffix}
          </div>
        </TooltipContent>
      </Tooltip>
    );
  }
  return inline;
}

interface ModelTypeHorizontalTabsProps {
  value: ModelType | null;
  onChange: (next: ModelType | null) => void;
  includeGlobal?: boolean;
  disabled?: boolean;
  className?: string;
}

export function ModelTypeHorizontalTabs({
  value,
  onChange,
  includeGlobal = false,
  disabled = false,
  className,
}: ModelTypeHorizontalTabsProps) {
  const { t } = useTranslation();

  return (
    <div
      role="tablist"
      aria-label={t("catalog.columns.modelType")}
      className={cn(
        "flex w-full items-center gap-1 overflow-x-auto rounded-lg border border-border/80 bg-muted/40 p-1",
        className,
      )}
    >
      {includeGlobal ? (
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              role="tab"
              aria-selected={value === null}
              disabled={disabled}
              onClick={() => {
                onChange(null);
              }}
              className={cn(
                "inline-flex shrink-0 flex-1 items-center justify-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-medium whitespace-nowrap transition-all focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                value === null
                  ? "bg-background text-foreground shadow-xs ring-1 ring-border/70"
                  : "text-muted-foreground hover:bg-background/60 hover:text-foreground",
                disabled && "cursor-not-allowed opacity-60",
              )}
            >
              <Globe className="size-3.5 shrink-0" />
              <span>{t("catalogExtras.modelTypes.globalShort")}</span>
            </button>
          </TooltipTrigger>
          <TooltipContent side="bottom" className="text-xs">
            {t("catalogExtras.modelTypes.globalHint")}
          </TooltipContent>
        </Tooltip>
      ) : null}

      {MODEL_TYPE_LIST.map((mt) => {
        const meta = MODEL_TYPE_META[mt];
        const Icon = meta.icon;
        const active = value === mt;
        return (
          <Tooltip key={mt}>
            <TooltipTrigger asChild>
              <button
                type="button"
                role="tab"
                aria-selected={active}
                disabled={disabled}
                onClick={() => {
                  onChange(mt);
                }}
                className={cn(
                  "inline-flex shrink-0 flex-1 items-center justify-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-medium whitespace-nowrap transition-all focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                  active
                    ? "bg-background text-foreground shadow-xs ring-1 ring-border/70"
                    : "text-muted-foreground hover:bg-background/60 hover:text-foreground",
                  disabled && "cursor-not-allowed opacity-60",
                )}
              >
                <Icon className={cn("size-3.5 shrink-0", active && meta.textClass)} />
                <span>{t(`catalogExtras.modelTypes.labels.${mt}` as never)}</span>
              </button>
            </TooltipTrigger>
            <TooltipContent side="bottom" className="text-xs">
              <div className="font-medium">
                {t(`catalogExtras.modelTypes.full.${mt}` as never)}
              </div>
              <div className="mono text-[11px] opacity-80">
                POST /model/&#123;project&#125;{meta.endpointSuffix}
              </div>
            </TooltipContent>
          </Tooltip>
        );
      })}
    </div>
  );
}

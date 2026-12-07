import { Link } from "react-router";
import { Code2, Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { ScriptSummaryItem } from "../types";

export function ShortHashBadge({ id }: { id: string }) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      className="group mono -ms-1.5 inline-flex items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted/80 hover:text-foreground"
      title={t("catalog.copyIdTitle", { id })}
      onClick={(e) => {
        e.stopPropagation();
        void navigator.clipboard.writeText(id);
        toast.success(t("catalog.copiedId", { id }));
      }}
    >
      <span>{id}</span>
      <Copy className="size-3 opacity-0 transition-opacity group-hover:opacity-70 group-focus-visible:opacity-70" />
    </button>
  );
}

export function CatalogEntityCell({
  id,
  slug,
  name,
  icon,
  editTo,
}: {
  id: string;
  slug: string;
  name: string;
  icon: string;
  editTo: string;
}) {
  const displayName = name || slug || id;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="-ms-2 h-auto max-w-60 justify-start gap-2.5 px-2 py-1 text-start font-normal hover:bg-muted/80"
      asChild
    >
      <Link state="catalog-row" to={editTo} title={`${displayName} (${slug || id})`}>
        <LobeIcon key={`${id}:${icon}`} slug={icon} label={displayName} size={24} />
        <div className="min-w-0">
          <div className="truncate font-medium text-foreground">{displayName}</div>
          <div className="mono truncate text-xs text-muted-foreground">{slug || id}</div>
        </div>
      </Link>
    </Button>
  );
}

export function ParentEntityLinkCell({
  id,
  slug,
  name,
  icon,
  to,
}: {
  id: string;
  slug: string;
  name: string;
  icon: string;
  to: string;
}) {
  const displayName = name || slug || id;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="-ms-2 h-8 max-w-52 justify-start gap-2 px-2 font-normal text-foreground hover:bg-muted/80"
      asChild
    >
      <Link to={to} state="catalog-row" title={`${displayName} (${slug || id})`}>
        <LobeIcon key={`${id}:${icon}`} slug={icon} label={displayName} size={18} />
        <span className="truncate font-medium">{displayName}</span>
      </Link>
    </Button>
  );
}

export function CatalogStatusBadge({ enabled }: { enabled: boolean }) {
  const { t } = useTranslation();
  return (
    <Badge variant={enabled ? "success" : "secondary"} className="gap-1.5">
      <span
        className={
          enabled
            ? "size-1.5 rounded-full bg-emerald-500"
            : "size-1.5 rounded-full bg-muted-foreground/60"
        }
      />
      <span>{enabled ? t("common.enabled") : t("common.disabled")}</span>
    </Badge>
  );
}

export function ScriptChainSummary({
  scriptCount,
  scriptsSummary,
  derivedHooks,
  editScriptsTo,
}: {
  scriptCount: number;
  scriptsSummary: ScriptSummaryItem[];
  derivedHooks: string[];
  editScriptsTo?: string;
}) {
  const { t } = useTranslation();

  const trigger = editScriptsTo ? (
    <Button
      variant="ghost"
      size="sm"
      className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
      asChild
    >
      <Link state="catalog-row" to={editScriptsTo}>
        <Code2 className="size-3.5" />
        <span>{t("catalog.scriptCount", { count: scriptCount })}</span>
      </Link>
    </Button>
  ) : (
    <span className="inline-flex cursor-default items-center gap-1.5 text-xs font-medium text-foreground tabular-nums">
      <Code2 className="size-3.5" />
      <span>{t("catalog.scriptCount", { count: scriptCount })}</span>
    </span>
  );

  if (scriptCount === 0) return trigger;

  return (
    <Tooltip>
      <TooltipTrigger asChild>{trigger}</TooltipTrigger>
      <TooltipContent side="top" className="max-w-xs space-y-1 text-xs">
        {scriptsSummary.map((s) => (
          <div key={s.id} className="flex items-center justify-between gap-3">
            <span className="truncate font-medium">{s.name || s.slug}</span>
            <span className="mono text-[11px] opacity-80">
              {s.id} · {s.enabled ? t("common.enabled") : t("common.disabled")}
            </span>
          </div>
        ))}
        {derivedHooks.length > 0 ? (
          <div className="mono border-t border-border/40 pt-1 text-[11px] opacity-80">
            {derivedHooks.join(", ")}
          </div>
        ) : null}
      </TooltipContent>
    </Tooltip>
  );
}

export function TagsCell({ tags }: { tags: string[] }) {
  if (tags.length === 0) return <span className="text-muted-foreground">—</span>;
  return (
    <div className="flex flex-wrap gap-1">
      {tags.slice(0, 3).map((tag) => (
        <Badge key={tag} variant="outline" className="mono px-1.5 py-0 text-[11px] font-normal">
          {tag}
        </Badge>
      ))}
      {tags.length > 3 ? (
        <Badge variant="secondary" className="px-1.5 py-0 text-[11px]">
          +{tags.length - 3}
        </Badge>
      ) : null}
    </div>
  );
}

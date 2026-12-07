import { Link } from "react-router";
import { Copy } from "lucide-react";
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
      className="mono inline-flex items-center gap-1 rounded border bg-muted/50 px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
      title={t("catalog.copyIdTitle", { id })}
      onClick={(e) => {
        e.stopPropagation();
        void navigator.clipboard.writeText(id);
        toast.success(t("catalog.copiedId", { id }));
      }}
    >
      <span>{id}</span>
      <Copy className="size-2.5 opacity-60" />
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
    <div className="flex items-center gap-2.5">
      <LobeIcon key={`${id}:${icon}`} slug={icon} label={displayName} size={24} />
      <div className="min-w-0">
        <Link
          state="catalog-row"
          to={editTo}
          className="block max-w-52 truncate font-medium text-foreground hover:underline"
          title={displayName}
        >
          {displayName}
        </Link>
        <div className="mono max-w-52 truncate text-xs text-muted-foreground" title={slug || id}>
          {slug || id}
        </div>
      </div>
    </div>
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
}: {
  scriptCount: number;
  scriptsSummary: ScriptSummaryItem[];
  derivedHooks: string[];
}) {
  const { t } = useTranslation();
  if (scriptCount === 0) return <span className="text-muted-foreground">—</span>;

  const content = (
    <div className="space-y-1">
      <div className="flex flex-wrap items-center gap-1">
        <span className="text-xs font-medium">{t("catalog.scriptCount", { count: scriptCount })}</span>
        {scriptsSummary.slice(0, 2).map((s) => (
          <Badge
            key={s.id}
            variant="outline"
            className="max-w-28 truncate px-1.5 py-0 text-[10px] font-normal text-muted-foreground"
          >
            {s.name || s.slug || s.id}
          </Badge>
        ))}
        {scriptsSummary.length > 2 ? (
          <Badge variant="secondary" className="px-1 py-0 text-[10px]">
            +{scriptsSummary.length - 2}
          </Badge>
        ) : null}
      </div>
      {derivedHooks.length > 0 ? (
        <div className="mono max-w-60 truncate text-[11px] text-muted-foreground">
          {derivedHooks.join(", ")}
        </div>
      ) : null}
    </div>
  );

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div className="w-fit cursor-default">{content}</div>
      </TooltipTrigger>
      <TooltipContent side="top" className="max-w-xs space-y-1 text-xs">
        {scriptsSummary.map((s) => (
          <div key={s.id} className="flex items-center justify-between gap-3">
            <span className="truncate font-medium">{s.name || s.slug}</span>
            <span className="mono text-[11px] opacity-80">
              {s.id} · {s.enabled ? t("common.enabled") : t("common.disabled")}
            </span>
          </div>
        ))}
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

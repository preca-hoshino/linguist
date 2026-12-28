import { ChevronLeft } from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { CopyableId } from "@/components/copyable-id";
import { Button } from "@/components/ui/button";

export interface DetailBannerProps {
  /** List route the back button points to. */
  backTo: string;
  /** Icon block content, typically a `<LobeIcon />` sized around 28. */
  icon?: ReactNode;
  title: ReactNode;
  /** Entity ID rendered as a copyable pill next to the title. */
  id?: string;
  subtitle?: ReactNode;
  /** Badges rendered on the subtitle row. */
  badges?: ReactNode;
  /** Right-aligned action buttons (refresh, edit, ...). */
  actions?: ReactNode;
  /** Extra banner content rendered below the header row (e.g. request topology). */
  children?: ReactNode;
}

/**
 * Shared detail-page header: back link, icon block, title, copyable id,
 * subtitle/badges row and right-aligned actions.
 */
export function DetailBanner({
  backTo,
  icon,
  title,
  id,
  subtitle,
  badges,
  actions,
  children,
}: DetailBannerProps) {
  const { t } = useTranslation();

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2">
        <Button variant="ghost" size="sm" className="-ml-3 text-muted-foreground" asChild>
          <Link to={backTo}>
            <ChevronLeft className="mr-1 size-4" />
            {t("detail.backToList")}
          </Link>
        </Button>
      </div>

      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex size-12 shrink-0 items-center justify-center rounded-xl bg-muted/50 text-foreground">
            {icon}
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h1 className="truncate text-2xl font-bold tracking-tight">{title}</h1>
              {id ? <CopyableId id={id} /> : null}
            </div>
            {subtitle || badges ? (
              <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground">
                {subtitle ? <span className="truncate">{subtitle}</span> : null}
                {badges}
              </div>
            ) : null}
          </div>
        </div>
        {actions ? (
          <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div>
        ) : null}
      </div>

      {children}
    </div>
  );
}

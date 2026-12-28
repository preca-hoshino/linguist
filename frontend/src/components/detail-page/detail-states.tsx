import { ChevronLeft, RefreshCw, SearchX, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

export function DetailBackLink({ backTo }: { readonly backTo: string }) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-2">
      <Button variant="ghost" size="sm" className="-ml-3 text-muted-foreground" asChild>
        <Link to={backTo}>
          <ChevronLeft className="mr-1 size-4" />
          {t("detail.backToList")}
        </Link>
      </Button>
    </div>
  );
}

export function DetailBannerSkeleton({ backTo }: { readonly backTo: string }) {
  const { t } = useTranslation();
  return (
    <div className="space-y-4" aria-busy="true" aria-label={t("common.loading")}>
      <DetailBackLink backTo={backTo} />
      <div className="flex items-start gap-3">
        <Skeleton className="size-12 rounded-xl" />
        <div className="space-y-2">
          <Skeleton className="h-7 w-52" />
          <Skeleton className="h-4 w-72" />
        </div>
      </div>
    </div>
  );
}

export function DetailErrorState({
  backTo,
  message,
  onRetry,
}: {
  readonly backTo: string;
  readonly message?: string | null;
  readonly onRetry?: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="space-y-4">
      <DetailBackLink backTo={backTo} />
      <div className="flex flex-wrap items-center gap-3 rounded-xl border border-destructive/30 bg-destructive/5 px-4 py-3 text-sm">
        <TriangleAlert className="size-4 shrink-0 text-destructive" />
        <span className="font-medium text-foreground">{t("detail.loadFailed")}</span>
        {message ? <span className="text-muted-foreground">{message}</span> : null}
        {onRetry ? (
          <Button variant="outline" size="sm" className="ml-auto h-8" onClick={onRetry}>
            <RefreshCw className="mr-1.5 size-3.5" />
            {t("common.retry")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

export function DetailNotFound({ backTo }: { readonly backTo: string }) {
  const { t } = useTranslation();
  return (
    <div className="space-y-4">
      <DetailBackLink backTo={backTo} />
      <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-border px-6 py-12 text-center">
        <SearchX className="size-8 text-muted-foreground" />
        <p className="text-sm font-medium text-foreground">{t("detail.notFound")}</p>
        <p className="text-sm text-muted-foreground">{t("detail.notFoundDesc")}</p>
        <Button variant="outline" size="sm" className="mt-2" asChild>
          <Link to={backTo}>{t("detail.backToList")}</Link>
        </Button>
      </div>
    </div>
  );
}

import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";
import type { TFunction } from "i18next";
import { Pencil, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useParams } from "react-router";
import {
  DetailBanner,
  DetailPageLayout,
  DetailPageView,
  useDetailBackTo,
  useDetailData,
} from "@/components/detail-page";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/context/auth-provider";
import { usePageTitle } from "@/hooks/use-page-title";
import { cn } from "@/lib/utils";
import { CatalogError, catalogErrorMessage, getCatalogDetails } from "./api";
import { CatalogDialog } from "./components/catalog-dialog";
import { ModelTypeBadge } from "./components/model-type-tabs";
import { catalogPath } from "./navigation";
import type { CatalogDetails, CatalogResource, DetailItems } from "./types";

function enabledBadge(enabled: boolean, t: TFunction): ReactNode {
  return (
    <Badge variant={enabled ? "success" : "outline"}>
      {enabled ? t("common.enabled") : t("common.disabled")}
    </Badge>
  );
}

function tagBadges(tags: readonly string[] | undefined): ReactNode {
  if (!tags || tags.length === 0) return null;
  return (
    <>
      {tags.slice(0, 4).map((tag) => (
        <Badge key={tag} variant="outline" className="mono text-[11px]">
          #{tag}
        </Badge>
      ))}
    </>
  );
}

function catalogBannerMeta(
  resource: CatalogResource,
  item: DetailItems[CatalogResource],
  t: TFunction,
): { subtitle: ReactNode; badges: ReactNode } {
  const scriptBadge = (
    <Badge variant="outline">{t("catalog.scriptCount", { count: item.scriptCount })}</Badge>
  );

  switch (resource) {
    case "providers": {
      const it = item as DetailItems["providers"];
      return {
        subtitle: it.slug,
        badges: (
          <>
            {enabledBadge(it.enabled, t)}
            <Badge variant="outline">{t("catalog.modelCount", { count: it.modelCount })}</Badge>
            {scriptBadge}
            {tagBadges(it.derivedTags)}
          </>
        ),
      };
    }
    case "provider-models": {
      const it = item as DetailItems["provider-models"];
      return {
        subtitle: [it.providerName, it.providerSlug].filter(Boolean).join(" · "),
        badges: (
          <>
            {enabledBadge(it.enabled, t)}
            <ModelTypeBadge type={it.modelType} />
            {tagBadges(it.derivedTags)}
          </>
        ),
      };
    }
    case "projects": {
      const it = item as DetailItems["projects"];
      return {
        subtitle: it.slug,
        badges: (
          <>
            {enabledBadge(it.enabled, t)}
            <Badge variant="outline">{t("catalog.modelCount", { count: it.modelCount })}</Badge>
            {scriptBadge}
            {tagBadges(it.derivedTags)}
          </>
        ),
      };
    }
    case "project-models": {
      const it = item as DetailItems["project-models"];
      return {
        subtitle: [it.projectName, it.projectSlug].filter(Boolean).join(" · "),
        badges: (
          <>
            {enabledBadge(it.enabled, t)}
            <ModelTypeBadge type={it.modelType} />
            {tagBadges(it.derivedTags)}
          </>
        ),
      };
    }
    case "routes": {
      const it = item as DetailItems["routes"];
      return {
        subtitle: it.slug,
        badges: (
          <>
            {enabledBadge(it.enabled, t)}
            <ModelTypeBadge type={it.modelType} />
            {scriptBadge}
            {tagBadges(it.derivedTags)}
          </>
        ),
      };
    }
  }
}

function CatalogDetailBanner({
  resource,
  details,
  backTo,
  isFetching,
  onRefresh,
  onEdit,
}: {
  readonly resource: CatalogResource;
  readonly details: CatalogDetails<CatalogResource>;
  readonly backTo: string;
  readonly isFetching: boolean;
  readonly onRefresh: () => void;
  readonly onEdit: () => void;
}) {
  const { t } = useTranslation();
  const item = details.item;
  const displayName = item.name || item.slug || item.id;
  usePageTitle(`${t(`catalog.titles.${resource}`)} · ${displayName}`);

  const meta = catalogBannerMeta(resource, item, t);

  return (
    <DetailBanner
      backTo={backTo}
      icon={<LobeIcon slug={item.icon} label={displayName} size={28} />}
      title={displayName}
      id={item.id}
      subtitle={meta.subtitle}
      badges={meta.badges}
      actions={
        <>
          <Button variant="outline" size="sm" className="h-9" onClick={onEdit}>
            <Pencil className="mr-2 size-4" />
            {t("detail.editBtn")}
          </Button>
          <Button
            variant="outline"
            size="sm"
            className="h-9"
            onClick={onRefresh}
            disabled={isFetching}
          >
            <RefreshCw className={cn("mr-2 size-4", isFetching && "animate-spin")} />
            {t("common.refresh")}
          </Button>
        </>
      }
    />
  );
}

export interface CatalogDetailPageProps {
  readonly resource: CatalogResource;
}

/** Shared detail page for providers, provider-models, projects, project-models and routes. */
export function CatalogDetailPage({ resource }: CatalogDetailPageProps) {
  const { id = "" } = useParams();
  const { handleUnauthorized } = useAuth();
  const backTo = useDetailBackTo(catalogPath(resource));
  const [editing, setEditing] = useState(false);

  const request = useCallback(
    (signal: AbortSignal) =>
      getCatalogDetails(resource, new URLSearchParams({ id }).toString(), signal),
    [resource, id],
  );
  const state = useDetailData(request);

  useEffect(() => {
    if (state.error instanceof CatalogError && state.error.status === 401) {
      handleUnauthorized();
    }
  }, [state.error, handleUnauthorized]);

  return (
    <DetailPageLayout>
      <DetailPageView
        backTo={backTo}
        state={state}
        errorMessage={state.error ? catalogErrorMessage(state.error) : null}
        renderBanner={(details) => (
          <CatalogDetailBanner
            resource={resource}
            details={details}
            backTo={backTo}
            isFetching={state.isFetching}
            onRefresh={state.refresh}
            onEdit={() => {
              setEditing(true);
            }}
          />
        )}
      />
      {editing && state.data ? (
        <CatalogDialog
          key={`${resource}:${state.data.item.id}:${state.data.revision}`}
          resource={resource}
          mode="edit"
          query={`id=${encodeURIComponent(state.data.item.id)}`}
          currentRevision={state.data.revision}
          onSaved={state.refresh}
          onClose={() => {
            setEditing(false);
          }}
        />
      ) : null}
    </DetailPageLayout>
  );
}

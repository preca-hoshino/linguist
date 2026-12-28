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
import { errorStatus } from "@/components/detail-page/use-detail-data";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/context/auth-provider";
import { usePageTitle } from "@/hooks/use-page-title";
import { cn } from "@/lib/utils";
import { getMcpEndpointDetail, getMcpRouteDetail, getMcpServerDetail } from "./api";
import type {
  McpEndpointDetailItem,
  McpRouteDetailItem,
  McpServerDetailItem,
} from "./api";
import { McpRouteEditorDialog } from "./mcp-route-editor-dialog";
import { McpEndpointEditorDialog, McpServerEditorDialog } from "./mcp-editor-dialog";
import { McpTransportLabel } from "./mcp-transport-label";

interface McpBannerItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  derivedTags?: string[];
}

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

function mcpErrorText(error: unknown): string | null {
  if (!error) return null;
  return error instanceof Error ? error.message : null;
}

function McpDetailBanner({
  kind,
  item,
  badges,
  isFetching,
  onRefresh,
  onEdit,
  backTo,
}: {
  readonly kind: string;
  readonly item: McpBannerItem;
  readonly badges: ReactNode;
  readonly isFetching: boolean;
  readonly onRefresh: () => void;
  readonly onEdit: () => void;
  readonly backTo: string;
}) {
  const { t } = useTranslation();
  const displayName = item.name || item.slug || item.id;
  usePageTitle(`${kind} · ${displayName}`);

  return (
    <DetailBanner
      backTo={backTo}
      icon={<LobeIcon slug={item.icon} label={displayName} size={28} />}
      title={displayName}
      id={item.id}
      subtitle={item.slug}
      badges={badges}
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

interface McpDetailPageProps<T extends McpBannerItem> {
  readonly backTo: string;
  readonly kind: string;
  readonly load: (id: string, signal: AbortSignal) => Promise<{ item: T }>;
  readonly badges: (item: T, t: TFunction) => ReactNode;
  readonly renderEditDialog: (item: T, onClose: () => void, onSaved: () => void) => ReactNode;
}

function McpDetailPage<T extends McpBannerItem>({
  backTo,
  kind,
  load,
  badges,
  renderEditDialog,
}: McpDetailPageProps<T>) {
  const { t } = useTranslation();
  const { id = "" } = useParams();
  const { handleUnauthorized } = useAuth();
  const resolvedBackTo = useDetailBackTo(backTo);
  const [editing, setEditing] = useState(false);

  const request = useCallback((signal: AbortSignal) => load(id, signal), [load, id]);
  const state = useDetailData(request);

  useEffect(() => {
    if (errorStatus(state.error) === 401) {
      handleUnauthorized();
    }
  }, [state.error, handleUnauthorized]);

  return (
    <DetailPageLayout>
      <DetailPageView
        backTo={resolvedBackTo}
        state={state}
        errorMessage={mcpErrorText(state.error)}
        renderBanner={(data) => (
          <McpDetailBanner
            kind={kind}
            item={data.item}
            badges={badges(data.item, t)}
            isFetching={state.isFetching}
            onRefresh={state.refresh}
            onEdit={() => {
              setEditing(true);
            }}
            backTo={resolvedBackTo}
          />
        )}
      />
      {editing && state.data
        ? renderEditDialog(
            state.data.item,
            () => {
              setEditing(false);
            },
            state.refresh,
          )
        : null}
    </DetailPageLayout>
  );
}

export function McpServerDetailPage() {
  const { t } = useTranslation();
  return (
    <McpDetailPage<McpServerDetailItem>
      backTo="/mcp-servers"
      kind={t("mcpGateway.servers.title")}
      load={getMcpServerDetail}
      badges={(item, tr) => (
        <>
          {enabledBadge(item.enabled, tr)}
          <McpTransportLabel type={item.transportType} />
          <Badge variant="outline">
            {tr("mcpGateway.common.toolsCount", { count: item.toolCount ?? item.tools?.length ?? 0 })}
          </Badge>
          <Badge variant="outline">
            {tr("mcpGateway.common.scriptsCount", { count: item.scripts?.length ?? item.scriptCount ?? 0 })}
          </Badge>
          {tagBadges(item.derivedTags)}
        </>
      )}
      renderEditDialog={(item, onClose, onSaved) => (
        <McpServerEditorDialog
          mode="edit"
          serverId={item.id}
          onSaved={onSaved}
          onClose={onClose}
        />
      )}
    />
  );
}

export function McpEndpointDetailPage() {
  const { t } = useTranslation();
  return (
    <McpDetailPage<McpEndpointDetailItem>
      backTo="/mcp-endpoints"
      kind={t("mcpGateway.endpoints.title")}
      load={getMcpEndpointDetail}
      badges={(item, tr) => (
        <>
          {enabledBadge(item.enabled, tr)}
          <Badge variant="outline">
            {tr("mcpGateway.common.bindingsCount", { count: item.bindings?.length ?? item.bindingCount ?? 0 })}
          </Badge>
          <Badge variant="outline">
            {tr("mcpGateway.common.scriptsCount", { count: item.scripts?.length ?? item.scriptCount ?? 0 })}
          </Badge>
          {tagBadges(item.derivedTags)}
        </>
      )}
      renderEditDialog={(item, onClose, onSaved) => (
        <McpEndpointEditorDialog
          mode="edit"
          endpointId={item.id}
          onSaved={onSaved}
          onClose={onClose}
        />
      )}
    />
  );
}

export function McpRouteDetailPage() {
  const { t } = useTranslation();
  return (
    <McpDetailPage<McpRouteDetailItem>
      backTo="/mcp-routes"
      kind={t("mcpGateway.routes.title")}
      load={getMcpRouteDetail}
      badges={(item, tr) => (
        <>
          {enabledBadge(item.enabled, tr)}
          <Badge variant="outline">
            {tr("mcpGateway.common.bindingsCount", { count: item.derivedBindings?.length ?? item.bindingCount ?? 0 })}
          </Badge>
          <Badge variant="outline">
            {tr("mcpGateway.common.scriptsCount", { count: item.scripts?.length ?? item.scriptCount ?? 0 })}
          </Badge>
          {tagBadges(item.derivedTags)}
        </>
      )}
      renderEditDialog={(item, onClose, onSaved) => (
        <McpRouteEditorDialog
          mode="edit"
          routeId={item.id}
          onSaved={onSaved}
          onClose={onClose}
        />
      )}
    />
  );
}

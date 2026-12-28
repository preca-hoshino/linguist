import { useCallback, useEffect } from "react";
import { Router } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useParams } from "react-router";
import {
  DetailBackLink,
  DetailPageLayout,
  DetailPageView,
  LogTopology,
  useDetailBackTo,
  useDetailData,
} from "@/components/detail-page";
import { errorStatus } from "@/components/detail-page/use-detail-data";
import { LogEntity } from "@/components/detail-page/log-entity";
import { useAuth } from "@/context/auth-provider";
import { usePageTitle } from "@/hooks/use-page-title";
import { mcpTransportLabel } from "@/features/mcp-gateway/mcp-transport";
import type { McpLogRow } from "./index";

class McpLogNotFoundError extends Error {
  readonly status = 404;
  constructor() {
    super("not_found");
    this.name = "McpLogNotFoundError";
  }
}

class McpLogsRequestError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = "McpLogsRequestError";
  }
}

async function fetchMcpLogRows(signal: AbortSignal): Promise<McpLogRow[]> {
  const qs = new URLSearchParams({ page: "1", page_size: "100" });
  const response = await fetch(`/api/v1/stats/mcp-recent-requests?${qs.toString()}`, {
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) {
    throw new McpLogsRequestError(response.status, `HTTP ${response.status}`);
  }
  const data = (await response.json()) as { items?: McpLogRow[] };
  return data.items ?? [];
}

function McpLogTopology({ row, backTo }: { readonly row: McpLogRow; readonly backTo: string }) {
  const { t } = useTranslation();
  usePageTitle(`${t("mcpLogs.title")} · ${row.requestUid.slice(0, 8)}`);

  const failed = Boolean(row.errorLayer) || row.statusCode >= 400 || row.toolIsError;
  const endpointName = row.mcpEndpointName || row.mcpEndpointSlug || row.mcpEndpointId;
  const serverName = row.mcpServerName || row.mcpServerSlug || row.mcpServerId;

  return (
    <div className="space-y-4">
      <DetailBackLink backTo={backTo} />
      <LogTopology
        source={{
          title: row.mcpEndpointId ? (
            <LogEntity
              id={row.mcpEndpointId}
              slug={row.mcpEndpointSlug}
              name={endpointName}
              icon={row.mcpEndpointIcon}
              to={`/mcp-endpoints/${encodeURIComponent(row.mcpEndpointId)}`}
              parent
            />
          ) : endpointName,
          badge: row.toolName || undefined,
        }}
        sourceEdge={<span className="mono">{row.rpcMethod}</span>}
        gateway={{
          icon: <Router className="size-5" />,
          title: t("brand.name"),
          badge: row.mcpRouteId ? (
            <LogEntity
              id={row.mcpRouteId}
              slug={row.mcpRouteSlug}
              name={row.mcpRouteName || row.mcpRouteSlug || row.mcpRouteId}
              icon={row.mcpRouteIcon || "route"}
              to={
                row.mcpRouteDeleted
                  ? undefined
                  : `/mcp-routes/${encodeURIComponent(row.mcpRouteId)}`
              }
              parent
            />
          ) : undefined,
        }}
        targetEdge={mcpTransportLabel(row.transportType)}
        targetEdgeError={failed}
        target={{
          title: row.mcpServerId && row.mcpServerSlug !== "linguist-admin" ? (
            <LogEntity
              id={row.mcpServerId}
              slug={row.mcpServerSlug}
              name={serverName}
              icon={row.mcpServerIcon}
              to={`/mcp-servers/${encodeURIComponent(row.mcpServerId)}`}
              parent
            />
          ) : serverName,
          badge: row.upstreamToolName || undefined,
        }}
      />
    </div>
  );
}

export function McpLogDetailPage() {
  const { requestUid = "" } = useParams();
  const { handleUnauthorized } = useAuth();
  const backTo = useDetailBackTo("/mcp-logs");

  const request = useCallback(
    async (signal: AbortSignal) => {
      const rows = await fetchMcpLogRows(signal);
      const row = rows.find(
        (item) => item.requestUid === requestUid || item.parentRequestUid === requestUid,
      );
      if (!row) throw new McpLogNotFoundError();
      return row;
    },
    [requestUid],
  );
  const state = useDetailData(request);

  useEffect(() => {
    if (errorStatus(state.error) === 401) {
      handleUnauthorized();
    }
  }, [state.error, handleUnauthorized]);

  return (
    <DetailPageLayout>
      <DetailPageView
        backTo={backTo}
        state={state}
        errorMessage={state.error instanceof Error ? state.error.message : null}
        renderBanner={(row) => <McpLogTopology row={row} backTo={backTo} />}
      />
    </DetailPageLayout>
  );
}

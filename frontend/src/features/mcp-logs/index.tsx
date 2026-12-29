import { memo, useCallback, useMemo, useState } from "react";
import { Link, useLocation, useSearchParams } from "react-router";
import type { ColumnDef } from "@tanstack/react-table";
import {
  AlertTriangle,
  CircleCheck,
  CircleX,
  Eye,
  Cpu,
  MoreVertical,
  Plug,
  ShieldAlert,
  Wrench,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useRealtime } from "@/context/realtime-provider";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { listStateFor } from "@/components/detail-page/use-detail-back";
import { PHASE_ICONS } from "@/features/logs/components/phase-icons";
import { RequestRowDecoration } from "@/features/logs/components/request-row-decoration";
import { isActivePhase, type RequestPhase } from "@/features/logs/lifecycle";
import { useLiveMcpRequests } from "./use-live-mcp-requests";
import { currencyFlag, formatCompactCurrencyAmount } from "@/lib/currency";
import { formatShortDateTime } from "@/lib/utils";
import { DateRangeFilter } from "@/features/logs/components/date-range-filter";
import { dateRangeBounds, isWithinDateRange, parseLocalDate } from "@/features/logs/date-range";
import { McpTransportLabel } from "@/features/mcp-gateway/mcp-transport-label";
import { formatMs } from "@/features/monitoring/api";
import { DataTable, type DataTableFilterConfig } from "@/components/data-table";
import { EntityDisplay } from "@/components/entity-display";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { LobeIcon } from "@/components/lobe-icon";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export interface McpFilterEntity {
  id: string;
  slug: string;
  name: string;
  icon: string;
}

export interface McpLogRow {
  requestUid: string;
  parentRequestUid: string | null;
  attemptIndex: number;
  isFallback: boolean;
  createdAt: string;
  mcpEndpointId: string;
  mcpEndpointSlug: string;
  mcpEndpointName: string;
  mcpEndpointIcon: string;
  mcpRouteId: string | null;
  mcpRouteSlug: string;
  mcpRouteName: string;
  mcpRouteIcon: string;
  mcpRouteDeleted: boolean;
  mcpServerId: string;
  mcpServerSlug: string;
  mcpServerName: string;
  mcpServerIcon: string;
  callKind: string;
  transportType: string;
  isStream: boolean;
  rpcMethod: string;
  toolName: string | null;
  upstreamToolName: string | null;
  statusCode: number;
  rpcErrorCode: number | null;
  toolIsError: boolean;
  errorLayer: string | null;
  requestBytes: number;
  responseBytes: number;
  totalDurationMs: number;
  gatewayOverheadMs: number;
  sessionInitMs: number;
  billingAmount: number | null;
  billingCurrency: string | null;
  billingStatus: string | null;
  livePhase?: RequestPhase;
  liveRoot?: string;
}

export interface McpLogsResponse {
  items: McpLogRow[];
  page: number;
  pageSize: number;
  total: number;
  hasNext: boolean;
  endpoints: McpFilterEntity[];
  servers: McpFilterEntity[];
}

function formatBytesCompact(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1_048_576) return `${(bytes / 1_048_576).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${Math.round(bytes)} B`;
}

const MOBILE_COLUMN_VISIBILITY = { attempt: false, method: false, transport: false, payload: false } as const;

const RPC_METHODS = [
  "tools/call",
  "tools/list",
  "ping",
  "resources/list",
  "resources/templates/list",
  "resources/read",
  "resources/subscribe",
  "resources/unsubscribe",
  "prompts/list",
  "prompts/get",
  "completion/complete",
  "logging/setLevel",
];

function latencyColorClass(ms: number): string {
  if (ms <= 150) return "text-emerald-700 dark:text-emerald-400";
  if (ms <= 600) return "text-amber-700 dark:text-amber-400";
  return "text-red-700 dark:text-red-400";
}

function formatLogAmount(amount: number): string {
  if (Number.isFinite(amount) && amount !== 0 && Math.abs(amount) < 0.01) {
    return amount < 0 ? ">-0.01" : "<0.01";
  }
  return formatCompactCurrencyAmount(String(amount));
}

function makeTimeFormatters(locale: string) {
  const date = { year: "numeric", month: "2-digit", day: "2-digit" } as const;
  const time = { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false } as const;
  return {
    day: new Intl.DateTimeFormat(locale, date),
    time: new Intl.DateTimeFormat(locale, time),
    full: new Intl.DateTimeFormat(locale, { ...date, ...time }),
  };
}

const McpLogTime = memo(function McpLogTime({
  iso,
  formatters,
}: {
  iso: string;
  formatters: ReturnType<typeof makeTimeFormatters>;
}) {
  const date = new Date(iso);
  const valid = !Number.isNaN(date.getTime());
  return (
    <div className="mono text-end tabular-nums" title={valid ? formatters.full.format(date) : iso}>
      <div className="text-[10px] text-muted-foreground">
        {valid ? formatters.day.format(date) : "—"}
      </div>
      <div className="text-xs font-semibold text-foreground">
        {valid ? formatters.time.format(date) : iso}
      </div>
    </div>
  );
});

function McpStatusCell({ item }: { item: McpLogRow }) {
  const { t } = useTranslation();
  const failed = Boolean(item.errorLayer) || item.statusCode >= 400 || item.toolIsError;
  const phase = item.livePhase ?? (failed ? "failed" : "completed");
  const { Icon, className } = PHASE_ICONS[phase];
  const errorTag =
    item.errorLayer === "transport"
      ? item.statusCode >= 400
        ? `HTTP ${item.statusCode}`
        : "transport"
      : item.errorLayer === "jsonrpc"
        ? item.rpcErrorCode != null
          ? `RPC ${item.rpcErrorCode}`
          : "jsonrpc"
        : item.errorLayer === "tool" || item.toolIsError
          ? "isError"
          : null;

  const tooltip = `${t(`logs.phases.${phase}`)}${item.statusCode ? ` · HTTP ${item.statusCode}` : ""}${
    item.errorLayer ? ` · ${item.errorLayer}` : ""
  }${item.rpcErrorCode != null ? ` (${item.rpcErrorCode})` : ""} · ${formatShortDateTime(
    item.createdAt,
  )}`;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          aria-label={tooltip}
          className="inline-flex items-center gap-1 rounded-md p-1 focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Icon className={`size-4 motion-reduce:animate-none ${className}`} />
          {errorTag ? (
            <span className="mono rounded bg-destructive/10 px-1.5 py-0.5 text-[11px] font-medium text-destructive">
              {errorTag}
            </span>
          ) : null}
        </span>
      </TooltipTrigger>
      <TooltipContent>{tooltip}</TooltipContent>
    </Tooltip>
  );
}

const McpLogsHeader = memo(function McpLogsHeader() {
  return (
    <Header fixed>
      <Search className="me-auto min-w-0" />
      <div className="flex items-center gap-2">
        <RealtimeStatusBadge />
        <QuickConnectButton />
        <GithubLink />
        <LanguageSwitch />
        <ThemeSwitch />
        <ProfileDropdown />
      </div>
    </Header>
  );
});

export function McpLogsPage() {
  const { t, i18n } = useTranslation();
  const { preferences } = usePreferences();
  const [searchParams, setSearchParams] = useSearchParams();
  const location = useLocation();
  const formatters = useMemo(() => makeTimeFormatters(i18n.language), [i18n.language]);

  const selectedEndpoint = searchParams.get("endpoint") ?? "";
  const selectedServer = searchParams.get("server") ?? "";
  const selectedErrorLayer = searchParams.get("status") ?? "";
  const selectedMethod = searchParams.get("method") ?? "";
  const showAllKinds = searchParams.get("kind") === "all";
  const rawFrom = searchParams.get("from") ?? "";
  const rawTo = searchParams.get("to") ?? "";
  const dateFrom = parseLocalDate(rawFrom) ? rawFrom : "";
  const dateTo = parseLocalDate(rawTo) && (!dateFrom || rawTo >= dateFrom) ? rawTo : "";
  const start = searchParams.get("start") ?? "";
  const end = searchParams.get("end") ?? "";
  const dateBounds = useMemo(
    () =>
      Date.parse(start) < Date.parse(end)
        ? { startTime: new Date(start).toISOString(), endTime: new Date(end).toISOString() }
        : dateRangeBounds(dateFrom, dateTo),
    [start, end, dateFrom, dateTo],
  );
  const page = Math.max(1, Number(searchParams.get("page") ?? "1") || 1);
  const rawPageSize = Number(searchParams.get("page_size") ?? "");
  const pageSize =
    rawPageSize === 20 || rawPageSize === 50 || rawPageSize === 100
      ? rawPageSize
      : preferences.defaultLogsPageSize;

  const [history, setHistory] = useState<{ key: string; data: McpLogsResponse } | null>(null);
  const [selectedRow, setSelectedRow] = useState<McpLogRow | null>(null);

  const updateParams = useCallback(
    (mutator: (next: URLSearchParams) => void) => {
      setSearchParams(
        (prev) => {
          const next = new URLSearchParams(prev);
          mutator(next);
          return next;
        },
        { replace: true },
      );
    },
    [setSearchParams],
  );

  const historyParams = {
    page,
    pageSize,
    ...(selectedMethod || showAllKinds ? { callKind: "all" } : {}),
    ...(selectedMethod ? { rpcMethod: selectedMethod } : {}),
    ...(selectedEndpoint ? { endpointId: selectedEndpoint } : {}),
    ...(selectedServer ? { serverId: selectedServer } : {}),
    ...(selectedErrorLayer ? { errorLayer: selectedErrorLayer } : {}),
    ...dateBounds,
  };
  const historyKey = JSON.stringify(historyParams);
  const { isLiveWs } = useRealtime();
  const liveRequests = useLiveMcpRequests(isLiveWs);
  const { isRefreshing } = useRealtimeSubscription<McpLogsResponse>({
    topic: "stats.mcpRecentRequests",
    params: historyParams,
    pollIntervalMs: preferences.pollingIntervalMs || 5000,
    autoRefresh: preferences.transportMode === "ws" || preferences.pollingIntervalMs > 0,
    trackLastUpdated: false,
    onData: (data) => { setHistory({ key: historyKey, data }); },
    httpFetcher: async (signal) => {
      const qs = new URLSearchParams(Object.entries(historyParams).map(([key, value]) => [key, String(value)]));
      const response = await fetch(`/api/v1/stats/mcp-recent-requests?${qs.toString()}`, {
        credentials: "same-origin", signal,
      });
      if (!response.ok) throw new Error("Failed to load MCP logs");
      return response.json() as Promise<McpLogsResponse>;
    },
  });
  const resp = history?.key === historyKey ? history.data : null;
  const historyItems = resp?.items ?? [];
  const persistedIds = new Set(historyItems.map((item) => item.requestUid));
  const liveItems = page === 1 ? liveRequests.filter((item) => {
    const terminal = item.phase === "completed" || item.phase === "failed";
    if (terminal && persistedIds.has(item.attemptUid ?? item.requestUid)) return false;
    if (!selectedMethod && !showAllKinds && item.callKind !== "business") return false;
    if (selectedMethod && item.rpcMethod !== selectedMethod) return false;
    if (selectedEndpoint && item.mcpEndpointId !== selectedEndpoint) return false;
    if (selectedServer && item.mcpServerId !== selectedServer) return false;
    if (!isWithinDateRange(item.createdAt, dateBounds)) return false;
    if (selectedErrorLayer === "ok" && item.phase !== "completed") return false;
    if (selectedErrorLayer === "error" && item.phase !== "failed") return false;
    if (["transport", "jsonrpc", "tool"].includes(selectedErrorLayer) && item.errorLayer !== selectedErrorLayer) return false;
    return true;
  }).sort((a, b) => b.createdAt.localeCompare(a.createdAt)).map((item): McpLogRow => ({
    ...item,
    requestUid: item.attemptUid ?? item.requestUid,
    parentRequestUid: item.requestUid,
    mcpRouteId: null,
    mcpRouteSlug: "",
    mcpRouteName: "",
    mcpRouteIcon: "",
    mcpRouteDeleted: false,
    statusCode: item.statusCode ?? 0,
    rpcErrorCode: null,
    toolIsError: item.errorLayer === "tool",
    upstreamToolName: null,
    requestBytes: 0,
    responseBytes: 0,
    totalDurationMs: 0,
    gatewayOverheadMs: 0,
    sessionInitMs: 0,
    billingAmount: null,
    billingCurrency: null,
    billingStatus: null,
    livePhase: item.phase,
    liveRoot: item.requestUid,
  })) : [];
  const liveIds = new Set(liveItems.map((item) => item.requestUid));
  const finishedRoots = new Map(liveRequests
    .filter((item) => item.attemptUid && (item.phase === "completed" || item.phase === "failed"))
    .map((item) => [item.attemptUid, item.requestUid]));
  const items = [...liveItems, ...historyItems.filter((item) => !liveIds.has(item.requestUid))];
  const total = resp?.total ?? 0;
  const totalPages = Math.max(1, Math.ceil(total / Math.max(1, pageSize)));
  const endpoints = useMemo(() => resp?.endpoints ?? [], [resp]);
  const servers = useMemo(() => resp?.servers ?? [], [resp]);

  const columns = useMemo<ColumnDef<McpLogRow>[]>(
    () => [
      {
        id: "status",
        meta: { label: t("mcpLogs.columns.status") },
        header: () => t("mcpLogs.columns.status"),
        cell: ({ row }) => <McpStatusCell item={row.original} />,
      },
      {
        id: "attempt",
        meta: { label: t("mcpLogs.columns.attempt") },
        header: () => <div className="text-center">{t("mcpLogs.columns.attempt")}</div>,
        cell: ({ row: { original: item } }) =>
          item.attemptIndex > 1 || item.isFallback ? (
            <div className="text-center">
              <span className="mono inline-block rounded bg-violet-500/10 px-1.5 py-0.5 text-[11px] font-medium tabular-nums text-violet-800 dark:text-violet-300">
                {item.isFallback ? `FB #${item.attemptIndex}` : `#${item.attemptIndex}`}
              </span>
            </div>
          ) : null,
      },
      {
        id: "endpoint",
        accessorKey: "mcpEndpointName",
        meta: { label: t("mcpLogs.columns.endpoint") },
        header: () => t("mcpLogs.columns.endpoint"),
        cell: ({ row: { original: item } }) => {
          if (!item.mcpEndpointId) {
            return (
              <span className="inline-flex items-center gap-1.5 text-sm font-medium">
                <Cpu className="size-4" />{t("logs.system")}
              </span>
            );
          }
          return (
            <Link
              to={`/mcp-endpoints?edit=${encodeURIComponent(item.mcpEndpointId)}`}
              onClick={(event) => { event.stopPropagation(); }}
              className="-ms-2 block max-w-32 rounded-md px-2 py-1 hover:bg-muted/80 2xl:max-w-48"
            >
              <EntityDisplay
                id={item.mcpEndpointSlug || item.mcpEndpointId}
                name={item.mcpEndpointName || item.mcpEndpointId}
                icon={item.mcpEndpointIcon}
                subtitle={item.mcpEndpointSlug || item.mcpEndpointId}
                size={18}
                className="gap-1.5"
              />
            </Link>
          );
        },
      },
      {
        id: "server",
        accessorKey: "mcpServerName",
        meta: { label: t("mcpLogs.columns.server") },
        header: () => t("mcpLogs.columns.server"),
        cell: ({ row: { original: item } }) => {
          if (!item.mcpServerId || item.mcpServerSlug === "linguist-admin") return null;
          return (
            <Link
              to={`/mcp-servers?edit=${encodeURIComponent(item.mcpServerId)}`}
              onClick={(event) => { event.stopPropagation(); }}
              className="-ms-2 block max-w-32 rounded-md px-2 py-1 hover:bg-muted/80 2xl:max-w-48"
            >
              <EntityDisplay
                id={item.mcpServerSlug || item.mcpServerId}
                name={item.mcpServerName || item.mcpServerId}
                icon={item.mcpServerIcon}
                subtitle={item.mcpServerSlug}
                size={18}
                className="gap-1.5"
              />
            </Link>
          );
        },
      },
      {
        id: "tool",
        accessorKey: "toolName",
        meta: { label: t("mcpLogs.columns.tool") },
        header: () => t("mcpLogs.columns.tool"),
        cell: ({ row: { original: item } }) => (
          <div className="min-w-0 max-w-36 2xl:max-w-56">
            <div className="mono truncate text-xs font-semibold text-foreground">
              {item.toolName || "—"}
            </div>
          </div>
        ),
      },
      {
        id: "method",
        accessorKey: "rpcMethod",
        meta: { label: t("mcpLogs.columns.method") },
        header: () => t("mcpLogs.columns.method"),
        cell: ({ row: { original: item } }) => (
          <div className="max-w-56">
            <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
              <span className="mono truncate">{item.rpcMethod}</span>
              {item.callKind === "protocol" || item.callKind === "probe" ? (
                <Badge variant="outline" className="h-4 px-1 py-0 text-[10px]">
                  {item.callKind === "probe" ? t("mcpLogs.probeFrameBadge") : t("mcpLogs.protocolFrameBadge")}
                </Badge>
              ) : null}
            </div>
          </div>
        ),
      },
      {
        id: "transport",
        accessorKey: "transportType",
        meta: { label: t("mcpLogs.columns.transport") },
        header: () => t("mcpLogs.columns.transport"),
        cell: ({ row: { original: item } }) => (
          <McpTransportLabel type={item.transportType} compact />
        ),
      },
      {
        id: "payload",
        accessorKey: "responseBytes",
        meta: { label: t("mcpLogs.columns.payload") },
        header: () => t("mcpLogs.columns.payload"),
        cell: ({ row: { original: item } }) => {
          if (item.livePhase) return <span className="text-muted-foreground">—</span>;
          const totalBytes = item.requestBytes + item.responseBytes;
          return (
            <Tooltip>
              <TooltipTrigger asChild>
                <div tabIndex={0} className="flex w-fit items-center gap-2 tabular-nums">
                  <span className="mono text-xs font-semibold">
                    {formatBytesCompact(totalBytes)}
                  </span>
                  <span className="mono flex flex-col text-[10px] leading-3.5 text-muted-foreground">
                    <span className="text-sky-700 dark:text-sky-400">
                      ↑ {formatBytesCompact(item.requestBytes)}
                    </span>
                    <span className="text-emerald-700 dark:text-emerald-400">
                      ↓ {formatBytesCompact(item.responseBytes)}
                    </span>
                  </span>
                </div>
              </TooltipTrigger>
              <TooltipContent side="top" className="mono space-y-0.5 text-xs">
                <div>{t("mcpLogs.reqPayload", { bytes: item.requestBytes.toLocaleString() })}</div>
                <div>{t("mcpLogs.respPayload", { bytes: item.responseBytes.toLocaleString() })}</div>
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "billing",
        accessorKey: "billingAmount",
        meta: { label: t("mcpLogs.columns.billing") },
        header: () => t("mcpLogs.columns.billing"),
        cell: ({ row: { original: item } }) => {
          if (item.billingAmount == null) {
            return <span className="mono text-xs text-muted-foreground">—</span>;
          }
          const currency = item.billingCurrency ?? "CNY";
          const flag = currencyFlag(currency);
          return (
            <Tooltip>
              <TooltipTrigger asChild>
                <span
                  tabIndex={0}
                  className="mono inline-flex flex-col items-start rounded-sm text-xs font-medium"
                >
                  <span>{formatLogAmount(item.billingAmount)}</span>
                  <span className="inline-flex items-center gap-1 text-[11px] leading-4 text-muted-foreground">
                    {flag ? (
                      <span className="text-xs leading-none" aria-hidden="true">
                        {flag}
                      </span>
                    ) : null}
                    {currency}
                  </span>
                </span>
              </TooltipTrigger>
              <TooltipContent sideOffset={4} className="mono">
                {currency} {item.billingAmount.toFixed(4)}
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "latency",
        accessorKey: "totalDurationMs",
        meta: { label: t("mcpLogs.columns.latency") },
        header: () => <div className="text-end">{t("mcpLogs.columns.latency")}</div>,
        cell: ({ row: { original: item } }) => (
          item.livePhase ? <div className="text-end text-muted-foreground">—</div> : <div className="text-end tabular-nums">
            <div className={`mono text-xs font-semibold ${latencyColorClass(item.totalDurationMs)}`}>
              {formatMs(item.totalDurationMs)}
            </div>
            <div className="mono text-[11px] text-muted-foreground">
              {t("mcpLogs.gatewayLatency", { ms: formatMs(item.gatewayOverheadMs) })}
            </div>
          </div>
        ),
      },
      {
        id: "time",
        accessorKey: "createdAt",
        enableHiding: false,
        meta: { label: t("mcpLogs.columns.time") },
        header: () => <div className="text-end">{t("mcpLogs.columns.time")}</div>,
        cell: ({ row: { original: item } }) => (
          <div className="flex items-center justify-end gap-1">
            <McpLogTime iso={item.createdAt} formatters={formatters} />
            <DropdownMenu modal={false}>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="size-8 shrink-0"
                  aria-label={t("common.actions")}
                >
                  <MoreVertical className="size-4" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {item.livePhase ? (
                  <DropdownMenuItem onSelect={() => { setSelectedRow(item); }}>
                    <Eye className="size-4" />
                    {t("mcpLogs.viewDetails")}
                  </DropdownMenuItem>
                ) : <DropdownMenuItem asChild>
                  <Link
                    to={`/mcp-logs/${encodeURIComponent(item.requestUid)}`}
                    state={listStateFor(location.search)}
                  >
                    <Eye className="size-4" />
                    {t("mcpLogs.viewDetails")}
                  </Link>
                </DropdownMenuItem>}
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        ),
      },
    ],
    [formatters, location.search, t],
  );

  const filters = useMemo<ReadonlyArray<DataTableFilterConfig>>(
    () => [
      {
        columnId: "endpoint",
        title: t("mcpLogs.filters.endpoint"),
        singleSelect: true,
        value: selectedEndpoint ? [selectedEndpoint] : [],
        onChange: (vals) => {
          updateParams((next) => {
            if (vals[0]) next.set("endpoint", vals[0]);
            else next.delete("endpoint");
            next.delete("page");
          });
        },
        options: endpoints.map((e) => ({
          label: e.name,
          sublabel: e.slug || e.id,
          value: e.id,
          renderIcon: () =>
            e.icon ? (
              <LobeIcon key={`${e.id}:${e.icon}`} slug={e.icon} label={e.name} size={16} />
            ) : (
              <Plug className="size-4 shrink-0 text-muted-foreground" />
            ),
        })),
      },
      {
        columnId: "server",
        title: t("mcpLogs.filters.server"),
        singleSelect: true,
        value: selectedServer ? [selectedServer] : [],
        onChange: (vals) => {
          updateParams((next) => {
            if (vals[0]) next.set("server", vals[0]);
            else next.delete("server");
            next.delete("page");
          });
        },
        options: servers.filter((server) => server.slug !== "linguist-admin").map((s) => ({
          label: s.name,
          sublabel: s.slug || s.id,
          value: s.id,
          renderIcon: () =>
            s.icon ? (
              <LobeIcon key={`${s.id}:${s.icon}`} slug={s.icon} label={s.name} size={16} />
            ) : (
              <Wrench className="size-4 shrink-0 text-muted-foreground" />
            ),
        })),
      },
      {
        columnId: "status",
        title: t("mcpLogs.filters.status"),
        singleSelect: true,
        value: selectedErrorLayer ? [selectedErrorLayer] : [],
        onChange: (vals) => {
          updateParams((next) => {
            if (vals[0]) next.set("status", vals[0]);
            else next.delete("status");
            next.delete("page");
          });
        },
        options: [
          { label: t("mcpLogs.filters.ok"), value: "ok", icon: CircleCheck },
          { label: t("mcpLogs.filters.allErrors"), value: "error", icon: CircleX },
          { label: t("mcpLogs.filters.transport"), value: "transport", icon: ShieldAlert },
          { label: t("mcpLogs.filters.jsonrpc"), value: "jsonrpc", icon: AlertTriangle },
          { label: t("mcpLogs.filters.tool"), value: "tool", icon: Wrench },
        ],
      },
      {
        columnId: "method",
        title: t("mcpLogs.columns.method"),
        singleSelect: true,
        value: selectedMethod ? [selectedMethod] : [],
        onChange: ([value]) => {
          updateParams((next) => {
            if (value) next.set("method", value);
            else next.delete("method");
            next.delete("page");
          });
        },
        options: RPC_METHODS.map((method) => ({
          label: method.slice(method.lastIndexOf("/") + 1),
          sublabel: method.includes("/") ? method : undefined,
          value: method,
        })),
      },
    ],
    [endpoints, servers, selectedEndpoint, selectedServer, selectedErrorLayer, selectedMethod, updateParams, t],
  );

  const isFiltered = Boolean(
    selectedEndpoint || selectedServer || selectedErrorLayer || selectedMethod || showAllKinds || dateFrom || dateTo || start || end,
  );

  return (
    <>
      <McpLogsHeader />

      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">{t("mcpLogs.title")}</h1>
          <p className="text-sm text-muted-foreground">{t("mcpLogs.subtitle")}</p>
        </div>

        <DataTable
          columns={columns}
          initialColumnVisibility={{ billing: false }}
          mobileColumnVisibility={MOBILE_COLUMN_VISIBILITY}
          data={items}
          isLoading={isRefreshing && !resp}
          isFetching={isRefreshing && Boolean(resp)}
          hideSearch
          filters={filters}
          extraFilters={
            <DateRangeFilter
              from={dateFrom}
              to={dateTo}
              onChange={(from, to) => {
                updateParams((next) => {
                  next.delete("start");
                  next.delete("end");
                  if (from) next.set("from", from);
                  else next.delete("from");
                  if (to) next.set("to", to);
                  else next.delete("to");
                  next.delete("page");
                });
              }}
            />
          }
          isFiltered={isFiltered}
          onResetFilters={() => {
            updateParams((next) => {
              next.delete("endpoint");
              next.delete("server");
              next.delete("status");
              next.delete("kind");
              next.delete("method");
              next.delete("start");
              next.delete("end");
              next.delete("from");
              next.delete("to");
              next.delete("page");
            });
          }}
          emptyMessage={t("mcpLogs.empty")}
          manualPagination
          pageIndex={Math.max(0, page - 1)}
          pageSize={pageSize}
          pageCount={totalPages}
          totalRows={total}
          pageSizeOptions={[20, 50, 100]}
          onPaginationChange={(next) => {
            updateParams((params) => {
              if (next.pageSize !== pageSize) {
                params.set("page_size", String(next.pageSize));
                params.delete("page");
              } else if (next.pageIndex > 0) {
                params.set("page", String(next.pageIndex + 1));
              } else {
                params.delete("page");
              }
            });
          }}
          getRowId={(item) => {
            const root = item.liveRoot ?? finishedRoots.get(item.requestUid);
            return root ? `request-${root}` : `attempt-${item.requestUid}`;
          }}
          renderRowDecoration={(row) => <RequestRowDecoration rowVersion={row.original} active={isActivePhase(row.original.livePhase)} />}
          getRowProps={(row) => ({ className: isActivePhase(row.original.livePhase) ? "logs-request-row logs-active-row bg-primary/[0.035]" : "logs-request-row" })}
        />
      </Main>

      <Sheet
        open={Boolean(selectedRow)}
        onOpenChange={(open) => {
          if (!open) setSelectedRow(null);
        }}
      >
        <SheetContent className="w-full overflow-y-auto sm:max-w-lg">
          {selectedRow ? (
            <>
              <SheetHeader>
                <SheetTitle className="mono text-base">
                  {selectedRow.toolName || selectedRow.rpcMethod}
                </SheetTitle>
                <SheetDescription className="mono text-xs">
                  {selectedRow.requestUid}
                </SheetDescription>
              </SheetHeader>
              <div className="space-y-4 px-4 pb-6 text-sm">
                <div className="grid grid-cols-2 gap-3 rounded-lg border p-3 text-xs">
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.callTime")}</div>
                    <div className="mono mt-0.5 font-medium">
                      {formatShortDateTime(selectedRow.createdAt)}
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.statusLayer")}</div>
                    <div className="mt-0.5">
                      <McpStatusCell item={selectedRow} />
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.endpoint")}</div>
                    <div className="mt-0.5 font-medium">{selectedRow.mcpEndpointId ? selectedRow.mcpEndpointName : t("logs.system")}</div>
                  </div>
                  {selectedRow.mcpServerSlug !== "linguist-admin" && (
                    <div>
                      <div className="text-muted-foreground">{t("mcpLogs.sheet.server")}</div>
                      <div className="mt-0.5 font-medium">{selectedRow.mcpServerName}</div>
                    </div>
                  )}
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.rpcMethod")}</div>
                    <div className="mono mt-0.5">{selectedRow.rpcMethod}</div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.transport")}</div>
                    <div className="mt-0.5"><McpTransportLabel type={selectedRow.transportType} /></div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.upstreamTool")}</div>
                    <div className="mono mt-0.5">
                      {selectedRow.upstreamToolName ?? selectedRow.toolName ?? "—"}
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">
                      {t("mcpLogs.sheet.attemptFallback")}
                    </div>
                    <div className="mono mt-0.5">
                      #{selectedRow.attemptIndex}
                      {selectedRow.isFallback ? " (Fallback)" : ""}
                    </div>
                  </div>
                </div>

                <div className="grid grid-cols-3 gap-2 rounded-lg border p-3 text-xs">
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.totalDuration")}</div>
                    <div className="mono mt-0.5 font-semibold">
                      {formatMs(selectedRow.totalDurationMs)}
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">
                      {t("mcpLogs.sheet.gatewayOverhead")}
                    </div>
                    <div className="mono mt-0.5 font-semibold">
                      {formatMs(selectedRow.gatewayOverheadMs)}
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.sessionInit")}</div>
                    <div className="mono mt-0.5 font-semibold">
                      {formatMs(selectedRow.sessionInitMs)}
                    </div>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-3 rounded-lg border p-3 text-xs">
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.payloadSizes")}</div>
                    <div className="mono mt-0.5 font-medium">
                      ↑ {formatBytesCompact(selectedRow.requestBytes)} · ↓{" "}
                      {formatBytesCompact(selectedRow.responseBytes)}
                    </div>
                  </div>
                  <div>
                    <div className="text-muted-foreground">{t("mcpLogs.sheet.billing")}</div>
                    <div className="mono mt-0.5 font-medium">
                      {selectedRow.billingAmount != null
                        ? `${selectedRow.billingCurrency ?? "CNY"} ${selectedRow.billingAmount.toFixed(4)}`
                        : t("mcpLogs.sheet.freeOrUnbilled")}
                    </div>
                  </div>
                </div>
              </div>
            </>
          ) : null}
        </SheetContent>
      </Sheet>
    </>
  );
}

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import type { ColumnDef } from "@tanstack/react-table";
import { useTranslation } from "react-i18next";
import { Bot, Boxes, FolderKanban, GitBranch, Plug, Server, Webhook, Wrench } from "lucide-react";
import { toast } from "sonner";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtime } from "@/context/realtime-provider";
import { wsClient } from "@/lib/ws-client";
import { catalogPath } from "@/features/catalog/navigation";
import { splitScriptSlug } from "@/features/catalog/script-io";
import { scriptHookIcon } from "@/features/catalog/script-hook-icon";
import { REQUEST_PHASES, isActivePhase, parseRequestPhase } from "@/features/logs/lifecycle";
import { dateRangeBounds, isWithinDateRange, parseLocalDate } from "@/features/logs/date-range";
import { DateRangeFilter } from "@/features/logs/components/date-range-filter";
import { PHASE_ICONS } from "@/features/logs/components/phase-icons";
import { RequestRowDecoration } from "@/features/logs/components/request-row-decoration";
import "@/features/logs/components/requests-table.css";
import { DataTable, type DataTableFilterConfig } from "@/components/data-table";
import { EntityDisplay } from "@/components/entity-display";
import { ScriptLangIcon } from "@/components/script-lang-icon";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { fetchScriptLogs } from "./api";
import type { ScriptEntity, ScriptLog, ScriptLogsResponse, ScriptOwnerKind } from "./types";

const HOOKS = [
  "onIngress", "onRoute", "onPrepareAttempt", "onResponseHeaders", "onResponse",
  "onStreamEvent", "onUpstreamError", "onBilling", "onFinalize", "onHealthCheck",
  "onMcpIngress", "onMcpListTools", "onMcpRoute", "onMcpPrepareAttempt", "onMcpResponse",
  "onMcpStreamEvent", "onMcpUpstreamError", "onMcpBilling", "onMcpFinalize", "onMcpHealthCheck",
];
const EMPTY: ScriptLog[] = [];

function withQuery(path: string, query: Record<string, string>): string {
  const qs = new URLSearchParams(query).toString();
  return qs ? `${path}?${qs}` : path;
}

function entityUrl(kind: ScriptOwnerKind, entityId: string, parentId?: string, extra?: Record<string, string>): string | undefined {
  switch (kind) {
    case "provider":
      return catalogPath("providers", { edit: entityId, ...extra });
    case "model":
      return catalogPath("provider-models", { edit: entityId, ...(parentId ? { provider_id: parentId } : {}), ...extra });
    case "project":
      return catalogPath("projects", { edit: entityId, ...extra });
    case "callModel":
      return catalogPath("project-models", { edit: entityId, ...(parentId ? { project_id: parentId } : {}), ...extra });
    case "route":
      return catalogPath("routes", { edit: entityId, ...extra });
    case "mcpServer":
      return withQuery("/mcp-servers", { edit: entityId, ...extra });
    case "mcpTool":
      return parentId ? withQuery("/mcp-servers", { edit: parentId, ...extra }) : undefined;
    case "mcpEndpoint":
      return withQuery("/mcp-endpoints", { edit: entityId, ...extra });
    case "mcpRoute":
      return withQuery("/mcp-routes", { edit: entityId, ...extra });
  }
}

function entityLink(entity: ScriptEntity, kind: ScriptOwnerKind, available: boolean, parentId?: string) {
  const subtitle = kind === "model" || kind === "callModel" || kind === "mcpTool" ? entity.slug || entity.id : undefined;
  const to = available ? entityUrl(kind, entity.id, parentId) : undefined;
  if (!to) return <EntityDisplay id={entity.id} slug={entity.slug} name={entity.name} icon={entity.icon} size={16} className="gap-1.5" subtitle={subtitle} />;
  return <Button variant="ghost" size="sm" className="-mx-1 -my-1 h-auto min-w-0 max-w-full justify-start px-1 py-1 text-start font-normal hover:bg-muted/80" asChild>
    <Link to={to} state="catalog-row"><EntityDisplay id={entity.id} slug={entity.slug} name={entity.name} icon={entity.icon} size={16} className="gap-1.5" subtitle={subtitle} /></Link>
  </Button>;
}

function scriptEditorUrl(item: ScriptLog, available: Record<string, string[]>): string | undefined {
  const { kind, entity, parent } = item.owner;
  if (!(available[kind] ?? []).includes(entity.id) || !(available.scripts ?? []).includes(item.scriptId)) return undefined;
  if (kind === "mcpTool") return undefined;
  return entityUrl(kind, entity.id, parent?.id, { tab: "scripts", script: item.scriptId });
}

const OWNER_ICONS: Record<ScriptOwnerKind, typeof Server> = {
  provider: Server,
  model: Bot,
  project: FolderKanban,
  callModel: Boxes,
  route: GitBranch,
  mcpServer: Plug,
  mcpEndpoint: Webhook,
  mcpRoute: GitBranch,
  mcpTool: Wrench,
};

function ownerCell(item: ScriptLog, available: Record<string, string[]>) {
  const { kind, entity, parent } = item.owner;
  const parentKind: ScriptOwnerKind = kind === "model" ? "provider" : kind === "callModel" ? "project" : "mcpServer";
  return <div className="flex min-w-0 items-center gap-2">
    {parent ? <>{entityLink(parent, parentKind, (available[parentKind] ?? []).includes(parent.id))}<span className="text-muted-foreground" aria-hidden="true">›</span></> : null}
    {entityLink(entity, kind, kind !== "mcpTool" && (available[kind] ?? []).includes(entity.id), parent?.id)}
  </div>;
}

export function ScriptLogsPage() {
  const { t, i18n } = useTranslation();
  const { preferences } = usePreferences();
  const { isLiveWs } = useRealtime();
  const [params, setParams] = useSearchParams();
  const status = parseRequestPhase(params.get("status"));
  const hook = params.get("hook") ?? "";
  const ownerKind = params.get("owner") ?? "";
  const search = params.get("q") ?? "";
  const from = parseLocalDate(params.get("from") ?? "") ? params.get("from") ?? "" : "";
  const to = parseLocalDate(params.get("to") ?? "") ? params.get("to") ?? "" : "";
  const page = Math.max(1, Number(params.get("page")) || 1);
  const sizeParam = Number(params.get("page_size"));
  const pageSize = [20, 50, 100].includes(sizeParam) ? sizeParam : preferences.defaultLogsPageSize;
  const bounds = useMemo(() => dateRangeBounds(from, to), [from, to]);
  const [history, setHistory] = useState<{ key: string; data: ScriptLogsResponse } | null>(null);
  const [live, setLive] = useState<ScriptLog[]>(EMPTY);
  const [dropped, setDropped] = useState(0);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [now, setNow] = useState(() => Date.now());
  const query = useMemo(() => ({ q: search, status, hook, owner: ownerKind, ...bounds, page, pageSize }), [search, status, hook, ownerKind, bounds, page, pageSize]);
  const queryKey = JSON.stringify(query);
  const update = useCallback((changes: Record<string, string>) => { setParams((prev) => {
    const next = new URLSearchParams(prev);
    for (const [key, value] of Object.entries(changes)) {
      if (value) next.set(key, value);
      else next.delete(key);
    }
    if (!("page" in changes)) next.delete("page");
    return next;
  }, { replace: true }); }, [setParams]);

  useEffect(() => {
    const controller = new AbortController();
    const load = () => {
      void fetchScriptLogs(query, controller.signal).then((data) => {
        if (controller.signal.aborted) return;
        setHistory({ key: queryKey, data });
        setDropped(data.dropped);
        setError("");
        setLoading(false);
      }).catch((err: unknown) => {
        if (!controller.signal.aborted) { setError(err instanceof Error ? err.message : t("scriptLogsExtras.loadFailed")); setLoading(false); }
      });
    };
    setLoading(true);
    load();
    const timer = window.setInterval(load, Math.max(2000, preferences.pollingIntervalMs || 5000));
    return () => { controller.abort(); window.clearInterval(timer); };
  }, [query, queryKey, preferences.pollingIntervalMs, t]);

  useEffect(() => {
    if (!isLiveWs) { setLive(EMPTY); return; }
    return wsClient.subscribe("stats.scriptLogLifecycle", {}, (payload) => {
      const snapshot = payload as { items: ScriptLog[]; dropped: number };
      setLive(snapshot.items);
      setDropped(snapshot.dropped);
    });
  }, [isLiveWs]);
  useEffect(() => {
    const timer = window.setInterval(() => { setNow(Date.now()); }, 1000);
    return () => { window.clearInterval(timer); };
  }, []);

  const data = history?.key === queryKey ? history.data : undefined;
  const rows = useMemo(() => {
    const persisted = data?.items ?? EMPTY;
    const matched = page === 1 && isLiveWs ? live.filter((item) => {
      const matchText = !search || `${item.scriptName} ${item.scriptSlug}`.toLocaleLowerCase().includes(search.toLocaleLowerCase());
      return matchText && (!status || item.status === status) && (!hook || item.hook === hook) && (!ownerKind || item.owner.kind === ownerKind) && isWithinDateRange(item.startedAt, bounds);
    }) : EMPTY;
    const byId = new Map(persisted.map((item) => [item.invocationId, item]));
    for (const item of matched) byId.set(item.invocationId, item);
    return [...byId.values()].sort((a, b) => b.startedAt.localeCompare(a.startedAt));
  }, [data, live, page, isLiveWs, search, status, hook, ownerKind, bounds]);

  const phaseLabels = useMemo<Record<string, string>>(() => ({
    received: t("scriptLogsExtras.phases.received"),
    sending: t("scriptLogsExtras.phases.sending"),
    waiting: t("scriptLogsExtras.phases.waiting"),
    transferring: t("scriptLogsExtras.phases.transferring"),
    completed: t("scriptLogsExtras.phases.completed"),
    failed: t("scriptLogsExtras.phases.failed"),
  }), [t]);
  const columns = useMemo<ColumnDef<ScriptLog>[]>(() => [
    { id: "status", header: () => t("scriptLogs.status"), cell: ({ row: { original: item } }) => {
      const { Icon, className } = PHASE_ICONS[item.status];
      const label = `${phaseLabels[item.status]}${item.errorCategory ? ` · ${item.errorCategory}` : ""}`;
      return <Tooltip><TooltipTrigger asChild><span tabIndex={0} aria-label={label} className="inline-flex items-center gap-1 rounded-md p-1 focus-visible:ring-2 focus-visible:ring-ring"><Icon className={`size-4 motion-reduce:animate-none ${className}`} /></span></TooltipTrigger><TooltipContent className="max-w-80 whitespace-pre-wrap">{label}{item.errorMessage ? <><br />{item.errorMessage}</> : null}</TooltipContent></Tooltip>;
    } },
    { id: "owner", header: () => t("scriptLogs.owner"), cell: ({ row }) => { const kind = row.original.owner.kind; const Icon = OWNER_ICONS[kind]; return <span className="inline-flex items-center gap-1.5 text-xs text-foreground"><Icon className="size-4" />{t(`scriptLogsExtras.owners.${kind}` as never)}</span>; } },
    { id: "path", header: () => t("scriptLogs.path"), cell: ({ row }) => ownerCell(row.original, data?.available ?? {}) },
    { id: "script", header: () => t("scriptLogs.script"), cell: ({ row: { original: item } }) => {
      const parts = splitScriptSlug(item.scriptSlug);
      const content = <div className="flex min-w-0 items-center gap-2.5"><ScriptLangIcon ext={parts.ext} size={20} /><div className="min-w-0"><div className="truncate text-sm font-medium">{item.scriptName || item.scriptSlug}</div><div className="mono truncate text-[11px] text-muted-foreground">{parts.base || "script"}{parts.ext}</div></div></div>;
      const to = scriptEditorUrl(item, data?.available ?? {});
      return to ? <Button variant="ghost" size="sm" className="-mx-1 -my-1 h-auto max-w-full justify-start px-1 py-1 text-start font-normal hover:bg-muted/80" asChild><Link to={to} state="catalog-row">{content}</Link></Button> : content;
    } },
    { id: "hook", header: () => t("scriptLogs.entry"), cell: ({ row }) => { const Icon = scriptHookIcon(row.original.hook); return <span className="inline-flex min-w-0 items-center gap-1.5"><Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" /><span className="mono truncate text-xs">{row.original.hook}{row.original.decision ? " · " + row.original.decision : ""}</span></span>; } },
    { id: "duration", header: () => <div className="text-end">{t("scriptLogs.duration")}</div>, cell: ({ row: { original: item } }) => {
      const duration = item.durationMs ?? (item.status === "transferring" && item.executionStartedAt ? Math.max(0, now - Date.parse(item.executionStartedAt)) : null);
      return <div className="mono text-end text-xs tabular-nums">{duration == null ? "—" : duration < 1000 ? `${duration.toFixed(duration < 10 ? 1 : 0)} ms` : `${(duration / 1000).toFixed(2)} s`}</div>;
    } },
    { id: "time", header: () => <div className="text-end">{t("logs.columns.time")}</div>, cell: ({ row: { original: item } }) => {
      const date = new Date(item.startedAt);
      return <div className="mono text-end tabular-nums" title={date.toLocaleString(i18n.language)}><div className="text-[10px] text-muted-foreground">{date.toLocaleDateString(i18n.language)}</div><div className="text-xs font-semibold">{date.toLocaleTimeString(i18n.language, { hour12: false })}</div></div>;
    } },
  ], [t, i18n.language, now, phaseLabels, data?.available]);
  const filters: DataTableFilterConfig[] = [
    { columnId: "owner", title: t("scriptLogs.owner"), singleSelect: true, value: ownerKind ? [ownerKind] : [], onChange: (v) => { update({ owner: v[0] ?? "" }); }, options: Object.entries(OWNER_ICONS).map(([kind, Icon]) => ({ label: t(`scriptLogsExtras.owners.${kind}` as never), value: kind, icon: Icon })) },
    { columnId: "status", title: t("scriptLogs.status"), singleSelect: true, value: status ? [status] : [], onChange: (v) => { update({ status: v[0] ?? "" }); }, options: REQUEST_PHASES.map((p) => ({ label: phaseLabels[p] ?? p, value: p, icon: PHASE_ICONS[p].Icon })) },
    { columnId: "hook", title: t("scriptLogs.entry"), singleSelect: true, value: hook ? [hook] : [], onChange: (v) => { update({ hook: v[0] ?? "" }); }, options: HOOKS.map((h) => ({ label: h, value: h, icon: scriptHookIcon(h), sublabel: t(`catalogExtras.scriptHooks.${h}` as never) })) },
  ];

  useErrorToast(t("logs.loadFailed"), error);
  const lastDroppedRef = useRef(0);
  useEffect(() => {
    if (dropped > lastDroppedRef.current) {
      toast.warning(t("scriptLogs.omitted"), {
        description: t("scriptLogs.omittedDetail", { count: dropped }),
      });
    }
    lastDroppedRef.current = dropped;
  }, [dropped, t]);

  return <><Header fixed><Search className="me-auto min-w-0" /><div className="flex items-center gap-2"><QuickConnectButton /><RealtimeStatusBadge /><GithubLink /><LanguageSwitch /><ThemeSwitch /><ProfileDropdown /></div></Header>
    <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
      <div><h1 className="text-2xl font-bold tracking-tight">{t("scriptLogs.title")}</h1><p className="text-sm text-muted-foreground">{t("scriptLogs.subtitle")}</p></div>
      <DataTable columns={columns} data={rows} isLoading={loading && !data && rows.length === 0} searchValue={search} onSearchChange={(q) => { update({ q }); }} searchPlaceholder={t("scriptLogs.search")} filters={filters}
        extraFilters={<DateRangeFilter from={from} to={to} onChange={(f, end) => { update({ from: f, to: end }); }} />} isFiltered={Boolean(search || status || hook || ownerKind || from || to)} onResetFilters={() => { update({ q: "", status: "", hook: "", owner: "", from: "", to: "" }); }}
        emptyMessage={t(isActivePhase(status) && !isLiveWs ? "logs.liveStatusNeedsWs" : "scriptLogs.empty")}
        manualPagination showPagination={!isActivePhase(status)} pageIndex={page - 1} pageSize={pageSize} pageCount={Math.max(1, data?.totalPages ?? 1)} totalRows={data?.total ?? 0} pageSizeOptions={[20, 50, 100]}
        onPaginationChange={(next) => { if (next.pageSize !== pageSize) update({ page_size: String(next.pageSize), page: "" }); else update({ page: next.pageIndex > 0 ? String(next.pageIndex + 1) : "" }); }}
        getRowId={(item) => item.invocationId} renderRowDecoration={(row) => <RequestRowDecoration rowVersion={row.original} active={isActivePhase(row.original.status)} />}
        getRowProps={({ original }) => ({ className: isActivePhase(original.status) ? "logs-request-row logs-active-row bg-primary/[0.035]" : "logs-request-row" })} />
    </Main></>;
}

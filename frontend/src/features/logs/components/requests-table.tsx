import { memo, useMemo } from "react";
import { Link, useLocation } from "react-router";
import type { ColumnDef, Row } from "@tanstack/react-table";
import { Cpu, Eye, MoreVertical, Receipt } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatShortDateTime } from "@/lib/utils";
import { currencyFlag, formatCompactCurrencyAmount } from "@/lib/currency";
import { ModelTypeBadge } from "@/features/catalog/components/model-type-tabs";
import { isModelType, MODEL_TYPE_LIST, MODEL_TYPE_META, normalizeModelType } from "@/features/catalog/model-types";
import { catalogDetailPath } from "@/features/catalog/navigation";
import { listStateFor } from "@/components/detail-page/use-detail-back";
import type { CatalogResource, ModelType } from "@/features/catalog/types";
import { formatInteger } from "@/features/dashboard/api";
import type { FilterEntityItem, RecentRequestItem } from "@/features/dashboard/types";
import { formatMs } from "@/features/monitoring/api";
import { DataTable, type DataTableFilterConfig } from "@/components/data-table";
import { LobeIcon } from "@/components/lobe-icon";
import { EntityDisplay } from "@/components/entity-display";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { billingStatus, money } from "../api";
import { REQUEST_PHASES, getLoggedRequestPhase, isActivePhase, parseRequestPhase, type LiveRequest, type RequestPhase } from "../lifecycle";
import { DateRangeFilter } from "./date-range-filter";
import { RequestRowDecoration } from "./request-row-decoration";
import { PHASE_ICONS } from "./phase-icons";
import "./requests-table.css";

type RequestRow = RecentRequestItem & { livePhase?: RequestPhase; live?: boolean; errorCategory?: string | null };

const MOBILE_COLUMN_VISIBILITY = {
  retry: false,
  modelType: false,
  responseMode: false,
  cacheRate: false,
  billing: false,
  speed: false,
} as const;

const liveRowCache = new WeakMap<LiveRequest, RequestRow>();
const retriedRowCache = new WeakMap<RecentRequestItem, RequestRow>();

function liveRow(item: LiveRequest): RequestRow {
  const cached = liveRowCache.get(item);
  if (cached) return cached;
  const row: RequestRow = {
    ...item, statusCode: item.statusCode ?? 0,
    routeRuleId: item.routeRuleId ?? null, upstreamOutcome: null, downstreamOutcome: null, tokenSource: "pending", cacheHitRate: null,
    inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0, reasoningTokens: 0,
    totalTokens: 0, extraTokens: {}, ttftMs: 0, totalDurationMs: 0, decodeTps: 0, e2eTps: 0,
    billingCurrency: null, billingAmount: null, billingConvertedAmount: null, billingStatus: null,
    live: true, livePhase: item.phase,
  };
  liveRowCache.set(item, row);
  return row;
}

function withRetryMarker(item: RecentRequestItem): RequestRow {
  const cached = retriedRowCache.get(item);
  if (cached) return cached;
  const row = { ...item, hasRetries: true };
  retriedRowCache.set(item, row);
  return row;
}

function renderRequestRowDecoration({ original: item }: Row<RequestRow>) {
  return <RequestRowDecoration rowVersion={item} active={isActivePhase(item.livePhase)} />;
}



function StatusIcon({ item }: { item: RequestRow }) {
  const { t } = useTranslation();
  const phase = item.livePhase ?? getLoggedRequestPhase(item);
  const failed = phase === "failed";
  const { Icon, className } = PHASE_ICONS[phase];
  const error = item.errorCategory ?? (failed ? item.upstreamOutcome : null);
  // A stream can fail after upstream HTTP 200; prefer the recorded failing downstream code.
  const errorStatus = item.downstreamStatusCode && item.downstreamStatusCode >= 400
    ? item.downstreamStatusCode
    : item.statusCode >= 400 ? item.statusCode : item.upstreamStatusCode && item.upstreamStatusCode >= 400 ? item.upstreamStatusCode : null;
  const errorCode = failed && errorStatus ? String(errorStatus) : null;
  const label = `${t(`logs.phases.${phase}`)}${errorCode ? ` · HTTP ${errorCode}` : item.statusCode ? ` · HTTP ${item.statusCode}` : ""}${error ? ` · ${error}` : ""}${item.attemptIndex > 1 ? ` · #${item.attemptIndex}` : ""} · ${formatShortDateTime(item.createdAt)}`;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span tabIndex={0} aria-label={label} className="inline-flex items-center gap-1 rounded-md p-1 focus-visible:ring-2 focus-visible:ring-ring">
          <Icon className={`size-4 motion-reduce:animate-none ${className}`} />
          {errorCode ? <span className="mono rounded bg-destructive/10 px-1.5 py-0.5 text-[11px] font-medium text-destructive">{errorCode}</span> : null}
        </span>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

function formatLogAmount(amount: string): string {
  const value = Number(amount);
  if (Number.isFinite(value) && value !== 0 && Math.abs(value) < 0.01) {
    return value < 0 ? ">-0.01" : "<0.01";
  }
  return formatCompactCurrencyAmount(amount);
}

function ttftColorClass(ttftMs: number): string {
  if (ttftMs <= 350) return "text-emerald-700 dark:text-emerald-400";
  if (ttftMs <= 1200) return "text-amber-700 dark:text-amber-400";
  return "text-red-700 dark:text-red-400";
}

interface RequestEntity {
  id: string;
  slug?: string;
  name: string;
  icon: string;
}

function RequestEntityLink({ entity, to, subtitle }: {
  entity: RequestEntity;
  to?: string;
  subtitle?: string;
}) {
  const location = useLocation();
  const content = (
    <EntityDisplay
      id={entity.slug ?? ""}
      name={entity.name || entity.slug || ""}
      icon={entity.icon}
      size={16}
      className="gap-1.5"
      subtitle={subtitle}
    />
  );
  if (!to) return content;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="-mx-1 -my-1 h-auto min-w-0 max-w-full justify-start px-1 py-1 text-start font-normal hover:bg-muted/80"
      asChild
    >
      <Link to={to} state={listStateFor(location.search)}>
        {content}
      </Link>
    </Button>
  );
}

function RequestModelCell({
  owner,
  model,
  ownerResource,
  ownerAvailable,
  modelAvailable,
}: {
  owner: RequestEntity;
  model: RequestEntity;
  ownerResource: "projects" | "providers";
  ownerAvailable: boolean;
  modelAvailable: boolean;
}) {
  // The directory falls back to the internal ID if it cannot resolve an old model.
  const modelSlug = model.slug === model.id ? undefined : model.slug;
  const modelName = (model.name === model.id ? "" : model.name) || modelSlug;
  const ownerName = owner.name || owner.slug;
  if (!ownerName && !modelName) return <span className="text-muted-foreground">—</span>;

  const modelResource: CatalogResource = ownerResource === "projects" ? "project-models" : "provider-models";
  const ownerTo = ownerAvailable && owner.id ? catalogDetailPath(ownerResource, owner.id) : undefined;
  const modelTo = modelAvailable && owner.id && model.id && modelName
    ? catalogDetailPath(modelResource, model.id)
    : undefined;

  return (
    <div className="grid w-full min-w-44 max-w-72 grid-cols-[minmax(0,1.1fr)_minmax(0,0.9fr)] items-center gap-3">
      {modelName ? (
        <RequestEntityLink entity={{ ...model, slug: modelSlug, name: modelName }} to={modelTo} subtitle={modelSlug} />
      ) : <span className="text-muted-foreground">—</span>}
      {ownerName ? (
        <RequestEntityLink entity={{ ...owner, name: ownerName }} to={ownerTo} />
      ) : <span className="text-muted-foreground">—</span>}
    </div>
  );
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

const RequestTime = memo(function RequestTime({ iso, formatters }: { iso: string; formatters: ReturnType<typeof makeTimeFormatters> }) {
  const date = new Date(iso);
  const valid = !Number.isNaN(date.getTime());
  return (
    <div className="mono text-end tabular-nums" title={valid ? formatters.full.format(date) : iso}>
      <div className="text-[10px] text-muted-foreground">{valid ? formatters.day.format(date) : "—"}</div>
      <div className="text-xs font-semibold text-foreground">{valid ? formatters.time.format(date) : iso}</div>
    </div>
  );
});

interface RequestsTableProps {
  items: RecentRequestItem[];
  liveItems: LiveRequest[];
  finishedRoots: ReadonlyMap<string, string>;
  liveRetryRoots: ReadonlySet<string>;
  projects: FilterEntityItem[];
  providers: FilterEntityItem[];
  models: FilterEntityItem[];
  selectedProject: string;
  selectedProvider: string;
  selectedModel: string;
  selectedModelType: ModelType | "";
  selectedStatus: RequestPhase | "";
  isLiveWs: boolean;
  dateFrom: string;
  dateTo: string;
  page: number;
  pageSize: number;
  total: number;
  totalPages: number;
  isLoading: boolean;
  isFetching: boolean;
  onProjectChange: (projectId: string) => void;
  onProviderChange: (providerId: string) => void;
  onModelChange: (modelId: string) => void;
  onModelTypeChange: (modelType: ModelType | "") => void;
  onStatusChange: (status: RequestPhase | "") => void;
  onDateRangeChange: (from: string, to: string) => void;
  onResetFilters: () => void;
  onPageChange: (page: number) => void;
  onPageSizeChange: (pageSize: number) => void;
  onSelectBilling: (requestUid: string) => void;
}

export function RequestsTable({
  items,
  liveItems,
  finishedRoots,
  liveRetryRoots,
  projects,
  providers,
  models,
  selectedProject,
  selectedProvider,
  selectedModel,
  selectedModelType,
  selectedStatus,
  isLiveWs,
  dateFrom,
  dateTo,
  page,
  pageSize,
  total,
  totalPages,
  isLoading,
  isFetching,
  onProjectChange,
  onProviderChange,
  onModelChange,
  onModelTypeChange,
  onStatusChange,
  onDateRangeChange,
  onResetFilters,
  onPageChange,
  onPageSizeChange,
  onSelectBilling,
}: RequestsTableProps) {
  const { t, i18n } = useTranslation();
  const location = useLocation();
  const formatters = useMemo(() => makeTimeFormatters(i18n.language), [i18n.language]);

  const rows = useMemo<RequestRow[]>(() => [
    ...liveItems.map(liveRow),
    // In live mode the next attempt may have started but not reached the database yet.
    ...items.map((item) => item.attemptIndex === 1 && !item.hasRetries && liveRetryRoots.has(item.requestUid)
      ? withRetryMarker(item)
      : item),
  ], [items, liveItems, liveRetryRoots]);

  const columns = useMemo<ColumnDef<RequestRow>[]>(
    () => [
      {
        id: "status",
        meta: { label: t("logs.columns.status") },
        header: () => t("logs.columns.status"),
        cell: ({ row }) => <StatusIcon item={row.original} />,
      },
      {
        id: "retry",
        meta: { label: t("logs.columns.retry") },
        header: () => <div className="text-center">{t("logs.columns.retry")}</div>,
        cell: ({ row: { original: { attemptIndex, hasRetries } } }) =>
          attemptIndex > 1 || (attemptIndex === 1 && hasRetries) ? (
            <div className="text-center">
              <span className="mono inline-block rounded bg-violet-500/10 px-1.5 py-0.5 text-[11px] font-medium tabular-nums text-violet-800 dark:text-violet-300">
                #{attemptIndex}
              </span>
            </div>
          ) : null,
      },
      {
        id: "project",
        accessorKey: "projectName",
        meta: { label: t("logs.columns.project") },
        header: () => t("logs.columns.project"),
        cell: ({ row: { original: item } }) => item.projectId === "system" ? (
          <span className="inline-flex items-center gap-1.5 text-sm font-medium"><Cpu className="size-4" />{t("logs.system")}</span>
        ) : (
          <RequestModelCell
            owner={{ id: item.projectId, slug: item.projectSlug, name: item.projectName, icon: item.projectIcon }}
            model={{ id: item.callModelId, slug: item.callModelSlug, name: item.callModelName, icon: item.callModelIcon }}
            ownerResource="projects"
            ownerAvailable={projects.some((project) => project.id === item.projectId)}
            modelAvailable={projects.some((project) => project.id === item.projectId)}
          />
        ),
      },
      {
        id: "route",
        accessorKey: "routeRuleName",
        meta: { label: t("logs.columns.route") },
        header: () => t("logs.columns.route"),
        cell: ({ row: { original: item } }) => {
          const id = item.routeRuleId;
          if (!id) return <span className="text-muted-foreground">—</span>;
          return (
            <div className="max-w-44" title={item.routeRuleName || id}>
              <RequestEntityLink
                entity={{ id, name: item.routeRuleName || id, icon: item.routeRuleIcon ?? "" }}
                to={item.routeRuleUnavailable ? undefined : catalogDetailPath("routes", id)}
              />
            </div>
          );
        },
      },
      {
        id: "provider",
        accessorKey: "providerName",
        meta: { label: t("logs.columns.provider") },
        header: () => t("logs.columns.provider"),
        cell: ({ row: { original: item } }) => (
          <RequestModelCell
            owner={{ id: item.providerId, slug: item.providerSlug, name: item.providerName, icon: item.providerIcon }}
            model={{ id: item.modelId, slug: item.modelSlug, name: item.modelName, icon: item.modelIcon }}
            ownerResource="providers"
            ownerAvailable={providers.some((provider) => provider.id === item.providerId)}
            modelAvailable={models.some((model) => model.id === item.modelId)}
          />
        ),
      },
      {
        id: "modelType",
        accessorKey: "modelType",
        meta: { label: t("catalog.columns.modelType") },
        header: () => t("catalog.columns.modelType"),
        cell: ({ row: { original: item } }) => (
          <ModelTypeBadge type={normalizeModelType(item.modelType)} compact />
        ),
      },
      {
        id: "responseMode",
        accessorKey: "isStream",
        meta: { label: t("logs.columns.responseMode") },
        header: () => t("logs.columns.responseMode"),
        cell: ({ row: { original: { isStream } } }) => (
          <Badge variant={isStream ? "secondary" : "outline"} className="px-1.5 py-0 text-[11px]">
            {t(isStream ? "logs.streaming" : "logs.nonStreaming")}
          </Badge>
        ),
      },
      {
        id: "tokens",
        accessorKey: "totalTokens",
        meta: { label: t("logs.columns.tokens") },
        header: () => t("logs.columns.tokens"),
        cell: ({ row }) => {
          const item = row.original;
          if (item.live || item.tokenSource === "upstream_error") return <span className="text-muted-foreground">—</span>;
          return (
            <Tooltip>
              <TooltipTrigger asChild>
                <div tabIndex={0} className="flex w-fit items-center gap-1.5 sm:gap-3 tabular-nums">
                  <span className="mono text-sm font-semibold">{item.tokenSource === "fallback_estimated" ? "≈" : ""}{formatInteger(item.totalTokens)}</span>
                  <span className="mono flex flex-col text-[10px] leading-4 text-muted-foreground">
                    <span className="text-sky-700 dark:text-sky-400">↑ {formatInteger(item.inputTokens)}</span>
                    <span className="text-emerald-700 dark:text-emerald-400">↓ {formatInteger(item.outputTokens)}</span>
                  </span>
                </div>
              </TooltipTrigger>
              <TooltipContent side="top" className="mono space-y-0.5 text-xs">
                <div>{t("logs.tokens.total")}: {formatInteger(item.totalTokens)}{item.tokenSource === "fallback_estimated" ? ` · ${t("logs.estimated")}` : ""}</div>
                <div>{t("logs.tokens.cacheRead")}: {formatInteger(item.cacheReadTokens)} · {t("logs.tokens.cacheWrite")}: {formatInteger(item.cacheCreationTokens)}</div>
                {item.reasoningTokens > 0 ? <div>{t("logs.tokens.reasoning")}: {formatInteger(item.reasoningTokens)}</div> : null}
                {Object.entries(item.extraTokens).map(([key, val]) => <div key={key}>{key}: {formatInteger(val)}</div>)}
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "cacheRate", accessorKey: "cacheHitRate", meta: { label: t("logs.columns.cacheRate") },
        header: () => t("logs.columns.cacheRate"),
        cell: ({ row }) => {
          const item = row.original;
          if (item.cacheHitRate == null) return <span className="text-muted-foreground">—</span>;
          return <Tooltip><TooltipTrigger asChild><span tabIndex={0} className="mono text-xs font-medium tabular-nums">{item.cacheHitRate.toFixed(1).replace(/\.0$/, "")}%</span></TooltipTrigger><TooltipContent>{formatInteger(item.cacheReadTokens)} / {formatInteger(item.inputTokens)} tokens</TooltipContent></Tooltip>;
        },
      },
      {
        id: "billing",
        accessorKey: "billingAmount",
        meta: { label: t("logs.columns.billing") },
        header: () => t("logs.columns.billing"),
        cell: ({ row }) => {
          const { billingAmount: amount, billingCurrency: currency, billingStatus: status } = row.original;
          if (amount === null) {
            return <span className="mono text-xs text-muted-foreground">{status === null ? "—" : billingStatus(status)}</span>;
          }
          const flag = currency ? currencyFlag(currency) : "";

          return (
            <Tooltip>
              <TooltipTrigger asChild>
                <span tabIndex={0} className="mono inline-flex flex-col items-start rounded-sm text-xs font-medium focus-visible:ring-2 focus-visible:ring-ring">
                  <span>
                    {status === "estimated" ? t("logs.estimatedPrefix") : ""}
                    {formatLogAmount(amount)}
                  </span>
                  {currency ? (
                    <span className="inline-flex items-center gap-1 text-[11px] leading-4 text-muted-foreground">
                      {flag ? <span className="text-xs leading-none" aria-hidden="true">{flag}</span> : null}
                      {currency}
                    </span>
                  ) : null}
                </span>
              </TooltipTrigger>
              <TooltipContent sideOffset={4} className="mono">
                {currency ? money(amount, currency) : amount}
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "ttft",
        accessorKey: "ttftMs",
        meta: { label: t("logs.columns.ttft") },
        header: () => <div className="text-end">{t("logs.columns.ttft")}</div>,
        cell: ({ row }) => {
          const item = row.original;
          if (item.live) return <span className="block text-end text-muted-foreground">—</span>;
          const isChat = normalizeModelType(item.modelType) === "chat";
          // Old rows cannot reliably distinguish fallback elapsed time from a real TTFT.
          const ttftAvailable = isChat && item.isStream && item.firstTokenObserved === true && Number.isFinite(item.ttftMs) && item.ttftMs >= 0;
          return (
            <div className="text-end tabular-nums">
              <div className={`mono text-xs font-semibold ${ttftAvailable ? ttftColorClass(item.ttftMs) : "text-muted-foreground"}`} title={t(isChat && item.isStream ? "logs.firstTokenLatency" : "logs.nonStreaming")}>
                {ttftAvailable ? formatMs(item.ttftMs) : "—"}
              </div>
              <div className="mono text-[11px] text-muted-foreground" title={t("logs.attemptLatency")}>
                {t("logs.totalDuration", { duration: formatMs(item.totalDurationMs) })}
              </div>
            </div>
          );
        },
      },
      {
        id: "speed",
        accessorKey: "decodeTps",
        meta: { label: t("logs.columns.speed") },
        header: () => <div className="text-end">{t("logs.columns.speed")}</div>,
        cell: ({ row }) => {
          const item = row.original;
          if (item.live) return <span className="block text-end text-muted-foreground">—</span>;
          const isChat = normalizeModelType(item.modelType) === "chat";
          if (!isChat) {
            return (
              <div className="text-end tabular-nums">
                <div className="mono text-xs text-muted-foreground">—</div>
                <div className="mono text-[11px] text-muted-foreground">
                  {formatMs(item.totalDurationMs)}
                </div>
              </div>
            );
          }
          return (
            <div
              className="text-end tabular-nums"
              title={`E2E: ${item.e2eTps.toFixed(1)} tok/s · ${t("logs.columns.route")}: ${item.routeRuleName ?? item.routeRuleId ?? "—"} · Attempt #${item.attemptIndex}`}
            >
              <div className="mono text-xs font-semibold">{item.isStream && Number.isFinite(item.decodeTps) && item.decodeTps > 0 ? `${item.decodeTps.toFixed(1)} tok/s` : "—"}</div>
              <div className="mono text-[11px] text-muted-foreground">
                E2E {Number.isFinite(item.e2eTps) && item.e2eTps > 0 ? `${item.e2eTps.toFixed(1)} tok/s` : "—"}
              </div>
            </div>
          );
        },
      },
      {
        id: "time",
        accessorKey: "createdAt",
        enableHiding: false,
        meta: { label: t("logs.columns.time") },
        header: () => <div className="text-end">{t("logs.columns.time")}</div>,
        cell: ({ row: { original: item } }) => (
          <div className="flex items-center justify-end gap-1">
            <RequestTime iso={item.createdAt} formatters={formatters} />
            {item.live ? <span className="size-8 shrink-0" aria-hidden="true" /> : (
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
                  <DropdownMenuItem asChild>
                    <Link
                      to={`/model-logs/${encodeURIComponent(item.requestUid)}`}
                      state={listStateFor(location.search)}
                    >
                      <Eye className="size-4" />
                      {t("detail.viewDetail")}
                    </Link>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => { onSelectBilling(item.requestUid); }}>
                    <Receipt className="size-4" />
                    {t(item.probe ? "logs.viewProbe" : "logs.viewBilling")}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            )}
          </div>
        ),
      },
    ],
    [formatters, location.search, models, onSelectBilling, projects, providers, t],
  );

  const filters = useMemo<ReadonlyArray<DataTableFilterConfig>>(
    () => [
      {
        columnId: "project",
        title: t("logs.filters.project"),
        singleSelect: true,
        value: selectedProject ? [selectedProject] : [],
        onChange: (vals) => {
          onProjectChange(vals[0] ?? "");
        },
        options: projects.map((p) => p.id === "system" ? {
          label: t("logs.system"),
          value: p.id,
          renderIcon: () => <Cpu className="size-4 shrink-0" />,
        } : ({
          label: p.name,
          sublabel: p.slug || p.id,
          value: p.id,
          renderIcon: () => (
            <LobeIcon key={`${p.id}:${p.icon}`} slug={p.icon} label={p.name} size={16} />
          ),
        })),
      },
      {
        columnId: "provider",
        title: t("logs.filters.provider"),
        singleSelect: true,
        value: selectedProvider ? [selectedProvider] : [],
        onChange: (vals) => {
          onProviderChange(vals[0] ?? "");
        },
        options: providers.map((p) => ({
          label: p.name,
          sublabel: p.slug || p.id,
          value: p.id,
          renderIcon: () => (
            <LobeIcon key={`${p.id}:${p.icon}`} slug={p.icon} label={p.name} size={16} />
          ),
        })),
      },
      {
        columnId: "model",
        title: t("logs.filters.model"),
        singleSelect: true,
        value: selectedModel ? [selectedModel] : [],
        onChange: (vals) => {
          onModelChange(vals[0] ?? "");
        },
        options: models.map((m) => ({
          label: m.name,
          sublabel: m.slug,
          value: m.id,
          renderIcon: () => (
            <LobeIcon key={`${m.id}:${m.icon}`} slug={m.icon} label={m.name} size={16} />
          ),
        })),
      },
      {
        columnId: "modelType",
        title: t("catalog.columns.modelType"),
        singleSelect: true,
        value: selectedModelType ? [selectedModelType] : [],
        onChange: (vals) => {
          const next = vals[0] ?? "";
          onModelTypeChange(isModelType(next) ? next : "");
        },
        options: MODEL_TYPE_LIST.map((mt) => ({
          label: t(`catalogExtras.modelTypes.labels.${mt}` as never),
          value: mt,
          icon: MODEL_TYPE_META[mt].icon,
        })),
      },
      {
        columnId: "status",
        title: t("logs.filters.status"),
        singleSelect: true,
        value: selectedStatus ? [selectedStatus] : [],
        onChange: (vals) => { onStatusChange(parseRequestPhase(vals[0])); },
        options: REQUEST_PHASES.map((phase) => ({
          label: t(`logs.phases.${phase}`),
          value: phase,
          icon: PHASE_ICONS[phase].Icon,
        })),
      },
    ],
    [
      models,
      onModelChange,
      onModelTypeChange,
      onProjectChange,
      onProviderChange,
      onStatusChange,
      projects,
      providers,
      selectedModel,
      selectedModelType,
      selectedProject,
      selectedProvider,
      selectedStatus,
      t,
    ],
  );

  const liveOnly = isActivePhase(selectedStatus);
  const isFiltered = Boolean(
    selectedProject || selectedProvider || selectedModel || selectedModelType || selectedStatus || dateFrom || dateTo,
  );

  return (
    <DataTable
      columns={columns}
      initialColumnVisibility={{ route: false, ttft: false }}
      mobileColumnVisibility={MOBILE_COLUMN_VISIBILITY}
      data={rows}
      isLoading={isLoading}
      isFetching={isFetching}
      hideSearch
      filters={filters}
      extraFilters={<DateRangeFilter from={dateFrom} to={dateTo} onChange={onDateRangeChange} />}
      isFiltered={isFiltered}
      onResetFilters={onResetFilters}
      emptyMessage={t(liveOnly && !isLiveWs ? "logs.liveStatusNeedsWs" : "logs.empty")}
      manualPagination
      showPagination={!liveOnly}
      pageIndex={Math.max(0, page - 1)}
      pageSize={pageSize}
      pageCount={Math.max(1, totalPages)}
      totalRows={total}
      pageSizeOptions={[20, 50, 100]}
      onPaginationChange={(next) => {
        if (next.pageSize !== pageSize) {
          onPageSizeChange(next.pageSize);
        } else {
          onPageChange(next.pageIndex + 1);
        }
      }}
      memoizeCells
      getRowId={(item) => {
        // Keep one animation across phases/retries; the final persisted attempt inherits it.
        const root = item.live ? item.requestUid : finishedRoots.get(item.requestUid);
        return root ? `request-${root}` : `attempt-${item.requestUid}`;
      }}
      renderRowDecoration={renderRequestRowDecoration}
      getRowProps={({ original: item }) => ({
        className: isActivePhase(item.livePhase) ? "logs-request-row logs-active-row bg-primary/[0.035]" : "logs-request-row",
      })}
    />
  );
}

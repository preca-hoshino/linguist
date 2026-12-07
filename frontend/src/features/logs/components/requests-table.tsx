import { useMemo } from "react";
import { type ColumnDef } from "@tanstack/react-table";
import { CheckCircle2, Receipt, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatDateTime, formatShortDateTime } from "@/lib/utils";
import { formatInteger } from "@/features/dashboard/api";
import type { FilterEntityItem, RecentRequestItem } from "@/features/dashboard/types";
import { DataTable, type DataTableFilterConfig } from "@/components/data-table";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { billingStatus, money } from "../api";

function ttftColorClass(ttftMs: number): string {
  if (ttftMs <= 350) return "text-emerald-600 dark:text-emerald-400";
  if (ttftMs <= 1200) return "text-amber-600 dark:text-amber-400";
  return "text-red-600 dark:text-red-400";
}

function statusBadgeVariant(statusCode: number): "success" | "warning" | "destructive" {
  if (statusCode >= 200 && statusCode < 400) return "success";
  if (statusCode >= 500 || statusCode === 429) return "destructive";
  return "warning";
}

interface RequestsTableProps {
  items: RecentRequestItem[];
  projects: FilterEntityItem[];
  providers: FilterEntityItem[];
  models: FilterEntityItem[];
  selectedProject: string;
  selectedProvider: string;
  selectedModel: string;
  selectedStatus: string;
  page: number;
  pageSize: number;
  total: number;
  totalPages: number;
  isLoading: boolean;
  isFetching: boolean;
  displayCurrency: string | null;
  onProjectChange: (projectId: string) => void;
  onProviderChange: (providerId: string) => void;
  onModelChange: (modelId: string) => void;
  onStatusChange: (status: string) => void;
  onResetFilters: () => void;
  onPageChange: (page: number) => void;
  onPageSizeChange: (pageSize: number) => void;
  onSelectBilling: (requestUid: string) => void;
}

export function RequestsTable({
  items,
  projects,
  providers,
  models,
  selectedProject,
  selectedProvider,
  selectedModel,
  selectedStatus,
  page,
  pageSize,
  total,
  totalPages,
  isLoading,
  isFetching,
  displayCurrency,
  onProjectChange,
  onProviderChange,
  onModelChange,
  onStatusChange,
  onResetFilters,
  onPageChange,
  onPageSizeChange,
  onSelectBilling,
}: RequestsTableProps) {
  const { t, i18n } = useTranslation();

  const columns = useMemo<ColumnDef<RecentRequestItem>[]>(
    () => [
      {
        id: "time",
        accessorKey: "createdAt",
        meta: { label: t("logs.columns.time") },
        header: () => t("logs.columns.time"),
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="space-y-1" title={formatDateTime(item.createdAt, i18n.language)}>
              <div className="mono text-xs">{formatShortDateTime(item.createdAt)}</div>
              <div className="flex items-center gap-1">
                <Badge
                  variant={statusBadgeVariant(item.statusCode)}
                  className="mono px-1.5 py-0 text-[10px]"
                >
                  {item.statusCode}
                </Badge>
                {item.attemptIndex > 1 ? (
                  <Badge variant="outline" className="mono px-1 py-0 text-[10px]">
                    #{item.attemptIndex}
                  </Badge>
                ) : null}
              </div>
            </div>
          );
        },
      },
      {
        id: "model",
        accessorKey: "modelName",
        meta: { label: t("logs.columns.model") },
        header: () => t("logs.columns.model"),
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex items-center gap-2">
              <LobeIcon key={item.modelIcon || item.modelId} slug={item.modelIcon} label={item.modelName} size={18} />
              <span className="max-w-44 truncate font-medium" title={item.modelName}>
                {item.modelName}
              </span>
            </div>
          );
        },
      },
      {
        id: "callModel",
        accessorKey: "modelId",
        meta: { label: t("logs.columns.callModel") },
        header: () => t("logs.columns.callModel"),
        cell: ({ row }) => {
          const item = row.original;
          const mSlug = item.modelSlug || item.modelId;
          const cmSlug = item.callModelSlug || item.callModelId;
          const showCallSub = cmSlug !== mSlug;
          return (
            <div className="space-y-0.5">
              <div className="mono max-w-44 truncate text-xs font-medium" title={item.modelId}>
                {mSlug}
              </div>
              <div className="mono max-w-44 truncate text-[11px] text-muted-foreground">
                {showCallSub ? `${cmSlug} · ` : ""}
                {item.projectName}
              </div>
            </div>
          );
        },
      },
      {
        id: "provider",
        accessorKey: "providerName",
        meta: { label: t("logs.columns.provider") },
        header: () => t("logs.columns.provider"),
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex items-center gap-2">
              <LobeIcon
                key={item.providerIcon || item.providerId}
                slug={item.providerIcon}
                label={item.providerName}
                size={16}
              />
              <span className="max-w-36 truncate text-sm" title={item.providerName}>
                {item.providerName}
              </span>
            </div>
          );
        },
      },
      {
        id: "tokens",
        accessorKey: "totalTokens",
        meta: { label: t("logs.columns.tokens") },
        header: () => t("logs.columns.tokens"),
        cell: ({ row }) => {
          const item = row.original;
          const extraEntries = Object.entries(item.extraTokens);
          return (
            <Tooltip>
              <TooltipTrigger asChild>
                <div className="w-fit cursor-default space-y-0.5 tabular-nums">
                  <div className="mono text-xs font-semibold text-foreground">
                    {formatInteger(item.totalTokens)}
                  </div>
                  <div className="mono flex flex-wrap items-center gap-x-2 text-[11px] text-muted-foreground">
                    <span>
                      {t("logs.tokens.in")}{" "}
                      <span className="text-sky-600 dark:text-sky-400">
                        {formatInteger(item.inputTokens)}
                      </span>
                    </span>
                    <span>
                      {t("logs.tokens.out")}{" "}
                      <span className="text-emerald-600 dark:text-emerald-400">
                        {formatInteger(item.outputTokens)}
                      </span>
                    </span>
                    {item.cacheReadTokens > 0 ? (
                      <span>
                        {t("logs.tokens.cacheRead")}{" "}
                        <span className="text-amber-600 dark:text-amber-400">
                          {formatInteger(item.cacheReadTokens)}
                        </span>
                      </span>
                    ) : null}
                  </div>
                </div>
              </TooltipTrigger>
              <TooltipContent side="top" className="mono space-y-0.5 text-xs">
                <div>
                  {t("logs.tokens.total")}: {formatInteger(item.totalTokens)}
                </div>
                <div>
                  {t("logs.tokens.in")}: {formatInteger(item.inputTokens)} · {t("logs.tokens.out")}:{" "}
                  {formatInteger(item.outputTokens)}
                </div>
                <div>
                  {t("logs.tokens.cacheRead")}: {formatInteger(item.cacheReadTokens)}
                  {item.cacheCreationTokens > 0
                    ? ` · ${t("logs.tokens.cacheWrite")}: ${formatInteger(item.cacheCreationTokens)}`
                    : ""}
                </div>
                {item.reasoningTokens > 0 ? (
                  <div>
                    {t("logs.tokens.reasoning")}: {formatInteger(item.reasoningTokens)}
                  </div>
                ) : null}
                {extraEntries.map(([key, val]) => (
                  <div key={key}>
                    {key}: {formatInteger(val)}
                  </div>
                ))}
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "billing",
        accessorKey: "billingAmount",
        meta: { label: t("logs.columns.billing") },
        header: () => t("logs.columns.billing"),
        cell: ({ row }) => {
          const item = row.original;
          const hasCostLabel = item.billingAmount !== null || item.billingStatus !== null;
          return (
            <div className="mono text-xs">
              {hasCostLabel ? (
                <button
                  type="button"
                  className="mono cursor-pointer text-start font-medium text-primary hover:underline"
                  onClick={(e) => {
                    e.stopPropagation();
                    onSelectBilling(item.requestUid);
                  }}
                >
                  {item.billingAmount === null
                    ? billingStatus(item.billingStatus)
                    : `${item.billingStatus === "estimated" ? t("logs.estimatedPrefix") : ""}${money(item.billingAmount, item.billingCurrency)}`}
                </button>
              ) : (
                <span className="text-muted-foreground">—</span>
              )}
              {item.billingConvertedAmount &&
              displayCurrency &&
              item.billingCurrency !== displayCurrency ? (
                <div className="text-[11px] text-muted-foreground">
                  ≈ {money(item.billingConvertedAmount, displayCurrency)}
                </div>
              ) : null}
            </div>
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
          return (
            <div className="text-end tabular-nums">
              <div className={`mono text-xs font-semibold ${ttftColorClass(item.ttftMs)}`}>
                {Math.round(item.ttftMs)} ms
              </div>
              <div className="mono text-[11px] text-muted-foreground">
                {t("logs.totalDuration", { seconds: (item.totalDurationMs / 1000).toFixed(2) })}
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
          return (
            <div
              className="text-end tabular-nums"
              title={`E2E: ${item.e2eTps.toFixed(1)} tok/s · Rule: ${item.routeRuleName ?? item.routeRuleId ?? "—"} · Attempt #${item.attemptIndex}`}
            >
              <div className="mono text-xs font-semibold">{item.decodeTps.toFixed(1)} tok/s</div>
              <div className="mono text-[11px] text-muted-foreground">
                E2E {item.e2eTps.toFixed(1)}
              </div>
            </div>
          );
        },
      },
      {
        id: "detail",
        enableHiding: false,
        header: () => <div className="text-end">{t("common.actions")}</div>,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex justify-end">
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-7"
                    aria-label={t("logs.viewBilling")}
                    onClick={(e) => {
                      e.stopPropagation();
                      onSelectBilling(item.requestUid);
                    }}
                  >
                    <Receipt className="size-3.5" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{t("logs.viewBilling")}</TooltipContent>
              </Tooltip>
            </div>
          );
        },
      },
    ],
    [displayCurrency, i18n.language, onSelectBilling, t],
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
        options: projects.map((p) => ({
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
          sublabel: m.slug || m.id,
          value: m.id,
          renderIcon: () => (
            <LobeIcon key={`${m.id}:${m.icon}`} slug={m.icon} label={m.name} size={16} />
          ),
        })),
      },
      {
        columnId: "status",
        title: t("logs.filters.status"),
        singleSelect: true,
        value: selectedStatus ? [selectedStatus] : [],
        onChange: (vals) => {
          onStatusChange(vals[0] ?? "");
        },
        options: [
          {
            label: t("logs.filters.statusSuccess"),
            value: "success",
            icon: CheckCircle2,
          },
          {
            label: t("logs.filters.statusError"),
            value: "error",
            icon: TriangleAlert,
          },
        ],
      },
    ],
    [
      models,
      onModelChange,
      onProjectChange,
      onProviderChange,
      onStatusChange,
      projects,
      providers,
      selectedModel,
      selectedProject,
      selectedProvider,
      selectedStatus,
      t,
    ],
  );

  const isFiltered = Boolean(
    selectedProject || selectedProvider || selectedModel || selectedStatus,
  );

  return (
    <DataTable
      columns={columns}
      data={items}
      isLoading={isLoading}
      isFetching={isFetching}
      hideSearch
      filters={filters}
      isFiltered={isFiltered}
      onResetFilters={onResetFilters}
      emptyMessage={t("logs.empty")}
      manualPagination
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
      getRowId={(row) => `${row.requestUid}-${row.attemptIndex}`}
      onRowClick={(row) => {
        onSelectBilling(row.original.requestUid);
      }}
    />
  );
}

import { useMemo, useState } from "react";
import { Link } from "react-router";
import {
  type ColumnDef,
  type PaginationState,
  type SortingState,
  type Table as ReactTable,
} from "@tanstack/react-table";
import {
  ArrowDown,
  ArrowUp,
  Ban,
  Boxes,
  CheckCircle2,
  GripVertical,
  MoreVertical,
  Pencil,
  Trash2,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { cn } from "@/lib/utils";
import {
  DataTable,
  DataTableBulkActions,
  DataTableColumnHeader,
  type DataTableFilterConfig,
} from "@/components/data-table";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  catalogPath,
  type CatalogBatchAction,
  type CatalogResource,
  type CatalogRoute,
  type ListItems,
} from "../types";
import { MODEL_TYPE_LIST, MODEL_TYPE_META, normalizeModelType } from "../model-types";
import { AvailabilityAction, CircuitBadge, HealthBar } from "./health-history";
import { CatalogCard } from "./catalog-card";
import { ModelTypeBadge } from "./model-type-tabs";
import { Badge } from "@/components/ui/badge";
import {
  CatalogEntityCell,
  ParentEntityLinkCell,
  ScriptChainSummary,
  ShortHashBadge,
  TagsCell,
} from "./catalog-cells";

interface BuildColumnsOptions<K extends CatalogResource> {
  resource: K;
  t: TFunction;
  editPath: (item: ListItems[K], tab?: "properties" | "scripts") => string;
  canReorder: boolean;
  isBusy: boolean;
  onMove?: (item: ListItems[K], delta: -1 | 1) => void;
  onToggleEnabled: (item: ListItems[K]) => void;
  onRequestDelete: (item: ListItems[K]) => void;
}

function buildColumns<K extends CatalogResource>({
  resource,
  t,
  editPath,
  canReorder,
  isBusy,
  onMove,
  onToggleEnabled,
  onRequestDelete,
}: BuildColumnsOptions<K>): ColumnDef<ListItems[K]>[] {
  const cols: ColumnDef<ListItems[K]>[] = [
    {
      id: "select",
      enableSorting: false,
      enableHiding: false,
      header: ({ table }) => (
        <Checkbox
          checked={
            table.getIsAllPageRowsSelected() ||
            (table.getIsSomePageRowsSelected() && "indeterminate")
          }
          onCheckedChange={(value) => {
            table.toggleAllPageRowsSelected(!!value);
          }}
          aria-label={t("table.selectAll")}
          className="translate-y-[2px]"
        />
      ),
      cell: ({ row }) => (
        <Checkbox
          checked={row.getIsSelected()}
          onCheckedChange={(value) => {
            row.toggleSelected(!!value);
          }}
          aria-label={t("table.selectRow")}
          className="translate-y-[2px]"
        />
      ),
    },
    {
      id: "shortHash",
      accessorKey: "id",
      meta: { label: t("catalog.columns.id") },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t("catalog.columns.id")} />
      ),
      cell: ({ row }) => <ShortHashBadge id={row.original.id} />,
    },
    {
      id: "entity",
      accessorFn: (row) => `${row.name} ${row.slug} ${row.id}`,
      meta: { label: t("catalog.columns.entity") },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t("catalog.columns.entity")} />
      ),
      cell: ({ row }) => (
        <CatalogEntityCell
          id={row.original.id}
          slug={row.original.slug}
          name={row.original.name}
          icon={row.original.icon}
          editTo={editPath(row.original)}
        />
      ),
    },
  ];

  if (resource === "provider-models") {
    cols.push(
      {
        id: "modelType",
        accessorFn: (row) => ("modelType" in row ? (row.modelType ?? "chat") : "chat"),
        meta: { label: t("catalog.columns.modelType") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.modelType")} />
        ),
        cell: ({ row }) => {
          const item = row.original as ListItems["provider-models"];
          return <ModelTypeBadge type={item.modelType} />;
        },
      },
      {
        id: "parent",
        accessorFn: (row) =>
          "providerName" in row ? `${row.providerName} ${row.providerSlug} ${row.providerId}` : "",
        meta: { label: t("catalog.columns.parentProvider") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.parentProvider")} />
        ),
        cell: ({ row }) => {
          const item = row.original as ListItems["provider-models"];
          return (
            <ParentEntityLinkCell
              id={item.providerId}
              slug={item.providerSlug}
              name={item.providerName}
              icon={item.providerIcon}
              to={catalogPath("providers", { edit: item.providerId })}
            />
          );
        },
      },
    );
  }

  if (resource === "project-models") {
    cols.push(
      {
        id: "modelType",
        accessorFn: (row) => ("modelType" in row ? (row.modelType ?? "chat") : "chat"),
        meta: { label: t("catalog.columns.modelType") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.modelType")} />
        ),
        cell: ({ row }) => {
          const item = row.original as ListItems["project-models"];
          const mt = normalizeModelType(item.modelType);
          return (
            <div className="flex flex-col items-start gap-1">
              <ModelTypeBadge type={mt} />
              <code className="mono text-[10px] text-muted-foreground">
                {MODEL_TYPE_META[mt].endpointSuffix}
              </code>
            </div>
          );
        },
      },
      {
        id: "parent",
        accessorFn: (row) =>
          "projectName" in row ? `${row.projectName} ${row.projectSlug} ${row.projectId}` : "",
        meta: { label: t("catalog.columns.parentProject") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.parentProject")} />
        ),
        cell: ({ row }) => {
          const item = row.original as ListItems["project-models"];
          return (
            <ParentEntityLinkCell
              id={item.projectId}
              slug={item.projectSlug}
              name={item.projectName}
              icon={item.projectIcon}
              to={catalogPath("projects", { edit: item.projectId })}
            />
          );
        },
      },
    );
  }

  if (resource === "routes") {
    cols.push(
      {
        id: "position",
        accessorKey: "position",
        meta: { label: t("catalog.columns.position") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.position")} />
        ),
        cell: ({ row }) => (
          <div className="flex items-center gap-1.5">
            {canReorder ? (
              <span
                className="cursor-grab text-muted-foreground active:cursor-grabbing"
                title={t("catalog.dragToReorder")}
              >
                <GripVertical className="size-3.5" />
              </span>
            ) : null}
            <span className="mono text-xs">{row.original.position ?? "—"}</span>
          </div>
        ),
      },
      {
        id: "routeScope",
        accessorFn: (row) => ("modelType" in row ? (row.modelType ?? "global") : "global"),
        meta: { label: t("catalog.columns.routeScope") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.routeScope")} />
        ),
        cell: ({ row }) => {
          const item = row.original as CatalogRoute;
          return <ModelTypeBadge type={item.modelType ?? null} />;
        },
      },
      {
        id: "routeTopology",
        enableSorting: false,
        meta: { label: t("catalog.columns.routeTopology") },
        header: () => t("catalog.columns.routeTopology"),
        cell: ({ row }) => {
          const item = row.original as CatalogRoute;
          const cfg = item.routeConfig;
          const hasOnRoute = item.derivedHooks.includes("onRoute");
          if (!cfg) {
            return (
              <Badge variant="outline" className="px-1.5 py-0 text-[10px] font-normal text-muted-foreground">
                {hasOnRoute
                  ? t("catalogExtras.routeConfig.modeScript")
                  : t("catalogExtras.routeConfig.modeEmpty")}
              </Badge>
            );
          }
          const stratKind = cfg.strategy?.kind ?? "priority";
          const targetCount = cfg.targets?.length ?? 0;
          const projectMatch = cfg.match?.projects?.length
            ? cfg.match.projects.slice(0, 2).join(", ")
            : "*";
          const cmMatch = cfg.match?.callModels?.length
            ? cfg.match.callModels.slice(0, 2).join(", ")
            : "*";
          return (
            <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
              <Badge
                variant="outline"
                className="border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0 text-[10px] font-medium text-emerald-700 dark:text-emerald-300"
              >
                {hasOnRoute
                  ? t("catalogExtras.routeConfig.modeHybrid")
                  : t(`catalogExtras.routeConfig.strategies.${stratKind}` as never)}
              </Badge>
              <span className="mono max-w-36 truncate text-[10px] text-muted-foreground">
                {projectMatch}/{cmMatch}
              </span>
              <Badge variant="secondary" className="mono px-1.5 py-0 text-[10px]">
                {targetCount > 0
                  ? t("catalogExtras.routeConfig.targetsSummary", { count: targetCount })
                  : t("catalogExtras.routeConfig.autoPoolShort")}
              </Badge>
            </div>
          );
        },
      },
    );
  }

  cols.push({
    id: "enabled",
    accessorKey: "enabled",
    meta: { label: t("catalog.columns.status") },
    header: ({ column }) => (
      <DataTableColumnHeader column={column} title={t("catalog.columns.status")} />
    ),
    cell: ({ row }) => <CircuitBadge id={row.original.id} enabled={row.original.enabled} />,
  });

  if (resource === "providers" || resource === "projects") {
    const label = t("catalog.columns.monitoring");
    cols.push({ id: "reliability", meta: { label }, header: () => label, cell: ({ row }) => <HealthBar id={row.original.id} /> });
    cols.push({
      id: "models",
      accessorFn: (row) => ("modelCount" in row ? row.modelCount : 0),
      meta: {
        label:
          resource === "providers"
            ? t("catalog.columns.models")
            : t("catalog.columns.callModels"),
      },
      header: ({ column }) => (
        <DataTableColumnHeader
          column={column}
          title={
            resource === "providers"
              ? t("catalog.columns.models")
              : t("catalog.columns.callModels")
          }
        />
      ),
      cell: ({ row }) => {
        const item = row.original as ListItems["providers"];
        const target =
          resource === "providers"
            ? catalogPath("provider-models", { provider_id: item.id })
            : catalogPath("project-models", { project_id: item.id });
        const coveredTypes =
          resource === "projects"
            ? MODEL_TYPE_LIST.filter((mt) => (item.modelTypes?.[mt] ?? 0) > 0)
            : [];
        return (
          <div className="flex flex-col items-start gap-1">
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
              asChild
            >
              <Link to={target}>
                <Boxes className="size-3.5" />
                <span>{t("catalog.modelCount", { count: item.modelCount })}</span>
              </Link>
            </Button>
            {coveredTypes.length > 0 ? (
              <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
                {coveredTypes.map((mt) => (
                  <ModelTypeBadge key={mt} type={mt} compact />
                ))}
              </div>
            ) : null}
          </div>
        );
      },
    });
  }

  cols.push(
    {
      id: "scripts",
      accessorKey: "scriptCount",
      meta: { label: t("catalog.columns.scripts") },
      header: ({ column }) => (
        <DataTableColumnHeader column={column} title={t("catalog.columns.scripts")} />
      ),
      cell: ({ row }) => (
        <ScriptChainSummary
          scriptCount={row.original.scriptCount}
          scriptsSummary={row.original.scriptsSummary}
          derivedHooks={row.original.derivedHooks}
          editScriptsTo={editPath(row.original, "scripts")}
        />
      ),
    },
    {
      id: "tags",
      accessorFn: (row) => row.derivedTags.join(","),
      meta: { label: t("catalog.columns.tags") },
      header: () => t("catalog.columns.tags"),
      cell: ({ row }) => <TagsCell tags={row.original.derivedTags} />,
    },
    {
      id: "actions",
      enableHiding: false,
      header: () => <div className="text-end">{t("common.actions")}</div>,
      cell: ({ row, table }) => {
        const item = row.original;
        const rows = table.getRowModel().rows;
        const rowIndex = row.index;

        return (
          <div className="flex items-center justify-end gap-1">
            {canReorder && onMove ? (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  disabled={isBusy || rowIndex === 0}
                  aria-label={t("catalog.moveUp", { name: item.name || item.id })}
                  onClick={() => {
                    onMove(item, -1);
                  }}
                >
                  <ArrowUp className="size-3.5" />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  disabled={isBusy || rowIndex === rows.length - 1}
                  aria-label={t("catalog.moveDown", { name: item.name || item.id })}
                  onClick={() => {
                    onMove(item, 1);
                  }}
                >
                  <ArrowDown className="size-3.5" />
                </Button>
              </>
            ) : null}

            <DropdownMenu modal={false}>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon" className="size-8" aria-label={t("common.actions")}>
                  <MoreVertical className="size-4" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-40">
                <DropdownMenuItem asChild>
                  <Link state="catalog-row" to={editPath(item)}>
                    <Pencil className="size-4" />
                    <span>{t("catalog.actions.edit")}</span>
                  </Link>
                </DropdownMenuItem>
                <AvailabilityAction item={item} busy={isBusy} toggle={() => { onToggleEnabled(item); }} />
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  variant="destructive"
                  disabled={isBusy}
                  onClick={() => {
                    onRequestDelete(item);
                  }}
                >
                  <Trash2 className="size-4" />
                  <span>{t("catalog.actions.delete")}</span>
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        );
      },
    },
  );

  return cols;
}

function catalogEntityName(resource: CatalogResource, t: TFunction): string {
  switch (resource) {
    case "providers":
      return t("catalog.entityNames.providers");
    case "provider-models":
      return t("catalog.entityNames.provider-models");
    case "projects":
      return t("catalog.entityNames.projects");
    case "project-models":
      return t("catalog.entityNames.project-models");
    case "routes":
      return t("catalog.entityNames.routes");
  }
}

interface CatalogTableProps<K extends CatalogResource> {
  resource: K;
  items: ListItems[K][];
  isLoading: boolean;
  isFetching: boolean;
  isBusy: boolean;
  searchValue: string;
  onSearchChange: (value: string) => void;
  filters: ReadonlyArray<DataTableFilterConfig>;
  isFiltered: boolean;
  onResetFilters: () => void;
  pageIndex: number;
  pageSize: number;
  totalRows: number;
  onPaginationChange: (next: PaginationState) => void;
  editPath: (item: ListItems[K], tab?: "properties" | "scripts") => string;
  itemKey: (item: ListItems[K]) => string;
  canReorder: boolean;
  onMove?: (item: ListItems[K], delta: -1 | 1) => void;
  onReorderDrag?: (fromIndex: number, toIndex: number) => void;
  onToggleEnabled: (item: ListItems[K]) => void;
  onRequestDelete: (item: ListItems[K]) => void;
  onRequestBatch: (
    ids: string[],
    action: CatalogBatchAction,
    resetSelection: () => void,
  ) => void;
}

export function CatalogTable<K extends CatalogResource>({
  resource,
  items,
  isLoading,
  isFetching,
  isBusy,
  searchValue,
  onSearchChange,
  filters,
  isFiltered,
  onResetFilters,
  pageIndex,
  pageSize,
  totalRows,
  onPaginationChange,
  editPath,
  itemKey,
  canReorder,
  onMove,
  onReorderDrag,
  onToggleEnabled,
  onRequestDelete,
  onRequestBatch,
}: CatalogTableProps<K>) {
  const { t } = useTranslation();
  const [sorting, setSorting] = useState<SortingState>([]);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);

  const canReorderActive = canReorder && sorting.length === 0;
  const canDragRows = resource === "routes" && canReorderActive && Boolean(onReorderDrag);

  const columns = useMemo(
    () =>
      buildColumns({
        resource,
        t,
        editPath,
        canReorder: canReorderActive,
        isBusy,
        onMove,
        onToggleEnabled,
        onRequestDelete,
      }),
    [resource, t, editPath, canReorderActive, isBusy, onMove, onToggleEnabled, onRequestDelete],
  );

  const pageCount = Math.max(1, Math.ceil(totalRows / Math.max(1, pageSize)));

  const renderBulkActions = (table: ReactTable<ListItems[K]>) => {
    const selectedIds = table.getFilteredSelectedRowModel().rows.map((r) => r.original.id);
    const resetSelection = () => {
      table.resetRowSelection();
    };
    return (
      <DataTableBulkActions table={table} entityName={catalogEntityName(resource, t)}>
        <Button
          size="sm"
          variant="outline"
          className="h-8 gap-1"
          disabled={isBusy}
          onClick={() => {
            onRequestBatch(selectedIds, "enable", resetSelection);
          }}
        >
          <CheckCircle2 className="size-3.5 text-emerald-600 dark:text-emerald-400" />
          <span>{t("catalog.bulkEnable")}</span>
        </Button>

        <Button
          size="sm"
          variant="outline"
          className="h-8 gap-1"
          disabled={isBusy}
          onClick={() => {
            onRequestBatch(selectedIds, "disable", resetSelection);
          }}
        >
          <Ban className="size-3.5 text-amber-600 dark:text-amber-400" />
          <span>{t("catalog.bulkDisable")}</span>
        </Button>

        <Button
          size="sm"
          variant="destructive"
          className="h-8 gap-1"
          disabled={isBusy}
          onClick={() => {
            onRequestBatch(selectedIds, "delete", resetSelection);
          }}
        >
          <Trash2 className="size-3.5" />
          <span>{t("catalog.bulkDelete")}</span>
        </Button>
      </DataTableBulkActions>
    );
  };

  return (
    <DataTable
      columns={columns}
      data={items}
      isLoading={isLoading}
      isFetching={isFetching}
      searchValue={searchValue}
      onSearchChange={onSearchChange}
      searchPlaceholder={t("catalog.searchPlaceholder")}
      filters={filters}
      isFiltered={isFiltered}
      onResetFilters={onResetFilters}
      emptyMessage={t("catalog.empty")}
      manualPagination
      pageIndex={pageIndex}
      pageSize={pageSize}
      pageCount={pageCount}
      totalRows={totalRows}
      onPaginationChange={onPaginationChange}
      pageSizeOptions={[12, 25, 50, 100]}
      sorting={sorting}
      onSortingChange={setSorting}
      enableRowSelection
      getRowId={(row) => itemKey(row)}
      renderBulkActions={renderBulkActions}
      defaultViewMode="table"
      viewModeStorageKey={`linguist-view-mode-${resource}`}
      getRowProps={
        canDragRows
          ? (_row, idx) => ({
              draggable: !isBusy,
              onDragStart: () => {
                setDragIndex(idx);
              },
              onDragOver: (e) => {
                e.preventDefault();
                setDropIndex(idx);
              },
              onDrop: () => {
                if (dragIndex !== null && dragIndex !== idx) {
                  onReorderDrag?.(dragIndex, idx);
                }
                setDragIndex(null);
                setDropIndex(null);
              },
              onDragEnd: () => {
                setDragIndex(null);
                setDropIndex(null);
              },
              className: cn(
                dragIndex === idx && "opacity-50",
                dropIndex === idx && dragIndex !== idx && "border-t-2 border-t-primary bg-primary/5",
              ),
            })
          : undefined
      }
      renderCard={(row) => {
        const item = row.original;
        return (
          <CatalogCard
            resource={resource}
            item={item}
            editTo={editPath(item)}
            editScriptsTo={editPath(item, "scripts")}
            selected={row.getIsSelected()}
            onSelectedChange={(checked) => {
              row.toggleSelected(checked);
            }}
            onToggleEnabled={() => {
              onToggleEnabled(item);
            }}
            onDelete={() => {
              onRequestDelete(item);
            }}
            isBusy={isBusy}
          />
        );
      }}
    />
  );
}

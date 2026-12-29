import { Fragment, memo, useEffect, useState, type ReactNode } from "react";
import {
  flexRender,
  getCoreRowModel,
  getFacetedRowModel,
  getFacetedUniqueValues,
  getFilteredRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
  type ColumnDef,
  type ColumnFiltersState,
  type OnChangeFn,
  type PaginationState,
  type Row,
  type RowSelectionState,
  type SortingState,
  type Table as ReactTable,
  type VisibilityState,
} from "@tanstack/react-table";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { DataTablePagination } from "./pagination";
import {
  DataTableToolbar,
  type DataTableFilterConfig,
  type DataTableViewMode,
} from "./toolbar";

export type { DataTableViewMode, DataTableFilterConfig };

function readStoredViewMode(
  storageKey: string | undefined,
  fallback: DataTableViewMode,
): DataTableViewMode {
  if (!storageKey || typeof window === "undefined") return fallback;
  try {
    const raw = window.localStorage.getItem(storageKey);
    if (raw === "table" || raw === "cards") return raw;
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return fallback;
}

interface DataTableProps<TData, TValue> {
  columns: ColumnDef<TData, TValue>[];
  data: TData[];
  isLoading?: boolean;
  isFetching?: boolean;
  searchKey?: string;
  searchValue?: string;
  onSearchChange?: (value: string) => void;
  hideSearch?: boolean;
  searchPlaceholder?: string;
  filters?: ReadonlyArray<DataTableFilterConfig>;
  isFiltered?: boolean;
  onResetFilters?: () => void;
  emptyMessage?: string;
  manualPagination?: boolean;
  pageIndex?: number;
  pageSize?: number;
  pageCount?: number;
  totalRows?: number;
  onPaginationChange?: (next: PaginationState) => void;
  initialPageSize?: number;
  pageSizeOptions?: ReadonlyArray<number>;
  showPagination?: boolean;
  initialSorting?: SortingState;
  sorting?: SortingState;
  onSortingChange?: OnChangeFn<SortingState>;
  extraToolbarActions?: ReactNode;
  extraFilters?: ReactNode;
  enableRowSelection?: boolean | ((row: Row<TData>) => boolean);
  getRowId?: (originalRow: TData, index: number) => string;
  renderBulkActions?: (table: ReactTable<TData>) => ReactNode;
  renderCard?: (row: Row<TData>, table: ReactTable<TData>) => ReactNode;
  initialColumnVisibility?: VisibilityState;
  /** Extra columns hidden on small viewports while keeping them re-enableable. */
  mobileColumnVisibility?: VisibilityState;
  defaultViewMode?: DataTableViewMode;
  viewModeStorageKey?: string;
  cardGridClassName?: string;
  cardSkeletonCount?: number;
  onRowClick?: (row: Row<TData>) => void;
  getRowProps?: (row: Row<TData>, index: number) => React.HTMLAttributes<HTMLTableRowElement>;
  /** Optional decoration anchored to the row and rendered inside its last visible cell. */
  renderRowDecoration?: (row: Row<TData>) => ReactNode;
  /** Opt in for cells driven only by immutable row data and the column definitions. */
  memoizeCells?: boolean;
}

interface TableRowCellsProps<TData, TValue> {
  row: Row<TData>;
  columns: ColumnDef<TData, TValue>[];
  visibleColumns: ReturnType<ReactTable<TData>["getVisibleLeafColumns"]>;
  renderRowDecoration?: (row: Row<TData>) => ReactNode;
}

function TableRowCells<TData, TValue>({ row, renderRowDecoration }: TableRowCellsProps<TData, TValue>): ReactNode {
  const cells = row.getVisibleCells();
  return cells.map((cell, index) => (
    <TableCell key={cell.id}>
      {flexRender(cell.column.columnDef.cell, cell.getContext())}
      {index === cells.length - 1 ? renderRowDecoration?.(row) : null}
    </TableCell>
  ));
}

// TanStack rebuilds row/cell models when data changes, even for unchanged originals.
const MemoizedTableRowCells = memo(TableRowCells, (prev, next) =>
  prev.row.id === next.row.id && prev.row.original === next.row.original
    && prev.columns === next.columns && prev.visibleColumns === next.visibleColumns
    && prev.renderRowDecoration === next.renderRowDecoration,
) as typeof TableRowCells;

export function DataTable<TData, TValue>({
  columns,
  data,
  isLoading = false,
  isFetching = false,
  searchKey,
  searchValue,
  onSearchChange,
  hideSearch = false,
  searchPlaceholder,
  filters,
  isFiltered,
  onResetFilters,
  emptyMessage,
  manualPagination = false,
  pageIndex: controlledPageIndex,
  pageSize: controlledPageSize,
  pageCount: controlledPageCount,
  totalRows,
  onPaginationChange,
  initialPageSize = 10,
  pageSizeOptions,
  showPagination = true,
  initialSorting = [],
  sorting: controlledSorting,
  onSortingChange: setControlledSorting,
  extraToolbarActions,
  extraFilters,
  enableRowSelection = false,
  getRowId,
  renderBulkActions,
  renderCard,
  initialColumnVisibility = {},
  mobileColumnVisibility,
  defaultViewMode = "table",
  viewModeStorageKey,
  cardGridClassName = "grid gap-4 sm:grid-cols-2 xl:grid-cols-3",
  cardSkeletonCount = 6,
  onRowClick,
  getRowProps,
  renderRowDecoration,
  memoizeCells = false,
}: DataTableProps<TData, TValue>) {
  const { t } = useTranslation();
  const [internalSorting, setInternalSorting] = useState<SortingState>(initialSorting);
  const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([]);
  const [globalFilter, setGlobalFilter] = useState("");
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>(() => ({
    ...initialColumnVisibility,
    ...(mobileColumnVisibility &&
    typeof window !== "undefined" &&
    window.matchMedia("(max-width: 639px)").matches
      ? mobileColumnVisibility
      : {}),
  }));

  useEffect(() => {
    if (!mobileColumnVisibility) return;
    const query = window.matchMedia("(max-width: 639px)");
    const apply = () => {
      if (query.matches) {
        setColumnVisibility((prev) => ({ ...prev, ...mobileColumnVisibility }));
      }
    };
    query.addEventListener("change", apply);
    return () => {
      query.removeEventListener("change", apply);
    };
  }, [mobileColumnVisibility]);
  const [rowSelection, setRowSelection] = useState<RowSelectionState>({});
  const [viewMode, setViewMode] = useState<DataTableViewMode>(() =>
    readStoredViewMode(viewModeStorageKey, defaultViewMode),
  );

  const sorting = controlledSorting ?? internalSorting;
  const setSorting = setControlledSorting ?? setInternalSorting;

  const supportsCards = Boolean(renderCard);
  const activeViewMode: DataTableViewMode = supportsCards ? viewMode : "table";

  const handleViewModeChange = (nextMode: DataTableViewMode) => {
    setViewMode(nextMode);
    if (viewModeStorageKey && typeof window !== "undefined") {
      try {
        window.localStorage.setItem(viewModeStorageKey, nextMode);
      } catch {
        // Ignore storage access errors in restricted environments.
      }
    }
  };

  const paginationState: PaginationState | undefined = manualPagination
    ? {
        pageIndex: controlledPageIndex ?? 0,
        pageSize: controlledPageSize ?? initialPageSize,
      }
    : undefined;

  const table = useReactTable({
    data,
    columns,
    enableRowSelection,
    getRowId,
    manualPagination,
    pageCount: manualPagination ? Math.max(1, controlledPageCount ?? 1) : undefined,
    state: {
      sorting,
      columnFilters,
      globalFilter,
      columnVisibility,
      rowSelection,
      ...(paginationState ? { pagination: paginationState } : {}),
    },
    initialState: manualPagination
      ? undefined
      : {
          pagination: {
            pageSize: initialPageSize,
          },
        },
    onSortingChange: setSorting,
    onColumnFiltersChange: setColumnFilters,
    onGlobalFilterChange: setGlobalFilter,
    onColumnVisibilityChange: setColumnVisibility,
    onRowSelectionChange: setRowSelection,
    onPaginationChange: manualPagination
      ? (updater) => {
          const current = paginationState ?? { pageIndex: 0, pageSize: initialPageSize };
          const next = typeof updater === "function" ? updater(current) : updater;
          onPaginationChange?.(next);
        }
      : undefined,
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: manualPagination ? undefined : getPaginationRowModel(),
    getFacetedRowModel: getFacetedRowModel(),
    getFacetedUniqueValues: getFacetedUniqueValues(),
  });

  const rows = table.getRowModel().rows;
  const visibleColumns = table.getVisibleLeafColumns();
  const RowCells = memoizeCells ? MemoizedTableRowCells : TableRowCells;
  const resolvedTotalRows = totalRows ?? (manualPagination ? undefined : table.getFilteredRowModel().rows.length);

  return (
    <div className="flex flex-1 flex-col gap-4">
      <DataTableToolbar
        table={table}
        searchKey={searchKey}
        searchValue={searchValue}
        onSearchChange={onSearchChange}
        hideSearch={hideSearch}
        searchPlaceholder={searchPlaceholder}
        filters={filters}
        isFiltered={isFiltered}
        onResetFilters={onResetFilters}
        extraActions={extraToolbarActions}
        extraFilters={extraFilters}
        supportsCards={supportsCards}
        viewMode={activeViewMode}
        onViewModeChange={handleViewModeChange}
        enableRowSelection={Boolean(enableRowSelection)}
      />

      {activeViewMode === "cards" && renderCard ? (
        isLoading ? (
          <div className={cardGridClassName}>
            {Array.from({ length: cardSkeletonCount }).map((_, idx) => (
              <Skeleton key={`card-skeleton-${idx}`} className="h-44 rounded-xl" />
            ))}
          </div>
        ) : rows.length > 0 ? (
          <div className={cn(cardGridClassName, isFetching && "opacity-65 transition-opacity")}>
            {rows.map((row) => (
              <Fragment key={row.id}>{renderCard(row, table)}</Fragment>
            ))}
          </div>
        ) : (
          <div className="flex h-32 items-center justify-center rounded-md border text-sm text-muted-foreground">
            {emptyMessage ?? t("table.noResults")}
          </div>
        )
      ) : (
        <div
          className={cn(
            "overflow-hidden rounded-xl border bg-card",
            isFetching && !isLoading && "opacity-75 transition-opacity",
          )}
        >
          <Table>
            <TableHeader>
              {table.getHeaderGroups().map((headerGroup) => (
                <TableRow key={headerGroup.id}>
                  {headerGroup.headers.map((header) => (
                    <TableHead key={header.id} colSpan={header.colSpan}>
                      {header.isPlaceholder
                        ? null
                        : flexRender(header.column.columnDef.header, header.getContext())}
                    </TableHead>
                  ))}
                </TableRow>
              ))}
            </TableHeader>
            <TableBody>
              {isLoading ? (
                Array.from({ length: 5 }).map((_, rowIdx) => (
                  <TableRow key={`skeleton-${rowIdx}`}>
                    {visibleColumns.map((col) => (
                      <TableCell key={`skeleton-cell-${rowIdx}-${col.id}`}>
                        <Skeleton className="h-5 w-full min-w-10" />
                      </TableCell>
                    ))}
                  </TableRow>
                ))
              ) : rows.length > 0 ? (
                rows.map((row, idx) => {
                  const customProps = getRowProps?.(row, idx);
                  return (
                    <TableRow
                      key={row.id}
                      data-state={row.getIsSelected() ? "selected" : undefined}
                      onClick={
                        onRowClick
                          ? () => {
                              onRowClick(row);
                            }
                          : customProps?.onClick
                      }
                      {...customProps}
                      className={cn(
                        onRowClick && "cursor-pointer",
                        customProps?.className,
                      )}
                    >
                      <RowCells row={row} columns={columns} visibleColumns={visibleColumns} renderRowDecoration={renderRowDecoration} />
                    </TableRow>
                  );
                })
              ) : (
                <TableRow>
                  <TableCell
                    colSpan={Math.max(1, visibleColumns.length)}
                    className="h-24 text-center text-muted-foreground"
                  >
                    {emptyMessage ?? t("table.noResults")}
                  </TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
      )}

      {showPagination && (!manualPagination || (resolvedTotalRows ?? data.length) > 0) ? (
        <DataTablePagination
          table={table}
          pageSizeOptions={pageSizeOptions}
          totalRows={resolvedTotalRows}
          isCardView={activeViewMode === "cards"}
        />
      ) : null}

      {renderBulkActions?.(table)}
    </div>
  );
}

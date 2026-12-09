import type * as React from "react";
import { type Table } from "@tanstack/react-table";
import { ArrowDown, ArrowUp, ArrowUpDown, LayoutGrid, List, Search as SearchIcon, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { DataTableFacetedFilter, type FacetedFilterOption } from "./faceted-filter";
import { DataTableViewOptions } from "./view-options";

export type DataTableViewMode = "table" | "cards";

export interface DataTableFilterConfig {
  columnId: string;
  title: string;
  options: ReadonlyArray<FacetedFilterOption>;
  value?: string[];
  onChange?: (values: string[]) => void;
  singleSelect?: boolean;
}

interface DataTableToolbarProps<TData> {
  table: Table<TData>;
  searchPlaceholder?: string;
  searchKey?: string;
  searchValue?: string;
  onSearchChange?: (value: string) => void;
  hideSearch?: boolean;
  filters?: ReadonlyArray<DataTableFilterConfig>;
  isFiltered?: boolean;
  onResetFilters?: () => void;
  extraActions?: React.ReactNode;
  extraFilters?: React.ReactNode;
  supportsCards?: boolean;
  viewMode?: DataTableViewMode;
  onViewModeChange?: (mode: DataTableViewMode) => void;
  enableRowSelection?: boolean;
}

export function DataTableToolbar<TData>({
  table,
  searchPlaceholder,
  searchKey,
  searchValue,
  onSearchChange,
  hideSearch = false,
  filters = [],
  isFiltered: controlledFiltered,
  onResetFilters,
  extraActions,
  extraFilters,
  supportsCards = false,
  viewMode = "table",
  onViewModeChange,
  enableRowSelection = false,
}: DataTableToolbarProps<TData>) {
  const { t } = useTranslation();
  const state = table.getState();
  const isControlledSearch = onSearchChange !== undefined;
  const globalFilterStr = typeof state.globalFilter === "string" ? state.globalFilter : "";
  const activeSearchVal = isControlledSearch
    ? (searchValue ?? "")
    : searchKey
      ? ((table.getColumn(searchKey)?.getFilterValue() as string | undefined) ?? "")
      : globalFilterStr;

  const isFiltered =
    controlledFiltered ??
    (state.columnFilters.length > 0 || activeSearchVal.length > 0);
  const isCardView = supportsCards && viewMode === "cards";

  const sortableColumns = isCardView
    ? table.getAllColumns().filter((column) => column.getCanSort())
    : [];
  const activeSort = state.sorting[0];

  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <div className="flex flex-1 flex-wrap items-center gap-2">
        {!hideSearch ? (
          <div className="relative">
            <SearchIcon className="pointer-events-none absolute start-2.5 top-2 size-3.5 text-muted-foreground" />
            <Input
              placeholder={searchPlaceholder ?? t("table.searchPlaceholder")}
              value={activeSearchVal}
              onChange={(event) => {
                const next = event.target.value;
                if (isControlledSearch) {
                  onSearchChange(next);
                } else if (searchKey) {
                  table.getColumn(searchKey)?.setFilterValue(next);
                } else {
                  table.setGlobalFilter(next);
                }
              }}
              className="h-8 w-[190px] ps-8 pe-7 lg:w-[260px]"
            />
            {activeSearchVal ? (
              <button
                type="button"
                aria-label={t("common.clear")}
                onClick={() => {
                  if (isControlledSearch) {
                    onSearchChange("");
                  } else if (searchKey) {
                    table.getColumn(searchKey)?.setFilterValue("");
                  } else {
                    table.setGlobalFilter("");
                  }
                }}
                className="absolute end-1.5 top-1.5 rounded p-0.5 text-muted-foreground hover:text-foreground"
              >
                <X className="size-3.5" />
              </button>
            ) : null}
          </div>
        ) : null}

        {filters.map((filter) => {
          const column = filter.onChange ? undefined : table.getColumn(filter.columnId);
          if (!filter.onChange && !column) return null;
          return (
            <DataTableFacetedFilter
              key={filter.columnId}
              column={column}
              title={filter.title}
              options={filter.options}
              value={filter.value}
              onChange={filter.onChange}
              singleSelect={filter.singleSelect}
            />
          );
        })}

        {extraFilters}

        {isFiltered ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              if (onResetFilters) {
                onResetFilters();
              } else {
                table.resetColumnFilters();
                table.setGlobalFilter("");
              }
            }}
            className="h-8 gap-1 px-2 lg:px-3"
          >
            <span>{t("table.reset")}</span>
            <X className="size-3.5" />
          </Button>
        ) : null}
      </div>

      <div className="flex items-center gap-2">
        {extraActions}

        {isCardView && enableRowSelection && table.getRowModel().rows.length > 0 ? (
          <label className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md border px-2.5 text-xs font-medium text-muted-foreground select-none hover:text-foreground">
            <Checkbox
              checked={
                table.getIsAllPageRowsSelected() ||
                (table.getIsSomePageRowsSelected() && "indeterminate")
              }
              onCheckedChange={(value) => {
                table.toggleAllPageRowsSelected(!!value);
              }}
              aria-label={t("table.selectAll")}
            />
            <span className="hidden sm:inline">{t("table.selectAll")}</span>
          </label>
        ) : null}

        {isCardView ? (
          sortableColumns.length > 0 ? (
            <DropdownMenu modal={false}>
              <DropdownMenuTrigger asChild>
                <Button variant="outline" size="sm" className="h-8 gap-1.5">
                  {activeSort ? (
                    activeSort.desc ? (
                      <ArrowDown className="size-3.5" />
                    ) : (
                      <ArrowUp className="size-3.5" />
                    )
                  ) : (
                    <ArrowUpDown className="size-3.5" />
                  )}
                  <span>
                    {activeSort
                      ? (table.getColumn(activeSort.id)?.columnDef.meta?.label ?? activeSort.id)
                      : t("table.sortBy")}
                  </span>
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-48">
                <DropdownMenuLabel>{t("table.sortBy")}</DropdownMenuLabel>
                <DropdownMenuSeparator />
                {sortableColumns.map((column) => {
                  const label = column.columnDef.meta?.label ?? column.id;
                  const isSorted = activeSort?.id === column.id;
                  return (
                    <DropdownMenuItem
                      key={column.id}
                      onClick={() => {
                        if (!isSorted) {
                          table.setSorting([{ id: column.id, desc: true }]);
                        } else if (activeSort.desc) {
                          table.setSorting([{ id: column.id, desc: false }]);
                        } else {
                          table.setSorting([]);
                        }
                      }}
                    >
                      <span className="flex-1 truncate">{label}</span>
                      {isSorted ? (
                        activeSort.desc ? (
                          <ArrowDown className="size-3.5 shrink-0" />
                        ) : (
                          <ArrowUp className="size-3.5 shrink-0" />
                        )
                      ) : null}
                    </DropdownMenuItem>
                  );
                })}
                {activeSort ? (
                  <>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      onClick={() => {
                        table.setSorting([]);
                      }}
                    >
                      <span>{t("table.sortClear")}</span>
                    </DropdownMenuItem>
                  </>
                ) : null}
              </DropdownMenuContent>
            </DropdownMenu>
          ) : null
        ) : (
          <DataTableViewOptions table={table} />
        )}

        {supportsCards && onViewModeChange ? (
          <div
            role="group"
            aria-label={t("table.view")}
            className="inline-flex h-8 items-center rounded-md border bg-muted/40 p-0.5"
          >
            <button
              type="button"
              onClick={() => {
                onViewModeChange("table");
              }}
              aria-pressed={viewMode === "table"}
              title={t("table.viewTable")}
              className={cn(
                "inline-flex h-6.5 cursor-pointer items-center gap-1 rounded-sm px-2 text-xs font-medium transition-colors",
                viewMode === "table"
                  ? "bg-background text-foreground shadow-xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <List className="size-3.5" />
              <span className="hidden sm:inline">{t("table.viewTable")}</span>
            </button>
            <button
              type="button"
              onClick={() => {
                onViewModeChange("cards");
              }}
              aria-pressed={viewMode === "cards"}
              title={t("table.viewCards")}
              className={cn(
                "inline-flex h-6.5 cursor-pointer items-center gap-1 rounded-sm px-2 text-xs font-medium transition-colors",
                viewMode === "cards"
                  ? "bg-background text-foreground shadow-xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <LayoutGrid className="size-3.5" />
              <span className="hidden sm:inline">{t("table.viewCards")}</span>
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}

import { type Table } from "@tanstack/react-table";
import { ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn, getPageNumbers } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

const DEFAULT_PAGE_SIZE_OPTIONS = [10, 20, 30, 50] as const;

interface DataTablePaginationProps<TData> {
  table: Table<TData>;
  className?: string;
  pageSizeOptions?: ReadonlyArray<number>;
  totalRows?: number;
  isCardView?: boolean;
}

export function DataTablePagination<TData>({
  table,
  className,
  pageSizeOptions = DEFAULT_PAGE_SIZE_OPTIONS,
  totalRows,
  isCardView = false,
}: DataTablePaginationProps<TData>) {
  const { t } = useTranslation();
  const totalPages = Math.max(table.getPageCount(), 1);
  const currentPage = Math.min(table.getState().pagination.pageIndex + 1, totalPages);
  const pageNumbers = getPageNumbers(currentPage, totalPages);
  const pageSize = table.getState().pagination.pageSize;

  return (
    <div
      className={cn(
        "flex items-center justify-between overflow-clip px-2",
        "@max-2xl/content:flex-col-reverse @max-2xl/content:gap-4",
        className,
      )}
      style={{ overflowClipMargin: 1 }}
    >
      <div className="flex w-full items-center justify-between gap-4 @2xl/content:w-auto @2xl/content:justify-start">
        <div className="flex items-center justify-center text-sm font-medium @2xl/content:hidden">
          {t("table.pageOf", { current: currentPage, total: totalPages })}
        </div>

        <div className="flex items-center gap-2 @max-2xl/content:flex-row-reverse">
          <Select
            value={String(pageSize)}
            onValueChange={(value) => {
              table.setPageSize(Number(value));
            }}
          >
            <SelectTrigger className="h-8 w-[74px]">
              <SelectValue placeholder={String(pageSize)} />
            </SelectTrigger>
            <SelectContent side="top">
              {pageSizeOptions.map((size) => (
                <SelectItem key={size} value={String(size)}>
                  {size}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <p className="hidden text-sm text-muted-foreground sm:block">
            {isCardView ? t("table.itemsPerPage") : t("table.rowsPerPage")}
          </p>
        </div>

        {totalRows !== undefined ? (
          <p className="hidden text-sm text-muted-foreground @xl/content:block">
            {t("table.totalCount", { count: totalRows })}
          </p>
        ) : null}
      </div>

      <div className="flex items-center sm:space-x-6 lg:space-x-8">
        <div className="hidden items-center justify-center text-sm font-medium whitespace-nowrap text-muted-foreground @3xl/content:flex">
          {t("table.pageOf", { current: currentPage, total: totalPages })}
        </div>
        <div className="flex items-center space-x-1.5">
          <Button
            variant="outline"
            className="hidden size-8 p-0 @md/content:inline-flex"
            onClick={() => {
              table.setPageIndex(0);
            }}
            disabled={!table.getCanPreviousPage()}
            aria-label={t("table.firstPage")}
          >
            <ChevronsLeft className="size-4" />
          </Button>
          <Button
            variant="outline"
            className="size-8 p-0"
            onClick={() => {
              table.previousPage();
            }}
            disabled={!table.getCanPreviousPage()}
            aria-label={t("table.prevPage")}
          >
            <ChevronLeft className="size-4" />
          </Button>

          {pageNumbers.map((pageNumber, idx) => (
            <div key={`${pageNumber}-${idx}`} className="flex items-center">
              {pageNumber === "..." ? (
                <span className="px-1 text-sm text-muted-foreground">…</span>
              ) : (
                <Button
                  variant={currentPage === pageNumber ? "default" : "outline"}
                  className="h-8 min-w-8 px-2 text-xs"
                  onClick={() => {
                    table.setPageIndex(pageNumber - 1);
                  }}
                >
                  {pageNumber}
                </Button>
              )}
            </div>
          ))}

          <Button
            variant="outline"
            className="size-8 p-0"
            onClick={() => {
              table.nextPage();
            }}
            disabled={!table.getCanNextPage()}
            aria-label={t("table.nextPage")}
          >
            <ChevronRight className="size-4" />
          </Button>
          <Button
            variant="outline"
            className="hidden size-8 p-0 @md/content:inline-flex"
            onClick={() => {
              table.setPageIndex(totalPages - 1);
            }}
            disabled={!table.getCanNextPage()}
            aria-label={t("table.lastPage")}
          >
            <ChevronsRight className="size-4" />
          </Button>
        </div>
      </div>
    </div>
  );
}

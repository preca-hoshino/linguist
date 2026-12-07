import { useEffect, type ReactNode } from "react";
import { type Table } from "@tanstack/react-table";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { CLOSE_BUTTON_CLASS } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Separator } from "@/components/ui/separator";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";

interface DataTableBulkActionsProps<TData> {
  table: Table<TData>;
  entityName: string;
  children: ReactNode;
}

export function DataTableBulkActions<TData>({
  table,
  entityName,
  children,
}: DataTableBulkActionsProps<TData>) {
  const { t } = useTranslation();
  const selectedRows = table.getFilteredSelectedRowModel().rows;
  const selectedCount = selectedRows.length;
  const selectedPrefix = t("table.bulkSelectedPrefix");

  useEffect(() => {
    if (selectedCount === 0) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        table.resetRowSelection();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [selectedCount, table]);

  if (selectedCount === 0) {
    return null;
  }

  return (
    <TooltipProvider>
      <div
        role="toolbar"
        aria-label={t("table.bulkActionsAria", { count: selectedCount, entity: entityName })}
        className="fixed bottom-6 left-1/2 z-50 flex max-w-[calc(100vw-2rem)] -translate-x-1/2 flex-wrap items-center gap-2 rounded-xl border bg-background/95 px-3 py-2 shadow-xl backdrop-blur supports-[backdrop-filter]:bg-background/80"
      >
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              className={CLOSE_BUTTON_CLASS}
              aria-label={t("table.clearSelection")}
              onClick={() => {
                table.resetRowSelection();
              }}
            >
              <X className="size-4" />
            </button>
          </TooltipTrigger>
          <TooltipContent>
            <p>{t("table.clearSelectionHint")}</p>
          </TooltipContent>
        </Tooltip>

        <div className="flex items-center gap-1.5 text-sm font-medium whitespace-nowrap">
          {selectedPrefix.length > 0 ? <span>{selectedPrefix}</span> : null}
          <Badge variant="default" className="mono rounded-md px-1.5 text-xs">
            {selectedCount}
          </Badge>
          <span>{t("table.bulkSelected", { entity: entityName })}</span>
        </div>

        <Separator
          orientation="vertical"
          className="mx-0.5 hidden data-[orientation=vertical]:h-5 sm:block"
        />

        <div className="flex flex-wrap items-center gap-1.5">{children}</div>
      </div>
    </TooltipProvider>
  );
}

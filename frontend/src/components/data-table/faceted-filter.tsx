import type * as React from "react";
import { type Column } from "@tanstack/react-table";
import { Check, PlusCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";

export interface FacetedFilterOption {
  label: string;
  value: string;
  sublabel?: string;
  count?: number;
  icon?: React.ComponentType<{ className?: string }>;
  renderIcon?: () => React.ReactNode;
}

interface DataTableFacetedFilterProps<TData, TValue> {
  column?: Column<TData, TValue>;
  title: string;
  options: ReadonlyArray<FacetedFilterOption>;
  value?: string[];
  onChange?: (values: string[]) => void;
  singleSelect?: boolean;
}

export function DataTableFacetedFilter<TData, TValue>({
  column,
  title,
  options,
  value,
  onChange,
  singleSelect = false,
}: DataTableFacetedFilterProps<TData, TValue>) {
  const { t } = useTranslation();
  const isControlled = onChange !== undefined;
  const facets = isControlled ? undefined : column?.getFacetedUniqueValues();
  const rawFilter = isControlled ? value : column?.getFilterValue();
  const selectedValues = new Set<string>(Array.isArray(rawFilter) ? (rawFilter as string[]) : []);

  const commitValues = (nextSet: Set<string>) => {
    const next = Array.from(nextSet);
    if (isControlled) {
      onChange(next);
    } else {
      column?.setFilterValue(next.length > 0 ? next : undefined);
    }
  };

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" className="h-8 border-dashed">
          <PlusCircle className="size-3.5" />
          <span>{title}</span>
          {selectedValues.size > 0 ? (
            <>
              <Separator orientation="vertical" className="mx-2 h-4" />
              <Badge variant="secondary" className="rounded-sm px-1 font-normal lg:hidden">
                {selectedValues.size}
              </Badge>
              <div className="hidden space-x-1 lg:flex">
                {selectedValues.size > 2 ? (
                  <Badge variant="secondary" className="rounded-sm px-1 font-normal">
                    {t("table.selectedCount", { count: selectedValues.size })}
                  </Badge>
                ) : (
                  options
                    .filter((opt) => selectedValues.has(opt.value))
                    .map((opt) => (
                      <Badge variant="secondary" key={opt.value} className="rounded-sm px-1 font-normal">
                        {opt.label}
                      </Badge>
                    ))
                )}
              </div>
            </>
          ) : null}
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-[230px] p-0" align="start">
        <Command>
          <CommandInput placeholder={title} />
          <CommandList>
            <CommandEmpty>{t("table.noResults")}</CommandEmpty>
            <CommandGroup>
              {options.map((opt) => {
                const isSelected = selectedValues.has(opt.value);
                const Icon = opt.icon;
                const facetCount = opt.count ?? facets?.get(opt.value);
                return (
                  <CommandItem
                    key={opt.value}
                    value={`${opt.label} ${opt.sublabel ?? ""} ${opt.value}`}
                    onSelect={() => {
                      const next = new Set(selectedValues);
                      if (singleSelect) {
                        if (isSelected) {
                          next.clear();
                        } else {
                          next.clear();
                          next.add(opt.value);
                        }
                      } else if (isSelected) {
                        next.delete(opt.value);
                      } else {
                        next.add(opt.value);
                      }
                      commitValues(next);
                    }}
                  >
                    <div
                      className={cn(
                        "flex size-4 shrink-0 items-center justify-center rounded-sm border border-primary",
                        isSelected
                          ? "bg-primary text-primary-foreground"
                          : "opacity-50 [&_svg]:invisible",
                      )}
                    >
                      <Check className="size-3 text-current" />
                    </div>
                    {opt.renderIcon ? opt.renderIcon() : Icon ? <Icon className="size-4 shrink-0 text-muted-foreground" /> : null}
                    <div className="flex min-w-0 flex-1 flex-col">
                      <span className="truncate">{opt.label}</span>
                      {opt.sublabel ? (
                        <span className="mono truncate text-[10px] text-muted-foreground">
                          {opt.sublabel}
                        </span>
                      ) : null}
                    </div>
                    {facetCount !== undefined ? (
                      <span className="mono ms-auto flex size-4 items-center justify-center text-xs">
                        {facetCount}
                      </span>
                    ) : null}
                  </CommandItem>
                );
              })}
            </CommandGroup>
            {selectedValues.size > 0 ? (
              <>
                <CommandSeparator />
                <CommandGroup>
                  <CommandItem
                    onSelect={() => {
                      commitValues(new Set());
                    }}
                    className="justify-center text-center"
                  >
                    {t("table.clearFilters")}
                  </CommandItem>
                </CommandGroup>
              </>
            ) : null}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

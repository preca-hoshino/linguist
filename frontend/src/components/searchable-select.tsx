import { useMemo, useRef, useState, type ReactNode } from "react";
import { Check, ChevronDown, Loader2, Search, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

export interface SearchableSelectOption {
  value: string;
  label: string;
  sublabel?: string;
  searchText?: string;
  disabled?: boolean;
  icon?: ReactNode;
  badge?: ReactNode;
}

interface SearchableSelectProps {
  id?: string;
  ariaLabel?: string;
  value: string;
  options: readonly SearchableSelectOption[];
  onSelect: (value: string) => void;
  placeholder: string;
  searchPlaceholder: string;
  emptyText: string;
  loading?: boolean;
  disabled?: boolean;
  clearable?: boolean;
  className?: string;
}

export function SearchableSelect({
  id,
  ariaLabel,
  value,
  options,
  onSelect,
  placeholder,
  searchPlaceholder,
  emptyText,
  loading = false,
  disabled = false,
  clearable = false,
  className,
}: SearchableSelectProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [highlightIndex, setHighlightIndex] = useState(0);
  const searchInputRef = useRef<HTMLInputElement>(null);

  const selected = useMemo(
    () => options.find((opt) => opt.value === value) ?? null,
    [options, value],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter((opt) => {
      const hay = `${opt.label} ${opt.sublabel ?? ""} ${opt.value} ${opt.searchText ?? ""}`.toLowerCase();
      return hay.includes(q);
    });
  }, [options, query]);

  const safeHighlight = filtered.length > 0 ? Math.min(highlightIndex, filtered.length - 1) : 0;

  function commit(opt: SearchableSelectOption) {
    if (opt.disabled) return;
    onSelect(opt.value);
    setOpen(false);
    setQuery("");
    setHighlightIndex(0);
  }

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (disabled) return;
        setOpen(next);
        if (next) {
          setQuery("");
          setHighlightIndex(0);
        }
      }}
    >
      <div className={cn("relative flex w-full items-center gap-1", className)}>
        <PopoverTrigger asChild>
          <button
            id={id}
            type="button"
            role="combobox"
            aria-label={ariaLabel}
            aria-expanded={open}
            disabled={disabled}
            className={cn(
              "flex h-9 w-full min-w-0 items-center justify-between gap-2 rounded-lg border border-input bg-background/85 px-3 text-start text-xs shadow-xs transition-colors hover:bg-accent/40 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/25 focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-55",
              open && "border-ring ring-2 ring-ring/20",
            )}
          >
            <span className="flex min-w-0 flex-1 items-center gap-2">
              {selected ? (
                <>
                  {selected.icon ? <span className="shrink-0">{selected.icon}</span> : null}
                  <span className="truncate font-medium text-foreground">{selected.label}</span>
                  {selected.sublabel ? (
                    <span className="mono hidden truncate text-[11px] text-muted-foreground sm:inline">
                      {selected.sublabel}
                    </span>
                  ) : null}
                </>
              ) : (
                <span className="truncate text-muted-foreground">{placeholder}</span>
              )}
            </span>
            <span className="flex shrink-0 items-center gap-1.5">
              {selected?.badge}
              {loading ? (
                <Loader2 className="size-3.5 animate-spin text-muted-foreground" />
              ) : (
                <ChevronDown className={cn("size-3.5 text-muted-foreground transition-transform", open && "rotate-180")} />
              )}
            </span>
          </button>
        </PopoverTrigger>
        {clearable && value && !disabled ? (
          <button
            type="button"
            aria-label="Clear"
            onClick={() => {
              onSelect("");
            }}
            className="flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          >
            <X className="size-3.5" />
          </button>
        ) : null}
      </div>

      <PopoverContent
        align="start"
        sideOffset={6}
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          searchInputRef.current?.focus();
        }}
        className="w-(--radix-popover-trigger-width) min-w-[260px] overflow-hidden rounded-xl border border-border/80 bg-popover p-1.5 shadow-xl"
      >
        <div className="mb-1.5 flex items-center gap-2 rounded-lg border border-input bg-background/85 px-2.5">
          <Search className="size-3.5 shrink-0 text-muted-foreground" />
          <input
            ref={searchInputRef}
            type="text"
            value={query}
            placeholder={searchPlaceholder}
            onChange={(e) => {
              setQuery(e.target.value);
              setHighlightIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setHighlightIndex((i) => Math.min(Math.max(0, filtered.length - 1), i + 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setHighlightIndex((i) => Math.max(0, i - 1));
              } else if (e.key === "Enter") {
                e.preventDefault();
                const target = filtered[safeHighlight];
                if (target) commit(target);
              } else if (e.key === "Escape") {
                e.stopPropagation();
                setOpen(false);
              }
            }}
            className="h-8 w-full min-w-0 bg-transparent text-xs text-foreground placeholder:text-muted-foreground/75 focus:outline-none"
          />
          {query ? (
            <button
              type="button"
              onClick={() => {
                setQuery("");
                searchInputRef.current?.focus();
              }}
              className="rounded p-0.5 text-muted-foreground hover:text-foreground"
            >
              <X className="size-3" />
            </button>
          ) : null}
        </div>

        <div role="listbox" className="max-h-60 space-y-0.5 overflow-y-auto">
          {filtered.length === 0 ? (
            <div className="px-3 py-5 text-center text-xs text-muted-foreground">
              {loading ? <Loader2 className="mx-auto size-4 animate-spin" /> : emptyText}
            </div>
          ) : (
            filtered.map((opt, idx) => {
              const isSelected = opt.value === value;
              const isHighlighted = idx === safeHighlight;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  disabled={opt.disabled}
                  onMouseEnter={() => {
                    setHighlightIndex(idx);
                  }}
                  onClick={() => {
                    commit(opt);
                  }}
                  className={cn(
                    "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-start text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-50",
                    isHighlighted
                      ? "bg-accent text-accent-foreground"
                      : isSelected
                        ? "bg-accent/55 text-foreground"
                        : "text-foreground hover:bg-accent/60",
                  )}
                >
                  {opt.icon ? <span className="shrink-0">{opt.icon}</span> : null}
                  <div className="min-w-0 flex-1">
                    <div className="truncate font-medium">{opt.label}</div>
                    {opt.sublabel ? (
                      <div className="mono truncate text-[11px] text-muted-foreground">
                        {opt.sublabel}
                      </div>
                    ) : null}
                  </div>
                  {opt.badge ? <span className="shrink-0">{opt.badge}</span> : null}
                  {isSelected ? (
                    <Check className="size-3.5 shrink-0 text-primary" />
                  ) : null}
                </button>
              );
            })
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}

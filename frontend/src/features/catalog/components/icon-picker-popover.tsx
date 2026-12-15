import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Plus, Search, Sparkles, X } from "lucide-react";
import { Slot } from "radix-ui";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { getCachedCatalogIcons, listCatalogIcons } from "../api";
import { filterAndSortIcons, type IconFilterMode } from "../icon-utils";
import type { IconPack } from "../types";
import { CustomIconUpload } from "./custom-icon-upload";

interface IconPickerPopoverProps {
  value: string;
  previewSlug: string;
  onSelect: (slug: string) => void;
  children: ReactNode;
}

const ROW_HEIGHT = 68;
const ROW_GAP = 6;
const ROW_STRIDE = ROW_HEIGHT + ROW_GAP;
const GRID_VIEWPORT_HEIGHT = 340;
const OVERSCAN_ROWS = 2;

export function IconPickerPopover({
  value,
  previewSlug,
  onSelect,
  children,
}: IconPickerPopoverProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [uploadOpen, setUploadOpen] = useState(false);
  const [selectOpen, setSelectOpen] = useState(false);
  const [packs, setPacks] = useState<IconPack[]>(() => getCachedCatalogIcons()?.packs ?? []);
  const [activePackId, setActivePackId] = useState("lobehub");
  const [filterMode, setFilterMode] = useState<IconFilterMode>("recommended");
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [reloadNonce, setReloadNonce] = useState(0);
  const [highlightIndex, setHighlightIndex] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [columns, setColumns] = useState(6);

  const triggerRef = useRef<HTMLElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const gridRef = useRef<HTMLDivElement>(null);

  const closePicker = useCallback(() => {
    setSelectOpen(false);
    setUploadOpen(false);
    setOpen(false);
    window.requestAnimationFrame(() => {
      triggerRef.current?.focus();
    });
  }, []);

  const openPicker = useCallback(() => {
    const cached = getCachedCatalogIcons();
    if (cached && cached.packs.length > 0) {
      setPacks(cached.packs);
    }
    setQuery("");
    setScrollTop(0);
    setOpen(true);
  }, []);

  useEffect(() => {
    if (!open) {
      setLoading(false);
      return;
    }

    const cached = reloadNonce === 0 ? getCachedCatalogIcons() : null;
    if (cached && cached.packs.length > 0) {
      setPacks(cached.packs);
      setLoading(false);
      setLoadError(false);
      // Trigger silent SWR revalidation if cache is stale.
      void listCatalogIcons()
        .then((res) => {
          if (res.packs.length > 0) {
            setPacks(res.packs);
          }
        })
        .catch(() => {
          // Keep cached data on background refresh failure.
        });
      return;
    }

    let cancelled = false;
    setLoading(true);
    setLoadError(false);
    void listCatalogIcons({ forceRefresh: reloadNonce > 0 })
      .then((res) => {
        if (cancelled) return;
        setPacks(res.packs);
        if (res.packs[0] && !res.packs.some((p) => p.id === activePackId)) {
          setActivePackId(res.packs[0].id);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setLoadError(true);
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [open, reloadNonce, activePackId]);

  const activePack = useMemo(
    () => packs.find((pack) => pack.id === activePackId) ?? packs[0] ?? null,
    [packs, activePackId],
  );

  const filteredIcons = useMemo(() => {
    if (!activePack) return [];
    return filterAndSortIcons(activePack.icons, activePack.id === "lobehub" ? filterMode : "all", query);
  }, [activePack, filterMode, query]);

  // Keep column count synced with actual modal width (6 cols desktop, 4 cols compact).
  useEffect(() => {
    if (!open) return;
    const node = gridRef.current;
    if (!node) return;
    const updateCols = () => {
      const nextCols = node.clientWidth >= 460 ? 6 : 4;
      setColumns((prev) => (prev === nextCols ? prev : nextCols));
    };
    updateCols();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateCols);
    observer.observe(node);
    return () => {
      observer.disconnect();
    };
  }, [open]);

  // Reset scroll to top when filter or search changes.
  useEffect(() => {
    if (!open) return;
    const node = gridRef.current;
    if (node) {
      node.scrollTop = 0;
    }
    setScrollTop(0);
  }, [open, query, filterMode, activePackId]);

  // Highlight currently selected icon when opening or filtering.
  useEffect(() => {
    if (!open) return;
    const selectedIdx = value
      ? filteredIcons.findIndex((item) => item.slug === value.trim().toLowerCase().replace(/^lobehub:/, ""))
      : -1;
    setHighlightIndex(selectedIdx >= 0 ? selectedIdx : 0);
  }, [open, filteredIcons, value]);

  // Keep highlighted row inside visible virtualized viewport.
  useEffect(() => {
    if (!open || filteredIcons.length === 0) return;
    const node = gridRef.current;
    if (!node) return;
    const row = Math.floor(highlightIndex / columns);
    const rowTop = row * ROW_STRIDE;
    const rowBottom = rowTop + ROW_HEIGHT;
    const visibleHeight = Math.max(ROW_HEIGHT, node.clientHeight - 24);
    if (rowTop < node.scrollTop) {
      node.scrollTop = rowTop;
      setScrollTop(rowTop);
    } else if (rowBottom > node.scrollTop + visibleHeight) {
      const nextTop = Math.max(0, rowBottom - visibleHeight);
      node.scrollTop = nextTop;
      setScrollTop(nextTop);
    }
  }, [highlightIndex, open, columns, filteredIcons.length]);

  function selectAndClose(slug: string) {
    onSelect(slug);
    closePicker();
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (selectOpen || uploadOpen || event.key === "Escape") {
      return;
    }

    if (filteredIcons.length === 0) {
      if (event.key === "Enter" && query.trim() && activePack?.id === "lobehub") {
        event.preventDefault();
        selectAndClose(query.trim().toLowerCase());
      }
      return;
    }

    if (event.key === "ArrowRight") {
      event.preventDefault();
      setHighlightIndex((idx) => Math.min(filteredIcons.length - 1, idx + 1));
    } else if (event.key === "ArrowLeft") {
      event.preventDefault();
      setHighlightIndex((idx) => Math.max(0, idx - 1));
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      setHighlightIndex((idx) => Math.min(filteredIcons.length - 1, idx + columns));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setHighlightIndex((idx) => Math.max(0, idx - columns));
    } else if (event.key === "Enter") {
      event.preventDefault();
      const target = filteredIcons[highlightIndex];
      if (target) {
        selectAndClose(activePack?.id === "lobehub" ? `lobehub:${target.slug}` : target.slug);
      }
    }
  }

  const effectiveSlug = value.trim() || previewSlug;
  const tabPacks = packs.length > 0 ? packs : [{ id: "lobehub", label: "LobeHub", icons: [] }];

  // Virtualized slice calculation.
  const totalRows = Math.ceil(filteredIcons.length / columns);
  const totalHeight = totalRows > 0 ? totalRows * ROW_STRIDE - ROW_GAP : 0;
  const startRow = Math.max(0, Math.floor(scrollTop / ROW_STRIDE) - OVERSCAN_ROWS);
  const endRow = Math.min(
    Math.max(0, totalRows - 1),
    Math.ceil((scrollTop + GRID_VIEWPORT_HEIGHT) / ROW_STRIDE) + OVERSCAN_ROWS,
  );
  const visibleStartIdx = startRow * columns;
  const visibleEndIdx = Math.min(filteredIcons.length, (endRow + 1) * columns);
  const visibleIcons = filteredIcons.slice(visibleStartIdx, visibleEndIdx);

  return (
    <>
      <Slot.Root
        ref={triggerRef}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={openPicker}
      >
        {children}
      </Slot.Root>

      {open ? (
        <Dialog
          open
          onOpenChange={(nextOpen) => {
            if (!nextOpen) {
              closePicker();
            }
          }}
        >
          <DialogContent
            showCloseButton={false}
            data-icon-picker-modal="true"
            className="z-[60] flex w-[min(94vw,560px)] max-w-[min(94vw,560px)] flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-popover/98 p-0 shadow-2xl backdrop-blur-md data-[state=closed]:animate-none"
            onOpenAutoFocus={(event) => {
              event.preventDefault();
              searchInputRef.current?.focus();
            }}
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              triggerRef.current?.focus();
            }}
            onEscapeKeyDown={(event) => {
              event.preventDefault();
              event.stopImmediatePropagation();
              if (selectOpen) {
                setSelectOpen(false);
                return;
              }
              if (uploadOpen) {
                setUploadOpen(false);
                return;
              }
              closePicker();
            }}
            onKeyDown={handleKeyDown}
          >
            <DialogHeader className="sr-only">
              <DialogTitle>{t("catalogExtras.iconPicker.title")}</DialogTitle>
              <DialogDescription>{t("catalogExtras.iconPicker.desc")}</DialogDescription>
            </DialogHeader>

            {/* Row 1: Standard Tabs for Icon Packs + Close Button */}
            <div className="flex items-center justify-between gap-2 border-b border-border/70 bg-muted/20 px-4 pt-2 pb-1.5">
              <Tabs
                value={activePack?.id ?? activePackId}
                onValueChange={(pack) => { setActivePackId(pack); setUploadOpen(false); }}
                className="min-w-0 flex-1 gap-0"
              >
                <TabsList variant="line" className="h-8 max-w-full overflow-x-auto p-0">
                  {tabPacks.map((pack) => (
                    <TabsTrigger
                      key={pack.id}
                      value={pack.id}
                      className="h-8 flex-none px-3 text-xs after:bottom-[-6px]"
                    >
                      <span>{pack.id === "custom" ? t("catalogExtras.iconPicker.customPack") : pack.label}</span>
                      {pack.icons.length > 0 ? (
                        <span className="mono text-[10px] text-muted-foreground">
                          {pack.id === activePack?.id ? filteredIcons.length : pack.icons.length}
                        </span>
                      ) : null}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>

              <button type="button" aria-label={t("catalogExtras.iconPicker.uploadTitle")} title={t("catalogExtras.iconPicker.uploadTitle")} onClick={() => { setUploadOpen(true); }} className="flex size-7 shrink-0 items-center justify-center rounded-md border border-border/70 bg-background/60 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground">
                <Plus className="size-3.5" />
              </button>

              <button
                type="button"
                aria-label={t("catalogExtras.iconPicker.closeAria")}
                onClick={closePicker}
                className="flex size-7 shrink-0 items-center justify-center rounded-md border border-border/70 bg-background/60 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
              >
                <X className="size-3.5" />
              </button>
            </div>

            {uploadOpen ? (
              <CustomIconUpload
                onCancel={() => { setUploadOpen(false); }}
                onSaved={(slug) => {
                  const id = slug.slice("custom:".length);
                  setPacks((current) => current.map((pack) => pack.id === "custom" ? {
                    ...pack,
                    icons: [...pack.icons, { slug, name: id, baseName: id, variant: "color" }],
                  } : pack));
                  setActivePackId("custom");
                  setUploadOpen(false);
                  setQuery("");
                  onSelect(slug);
                  void listCatalogIcons({ forceRefresh: true }).then((result) => { setPacks(result.packs); }).catch(() => {});
                }}
              />
            ) : (
              <>
            {/* Row 2: Search Box + Pack-specific Variant Filter */}
            <div className="flex items-center gap-2 border-b border-border/60 px-4 py-2.5">
              <div className="relative flex min-w-0 flex-1 items-center">
                <Search className="pointer-events-none absolute start-2.5 size-3.5 text-muted-foreground" />
                <Input
                  ref={searchInputRef}
                  value={query}
                  onChange={(e) => {
                    setQuery(e.target.value);
                  }}
                  placeholder={t("catalogExtras.iconPicker.searchPlaceholder")}
                  className="h-8.5 border-border/70 bg-background/80 ps-8 pe-7 text-xs"
                />
                {query ? (
                  <button
                    type="button"
                    aria-label={t("catalogExtras.iconPicker.clearSearchAria")}
                    className="absolute end-2 rounded p-0.5 text-muted-foreground hover:text-foreground"
                    onClick={() => {
                      setQuery("");
                      searchInputRef.current?.focus();
                    }}
                  >
                    <X className="size-3.5" />
                  </button>
                ) : null}
              </div>

              {(activePack?.id ?? activePackId) === "lobehub" ? (
                <Select
                  open={selectOpen}
                  onOpenChange={setSelectOpen}
                  value={filterMode}
                  onValueChange={(v) => {
                    setFilterMode(v as IconFilterMode);
                  }}
                >
                  <SelectTrigger className="h-8.5 w-[108px] shrink-0 border-border/70 bg-background/80 px-2.5 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent
                    align="end"
                    data-icon-picker-modal="true"
                    className="z-[70]"
                  >
                    <SelectItem value="recommended" className="text-xs">
                      {t("catalogExtras.iconPicker.tabRecommended")}
                    </SelectItem>
                    <SelectItem value="color" className="text-xs">
                      {t("catalogExtras.iconPicker.tabColor")}
                    </SelectItem>
                    <SelectItem value="mono" className="text-xs">
                      {t("catalogExtras.iconPicker.tabMono")}
                    </SelectItem>
                    <SelectItem value="all" className="text-xs">
                      {t("catalogExtras.iconPicker.tabAll")}
                    </SelectItem>
                  </SelectContent>
                </Select>
              ) : null}
            </div>

            {/* Row 3: Virtualized Icon Grid */}
            <div
              ref={gridRef}
              onScroll={(e) => {
                setScrollTop(e.currentTarget.scrollTop);
              }}
              className="h-[340px] overflow-y-auto p-3"
              role="listbox"
              aria-label={t("catalogExtras.iconPicker.listAria")}
            >
              {loading && packs.length === 0 ? (
                <div className="grid grid-cols-4 gap-2 sm:grid-cols-6">
                  {Array.from({ length: 24 }).map((_, idx) => (
                    <Skeleton key={idx} className="h-[68px] rounded-lg" />
                  ))}
                </div>
              ) : loadError && packs.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-xs text-muted-foreground">
                  <p>{t("catalogExtras.iconPicker.loadFailed")}</p>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-7 text-xs"
                    onClick={() => {
                      setReloadNonce((n) => n + 1);
                    }}
                  >
                    {t("catalogExtras.iconPicker.retry")}
                  </Button>
                </div>
              ) : filteredIcons.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2.5 px-4 text-center">
                  <p className="text-xs text-muted-foreground">{t("catalogExtras.iconPicker.notFound")}</p>
                  {query.trim() && activePack?.id === "lobehub" ? (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="h-7 gap-1.5 text-xs"
                      onClick={() => {
                        selectAndClose(query.trim().toLowerCase());
                      }}
                    >
                      <Sparkles className="size-3" />
                      <span>{t("catalogExtras.iconPicker.useRaw", { slug: query.trim().toLowerCase() })}</span>
                    </Button>
                  ) : null}
                </div>
              ) : (
                <div className="relative w-full" style={{ height: totalHeight }}>
                  <div
                    className="grid gap-1.5"
                    style={{
                      gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                      transform: `translateY(${startRow * ROW_STRIDE}px)`,
                    }}
                  >
                    {visibleIcons.map((item, offset) => {
                      const idx = visibleStartIdx + offset;
                      const isSelected = value.trim().toLowerCase().replace(/^lobehub:/, "") === item.slug;
                      const isHighlighted = idx === highlightIndex;
                      return (
                        <button
                          key={item.slug}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          data-icon-index={idx}
                          title={`${item.name} (${item.slug})`}
                          onMouseEnter={() => {
                            setHighlightIndex(idx);
                          }}
                          onClick={() => {
                            selectAndClose(activePack?.id === "lobehub" ? `lobehub:${item.slug}` : item.slug);
                          }}
                          className={cn(
                            "flex h-[68px] flex-col items-center justify-center gap-1.5 rounded-lg border px-1.5 py-2 text-center transition-colors",
                            isSelected
                              ? "border-primary/80 bg-primary/10 text-foreground"
                              : isHighlighted
                                ? "border-border bg-accent/80 text-foreground"
                                : "border-transparent bg-transparent text-muted-foreground hover:bg-accent/50 hover:text-foreground",
                          )}
                        >
                          <LobeIcon
                            slug={item.slug}
                            label={item.name}
                            size={24}
                            loading="lazy"
                          />
                          <span className="w-full truncate text-[10px] leading-tight">
                            {item.name}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>

              </>
            )}

            {/* Footer Micro Status */}
            <div className="flex items-center justify-between border-t border-border/60 bg-muted/20 px-4 py-2 text-[11px] text-muted-foreground">
              <span className="mono truncate">
                {value.trim()
                  ? t("catalogExtras.iconPicker.selected", { slug: value.trim() })
                  : effectiveSlug
                    ? t("catalogExtras.iconPicker.inferred", { slug: effectiveSlug })
                    : t("catalogExtras.iconPicker.autoMode")}
              </span>
              <span className="shrink-0 opacity-80">{t("catalogExtras.iconPicker.keyboardHint")}</span>
            </div>
          </DialogContent>
        </Dialog>
      ) : null}
    </>
  );
}

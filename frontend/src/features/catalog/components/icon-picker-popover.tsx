import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Search, Sparkles, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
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
import { listCatalogIcons } from "../api";
import { filterAndSortIcons, type IconFilterMode } from "../icon-utils";
import type { IconPack } from "../types";

interface IconPickerPopoverProps {
  value: string;
  previewSlug: string;
  onSelect: (slug: string) => void;
  children: ReactNode;
}

const GRID_COLUMNS = 6;

export function IconPickerPopover({
  value,
  previewSlug,
  onSelect,
  children,
}: IconPickerPopoverProps) {
  const [open, setOpen] = useState(false);
  const [packs, setPacks] = useState<IconPack[]>([]);
  const [activePackId, setActivePackId] = useState("lobehub");
  const [filterMode, setFilterMode] = useState<IconFilterMode>("recommended");
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [highlightIndex, setHighlightIndex] = useState(0);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const gridRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open || packs.length > 0) return;
    const controller = new AbortController();
    setLoading(true);
    setLoadError(false);
    void listCatalogIcons(controller.signal)
      .then((res) => {
        if (controller.signal.aborted) return;
        setPacks(res.packs);
        if (res.packs[0] && !res.packs.some((p) => p.id === activePackId)) {
          setActivePackId(res.packs[0].id);
        }
      })
      .catch(() => {
        if (!controller.signal.aborted) {
          setLoadError(true);
        }
      })
      .finally(() => {
        if (!controller.signal.aborted) {
          setLoading(false);
        }
      });
    return () => {
      controller.abort();
    };
  }, [open, packs.length, activePackId]);

  const activePack = useMemo(
    () => packs.find((pack) => pack.id === activePackId) ?? packs[0] ?? null,
    [packs, activePackId],
  );

  const filteredIcons = useMemo(() => {
    if (!activePack) return [];
    return filterAndSortIcons(activePack.icons, filterMode, query);
  }, [activePack, filterMode, query]);

  useEffect(() => {
    if (!open) return;
    const selectedIdx = value
      ? filteredIcons.findIndex((item) => item.slug === value.trim().toLowerCase())
      : -1;
    setHighlightIndex(selectedIdx >= 0 ? selectedIdx : 0);
  }, [open, filteredIcons, value]);

  useEffect(() => {
    if (!open) return;
    const el = gridRef.current?.querySelector<HTMLElement>(
      `[data-icon-index="${highlightIndex}"]`,
    );
    el?.scrollIntoView({ block: "nearest" });
  }, [highlightIndex, open]);

  function selectAndClose(slug: string) {
    onSelect(slug);
    setOpen(false);
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape") {
      event.stopPropagation();
      setOpen(false);
      return;
    }

    if (filteredIcons.length === 0) {
      if (event.key === "Enter" && query.trim()) {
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
      setHighlightIndex((idx) => Math.min(filteredIcons.length - 1, idx + GRID_COLUMNS));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setHighlightIndex((idx) => Math.max(0, idx - GRID_COLUMNS));
    } else if (event.key === "Enter") {
      event.preventDefault();
      const target = filteredIcons[highlightIndex];
      if (target) {
        selectAndClose(target.slug);
      }
    }
  }

  const effectiveSlug = value.trim() || previewSlug;
  const tabPacks = packs.length > 0 ? packs : [{ id: "lobehub", label: "LobeHub", icons: [] }];

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        setOpen(nextOpen);
        if (nextOpen) {
          setQuery("");
        }
      }}
    >
      <DialogTrigger asChild>{children}</DialogTrigger>
      <DialogContent
        showCloseButton={false}
        className="flex w-[min(94vw,560px)] max-w-[min(94vw,560px)] flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-popover/98 p-0 shadow-2xl backdrop-blur-md"
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          searchInputRef.current?.focus();
        }}
        onKeyDown={handleKeyDown}
      >
        <DialogHeader className="sr-only">
          <DialogTitle>选择图标</DialogTitle>
          <DialogDescription>从图标库搜索并选择图标</DialogDescription>
        </DialogHeader>

        {/* Row 1: Standard Tabs for Icon Packs + Close Button */}
        <div className="flex items-center justify-between gap-2 border-b border-border/70 bg-muted/20 px-4 pt-2 pb-1.5">
          <Tabs
            value={activePack?.id ?? activePackId}
            onValueChange={setActivePackId}
            className="min-w-0 flex-1 gap-0"
          >
            <TabsList variant="line" className="h-8 p-0">
              {tabPacks.map((pack) => (
                <TabsTrigger
                  key={pack.id}
                  value={pack.id}
                  className="h-8 flex-none px-3 text-xs after:bottom-[-6px]"
                >
                  <span>{pack.label}</span>
                  {pack.icons.length > 0 ? (
                    <span className="mono text-[10px] text-muted-foreground">
                      {filteredIcons.length}
                    </span>
                  ) : null}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>

          <button
            type="button"
            aria-label="关闭图标选择器"
            onClick={() => {
              setOpen(false);
            }}
            className="flex size-7 shrink-0 items-center justify-center rounded-md border border-border/70 bg-background/60 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
          >
            <X className="size-3.5" />
          </button>
        </div>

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
              placeholder="搜索图标名、slug 或中文别名（如 deepseek / 千问 / gpt）"
              className="h-8.5 border-border/70 bg-background/80 ps-8 pe-7 text-xs"
            />
            {query ? (
              <button
                type="button"
                aria-label="清除搜索"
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
              value={filterMode}
              onValueChange={(v) => {
                setFilterMode(v as IconFilterMode);
              }}
            >
              <SelectTrigger className="h-8.5 w-[108px] shrink-0 border-border/70 bg-background/80 px-2.5 text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                <SelectItem value="recommended" className="text-xs">
                  推荐图标
                </SelectItem>
                <SelectItem value="color" className="text-xs">
                  彩色版
                </SelectItem>
                <SelectItem value="mono" className="text-xs">
                  单色版
                </SelectItem>
                <SelectItem value="all" className="text-xs">
                  全部 (含文字)
                </SelectItem>
              </SelectContent>
            </Select>
          ) : null}
        </div>

        {/* Row 3: Icon Grid */}
        <div
          ref={gridRef}
          className="h-[340px] overflow-y-auto p-3"
          role="listbox"
          aria-label="图标列表"
        >
          {loading ? (
            <div className="grid grid-cols-4 gap-2 sm:grid-cols-6">
              {Array.from({ length: 24 }).map((_, idx) => (
                <Skeleton key={idx} className="h-16 rounded-lg" />
              ))}
            </div>
          ) : loadError ? (
            <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-xs text-muted-foreground">
              <p>图标清单加载失败</p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-7 text-xs"
                onClick={() => {
                  setPacks([]);
                }}
              >
                重试
              </Button>
            </div>
          ) : filteredIcons.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center gap-2.5 px-4 text-center">
              <p className="text-xs text-muted-foreground">未找到匹配的内置图标</p>
              {query.trim() ? (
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
                  <span>直接使用「{query.trim().toLowerCase()}」</span>
                </Button>
              ) : null}
            </div>
          ) : (
            <div className="grid grid-cols-4 gap-1.5 sm:grid-cols-6">
              {filteredIcons.map((item, idx) => {
                const isSelected = value.trim().toLowerCase() === item.slug;
                const isHighlighted = idx === highlightIndex;
                return (
                  <button
                    key={item.slug}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    data-icon-index={idx}
                    title={`${item.name} (${item.slug})`}
                    style={{ contentVisibility: "auto", containIntrinsicSize: "80px 68px" }}
                    onMouseEnter={() => {
                      setHighlightIndex(idx);
                    }}
                    onClick={() => {
                      selectAndClose(item.slug);
                    }}
                    className={cn(
                      "flex flex-col items-center justify-center gap-1.5 rounded-lg border px-1.5 py-2.5 text-center transition-colors",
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
          )}
        </div>

        {/* Footer Micro Status */}
        <div className="flex items-center justify-between border-t border-border/60 bg-muted/20 px-4 py-2 text-[11px] text-muted-foreground">
          <span className="mono truncate">
            {value.trim()
              ? `已选: ${value.trim()}`
              : effectiveSlug
                ? `自动推断: ${effectiveSlug}`
                : "自动推断模式"}
          </span>
          <span className="shrink-0 opacity-80">↑↓←→ 移动 · Enter 选定 · Esc 返回</span>
        </div>
      </DialogContent>
    </Dialog>
  );
}

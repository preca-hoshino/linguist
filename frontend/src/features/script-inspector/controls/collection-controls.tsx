import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, Eye, EyeOff, Loader2, Plus, Search, X } from "lucide-react";
import { cn } from "@/lib/utils";
import type { JsonValue } from "@/features/catalog/types";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { listEntityPickerOptions } from "../api";
import { resolveUiIcon } from "../icon-map";
import type { EntityPickerOption, UiControlNode } from "../types";

export interface CollectionControlCallbacks {
  onCommitChange: (key: string, oldValue: JsonValue, nextValue: JsonValue) => void;
  onSecretChange: (key: string, nextValue: string | null, reactive: boolean, hadValue: boolean) => void;
  onButtonClick: (controlId: string) => void;
}

export function TagsInputControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "tagsInput" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: CollectionControlCallbacks;
}) {
  const { t } = useTranslation();
  const [input, setInput] = useState("");

  const values = useMemo(
    () => (Array.isArray(node.value) ? node.value.filter((v): v is string => typeof v === "string") : []),
    [node.value],
  );
  const suggestions = useMemo(
    () => (Array.isArray(node.suggestions) ? node.suggestions.filter((s): s is string => typeof s === "string") : []),
    [node.suggestions],
  );

  const addTag = (raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (values.includes(trimmed)) {
      setInput("");
      return;
    }
    if (node.maxItems !== undefined && values.length >= node.maxItems) {
      return;
    }
    const next = [...values, trimmed];
    setInput("");
    callbacks.onCommitChange(node.key, values, next);
  };

  const removeTag = (tag: string) => {
    const next = values.filter((item) => item !== tag);
    callbacks.onCommitChange(node.key, values, next);
  };

  const availableSuggestions = useMemo(
    () => suggestions.filter((s) => !values.includes(s)),
    [suggestions, values],
  );

  return (
    <div className="w-full space-y-1.5">
      <div
        className={cn(
          "flex min-h-9 w-full flex-wrap items-center gap-1.5 rounded-lg border bg-background/85 px-2.5 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
          hasError ? "border-destructive" : "border-input",
          disabled && "opacity-60",
        )}
      >
        {values.map((tag) => (
          <Badge key={tag} variant="secondary" className="mono h-5.5 gap-1 px-1.5 text-[11px] font-normal">
            <span>{tag}</span>
            {!disabled ? (
              <button
                type="button"
                aria-label={t("scriptInspector.removeTag", { tag })}
                onClick={() => {
                  removeTag(tag);
                }}
                className="rounded hover:text-destructive"
              >
                <X className="size-2.5" />
              </button>
            ) : null}
          </Badge>
        ))}
        <input
          type="text"
          disabled={disabled || (node.maxItems !== undefined && values.length >= node.maxItems)}
          value={input}
          placeholder={node.placeholder ?? t("scriptInspector.tagsPlaceholder")}
          onChange={(e) => {
            setInput(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === ",") {
              e.preventDefault();
              addTag(input);
            } else if (e.key === "Backspace" && !input && values.length > 0) {
              const last = values[values.length - 1];
              if (last !== undefined) removeTag(last);
            }
          }}
          onBlur={() => {
            if (input.trim()) addTag(input);
          }}
          className="min-w-[90px] flex-1 bg-transparent text-xs text-foreground placeholder:text-muted-foreground/70 focus:outline-none disabled:cursor-not-allowed"
        />
      </div>
      {availableSuggestions.length > 0 && !disabled ? (
        <div className="flex flex-wrap items-center gap-1">
          {availableSuggestions.slice(0, 10).map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => {
                addTag(s);
              }}
              className="mono rounded-md border border-dashed border-border/80 bg-muted/30 px-1.5 py-0.5 text-[10px] text-muted-foreground transition-colors hover:border-primary/50 hover:text-foreground"
            >
              + {s}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

interface KvRow {
  rowKey: string;
  key: string;
  value: string;
}

export function KvListControl({
  node,
  disabled,
  pendingSecretJson,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "kvList" }>;
  disabled: boolean;
  pendingSecretJson: string | null | undefined;
  callbacks: CollectionControlCallbacks;
}) {
  const { t } = useTranslation();
  const [showSecrets, setShowSecrets] = useState(false);
  const seqRef = useRef(0);
  const makeRowKey = () => {
    seqRef.current += 1;
    return `kv_${seqRef.current}`;
  };

  const initialSource = useMemo<Record<string, string>>(() => {
    if (node.secretValues) {
      if (typeof pendingSecretJson === "string") {
        try {
          const parsed = JSON.parse(pendingSecretJson) as unknown;
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            return Object.fromEntries(
              Object.entries(parsed as Record<string, unknown>).filter(
                (entry): entry is [string, string] => typeof entry[1] === "string",
              ),
            );
          }
        } catch {
          return {};
        }
      }
      return {};
    }
    const rawVal: unknown = node.value;
    return rawVal && typeof rawVal === "object" && !Array.isArray(rawVal)
      ? (rawVal as Record<string, string>)
      : {};
  }, [node.secretValues, node.value, pendingSecretJson]);

  const [rows, setRows] = useState<KvRow[]>(() =>
    Object.entries(initialSource).map(([k, v]) => ({
      rowKey: makeRowKey(),
      key: k,
      value: v,
    })),
  );

  const sourceFingerprint = JSON.stringify(initialSource);
  const prevFingerprintRef = useRef(sourceFingerprint);
  useEffect(() => {
    if (prevFingerprintRef.current !== sourceFingerprint) {
      prevFingerprintRef.current = sourceFingerprint;
      setRows(
        Object.entries(initialSource).map(([k, v]) => ({
          rowKey: makeRowKey(),
          key: k,
          value: v,
        })),
      );
    }
  }, [sourceFingerprint, initialSource]);

  const commitRows = (nextRows: KvRow[]) => {
    const out: Record<string, string> = {};
    for (const r of nextRows) {
      const k = r.key.trim();
      if (k) out[k] = r.value;
    }
    if (node.secretValues) {
      const serialized = Object.keys(out).length > 0 ? JSON.stringify(out) : null;
      callbacks.onSecretChange(node.key, serialized, node.reactive, Boolean(pendingSecretJson));
    } else {
      callbacks.onCommitChange(node.key, node.value, out);
    }
  };

  return (
    <div className="w-full space-y-2">
      {rows.map((row, idx) => (
        <div
          key={row.rowKey}
          className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)_auto] items-center gap-2"
        >
          <Input
            disabled={disabled}
            className="mono h-8.5 bg-background/85 text-xs"
            value={row.key}
            placeholder={node.keyPlaceholder ?? t("scriptInspector.kvKeyPlaceholder")}
            onChange={(e) => {
              const nextKey = e.target.value;
              setRows((prev) => prev.map((r, i) => (i === idx ? { ...r, key: nextKey } : r)));
            }}
            onBlur={() => {
              commitRows(rows);
            }}
          />
          <div className="relative">
            <Input
              type={node.secretValues && !showSecrets ? "password" : "text"}
              disabled={disabled}
              className={cn("mono h-8.5 bg-background/85 text-xs", node.secretValues && "pe-8")}
              value={row.value}
              placeholder={node.valuePlaceholder ?? t("scriptInspector.kvValuePlaceholder")}
              onChange={(e) => {
                const nextVal = e.target.value;
                setRows((prev) => prev.map((r, i) => (i === idx ? { ...r, value: nextVal } : r)));
              }}
              onBlur={() => {
                commitRows(rows);
              }}
            />
            {node.secretValues ? (
              <button
                type="button"
                tabIndex={-1}
                aria-label={showSecrets ? t("scriptInspector.hideSecret") : t("scriptInspector.showSecret")}
                onClick={() => {
                  setShowSecrets((v) => !v);
                }}
                className="absolute inset-y-0 end-0 flex w-8 items-center justify-center text-muted-foreground hover:text-foreground"
              >
                {showSecrets ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
              </button>
            ) : null}
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            disabled={disabled}
            aria-label={t("common.delete")}
            className="size-8 shrink-0 text-muted-foreground hover:text-destructive"
            onClick={() => {
              const nextRows = rows.filter((_, i) => i !== idx);
              setRows(nextRows);
              commitRows(nextRows);
            }}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      ))}
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={disabled || rows.length >= node.maxRows}
        className={cn(
          "gap-1.5 text-xs",
          rows.length === 0
            ? "h-8.5 w-full border-dashed bg-background/40 text-muted-foreground hover:text-foreground"
            : "h-7.5 px-2.5",
        )}
        onClick={() => {
          setRows((prev) => [...prev, { rowKey: makeRowKey(), key: "", value: "" }]);
        }}
      >
        <Plus className="size-3.5" />
        <span>{node.addLabel ?? t("scriptInspector.kvAdd")}</span>
      </Button>
    </div>
  );
}

export function EntityPickerControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "entityPicker" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: CollectionControlCallbacks;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [options, setOptions] = useState<EntityPickerOption[]>([]);
  const [loading, setLoading] = useState(false);

  const selectedValues = useMemo<string[]>(() => {
    if (node.multiple) {
      return Array.isArray(node.value)
        ? node.value.filter((v): v is string => typeof v === "string")
        : [];
    }
    return typeof node.value === "string" && node.value ? [node.value] : [];
  }, [node.multiple, node.value]);

  const filterTags = useMemo(
    () => (Array.isArray(node.filterTags) ? node.filterTags.filter((t): t is string => typeof t === "string") : []),
    [node.filterTags],
  );
  const filterTagsKey = filterTags.join(",");

  // Fetch initial entity list on mount (for displaying friendly labels) and whenever search query changes while open.
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    void listEntityPickerOptions(
      {
        entityType: node.entityType,
        q: open ? query : undefined,
        tags: filterTags.length > 0 ? filterTags : undefined,
      },
      controller.signal,
    )
      .then((res) => {
        if (!controller.signal.aborted) {
          const items: unknown = res.items;
          setOptions(Array.isArray(items) ? (items as EntityPickerOption[]) : []);
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) {
          setLoading(false);
        }
      });
    return () => {
      controller.abort();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [node.entityType, filterTagsKey, open, query]);

  const valueOf = (opt: EntityPickerOption) => (node.valueField === "slug" ? opt.slug : opt.id);

  const optionMap = useMemo(() => {
    const map = new Map<string, EntityPickerOption>();
    for (const opt of options) {
      map.set(valueOf(opt), opt);
    }
    return map;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [options, node.valueField]);

  const handleSelect = (opt: EntityPickerOption) => {
    const val = valueOf(opt);
    if (node.multiple) {
      const exists = selectedValues.includes(val);
      const next = exists
        ? selectedValues.filter((v) => v !== val)
        : [...selectedValues, val];
      callbacks.onCommitChange(node.key, node.value, next);
    } else {
      setOpen(false);
      if (val !== node.value) {
        callbacks.onCommitChange(node.key, node.value, val);
      }
    }
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverTrigger asChild>
        <button
          type="button"
          disabled={disabled}
          className={cn(
            "flex min-h-9 w-full items-center justify-between gap-2 rounded-lg border bg-background/85 px-2.5 py-1.5 text-start text-xs transition-colors hover:bg-accent/30 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60",
            hasError ? "border-destructive" : "border-input",
          )}
        >
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
            {selectedValues.length === 0 ? (
              <span className="text-muted-foreground">
                {node.placeholder ?? t("scriptInspector.entityPickerPlaceholder")}
              </span>
            ) : node.multiple ? (
              selectedValues.map((val) => {
                const match = optionMap.get(val);
                return (
                  <Badge key={val} variant="secondary" className="h-5.5 gap-1 px-1.5 text-[11px] font-normal">
                    {match ? <LobeIcon slug={match.icon} label={match.name || match.slug} size={13} /> : null}
                    <span>{match ? match.name || match.slug : val}</span>
                  </Badge>
                );
              })
            ) : (
              (() => {
                const val = selectedValues[0] ?? "";
                const match = optionMap.get(val);
                return (
                  <span className="flex min-w-0 items-center gap-2">
                    {match ? <LobeIcon slug={match.icon} label={match.name || match.slug} size={16} /> : null}
                    <span className="truncate font-medium text-foreground">
                      {match ? match.name || match.slug : val}
                    </span>
                    {match ? (
                      <span className="mono hidden truncate text-[11px] text-muted-foreground sm:inline">
                        {match.slug}
                      </span>
                    ) : null}
                  </span>
                );
              })()
            )}
          </div>
          <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" />
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-(--radix-popover-trigger-width) min-w-[260px] rounded-xl border border-border/80 bg-popover p-1.5 shadow-xl"
      >
        <div className="mb-1.5 flex items-center gap-1.5 rounded-md border border-input bg-background/80 px-2">
          <Search className="size-3.5 text-muted-foreground" />
          <input
            type="text"
            value={query}
            placeholder={t("scriptInspector.searchPlaceholder")}
            onChange={(e) => {
              setQuery(e.target.value);
            }}
            className="h-7.5 w-full bg-transparent text-xs focus:outline-none"
          />
          {loading ? <Loader2 className="size-3 animate-spin text-muted-foreground" /> : null}
        </div>
        <div className="max-h-56 space-y-0.5 overflow-y-auto">
          {options.length === 0 ? (
            <div className="px-2 py-4 text-center text-xs text-muted-foreground">
              {loading ? t("common.loading") : t("scriptInspector.noMatches")}
            </div>
          ) : (
            options.map((opt) => {
              const val = valueOf(opt);
              const isSelected = selectedValues.includes(val);
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => {
                    handleSelect(opt);
                  }}
                  className={cn(
                    "flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-start text-xs transition-colors hover:bg-accent",
                    isSelected && "bg-accent/70 font-medium",
                  )}
                >
                  <LobeIcon slug={opt.icon} label={opt.name || opt.slug} size={18} />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-foreground">
                      {opt.name || opt.slug}
                      {!opt.enabled ? (
                        <span className="ms-1 text-[10px] text-muted-foreground">
                          ({t("common.disabled")})
                        </span>
                      ) : null}
                    </div>
                    <div className="mono truncate text-[10px] text-muted-foreground">
                      {opt.parentSlug ? `${opt.parentSlug} / ${opt.slug}` : opt.slug}
                    </div>
                  </div>
                  {isSelected ? <Check className="size-3.5 shrink-0 text-primary" /> : null}
                </button>
              );
            })
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}

export function ActionButtonControl({
  node,
  disabled,
  busy,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "button" }>;
  disabled: boolean;
  busy: boolean;
  callbacks: CollectionControlCallbacks;
}) {
  const [confirmOpen, setConfirmOpen] = useState(false);
  const Icon = resolveUiIcon(node.icon);

  const variant: "default" | "secondary" | "outline" | "destructive" | "ghost" =
    node.variant === "default" ||
    node.variant === "secondary" ||
    node.variant === "destructive" ||
    node.variant === "ghost"
      ? node.variant
      : "outline";

  return (
    <>
      <Button
        type="button"
        size="sm"
        variant={variant}
        disabled={disabled || busy}
        className="h-8.5 gap-1.5 text-xs"
        onClick={() => {
          if (node.confirm) {
            setConfirmOpen(true);
          } else {
            callbacks.onButtonClick(node.id);
          }
        }}
      >
        {busy ? (
          <Loader2 className="size-3.5 animate-spin" />
        ) : Icon ? (
          <Icon className="size-3.5" />
        ) : null}
        <span>{busy && node.loadingLabel ? node.loadingLabel : node.text}</span>
      </Button>

      {node.confirm ? (
        <ConfirmDialog
          open={confirmOpen}
          onOpenChange={setConfirmOpen}
          title={node.confirm.title}
          desc={node.confirm.description}
          confirmText={node.text}
          destructive={node.confirm.destructive}
          isLoading={busy}
          handleConfirm={() => {
            setConfirmOpen(false);
            callbacks.onButtonClick(node.id);
          }}
        />
      ) : null}
    </>
  );
}

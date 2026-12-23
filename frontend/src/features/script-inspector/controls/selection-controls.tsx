import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, Search, X } from "lucide-react";
import { cn } from "@/lib/utils";
import type { JsonValue } from "@/features/catalog/types";
import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type { UiControlNode } from "../types";

export interface SelectionControlCallbacks {
  onCommitChange: (key: string, oldValue: JsonValue, nextValue: JsonValue) => void;
}

export function ToggleControl({
  node,
  disabled,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "toggle" }>;
  disabled: boolean;
  callbacks: SelectionControlCallbacks;
}) {
  const handleToggle = (checked: boolean) => {
    if (checked === node.value) return;
    callbacks.onCommitChange(node.key, node.value, checked);
  };

  if (node.style === "checkbox") {
    return (
      <label className="inline-flex cursor-pointer items-center gap-2 text-xs select-none">
        <Checkbox
          checked={node.value}
          disabled={disabled}
          onCheckedChange={(v) => {
            handleToggle(Boolean(v));
          }}
        />
        {node.label ? <span className="text-foreground">{node.label}</span> : null}
      </label>
    );
  }

  return (
    <label className="inline-flex cursor-pointer items-center gap-2 text-xs select-none">
      <Switch
        size="sm"
        checked={node.value}
        disabled={disabled}
        onCheckedChange={handleToggle}
      />
      {node.label ? <span className="text-foreground">{node.label}</span> : null}
    </label>
  );
}

export function SelectControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "select" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: SelectionControlCallbacks;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");

  const options = useMemo(
    () => (Array.isArray(node.options) ? node.options : []),
    [node.options],
  );

  const selectedOpt = useMemo(
    () => options.find((o) => o.value === node.value) ?? null,
    [options, node.value],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter(
      (opt) =>
        opt.label.toLowerCase().includes(q) ||
        opt.value.toLowerCase().includes(q) ||
        (opt.description?.toLowerCase().includes(q) ?? false),
    );
  }, [options, query]);

  if (node.searchable) {
    return (
      <Popover
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (!next) setQuery("");
        }}
      >
        <div className="flex w-full items-center gap-1">
          <PopoverTrigger asChild>
            <button
              type="button"
              disabled={disabled}
              className={cn(
                "flex h-9 w-full items-center justify-between gap-2 rounded-lg border bg-background/85 px-3 text-xs transition-colors hover:bg-accent/30 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60",
                hasError ? "border-destructive" : "border-input",
              )}
            >
              <span
                className={cn(
                  "truncate",
                  selectedOpt ? "text-foreground" : "text-muted-foreground",
                )}
              >
                {selectedOpt?.label ?? node.placeholder ?? t("scriptInspector.selectPlaceholder")}
              </span>
              <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" />
            </button>
          </PopoverTrigger>
          {node.clearable && node.value && !disabled ? (
            <button
              type="button"
              aria-label={t("scriptInspector.clear")}
              onClick={() => {
                callbacks.onCommitChange(node.key, node.value, "");
              }}
              className="flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              <X className="size-3.5" />
            </button>
          ) : null}
        </div>
        <PopoverContent
          align="start"
          className="w-(--radix-popover-trigger-width) min-w-[220px] rounded-xl border border-border/80 bg-popover p-1.5 shadow-xl"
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
          </div>
          <div className="max-h-52 space-y-0.5 overflow-y-auto">
            {filtered.length === 0 ? (
              <div className="px-2 py-3 text-center text-xs text-muted-foreground">
                {t("scriptInspector.noMatches")}
              </div>
            ) : (
              filtered.map((opt) => {
                const isSelected = opt.value === node.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    disabled={opt.disabled}
                    onClick={() => {
                      setOpen(false);
                      setQuery("");
                      if (opt.value !== node.value) {
                        callbacks.onCommitChange(node.key, node.value, opt.value);
                      }
                    }}
                    className={cn(
                      "flex w-full items-start gap-2 rounded-lg px-2 py-1.5 text-start text-xs transition-colors hover:bg-accent disabled:cursor-not-allowed disabled:opacity-50",
                      isSelected && "bg-accent/70 font-medium",
                    )}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-foreground">{opt.label}</div>
                      {opt.description ? (
                        <div className="truncate text-[11px] text-muted-foreground">
                          {opt.description}
                        </div>
                      ) : null}
                    </div>
                    {isSelected ? <Check className="mt-0.5 size-3.5 shrink-0 text-primary" /> : null}
                  </button>
                );
              })
            )}
          </div>
        </PopoverContent>
      </Popover>
    );
  }

  return (
    <div className="flex w-full items-center gap-1">
      <Select
        value={node.value || undefined}
        disabled={disabled}
        onValueChange={(next) => {
          if (next !== node.value) {
            callbacks.onCommitChange(node.key, node.value, next);
          }
        }}
      >
        <SelectTrigger
          className={cn(
            "h-9 w-full rounded-lg bg-background/85 text-xs",
            hasError && "border-destructive",
          )}
        >
          <SelectValue placeholder={node.placeholder ?? t("scriptInspector.selectPlaceholder")} />
        </SelectTrigger>
        <SelectContent>
          {options.map((opt) => (
            <SelectItem key={opt.value} value={opt.value} disabled={opt.disabled} className="text-xs">
              <div className="flex flex-col">
                <span>{opt.label}</span>
                {opt.description ? (
                  <span className="text-[11px] text-muted-foreground">{opt.description}</span>
                ) : null}
              </div>
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {node.clearable && node.value && !disabled ? (
        <button
          type="button"
          aria-label={t("scriptInspector.clear")}
          onClick={() => {
            callbacks.onCommitChange(node.key, node.value, "");
          }}
          className="flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <X className="size-3.5" />
        </button>
      ) : null}
    </div>
  );
}

export function RadioControl({
  node,
  disabled,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "radio" }>;
  disabled: boolean;
  callbacks: SelectionControlCallbacks;
}) {
  const options = Array.isArray(node.options) ? node.options : [];
  if (node.variant === "segmented") {
    return (
      <div
        role="radiogroup"
        className={cn(
          "inline-flex flex-wrap items-center gap-0.5 rounded-lg border border-border/80 bg-muted/40 p-0.5",
          node.orientation === "vertical" && "flex-col items-stretch",
        )}
      >
        {options.map((opt) => {
          const active = opt.value === node.value;
          return (
            <button
              key={opt.value}
              type="button"
              role="radio"
              aria-checked={active}
              disabled={disabled || opt.disabled}
              onClick={() => {
                if (opt.value !== node.value) {
                  callbacks.onCommitChange(node.key, node.value, opt.value);
                }
              }}
              className={cn(
                "inline-flex h-7.5 items-center justify-center rounded-md px-2.5 text-xs font-medium transition-all disabled:cursor-not-allowed disabled:opacity-50",
                active
                  ? "bg-background text-foreground shadow-xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              {opt.label}
            </button>
          );
        })}
      </div>
    );
  }

  return (
    <RadioGroup
      value={node.value}
      disabled={disabled}
      onValueChange={(next) => {
        if (next !== node.value) {
          callbacks.onCommitChange(node.key, node.value, next);
        }
      }}
      className={cn(
        node.orientation === "vertical" ? "flex flex-col gap-2" : "flex flex-wrap items-center gap-4",
      )}
    >
      {options.map((opt) => (
        <label
          key={opt.value}
          className={cn(
            "inline-flex cursor-pointer items-center gap-2 text-xs select-none",
            (disabled || opt.disabled) && "cursor-not-allowed opacity-60",
          )}
        >
          <RadioGroupItem value={opt.value} disabled={disabled || opt.disabled} />
          <span>{opt.label}</span>
        </label>
      ))}
    </RadioGroup>
  );
}

export function MultiSelectControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "multiSelect" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: SelectionControlCallbacks;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const values = useMemo(
    () => (Array.isArray(node.value) ? node.value.filter((v): v is string => typeof v === "string") : []),
    [node.value],
  );
  const options = useMemo(
    () => (Array.isArray(node.options) ? node.options : []),
    [node.options],
  );
  const selectedSet = useMemo(() => new Set(values), [values]);
  const optionByValue = useMemo(
    () => new Map(options.map((o) => [o.value, o])),
    [options],
  );

  const toggleVal = (val: string) => {
    const exists = selectedSet.has(val);
    if (!exists && node.maxSelected !== undefined && values.length >= node.maxSelected) {
      return;
    }
    const next = exists ? values.filter((v) => v !== val) : [...values, val];
    callbacks.onCommitChange(node.key, values, next);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          disabled={disabled}
          className={cn(
            "flex min-h-9 w-full flex-wrap items-center justify-between gap-1.5 rounded-lg border bg-background/85 px-2.5 py-1.5 text-start text-xs transition-colors hover:bg-accent/30 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60",
            hasError ? "border-destructive" : "border-input",
          )}
        >
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
            {values.length === 0 ? (
              <span className="text-muted-foreground">
                {t("scriptInspector.multiSelectPlaceholder")}
              </span>
            ) : (
              values.map((val) => (
                <Badge key={val} variant="secondary" className="h-5 gap-1 px-1.5 text-[11px] font-normal">
                  <span>{optionByValue.get(val)?.label ?? val}</span>
                </Badge>
              ))
            )}
          </div>
          <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" />
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-(--radix-popover-trigger-width) min-w-[220px] rounded-xl border border-border/80 bg-popover p-1.5 shadow-xl"
      >
        <div className="max-h-56 space-y-0.5 overflow-y-auto">
          {options.map((opt) => {
            const checked = selectedSet.has(opt.value);
            const atLimit =
              !checked && node.maxSelected !== undefined && values.length >= node.maxSelected;
            return (
              <button
                key={opt.value}
                type="button"
                disabled={opt.disabled || atLimit}
                onClick={() => {
                  toggleVal(opt.value);
                }}
                className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-start text-xs transition-colors hover:bg-accent disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Checkbox checked={checked} tabIndex={-1} className="pointer-events-none" />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-foreground">{opt.label}</div>
                  {opt.description ? (
                    <div className="truncate text-[11px] text-muted-foreground">
                      {opt.description}
                    </div>
                  ) : null}
                </div>
              </button>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}

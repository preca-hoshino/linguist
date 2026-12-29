import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Eye, EyeOff, Lock, Trash2, X } from "lucide-react";
import { cn } from "@/lib/utils";
import type { JsonValue } from "@/features/catalog/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import type { UiControlNode } from "../types";

export interface InputControlCallbacks {
  onLocalChange: (key: string, nextValue: JsonValue) => void;
  onCommitChange: (key: string, oldValue: JsonValue, nextValue: JsonValue) => void;
  onSecretChange: (key: string, nextValue: string | null, reactive: boolean, hadValue: boolean) => void;
}

export function TextInputControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "textInput" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: InputControlCallbacks;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(node.value);
  const committedRef = useRef(node.value);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    setDraft(node.value);
    committedRef.current = node.value;
  }, [node.value]);

  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const flushChange = (next: string) => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (next !== committedRef.current) {
      const prev = committedRef.current;
      committedRef.current = next;
      callbacks.onCommitChange(node.key, prev, next);
    }
  };

  const handleChange = (next: string) => {
    setDraft(next);
    callbacks.onLocalChange(node.key, next);
    if (node.reactive) {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => {
        flushChange(next);
      }, 300);
    }
  };

  return (
    <div
      className={cn(
        "flex h-9 w-full items-center rounded-lg border bg-background/85 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
        hasError ? "border-destructive" : "border-input",
        disabled && "opacity-60",
      )}
    >
      {node.prefix ? (
        <span className="shrink-0 border-e border-border/70 px-2.5 text-xs text-muted-foreground select-none">
          {node.prefix}
        </span>
      ) : null}
      <input
        type="text"
        value={draft}
        disabled={disabled}
        maxLength={node.maxLength}
        pattern={node.pattern}
        placeholder={node.placeholder}
        onChange={(e) => {
          handleChange(e.target.value);
        }}
        onBlur={() => {
          flushChange(draft);
        }}
        className={cn(
          "h-full min-w-0 flex-1 bg-transparent px-2.5 text-xs text-foreground placeholder:text-muted-foreground/70 focus:outline-none disabled:cursor-not-allowed",
          node.mono && "mono",
        )}
      />
      {node.clearable && draft && !disabled ? (
        <button
          type="button"
          aria-label={t("scriptInspector.clear")}
          onClick={() => {
            setDraft("");
            callbacks.onLocalChange(node.key, "");
            flushChange("");
          }}
          className="me-1 rounded p-1 text-muted-foreground hover:text-foreground"
        >
          <X className="size-3" />
        </button>
      ) : null}
      {node.suffix ? (
        <span className="shrink-0 border-s border-border/70 px-2.5 text-xs text-muted-foreground select-none">
          {node.suffix}
        </span>
      ) : null}
    </div>
  );
}

export function TextareaControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "textarea" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: InputControlCallbacks;
}) {
  const [draft, setDraft] = useState(node.value);
  const committedRef = useRef(node.value);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    setDraft(node.value);
    committedRef.current = node.value;
  }, [node.value]);

  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const flushChange = (next: string) => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (next !== committedRef.current) {
      const prev = committedRef.current;
      committedRef.current = next;
      callbacks.onCommitChange(node.key, prev, next);
    }
  };

  return (
    <Textarea
      rows={node.rows || 4}
      value={draft}
      disabled={disabled}
      maxLength={node.maxLength}
      placeholder={node.placeholder}
      onChange={(e) => {
        const next = e.target.value;
        setDraft(next);
        callbacks.onLocalChange(node.key, next);
        if (node.reactive) {
          if (timerRef.current !== null) window.clearTimeout(timerRef.current);
          timerRef.current = window.setTimeout(() => {
            flushChange(next);
          }, 350);
        }
      }}
      onBlur={() => {
        flushChange(draft);
      }}
      className={cn(
        "min-h-[72px] w-full rounded-lg bg-background/85 text-xs",
        node.mono && "mono",
        hasError && "border-destructive",
      )}
    />
  );
}

export function SecretInputControl({
  node,
  disabled,
  hasError,
  pendingValue,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "secretInput" }>;
  disabled: boolean;
  hasError: boolean;
  pendingValue: string | null | undefined;
  callbacks: InputControlCallbacks;
}) {
  const { t } = useTranslation();
  const [showPlain, setShowPlain] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(typeof pendingValue === "string" ? pendingValue : "");

  const isCleared = pendingValue === null;
  const hasEffectiveSecret =
    typeof pendingValue === "string"
      ? pendingValue.length > 0
      : !isCleared && node.hasValue;

  return (
    <div className="flex w-full items-center gap-2">
      {hasEffectiveSecret && !editing && typeof pendingValue !== "string" ? (
        <>
          <div
            className={cn(
              "flex h-9 flex-1 items-center gap-2 rounded-lg border bg-background/70 px-3 text-xs",
              hasError ? "border-destructive" : "border-input",
            )}
          >
            <Lock className="size-3.5 text-emerald-600 dark:text-emerald-400" />
            <Badge
              variant="outline"
              className="border-emerald-500/35 bg-emerald-500/10 text-[11px] font-normal text-emerald-700 dark:text-emerald-300"
            >
              {t("scriptInspector.secretConfigured")}
            </Badge>
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={disabled}
            className="h-9 shrink-0 px-2.5 text-xs"
            onClick={() => {
              setDraft("");
              setEditing(true);
            }}
          >
            {t("scriptInspector.secretReplace")}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            disabled={disabled}
            aria-label={t("scriptInspector.secretClear")}
            title={t("scriptInspector.secretClear")}
            className="size-9 shrink-0 text-muted-foreground hover:text-destructive"
            onClick={() => {
              setDraft("");
              setEditing(false);
              callbacks.onSecretChange(node.key, null, node.reactive, true);
            }}
          >
            <Trash2 className="size-3.5" />
          </Button>
        </>
      ) : (
        <div className="relative flex flex-1 items-center gap-1.5">
          <div className="relative flex-1">
            <Input
              type={showPlain ? "text" : "password"}
              disabled={disabled}
              value={draft}
              placeholder={node.placeholder ?? t("scriptInspector.secretPlaceholder")}
              onChange={(e) => {
                const next = e.target.value;
                setDraft(next);
                callbacks.onSecretChange(
                  node.key,
                  next.length > 0 ? next : null,
                  false,
                  hasEffectiveSecret,
                );
              }}
              onBlur={() => {
                if (node.reactive) {
                  callbacks.onSecretChange(
                    node.key,
                    draft.length > 0 ? draft : null,
                    true,
                    node.hasValue,
                  );
                }
              }}
              className={cn(
                "mono h-9 bg-background/85 pe-9 text-xs",
                hasError && "border-destructive",
              )}
            />
            <button
              type="button"
              tabIndex={-1}
              aria-label={showPlain ? t("scriptInspector.hideSecret") : t("scriptInspector.showSecret")}
              onClick={() => {
                setShowPlain((v) => !v);
              }}
              className="absolute inset-y-0 end-0 flex w-8 items-center justify-center text-muted-foreground hover:text-foreground"
            >
              {showPlain ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
            </button>
          </div>
          {editing ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-9 shrink-0 px-2 text-xs text-muted-foreground"
              onClick={() => {
                setEditing(false);
                setDraft("");
              }}
            >
              {t("common.cancel")}
            </Button>
          ) : null}
        </div>
      )}
    </div>
  );
}

export function NumberControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "number" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: InputControlCallbacks;
}) {
  const stringify = (val: JsonValue): string => {
    if (typeof val === "string") return val;
    if (typeof val === "number") return String(val);
    return "";
  };

  const [draft, setDraft] = useState(() => stringify(node.value));
  const committedRef = useRef<JsonValue>(node.value);

  useEffect(() => {
    setDraft(stringify(node.value));
    committedRef.current = node.value;
  }, [node.value]);

  const parseValue = (raw: string): string | number | null => {
    const trimmed = raw.trim();
    if (node.decimalString) {
      if (trimmed === "") return "0";
      if (!/^-?\d+(\.\d+)?$/.test(trimmed)) return null;
      return trimmed;
    }
    if (trimmed === "") return 0;
    const parsed = node.integer ? Number.parseInt(trimmed, 10) : Number(trimmed);
    if (!Number.isFinite(parsed)) return null;
    let clamped = parsed;
    if (node.min !== undefined && clamped < node.min) clamped = node.min;
    if (node.max !== undefined && clamped > node.max) clamped = node.max;
    return node.integer ? Math.trunc(clamped) : clamped;
  };

  const commit = (raw: string) => {
    const parsed = parseValue(raw);
    if (parsed === null) return;
    if (parsed !== committedRef.current) {
      const prev = committedRef.current;
      committedRef.current = parsed;
      setDraft(String(parsed));
      callbacks.onCommitChange(node.key, prev, parsed);
    }
  };

  return (
    <div
      className={cn(
        "flex h-9 w-full items-center rounded-lg border bg-background/85 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
        hasError ? "border-destructive" : "border-input",
        disabled && "opacity-60",
      )}
    >
      <input
        type={node.decimalString ? "text" : "number"}
        inputMode={node.integer ? "numeric" : "decimal"}
        disabled={disabled}
        min={node.min}
        max={node.max}
        step={node.step ?? (node.integer ? 1 : "any")}
        placeholder={node.placeholder}
        value={draft}
        onChange={(e) => {
          const nextRaw = e.target.value;
          setDraft(nextRaw);
          const parsed = parseValue(nextRaw);
          if (parsed !== null) {
            callbacks.onLocalChange(node.key, parsed);
          }
        }}
        onBlur={() => {
          commit(draft);
        }}
        className="mono h-full min-w-0 flex-1 bg-transparent px-2.5 text-xs text-foreground placeholder:text-muted-foreground/70 focus:outline-none disabled:cursor-not-allowed"
      />
      {node.unit ? (
        <span className="shrink-0 border-s border-border/70 px-2.5 text-xs text-muted-foreground select-none">
          {node.unit}
        </span>
      ) : null}
    </div>
  );
}

export function SliderControl({
  node,
  disabled,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "slider" }>;
  disabled: boolean;
  callbacks: InputControlCallbacks;
}) {
  const [val, setVal] = useState(node.value);
  const committedRef = useRef(node.value);

  useEffect(() => {
    setVal(node.value);
    committedRef.current = node.value;
  }, [node.value]);

  const commit = (next: number) => {
    const clamped = Math.min(node.max, Math.max(node.min, next));
    setVal(clamped);
    if (clamped !== committedRef.current) {
      const prev = committedRef.current;
      committedRef.current = clamped;
      callbacks.onCommitChange(node.key, prev, clamped);
    }
  };

  return (
    <div className="flex w-full items-center gap-3">
      <input
        type="range"
        disabled={disabled}
        min={node.min}
        max={node.max}
        step={node.step}
        value={val}
        onChange={(e) => {
          const next = Number(e.target.value);
          setVal(next);
          callbacks.onLocalChange(node.key, next);
        }}
        onMouseUp={() => {
          commit(val);
        }}
        onTouchEnd={() => {
          commit(val);
        }}
        onKeyUp={() => {
          commit(val);
        }}
        className="h-2 flex-1 cursor-pointer accent-primary disabled:cursor-not-allowed disabled:opacity-50"
      />
      {node.showInput ? (
        <div className="flex h-8 w-24 shrink-0 items-center rounded-md border border-input bg-background/85">
          <input
            type="number"
            disabled={disabled}
            min={node.min}
            max={node.max}
            step={node.step}
            value={val}
            onChange={(e) => {
              const next = Number(e.target.value);
              if (Number.isFinite(next)) {
                setVal(next);
                callbacks.onLocalChange(node.key, next);
              }
            }}
            onBlur={() => {
              commit(val);
            }}
            className="mono h-full min-w-0 flex-1 bg-transparent px-2 text-xs text-foreground focus:outline-none"
          />
          {node.unit ? (
            <span className="pe-2 text-[11px] text-muted-foreground">{node.unit}</span>
          ) : null}
        </div>
      ) : (
        <span className="mono shrink-0 text-xs text-muted-foreground">
          {val}
          {node.unit ? ` ${node.unit}` : ""}
        </span>
      )}
    </div>
  );
}

export function JsonInputControl({
  node,
  disabled,
  hasError,
  callbacks,
}: {
  node: Extract<UiControlNode, { kind: "jsonInput" }>;
  disabled: boolean;
  hasError: boolean;
  callbacks: InputControlCallbacks;
}) {
  const { t } = useTranslation();
  const formatVal = (v: JsonValue) => {
    try {
      return JSON.stringify(v, null, 2);
    } catch {
      return "{}";
    }
  };
  const [draft, setDraft] = useState(() => formatVal(node.value));
  const [parseErr, setParseErr] = useState<string | null>(null);
  const committedRef = useRef<JsonValue>(node.value);

  useEffect(() => {
    setDraft(formatVal(node.value));
    committedRef.current = node.value;
    setParseErr(null);
  }, [node.value]);

  const commit = () => {
    try {
      const parsed = JSON.parse(draft.trim() || "{}") as JsonValue;
      setParseErr(null);
      if (JSON.stringify(parsed) !== JSON.stringify(committedRef.current)) {
        const prev = committedRef.current;
        committedRef.current = parsed;
        callbacks.onCommitChange(node.key, prev, parsed);
      }
    } catch {
      setParseErr(t("scriptInspector.invalidJson"));
    }
  };

  return (
    <div className="w-full space-y-1">
      <Textarea
        rows={node.rows || 4}
        disabled={disabled}
        placeholder={node.placeholder ?? "{}"}
        value={draft}
        onChange={(e) => {
          const next = e.target.value;
          setDraft(next);
          try {
            const parsed = JSON.parse(next.trim() || "{}") as JsonValue;
            setParseErr(null);
            callbacks.onLocalChange(node.key, parsed);
          } catch {
            setParseErr(t("scriptInspector.invalidJson"));
          }
        }}
        onBlur={commit}
        className={cn(
          "mono min-h-[76px] w-full rounded-lg bg-background/85 text-xs",
          (hasError || parseErr) && "border-destructive",
        )}
      />
      {parseErr ? <p className="text-[11px] text-destructive">{parseErr}</p> : null}
    </div>
  );
}

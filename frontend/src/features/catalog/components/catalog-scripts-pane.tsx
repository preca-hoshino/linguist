import { lazy, Suspense, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Code2,
  Download,
  GripVertical,
  Play,
  Plus,
  Trash2,
  Upload,
  X,
  Power,
  PowerOff,
} from "lucide-react";
import { cn } from "@/lib/utils";
import { ScriptLangIcon } from "@/components/script-lang-icon";
import { scriptHookIcon } from "../script-hook-icon";
import { hooksForCatalogResource } from "../script-hooks";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { HookTemplateMenu } from "./hook-template-menu";
import {
  detectPrimaryScriptHook,
  downloadScriptFile,
  splitScriptSlug,
  type ScriptHookTemplateId,
} from "../script-io";
import type { CatalogResource, ScriptDraftItem, ValidateScriptsResult } from "../types";

function PlainCode({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  readOnly?: boolean;
  onChange?: (value: string) => void;
}) {
  return (
    <Textarea
      className="mono h-full min-h-[260px] w-full resize-none font-mono text-xs"
      aria-label={label}
      value={value}
      onChange={(e) => {
        onChange?.(e.target.value);
      }}
    />
  );
}

const CodeEditor = lazy(() =>
  import("./code-editor").catch(() => ({ default: PlainCode })),
);


function ScriptSemanticIcon({ code, enabled }: { code: string; enabled: boolean }) {
  const hook = detectPrimaryScriptHook(code);
  const Icon = scriptHookIcon(hook);

  return (
    <span className="relative flex size-8 shrink-0 items-center justify-center rounded-lg border border-border/70 bg-background/80 text-muted-foreground">
      <Icon className="size-4" />
      <span
        className={cn(
          "absolute -end-0.5 -bottom-0.5 size-2 rounded-full ring-2 ring-background",
          enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
        )}
      />
    </span>
  );
}

interface CatalogScriptsPaneProps {
  resource: CatalogResource;
  scripts: ScriptDraftItem[];
  activeIdx: number;
  validation: ValidateScriptsResult | null;
  validating: boolean;
  scriptErrors: Record<number, { slug?: string }>;
  onSelectScript: (idx: number) => void;
  onAddScript: (template?: ScriptHookTemplateId) => void;
  onUpdateScript: (idx: number, patch: Partial<ScriptDraftItem>) => void;
  onRemoveScript: (idx: number) => void;
  onReorderScripts: (fromIdx: number, toIdx: number) => void;
  onUploadFiles: (files: FileList | File[]) => void;
  onValidate: () => void;
  onSaveShortcut: () => void;
  onDismissValidation: () => void;
}

export function CatalogScriptsPane({
  resource,
  scripts,
  activeIdx,
  validation,
  validating,
  scriptErrors,
  onSelectScript,
  onAddScript,
  onUpdateScript,
  onRemoveScript,
  onReorderScripts,
  onUploadFiles,
  onValidate,
  onSaveShortcut,
  onDismissValidation,
}: CatalogScriptsPaneProps) {
  const { t } = useTranslation();
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const [dropIdx, setDropIdx] = useState<number | null>(null);
  const [fileDragOver, setFileDragOver] = useState(false);

  const activeScript = scripts[activeIdx] ?? null;
  const activeError = scriptErrors[activeIdx];
  const activeSlugParts = activeScript
    ? splitScriptSlug(activeScript.slug)
    : { base: "", ext: ".ts" as const, hasExplicitExt: false };

  function handleFileDrop(event: React.DragEvent<HTMLDivElement>) {
    if (event.dataTransfer.files.length > 0) {
      event.preventDefault();
      setFileDragOver(false);
      onUploadFiles(event.dataTransfer.files);
    }
  }

  return (
    <div
      className="flex min-h-0 flex-1 flex-col overflow-hidden lg:flex-row"
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("Files")) {
          e.preventDefault();
          setFileDragOver(true);
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
          setFileDragOver(false);
        }
      }}
      onDrop={handleFileDrop}
    >
      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept=".ts,.js,.mts,.mjs,.json"
        className="hidden"
        onChange={(e) => {
          if (e.target.files && e.target.files.length > 0) {
            onUploadFiles(e.target.files);
          }
          e.target.value = "";
        }}
      />

      {/* Left Minimal Script List */}
      <aside className="relative flex w-full shrink-0 flex-col border-b border-border/80 bg-muted/20 lg:w-[272px] lg:border-e lg:border-b-0">
        {fileDragOver ? (
          <div className="pointer-events-none absolute inset-2 z-20 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-primary bg-background/90 text-center">
            <Upload className="mb-1.5 size-5 text-primary" />
            <span className="text-xs font-medium text-foreground">{t("catalogExtras.scriptsPane.dropTitle")}</span>
            <span className="text-[11px] text-muted-foreground">{t("catalogExtras.scriptsPane.dropSubtitle")}</span>
          </div>
        ) : null}

        {/* Left Toolbar */}
        <div className="flex items-center justify-between gap-2 border-b border-border/70 px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <span className="text-xs font-semibold tracking-wide text-foreground">{t("catalogExtras.scriptsPane.chainTitle")}</span>
            <Badge variant="secondary" className="mono h-5 px-1.5 text-[11px]">
              {scripts.length}
            </Badge>
          </div>

          <div className="flex items-center gap-1">
            {/* New Script Split Button */}
            <div className="inline-flex items-center rounded-md border border-border/70 bg-background/70">
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="size-7 rounded-e-none"
                title={t("catalogExtras.scriptsPane.newScript")}
                aria-label={t("catalogExtras.scriptsPane.newScript")}
                onClick={() => {
                  onAddScript("default");
                }}
              >
                <Plus className="size-3.5" />
              </Button>
              <HookTemplateMenu
                hooks={hooksForCatalogResource(resource)}
                onSelect={(template) => {
                  onAddScript(template);
                }}
                defaultLabel={t("catalogExtras.scriptsPane.tplDefault")}
                blankLabel={t("catalogExtras.scriptsPane.tplBlank")}
                searchPlaceholder={t("catalogExtras.scriptsPane.searchTemplate")}
                triggerTitle={t("catalogExtras.scriptsPane.chooseTemplate")}
              />
            </div>

            <Button
              type="button"
              variant="outline"
              size="icon"
              className="size-7 border-border/70 bg-background/70"
              title={t("catalogExtras.scriptsPane.uploadTooltip")}
              aria-label={t("catalogExtras.scriptsPane.uploadAria")}
              onClick={() => {
                fileInputRef.current?.click();
              }}
            >
              <Upload className="size-3.5" />
            </Button>
          </div>
        </div>

        {/* Script Items */}
        <div className="max-h-44 flex-1 space-y-1 overflow-y-auto p-2 lg:max-h-none">
          {scripts.length === 0 ? (
            <div className="flex h-full min-h-[120px] flex-col items-center justify-center gap-1.5 px-3 py-6 text-center">
              <p className="text-xs font-medium text-muted-foreground">{t("catalogExtras.scriptsPane.noScripts")}</p>
              <p className="text-[11px] text-muted-foreground/80">
                {t("catalogExtras.scriptsPane.noScriptsHint")}
              </p>
            </div>
          ) : (
            scripts.map((unit, idx) => {
              const isActive = idx === activeIdx;
              const hasError = Boolean(scriptErrors[idx]);
              return (
                <div
                  key={unit.clientKey}
                  draggable
                  onDragStart={() => {
                    setDragIdx(idx);
                  }}
                  onDragOver={(e) => {
                    if (e.dataTransfer.types.includes("Files")) return;
                    e.preventDefault();
                    setDropIdx(idx);
                  }}
                  onDrop={(e) => {
                    if (e.dataTransfer.types.includes("Files")) return;
                    e.preventDefault();
                    if (dragIdx !== null && dragIdx !== idx) {
                      onReorderScripts(dragIdx, idx);
                    }
                    setDragIdx(null);
                    setDropIdx(null);
                  }}
                  onDragEnd={() => {
                    setDragIdx(null);
                    setDropIdx(null);
                  }}
                  onClick={() => {
                    onSelectScript(idx);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      onSelectScript(idx);
                    } else if (e.altKey && e.key === "ArrowUp" && idx > 0) {
                      e.preventDefault();
                      onReorderScripts(idx, idx - 1);
                    } else if (e.altKey && e.key === "ArrowDown" && idx < scripts.length - 1) {
                      e.preventDefault();
                      onReorderScripts(idx, idx + 1);
                    }
                  }}
                  role="button"
                  tabIndex={0}
                  className={cn(
                    "group relative flex cursor-pointer items-center gap-2.5 rounded-lg border border-transparent px-2.5 py-2 transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    isActive
                      ? "bg-accent text-foreground shadow-xs"
                      : "text-foreground/85 hover:bg-accent/60 hover:text-foreground",
                    hasError && "border-destructive/70",
                    !unit.enabled && "opacity-55",
                    dragIdx === idx && "opacity-40",
                    dropIdx === idx &&
                      dragIdx !== null &&
                      dragIdx !== idx &&
                      "border-t-2 border-t-primary",
                  )}
                >
                  {isActive ? (
                    <span className="absolute start-0 top-2 bottom-2 w-0.5 rounded-full bg-primary" />
                  ) : null}

                  {/* Icon (swaps to drag handle on hover) */}
                  <div className="relative size-8 shrink-0">
                    <div className="transition-opacity group-hover:opacity-0">
                      <ScriptSemanticIcon code={unit.code} enabled={unit.enabled} />
                    </div>
                    <div
                      className="absolute inset-0 flex cursor-grab items-center justify-center rounded-lg bg-background text-muted-foreground opacity-0 shadow-xs transition-opacity group-hover:opacity-100 active:cursor-grabbing"
                      title={t("catalogExtras.scriptsPane.dragHint")}
                    >
                      <GripVertical className="size-3.5" />
                    </div>
                  </div>

                  {/* Minimal Text: Name + Slug */}
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-xs font-medium leading-snug">
                      {unit.name.trim() || unit.slug.trim() || t("catalogExtras.scriptsPane.unnamedScript", { index: idx + 1 })}
                    </div>
                    <div className="mono truncate text-[11px] text-muted-foreground">
                      {(() => {
                        const parts = splitScriptSlug(unit.slug);
                        return parts.base ? `${parts.base}${parts.ext}` : `unnamed${parts.ext}`;
                      })()}
                    </div>
                  </div>

                  {/* Hover Actions: Download + Delete */}
                  <div
                    className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
                    onClick={(e) => {
                      e.stopPropagation();
                    }}
                  >
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-6 text-muted-foreground hover:text-foreground"
                      title={t("catalogExtras.scriptsPane.downloadTooltip")}
                      aria-label={t("catalogExtras.scriptsPane.downloadAria", { name: unit.name || unit.slug })}
                      onClick={() => {
                        downloadScriptFile(unit);
                      }}
                    >
                      <Download className="size-3" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-6 text-muted-foreground hover:text-destructive"
                      title={t("catalogExtras.scriptsPane.deleteTooltip")}
                      aria-label={t("catalogExtras.scriptsPane.deleteAria", { name: unit.name || unit.slug })}
                      onClick={() => {
                        onRemoveScript(idx);
                      }}
                    >
                      <Trash2 className="size-3" />
                    </Button>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </aside>

      {/* Right Editor Workspace */}
      <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
        {!activeScript ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-4 p-8 text-center">
            <div className="flex size-12 items-center justify-center rounded-2xl border border-border/80 bg-muted/30">
              <Code2 className="size-6 text-muted-foreground" />
            </div>
            <div className="space-y-1">
              <h3 className="text-sm font-semibold">{t("catalogExtras.scriptsPane.emptyHeading")}</h3>
              <p className="max-w-sm text-xs text-muted-foreground">
                {t("catalogExtras.scriptsPane.emptyDesc")}
              </p>
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2">
              <Button
                type="button"
                variant="default"
                size="sm"
                className="gap-1.5"
                onClick={() => {
                  onAddScript("default");
                }}
              >
                <Plus className="size-3.5" />
                <span>{t("catalogExtras.scriptsPane.newScript")}</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="gap-1.5"
                onClick={() => {
                  fileInputRef.current?.click();
                }}
              >
                <Upload className="size-3.5" />
                <span>{t("catalogExtras.scriptsPane.uploadLocal")}</span>
              </Button>
            </div>
          </div>
        ) : (
          <>
            {/* Editor Metadata Topbar */}
            <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/70 bg-muted/15 px-4 py-2.5">
              <div className="flex min-w-0 flex-1 items-center gap-2.5">
                <Input
                  className="h-8 min-w-[120px] flex-1 max-w-[210px] bg-background/85 text-xs font-medium"
                  aria-label={t("catalogExtras.scriptsPane.scriptNameLabel")}
                  placeholder={t("catalogExtras.scriptsPane.scriptNameLabel")}
                  value={activeScript.name}
                  onChange={(e) => {
                    onUpdateScript(activeIdx, { name: e.target.value });
                  }}
                />
                <div className="flex h-8 min-w-[160px] max-w-[270px] flex-1 items-center gap-1.5">
                  <div
                    className={cn(
                      "flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-md border bg-background/85 px-2 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
                      activeError?.slug ? "border-destructive" : "border-input",
                    )}
                  >
                    <ScriptLangIcon ext={activeSlugParts.ext} size={16} />
                    <input
                      type="text"
                      className="mono min-w-0 flex-1 bg-transparent text-xs text-foreground placeholder:text-muted-foreground focus:outline-none"
                      aria-label={t("catalogExtras.scriptsPane.scriptSlugLabel")}
                      placeholder="script-slug"
                      title={activeError?.slug}
                      value={activeSlugParts.base}
                      onChange={(e) => {
                        const nextBase = e.target.value;
                        const nextSlug = activeSlugParts.hasExplicitExt
                          ? `${nextBase}${activeSlugParts.ext}`
                          : nextBase;
                        onUpdateScript(activeIdx, { slug: nextSlug });
                      }}
                    />
                  </div>
                  <button
                    type="button"
                    title={t("catalogExtras.scriptsPane.toggleExtTitle")}
                    onClick={() => {
                      const nextExt = activeSlugParts.ext === ".ts" ? ".js" : ".ts";
                      const base = activeSlugParts.base || "script";
                      onUpdateScript(activeIdx, { slug: `${base}${nextExt}` });
                    }}
                    className="mono h-8 shrink-0 rounded-md px-1.5 text-[11px] font-medium text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                  >
                    {activeSlugParts.ext}
                  </button>
                </div>
                {activeError?.slug ? (
                  <span className="shrink-0 text-[11px] text-destructive">{activeError.slug}</span>
                ) : null}
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <div className="flex items-center gap-0.5" role="group" aria-label={t("catalogExtras.scriptsPane.enableGroupAria")}>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className={cn(
                      "h-8 gap-1.5 px-2 text-xs shadow-none",
                      activeScript.enabled
                        ? "bg-emerald-500/10 text-emerald-600 hover:bg-emerald-500/15 hover:text-emerald-600 dark:text-emerald-400 dark:hover:text-emerald-400"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                    aria-pressed={activeScript.enabled}
                    onClick={() => {
                      if (!activeScript.enabled) {
                        onUpdateScript(activeIdx, { enabled: true });
                      }
                    }}
                  >
                    <Power className="size-3.5" />
                    <span>{t("catalogExtras.scriptsPane.enableAction")}</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className={cn(
                      "h-8 gap-1.5 px-2 text-xs shadow-none",
                      !activeScript.enabled
                        ? "text-foreground hover:bg-accent"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                    aria-pressed={!activeScript.enabled}
                    onClick={() => {
                      if (activeScript.enabled) {
                        onUpdateScript(activeIdx, { enabled: false });
                      }
                    }}
                  >
                    <PowerOff className="size-3.5" />
                    <span>{t("catalogExtras.scriptsPane.disableAction")}</span>
                  </Button>
                </div>

                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="size-8 text-muted-foreground hover:text-foreground"
                  disabled={validating}
                  onClick={onValidate}
                  aria-label={validating ? t("catalogExtras.scriptsPane.validatingBtn") : t("catalogExtras.scriptsPane.validateBtn")}
                  title={validating ? t("catalogExtras.scriptsPane.validatingBtn") : t("catalogExtras.scriptsPane.validateBtn")}
                >
                  <Play className="size-3.5" />
                </Button>
              </div>
            </div>

            {/* Monaco Editor Container */}
            <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-hidden p-3">
              <Suspense
                fallback={
                  <PlainCode
                    label={activeScript.name || activeScript.slug}
                    value={activeScript.code}
                    onChange={(code) => {
                      onUpdateScript(activeIdx, { code });
                    }}
                  />
                }
              >
                <CodeEditor
                  key={`monaco-workspace-${resource}`}
                  modelKey={activeScript.clientKey}
                  label={activeScript.name || activeScript.slug || `script-${activeIdx + 1}`}
                  language={activeSlugParts.ext === ".js" ? "javascript" : "typescript"}
                  value={activeScript.code}
                  onChange={(code) => {
                    onUpdateScript(activeIdx, { code });
                  }}
                  onSaveShortcut={onSaveShortcut}
                />
              </Suspense>

              {validation ? (
                <Alert
                  variant={validation.ok ? "default" : "destructive"}
                  className="relative shrink-0 py-2 pe-9"
                >
                  <AlertDescription className="mono text-xs">
                    {validation.ok
                      ? t("catalogExtras.scriptsPane.validationPassed", {
                          hooks: validation.hooks?.join(", ") || "—",
                          tags: validation.tags?.join(", ") || "—",
                        })
                      : t("catalogExtras.scriptsPane.validationFailed", {
                          message: validation.message ?? t("catalogExtras.scriptsPane.unknownError"),
                        })}
                  </AlertDescription>
                  <button
                    type="button"
                    aria-label={t("catalogExtras.scriptsPane.dismissValidation")}
                    className="absolute top-2 end-2 rounded p-0.5 text-muted-foreground hover:text-foreground"
                    onClick={onDismissValidation}
                  >
                    <X className="size-3.5" />
                  </button>
                </Alert>
              ) : null}
            </div>
          </>
        )}
      </section>

    </div>
  );
}

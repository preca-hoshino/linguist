import { lazy, Suspense, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  Code2,
  Download,
  Eye,
  GripVertical,
  Play,
  Plus,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { cn } from "@/lib/utils";
import { ScriptLangIcon } from "@/components/script-lang-icon";
import { scriptHookIcon } from "../script-hook-icon";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import {
  detectPrimaryScriptHook,
  downloadScriptFile,
  splitScriptSlug,
  type ScriptHookTemplateId,
} from "../script-io";
import {
  ScriptInspectorPreviewDrawer,
  scriptHasInspectorSource,
  type InspectorEntityDraft,
} from "@/features/script-inspector";
import type { CatalogResource, ScriptDraftItem, ScriptScope, ValidateScriptsResult } from "../types";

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
  scope?: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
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
  scope,
  entityId,
  entityDraft,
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
  const [previewOpen, setPreviewOpen] = useState(false);

  const activeScript = scripts[activeIdx] ?? null;
  const activeHasInspector = activeScript
    ? scriptHasInspectorSource(activeScript.code, activeScript.hasInspector)
    : false;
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
              <DropdownMenu modal={false}>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="h-7 w-5 rounded-s-none border-s border-border/70"
                    title={t("catalogExtras.scriptsPane.chooseTemplate")}
                    aria-label={t("catalogExtras.scriptsPane.chooseTemplate")}
                  >
                    <ChevronDown className="size-3" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-44 text-xs">
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("default");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplDefault")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onIngress");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnIngress")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onRoute");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnRoute")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onPrepareAttempt");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnPrepareAttempt")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onResponse");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnResponse")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onStreamEvent");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnStreamEvent")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onBilling");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplOnBilling")}
                  </DropdownMenuItem>
                  {resource === "providers" && (
                    <DropdownMenuItem onClick={() => { onAddScript("onHealthCheck"); }}>
                      {t("catalogExtras.scriptsPane.tplOnHealthCheck")}
                    </DropdownMenuItem>
                  )}
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("onInspector");
                    }}
                  >
                    {t("scriptInspector.tplOnInspector")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    onClick={() => {
                      onAddScript("blank");
                    }}
                  >
                    {t("catalogExtras.scriptsPane.tplBlank")}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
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
                    "group relative flex cursor-pointer items-center gap-2.5 rounded-lg border px-2.5 py-2 transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    isActive
                      ? "border-primary/40 bg-background text-foreground shadow-xs"
                      : "border-transparent text-foreground/85 hover:bg-background/60",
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
                      className="absolute inset-0 flex cursor-grab items-center justify-center rounded-lg border border-border/60 bg-background/90 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 active:cursor-grabbing"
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
                <div
                  className={cn(
                    "flex h-8 min-w-[160px] flex-1 max-w-[250px] items-center gap-1.5 rounded-md border bg-background/85 px-2 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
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
                  <button
                    type="button"
                    title={t("catalogExtras.scriptsPane.toggleExtTitle")}
                    onClick={() => {
                      const nextExt = activeSlugParts.ext === ".ts" ? ".js" : ".ts";
                      const base = activeSlugParts.base || "script";
                      onUpdateScript(activeIdx, { slug: `${base}${nextExt}` });
                    }}
                    className="mono shrink-0 rounded border border-border/80 bg-muted/60 px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                  >
                    {activeSlugParts.ext}
                  </button>
                </div>
                {activeError?.slug ? (
                  <span className="shrink-0 text-[11px] text-destructive">{activeError.slug}</span>
                ) : null}
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <label className="flex h-8 cursor-pointer items-center gap-2 rounded-md border border-border/70 bg-background/70 px-2.5 text-xs select-none">
                  <Switch
                    size="sm"
                    checked={activeScript.enabled}
                    onCheckedChange={(checked) => {
                      onUpdateScript(activeIdx, { enabled: checked });
                    }}
                  />
                  <span className="text-muted-foreground">
                    {activeScript.enabled ? t("common.enabled") : t("common.disabled")}
                  </span>
                </label>

                {scope ? (
                  <Button
                    type="button"
                    variant={previewOpen ? "default" : "outline"}
                    size="sm"
                    className="h-8 gap-1.5 px-2.5"
                    title={t("scriptInspector.previewToggle")}
                    onClick={() => {
                      setPreviewOpen((v) => !v);
                    }}
                  >
                    <Eye className="size-3.5" />
                    <span className="hidden sm:inline">{t("scriptInspector.previewBtn")}</span>
                    {activeHasInspector && !previewOpen ? (
                      <span className="size-1.5 rounded-full bg-emerald-500" />
                    ) : null}
                  </Button>
                ) : null}

                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  className="h-8 gap-1.5 px-3"
                  disabled={validating}
                  onClick={onValidate}
                >
                  <Play className="size-3" />
                  <span>{validating ? t("catalogExtras.scriptsPane.validatingBtn") : t("catalogExtras.scriptsPane.validateBtn")}</span>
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

      {scope && previewOpen && activeScript ? (
        <ScriptInspectorPreviewDrawer
          scope={scope}
          entityId={entityId}
          entityDraft={entityDraft}
          script={activeScript}
          onUpdateScript={(patch) => {
            onUpdateScript(activeIdx, patch);
          }}
          onClose={() => {
            setPreviewOpen(false);
          }}
        />
      ) : null}
    </div>
  );
}

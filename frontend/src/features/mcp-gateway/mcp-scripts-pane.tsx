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
import { scriptHookIcon } from "@/features/catalog/script-hook-icon";
import {
  createClientKey,
  downloadScriptFile,
  splitScriptSlug,
  uniqueScriptSlug,
} from "@/features/catalog/script-io";
import {
  ScriptInspectorPreviewDrawer,
  scriptHasInspectorSource,
  type InspectorEntityDraft,
} from "@/features/script-inspector";
import type { ScriptDraftItem, ValidateScriptsResult } from "@/features/catalog/types";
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
  import("@/features/catalog/components/code-editor").catch(() => ({
    default: PlainCode,
  })),
);

export type McpScriptKind = "mcpServer" | "mcpEndpoint" | "mcpRoute";

export type McpHookTemplateId =
  | "default"
  | "onMcpIngress"
  | "onMcpListTools"
  | "onMcpRoute"
  | "onMcpPrepareAttempt"
  | "onMcpResponse"
  | "onMcpStreamEvent"
  | "onMcpUpstreamError"
  | "onMcpBilling"
  | "onMcpFinalize"
  | "onMcpHealthCheck"
  | "onInspector"
  | "blank";

export function createMcpScriptTemplate(
  kind: McpScriptKind,
  template: McpHookTemplateId = "default",
): string {
  const hook =
    template === "default"
      ? kind === "mcpRoute"
        ? "onMcpRoute"
        : kind === "mcpEndpoint"
          ? "onMcpIngress"
          : "onMcpPrepareAttempt"
      : template;
  switch (hook) {
    case "onMcpRoute":
      return `export const tags = [];

export const bindings: McpRouteBindingSpec[] = [
  {
    endpoint: "coding-agent",
    server: "github-mcp",
    prefix: "gh__",
  },
];

export async function onMcpRoute(ctx: McpRouteContext): Promise<McpRouteDecision> {
  return { kind: "continue" };
}
`;
    case "onMcpListTools":
      return `export async function onMcpListTools(ctx: McpListToolsContext): Promise<McpListToolsDecision> {
  if (ctx.request.headers["x-readonly"] === "true") {
    return {
      kind: "replaceTools",
      tools: ctx.tools.filter((t) => Boolean(t.readOnlyHint ?? t.annotations?.readOnlyHint)),
    };
  }
  return { kind: "continue" };
}
`;
    case "onMcpIngress":
      return `export const tags = [];\n\nexport async function onMcpIngress(ctx: McpIngressContext): Promise<McpIngressDecision> {\n  return { kind: "continue" };\n}\n`;
    case "onMcpPrepareAttempt":
      return `export const tags = [];

export async function onMcpPrepareAttempt(ctx: McpPrepareAttemptContext): Promise<McpPrepareAttemptDecision> {
  const slots = ctx.server.credentialSlots.filter((s) => s.enabled && !linguist.kv.get(\`cooldown:\${s.id}\`));
  if (slots.length > 0) {
    const idx = (linguist.kv.incr("pool_rr", 1, 86400) ?? 1) % slots.length;
    const chosen = slots[idx];
    return {
      kind: "patchRequest",
      patch: { credentialSlot: chosen.id },
      statePatch: { selectedSlot: chosen.id },
    };
  }
  return { kind: "continue" };
}
`;
    case "onMcpResponse":
      return `export function onMcpResponse(ctx: McpResponseContext): McpResponseDecision {\n  return { kind: "continue" };\n}\n`;
    case "onMcpStreamEvent":
      return `export function onMcpStreamEvent(ctx: McpStreamEventContext): McpStreamEventDecision {\n  return { kind: "continue" };\n}\n`;
    case "onMcpUpstreamError":
      return `export async function onMcpUpstreamError(ctx: McpUpstreamErrorContext): Promise<McpUpstreamErrorDecision> {
  const slot = typeof ctx.state.selectedSlot === "string" ? ctx.state.selectedSlot : null;
  if (slot && (ctx.error.statusCode === 401 || ctx.error.statusCode === 429)) {
    linguist.kv.set(\`cooldown:\${slot}\`, true, 60);
    return { kind: "retryAttempt", statePatch: { lastFailedSlot: slot } };
  }
  return { kind: "continue" };
}
`;
    case "onMcpBilling":
      return `export async function onMcpBilling(ctx: McpBillingContext): Promise<McpBillingResult> {\n  return {\n    status: "unpriced",\n  };\n}\n`;
    case "onMcpFinalize":
      return `export async function onMcpFinalize(ctx: McpFinalizeContext): Promise<McpFinalizeDecision> {\n  return { kind: "continue" };\n}\n`;
    case "onMcpHealthCheck":
      return `export async function onMcpHealthCheck(ctx) {\n  return { kind: "continue" };\n}\n`;
    case "onInspector":
      return `export const configVersion = 1;

export function onInspector(ui: UiBuilder, config: UiConfig, ctx: InspectorContext) {
  ui.group("mcpConfig", "MCP Script Configuration", { icon: "plug", collapsible: true }, (g) => {
    g.row("Policy", (r) => {
      r.toggle("readOnlyMode", { label: "Read-Only Guard", default: false, publishToMeta: true });
      r.number("timeoutMs", { label: "Timeout", default: 15000, min: 1000, unit: "ms" });
    });

    g.row("Allowed Tools", (r) => {
      r.tagsInput("allowTools", { placeholder: "tool_name or prefix*", default: [] });
    });
  });
}

export function onValidate(config: Readonly<UiConfig>): ValidateResult {
  if (Number(config.timeoutMs ?? 0) < 1000) {
    return { valid: false, errors: [{ key: "timeoutMs", message: "Timeout must be >= 1000ms" }] };
  }
  return { valid: true };
}
`;
    case "blank":
      return `export const tags = [];\nexport const meta = {};\n`;
    default:
      return `export async function ${String(hook)}(ctx) {\n  return { kind: "continue" };\n}\n`;
  }
}

function detectMcpPrimaryHook(code: string): string | null {
  const hooks = [
    "onMcpRoute",
    "onMcpListTools",
    "onMcpHealthCheck",
    "onMcpBilling",
    "onMcpIngress",
    "onMcpPrepareAttempt",
    "onMcpStreamEvent",
    "onMcpResponse",
    "onMcpUpstreamError",
    "onMcpFinalize",
    "onInspector",
  ];
  for (const hook of hooks) {
    const pattern = new RegExp(`export\\s+(?:async\\s+)?function\\s+${hook}\\b`);
    if (pattern.test(code)) return hook;
  }
  return null;
}

function ScriptSemanticIcon({ code, enabled }: { code: string; enabled: boolean }) {
  const hook = detectMcpPrimaryHook(code);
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

export async function readMcpUploadedScripts(
  files: FileList | File[],
  existingSlugs: ReadonlySet<string>,
): Promise<ScriptDraftItem[]> {
  const out: ScriptDraftItem[] = [];
  const used = new Set(existingSlugs);
  for (const file of Array.from(files)) {
    const text = await file.text();
    const rawBase = file.name.replace(/\.(?:mts|cts|tsx|ts|mjs|cjs|js)$/i, "");
    const ext = /\.js$/i.test(file.name) ? ".js" : ".ts";
    const slug = uniqueScriptSlug(`${rawBase || "script"}${ext}`, used);
    used.add(slug);
    out.push({
      id: "",
      slug,
      name: rawBase || slug,
      enabled: true,
      code: text,
      clientKey: createClientKey(),
    });
  }
  return out;
}

interface McpScriptsPaneProps {
  kind: McpScriptKind;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  scripts: ScriptDraftItem[];
  activeIdx: number;
  validation: ValidateScriptsResult | null;
  validating: boolean;
  onSelectScript: (idx: number) => void;
  onAddScript: (template?: McpHookTemplateId) => void;
  onUpdateScript: (idx: number, patch: Partial<ScriptDraftItem>) => void;
  onRemoveScript: (idx: number) => void;
  onReorderScripts: (fromIdx: number, toIdx: number) => void;
  onUploadFiles: (files: FileList | File[]) => void;
  onValidate: () => void;
  onSaveShortcut: () => void;
  onDismissValidation: () => void;
}

export function McpScriptsPane({
  kind,
  entityId,
  entityDraft,
  scripts,
  activeIdx,
  validation,
  validating,
  onSelectScript,
  onAddScript,
  onUpdateScript,
  onRemoveScript,
  onReorderScripts,
  onUploadFiles,
  onValidate,
  onSaveShortcut,
  onDismissValidation,
}: McpScriptsPaneProps) {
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
  const activeSlugParts = activeScript
    ? splitScriptSlug(activeScript.slug)
    : { base: "", ext: ".ts" as const, hasExplicitExt: false };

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
      onDrop={(e) => {
        if (e.dataTransfer.files.length > 0) {
          e.preventDefault();
          setFileDragOver(false);
          onUploadFiles(e.dataTransfer.files);
        }
      }}
    >
      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept=".ts,.js,.mts,.mjs"
        className="hidden"
        onChange={(e) => {
          if (e.target.files && e.target.files.length > 0) {
            onUploadFiles(e.target.files);
          }
          e.target.value = "";
        }}
      />

      <aside className="relative flex w-full shrink-0 flex-col border-b border-border/80 bg-muted/20 lg:w-[272px] lg:border-e lg:border-b-0">
        {fileDragOver ? (
          <div className="pointer-events-none absolute inset-2 z-20 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-primary bg-background/90 text-center">
            <Upload className="mb-1.5 size-5 text-primary" />
            <span className="text-xs font-medium text-foreground">{t("mcpGateway.scriptsPane.dropTitle")}</span>
            <span className="text-[11px] text-muted-foreground">{t("mcpGateway.scriptsPane.dropSubtitle")}</span>
          </div>
        ) : null}

        <div className="flex items-center justify-between gap-2 border-b border-border/70 px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <span className="text-xs font-semibold tracking-wide text-foreground">{t("mcpGateway.scriptsPane.chainTitle")}</span>
            <Badge variant="secondary" className="mono h-5 px-1.5 text-[11px]">
              {scripts.length}
            </Badge>
          </div>

          <div className="flex items-center gap-1">
            <div className="inline-flex items-center rounded-md border border-border/70 bg-background/70">
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="size-7 rounded-e-none"
                title={t("mcpGateway.scriptsPane.newScript")}
                aria-label={t("mcpGateway.scriptsPane.newScript")}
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
                    title={t("mcpGateway.scriptsPane.chooseTemplate")}
                    aria-label={t("mcpGateway.scriptsPane.chooseTemplate")}
                  >
                    <ChevronDown className="size-3" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-52 text-xs">
                  <DropdownMenuItem onClick={() => { onAddScript("default"); }}>
                    {t("mcpGateway.scriptsPane.tplDefault")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  {kind === "mcpRoute" ? (
                    <>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpRoute"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpRoute")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpListTools"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpListTools")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpFinalize"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpFinalize")}
                      </DropdownMenuItem>
                    </>
                  ) : kind === "mcpEndpoint" ? (
                    <>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpIngress"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpIngress")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpFinalize"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpFinalize")}
                      </DropdownMenuItem>
                    </>
                  ) : (
                    <>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpPrepareAttempt"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpPrepareAttempt")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpBilling"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpBilling")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpHealthCheck"); }}>
                        {t("mcpGateway.scriptsPane.tplOnMcpHealthCheck")}
                      </DropdownMenuItem>
                    </>
                  )}
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpResponse"); }}>
                    {t("mcpGateway.scriptsPane.tplOnMcpResponse")}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpStreamEvent"); }}>
                    {t("mcpGateway.scriptsPane.tplOnMcpStreamEvent")}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpUpstreamError"); }}>
                    {t("mcpGateway.scriptsPane.tplOnMcpUpstreamError")}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => { onAddScript("onInspector"); }}>
                    {t("scriptInspector.tplOnInspector")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={() => { onAddScript("blank"); }}>
                    {t("mcpGateway.scriptsPane.tplBlank")}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>

            <Button
              type="button"
              variant="outline"
              size="icon"
              className="size-7 border-border/70 bg-background/70"
              title={t("mcpGateway.scriptsPane.uploadTitle")}
              aria-label={t("mcpGateway.scriptsPane.uploadLocal")}
              onClick={() => {
                fileInputRef.current?.click();
              }}
            >
              <Upload className="size-3.5" />
            </Button>
          </div>
        </div>

        <div className="max-h-44 flex-1 space-y-1 overflow-y-auto p-2 lg:max-h-none">
          {scripts.length === 0 ? (
            <div className="flex h-full min-h-[120px] flex-col items-center justify-center gap-1.5 px-3 py-6 text-center">
              <p className="text-xs font-medium text-muted-foreground">{t("mcpGateway.scriptsPane.noScripts")}</p>
              <p className="text-[11px] text-muted-foreground/80">
                {t("mcpGateway.scriptsPane.noScriptsHint")}
              </p>
            </div>
          ) : (
            scripts.map((unit, idx) => {
              const isActive = idx === activeIdx;
              const parts = splitScriptSlug(unit.slug);
              return (
                <div
                  key={unit.clientKey}
                  draggable
                  onDragStart={() => { setDragIdx(idx); }}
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
                  onClick={() => { onSelectScript(idx); }}
                  role="button"
                  tabIndex={0}
                  className={cn(
                    "group relative flex cursor-pointer items-center gap-2.5 rounded-lg border px-2.5 py-2 transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    isActive
                      ? "border-primary/40 bg-background text-foreground shadow-xs"
                      : "border-transparent text-foreground/85 hover:bg-background/60",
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

                  <div className="relative size-8 shrink-0">
                    <div className="transition-opacity group-hover:opacity-0">
                      <ScriptSemanticIcon code={unit.code} enabled={unit.enabled} />
                    </div>
                    <div className="absolute inset-0 flex cursor-grab items-center justify-center rounded-lg border border-border/60 bg-background/90 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100">
                      <GripVertical className="size-3.5" />
                    </div>
                  </div>

                  <div className="min-w-0 flex-1">
                    <div className="truncate text-xs font-medium leading-snug">
                      {unit.name.trim() || unit.slug.trim() || t("mcpGateway.scriptsPane.unnamedScript", { index: idx + 1 })}
                    </div>
                    <div className="mono truncate text-[11px] text-muted-foreground">
                      {parts.base ? `${parts.base}${parts.ext}` : `unnamed${parts.ext}`}
                    </div>
                  </div>

                  <div
                    className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
                    onClick={(e) => { e.stopPropagation(); }}
                  >
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-6 text-muted-foreground hover:text-foreground"
                      title={t("mcpGateway.scriptsPane.downloadTitle")}
                      onClick={() => { downloadScriptFile(unit); }}
                    >
                      <Download className="size-3" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-6 text-muted-foreground hover:text-destructive"
                      title={t("mcpGateway.scriptsPane.deleteTitle")}
                      onClick={() => { onRemoveScript(idx); }}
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

      <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
        {!activeScript ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-4 p-8 text-center">
            <div className="flex size-12 items-center justify-center rounded-2xl border border-border/80 bg-muted/30">
              <Code2 className="size-6 text-muted-foreground" />
            </div>
            <div className="space-y-1">
              <h3 className="text-sm font-semibold">{t("mcpGateway.scriptsPane.emptyHeading")}</h3>
              <p className="max-w-sm text-xs text-muted-foreground">
                {t("mcpGateway.scriptsPane.emptyDesc")}
              </p>
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2">
              <Button
                type="button"
                size="sm"
                className="gap-1.5"
                onClick={() => { onAddScript("default"); }}
              >
                <Plus className="size-3.5" />
                <span>{t("mcpGateway.scriptsPane.newScript")}</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="gap-1.5"
                onClick={() => fileInputRef.current?.click()}
              >
                <Upload className="size-3.5" />
                <span>{t("mcpGateway.scriptsPane.uploadLocal")}</span>
              </Button>
            </div>
          </div>
        ) : (
          <>
            <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/70 bg-muted/15 px-4 py-2.5">
              <div className="flex min-w-0 flex-1 items-center gap-2.5">
                <Input
                  className="h-8 min-w-[120px] max-w-[210px] flex-1 bg-background/85 text-xs font-medium"
                  aria-label={t("mcpGateway.scriptsPane.scriptNameLabel")}
                  placeholder={t("mcpGateway.scriptsPane.scriptNameLabel")}
                  value={activeScript.name}
                  onChange={(e) => { onUpdateScript(activeIdx, { name: e.target.value }); }}
                />
                <div className="flex h-8 min-w-[160px] max-w-[250px] flex-1 items-center gap-1.5 rounded-md border border-input bg-background/85 px-2 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20">
                  <ScriptLangIcon ext={activeSlugParts.ext} size={16} />
                  <input
                    type="text"
                    className="mono min-w-0 flex-1 bg-transparent text-xs text-foreground placeholder:text-muted-foreground focus:outline-none"
                    aria-label={t("mcpGateway.scriptsPane.scriptSlugLabel")}
                    placeholder="script-slug"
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
                    title={t("mcpGateway.scriptsPane.toggleExtTitle")}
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
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <label className="flex h-8 cursor-pointer items-center gap-2 rounded-md border border-border/70 bg-background/70 px-2.5 text-xs select-none">
                  <Switch
                    size="sm"
                    checked={activeScript.enabled}
                    onCheckedChange={(checked) => { onUpdateScript(activeIdx, { enabled: checked }); }}
                  />
                  <span className="text-muted-foreground">
                    {activeScript.enabled ? t("common.enabled") : t("common.disabled")}
                  </span>
                </label>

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

                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  className="h-8 gap-1.5 px-3"
                  disabled={validating}
                  onClick={onValidate}
                >
                  <Play className="size-3" />
                  <span>{validating ? t("mcpGateway.scriptsPane.validatingBtn") : t("mcpGateway.scriptsPane.validateBtn")}</span>
                </Button>
              </div>
            </div>

            <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-hidden p-3">
              <Suspense
                fallback={
                  <PlainCode
                    label={activeScript.name || activeScript.slug}
                    value={activeScript.code}
                    onChange={(code) => { onUpdateScript(activeIdx, { code }); }}
                  />
                }
              >
                <CodeEditor
                  key={`monaco-workspace-${kind}`}
                  modelKey={activeScript.clientKey}
                  label={activeScript.name || activeScript.slug || `script-${activeIdx + 1}`}
                  language={activeSlugParts.ext === ".js" ? "javascript" : "typescript"}
                  value={activeScript.code}
                  onChange={(code) => { onUpdateScript(activeIdx, { code }); }}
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
                      ? kind === "mcpRoute"
                        ? t("mcpGateway.scriptsPane.validationPassedRoute", {
                            hooks: validation.hooks?.join(", ") || "—",
                            tags: validation.tags?.join(", ") || "—",
                            bindings: validation.bindings?.length ?? 0,
                          })
                        : t("mcpGateway.scriptsPane.validationPassed", {
                            hooks: validation.hooks?.join(", ") || "—",
                            tags: validation.tags?.join(", ") || "—",
                          })
                      : t("mcpGateway.scriptsPane.validationFailed", {
                          message: validation.message ?? t("mcpGateway.scriptsPane.unknownError"),
                        })}
                  </AlertDescription>
                  <button
                    type="button"
                    aria-label={t("mcpGateway.scriptsPane.dismissValidation")}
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

      {previewOpen && activeScript ? (
        <ScriptInspectorPreviewDrawer
          scope={kind}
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

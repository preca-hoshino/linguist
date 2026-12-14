import { lazy, Suspense, useRef, useState } from "react";
import {
  ChevronDown,
  Code2,
  Download,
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

export type McpScriptKind = "mcpServer" | "mcpEndpoint";

export type McpHookTemplateId =
  | "default"
  | "onMcpIngress"
  | "onMcpPrepareAttempt"
  | "onMcpResponse"
  | "onMcpStreamEvent"
  | "onMcpUpstreamError"
  | "onMcpBilling"
  | "onMcpFinalize"
  | "onMcpHealthCheck"
  | "blank";

export function createMcpScriptTemplate(
  kind: McpScriptKind,
  template: McpHookTemplateId = "default",
): string {
  const hook =
    template === "default"
      ? kind === "mcpEndpoint"
        ? "onMcpIngress"
        : "onMcpPrepareAttempt"
      : template;
  switch (hook) {
    case "onMcpIngress":
      return `export const tags = [];\n\nexport async function onMcpIngress(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpPrepareAttempt":
      return `export const tags = [];\n\nexport async function onMcpPrepareAttempt(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpResponse":
      return `export function onMcpResponse(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpStreamEvent":
      return `export function onMcpStreamEvent(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpUpstreamError":
      return `export async function onMcpUpstreamError(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpBilling":
      return `export async function onMcpBilling(ctx) {\n  return {\n    status: "unpriced",\n  };\n}\n`;
    case "onMcpFinalize":
      return `export async function onMcpFinalize(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onMcpHealthCheck":
      return `export async function onMcpHealthCheck(ctx) {\n  return { action: "continue" };\n}\n`;
    case "blank":
      return `export const tags = [];\nexport const meta = {};\n`;
    default:
      return `export async function ${String(hook)}(ctx) {\n  return { action: "continue" };\n}\n`;
  }
}

function detectMcpPrimaryHook(code: string): string | null {
  const hooks = [
    "onMcpHealthCheck",
    "onMcpBilling",
    "onMcpIngress",
    "onMcpPrepareAttempt",
    "onMcpStreamEvent",
    "onMcpResponse",
    "onMcpUpstreamError",
    "onMcpFinalize",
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
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const [dropIdx, setDropIdx] = useState<number | null>(null);
  const [fileDragOver, setFileDragOver] = useState(false);

  const activeScript = scripts[activeIdx] ?? null;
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
            <span className="text-xs font-medium text-foreground">松开导入脚本文件</span>
            <span className="text-[11px] text-muted-foreground">.ts / .js</span>
          </div>
        ) : null}

        <div className="flex items-center justify-between gap-2 border-b border-border/70 px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <span className="text-xs font-semibold tracking-wide text-foreground">脚本链</span>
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
                title="新建脚本"
                aria-label="新建脚本"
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
                    title="选择 MCP 脚本模板"
                    aria-label="选择 MCP 脚本模板"
                  >
                    <ChevronDown className="size-3" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-52 text-xs">
                  <DropdownMenuItem onClick={() => { onAddScript("default"); }}>
                    默认 MCP 钩子模板
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  {kind === "mcpEndpoint" ? (
                    <>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpIngress"); }}>
                        onMcpIngress (入口拦截)
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpFinalize"); }}>
                        onMcpFinalize (审计收尾)
                      </DropdownMenuItem>
                    </>
                  ) : (
                    <>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpPrepareAttempt"); }}>
                        onMcpPrepareAttempt (调用准备)
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpBilling"); }}>
                        onMcpBilling (工具计费)
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => { onAddScript("onMcpHealthCheck"); }}>
                        onMcpHealthCheck (健康探测)
                      </DropdownMenuItem>
                    </>
                  )}
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpResponse"); }}>
                    onMcpResponse (响应改写)
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpStreamEvent"); }}>
                    onMcpStreamEvent (流式事件)
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => { onAddScript("onMcpUpstreamError"); }}>
                    onMcpUpstreamError (异常兜底)
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={() => { onAddScript("blank"); }}>
                    空白脚本
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>

            <Button
              type="button"
              variant="outline"
              size="icon"
              className="size-7 border-border/70 bg-background/70"
              title="上传脚本 (.ts / .js)"
              aria-label="上传脚本"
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
              <p className="text-xs font-medium text-muted-foreground">暂无脚本</p>
              <p className="text-[11px] text-muted-foreground/80">
                点击「+」新建或直接拖入 .ts / .js 文件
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
                      {unit.name.trim() || unit.slug.trim() || `脚本 ${idx + 1}`}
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
                      title="下载此脚本"
                      onClick={() => { downloadScriptFile(unit); }}
                    >
                      <Download className="size-3" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-6 text-muted-foreground hover:text-destructive"
                      title="删除此脚本"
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
              <h3 className="text-sm font-semibold">当前暂无 MCP 生命周期脚本</h3>
              <p className="max-w-sm text-xs text-muted-foreground">
                你可以创建 TypeScript 脚本挂载 <code className="mono">onMcp*</code> 钩子，或拖入本地{" "}
                <code className="mono">.ts</code> / <code className="mono">.js</code> 文件。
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
                <span>新建脚本</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="gap-1.5"
                onClick={() => fileInputRef.current?.click()}
              >
                <Upload className="size-3.5" />
                <span>上传本地脚本</span>
              </Button>
            </div>
          </div>
        ) : (
          <>
            <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/70 bg-muted/15 px-4 py-2.5">
              <div className="flex min-w-0 flex-1 items-center gap-2.5">
                <Input
                  className="h-8 min-w-[120px] max-w-[210px] flex-1 bg-background/85 text-xs font-medium"
                  aria-label="脚本名称"
                  placeholder="脚本名称"
                  value={activeScript.name}
                  onChange={(e) => { onUpdateScript(activeIdx, { name: e.target.value }); }}
                />
                <div className="flex h-8 min-w-[160px] max-w-[250px] flex-1 items-center gap-1.5 rounded-md border border-input bg-background/85 px-2 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20">
                  <ScriptLangIcon ext={activeSlugParts.ext} size={16} />
                  <input
                    type="text"
                    className="mono min-w-0 flex-1 bg-transparent text-xs text-foreground placeholder:text-muted-foreground focus:outline-none"
                    aria-label="脚本名 (Slug)"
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
                    title="点击切换 .ts / .js"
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
                    {activeScript.enabled ? "已启用" : "已停用"}
                  </span>
                </label>

                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  className="h-8 gap-1.5 px-3"
                  disabled={validating}
                  onClick={onValidate}
                >
                  <Play className="size-3" />
                  <span>{validating ? "校验中…" : "编译校验"}</span>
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
                      ? `编译通过 · hooks: ${validation.hooks?.join(", ") || "—"} · tags: ${validation.tags?.join(", ") || "—"}`
                      : `编译失败: ${validation.message ?? "未知错误"}`}
                  </AlertDescription>
                  <button
                    type="button"
                    aria-label="关闭校验结果"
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

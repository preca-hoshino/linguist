import { useCallback, useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import {
  ArrowRight,
  Check,
  Code2,
  Copy,
  GitCompareArrows,
  HeartPulse,
  Lock,
  Pencil,
  Play,
  Plug,
  Plus,
  RefreshCw,
  Settings2,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { cn, formatShortDateTime } from "@/lib/utils";
import { prefetchCatalogIcons, validateScripts } from "@/features/catalog/api";
import { IconPickerPopover } from "@/features/catalog/components/icon-picker-popover";
import { generateProjectKey } from "@/features/catalog/project-key";
import {
  createClientKey,
  toScriptDrafts,
  uniqueScriptSlug,
} from "@/features/catalog/script-io";
import type {
  ScriptDraftItem,
  ScriptItem,
  ValidateScriptsResult,
} from "@/features/catalog/types";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  createMcpScriptTemplate,
  McpScriptsPane,
  readMcpUploadedScripts,
  type McpHookTemplateId,
} from "./mcp-scripts-pane";

export type McpEditorTab = "properties" | "scripts";

export interface McpServerListItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  isSystem: boolean;
  transportType: "streamable_http" | "sse" | "stdio" | "builtin";
  transportConfig: Record<string, unknown>;
  healthEnabled: boolean;
  healthMode: string;
  hasCredentials: boolean;
  toolCount: number;
  scriptCount: number;
  lastError: string | null;
}

export interface McpEndpointListItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  allowQueryToken: boolean;
  bindingCount: number;
  scriptCount: number;
}

export interface McpBindingRow {
  mcpServerId: string;
  fallbackServerId?: string | null;
  enabled: boolean;
  namespacePrefix: string;
  readOnlyOnly: boolean;
}

interface DiscoveredToolItem {
  name?: string;
  description?: string;
}

function toPayloadScripts(scripts: readonly ScriptDraftItem[]): ScriptItem[] {
  return scripts.map((s) => ({
    id: s.id,
    slug: s.slug,
    name: s.name,
    enabled: s.enabled,
    code: s.code,
  }));
}

function IdentityCapsule({
  icon,
  name,
  slug,
  namePlaceholder,
  slugPlaceholder,
  slugDisabled,
  onChangeIcon,
  onChangeName,
  onChangeSlug,
}: {
  icon: string;
  name: string;
  slug: string;
  namePlaceholder: string;
  slugPlaceholder: string;
  slugDisabled?: boolean;
  onChangeIcon: (icon: string) => void;
  onChangeName: (name: string) => void;
  onChangeSlug: (slug: string) => void;
}) {
  const effectiveIcon = icon.trim() || "mcp";
  return (
    <section
      aria-label="基础标识信息"
      className="rounded-xl border border-border/80 bg-card/60 p-3.5 shadow-xs"
    >
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-[auto_1fr_1fr] sm:items-stretch">
        <div className="flex items-center gap-3 sm:block">
          <IconPickerPopover
            value={icon}
            previewSlug={effectiveIcon}
            onSelect={onChangeIcon}
          >
            <button
              type="button"
              title={icon.trim() ? `图标: ${icon.trim()}（点击更换）` : "点击选择图标"}
              className="group relative flex size-[54px] shrink-0 items-center justify-center rounded-xl border border-border/80 bg-background/90 transition-colors hover:border-primary/60 hover:bg-accent/40 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
            >
              <LobeIcon slug={effectiveIcon} label={name || slug || "M"} size={28} />
              <span className="absolute end-1 bottom-1 flex size-4 items-center justify-center rounded-md bg-background/90 text-muted-foreground opacity-0 ring-1 ring-border/70 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100">
                <Pencil className="size-2.5" />
              </span>
            </button>
          </IconPickerPopover>
          <div className="text-xs text-muted-foreground sm:hidden">
            <div className="font-medium text-foreground">图标</div>
            <div className="mono text-[11px]">{effectiveIcon}</div>
          </div>
        </div>

        <div className="flex flex-col justify-center rounded-xl border border-border/80 bg-background/85 px-3 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20">
          <Label htmlFor="mcp-prop-name" className="text-[11px] font-medium text-muted-foreground">
            名称
          </Label>
          <input
            id="mcp-prop-name"
            type="text"
            value={name}
            placeholder={namePlaceholder}
            onChange={(e) => { onChangeName(e.target.value); }}
            className="mt-0.5 w-full bg-transparent text-sm font-medium text-foreground placeholder:text-muted-foreground/60 focus:outline-none"
          />
        </div>

        <div className="flex flex-col justify-center rounded-xl border border-border/80 bg-background/85 px-3 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20">
          <Label htmlFor="mcp-prop-slug" className="text-[11px] font-medium text-muted-foreground">
            代号
          </Label>
          <input
            id="mcp-prop-slug"
            type="text"
            value={slug}
            disabled={slugDisabled}
            placeholder={slugPlaceholder}
            onChange={(e) => { onChangeSlug(e.target.value); }}
            className="mono mt-0.5 w-full bg-transparent text-sm text-foreground placeholder:text-muted-foreground/60 focus:outline-none disabled:cursor-not-allowed disabled:opacity-60"
          />
        </div>
      </div>
    </section>
  );
}

export function McpServerEditorDialog({
  mode,
  serverId,
  initialTab = "properties",
  onSaved,
  onClose,
}: {
  mode: "create" | "edit";
  serverId?: string;
  initialTab?: McpEditorTab;
  onSaved: () => void;
  onClose: () => void;
}) {
  const { csrfToken } = useAuth();
  const [loading, setLoading] = useState(mode === "edit");
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [validating, setValidating] = useState(false);
  const [activeTab, setActiveTab] = useState<McpEditorTab>(
    mode === "create" ? "properties" : initialTab,
  );
  const [activeScriptIdx, setActiveScriptIdx] = useState(0);
  const [validation, setValidation] = useState<ValidateScriptsResult | null>(null);
  const [errorMsg, setErrorMsg] = useState("");
  const [deleteConfirmOpen, setDeleteConfirmOpen] = useState(false);
  const [discardConfirmOpen, setDiscardConfirmOpen] = useState(false);

  const [isSystem, setIsSystem] = useState(false);
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [icon, setIcon] = useState("mcp");
  const [enabled, setEnabled] = useState(true);
  const [transportType, setTransportType] =
    useState<McpServerListItem["transportType"]>("streamable_http");
  const [url, setUrl] = useState("https://");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [bearerToken, setBearerToken] = useState("");
  const [hasCredentials, setHasCredentials] = useState(false);
  const [healthEnabled, setHealthEnabled] = useState(true);
  const [healthMode, setHealthMode] = useState("ping");
  const [protocolVersion, setProtocolVersion] = useState<string | null>(null);
  const [syncedAt, setSyncedAt] = useState<string | null>(null);
  const [lastError, setLastError] = useState<string | null>(null);
  const [tools, setTools] = useState<DiscoveredToolItem[]>([]);
  const [derivedHooks, setDerivedHooks] = useState<string[]>([]);
  const [derivedTags, setDerivedTags] = useState<string[]>([]);
  const [scripts, setScripts] = useState<ScriptDraftItem[]>([]);
  const [initialSnapshot, setInitialSnapshot] = useState("");

  useEffect(() => {
    prefetchCatalogIcons();
  }, []);

  const currentSnapshot = useMemo(
    () =>
      JSON.stringify({
        name,
        slug,
        icon,
        enabled,
        transportType,
        url,
        command,
        argsText,
        bearerToken,
        healthEnabled,
        healthMode,
        scripts: toPayloadScripts(scripts),
      }),
    [
      name,
      slug,
      icon,
      enabled,
      transportType,
      url,
      command,
      argsText,
      bearerToken,
      healthEnabled,
      healthMode,
      scripts,
    ],
  );

  useEffect(() => {
    if (mode === "create") {
      setInitialSnapshot(currentSnapshot);
      return;
    }
    if (!serverId) return;
    const c = new AbortController();
    setLoading(true);
    fetch(`/api/v1/mcp/servers/detail?id=${encodeURIComponent(serverId)}`, {
      credentials: "same-origin",
      signal: c.signal,
    })
      .then((r) => (r.ok ? r.json() : null))
      .then(
        (
          d: {
            item: McpServerListItem & {
              derivedHooks: string[];
              derivedTags: string[];
              tools: DiscoveredToolItem[];
              protocolVersion: string | null;
              syncedAt: string | null;
              scripts: ScriptItem[];
            };
          } | null,
        ) => {
          if (!d?.item) return;
          const it = d.item;
          const cfg = it.transportConfig;
          const rawUrl = cfg.url ?? cfg.sseUrl;
          const u = typeof rawUrl === "string" ? rawUrl : "";
          const cmd = typeof cfg.command === "string" ? cfg.command : "";
          const args = Array.isArray(cfg.args)
            ? cfg.args.filter((v): v is string | number | boolean => typeof v !== "object").map(String).join(" ")
            : "";
          const drafted = toScriptDrafts(it.scripts);
          setIsSystem(it.isSystem);
          setName(it.name);
          setSlug(it.slug);
          setIcon(it.icon || "mcp");
          setEnabled(it.enabled);
          setTransportType(it.transportType);
          setUrl(u);
          setCommand(cmd);
          setArgsText(args);
          setBearerToken("");
          setHasCredentials(it.hasCredentials);
          setHealthEnabled(it.healthEnabled);
          setHealthMode(it.healthMode || "ping");
          setProtocolVersion(it.protocolVersion);
          setSyncedAt(it.syncedAt);
          setLastError(it.lastError);
          setTools(Array.isArray(it.tools) ? it.tools : []);
          setDerivedHooks(it.derivedHooks);
          setDerivedTags(it.derivedTags);
          setScripts(drafted);
          setInitialSnapshot(
            JSON.stringify({
              name: it.name,
              slug: it.slug,
              icon: it.icon || "mcp",
              enabled: it.enabled,
              transportType: it.transportType,
              url: u,
              command: cmd,
              argsText: args,
              bearerToken: "",
              healthEnabled: it.healthEnabled,
              healthMode: it.healthMode || "ping",
              scripts: toPayloadScripts(drafted),
            }),
          );
        },
      )
      .catch(() => {})
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => { c.abort(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, serverId]);

  const isDirty = Boolean(initialSnapshot) && currentSnapshot !== initialSnapshot;

  const requestClose = useCallback(() => {
    if (isDirty) setDiscardConfirmOpen(true);
    else onClose();
  }, [isDirty, onClose]);

  const handleSave = async () => {
    if (!name.trim() || !slug.trim()) {
      setErrorMsg("请填写名称与代号");
      return;
    }
    setSaving(true);
    setErrorMsg("");
    try {
      const transportConfig =
        transportType === "streamable_http"
          ? { url, protocolMode: "auto", protocolVersion: "2025-11-25", timeoutMs: 15000 }
          : transportType === "sse"
            ? { sseUrl: url, connectTimeoutMs: 5000, requestTimeoutMs: 20000 }
            : transportType === "stdio"
              ? { command, args: argsText.split(/\s+/).filter(Boolean), poolMode: "shared" }
              : { builtinKind: "linguist_admin" };

      const body: Record<string, unknown> = {
        ...(mode === "edit" && serverId ? { id: serverId } : {}),
        slug: slug.trim(),
        name: name.trim(),
        icon: icon.trim() || "mcp",
        enabled,
        transportType,
        transportConfig,
        healthEnabled,
        healthMode,
        scripts: toPayloadScripts(scripts),
      };
      if (bearerToken.trim()) {
        body.credentials = { authType: "bearer", token: bearerToken.trim() };
      }

      const res = await fetch("/api/v1/mcp/servers", {
        method: mode === "edit" ? "PUT" : "POST",
        credentials: "same-origin",
        headers: {
          "content-type": "application/json",
          "x-csrf-token": csrfToken,
        },
        body: JSON.stringify(body),
      });
      if (!res.ok) {
        const text = await res.text();
        setErrorMsg(text || "保存 MCP 服务失败");
        return;
      }
      toast.success(mode === "edit" ? "已保存 MCP 服务配置" : "已创建 MCP 服务");
      onSaved();
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const handleTest = async () => {
    if (!serverId) return;
    setTesting(true);
    try {
      const res = await fetch(`/api/v1/mcp/servers/${encodeURIComponent(serverId)}/test`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "x-csrf-token": csrfToken },
      });
      const d = (await res.json()) as {
        ok: boolean;
        protocolVersion?: string;
        toolCount?: number;
        tools?: DiscoveredToolItem[];
        error?: string;
      };
      if (res.ok && d.ok) {
        toast.success(`连接成功，已同步 ${d.toolCount ?? 0} 个工具`);
        if (d.protocolVersion) setProtocolVersion(d.protocolVersion);
        if (Array.isArray(d.tools)) setTools(d.tools);
        setLastError(null);
        setSyncedAt(new Date().toISOString());
        onSaved();
      } else {
        setLastError(d.error ?? "连接测试失败");
        toast.error(d.error ?? "连接测试失败");
      }
    } finally {
      setTesting(false);
    }
  };

  const handleDelete = async () => {
    if (!serverId || isSystem) return;
    setSaving(true);
    try {
      const res = await fetch(`/api/v1/mcp/servers?id=${encodeURIComponent(serverId)}`, {
        method: "DELETE",
        credentials: "same-origin",
        headers: { "x-csrf-token": csrfToken },
      });
      if (!res.ok) {
        toast.error("删除 MCP 服务失败");
        return;
      }
      toast.success(`已删除 MCP 服务 ${name}`);
      onSaved();
      onClose();
    } finally {
      setSaving(false);
      setDeleteConfirmOpen(false);
    }
  };

  const handleValidate = async () => {
    setValidating(true);
    try {
      const res = await validateScripts(
        toPayloadScripts(scripts),
        "mcpServer" as never,
        csrfToken,
      );
      setValidation(res);
    } catch (err) {
      setValidation({
        ok: false,
        message: err instanceof Error ? err.message : "校验失败",
      });
    } finally {
      setValidating(false);
    }
  };

  const addScript = (template: McpHookTemplateId = "default") => {
    const used = new Set(scripts.map((s) => s.slug));
    const slugVal = uniqueScriptSlug("mcp-hook.ts", used);
    setScripts((prev) => [
      ...prev,
      {
        id: "",
        slug: slugVal,
        name: template === "default" ? "MCP 服务钩子" : template,
        enabled: true,
        code: createMcpScriptTemplate("mcpServer", template),
        clientKey: createClientKey(),
      },
    ]);
    setActiveScriptIdx(scripts.length);
  };

  return (
    <>
      <Dialog open onOpenChange={(nextOpen) => { if (!nextOpen) requestClose(); }}>
        <DialogContent
          showCloseButton={false}
          className={cn(
            "flex w-[94vw] max-w-[94vw] flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-background/98 p-0 shadow-2xl",
            mode === "create"
              ? "max-h-[86vh] sm:max-w-3xl"
              : "h-[86vh] max-h-[820px] sm:max-w-[92vw] lg:max-w-5xl",
          )}
          onEscapeKeyDown={(e) => {
            if (
              document.activeElement?.closest(".monaco-editor") ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onPointerDownOutside={(e) => {
            const target = e.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
              e.preventDefault();
              if (!saving && !loading) void handleSave();
            }
          }}
        >
          <DialogHeader className="flex-row flex-wrap items-center justify-between gap-3 border-b border-border/75 px-5 py-4 text-start">
            <div className="flex min-w-0 flex-1 items-center gap-3">
              <div className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-border/80 bg-muted/30">
                <Plug className="size-5 text-primary" />
              </div>
              <div className="min-w-0 flex-1 space-y-0.5">
                <DialogTitle className="truncate text-base font-semibold tracking-tight">
                  {mode === "create" ? "新建 MCP 服务" : `编辑 MCP 服务`}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  上游 MCP 传输协议、凭据、工具发现与生命周期脚本
                </p>
              </div>
              <DialogDescription className="sr-only">
                编辑 MCP 服务属性配置与生命周期脚本
              </DialogDescription>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  未保存修改
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  <div
                    role="tablist"
                    aria-label="编辑模式切换"
                    className="inline-flex h-9 items-center rounded-lg border border-border/80 bg-muted/40 p-0.5"
                  >
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "properties"}
                      onClick={() => { setActiveTab("properties"); }}
                      className={cn(
                        "inline-flex h-7.5 items-center rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "properties"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      属性
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "scripts"}
                      onClick={() => { setActiveTab("scripts"); }}
                      className={cn(
                        "inline-flex h-7.5 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "scripts"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      <span>脚本</span>
                      <Badge
                        variant={activeTab === "scripts" ? "secondary" : "outline"}
                        className="mono h-4 px-1.5 text-[10px] font-normal"
                      >
                        {scripts.length}
                      </Badge>
                    </button>
                  </div>

                  <label className="flex h-9 cursor-pointer items-center gap-2 rounded-lg border border-border/80 bg-muted/25 px-3 text-xs select-none">
                    <span
                      className={cn(
                        "size-1.5 rounded-full",
                        enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
                      )}
                    />
                    <span className="hidden font-medium text-foreground/90 sm:inline">
                      {enabled ? "已启用" : "已停用"}
                    </span>
                    <Switch
                      size="sm"
                      checked={enabled}
                      onCheckedChange={setEnabled}
                    />
                  </label>
                </>
              ) : null}

              <button
                type="button"
                aria-label="关闭弹窗"
                onClick={requestClose}
                className="flex size-9 items-center justify-center rounded-lg border border-border/80 bg-muted/20 text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
              >
                <X className="size-4" />
              </button>
            </div>
          </DialogHeader>

          {loading ? (
            <div className="flex-1 space-y-4 p-6">
              <Skeleton className="mx-auto h-20 max-w-3xl rounded-xl" />
              <Skeleton className="mx-auto h-44 max-w-3xl rounded-xl" />
            </div>
          ) : mode === "create" || activeTab === "properties" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              <div className="mx-auto w-full max-w-3xl space-y-4">
                <IdentityCapsule
                  icon={icon}
                  name={name}
                  slug={slug}
                  namePlaceholder="例如 GitHub MCP"
                  slugPlaceholder="例如 github-mcp"
                  slugDisabled={isSystem}
                  onChangeIcon={setIcon}
                  onChangeName={setName}
                  onChangeSlug={setSlug}
                />

                {isSystem ? (
                  <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-emerald-500/35 bg-emerald-500/5 p-4">
                    <div className="space-y-1">
                      <div className="flex items-center gap-2 text-xs font-medium text-emerald-600 dark:text-emerald-400">
                        <Lock className="size-3.5" />
                        <span>内置 Linguist 管理端 MCP（受系统保护）</span>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        内部工具与沙箱只读策略请在「设置 → 内置管理端 MCP」中配置，此处可统一挂载转发入口或编排脚本。
                      </p>
                    </div>
                    <Button variant="outline" size="sm" asChild>
                      <Link to="/settings/mcp">
                        <Settings2 className="size-3.5" />
                        引擎与沙箱设置
                      </Link>
                    </Button>
                  </section>
                ) : (
                  <section className="space-y-3.5 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="space-y-1.5">
                      <Label className="text-xs font-medium text-muted-foreground">
                        上游传输协议（MCP 规范）
                      </Label>
                      <Select
                        value={transportType}
                        onValueChange={(v) => { setTransportType(v as "streamable_http" | "sse" | "stdio"); }
                        }
                      >
                        <SelectTrigger className="h-9 bg-background/85 text-xs">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="streamable_http">
                            Streamable HTTP（2025/2026 标准）
                          </SelectItem>
                          <SelectItem value="sse">
                            Legacy HTTP + SSE（2024-11-05 兼容）
                          </SelectItem>
                          <SelectItem value="stdio">Stdio（本地受控子进程）</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>

                    {transportType === "stdio" ? (
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="space-y-1.5">
                          <Label className="text-xs font-medium text-muted-foreground">
                            可执行命令
                          </Label>
                          <Input
                            className="mono h-9 bg-background/85 text-xs"
                            value={command}
                            onChange={(e) => { setCommand(e.target.value); }}
                            placeholder="npx"
                          />
                        </div>
                        <div className="space-y-1.5">
                          <Label className="text-xs font-medium text-muted-foreground">
                            启动参数（空格分隔）
                          </Label>
                          <Input
                            className="mono h-9 bg-background/85 text-xs"
                            value={argsText}
                            onChange={(e) => { setArgsText(e.target.value); }}
                            placeholder="-y @modelcontextprotocol/server-postgres"
                          />
                        </div>
                      </div>
                    ) : (
                      <>
                        <div className="space-y-1.5">
                          <Label className="text-xs font-medium text-muted-foreground">
                            {transportType === "sse" ? "SSE Endpoint URL" : "Streamable HTTP URL"}
                          </Label>
                          <Input
                            className="mono h-9 bg-background/85 text-xs"
                            value={url}
                            onChange={(e) => { setUrl(e.target.value); }}
                            placeholder="https://api.githubcopilot.com/mcp/"
                          />
                        </div>

                        <div className="space-y-1.5">
                          <div className="flex items-center justify-between">
                            <Label className="text-xs font-medium text-muted-foreground">
                              上游 Bearer Token
                            </Label>
                            {hasCredentials ? (
                              <span className="text-[11px] text-emerald-600 dark:text-emerald-400">
                                已加密保存（留空保持不变）
                              </span>
                            ) : null}
                          </div>
                          <Input
                            type="password"
                            className="mono h-9 bg-background/85 text-xs"
                            value={bearerToken}
                            onChange={(e) => { setBearerToken(e.target.value); }}
                            placeholder={hasCredentials ? "••••••••（如需更换请重新输入）" : "可选：输入上游鉴权 Token"}
                          />
                        </div>
                      </>
                    )}
                  </section>
                )}

                {mode === "edit" ? (
                  <section className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <Wrench className="size-4 text-muted-foreground" />
                        <span className="text-xs font-medium text-muted-foreground">
                          已发现工具与能力快照
                        </span>
                        <Badge variant="secondary" className="mono text-[11px]">
                          {tools.length}
                        </Badge>
                        {protocolVersion ? (
                          <Badge variant="outline" className="mono text-[10px]">
                            {protocolVersion}
                          </Badge>
                        ) : null}
                      </div>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-8 gap-1.5 text-xs"
                        disabled={testing}
                        onClick={() => void handleTest()}
                      >
                        <Play className="size-3" />
                        <span>{testing ? "探测中…" : "测试连接 & 同步工具"}</span>
                      </Button>
                    </div>

                    {lastError ? (
                      <div className="mono rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-xs text-destructive">
                        最近探测异常: {lastError}
                      </div>
                    ) : null}

                    {tools.length > 0 ? (
                      <div className="flex flex-wrap gap-1.5">
                        {tools.slice(0, 24).map((tool, i) => (
                          <Badge
                            key={`${tool.name ?? "tool"}-${i}`}
                            variant="outline"
                            className="mono bg-background/70 text-[11px] font-normal"
                            title={tool.description}
                          >
                            {tool.name || `tool_${i + 1}`}
                          </Badge>
                        ))}
                      </div>
                    ) : (
                      <p className="text-xs text-muted-foreground">
                        尚未缓存工具列表，可点击右上角探测同步。
                      </p>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-3">
                      <div className="flex items-center gap-2 text-xs text-muted-foreground">
                        <HeartPulse className="size-4" />
                        <span>主动健康探测（{healthMode}）</span>
                        {syncedAt ? (
                          <span className="mono text-[11px]">
                            · 同步于 {formatShortDateTime(syncedAt)}
                          </span>
                        ) : null}
                      </div>
                      <Switch checked={healthEnabled} onCheckedChange={setHealthEnabled} />
                    </div>
                  </section>
                ) : null}

                {mode === "edit" ? (
                  <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="min-w-0 flex-1 space-y-1.5">
                      <div className="flex items-center gap-2">
                        <Code2 className="size-4 text-muted-foreground" />
                        <span className="text-xs font-medium text-muted-foreground">脚本链</span>
                        <Badge variant="secondary" className="mono text-[11px]">
                          {scripts.length}
                        </Badge>
                      </div>
                      {derivedHooks.length > 0 || derivedTags.length > 0 ? (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          {derivedHooks.map((h) => (
                            <Badge key={h} variant="outline" className="mono text-[10px] font-normal">
                              {h}
                            </Badge>
                          ))}
                          {derivedTags.map((tag) => (
                            <Badge key={tag} variant="secondary" className="mono text-[10px] font-normal">
                              {tag}
                            </Badge>
                          ))}
                        </div>
                      ) : (
                        <p className="text-xs text-muted-foreground">暂无脚本</p>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="gap-1.5"
                      onClick={() => { setActiveTab("scripts"); }}
                    >
                      <span>编辑脚本</span>
                      <ArrowRight className="size-3.5" />
                    </Button>
                  </section>
                ) : null}
              </div>
            </div>
          ) : (
            <McpScriptsPane
              kind="mcpServer"
              scripts={scripts}
              activeIdx={activeScriptIdx}
              validation={validation}
              validating={validating}
              onSelectScript={setActiveScriptIdx}
              onAddScript={addScript}
              onUpdateScript={(idx, patch) => {
                setScripts((prev) => prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)));
              }}
              onRemoveScript={(idx) => {
                setScripts((prev) => prev.filter((_, i) => i !== idx));
                setActiveScriptIdx((curr) => Math.max(0, curr - (curr >= idx ? 1 : 0)));
              }}
              onReorderScripts={(fromIdx, toIdx) => {
                setScripts((prev) => {
                  const next = [...prev];
                  const [moved] = next.splice(fromIdx, 1);
                  if (!moved) return prev;
                  next.splice(toIdx, 0, moved);
                  return next;
                });
                setActiveScriptIdx(toIdx);
              }}
              onUploadFiles={(files) => {
                void readMcpUploadedScripts(
                  files,
                  new Set(scripts.map((s) => s.slug)),
                ).then((added) => {
                  if (added.length > 0) {
                    setScripts((prev) => [...prev, ...added]);
                    setActiveScriptIdx(scripts.length);
                  }
                });
              }}
              onValidate={() => void handleValidate()}
              onSaveShortcut={() => {
                if (!saving) void handleSave();
              }}
              onDismissValidation={() => { setValidation(null); }}
            />
          )}

          {errorMsg ? (
            <div className="border-t border-border/75 bg-destructive/5 px-5 py-2 text-xs text-destructive">
              {errorMsg}
            </div>
          ) : null}

          <DialogFooter className="flex-row items-center justify-between border-t border-border/75 px-5 py-3 sm:justify-between">
            <div>
              {mode === "edit" && !isSystem ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                  disabled={saving || loading}
                  onClick={() => { setDeleteConfirmOpen(true); }}
                >
                  删除
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                取消
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loading}
                onClick={() => void handleSave()}
              >
                {saving
                  ? mode === "create"
                    ? "创建中…"
                    : "保存中…"
                  : mode === "create"
                    ? "创建"
                    : "保存配置"}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title="确认删除 MCP 服务？"
        desc={`删除后「${name || slug}」及其关联的入口转发映射将被清理，操作不可恢复。`}
        confirmText="确认删除"
        destructive
        isLoading={saving}
        handleConfirm={() => void handleDelete()}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title="放弃未保存修改？"
        desc="当前表单有未保存的更改，关闭后将丢失。"
        confirmText="放弃修改"
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}

export function McpEndpointEditorDialog({
  mode,
  endpointId,
  servers,
  initialTab = "properties",
  onSaved,
  onClose,
}: {
  mode: "create" | "edit";
  endpointId?: string;
  servers: McpServerListItem[];
  initialTab?: McpEditorTab;
  onSaved: () => void;
  onClose: () => void;
}) {
  const { csrfToken } = useAuth();
  const [loading, setLoading] = useState(mode === "edit");
  const [saving, setSaving] = useState(false);
  const [validating, setValidating] = useState(false);
  const [activeTab, setActiveTab] = useState<McpEditorTab>(
    mode === "create" ? "properties" : initialTab,
  );
  const [activeScriptIdx, setActiveScriptIdx] = useState(0);
  const [validation, setValidation] = useState<ValidateScriptsResult | null>(null);
  const [errorMsg, setErrorMsg] = useState("");
  const [copiedPath, setCopiedPath] = useState(false);
  const [copiedKey, setCopiedKey] = useState(false);
  const [deleteConfirmOpen, setDeleteConfirmOpen] = useState(false);
  const [discardConfirmOpen, setDiscardConfirmOpen] = useState(false);

  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [icon, setIcon] = useState("mcp");
  const [enabled, setEnabled] = useState(true);
  const [apiKey, setApiKey] = useState(() =>
    mode === "create" ? generateProjectKey().replace(/^sk-/, "lmcp_") : "",
  );
  const [allowQueryToken, setAllowQueryToken] = useState(false);
  const [bindings, setBindings] = useState<McpBindingRow[]>(() =>
    mode === "create" && servers[0]
      ? [
          {
            mcpServerId: servers[0].id,
            fallbackServerId: null,
            enabled: true,
            namespacePrefix: "",
            readOnlyOnly: false,
          },
        ]
      : [],
  );
  const [derivedHooks, setDerivedHooks] = useState<string[]>([]);
  const [derivedTags, setDerivedTags] = useState<string[]>([]);
  const [scripts, setScripts] = useState<ScriptDraftItem[]>([]);
  const [initialSnapshot, setInitialSnapshot] = useState("");

  useEffect(() => {
    prefetchCatalogIcons();
  }, []);

  const currentSnapshot = useMemo(
    () =>
      JSON.stringify({
        name,
        slug,
        icon,
        enabled,
        apiKey,
        allowQueryToken,
        bindings,
        scripts: toPayloadScripts(scripts),
      }),
    [name, slug, icon, enabled, apiKey, allowQueryToken, bindings, scripts],
  );

  useEffect(() => {
    if (mode === "create") {
      setInitialSnapshot(currentSnapshot);
      return;
    }
    if (!endpointId) return;
    const c = new AbortController();
    setLoading(true);
    fetch(`/api/v1/mcp/endpoints/detail?id=${encodeURIComponent(endpointId)}`, {
      credentials: "same-origin",
      signal: c.signal,
    })
      .then((r) => (r.ok ? r.json() : null))
      .then(
        (
          d: {
            item: {
              id: string;
              slug: string;
              name: string;
              icon: string;
              enabled: boolean;
              apiKey: string;
              allowQueryToken: boolean;
              derivedHooks: string[];
              derivedTags: string[];
              bindings: McpBindingRow[];
              scripts: ScriptItem[];
            };
          } | null,
        ) => {
          if (!d?.item) return;
          const it = d.item;
          const drafted = toScriptDrafts(it.scripts);
          setName(it.name);
          setSlug(it.slug);
          setIcon(it.icon || "mcp");
          setEnabled(it.enabled);
          setApiKey(it.apiKey || "");
          setAllowQueryToken(it.allowQueryToken);
          setBindings(it.bindings);
          setDerivedHooks(it.derivedHooks);
          setDerivedTags(it.derivedTags);
          setScripts(drafted);
          setInitialSnapshot(
            JSON.stringify({
              name: it.name,
              slug: it.slug,
              icon: it.icon || "mcp",
              enabled: it.enabled,
              apiKey: it.apiKey || "",
              allowQueryToken: it.allowQueryToken,
              bindings: it.bindings,
              scripts: toPayloadScripts(drafted),
            }),
          );
        },
      )
      .catch(() => {})
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => { c.abort(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, endpointId]);

  const isDirty = Boolean(initialSnapshot) && currentSnapshot !== initialSnapshot;
  const origin =
    typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1:9527";
  const endpointPath = `/mcp/${slug.trim() || "{slug}"}`;

  const requestClose = useCallback(() => {
    if (isDirty) setDiscardConfirmOpen(true);
    else onClose();
  }, [isDirty, onClose]);

  const handleSave = async () => {
    if (!name.trim() || !slug.trim()) {
      setErrorMsg("请填写名称与代号");
      return;
    }
    setSaving(true);
    setErrorMsg("");
    try {
      const res = await fetch("/api/v1/mcp/endpoints", {
        method: mode === "edit" ? "PUT" : "POST",
        credentials: "same-origin",
        headers: {
          "content-type": "application/json",
          "x-csrf-token": csrfToken,
        },
        body: JSON.stringify({
          ...(mode === "edit" && endpointId ? { id: endpointId } : {}),
          slug: slug.trim(),
          name: name.trim(),
          icon: icon.trim() || "mcp",
          enabled,
          ...(apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
          allowQueryToken,
          bindings,
          scripts: toPayloadScripts(scripts),
        }),
      });
      if (!res.ok) {
        const text = await res.text();
        setErrorMsg(text || "保存 MCP 入口失败");
        return;
      }
      toast.success(mode === "edit" ? "已保存 MCP 入口配置" : "已创建 MCP 入口");
      onSaved();
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const handleRotateKey = async () => {
    if (!endpointId) {
      setApiKey(generateProjectKey().replace(/^sk-/, "lmcp_"));
      toast.success("已生成随机 API Key");
      return;
    }
    const res = await fetch(`/api/v1/mcp/endpoints/${encodeURIComponent(endpointId)}/rotate-key`, {
      method: "POST",
      credentials: "same-origin",
      headers: { "x-csrf-token": csrfToken },
    });
    if (!res.ok) {
      toast.error("轮换 API Key 失败");
      return;
    }
    const data = (await res.json()) as { apiKey: string };
    setApiKey(data.apiKey);
    toast.success("已生成新 API Key，原密钥 10 分钟内仍有效");
  };

  const handleDelete = async () => {
    if (!endpointId) return;
    setSaving(true);
    try {
      const res = await fetch(`/api/v1/mcp/endpoints?id=${encodeURIComponent(endpointId)}`, {
        method: "DELETE",
        credentials: "same-origin",
        headers: { "x-csrf-token": csrfToken },
      });
      if (!res.ok) {
        toast.error("删除 MCP 入口失败");
        return;
      }
      toast.success(`已删除 MCP 入口 ${name}`);
      onSaved();
      onClose();
    } finally {
      setSaving(false);
      setDeleteConfirmOpen(false);
    }
  };

  const handleValidate = async () => {
    setValidating(true);
    try {
      const res = await validateScripts(
        toPayloadScripts(scripts),
        "mcpEndpoint" as never,
        csrfToken,
      );
      setValidation(res);
    } catch (err) {
      setValidation({
        ok: false,
        message: err instanceof Error ? err.message : "校验失败",
      });
    } finally {
      setValidating(false);
    }
  };

  const addScript = (template: McpHookTemplateId = "default") => {
    const used = new Set(scripts.map((s) => s.slug));
    const slugVal = uniqueScriptSlug("mcp-endpoint.ts", used);
    setScripts((prev) => [
      ...prev,
      {
        id: "",
        slug: slugVal,
        name: template === "default" ? "MCP 入口钩子" : template,
        enabled: true,
        code: createMcpScriptTemplate("mcpEndpoint", template),
        clientKey: createClientKey(),
      },
    ]);
    setActiveScriptIdx(scripts.length);
  };

  return (
    <>
      <Dialog open onOpenChange={(nextOpen) => { if (!nextOpen) requestClose(); }}>
        <DialogContent
          showCloseButton={false}
          className={cn(
            "flex w-[94vw] max-w-[94vw] flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-background/98 p-0 shadow-2xl",
            mode === "create"
              ? "max-h-[86vh] sm:max-w-3xl"
              : "h-[86vh] max-h-[820px] sm:max-w-[92vw] lg:max-w-5xl",
          )}
          onEscapeKeyDown={(e) => {
            if (
              document.activeElement?.closest(".monaco-editor") ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onPointerDownOutside={(e) => {
            const target = e.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
              e.preventDefault();
              if (!saving && !loading) void handleSave();
            }
          }}
        >
          <DialogHeader className="flex-row flex-wrap items-center justify-between gap-3 border-b border-border/75 px-5 py-4 text-start">
            <div className="flex min-w-0 flex-1 items-center gap-3">
              <div className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-border/80 bg-muted/30">
                <GitCompareArrows className="size-5 text-primary" />
              </div>
              <div className="min-w-0 flex-1 space-y-0.5">
                <DialogTitle className="truncate text-base font-semibold tracking-tight">
                  {mode === "create" ? "新建 MCP 入口" : "编辑 MCP 入口"}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  下游 HTTP 接入路径、API Key、1:1 / 1:N 转发映射与生命周期脚本
                </p>
              </div>
              <DialogDescription className="sr-only">
                编辑 MCP 入口属性配置与生命周期脚本
              </DialogDescription>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  未保存修改
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  <div
                    role="tablist"
                    aria-label="编辑模式切换"
                    className="inline-flex h-9 items-center rounded-lg border border-border/80 bg-muted/40 p-0.5"
                  >
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "properties"}
                      onClick={() => { setActiveTab("properties"); }}
                      className={cn(
                        "inline-flex h-7.5 items-center rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "properties"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      属性
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "scripts"}
                      onClick={() => { setActiveTab("scripts"); }}
                      className={cn(
                        "inline-flex h-7.5 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "scripts"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      <span>脚本</span>
                      <Badge
                        variant={activeTab === "scripts" ? "secondary" : "outline"}
                        className="mono h-4 px-1.5 text-[10px] font-normal"
                      >
                        {scripts.length}
                      </Badge>
                    </button>
                  </div>

                  <label className="flex h-9 cursor-pointer items-center gap-2 rounded-lg border border-border/80 bg-muted/25 px-3 text-xs select-none">
                    <span
                      className={cn(
                        "size-1.5 rounded-full",
                        enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
                      )}
                    />
                    <span className="hidden font-medium text-foreground/90 sm:inline">
                      {enabled ? "已启用" : "已停用"}
                    </span>
                    <Switch size="sm" checked={enabled} onCheckedChange={setEnabled} />
                  </label>
                </>
              ) : null}

              <button
                type="button"
                aria-label="关闭弹窗"
                onClick={requestClose}
                className="flex size-9 items-center justify-center rounded-lg border border-border/80 bg-muted/20 text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
              >
                <X className="size-4" />
              </button>
            </div>
          </DialogHeader>

          {loading ? (
            <div className="flex-1 space-y-4 p-6">
              <Skeleton className="mx-auto h-20 max-w-3xl rounded-xl" />
              <Skeleton className="mx-auto h-44 max-w-3xl rounded-xl" />
            </div>
          ) : mode === "create" || activeTab === "properties" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              <div className="mx-auto w-full max-w-3xl space-y-4">
                <IdentityCapsule
                  icon={icon}
                  name={name}
                  slug={slug}
                  namePlaceholder="例如 Coding Agent 工具集"
                  slugPlaceholder="例如 coding-agent"
                  onChangeIcon={setIcon}
                  onChangeName={setName}
                  onChangeSlug={setSlug}
                />

                <section className="space-y-3.5 rounded-xl border border-border/80 bg-card/40 p-4">
                  <div className="space-y-1.5">
                    <Label className="text-xs font-medium text-muted-foreground">
                      MCP 网关接入路径
                    </Label>
                    <div className="flex flex-wrap items-center gap-2">
                      <div className="flex h-9 min-w-0 flex-1 items-center rounded-lg border border-input bg-background/70 px-3">
                        <code className="mono truncate text-xs text-foreground">
                          {endpointPath}
                        </code>
                      </div>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-9 shrink-0 gap-1.5 rounded-lg px-3"
                        onClick={() => {
                          void navigator.clipboard.writeText(`${origin}${endpointPath}`);
                          setCopiedPath(true);
                          toast.success("已复制完整 MCP 接入地址");
                          setTimeout(() => { setCopiedPath(false); }, 1500);
                        }}
                      >
                        {copiedPath ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                        <span>{copiedPath ? "已复制" : "复制地址"}</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-9 shrink-0 gap-1.5 rounded-lg px-3"
                        onClick={() => {
                          void navigator.clipboard.writeText(
                            JSON.stringify(
                              {
                                mcpServers: {
                                  [slug || "linguist-mcp"]: {
                                    type: "http",
                                    url: `${origin}${endpointPath}`,
                                    headers: { Authorization: `Bearer ${apiKey}` },
                                  },
                                },
                              },
                              null,
                              2,
                            ),
                          );
                          toast.success("已复制 MCP 客户端 JSON 配置");
                        }}
                      >
                        <Copy className="size-3.5" />
                        <span>客户端 JSON</span>
                      </Button>
                    </div>
                  </div>

                  <div className="space-y-1.5">
                    <Label htmlFor="mcp-endpoint-key" className="text-xs font-medium text-muted-foreground">
                      API Key
                    </Label>
                    <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                      <Input
                        id="mcp-endpoint-key"
                        className="mono h-9 flex-1 rounded-lg bg-background/85 text-xs"
                        value={apiKey}
                        onChange={(e) => { setApiKey(e.target.value); }}
                      />
                      <div className="flex shrink-0 items-center gap-2">
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          className="h-9 gap-1.5 rounded-lg px-3"
                          onClick={() => void handleRotateKey()}
                        >
                          <RefreshCw className="size-3.5" />
                          <span>{mode === "create" ? "随机" : "轮换"}</span>
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          className="h-9 gap-1.5 rounded-lg px-3"
                          disabled={!apiKey.trim()}
                          onClick={() => {
                            void navigator.clipboard.writeText(apiKey);
                            setCopiedKey(true);
                            toast.success("已复制 API Key");
                            setTimeout(() => { setCopiedKey(false); }, 1500);
                          }}
                        >
                          {copiedKey ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                          <span>{copiedKey ? "已复制" : "复制"}</span>
                        </Button>
                      </div>
                    </div>
                    <p className="text-[11px] text-muted-foreground">
                      轮换后，原 API Key 在 10 分钟宽限期内仍有效。
                    </p>
                  </div>

                  <div className="flex items-center justify-between border-t border-border/60 pt-3">
                    <span className="text-xs text-muted-foreground">
                      兼容 URL <code className="mono">?token=</code> 参数鉴权（用于不支持自定义 Header 的客户端）
                    </span>
                    <Switch checked={allowQueryToken} onCheckedChange={setAllowQueryToken} />
                  </div>
                </section>

                <section className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <GitCompareArrows className="size-4 text-muted-foreground" />
                      <span className="text-xs font-medium text-muted-foreground">
                        单层转发映射绑定（1:1 直转或 1:N 聚合）
                      </span>
                      <Badge variant="secondary" className="mono text-[11px]">
                        {bindings.length}
                      </Badge>
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="h-8 gap-1.5 text-xs"
                      onClick={() => {
                        const first = servers[0];
                        if (!first) {
                          toast.error("请先创建至少一个 MCP 服务");
                          return;
                        }
                        setBindings((prev) => [
                          ...prev,
                          {
                            mcpServerId: first.id,
                            fallbackServerId: null,
                            enabled: true,
                            namespacePrefix: prev.length > 0 ? `${first.slug}__` : "",
                            readOnlyOnly: false,
                          },
                        ]);
                      }}
                    >
                      <Plus className="size-3.5" />
                      <span>添加上游映射</span>
                    </Button>
                  </div>

                  {bindings.length === 0 ? (
                    <p className="rounded-lg border border-dashed py-4 text-center text-xs text-muted-foreground">
                      暂无绑定上游 MCP 服务，点击右上角添加。
                    </p>
                  ) : (
                    <div className="space-y-2">
                      {bindings.map((b, idx) => (
                        <div
                          key={idx}
                          className="grid grid-cols-12 items-center gap-2 rounded-lg border border-border/70 bg-background/70 p-2.5 text-xs"
                        >
                          <div className="col-span-5">
                            <Select
                              value={b.mcpServerId}
                              onValueChange={(v) => { setBindings((prev) =>
                                  prev.map((row, i) =>
                                    i === idx ? { ...row, mcpServerId: v } : row,
                                  ),
                                ); }
                              }
                            >
                              <SelectTrigger className="h-8 text-xs">
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                {servers.map((s) => (
                                  <SelectItem key={s.id} value={s.id}>
                                    {s.name} ({s.transportType})
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          </div>
                          <div className="col-span-3">
                            <Input
                              className="mono h-8 text-xs"
                              placeholder="前缀如 gh__"
                              value={b.namespacePrefix}
                              onChange={(e) => { setBindings((prev) =>
                                  prev.map((row, i) =>
                                    i === idx ? { ...row, namespacePrefix: e.target.value } : row,
                                  ),
                                ); }
                              }
                            />
                          </div>
                          <div className="col-span-3 flex items-center gap-2">
                            <Switch
                              size="sm"
                              checked={b.readOnlyOnly}
                              onCheckedChange={(v) => { setBindings((prev) =>
                                  prev.map((row, i) =>
                                    i === idx ? { ...row, readOnlyOnly: v } : row,
                                  ),
                                ); }
                              }
                            />
                            <span className="text-muted-foreground">仅只读</span>
                          </div>
                          <div className="col-span-1 flex justify-end">
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              className="size-7 text-muted-foreground hover:text-destructive"
                              onClick={() => { setBindings((prev) => prev.filter((_, i) => i !== idx)); }
                              }
                            >
                              <Trash2 className="size-3.5" />
                            </Button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </section>

                {mode === "edit" ? (
                  <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="min-w-0 flex-1 space-y-1.5">
                      <div className="flex items-center gap-2">
                        <Code2 className="size-4 text-muted-foreground" />
                        <span className="text-xs font-medium text-muted-foreground">脚本链</span>
                        <Badge variant="secondary" className="mono text-[11px]">
                          {scripts.length}
                        </Badge>
                      </div>
                      {derivedHooks.length > 0 || derivedTags.length > 0 ? (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          {derivedHooks.map((h) => (
                            <Badge key={h} variant="outline" className="mono text-[10px] font-normal">
                              {h}
                            </Badge>
                          ))}
                          {derivedTags.map((tag) => (
                            <Badge key={tag} variant="secondary" className="mono text-[10px] font-normal">
                              {tag}
                            </Badge>
                          ))}
                        </div>
                      ) : (
                        <p className="text-xs text-muted-foreground">暂无脚本</p>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="gap-1.5"
                      onClick={() => { setActiveTab("scripts"); }}
                    >
                      <span>编辑脚本</span>
                      <ArrowRight className="size-3.5" />
                    </Button>
                  </section>
                ) : null}
              </div>
            </div>
          ) : (
            <McpScriptsPane
              kind="mcpEndpoint"
              scripts={scripts}
              activeIdx={activeScriptIdx}
              validation={validation}
              validating={validating}
              onSelectScript={setActiveScriptIdx}
              onAddScript={addScript}
              onUpdateScript={(idx, patch) => {
                setScripts((prev) => prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)));
              }}
              onRemoveScript={(idx) => {
                setScripts((prev) => prev.filter((_, i) => i !== idx));
                setActiveScriptIdx((curr) => Math.max(0, curr - (curr >= idx ? 1 : 0)));
              }}
              onReorderScripts={(fromIdx, toIdx) => {
                setScripts((prev) => {
                  const next = [...prev];
                  const [moved] = next.splice(fromIdx, 1);
                  if (!moved) return prev;
                  next.splice(toIdx, 0, moved);
                  return next;
                });
                setActiveScriptIdx(toIdx);
              }}
              onUploadFiles={(files) => {
                void readMcpUploadedScripts(
                  files,
                  new Set(scripts.map((s) => s.slug)),
                ).then((added) => {
                  if (added.length > 0) {
                    setScripts((prev) => [...prev, ...added]);
                    setActiveScriptIdx(scripts.length);
                  }
                });
              }}
              onValidate={() => void handleValidate()}
              onSaveShortcut={() => {
                if (!saving) void handleSave();
              }}
              onDismissValidation={() => { setValidation(null); }}
            />
          )}

          {errorMsg ? (
            <div className="border-t border-border/75 bg-destructive/5 px-5 py-2 text-xs text-destructive">
              {errorMsg}
            </div>
          ) : null}

          <DialogFooter className="flex-row items-center justify-between border-t border-border/75 px-5 py-3 sm:justify-between">
            <div>
              {mode === "edit" ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                  disabled={saving || loading}
                  onClick={() => { setDeleteConfirmOpen(true); }}
                >
                  删除
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                取消
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loading}
                onClick={() => void handleSave()}
              >
                {saving
                  ? mode === "create"
                    ? "创建中…"
                    : "保存中…"
                  : mode === "create"
                    ? "创建"
                    : "保存配置"}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title="确认删除 MCP 入口？"
        desc={`删除后「${name || slug}」(/mcp/${slug}) 将立即停止响应下游调用，操作不可恢复。`}
        confirmText="确认删除"
        destructive
        isLoading={saving}
        handleConfirm={() => void handleDelete()}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title="放弃未保存修改？"
        desc="当前表单有未保存的更改，关闭后将丢失。"
        confirmText="放弃修改"
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}

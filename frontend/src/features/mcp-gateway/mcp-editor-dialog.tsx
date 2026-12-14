import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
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
  const { t } = useTranslation();
  const effectiveIcon = icon.trim() || "mcp";
  return (
    <section
      aria-label={t("mcpGateway.common.identityAria")}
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
              title={icon.trim() ? t("mcpGateway.common.iconSelected", { slug: icon.trim() }) : t("mcpGateway.common.iconPick")}
              className="group relative flex size-[54px] shrink-0 items-center justify-center rounded-xl border border-border/80 bg-background/90 transition-colors hover:border-primary/60 hover:bg-accent/40 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
            >
              <LobeIcon slug={effectiveIcon} label={name || slug || "M"} size={28} />
              <span className="absolute end-1 bottom-1 flex size-4 items-center justify-center rounded-md bg-background/90 text-muted-foreground opacity-0 ring-1 ring-border/70 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100">
                <Pencil className="size-2.5" />
              </span>
            </button>
          </IconPickerPopover>
          <div className="text-xs text-muted-foreground sm:hidden">
            <div className="font-medium text-foreground">{t("mcpGateway.common.icon")}</div>
            <div className="mono text-[11px]">{effectiveIcon}</div>
          </div>
        </div>

        <div className="flex flex-col justify-center rounded-xl border border-border/80 bg-background/85 px-3 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20">
          <Label htmlFor="mcp-prop-name" className="text-[11px] font-medium text-muted-foreground">
            {t("mcpGateway.common.name")}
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
            {t("mcpGateway.common.slug")}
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
  const { t } = useTranslation();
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
      setErrorMsg(t("mcpGateway.common.errNameSlugRequired"));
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
        setErrorMsg(text || t("mcpGateway.servers.toastSaveErr"));
        return;
      }
      toast.success(mode === "edit" ? t("mcpGateway.servers.toastUpdated") : t("mcpGateway.servers.toastCreated"));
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
        toast.success(t("mcpGateway.servers.toastTestOk", { count: d.toolCount ?? 0 }));
        if (d.protocolVersion) setProtocolVersion(d.protocolVersion);
        if (Array.isArray(d.tools)) setTools(d.tools);
        setLastError(null);
        setSyncedAt(new Date().toISOString());
        onSaved();
      } else {
        setLastError(d.error ?? t("mcpGateway.servers.toastTestFail"));
        toast.error(d.error ?? t("mcpGateway.servers.toastTestFail"));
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
        toast.error(t("mcpGateway.servers.toastDeleteErr"));
        return;
      }
      toast.success(t("mcpGateway.servers.toastDeleted", { name }));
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
        message: err instanceof Error ? err.message : t("mcpGateway.common.validateFailed"),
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
        name: template === "default" ? t("mcpGateway.servers.defaultHookName") : template,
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
                  {mode === "create" ? t("mcpGateway.servers.editorCreateTitle") : t("mcpGateway.servers.editorEditTitle")}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  {t("mcpGateway.servers.editorSubtitle")}
                </p>
              </div>
              <DialogDescription className="sr-only">
                {t("mcpGateway.servers.editorSrDesc")}
              </DialogDescription>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  {t("mcpGateway.common.unsaved")}
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  <div
                    role="tablist"
                    aria-label={t("mcpGateway.common.modeSwitchAria")}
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
                      {t("mcpGateway.common.properties")}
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
                      <span>{t("mcpGateway.common.scripts")}</span>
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
                      {enabled ? t("common.enabled") : t("common.disabled")}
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
                aria-label={t("mcpGateway.common.closeAria")}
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
                  namePlaceholder={t("mcpGateway.servers.namePlaceholder")}
                  slugPlaceholder={t("mcpGateway.servers.slugPlaceholder")}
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
                        <span>{t("mcpGateway.servers.builtinTitle")}</span>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        {t("mcpGateway.servers.builtinDesc")}
                      </p>
                    </div>
                    <Button variant="outline" size="sm" asChild>
                      <Link to="/settings/mcp">
                        <Settings2 className="size-3.5" />
                        {t("mcpGateway.servers.actionAdminSettings")}
                      </Link>
                    </Button>
                  </section>
                ) : (
                  <section className="space-y-3.5 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="space-y-1.5">
                      <Label className="text-xs font-medium text-muted-foreground">
                        {t("mcpGateway.servers.transportLabel")}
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
                            {t("mcpGateway.servers.optStreamable")}
                          </SelectItem>
                          <SelectItem value="sse">
                            {t("mcpGateway.servers.optSse")}
                          </SelectItem>
                          <SelectItem value="stdio">{t("mcpGateway.servers.optStdio")}</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>

                    {transportType === "stdio" ? (
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="space-y-1.5">
                          <Label className="text-xs font-medium text-muted-foreground">
                            {t("mcpGateway.servers.stdioCmdLabel")}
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
                            {t("mcpGateway.servers.stdioArgsLabel")}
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
                              {t("mcpGateway.servers.bearerLabel")}
                            </Label>
                            {hasCredentials ? (
                              <span className="text-[11px] text-emerald-600 dark:text-emerald-400">
                                {t("mcpGateway.servers.bearerSaved")}
                              </span>
                            ) : null}
                          </div>
                          <Input
                            type="password"
                            className="mono h-9 bg-background/85 text-xs"
                            value={bearerToken}
                            onChange={(e) => { setBearerToken(e.target.value); }}
                            placeholder={hasCredentials ? t("mcpGateway.servers.bearerPlaceholderSaved") : t("mcpGateway.servers.bearerPlaceholderNew")}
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
                          {t("mcpGateway.servers.capTitle")}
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
                        <span>{testing ? t("mcpGateway.servers.testingBtn") : t("mcpGateway.servers.testBtn")}</span>
                      </Button>
                    </div>

                    {lastError ? (
                      <div className="mono rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-xs text-destructive">
                        {t("mcpGateway.servers.lastErrorPrefix")}{lastError}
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
                        {t("mcpGateway.servers.noToolsHint")}
                      </p>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-3">
                      <div className="flex items-center gap-2 text-xs text-muted-foreground">
                        <HeartPulse className="size-4" />
                        <span>{t("mcpGateway.servers.healthProbeLabel", { mode: healthMode })}</span>
                        {syncedAt ? (
                          <span className="mono text-[11px]">
                            {t("mcpGateway.servers.syncedAt", { time: formatShortDateTime(syncedAt) })}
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
                        <span className="text-xs font-medium text-muted-foreground">{t("mcpGateway.common.scriptChain")}</span>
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
                        <p className="text-xs text-muted-foreground">{t("mcpGateway.common.noScripts")}</p>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="gap-1.5"
                      onClick={() => { setActiveTab("scripts"); }}
                    >
                      <span>{t("mcpGateway.common.editScripts")}</span>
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
                  {t("mcpGateway.common.delete")}
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                {t("mcpGateway.common.cancel")}
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loading}
                onClick={() => void handleSave()}
              >
                {saving
                  ? mode === "create"
                    ? t("mcpGateway.common.creating")
                    : t("mcpGateway.common.saving")
                  : mode === "create"
                    ? t("mcpGateway.common.create")
                    : t("mcpGateway.common.saveConfig")}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title={t("mcpGateway.servers.deleteTitle")}
        desc={t("mcpGateway.servers.deleteDesc", { name: name || slug })}
        confirmText={t("mcpGateway.servers.deleteConfirm")}
        destructive
        isLoading={saving}
        handleConfirm={() => void handleDelete()}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title={t("mcpGateway.common.discardTitle")}
        desc={t("mcpGateway.common.discardDesc")}
        confirmText={t("mcpGateway.common.discardConfirm")}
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
  const { t } = useTranslation();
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
      setErrorMsg(t("mcpGateway.common.errNameSlugRequired"));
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
        setErrorMsg(text || t("mcpGateway.endpoints.toastSaveErr"));
        return;
      }
      toast.success(mode === "edit" ? t("mcpGateway.endpoints.toastUpdated") : t("mcpGateway.endpoints.toastCreated"));
      onSaved();
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const handleRotateKey = async () => {
    if (!endpointId) {
      setApiKey(generateProjectKey().replace(/^sk-/, "lmcp_"));
      toast.success(t("mcpGateway.endpoints.keyGeneratedToast"));
      return;
    }
    const res = await fetch(`/api/v1/mcp/endpoints/${encodeURIComponent(endpointId)}/rotate-key`, {
      method: "POST",
      credentials: "same-origin",
      headers: { "x-csrf-token": csrfToken },
    });
    if (!res.ok) {
      toast.error(t("mcpGateway.endpoints.toastRotateErr"));
      return;
    }
    const data = (await res.json()) as { apiKey: string };
    setApiKey(data.apiKey);
    toast.success(t("mcpGateway.endpoints.toastRotated"));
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
        toast.error(t("mcpGateway.endpoints.toastDeleteErr"));
        return;
      }
      toast.success(t("mcpGateway.endpoints.toastDeleted", { name }));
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
        message: err instanceof Error ? err.message : t("mcpGateway.common.validateFailed"),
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
        name: template === "default" ? t("mcpGateway.endpoints.defaultHookName") : template,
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
                  {mode === "create" ? t("mcpGateway.endpoints.editorCreateTitle") : t("mcpGateway.endpoints.editorEditTitle")}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  {t("mcpGateway.endpoints.editorSubtitle")}
                </p>
              </div>
              <DialogDescription className="sr-only">
                {t("mcpGateway.endpoints.editorSrDesc")}
              </DialogDescription>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  {t("mcpGateway.common.unsaved")}
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  <div
                    role="tablist"
                    aria-label={t("mcpGateway.common.modeSwitchAria")}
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
                      {t("mcpGateway.common.properties")}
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
                      <span>{t("mcpGateway.common.scripts")}</span>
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
                      {enabled ? t("common.enabled") : t("common.disabled")}
                    </span>
                    <Switch size="sm" checked={enabled} onCheckedChange={setEnabled} />
                  </label>
                </>
              ) : null}

              <button
                type="button"
                aria-label={t("mcpGateway.common.closeAria")}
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
                  namePlaceholder={t("mcpGateway.endpoints.namePlaceholder")}
                  slugPlaceholder={t("mcpGateway.endpoints.slugPlaceholder")}
                  onChangeIcon={setIcon}
                  onChangeName={setName}
                  onChangeSlug={setSlug}
                />

                <section className="space-y-3.5 rounded-xl border border-border/80 bg-card/40 p-4">
                  <div className="space-y-1.5">
                    <Label className="text-xs font-medium text-muted-foreground">
                      {t("mcpGateway.endpoints.gatewayPathLabel")}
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
                          toast.success(t("mcpGateway.endpoints.copiedFullUrl"));
                          setTimeout(() => { setCopiedPath(false); }, 1500);
                        }}
                      >
                        {copiedPath ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                        <span>{copiedPath ? t("common.copied") : t("mcpGateway.endpoints.copyUrlBtn")}</span>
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
                          toast.success(t("mcpGateway.endpoints.copiedClientJson"));
                        }}
                      >
                        <Copy className="size-3.5" />
                        <span>{t("mcpGateway.endpoints.copyClientJsonBtn")}</span>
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
                          <span>{mode === "create" ? t("mcpGateway.endpoints.randomBtn") : t("mcpGateway.endpoints.rotateBtn")}</span>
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
                            toast.success(t("mcpGateway.endpoints.copiedApiKey"));
                            setTimeout(() => { setCopiedKey(false); }, 1500);
                          }}
                        >
                          {copiedKey ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                          <span>{copiedKey ? t("common.copied") : t("common.copy")}</span>
                        </Button>
                      </div>
                    </div>
                    <p className="text-[11px] text-muted-foreground">
                      {t("mcpGateway.endpoints.keyGraceHint")}
                    </p>
                  </div>

                  <div className="flex items-center justify-between border-t border-border/60 pt-3">
                    <span className="text-xs text-muted-foreground">
                      {t("mcpGateway.endpoints.queryTokenHint")}
                    </span>
                    <Switch checked={allowQueryToken} onCheckedChange={setAllowQueryToken} />
                  </div>
                </section>

                <section className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <GitCompareArrows className="size-4 text-muted-foreground" />
                      <span className="text-xs font-medium text-muted-foreground">
                        {t("mcpGateway.endpoints.bindingsTitle")}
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
                          toast.error(t("mcpGateway.endpoints.needServerToast"));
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
                      <span>{t("mcpGateway.endpoints.addBindingBtn")}</span>
                    </Button>
                  </div>

                  {bindings.length === 0 ? (
                    <p className="rounded-lg border border-dashed py-4 text-center text-xs text-muted-foreground">
                      {t("mcpGateway.endpoints.noBindingsHint")}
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
                              placeholder={t("mcpGateway.endpoints.prefixPlaceholder")}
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
                            <span className="text-muted-foreground">{t("mcpGateway.endpoints.readOnlyLabel")}</span>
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
                        <span className="text-xs font-medium text-muted-foreground">{t("mcpGateway.common.scriptChain")}</span>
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
                        <p className="text-xs text-muted-foreground">{t("mcpGateway.common.noScripts")}</p>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="gap-1.5"
                      onClick={() => { setActiveTab("scripts"); }}
                    >
                      <span>{t("mcpGateway.common.editScripts")}</span>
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
                  {t("mcpGateway.common.delete")}
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                {t("mcpGateway.common.cancel")}
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loading}
                onClick={() => void handleSave()}
              >
                {saving
                  ? mode === "create"
                    ? t("mcpGateway.common.creating")
                    : t("mcpGateway.common.saving")
                  : mode === "create"
                    ? t("mcpGateway.common.create")
                    : t("mcpGateway.common.saveConfig")}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title={t("mcpGateway.endpoints.deleteTitle")}
        desc={t("mcpGateway.endpoints.deleteDesc", { name: name || slug, slug })}
        confirmText={t("mcpGateway.endpoints.deleteConfirm")}
        destructive
        isLoading={saving}
        handleConfirm={() => void handleDelete()}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title={t("mcpGateway.common.discardTitle")}
        desc={t("mcpGateway.common.discardDesc")}
        confirmText={t("mcpGateway.common.discardConfirm")}
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}

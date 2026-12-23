import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import {
  ArrowRight,
  Check,
  Code2,
  Copy,
  Eye,
  EyeOff,
  GitCompareArrows,
  Globe,
  HeartPulse,
  Lock,
  Pencil,
  Plug,
  Plus,
  Radio,
  RefreshCw,
  Settings2,
  Terminal,
  Wrench,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { cn, formatShortDateTime } from "@/lib/utils";
import { prefetchCatalogIcons, validateScripts } from "@/features/catalog/api";
import { IconPickerPopover } from "@/features/catalog/components/icon-picker-popover";
import { generateMcpEndpointKey } from "@/features/catalog/project-key";
import {
  createClientKey,
  toScriptDrafts,
  uniqueScriptSlug,
} from "@/features/catalog/script-io";
import type {
  ScriptDraftItem,
  ScriptItem,
  ScriptSummaryItem,
  ValidateScriptsResult,
} from "@/features/catalog/types";
import { EntityScriptsInspectorSection } from "@/features/script-inspector";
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
  healthToolName?: string | null;
  healthToolArgs?: Record<string, unknown> | null;
  hasCredentials: boolean;
  derivedTags?: string[];
  derivedHooks?: string[];
  toolCount: number;
  scriptCount: number;
  scriptsSummary?: ScriptSummaryItem[];
  lastError: string | null;
}

export interface McpEndpointListItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  isSystem?: boolean;
  allowQueryToken: boolean;
  derivedTags?: string[];
  derivedHooks?: string[];
  bindingCount: number;
  routeCount?: number;
  scriptCount: number;
  scriptsSummary?: ScriptSummaryItem[];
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

type HttpAuthTab = "bearer" | "headers" | "pool";
type StdioAuthTab = "env" | "pool";

interface CredentialKvRow {
  rowKey: string;
  key: string;
  value: string;
}

interface CredentialPoolSlot {
  rowKey: string;
  id: string;
  secret: string;
  enabled: boolean;
}

function normalizePoolSlots(raw: unknown): CredentialPoolSlot[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter((item): item is Record<string, unknown> => Boolean(item) && typeof item === "object")
    .map((item, i) => ({
      rowKey: createClientKey(),
      id: typeof item.id === "string" ? item.id : `key-${i + 1}`,
      secret: typeof item.secret === "string" ? item.secret : "",
      enabled: typeof item.enabled === "boolean" ? item.enabled : true,
    }));
}

function normalizePoolSnapshot(rows: readonly CredentialPoolSlot[]): [string, string, boolean][] {
  return rows.map((r) => [r.id, r.secret, r.enabled]);
}

function serializePoolSlots(rows: readonly CredentialPoolSlot[]): { id: string; secret: string; enabled: boolean }[] {
  return rows
    .map((r) => ({ id: r.id.trim(), secret: r.secret.trim(), enabled: r.enabled }))
    .filter((r) => r.id.length > 0 && r.secret.length > 0);
}

function recordToKvRows(obj: unknown): CredentialKvRow[] {
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) return [];
  return Object.entries(obj as Record<string, unknown>)
    .filter(([, v]) => typeof v === "string")
    .map(([key, value]) => ({
      rowKey: createClientKey(),
      key,
      value: String(value),
    }));
}

function kvRowsToRecord(rows: readonly CredentialKvRow[], trimValues: boolean): Record<string, string> {
  const out: Record<string, string> = {};
  for (const row of rows) {
    const k = row.key.trim();
    const v = trimValues ? row.value.trim() : row.value;
    if (k && (trimValues ? v.length > 0 : true)) {
      out[k] = v;
    }
  }
  return out;
}

function normalizeKvSnapshot(rows: readonly CredentialKvRow[]): [string, string][] {
  return rows.map((r) => [r.key, r.value]);
}

function CredentialKvEditor({
  rows,
  showSecrets,
  onToggleSecrets,
  showSecretsLabel,
  hideSecretsLabel,
  keyPlaceholder,
  valuePlaceholder,
  addLabel,
  deleteAriaLabel,
  onChangeRows,
}: {
  rows: CredentialKvRow[];
  showSecrets: boolean;
  onToggleSecrets: () => void;
  showSecretsLabel: string;
  hideSecretsLabel: string;
  keyPlaceholder: string;
  valuePlaceholder: string;
  addLabel: string;
  deleteAriaLabel: string;
  onChangeRows: (updater: (prev: CredentialKvRow[]) => CredentialKvRow[]) => void;
}) {
  return (
    <div className="space-y-2">
      {rows.map((row, idx) => (
        <div
          key={row.rowKey}
          className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)_auto] items-center gap-2"
        >
          <Input
            className="mono h-9 bg-background/85 text-xs"
            value={row.key}
            onChange={(e) => {
              const next = e.target.value;
              onChangeRows((prev) =>
                prev.map((item, i) => (i === idx ? { ...item, key: next } : item)),
              );
            }}
            placeholder={keyPlaceholder}
          />
          <div className="relative">
            <Input
              type={showSecrets ? "text" : "password"}
              className="mono h-9 bg-background/85 pr-9 text-xs"
              value={row.value}
              onChange={(e) => {
                const next = e.target.value;
                onChangeRows((prev) =>
                  prev.map((item, i) => (i === idx ? { ...item, value: next } : item)),
                );
              }}
              placeholder={valuePlaceholder}
            />
            <button
              type="button"
              tabIndex={-1}
              aria-label={showSecrets ? hideSecretsLabel : showSecretsLabel}
              onClick={onToggleSecrets}
              className="absolute inset-y-0 end-0 flex w-8 items-center justify-center text-muted-foreground transition-colors hover:text-foreground"
            >
              {showSecrets ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
            </button>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8 shrink-0 text-muted-foreground hover:text-destructive"
            aria-label={deleteAriaLabel}
            onClick={() => {
              onChangeRows((prev) => prev.filter((_, i) => i !== idx));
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
        className={cn(
          "gap-1.5 text-xs",
          rows.length === 0
            ? "h-9 w-full border-dashed bg-background/40 text-muted-foreground hover:text-foreground"
            : "h-7.5 px-2.5",
        )}
        onClick={() => {
          onChangeRows((prev) => [...prev, { rowKey: createClientKey(), key: "", value: "" }]);
        }}
      >
        <Plus className="size-3.5" />
        <span>{addLabel}</span>
      </Button>
    </div>
  );
}

function CredentialPoolEditor({
  mode,
  targetName,
  valuePrefix,
  slots,
  showSecrets,
  onToggleSecrets,
  onChangeTargetName,
  onChangeValuePrefix,
  onChangeSlots,
  labels,
}: {
  mode: "http" | "stdio";
  targetName: string;
  valuePrefix: string;
  slots: CredentialPoolSlot[];
  showSecrets: boolean;
  onToggleSecrets: () => void;
  onChangeTargetName: (v: string) => void;
  onChangeValuePrefix: (v: string) => void;
  onChangeSlots: (updater: (prev: CredentialPoolSlot[]) => CredentialPoolSlot[]) => void;
  labels: {
    targetPlaceholder: string;
    prefixPlaceholder: string;
    slotIdPlaceholder: string;
    secretPlaceholder: string;
    addSlot: string;
    showSecrets: string;
    hideSecrets: string;
    deleteAria: string;
  };
}) {
  return (
    <div className="space-y-2.5">
      {mode === "http" ? (
        <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-2">
          <Input
            className="mono h-8.5 bg-background/85 text-xs"
            value={targetName}
            onChange={(e) => { onChangeTargetName(e.target.value); }}
            placeholder={labels.targetPlaceholder}
          />
          <Input
            className="mono h-8.5 bg-background/85 text-xs"
            value={valuePrefix}
            onChange={(e) => { onChangeValuePrefix(e.target.value); }}
            placeholder={labels.prefixPlaceholder}
          />
        </div>
      ) : (
        <Input
          className="mono h-8.5 bg-background/85 text-xs"
          value={targetName}
          onChange={(e) => { onChangeTargetName(e.target.value); }}
          placeholder={labels.targetPlaceholder}
        />
      )}

      {slots.map((slot, idx) => (
        <div
          key={slot.rowKey}
          className="grid grid-cols-[minmax(0,1.4fr)_minmax(0,3fr)_auto_auto] items-center gap-2"
        >
          <Input
            className="mono h-9 bg-background/85 text-xs"
            value={slot.id}
            onChange={(e) => {
              const next = e.target.value;
              onChangeSlots((prev) =>
                prev.map((item, i) => (i === idx ? { ...item, id: next } : item)),
              );
            }}
            placeholder={labels.slotIdPlaceholder}
          />
          <div className="relative">
            <Input
              type={showSecrets ? "text" : "password"}
              className="mono h-9 bg-background/85 pr-9 text-xs"
              value={slot.secret}
              onChange={(e) => {
                const next = e.target.value;
                onChangeSlots((prev) =>
                  prev.map((item, i) => (i === idx ? { ...item, secret: next } : item)),
                );
              }}
              placeholder={labels.secretPlaceholder}
            />
            <button
              type="button"
              tabIndex={-1}
              aria-label={showSecrets ? labels.hideSecrets : labels.showSecrets}
              onClick={onToggleSecrets}
              className="absolute inset-y-0 end-0 flex w-8 items-center justify-center text-muted-foreground transition-colors hover:text-foreground"
            >
              {showSecrets ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
            </button>
          </div>
          <Switch
            size="sm"
            checked={slot.enabled}
            onCheckedChange={(checked) => {
              onChangeSlots((prev) =>
                prev.map((item, i) => (i === idx ? { ...item, enabled: checked } : item)),
              );
            }}
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8 shrink-0 text-muted-foreground hover:text-destructive"
            aria-label={labels.deleteAria}
            onClick={() => {
              onChangeSlots((prev) => prev.filter((_, i) => i !== idx));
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
        className={cn(
          "gap-1.5 text-xs",
          slots.length === 0
            ? "h-9 w-full border-dashed bg-background/40 text-muted-foreground hover:text-foreground"
            : "h-7.5 px-2.5",
        )}
        onClick={() => {
          onChangeSlots((prev) => [
            ...prev,
            {
              rowKey: createClientKey(),
              id: `key-${prev.length + 1}`,
              secret: "",
              enabled: true,
            },
          ]);
        }}
      >
        <Plus className="size-3.5" />
        <span>{labels.addSlot}</span>
      </Button>
    </div>
  );
}

function toPayloadScripts(scripts: readonly ScriptDraftItem[]): ScriptItem[] {
  return scripts.map((s) => ({
    id: s.id,
    slug: s.slug,
    name: s.name,
    enabled: s.enabled,
    code: s.code,
    config: s.config ?? {},
    configVersion: s.configVersion ?? 1,
    ...(s.secretValues && Object.keys(s.secretValues).length > 0
      ? { secretValues: s.secretValues }
      : {}),
  }));
}

export function IdentityCapsule({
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
  initialScriptId,
  initialFocus,
  onSaved,
  onClose,
}: {
  mode: "create" | "edit";
  serverId?: string;
  initialTab?: McpEditorTab;
  initialScriptId?: string;
  initialFocus?: "tools";
  onSaved: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const toolsSectionRef = useRef<HTMLElement | null>(null);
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
  const [authTab, setAuthTab] = useState<HttpAuthTab>("bearer");
  const [stdioAuthTab, setStdioAuthTab] = useState<StdioAuthTab>("env");
  const [bearerToken, setBearerToken] = useState("");
  const [headerRows, setHeaderRows] = useState<CredentialKvRow[]>([]);
  const [envRows, setEnvRows] = useState<CredentialKvRow[]>([]);
  const [poolHeaderName, setPoolHeaderName] = useState("Authorization");
  const [poolValuePrefix, setPoolValuePrefix] = useState("Bearer ");
  const [poolEnvName, setPoolEnvName] = useState("MCP_API_KEY");
  const [poolSlots, setPoolSlots] = useState<CredentialPoolSlot[]>([]);
  const [showSecrets, setShowSecrets] = useState(false);
  const [hasCredentials, setHasCredentials] = useState(false);
  const [healthEnabled, setHealthEnabled] = useState(true);
  const [healthMode, setHealthMode] = useState("ping");
  const [healthToolName, setHealthToolName] = useState("");
  const [healthToolArgsText, setHealthToolArgsText] = useState("{}");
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

  useEffect(() => {
    if (!loading && activeTab === "properties" && initialFocus === "tools") {
      toolsSectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }, [loading, activeTab, initialFocus]);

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
        authTab,
        stdioAuthTab,
        bearerToken,
        headerRows: normalizeKvSnapshot(headerRows),
        envRows: normalizeKvSnapshot(envRows),
        poolHeaderName,
        poolValuePrefix,
        poolEnvName,
        poolSlots: normalizePoolSnapshot(poolSlots),
        healthEnabled,
        healthMode,
        healthToolName,
        healthToolArgsText,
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
      authTab,
      stdioAuthTab,
      bearerToken,
      headerRows,
      envRows,
      poolHeaderName,
      poolValuePrefix,
      poolEnvName,
      poolSlots,
      healthEnabled,
      healthMode,
      healthToolName,
      healthToolArgsText,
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
              credentials?: Record<string, unknown> | null;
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
          const creds =
            it.credentials && typeof it.credentials === "object" && !Array.isArray(it.credentials)
              ? it.credentials
              : null;
          const rawAuthType = typeof creds?.authType === "string" ? creds.authType : "";
          const loadedToken = typeof creds?.token === "string" ? creds.token : "";
          const loadedHeaders = recordToKvRows(creds?.headers);
          const loadedEnv = recordToKvRows(creds?.env);
          const loadedPoolSlots = normalizePoolSlots(creds?.slots);
          const loadedPoolHeader =
            typeof creds?.headerName === "string" && creds.headerName.trim()
              ? creds.headerName
              : "Authorization";
          const loadedPoolPrefix =
            typeof creds?.valuePrefix === "string"
              ? creds.valuePrefix
              : loadedPoolHeader.toLowerCase() === "authorization"
                ? "Bearer "
                : "";
          const loadedPoolEnv =
            typeof creds?.envName === "string" && creds.envName.trim()
              ? creds.envName
              : "MCP_API_KEY";
          const loadedAuthTab: HttpAuthTab =
            rawAuthType === "pool"
              ? "pool"
              : rawAuthType === "headers" || (rawAuthType === "" && loadedHeaders.length > 0)
                ? "headers"
                : "bearer";
          const loadedStdioAuthTab: StdioAuthTab = rawAuthType === "pool" ? "pool" : "env";
          setIsSystem(it.isSystem);
          setName(it.name);
          setSlug(it.slug);
          setIcon(it.icon || "mcp");
          setEnabled(it.enabled);
          setTransportType(it.transportType);
          setUrl(u);
          setCommand(cmd);
          setArgsText(args);
          setAuthTab(loadedAuthTab);
          setStdioAuthTab(loadedStdioAuthTab);
          setBearerToken(loadedToken);
          setHeaderRows(loadedHeaders);
          setEnvRows(loadedEnv);
          setPoolHeaderName(loadedPoolHeader);
          setPoolValuePrefix(loadedPoolPrefix);
          setPoolEnvName(loadedPoolEnv);
          setPoolSlots(loadedPoolSlots);
          setHasCredentials(it.hasCredentials);
          setHealthEnabled(it.healthEnabled);
          setHealthMode(it.healthMode || "ping");
          const loadedHealthToolName = it.healthToolName ?? "";
          const loadedHealthToolArgs = it.healthToolArgs
            ? JSON.stringify(it.healthToolArgs)
            : "{}";
          setHealthToolName(loadedHealthToolName);
          setHealthToolArgsText(loadedHealthToolArgs);
          setProtocolVersion(it.protocolVersion);
          setSyncedAt(it.syncedAt);
          setLastError(it.lastError);
          setTools(Array.isArray(it.tools) ? it.tools : []);
          setDerivedHooks(it.derivedHooks);
          setDerivedTags(it.derivedTags);
          setScripts(drafted);
          if (initialScriptId) {
            const idx = drafted.findIndex((s) => s.id === initialScriptId);
            if (idx >= 0) setActiveScriptIdx(idx);
          }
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
              authTab: loadedAuthTab,
              stdioAuthTab: loadedStdioAuthTab,
              bearerToken: loadedToken,
              headerRows: normalizeKvSnapshot(loadedHeaders),
              envRows: normalizeKvSnapshot(loadedEnv),
              poolHeaderName: loadedPoolHeader,
              poolValuePrefix: loadedPoolPrefix,
              poolEnvName: loadedPoolEnv,
              poolSlots: normalizePoolSnapshot(loadedPoolSlots),
              healthEnabled: it.healthEnabled,
              healthMode: it.healthMode || "ping",
              healthToolName: loadedHealthToolName,
              healthToolArgsText: loadedHealthToolArgs,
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

      let parsedHealthArgs: Record<string, unknown> | null = null;
      if (healthMode === "call_tool") {
        try {
          const parsed = JSON.parse(healthToolArgsText.trim() || "{}") as unknown;
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            parsedHealthArgs = parsed as Record<string, unknown>;
          }
        } catch {
          setErrorMsg(t("mcpGateway.servers.errHealthToolArgs"));
          setSaving(false);
          return;
        }
      }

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
        healthToolName: healthMode === "call_tool" ? healthToolName.trim() || null : null,
        healthToolArgs: parsedHealthArgs,
        scripts: toPayloadScripts(scripts),
      };
      if (transportType === "stdio") {
        if (stdioAuthTab === "pool") {
          const slots = serializePoolSlots(poolSlots);
          if (slots.length > 0) {
            body.credentials = {
              authType: "pool",
              envName: poolEnvName.trim() || "MCP_API_KEY",
              slots,
            };
          } else if (hasCredentials) {
            body.clearCredentials = true;
          }
        } else {
          const envObj = kvRowsToRecord(envRows, false);
          if (Object.keys(envObj).length > 0) {
            body.credentials = { authType: "env", env: envObj };
          } else if (hasCredentials) {
            body.clearCredentials = true;
          }
        }
      } else if (transportType === "streamable_http" || transportType === "sse") {
        if (authTab === "bearer") {
          if (bearerToken.trim()) {
            body.credentials = { authType: "bearer", token: bearerToken.trim() };
          } else if (hasCredentials) {
            body.clearCredentials = true;
          }
        } else if (authTab === "headers") {
          const headersObj = kvRowsToRecord(headerRows, true);
          if (Object.keys(headersObj).length > 0) {
            body.credentials = { authType: "headers", headers: headersObj };
          } else if (hasCredentials) {
            body.clearCredentials = true;
          }
        } else {
          const slots = serializePoolSlots(poolSlots);
          if (slots.length > 0) {
            body.credentials = {
              authType: "pool",
              headerName: poolHeaderName.trim() || "Authorization",
              valuePrefix: poolValuePrefix,
              slots,
            };
          } else if (hasCredentials) {
            body.clearCredentials = true;
          }
        }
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
        "mcpServer",
        csrfToken,
      );
      setValidation(res);
      if (res.ok) {
        if (Array.isArray(res.tags)) setDerivedTags(res.tags);
        if (Array.isArray(res.hooks)) setDerivedHooks(res.hooks);
      }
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
                  {!isSystem ? (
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
                  ) : null}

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

                {isSystem ? null : (
                  <section className="space-y-4 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="space-y-2">
                      <Label className="text-xs font-medium text-muted-foreground">
                        {t("mcpGateway.servers.transportLabel")}
                      </Label>
                      <div
                        role="tablist"
                        aria-label={t("mcpGateway.servers.transportLabel")}
                        className="grid grid-cols-3 gap-1 rounded-xl border border-border/80 bg-muted/40 p-1"
                      >
                        {(
                          [
                            ["streamable_http", t("mcpGateway.servers.optStreamable"), Globe],
                            ["sse", t("mcpGateway.servers.optSse"), Radio],
                            ["stdio", t("mcpGateway.servers.optStdio"), Terminal],
                          ] as const
                        ).map(([key, label, Icon]) => (
                          <button
                            key={key}
                            type="button"
                            role="tab"
                            aria-selected={transportType === key}
                            onClick={() => { setTransportType(key); }}
                            className={cn(
                              "inline-flex h-9 items-center justify-center gap-2 rounded-lg px-3 text-xs font-medium transition-all",
                              transportType === key
                                ? "bg-background text-foreground shadow-xs ring-1 ring-border/70"
                                : "text-muted-foreground hover:bg-background/50 hover:text-foreground",
                            )}
                          >
                            <Icon className="size-3.5 shrink-0" />
                            <span className="truncate">{label}</span>
                          </button>
                        ))}
                      </div>
                    </div>

                    {transportType === "stdio" ? (
                      <>
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-[2fr_3fr]">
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

                        <div className="space-y-2.5 border-t border-border/60 pt-3.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <Label className="text-xs font-medium text-muted-foreground">
                              {t("mcpGateway.servers.stdioEnvLabel")}
                            </Label>
                            <div
                              role="tablist"
                              aria-label={t("mcpGateway.servers.stdioEnvLabel")}
                              className="inline-flex h-8 items-center rounded-lg border border-border/80 bg-muted/40 p-0.5"
                            >
                              {(
                                [
                                  ["env", "Env"],
                                  ["pool", t("mcpGateway.servers.authTabPool")],
                                ] as const
                              ).map(([key, label]) => (
                                <button
                                  key={key}
                                  type="button"
                                  role="tab"
                                  aria-selected={stdioAuthTab === key}
                                  onClick={() => { setStdioAuthTab(key); }}
                                  className={cn(
                                    "inline-flex h-6.5 items-center rounded-md px-2.5 text-xs font-medium transition-all",
                                    stdioAuthTab === key
                                      ? "bg-background text-foreground shadow-xs"
                                      : "text-muted-foreground hover:text-foreground",
                                  )}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                          </div>
                          {stdioAuthTab === "env" ? (
                            <CredentialKvEditor
                              rows={envRows}
                              showSecrets={showSecrets}
                              onToggleSecrets={() => { setShowSecrets((v) => !v); }}
                              showSecretsLabel={t("mcpGateway.servers.showSecrets")}
                              hideSecretsLabel={t("mcpGateway.servers.hideSecrets")}
                              keyPlaceholder={t("mcpGateway.servers.envKeyPlaceholder")}
                              valuePlaceholder={t("mcpGateway.servers.secretValuePlaceholder")}
                              addLabel={t("mcpGateway.servers.addEnvBtn")}
                              deleteAriaLabel={t("mcpGateway.common.delete")}
                              onChangeRows={setEnvRows}
                            />
                          ) : (
                            <CredentialPoolEditor
                              mode="stdio"
                              targetName={poolEnvName}
                              valuePrefix=""
                              slots={poolSlots}
                              showSecrets={showSecrets}
                              onToggleSecrets={() => { setShowSecrets((v) => !v); }}
                              onChangeTargetName={setPoolEnvName}
                              onChangeValuePrefix={() => {}}
                              onChangeSlots={setPoolSlots}
                              labels={{
                                targetPlaceholder: t("mcpGateway.servers.envKeyPlaceholder"),
                                prefixPlaceholder: "",
                                slotIdPlaceholder: t("mcpGateway.servers.poolSlotIdPlaceholder"),
                                secretPlaceholder: t("mcpGateway.servers.secretValuePlaceholder"),
                                addSlot: t("mcpGateway.servers.addPoolSlotBtn"),
                                showSecrets: t("mcpGateway.servers.showSecrets"),
                                hideSecrets: t("mcpGateway.servers.hideSecrets"),
                                deleteAria: t("mcpGateway.common.delete"),
                              }}
                            />
                          )}
                        </div>
                      </>
                    ) : (
                      <>
                        <div className="space-y-1.5">
                          <Label className="text-xs font-medium text-muted-foreground">
                            {transportType === "sse" ? "SSE URL" : "URL"}
                          </Label>
                          <Input
                            className="mono h-9 bg-background/85 text-xs"
                            value={url}
                            onChange={(e) => { setUrl(e.target.value); }}
                            placeholder={transportType === "sse" ? "https://example.com/sse" : "https://api.githubcopilot.com/mcp/"}
                          />
                        </div>

                        <div className="space-y-2.5 border-t border-border/60 pt-3.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <Label className="text-xs font-medium text-muted-foreground">
                              {t("mcpGateway.servers.authLabel")}
                            </Label>
                            <div
                              role="tablist"
                              aria-label={t("mcpGateway.servers.authLabel")}
                              className="inline-flex h-8 items-center rounded-lg border border-border/80 bg-muted/40 p-0.5"
                            >
                              {(
                                [
                                  ["bearer", t("mcpGateway.servers.authTabBearer")],
                                  ["headers", t("mcpGateway.servers.authTabHeaders")],
                                  ["pool", t("mcpGateway.servers.authTabPool")],
                                ] as const
                              ).map(([key, label]) => (
                                <button
                                  key={key}
                                  type="button"
                                  role="tab"
                                  aria-selected={authTab === key}
                                  onClick={() => { setAuthTab(key); }}
                                  className={cn(
                                    "inline-flex h-6.5 items-center rounded-md px-2.5 text-xs font-medium transition-all",
                                    authTab === key
                                      ? "bg-background text-foreground shadow-xs"
                                      : "text-muted-foreground hover:text-foreground",
                                  )}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                          </div>

                          {authTab === "bearer" ? (
                            <div className="relative">
                              <Input
                                type={showSecrets ? "text" : "password"}
                                className="mono h-9 bg-background/85 pr-9 text-xs"
                                value={bearerToken}
                                onChange={(e) => { setBearerToken(e.target.value); }}
                                placeholder={t("mcpGateway.servers.bearerPlaceholderNew")}
                              />
                              <button
                                type="button"
                                tabIndex={-1}
                                aria-label={showSecrets ? t("mcpGateway.servers.hideSecrets") : t("mcpGateway.servers.showSecrets")}
                                onClick={() => { setShowSecrets((v) => !v); }}
                                className="absolute inset-y-0 end-0 flex w-8 items-center justify-center text-muted-foreground transition-colors hover:text-foreground"
                              >
                                {showSecrets ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                              </button>
                            </div>
                          ) : authTab === "headers" ? (
                            <CredentialKvEditor
                              rows={headerRows}
                              showSecrets={showSecrets}
                              onToggleSecrets={() => { setShowSecrets((v) => !v); }}
                              showSecretsLabel={t("mcpGateway.servers.showSecrets")}
                              hideSecretsLabel={t("mcpGateway.servers.hideSecrets")}
                              keyPlaceholder={t("mcpGateway.servers.headerKeyPlaceholder")}
                              valuePlaceholder={t("mcpGateway.servers.secretValuePlaceholder")}
                              addLabel={t("mcpGateway.servers.addHeaderBtn")}
                              deleteAriaLabel={t("mcpGateway.common.delete")}
                              onChangeRows={setHeaderRows}
                            />
                          ) : (
                            <CredentialPoolEditor
                              mode="http"
                              targetName={poolHeaderName}
                              valuePrefix={poolValuePrefix}
                              slots={poolSlots}
                              showSecrets={showSecrets}
                              onToggleSecrets={() => { setShowSecrets((v) => !v); }}
                              onChangeTargetName={setPoolHeaderName}
                              onChangeValuePrefix={setPoolValuePrefix}
                              onChangeSlots={setPoolSlots}
                              labels={{
                                targetPlaceholder: t("mcpGateway.servers.poolHeaderPlaceholder"),
                                prefixPlaceholder: t("mcpGateway.servers.poolPrefixPlaceholder"),
                                slotIdPlaceholder: t("mcpGateway.servers.poolSlotIdPlaceholder"),
                                secretPlaceholder: t("mcpGateway.servers.secretValuePlaceholder"),
                                addSlot: t("mcpGateway.servers.addPoolSlotBtn"),
                                showSecrets: t("mcpGateway.servers.showSecrets"),
                                hideSecrets: t("mcpGateway.servers.hideSecrets"),
                                deleteAria: t("mcpGateway.common.delete"),
                              }}
                            />
                          )}
                        </div>
                      </>
                    )}
                  </section>
                )}

                {mode === "edit" ? (
                  <section
                    ref={toolsSectionRef}
                    className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4"
                  >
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
                        <RefreshCw className={cn("size-3", testing && "animate-spin")} />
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

                    <div className="space-y-3 border-t border-border/60 pt-3">
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                          <HeartPulse className="size-4" />
                          <span>{t("mcpGateway.servers.healthLabel")}</span>
                          <Select value={healthMode} onValueChange={setHealthMode}>
                            <SelectTrigger className="h-7 w-36 text-xs">
                              <SelectValue />
                            </SelectTrigger>
                            <SelectContent>
                              <SelectItem value="ping">ping</SelectItem>
                              <SelectItem value="list_tools">tools/list</SelectItem>
                              <SelectItem value="call_tool">tools/call</SelectItem>
                            </SelectContent>
                          </Select>
                          {syncedAt ? (
                            <span className="mono text-[11px]">
                              {t("mcpGateway.servers.syncedAt", { time: formatShortDateTime(syncedAt) })}
                            </span>
                          ) : null}
                        </div>
                        <Switch checked={healthEnabled} onCheckedChange={setHealthEnabled} />
                      </div>
                      {healthEnabled && healthMode === "call_tool" ? (
                        <div className="grid gap-2 sm:grid-cols-2">
                          <Input
                            className="mono h-8 bg-background/85 text-xs"
                            value={healthToolName}
                            onChange={(e) => { setHealthToolName(e.target.value); }}
                            placeholder={t("mcpGateway.servers.healthToolNamePlaceholder")}
                          />
                          <Input
                            className="mono h-8 bg-background/85 text-xs"
                            value={healthToolArgsText}
                            onChange={(e) => { setHealthToolArgsText(e.target.value); }}
                            placeholder='{"arg":"value"}'
                          />
                        </div>
                      ) : null}
                    </div>
                  </section>
                ) : null}

                {mode === "edit" && !isSystem ? (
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

                {!isSystem ? (
                  <EntityScriptsInspectorSection
                    scope="mcpServer"
                    entityId={serverId}
                    entityDraft={{ id: serverId, slug, name, icon, enabled }}
                    scripts={scripts}
                    mode={mode}
                    onUpdateScript={(idx, patch) => {
                      setScripts((prev) =>
                        prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)),
                      );
                    }}
                    onEditScript={(idx) => {
                      setActiveScriptIdx(idx);
                      setActiveTab("scripts");
                    }}
                  />
                ) : null}
              </div>
            </div>
          ) : (
            <McpScriptsPane
              kind="mcpServer"
              entityId={serverId}
              entityDraft={{ id: serverId, slug, name, icon, enabled }}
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
  initialTab = "properties",
  initialScriptId,
  onSaved,
  onClose,
}: {
  mode: "create" | "edit";
  endpointId?: string;
  initialTab?: McpEditorTab;
  initialScriptId?: string;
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

  const [isSystem, setIsSystem] = useState(false);
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [icon, setIcon] = useState("mcp");
  const [enabled, setEnabled] = useState(true);
  const [apiKey, setApiKey] = useState(() =>
    mode === "create" ? generateMcpEndpointKey() : "",
  );
  const [allowQueryToken, setAllowQueryToken] = useState(false);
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
        scripts: isSystem ? [] : toPayloadScripts(scripts),
      }),
    [name, slug, icon, enabled, apiKey, allowQueryToken, scripts, isSystem],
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
              isSystem?: boolean;
              apiKey: string;
              allowQueryToken: boolean;
              derivedHooks: string[];
              derivedTags: string[];
              scripts: ScriptItem[];
            };
          } | null,
        ) => {
          if (!d?.item) return;
          const it = d.item;
          const sys = Boolean(it.isSystem);
          const drafted = sys ? [] : toScriptDrafts(it.scripts);
          const resolvedIcon = it.icon || (sys ? "system" : "mcp");
          setIsSystem(sys);
          if (sys) setActiveTab("properties");
          setName(it.name);
          setSlug(it.slug);
          setIcon(resolvedIcon);
          setEnabled(it.enabled);
          setApiKey(it.apiKey || "");
          setAllowQueryToken(it.allowQueryToken);
          setDerivedHooks(sys ? [] : it.derivedHooks);
          setDerivedTags(sys ? [] : it.derivedTags);
          setScripts(drafted);
          if (!sys && initialScriptId) {
            const idx = drafted.findIndex((s) => s.id === initialScriptId);
            if (idx >= 0) setActiveScriptIdx(idx);
          }
          setInitialSnapshot(
            JSON.stringify({
              name: it.name,
              slug: it.slug,
              icon: resolvedIcon,
              enabled: it.enabled,
              apiKey: it.apiKey || "",
              allowQueryToken: it.allowQueryToken,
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
          icon: icon.trim() || (isSystem ? "system" : "mcp"),
          enabled,
          ...(apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
          allowQueryToken,
          ...(isSystem ? {} : { scripts: toPayloadScripts(scripts) }),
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
      setApiKey(generateMcpEndpointKey());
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
    if (!endpointId || isSystem) return;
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
        "mcpEndpoint",
        csrfToken,
      );
      setValidation(res);
      if (res.ok) {
        if (Array.isArray(res.tags)) setDerivedTags(res.tags);
        if (Array.isArray(res.hooks)) setDerivedHooks(res.hooks);
      }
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
                  {!isSystem ? (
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
                  ) : null}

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
          ) : mode === "create" || isSystem || activeTab === "properties" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              <div className="mx-auto w-full max-w-3xl space-y-4">
                <IdentityCapsule
                  icon={icon}
                  name={name}
                  slug={slug}
                  namePlaceholder={t("mcpGateway.endpoints.namePlaceholder")}
                  slugPlaceholder={t("mcpGateway.endpoints.slugPlaceholder")}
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
                        <span>{t("mcpGateway.endpoints.builtinTitle")}</span>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        {t("mcpGateway.endpoints.builtinDesc")}
                      </p>
                    </div>
                    <Button variant="outline" size="sm" asChild>
                      <Link to="/settings/mcp">
                        <Settings2 className="size-3.5" />
                        {t("mcpGateway.servers.actionAdminSettings")}
                      </Link>
                    </Button>
                  </section>
                ) : null}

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

                {mode === "edit" && !isSystem ? (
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

                {!isSystem ? (
                  <EntityScriptsInspectorSection
                    scope="mcpEndpoint"
                    entityId={endpointId}
                    entityDraft={{ id: endpointId, slug, name, icon, enabled }}
                    scripts={scripts}
                    mode={mode}
                    onUpdateScript={(idx, patch) => {
                      setScripts((prev) =>
                        prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)),
                      );
                    }}
                    onEditScript={(idx) => {
                      setActiveScriptIdx(idx);
                      setActiveTab("scripts");
                    }}
                  />
                ) : null}
              </div>
            </div>
          ) : (
            <McpScriptsPane
              kind="mcpEndpoint"
              entityId={endpointId}
              entityDraft={{ id: endpointId, slug, name, icon, enabled }}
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

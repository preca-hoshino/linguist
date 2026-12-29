import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import {
  Activity,
  Coins,
  ExternalLink,
  KeyRound,
  Plug,
  RefreshCw,
  Save,
  ScrollText,
  Server,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { ContentSection } from "../components/content-section";
import { fetchMcpMetrics, type McpMetrics } from "./api";

type DomainAccess = "off" | "read" | "write";

type DomainAccessKey =
  | "modelCatalogAccess"
  | "mcpCatalogAccess"
  | "modelTelemetryAccess"
  | "mcpTelemetryAccess"
  | "coreMonitoringAccess"
  | "billingAccess";

interface AdminSettings {
  enabled: boolean;
  allowDestructiveOperations: boolean;
  allowCodeMode: boolean;
  modelCatalogAccess: DomainAccess;
  mcpCatalogAccess: DomainAccess;
  modelTelemetryAccess: DomainAccess;
  mcpTelemetryAccess: DomainAccess;
  coreMonitoringAccess: DomainAccess;
  billingAccess: DomainAccess;
  modelSecretRead: boolean;
  modelSecretWrite: boolean;
  mcpSecretRead: boolean;
  mcpSecretWrite: boolean;
  maxConcurrency: number;
  cpuTimeoutMs: number;
  wallTimeoutMs: number;
  memoryLimitMb: number;
  loopIterationLimit: number;
  maxApiCalls: number;
  maxOutputChars: number;
}


interface BuiltinEndpoint {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  allowQueryToken: boolean;
}

interface BoundEndpoint {
  id: string;
  slug: string;
  name: string;
  enabled: boolean;
  readOnlyOnly: boolean;
}

const SCOPE_GROUPS = [
  {
    id: "core",
    titleKey: "settings.mcp.scopeGroupCore",
    icon: Activity,
    items: [
      {
        accessKey: "coreMonitoringAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeCoreMonitoring",
        descKey: "settings.mcp.scopeCoreMonitoringDesc",
        icon: Activity,
      },
      {
        accessKey: "billingAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeBilling",
        descKey: "settings.mcp.scopeBillingDesc",
        icon: Coins,
      },
    ],
  },
  {
    id: "model-gateway",
    titleKey: "nav.groups.modelGateway",
    icon: Server,
    items: [
      {
        accessKey: "modelCatalogAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeModelCatalog",
        descKey: "settings.mcp.scopeModelCatalogDesc",
        icon: Server,
        secrets: {
          readKey: "modelSecretRead" as const,
          writeKey: "modelSecretWrite" as const,
          labelKey: "settings.mcp.secretModelKeys",
        },
      },
      {
        accessKey: "modelTelemetryAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeModelTelemetry",
        descKey: "settings.mcp.scopeModelTelemetryDesc",
        icon: ScrollText,
      },
    ],
  },
  {
    id: "mcp-gateway",
    titleKey: "nav.groups.mcpGateway",
    icon: Plug,
    items: [
      {
        accessKey: "mcpCatalogAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeMcpCatalog",
        descKey: "settings.mcp.scopeMcpCatalogDesc",
        icon: Plug,
        secrets: {
          readKey: "mcpSecretRead" as const,
          writeKey: "mcpSecretWrite" as const,
          labelKey: "settings.mcp.secretMcpKeys",
        },
      },
      {
        accessKey: "mcpTelemetryAccess" as DomainAccessKey,
        labelKey: "settings.mcp.scopeMcpTelemetry",
        descKey: "settings.mcp.scopeMcpTelemetryDesc",
        icon: ScrollText,
      },
    ],
  },
] as const;

const ACCESS_LEVELS: readonly DomainAccess[] = ["off", "read", "write"];

function domainAccess(value: unknown): DomainAccess {
  return value === "off" || value === "read" || value === "write" ? value : "write";
}

export function McpSettings() {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const [settings, setSettings] = useState<AdminSettings | null>(null);
  const [builtinEndpoint, setBuiltinEndpoint] = useState<BuiltinEndpoint | null>(null);
  const [boundEndpoints, setBoundEndpoints] = useState<BoundEndpoint[]>([]);
  const [saving, setSaving] = useState(false);
  const [metrics, setMetrics] = useState<McpMetrics | null>(null);
  const [metricsLoading, setMetricsLoading] = useState(false);

  const load = useCallback(async () => {
    const res = await fetch("/api/v1/mcp-admin/settings", { credentials: "same-origin" });
    if (res.ok) {
      const data = (await res.json()) as {
        settings: AdminSettings;
        builtinEndpoint?: BuiltinEndpoint | null;
        boundEndpoints: BoundEndpoint[];
      };
      setSettings(data.settings);
      setBuiltinEndpoint(data.builtinEndpoint ?? null);
      setBoundEndpoints(data.boundEndpoints);
    }
  }, []);

  const loadMetrics = useCallback(async () => {
    setMetricsLoading(true);
    try {
      setMetrics(await fetchMcpMetrics());
    } catch {
      setMetrics(null);
    } finally {
      setMetricsLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    void loadMetrics();
  }, [load, loadMetrics]);

  const handleSave = async () => {
    if (!settings) return;
    setSaving(true);
    try {
      const res = await fetch("/api/v1/mcp-admin/settings", {
        method: "PUT",
        credentials: "same-origin",
        headers: {
          "content-type": "application/json",
          "x-csrf-token": csrfToken,
        },
        body: JSON.stringify(settings),
      });
      if (!res.ok) {
        toast.error(t("settings.mcp.toastSaveErr"));
        return;
      }
      toast.success(t("settings.mcp.toastSaved"));
    } finally {
      setSaving(false);
    }
  };

  return (
    <ContentSection title={t("settings.mcp.title")} desc={t("settings.mcp.desc")} wide>
      <div className="space-y-5">
        {settings ? (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void handleSave();
            }}
            className="space-y-5"
          >
            <Card>
              <CardHeader>
                <CardTitle className="text-base">{t("settings.mcp.scopesTitle")}</CardTitle>
                <CardDescription className="text-xs">
                  {t("settings.mcp.scopesDesc")}
                </CardDescription>
              </CardHeader>
              <CardContent className="space-y-6">
                {SCOPE_GROUPS.map((group) => {
                  const GroupIcon = group.icon;
                  return (
                    <div key={group.id} className="space-y-2">
                      <div className="flex items-center gap-2 text-xs font-medium text-muted-foreground">
                        <GroupIcon className="size-3.5 shrink-0" />
                        <span>{t(group.titleKey)}</span>
                      </div>
                      <div className="divide-y divide-border/70 rounded-xl border border-border/80">
                        {group.items.map((item) => {
                          const ItemIcon = item.icon;
                          const level = domainAccess(settings[item.accessKey]);
                          const secrets = "secrets" in item ? item.secrets : undefined;
                          return (
                            <div key={item.accessKey}>
                              <div className="flex flex-col gap-2.5 px-3.5 py-3 sm:flex-row sm:items-center sm:justify-between sm:gap-3">
                                <div className="flex min-w-0 flex-1 items-center gap-3">
                                  <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted/60 text-muted-foreground">
                                    <ItemIcon className="size-4" />
                                  </span>
                                  <div className="min-w-0 space-y-0.5">
                                    <Label className="text-sm font-medium">{t(item.labelKey)}</Label>
                                    <p className="text-xs text-muted-foreground">{t(item.descKey)}</p>
                                  </div>
                                </div>
                                <div
                                  role="radiogroup"
                                  aria-label={t("settings.mcp.accessLevelAria", { name: t(item.labelKey) })}
                                  className="inline-flex shrink-0 items-center gap-0.5 rounded-lg bg-muted/50 p-0.5"
                                >
                                  {ACCESS_LEVELS.map((option) => {
                                    const active = level === option;
                                    return (
                                      <button
                                        key={option}
                                        type="button"
                                        role="radio"
                                        aria-checked={active}
                                        onClick={() => {
                                          setSettings({
                                            ...settings,
                                            [item.accessKey]: option,
                                            ...(option === "write" || !("secrets" in item)
                                              ? {}
                                              : { [item.secrets.writeKey]: false }),
                                          });
                                        }}
                                        className={
                                          "h-7 rounded-md px-2.5 text-xs font-medium whitespace-nowrap transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none " +
                                          (active
                                            ? "bg-background text-foreground shadow-xs"
                                            : "text-muted-foreground hover:text-foreground")
                                        }
                                      >
                                        {t(`settings.mcp.accessLevel.${option}`)}
                                      </button>
                                    );
                                  })}
                                </div>
                              </div>
                              {secrets && level !== "off" ? (
                                <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-t border-border/50 bg-muted/20 px-3.5 py-2.5 sm:ps-[3.25rem]">
                                  <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                                    <KeyRound className="size-3.5 shrink-0" />
                                    <span>{t(secrets.labelKey)}</span>
                                  </div>
                                  <label className="ms-auto flex cursor-pointer items-center gap-2 text-xs select-none">
                                    <span className="text-muted-foreground">{t("settings.mcp.secretRead")}</span>
                                    <Switch
                                      size="sm"
                                      checked={settings[secrets.readKey]}
                                      onCheckedChange={(checked) => {
                                        setSettings({ ...settings, [secrets.readKey]: checked });
                                      }}
                                    />
                                  </label>
                                  <label className="flex cursor-pointer items-center gap-2 text-xs select-none">
                                    <span className="text-muted-foreground">{t("settings.mcp.secretWrite")}</span>
                                    <Switch
                                      size="sm"
                                      disabled={level !== "write"}
                                      checked={level === "write" && settings[secrets.writeKey]}
                                      onCheckedChange={(checked) => {
                                        setSettings({ ...settings, [secrets.writeKey]: checked });
                                      }}
                                    />
                                  </label>
                                </div>
                              ) : null}
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle className="text-base">{t("settings.mcp.miscTitle")}</CardTitle>
                <CardDescription className="text-xs">
                  {t("settings.mcp.miscDesc")}
                </CardDescription>
              </CardHeader>
              <CardContent className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <div className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <Label>{t("settings.mcp.enableEngine")}</Label>
                    <p className="text-xs text-muted-foreground">
                      {t("settings.mcp.enableEngineDesc")}
                    </p>
                  </div>
                  <Switch
                    checked={settings.enabled}
                    onCheckedChange={(v) => {
                      setSettings({ ...settings, enabled: v });
                    }}
                  />
                </div>

                <div className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <Label>{t("settings.mcp.allowDestructive")}</Label>
                    <p className="text-xs text-muted-foreground">
                      {t("settings.mcp.allowDestructiveDesc")}
                    </p>
                  </div>
                  <Switch
                    checked={settings.allowDestructiveOperations}
                    onCheckedChange={(v) => {
                      setSettings({ ...settings, allowDestructiveOperations: v });
                    }}
                  />
                </div>

                <div className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <Label>{t("settings.mcp.allowCodeMode")}</Label>
                    <p className="text-xs text-muted-foreground">
                      {t("settings.mcp.allowCodeModeDesc")}
                    </p>
                  </div>
                  <Switch
                    checked={settings.allowCodeMode}
                    onCheckedChange={(v) => {
                      setSettings({ ...settings, allowCodeMode: v });
                    }}
                  />
                </div>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle className="text-base">{t("settings.mcp.sandboxTitle")}</CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-6">
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.maxConcurrency")}</Label>
                    <Input
                      type="number"
                      value={settings.maxConcurrency}
                      onChange={(e) => {
                        setSettings({ ...settings, maxConcurrency: Number(e.target.value) });
                      }}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.cpuTimeoutMs")}</Label>
                    <Input
                      type="number"
                      value={settings.cpuTimeoutMs}
                      onChange={(e) => {
                        setSettings({ ...settings, cpuTimeoutMs: Number(e.target.value) });
                      }}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.totalTimeoutMs")}</Label>
                    <Input
                      type="number"
                      value={settings.wallTimeoutMs}
                      onChange={(e) => {
                        setSettings({ ...settings, wallTimeoutMs: Number(e.target.value) });
                      }}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.memoryLimitMib")}</Label>
                    <Input
                      type="number"
                      value={settings.memoryLimitMb}
                      onChange={(e) => {
                        setSettings({ ...settings, memoryLimitMb: Number(e.target.value) });
                      }}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.maxApiCalls")}</Label>
                    <Input
                      type="number"
                      value={settings.maxApiCalls}
                      onChange={(e) => {
                        setSettings({ ...settings, maxApiCalls: Number(e.target.value) });
                      }}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label className="text-xs">{t("settings.mcp.maxOutputChars")}</Label>
                    <Input
                      type="number"
                      value={settings.maxOutputChars}
                      onChange={(e) => {
                        setSettings({ ...settings, maxOutputChars: Number(e.target.value) });
                      }}
                    />
                  </div>
                </div>

                <Button type="submit" disabled={saving}>
                  <Save className="size-4" />
                  {saving ? t("settings.mcp.saving") : t("settings.mcp.saveBtn")}
                </Button>
              </CardContent>
            </Card>
          </form>
        ) : null}

        <Card>
          <CardHeader>
            <CardTitle className="text-base">{t("settings.mcp.quickPromptTitle")}</CardTitle>
            <CardDescription className="text-xs">
              {t("settings.mcp.quickPromptDesc")}
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-wrap items-start justify-between gap-3">
            <pre className="min-w-0 flex-1 whitespace-pre-wrap rounded-md bg-muted px-3 py-2 text-xs">
              {t("settings.mcp.quickPromptBody")}
            </pre>
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                void navigator.clipboard
                  .writeText(t("settings.mcp.quickPromptBody"))
                  .then(() => toast.success(t("settings.mcp.quickPromptCopied")));
              }}
            >
              {t("settings.mcp.quickPromptCopy")}
            </Button>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between">
            <div>
              <CardTitle className="text-base">{t("settings.mcp.metricsTitle")}</CardTitle>
              <CardDescription className="text-xs">
                {t("settings.mcp.metricsDesc")}
              </CardDescription>
            </div>
            <Button variant="outline" size="sm" onClick={() => void loadMetrics()} disabled={metricsLoading}>
              <RefreshCw className="size-3.5" />
              {t("settings.mcp.metricsRefresh")}
            </Button>
          </CardHeader>
          <CardContent className="space-y-4">
            {metrics && metrics.summary.calls > 0 ? (
              <>
                <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
                  {[
                    [t("settings.mcp.metricsCalls"), String(metrics.summary.calls)],
                    [t("settings.mcp.metricsErrors"), String(metrics.summary.errors)],
                    [
                      t("settings.mcp.metricsErrorRate"),
                      `${(metrics.summary.errorRate * 100).toFixed(1)}%`,
                    ],
                    [
                      t("settings.mcp.metricsEmptySearches"),
                      String(metrics.summary.emptySearches),
                    ],
                    [
                      t("settings.mcp.metricsTruncated"),
                      String(metrics.summary.truncated),
                    ],
                    [
                      t("settings.mcp.metricsAvgDuration"),
                      `${metrics.summary.avgDurationMs} ms`,
                    ],
                    [
                      t("settings.mcp.metricsAvgResult"),
                      `${metrics.summary.avgResultBytes} B`,
                    ],
                  ].map(([label, value]) => (
                    <div key={label} className="rounded-lg border px-3 py-2">
                      <div className="text-xs text-muted-foreground">{label}</div>
                      <div className="text-lg font-semibold">{value}</div>
                    </div>
                  ))}
                </div>
                <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                  <div className="space-y-2">
                    <div className="text-xs font-medium text-muted-foreground">
                      {t("settings.mcp.metricsTopOperations")}
                    </div>
                    <div className="space-y-1">
                      {Object.entries(metrics.operations)
                        .slice(0, 8)
                        .map(([op, count]) => (
                          <div key={op} className="flex justify-between text-xs">
                            <span className="mono truncate">{op}</span>
                            <span className="text-muted-foreground">{count}</span>
                          </div>
                        ))}
                    </div>
                  </div>
                  <div className="space-y-2">
                    <div className="text-xs font-medium text-muted-foreground">
                      {t("settings.mcp.metricsErrorCodes")}
                    </div>
                    <div className="space-y-1">
                      {Object.entries(metrics.errorsByCode)
                        .slice(0, 8)
                        .map(([code, count]) => (
                          <div key={code} className="flex justify-between text-xs">
                            <span className="mono truncate">{code}</span>
                            <span className="text-muted-foreground">{count}</span>
                          </div>
                        ))}
                    </div>
                  </div>
                </div>
                <div className="space-y-1">
                  <div className="text-xs font-medium text-muted-foreground">
                    {t("settings.mcp.metricsHourly")}
                  </div>
                  <div className="flex h-16 items-end gap-1">
                    {metrics.hourly.map((bucket) => {
                      const maxCalls = Math.max(
                        1,
                        ...metrics.hourly.map((item) => item.calls),
                      );
                      return (
                        <div
                          key={bucket.hour}
                          title={`${bucket.hour}: ${bucket.calls} calls, ${bucket.errors} errors`}
                          className={`flex-1 rounded-sm ${bucket.errors > 0 ? "bg-destructive/70" : "bg-primary/60"}`}
                          style={{
                            height: `${Math.max(2, (bucket.calls / maxCalls) * 100)}%`,
                          }}
                        />
                      );
                    })}
                  </div>
                </div>
              </>
            ) : (
              <p className="text-xs text-muted-foreground">{t("settings.mcp.metricsNoData")}</p>
            )}
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between">
            <CardTitle className="text-base">{t("settings.mcp.boundTitle")}</CardTitle>
            <Button variant="outline" size="sm" asChild>
              <Link to="/mcp-endpoints">
                {t("settings.mcp.manageEndpoints")} <ExternalLink className="ml-1 size-3.5" />
              </Link>
            </Button>
          </CardHeader>
          <CardContent className="space-y-3">
            {builtinEndpoint ? (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-emerald-500/35 bg-emerald-500/5 px-3 py-2.5 text-sm">
                <div>
                  <span className="font-medium">{builtinEndpoint.name}</span>{" "}
                  <span className="mono text-xs text-muted-foreground">/mcp/{builtinEndpoint.slug}</span>
                </div>
                <div className="flex items-center gap-2">
                  <Badge variant={builtinEndpoint.enabled ? "secondary" : "outline"}>
                    {builtinEndpoint.enabled ? t("common.enabled") : t("common.disabled")}
                  </Badge>
                  <Button variant="outline" size="sm" asChild>
                    <Link to={`/mcp-endpoints?edit=${encodeURIComponent(builtinEndpoint.id)}`}>
                      {t("settings.mcp.configureEndpointBtn")}
                    </Link>
                  </Button>
                </div>
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">{t("settings.mcp.noBindings")}</p>
            )}

            {boundEndpoints.length > 0 ? (
              <div className="space-y-2 border-t pt-2.5">
                {boundEndpoints.map((ep) => (
                  <div
                    key={ep.id}
                    className="flex items-center justify-between rounded border px-3 py-2 text-sm"
                  >
                    <div>
                      <span className="font-medium">{ep.name}</span>{" "}
                      <span className="mono text-xs text-muted-foreground">/mcp/{ep.slug}</span>
                    </div>
                    <div className="flex items-center gap-2">
                      {ep.readOnlyOnly ? (
                        <Badge variant="outline">{t("settings.mcp.readOnlyBadge")}</Badge>
                      ) : null}
                      <Badge variant={ep.enabled ? "secondary" : "outline"}>
                        {ep.enabled ? t("common.enabled") : t("common.disabled")}
                      </Badge>
                    </div>
                  </div>
                ))}
              </div>
            ) : null}
          </CardContent>
        </Card>
      </div>
    </ContentSection>
  );
}

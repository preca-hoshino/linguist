import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { ExternalLink, RefreshCw, Save } from "lucide-react";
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

interface AdminSettings {
  enabled: boolean;
  redactSecrets: boolean;
  allowWriteOperations: boolean;
  allowDestructiveOperations: boolean;
  allowCodeMode: boolean;
  allowModelCatalog: boolean;
  allowMcpCatalog: boolean;
  allowModelTelemetry: boolean;
  allowMcpTelemetry: boolean;
  allowCoreMonitoring: boolean;
  allowBilling: boolean;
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
    items: [
      {
        key: "allowCoreMonitoring",
        labelKey: "settings.mcp.scopeCoreMonitoring",
        descKey: "settings.mcp.scopeCoreMonitoringDesc",
      },
      {
        key: "allowBilling",
        labelKey: "settings.mcp.scopeBilling",
        descKey: "settings.mcp.scopeBillingDesc",
      },
    ],
  },
  {
    id: "model-gateway",
    titleKey: "nav.groups.modelGateway",
    items: [
      {
        key: "allowModelCatalog",
        labelKey: "settings.mcp.scopeModelCatalog",
        descKey: "settings.mcp.scopeModelCatalogDesc",
      },
      {
        key: "allowModelTelemetry",
        labelKey: "settings.mcp.scopeModelTelemetry",
        descKey: "settings.mcp.scopeModelTelemetryDesc",
      },
    ],
  },
  {
    id: "mcp-gateway",
    titleKey: "nav.groups.mcpGateway",
    items: [
      {
        key: "allowMcpCatalog",
        labelKey: "settings.mcp.scopeMcpCatalog",
        descKey: "settings.mcp.scopeMcpCatalogDesc",
      },
      {
        key: "allowMcpTelemetry",
        labelKey: "settings.mcp.scopeMcpTelemetry",
        descKey: "settings.mcp.scopeMcpTelemetryDesc",
      },
    ],
  },
] as const;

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
              <CardContent className="grid grid-cols-1 gap-4 lg:grid-cols-3">
                {SCOPE_GROUPS.map((group) => (
                  <div key={group.id} className="space-y-2.5">
                    <div className="px-0.5 text-xs font-medium text-muted-foreground">
                      {t(group.titleKey)}
                    </div>
                    <div className="space-y-2">
                      {group.items.map(({ key, labelKey, descKey }) => (
                        <div
                          key={key}
                          className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2.5"
                        >
                          <div className="min-w-0 space-y-0.5">
                            <Label className="text-sm">{t(labelKey)}</Label>
                            <p className="text-xs text-muted-foreground">{t(descKey)}</p>
                          </div>
                          <Switch
                            checked={settings[key]}
                            onCheckedChange={(v) => {
                              setSettings({ ...settings, [key]: v });
                            }}
                          />
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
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
                    <Label>{t("settings.mcp.redactSecrets")}</Label>
                    <p className="text-xs text-muted-foreground">
                      {t("settings.mcp.redactSecretsDesc")}
                    </p>
                  </div>
                  <Switch
                    checked={settings.redactSecrets}
                    onCheckedChange={(v) => {
                      setSettings({ ...settings, redactSecrets: v });
                    }}
                  />
                </div>

                <div className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <Label>{t("settings.mcp.allowWrites")}</Label>
                    <p className="text-xs text-muted-foreground">
                      {t("settings.mcp.allowWritesDesc")}
                    </p>
                  </div>
                  <Switch
                    checked={settings.allowWriteOperations}
                    onCheckedChange={(v) => {
                      setSettings({
                        ...settings,
                        allowWriteOperations: v,
                        allowDestructiveOperations: v ? settings.allowDestructiveOperations : false,
                      });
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
                    disabled={!settings.allowWriteOperations}
                    checked={settings.allowWriteOperations && settings.allowDestructiveOperations}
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

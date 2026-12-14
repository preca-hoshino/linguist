import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { ExternalLink, Save } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { ContentSection } from "../components/content-section";

interface AdminSettings {
  enabled: boolean;
  redactSecrets: boolean;
  allowWriteOperations: boolean;
  maxConcurrency: number;
  cpuTimeoutMs: number;
  wallTimeoutMs: number;
  memoryLimitMb: number;
  loopIterationLimit: number;
  maxApiCalls: number;
  maxOutputChars: number;
}

interface BoundEndpoint {
  id: string;
  slug: string;
  name: string;
  enabled: boolean;
  readOnlyOnly: boolean;
}

export function McpSettings() {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const [settings, setSettings] = useState<AdminSettings | null>(null);
  const [boundEndpoints, setBoundEndpoints] = useState<BoundEndpoint[]>([]);
  const [saving, setSaving] = useState(false);

  const load = useCallback(async () => {
    const res = await fetch("/api/v1/mcp-admin/settings", { credentials: "same-origin" });
    if (res.ok) {
      const data = (await res.json()) as {
        settings: AdminSettings;
        boundEndpoints: BoundEndpoint[];
      };
      setSettings(data.settings);
      setBoundEndpoints(data.boundEndpoints);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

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
    <ContentSection title={t("settings.mcp.title")} desc={t("settings.mcp.desc")}>
      <div className="space-y-5">
        {settings ? (
          <Card>
            <CardHeader>
              <CardTitle className="text-base">{t("settings.mcp.securityTitle")}</CardTitle>
            </CardHeader>
            <CardContent className="space-y-4">
              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>{t("settings.mcp.enableEngine")}</Label>
                  <p className="text-xs text-muted-foreground">
                    {t("settings.mcp.enableEngineDesc")}
                  </p>
                </div>
                <Switch
                  checked={settings.enabled}
                  onCheckedChange={(v) => { setSettings({ ...settings, enabled: v }); }}
                />
              </div>

              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>{t("settings.mcp.redactSecrets")}</Label>
                  <p className="text-xs text-muted-foreground">
                    {t("settings.mcp.redactSecretsDesc")}
                  </p>
                </div>
                <Switch
                  checked={settings.redactSecrets}
                  onCheckedChange={(v) => { setSettings({ ...settings, redactSecrets: v }); }}
                />
              </div>

              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>{t("settings.mcp.allowWrites")}</Label>
                  <p className="text-xs text-muted-foreground">
                    {t("settings.mcp.allowWritesDesc")}
                  </p>
                </div>
                <Switch
                  checked={settings.allowWriteOperations}
                  onCheckedChange={(v) => { setSettings({ ...settings, allowWriteOperations: v }); }}
                />
              </div>

              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.maxConcurrency")}</Label>
                  <Input
                    type="number"
                    value={settings.maxConcurrency}
                    onChange={(e) => { setSettings({ ...settings, maxConcurrency: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.cpuTimeoutMs")}</Label>
                  <Input
                    type="number"
                    value={settings.cpuTimeoutMs}
                    onChange={(e) => { setSettings({ ...settings, cpuTimeoutMs: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.totalTimeoutMs")}</Label>
                  <Input
                    type="number"
                    value={settings.wallTimeoutMs}
                    onChange={(e) => { setSettings({ ...settings, wallTimeoutMs: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.memoryLimitMib")}</Label>
                  <Input
                    type="number"
                    value={settings.memoryLimitMb}
                    onChange={(e) => { setSettings({ ...settings, memoryLimitMb: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.maxApiCalls")}</Label>
                  <Input
                    type="number"
                    value={settings.maxApiCalls}
                    onChange={(e) => { setSettings({ ...settings, maxApiCalls: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">{t("settings.mcp.maxOutputChars")}</Label>
                  <Input
                    type="number"
                    value={settings.maxOutputChars}
                    onChange={(e) => { setSettings({ ...settings, maxOutputChars: Number(e.target.value) }); }}
                  />
                </div>
              </div>

              <Button onClick={() => void handleSave()} disabled={saving}>
                <Save className="size-4" />
                {saving ? t("settings.mcp.saving") : t("settings.mcp.saveBtn")}
              </Button>
            </CardContent>
          </Card>
        ) : null}

        <Card>
          <CardHeader className="flex flex-row items-center justify-between">
            <CardTitle className="text-base">{t("settings.mcp.boundTitle")}</CardTitle>
            <Button variant="outline" size="sm" asChild>
              <Link to="/mcp-endpoints">
                {t("settings.mcp.manageEndpoints")} <ExternalLink className="ml-1 size-3.5" />
              </Link>
            </Button>
          </CardHeader>
          <CardContent className="space-y-2">
            {boundEndpoints.length === 0 ? (
              <p className="text-xs text-muted-foreground">{t("settings.mcp.noBindings")}</p>
            ) : (
              boundEndpoints.map((ep) => (
                <div key={ep.id} className="flex items-center justify-between rounded border px-3 py-2 text-sm">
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
              ))
            )}
          </CardContent>
        </Card>
      </div>
    </ContentSection>
  );
}

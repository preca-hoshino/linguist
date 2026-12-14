import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Cpu, Plug } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ContentSection } from "../components/content-section";

interface ModelHealthConfig {
  enabled: boolean;
  intervalSecs: number;
  degradedMs: number;
  timeoutMs: number;
  prompt: string;
  expected: string;
}

interface McpHealthConfig {
  enabled: boolean;
  intervalSecs: number;
  degradedMs: number;
  timeoutMs: number;
  probeMode: "server" | "ping" | "list_tools";
}

type DomainReply<T> = { config: T; suspended: number };

const MODEL_URL = "/api/v1/health/settings";
const MCP_URL = "/api/v1/health/mcp/settings";
const INTERVAL_MINUTES = [1, 3, 5, 10, 15, 30, 60] as const;

export function HealthSettings() {
  const { t } = useTranslation();
  const { csrfToken, handleUnauthorized } = useAuth();

  const modelDefaults: ModelHealthConfig = {
    enabled: false,
    intervalSecs: 300,
    degradedMs: 5000,
    timeoutMs: 15000,
    prompt: t("settings.health.defaultPrompt"),
    expected: "2",
  };
  const mcpDefaults: McpHealthConfig = {
    enabled: false,
    intervalSecs: 300,
    degradedMs: 3000,
    timeoutMs: 15000,
    probeMode: "server",
  };

  const [modelData, setModelData] = useState<DomainReply<ModelHealthConfig>>();
  const [modelDraft, setModelDraft] = useState<ModelHealthConfig>(modelDefaults);
  const [modelSaving, setModelSaving] = useState(false);

  const [mcpData, setMcpData] = useState<DomainReply<McpHealthConfig>>();
  const [mcpDraft, setMcpDraft] = useState<McpHealthConfig>(mcpDefaults);
  const [mcpSaving, setMcpSaving] = useState(false);

  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const controller = new AbortController();
    void Promise.all([
      fetch(MODEL_URL, { signal: controller.signal }),
      fetch(MCP_URL, { signal: controller.signal }),
    ])
      .then(async ([mRes, mcpRes]) => {
        if (mRes.status === 401 || mcpRes.status === 401) {
          handleUnauthorized();
        }
        if (!mRes.ok || !mcpRes.ok) {
          throw new Error();
        }
        const mJson = (await mRes.json()) as DomainReply<ModelHealthConfig>;
        const mcpJson = (await mcpRes.json()) as DomainReply<McpHealthConfig>;
        setModelData(mJson);
        setModelDraft(mJson.config);
        setMcpData(mcpJson);
        setMcpDraft(mcpJson.config);
      })
      .catch(() => {
        if (!controller.signal.aborted) setFailed(true);
      });
    return () => {
      controller.abort();
    };
  }, [handleUnauthorized]);

  const modelValid =
    Boolean(modelDraft.prompt.trim()) &&
    Boolean(modelDraft.expected.trim()) &&
    modelDraft.degradedMs > 0 &&
    modelDraft.timeoutMs > modelDraft.degradedMs &&
    modelDraft.timeoutMs <= 120_000;

  const mcpValid =
    mcpDraft.degradedMs > 0 &&
    mcpDraft.timeoutMs > mcpDraft.degradedMs &&
    mcpDraft.timeoutMs <= 120_000;

  const modelReleasing = !modelDraft.enabled && Boolean(modelData?.suspended);
  const mcpReleasing = !mcpDraft.enabled && Boolean(mcpData?.suspended);

  async function saveModel() {
    if (modelReleasing && !window.confirm(t("settings.health.confirmDisable"))) return;
    setModelSaving(true);
    try {
      const res = await fetch(MODEL_URL, {
        method: "PUT",
        headers: { "Content-Type": "application/json", "X-CSRF-Token": csrfToken },
        body: JSON.stringify(modelDraft),
      });
      if (res.status === 401) handleUnauthorized();
      if (!res.ok) throw new Error();
      const result = (await res.json()) as DomainReply<ModelHealthConfig>;
      setModelData(result);
      setModelDraft(result.config);
      toast.success(t("settings.health.toastSavedModel"));
    } catch {
      toast.error(t("settings.health.toastSaveFailed"));
    } finally {
      setModelSaving(false);
    }
  }

  async function saveMcp() {
    if (mcpReleasing && !window.confirm(t("settings.health.confirmDisableMcp"))) return;
    setMcpSaving(true);
    try {
      const res = await fetch(MCP_URL, {
        method: "PUT",
        headers: { "Content-Type": "application/json", "X-CSRF-Token": csrfToken },
        body: JSON.stringify(mcpDraft),
      });
      if (res.status === 401) handleUnauthorized();
      if (!res.ok) throw new Error();
      const result = (await res.json()) as DomainReply<McpHealthConfig>;
      setMcpData(result);
      setMcpDraft(result.config);
      toast.success(t("settings.health.toastSavedMcp"));
    } catch {
      toast.error(t("settings.health.toastSaveFailed"));
    } finally {
      setMcpSaving(false);
    }
  }

  return (
    <ContentSection title={t("settings.health.title")} desc={t("settings.health.desc")} wide>
      {!modelData || !mcpData ? (
        <p className="text-sm text-muted-foreground">
          {failed ? t("settings.health.loadError") : t("settings.health.loading")}
        </p>
      ) : (
        <div className="grid gap-6 xl:grid-cols-2">
          {/* Model Health Probes */}
          <form
            className="flex flex-col justify-between gap-5 rounded-xl border bg-card p-5"
            onSubmit={(e) => {
              e.preventDefault();
              void saveModel();
            }}
          >
            <div className="space-y-4">
              <div className="flex items-center justify-between gap-3 border-b pb-3">
                <div className="flex items-center gap-2">
                  <Cpu className="size-4 text-muted-foreground" />
                  <h4 className="text-sm font-semibold">{t("settings.health.modelTitle")}</h4>
                </div>
                <Switch
                  id="global-model-probes"
                  aria-label={t("settings.health.modelTitle")}
                  checked={modelDraft.enabled}
                  onCheckedChange={(enabled) => {
                    setModelDraft((prev) => ({ ...prev, enabled }));
                  }}
                />
              </div>

              {modelReleasing ? (
                <p className="text-xs text-amber-600 dark:text-amber-400">
                  {t("settings.health.releasingHint", { count: modelData.suspended })}
                </p>
              ) : null}

              <div className="grid gap-3 sm:grid-cols-3">
                <div className="space-y-1.5">
                  <Label htmlFor="model-interval" className="text-xs">
                    {t("settings.health.intervalLabel")}
                  </Label>
                  <Select
                    value={String(modelDraft.intervalSecs)}
                    onValueChange={(v) => {
                      setModelDraft((prev) => ({ ...prev, intervalSecs: Number(v) }));
                    }}
                  >
                    <SelectTrigger id="model-interval" className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {INTERVAL_MINUTES.map((m) => (
                        <SelectItem key={m} value={String(m * 60)}>
                          {t("settings.health.minutesOption", { count: m })}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                {(["degradedMs", "timeoutMs"] as const).map((key) => (
                  <div key={key} className="space-y-1.5">
                    <Label htmlFor={`model-${key}`} className="text-xs">
                      {key === "degradedMs"
                        ? t("settings.health.degradedLabel")
                        : t("settings.health.timeoutLabel")}
                    </Label>
                    <Input
                      id={`model-${key}`}
                      type="number"
                      min={0.1}
                      step={0.1}
                      max={120}
                      value={modelDraft[key] / 1000 || ""}
                      onChange={(e) => {
                        setModelDraft((prev) => ({
                          ...prev,
                          [key]: Math.round(Number(e.target.value) * 1000),
                        }));
                      }}
                    />
                  </div>
                ))}
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="model-prompt" className="text-xs">
                  {t("settings.health.promptLabel")}
                </Label>
                <Input
                  id="model-prompt"
                  maxLength={1024}
                  value={modelDraft.prompt}
                  onChange={(e) => {
                    setModelDraft((prev) => ({ ...prev, prompt: e.target.value }));
                  }}
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="model-expected" className="text-xs">
                  {t("settings.health.expectedLabel")}
                </Label>
                <Input
                  id="model-expected"
                  maxLength={128}
                  value={modelDraft.expected}
                  onChange={(e) => {
                    setModelDraft((prev) => ({ ...prev, expected: e.target.value }));
                  }}
                />
                <p className="text-xs text-muted-foreground">{t("settings.health.ruleHint")}</p>
              </div>

              {!modelValid ? (
                <p className="text-xs text-destructive">{t("settings.health.validationError")}</p>
              ) : null}
            </div>

            <div className="flex justify-end gap-2 border-t pt-3">
              <Button
                variant="outline"
                size="sm"
                type="button"
                onClick={() => {
                  setModelDraft(modelDefaults);
                }}
              >
                {t("settings.health.restoreDefaults")}
              </Button>
              <Button size="sm" type="submit" disabled={!modelValid || modelSaving}>
                {modelSaving ? t("settings.health.saving") : t("settings.health.saveBtn")}
              </Button>
            </div>
          </form>

          {/* MCP Health Probes */}
          <form
            className="flex flex-col justify-between gap-5 rounded-xl border bg-card p-5"
            onSubmit={(e) => {
              e.preventDefault();
              void saveMcp();
            }}
          >
            <div className="space-y-4">
              <div className="flex items-center justify-between gap-3 border-b pb-3">
                <div className="flex items-center gap-2">
                  <Plug className="size-4 text-muted-foreground" />
                  <h4 className="text-sm font-semibold">{t("settings.health.mcpTitle")}</h4>
                </div>
                <Switch
                  id="global-mcp-probes"
                  aria-label={t("settings.health.mcpTitle")}
                  checked={mcpDraft.enabled}
                  onCheckedChange={(enabled) => {
                    setMcpDraft((prev) => ({ ...prev, enabled }));
                  }}
                />
              </div>

              {mcpReleasing ? (
                <p className="text-xs text-amber-600 dark:text-amber-400">
                  {t("settings.health.mcpReleasingHint", { count: mcpData.suspended })}
                </p>
              ) : null}

              <div className="grid gap-3 sm:grid-cols-3">
                <div className="space-y-1.5">
                  <Label htmlFor="mcp-interval" className="text-xs">
                    {t("settings.health.intervalLabel")}
                  </Label>
                  <Select
                    value={String(mcpDraft.intervalSecs)}
                    onValueChange={(v) => {
                      setMcpDraft((prev) => ({ ...prev, intervalSecs: Number(v) }));
                    }}
                  >
                    <SelectTrigger id="mcp-interval" className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {INTERVAL_MINUTES.map((m) => (
                        <SelectItem key={m} value={String(m * 60)}>
                          {t("settings.health.minutesOption", { count: m })}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                {(["degradedMs", "timeoutMs"] as const).map((key) => (
                  <div key={key} className="space-y-1.5">
                    <Label htmlFor={`mcp-${key}`} className="text-xs">
                      {key === "degradedMs"
                        ? t("settings.health.degradedLabel")
                        : t("settings.health.timeoutLabel")}
                    </Label>
                    <Input
                      id={`mcp-${key}`}
                      type="number"
                      min={0.1}
                      step={0.1}
                      max={120}
                      value={mcpDraft[key] / 1000 || ""}
                      onChange={(e) => {
                        setMcpDraft((prev) => ({
                          ...prev,
                          [key]: Math.round(Number(e.target.value) * 1000),
                        }));
                      }}
                    />
                  </div>
                ))}
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="mcp-probe-mode" className="text-xs">
                  {t("settings.health.mcpModeLabel")}
                </Label>
                <Select
                  value={mcpDraft.probeMode}
                  onValueChange={(v) => {
                    setMcpDraft((prev) => ({
                      ...prev,
                      probeMode: v as McpHealthConfig["probeMode"],
                    }));
                  }}
                >
                  <SelectTrigger id="mcp-probe-mode" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="server">{t("settings.health.mcpModeServer")}</SelectItem>
                    <SelectItem value="ping">ping</SelectItem>
                    <SelectItem value="list_tools">tools/list</SelectItem>
                  </SelectContent>
                </Select>
                <p className="text-xs text-muted-foreground">{t("settings.health.mcpRuleHint")}</p>
              </div>

              {!mcpValid ? (
                <p className="text-xs text-destructive">{t("settings.health.mcpValidationError")}</p>
              ) : null}
            </div>

            <div className="flex justify-end gap-2 border-t pt-3">
              <Button
                variant="outline"
                size="sm"
                type="button"
                onClick={() => {
                  setMcpDraft(mcpDefaults);
                }}
              >
                {t("settings.health.restoreDefaults")}
              </Button>
              <Button size="sm" type="submit" disabled={!mcpValid || mcpSaving}>
                {mcpSaving ? t("settings.health.saving") : t("settings.health.saveBtn")}
              </Button>
            </div>
          </form>
        </div>
      )}
    </ContentSection>
  );
}

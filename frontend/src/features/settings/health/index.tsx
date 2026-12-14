import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { HeartPulse } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ContentSection } from "../components/content-section";

interface HealthConfig {
  enabled: boolean;
  intervalSecs: number;
  degradedMs: number;
  timeoutMs: number;
  prompt: string;
  expected: string;
}
type Data = { config: HealthConfig; suspended: number };
const url = "/api/v1/health/settings";

export function HealthSettings() {
  const { t } = useTranslation();
  const defaults: HealthConfig = {
    enabled: false,
    intervalSecs: 300,
    degradedMs: 5000,
    timeoutMs: 15000,
    prompt: t("settings.health.defaultPrompt"),
    expected: "2",
  };
  const { csrfToken, handleUnauthorized } = useAuth();
  const [data, setData] = useState<Data>();
  const [draft, setDraft] = useState<HealthConfig>(defaults);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    void fetch(url, { signal: controller.signal }).then(async res => {
      if (res.status === 401) handleUnauthorized();
      if (!res.ok) throw new Error();
      const result = await res.json() as Data;
      setData(result);
      setDraft(result.config);
    }).catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => { controller.abort(); };
  }, [handleUnauthorized]);
  const change = (patch: Partial<HealthConfig>) => { setDraft(prev => ({ ...prev, ...patch })); };
  const valid = draft.prompt.trim() && draft.expected.trim() && draft.degradedMs > 0 && draft.timeoutMs > draft.degradedMs && draft.timeoutMs <= 120000;
  const releasing = !draft.enabled && Boolean(data?.suspended);
  async function save() {
    if (releasing && !window.confirm(t("settings.health.confirmDisable"))) return;
    setSaving(true);
    try {
      const res = await fetch(url, { method: "PUT", headers: { "Content-Type": "application/json", "X-CSRF-Token": csrfToken }, body: JSON.stringify(draft) });
      if (res.status === 401) handleUnauthorized();
      if (!res.ok) throw new Error();
      const result = await res.json() as Data;
      setData(result);
      setDraft(result.config);
      toast.success(t("settings.health.toastSaved"));
    } catch { toast.error(t("settings.health.toastSaveFailed")); }
    finally { setSaving(false); }
  }
  return (
    <ContentSection title={t("settings.health.title")} desc={t("settings.health.desc")}>
      {!data ? <p className="text-sm text-muted-foreground">{failed ? t("settings.health.loadError") : t("settings.health.loading")}</p> : (
        <form className="space-y-6" onSubmit={e => { e.preventDefault(); void save(); }}>
          <section className="rounded-xl border bg-card p-4">
            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="global-probes"><HeartPulse className="size-4" />{t("settings.health.enableLabel")}</Label>
              <Switch id="global-probes" checked={draft.enabled} onCheckedChange={enabled => { change({ enabled }); }} />
            </div>

            {releasing && <p className="mt-2 text-sm text-amber-600">{t("settings.health.releasingHint", { count: data.suspended })}</p>}
          </section>
          <div className="grid gap-4 sm:grid-cols-3">
            <div className="space-y-2">
              <Label htmlFor="interval">{t("settings.health.intervalLabel")}</Label>
              <Select value={String(draft.intervalSecs)} onValueChange={v => { change({ intervalSecs: Number(v) }); }}>
                <SelectTrigger id="interval" className="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>{[1,3,5,10,15,30,60].map(m => <SelectItem key={m} value={String(m * 60)}>{t("settings.health.minutesOption", { count: m })}</SelectItem>)}</SelectContent>
              </Select>
            </div>
            {(["degradedMs", "timeoutMs"] as const).map(key => (
              <div key={key} className="space-y-2">
                <Label htmlFor={key}>{key === "degradedMs" ? t("settings.health.degradedLabel") : t("settings.health.timeoutLabel")}</Label>
                <Input id={key} type="number" min={0.1} step={0.1} max={120} value={draft[key] / 1000 || ""} onChange={e => { change({ [key]: Math.round(Number(e.target.value) * 1000) }); }} />
              </div>
            ))}
          </div>
          <div className="space-y-2">
            <Label htmlFor="prompt">{t("settings.health.promptLabel")}</Label>
            <Input id="prompt" maxLength={1024} value={draft.prompt} onChange={e => { change({ prompt: e.target.value }); }} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="expected">{t("settings.health.expectedLabel")}</Label>
            <Input id="expected" maxLength={128} value={draft.expected} onChange={e => { change({ expected: e.target.value }); }} />
            <p className="text-xs leading-relaxed text-muted-foreground">{t("settings.health.ruleHint")}</p>
          </div>
          {!valid && <p className="text-sm text-destructive">{t("settings.health.validationError")}</p>}
          <div className="flex justify-end gap-2 border-t pt-4">
            <Button variant="outline" type="button" onClick={() => { setDraft(defaults); }}>{t("settings.health.restoreDefaults")}</Button>
            <Button type="submit" disabled={!valid || saving}>{saving ? t("settings.health.saving") : t("settings.health.saveBtn")}</Button>
          </div>
        </form>
      )}
    </ContentSection>
  );
}

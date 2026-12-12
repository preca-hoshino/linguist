import { useEffect, useState } from "react";
import { Link } from "react-router";
import { ArrowUpRight, HeartPulse } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ContentSection } from "../components/content-section";

const defaults = {
  enabled: false, intervalSecs: 300, degradedMs: 5000, timeoutMs: 15000,
  prompt: "直接回答1+1是多少，只输出数字，不要解释。", expected: "2",
};
type Data = { config: typeof defaults; targets: number; suspended: number };
const url = "/api/v1/health/settings";

export function HealthSettings() {
  const { csrfToken, handleUnauthorized } = useAuth();
  const [data, setData] = useState<Data>();
  const [draft, setDraft] = useState(defaults);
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
    return () => controller.abort();
  }, [handleUnauthorized]);
  const change = (patch: Partial<typeof draft>) => setDraft(prev => ({ ...prev, ...patch }));
  const valid = draft.prompt.trim() && draft.expected.trim() && draft.degradedMs > 0 && draft.timeoutMs > draft.degradedMs && draft.timeoutMs <= 120000;
  const releasing = !draft.enabled && Boolean(data?.suspended);
  async function save() {
    if (releasing && !window.confirm("关闭监测将解除现有自动熔断，相关提供商将重新接收流量。确认保存？")) return;
    setSaving(true);
    try {
      const res = await fetch(url, { method: "PUT", headers: { "Content-Type": "application/json", "X-CSRF-Token": csrfToken }, body: JSON.stringify(draft) });
      if (res.status === 401) handleUnauthorized();
      if (!res.ok) throw new Error();
      const result = await res.json() as Data;
      setData(result);
      setDraft(result.config);
      toast.success("健康监测设置已保存");
    } catch { toast.error("保存失败，请检查设置后重试"); }
    finally { setSaving(false); }
  }
  return (
    <ContentSection title="健康监测" desc="统一设置探测频率和判定条件。检测模型在各提供商的属性中选择。">
      {!data ? <p className="text-sm text-muted-foreground">{failed ? "无法读取设置，请刷新重试。" : "正在读取设置…"}</p> : (
        <form className="space-y-6" onSubmit={e => { e.preventDefault(); void save(); }}>
          <section className="rounded-xl border bg-card p-4">
            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="global-probes"><HeartPulse className="size-4" />启用健康监测</Label>
              <Switch id="global-probes" checked={draft.enabled} onCheckedChange={enabled => change({ enabled })} />
            </div>
            <div className="mt-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <Link className="inline-flex items-center gap-0.5 text-foreground hover:underline" to="/providers">{data.targets} 个监测目标<ArrowUpRight className="size-3.5" /></Link>
              <span>·</span><span>预计每天 {Math.round((draft.enabled ? data.targets : 0) * 86400 / draft.intervalSecs).toLocaleString()} 次请求，按实际用量计费</span>
            </div>
            {releasing && <p className="mt-2 text-sm text-amber-600">保存后将解除 {data.suspended} 个提供商的熔断。</p>}
          </section>
          <div className="grid gap-4 sm:grid-cols-3">
            <div className="space-y-2">
              <Label htmlFor="interval">检测间隔</Label>
              <Select value={String(draft.intervalSecs)} onValueChange={v => change({ intervalSecs: Number(v) })}>
                <SelectTrigger id="interval" className="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>{[1,3,5,10,15,30,60].map(m => <SelectItem key={m} value={String(m * 60)}>{m} 分钟</SelectItem>)}</SelectContent>
              </Select>
            </div>
            {(["degradedMs", "timeoutMs"] as const).map(key => (
              <div key={key} className="space-y-2">
                <Label htmlFor={key}>{key === "degradedMs" ? "降级阈值" : "超时阈值"}（秒）</Label>
                <Input id={key} type="number" min={0.1} step={0.1} max={120} value={draft[key] / 1000 || ""} onChange={e => change({ [key]: Math.round(Number(e.target.value) * 1000) })} />
              </div>
            ))}
          </div>
          <div className="space-y-2">
            <Label htmlFor="prompt">检测提示词</Label>
            <Input id="prompt" maxLength={1024} value={draft.prompt} onChange={e => change({ prompt: e.target.value })} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="expected">预期回答</Label>
            <Input id="expected" maxLength={128} value={draft.expected} onChange={e => change({ expected: e.target.value })} />
            <p className="text-xs leading-relaxed text-muted-foreground">去除首尾空白后精确匹配。回答不符或耗时超出阈值记为降级；超时、网络或协议异常记为错误。仅提供商的 onHealthCheck 脚本可触发自动熔断。</p>
          </div>
          {!valid && <p className="text-sm text-destructive">请填写提示词和答案，并确保 0 &lt; 降级阈值 &lt; 超时阈值 ≤ 120 秒。</p>}
          <div className="flex justify-end gap-2 border-t pt-4">
            <Button variant="outline" type="button" onClick={() => setDraft(defaults)}>恢复默认</Button>
            <Button type="submit" disabled={!valid || saving}>{saving ? "保存中…" : "保存设置"}</Button>
          </div>
        </form>
      )}
    </ContentSection>
  );
}

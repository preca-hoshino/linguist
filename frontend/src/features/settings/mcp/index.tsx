import { useCallback, useEffect, useState } from "react";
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
        toast.error("保存管理端 MCP 设置失败");
        return;
      }
      toast.success("已保存管理端 MCP 引擎与沙箱配置");
    } finally {
      setSaving(false);
    }
  };

  return (
    <ContentSection
      title="管理端 MCP（内置默认上游）"
      desc="配置内置 Linguist 管理端 MCP 的引擎开关、写操作权限与 Boa 沙箱安全护栏。调用地址、API Key 与工具权限请在「MCP 入口」管理。"
    >
      <div className="space-y-5">
        {settings ? (
          <Card>
            <CardHeader>
              <CardTitle className="text-base">安全与沙箱细节</CardTitle>
            </CardHeader>
            <CardContent className="space-y-4">
              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>启用内置管理端 MCP 引擎</Label>
                  <p className="text-xs text-muted-foreground">关闭后所有映射到 msv_00000000 的入口均无法调用</p>
                </div>
                <Switch
                  checked={settings.enabled}
                  onCheckedChange={(v) => { setSettings({ ...settings, enabled: v }); }}
                />
              </div>

              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>响应敏感字段自动脱敏</Label>
                  <p className="text-xs text-muted-foreground">擦除 API Key 等敏感字段后再返回给 Agent</p>
                </div>
                <Switch
                  checked={settings.redactSecrets}
                  onCheckedChange={(v) => { setSettings({ ...settings, redactSecrets: v }); }}
                />
              </div>

              <div className="flex items-center justify-between rounded-lg border px-3 py-2">
                <div>
                  <Label>允许目录写操作</Label>
                  <p className="text-xs text-muted-foreground">关闭后将内置管理 MCP 锁定为全局只读</p>
                </div>
                <Switch
                  checked={settings.allowWriteOperations}
                  onCheckedChange={(v) => { setSettings({ ...settings, allowWriteOperations: v }); }}
                />
              </div>

              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
                <div className="space-y-1">
                  <Label className="text-xs">最大并发</Label>
                  <Input
                    type="number"
                    value={settings.maxConcurrency}
                    onChange={(e) => { setSettings({ ...settings, maxConcurrency: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">CPU 超时 (ms)</Label>
                  <Input
                    type="number"
                    value={settings.cpuTimeoutMs}
                    onChange={(e) => { setSettings({ ...settings, cpuTimeoutMs: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">总超时 (ms)</Label>
                  <Input
                    type="number"
                    value={settings.wallTimeoutMs}
                    onChange={(e) => { setSettings({ ...settings, wallTimeoutMs: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">内存限制 (MiB)</Label>
                  <Input
                    type="number"
                    value={settings.memoryLimitMb}
                    onChange={(e) => { setSettings({ ...settings, memoryLimitMb: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">单次 API 调用上限</Label>
                  <Input
                    type="number"
                    value={settings.maxApiCalls}
                    onChange={(e) => { setSettings({ ...settings, maxApiCalls: Number(e.target.value) }); }}
                  />
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">输出字符上限</Label>
                  <Input
                    type="number"
                    value={settings.maxOutputChars}
                    onChange={(e) => { setSettings({ ...settings, maxOutputChars: Number(e.target.value) }); }}
                  />
                </div>
              </div>

              <Button onClick={() => void handleSave()} disabled={saving}>
                <Save className="size-4" />
                {saving ? "保存中…" : "保存配置"}
              </Button>
            </CardContent>
          </Card>
        ) : null}

        <Card>
          <CardHeader className="flex flex-row items-center justify-between">
            <CardTitle className="text-base">已绑定此内置服务的 MCP 入口</CardTitle>
            <Button variant="outline" size="sm" asChild>
              <Link to="/mcp-endpoints">
                前往 MCP 入口管理 <ExternalLink className="ml-1 size-3.5" />
              </Link>
            </Button>
          </CardHeader>
          <CardContent className="space-y-2">
            {boundEndpoints.length === 0 ? (
              <p className="text-xs text-muted-foreground">暂无绑定入口</p>
            ) : (
              boundEndpoints.map((ep) => (
                <div key={ep.id} className="flex items-center justify-between rounded border px-3 py-2 text-sm">
                  <div>
                    <span className="font-medium">{ep.name}</span>{" "}
                    <span className="mono text-xs text-muted-foreground">/mcp/{ep.slug}</span>
                  </div>
                  <div className="flex items-center gap-2">
                    {ep.readOnlyOnly ? <Badge variant="outline">仅只读</Badge> : null}
                    <Badge variant={ep.enabled ? "secondary" : "outline"}>
                      {ep.enabled ? "已启用" : "已停用"}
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

import { toast } from "sonner";
import { DISPLAY_CURRENCIES } from "@/lib/currency";
import type { TransportMode } from "@/lib/transport";
import {
  usePreferences,
  type LogsPageSize,
  type PollingIntervalMs,
} from "@/context/preferences-provider";
import type { TimeRangeKey } from "@/features/monitoring/types";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ContentSection } from "../components/content-section";

export function PreferencesSettings() {
  const { preferences, updatePreferences, resetPreferences } = usePreferences();

  return (
    <ContentSection
      title="控制台偏好"
      desc="配置实时监控轮询间隔、默认列表分页及 Monaco 脚本编辑器行为（保存于浏览器本地）。"
    >
      <div className="space-y-6">
        <div className="grid gap-2">
          <Label htmlFor="pref-transport">数据同步通道</Label>
          <Select
            value={preferences.transportMode}
            onValueChange={(val) => {
              updatePreferences({ transportMode: val as TransportMode });
              toast.success(
                val === "ws" ? "已切换至 WebSocket 实时同步" : "已切换至 HTTP 轮询模式",
              );
            }}
          >
            <SelectTrigger id="pref-transport" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ws">WebSocket 实时同步（推荐）</SelectItem>
              <SelectItem value="http">HTTP 定时轮询（并行保留）</SelectItem>
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">
            默认通过单条 WebSocket 长连接实时接收服务端事件推送；若反代阻断 WS 升级将自动降级至 HTTP 通道。
          </p>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-polling">HTTP 降级 / 轮询间隔</Label>
          <Select
            value={String(preferences.pollingIntervalMs)}
            onValueChange={(val) => {
              updatePreferences({ pollingIntervalMs: Number(val) as PollingIntervalMs });
              toast.success("已更新自动轮询间隔");
            }}
          >
            <SelectTrigger id="pref-polling" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="0">关闭自动轮询</SelectItem>
              <SelectItem value="5000">每 5 秒刷新（实时）</SelectItem>
              <SelectItem value="15000">每 15 秒刷新</SelectItem>
              <SelectItem value="30000">每 30 秒刷新</SelectItem>
              <SelectItem value="60000">每 60 秒刷新</SelectItem>
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">
            仅在切换为 HTTP 轮询模式或 WebSocket 自动降级时生效。
          </p>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-range">多维监控默认时间窗口</Label>
          <Select
            value={preferences.defaultMonitoringRange}
            onValueChange={(val) => {
              updatePreferences({ defaultMonitoringRange: val as TimeRangeKey });
              toast.success("已更新默认监控窗口");
            }}
          >
            <SelectTrigger id="pref-range" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="1h">近 1 小时</SelectItem>
              <SelectItem value="6h">近 6 小时</SelectItem>
              <SelectItem value="24h">近 24 小时</SelectItem>
              <SelectItem value="7d">近 7 天</SelectItem>
              <SelectItem value="30d">近 30 天</SelectItem>
              <SelectItem value="90d">近 90 天</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-pagesize">请求日志默认每页条数</Label>
          <Select
            value={String(preferences.defaultLogsPageSize)}
            onValueChange={(val) => {
              updatePreferences({ defaultLogsPageSize: Number(val) as LogsPageSize });
              toast.success("已更新日志默认分页大小");
            }}
          >
            <SelectTrigger id="pref-pagesize" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="20">20 条 / 页</SelectItem>
              <SelectItem value="50">50 条 / 页</SelectItem>
              <SelectItem value="100">100 条 / 页</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-currency">显示币种</Label>
          <Select
            value={preferences.displayCurrency || "__auto__"}
            onValueChange={(val) => {
              const next = val === "__auto__" ? "" : val;
              updatePreferences({ displayCurrency: next });
              toast.success(next ? `已切换显示币种为 ${next}` : "已恢复跟随服务端默认币种");
            }}
          >
            <SelectTrigger id="pref-currency" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__auto__">跟随服务端默认</SelectItem>
              {DISPLAY_CURRENCIES.map((c) => (
                <SelectItem key={c.code} value={c.code}>
                  {c.flag} {c.code} · {c.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">
            首页周期消费卡片按所选币种参考汇率折算显示，并优先使用国旗标识。
          </p>
        </div>

        <div className="space-y-4 rounded-lg border p-4">
          <h4 className="text-sm font-medium">Monaco 脚本编辑器偏好</h4>

          <div className="flex items-center justify-between gap-4">
            <div className="space-y-0.5">
              <Label htmlFor="pref-fontsize">代码字号</Label>
              <p className="text-xs text-muted-foreground">调整脚本编辑器文字大小（px）</p>
            </div>
            <Select
              value={String(preferences.editorFontSize)}
              onValueChange={(val) => {
                updatePreferences({ editorFontSize: Number(val) });
              }}
            >
              <SelectTrigger id="pref-fontsize" className="w-28">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {[12, 13, 14, 15, 16].map((sz) => (
                  <SelectItem key={sz} value={String(sz)}>
                    {sz} px
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex items-center justify-between gap-4">
            <div className="space-y-0.5">
              <Label htmlFor="pref-wordwrap">自动折行 (Word Wrap)</Label>
              <p className="text-xs text-muted-foreground">长 URL 或内联 JSON 文本自动换行显示</p>
            </div>
            <Switch
              id="pref-wordwrap"
              checked={preferences.editorWordWrap}
              onCheckedChange={(checked) => {
                updatePreferences({ editorWordWrap: checked });
              }}
            />
          </div>

          <div className="flex items-center justify-between gap-4">
            <div className="space-y-0.5">
              <Label htmlFor="pref-minimap">显示代码缩略图 (Minimap)</Label>
              <p className="text-xs text-muted-foreground">在右侧显示脚本代码全局定位缩略图</p>
            </div>
            <Switch
              id="pref-minimap"
              checked={preferences.editorMinimap}
              onCheckedChange={(checked) => {
                updatePreferences({ editorMinimap: checked });
              }}
            />
          </div>
        </div>

        <div>
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              resetPreferences();
              toast.success("已重置控制台偏好设置");
            }}
          >
            恢复默认偏好
          </Button>
        </div>
      </div>
    </ContentSection>
  );
}

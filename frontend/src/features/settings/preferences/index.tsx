import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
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
  const { t } = useTranslation();
  const { preferences, updatePreferences, resetPreferences } = usePreferences();

  return (
    <ContentSection
      title={t("settings.preferences.title")}
      desc={t("settings.preferences.desc")}
    >
      <div className="space-y-6">
        <div className="grid gap-2">
          <Label htmlFor="pref-transport">{t("settings.preferences.transportLabel")}</Label>
          <Select
            value={preferences.transportMode}
            onValueChange={(val) => {
              updatePreferences({ transportMode: val as TransportMode });
              toast.success(
                val === "ws" ? t("settings.preferences.toastWs") : t("settings.preferences.toastHttp"),
              );
            }}
          >
            <SelectTrigger id="pref-transport" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ws">{t("settings.preferences.optWs")}</SelectItem>
              <SelectItem value="http">{t("settings.preferences.optHttp")}</SelectItem>
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">{t("settings.preferences.transportHint")}</p>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-polling">{t("settings.preferences.pollingLabel")}</Label>
          <Select
            value={String(preferences.pollingIntervalMs)}
            onValueChange={(val) => {
              updatePreferences({ pollingIntervalMs: Number(val) as PollingIntervalMs });
              toast.success(t("settings.preferences.toastPolling"));
            }}
          >
            <SelectTrigger id="pref-polling" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="0">{t("settings.preferences.pollOff")}</SelectItem>
              <SelectItem value="5000">{t("settings.preferences.poll5s")}</SelectItem>
              <SelectItem value="15000">{t("settings.preferences.poll15s")}</SelectItem>
              <SelectItem value="30000">{t("settings.preferences.poll30s")}</SelectItem>
              <SelectItem value="60000">{t("settings.preferences.poll60s")}</SelectItem>
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">{t("settings.preferences.pollingHint")}</p>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-range">{t("settings.preferences.rangeLabel")}</Label>
          <Select
            value={preferences.defaultMonitoringRange}
            onValueChange={(val) => {
              updatePreferences({ defaultMonitoringRange: val as TimeRangeKey });
              toast.success(t("settings.preferences.toastRange"));
            }}
          >
            <SelectTrigger id="pref-range" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="1h">{t("settings.preferences.range1h")}</SelectItem>
              <SelectItem value="6h">{t("settings.preferences.range6h")}</SelectItem>
              <SelectItem value="24h">{t("settings.preferences.range24h")}</SelectItem>
              <SelectItem value="7d">{t("settings.preferences.range7d")}</SelectItem>
              <SelectItem value="30d">{t("settings.preferences.range30d")}</SelectItem>
              <SelectItem value="90d">{t("settings.preferences.range90d")}</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-pagesize">{t("settings.preferences.pageSizeLabel")}</Label>
          <Select
            value={String(preferences.defaultLogsPageSize)}
            onValueChange={(val) => {
              updatePreferences({ defaultLogsPageSize: Number(val) as LogsPageSize });
              toast.success(t("settings.preferences.toastPageSize"));
            }}
          >
            <SelectTrigger id="pref-pagesize" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="20">{t("settings.preferences.pageSizeOption", { count: 20 })}</SelectItem>
              <SelectItem value="50">{t("settings.preferences.pageSizeOption", { count: 50 })}</SelectItem>
              <SelectItem value="100">{t("settings.preferences.pageSizeOption", { count: 100 })}</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="grid gap-2">
          <Label htmlFor="pref-currency">{t("settings.preferences.currencyLabel")}</Label>
          <Select
            value={preferences.displayCurrency || "__auto__"}
            onValueChange={(val) => {
              const next = val === "__auto__" ? "" : val;
              updatePreferences({ displayCurrency: next });
              toast.success(
                next
                  ? t("settings.preferences.toastCurrencySet", { currency: next })
                  : t("settings.preferences.toastCurrencyAuto"),
              );
            }}
          >
            <SelectTrigger id="pref-currency" className="w-64">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__auto__">{t("settings.preferences.currencyAuto")}</SelectItem>
              {DISPLAY_CURRENCIES.map((c) => (
                <SelectItem key={c.code} value={c.code}>
                  {c.flag} {c.code} · {t(`currencyNames.${c.code}` as never)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">{t("settings.preferences.currencyHint")}</p>
        </div>

        <div className="space-y-4 rounded-lg border p-4">
          <h4 className="text-sm font-medium">{t("settings.preferences.monacoTitle")}</h4>

          <div className="flex items-center justify-between gap-4">
            <div className="space-y-0.5">
              <Label htmlFor="pref-fontsize">{t("settings.preferences.fontSizeTitle")}</Label>
              <p className="text-xs text-muted-foreground">{t("settings.preferences.fontSizeDesc")}</p>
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
              <Label htmlFor="pref-wordwrap">{t("settings.preferences.wordWrapTitle")}</Label>
              <p className="text-xs text-muted-foreground">{t("settings.preferences.wordWrapDesc")}</p>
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
              <Label htmlFor="pref-minimap">{t("settings.preferences.minimapTitle")}</Label>
              <p className="text-xs text-muted-foreground">{t("settings.preferences.minimapDesc")}</p>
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

        <div className="flex flex-wrap items-center justify-between gap-3">
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              resetPreferences();
              toast.success(t("settings.preferences.toastReset"));
            }}
          >
            {t("settings.preferences.resetBtn")}
          </Button>
          <Button variant="ghost" size="sm" asChild>
            <a href="/third-party-notices.txt" target="_blank" rel="noreferrer" className="gap-1.5 text-muted-foreground">
              {t("settings.preferences.viewNotices")}
              <ExternalLink className="size-3.5" />
            </a>
          </Button>
        </div>
      </div>
    </ContentSection>
  );
}

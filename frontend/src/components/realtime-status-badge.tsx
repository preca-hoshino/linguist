import { useTranslation } from "react-i18next";
import { Loader2, Radio, RefreshCw, Wifi, WifiOff } from "lucide-react";
import { useRealtime } from "@/context/realtime-provider";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export function RealtimeStatusBadge() {
  const { t } = useTranslation();
  const { wsStatus, rttMs, transportMode, reconnectNow } = useRealtime();

  if (transportMode === "http") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="hidden h-8 gap-1.5 px-2 text-xs font-normal text-muted-foreground sm:inline-flex"
          >
            <Radio className="size-3.5 text-sky-600 dark:text-sky-400" />
            <span>HTTP</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent>{t("realtime.httpModeTip")}</TooltipContent>
      </Tooltip>
    );
  }

  if (wsStatus === "connected") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="hidden h-8 gap-1.5 px-2 text-xs font-normal sm:inline-flex"
          >
            <Wifi className="size-3.5 text-emerald-600 dark:text-emerald-400" />
            <span className="text-emerald-700 dark:text-emerald-400">
              {t("realtime.connected")}
            </span>
            {rttMs !== null ? (
              <span className="mono rounded bg-emerald-500/10 px-1.5 py-0.5 text-[11px] font-medium text-emerald-800 dark:text-emerald-400">
                {rttMs}ms
              </span>
            ) : null}
          </Button>
        </TooltipTrigger>
        <TooltipContent>{t("realtime.connectedTip")}</TooltipContent>
      </Tooltip>
    );
  }

  if (wsStatus === "fallback_http") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={reconnectNow}
            className="hidden h-8 gap-1.5 px-2 text-xs font-normal text-destructive hover:bg-destructive/10 hover:text-destructive sm:inline-flex"
          >
            <WifiOff className="size-3.5" />
            <span>{t("realtime.clickReconnect")}</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent>{t("realtime.fallbackTip")}</TooltipContent>
      </Tooltip>
    );
  }

  const isReconnecting = wsStatus === "reconnecting";

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="hidden h-8 gap-1.5 px-2 text-xs font-normal text-amber-700 dark:text-amber-400 sm:inline-flex"
        >
          {isReconnecting ? (
            <RefreshCw className="size-3.5 animate-spin" />
          ) : (
            <Loader2 className="size-3.5 animate-spin" />
          )}
          <span>{isReconnecting ? t("realtime.reconnecting") : t("realtime.connecting")}</span>
        </Button>
      </TooltipTrigger>
      <TooltipContent>{t("realtime.connectingTip")}</TooltipContent>
    </Tooltip>
  );
}

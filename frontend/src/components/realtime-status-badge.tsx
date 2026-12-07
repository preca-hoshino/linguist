import { Loader2, Radio, RefreshCw, Wifi, WifiOff } from "lucide-react";
import { useRealtime } from "@/context/realtime-provider";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export function RealtimeStatusBadge() {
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
            <Radio className="size-3.5 text-sky-500" />
            <span>HTTP</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent>已在控制台偏好中切换为传统 HTTP 轮询通道</TooltipContent>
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
            <Wifi className="size-3.5 text-emerald-500" />
            <span className="text-emerald-700 dark:text-emerald-400">实时同步</span>
            {rttMs !== null ? (
              <span className="mono rounded bg-emerald-500/10 px-1.5 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
                {rttMs}ms
              </span>
            ) : null}
          </Button>
        </TooltipTrigger>
        <TooltipContent>WebSocket 长连接已建立，服务端事件实时推送中</TooltipContent>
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
            <span>点击重连</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent>
          WebSocket 多次建连失败，已自动降级为 HTTP 通道，点击立即重连
        </TooltipContent>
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
          className="hidden h-8 gap-1.5 px-2 text-xs font-normal text-amber-600 dark:text-amber-400 sm:inline-flex"
        >
          {isReconnecting ? (
            <RefreshCw className="size-3.5 animate-spin" />
          ) : (
            <Loader2 className="size-3.5 animate-spin" />
          )}
          <span>{isReconnecting ? "重连中…" : "连接中…"}</span>
        </Button>
      </TooltipTrigger>
      <TooltipContent>正在建立 WebSocket 实时同步通道</TooltipContent>
    </Tooltip>
  );
}

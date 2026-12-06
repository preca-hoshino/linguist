import { RefreshCw, Wifi, WifiOff } from "lucide-react";
import { useRealtime } from "@/context/realtime-provider";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export function RealtimeStatusBadge() {
  const { wsStatus, rttMs, transportMode, reconnectNow } = useRealtime();

  if (transportMode === "http") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge variant="outline" className="hidden gap-1.5 text-xs font-normal sm:inline-flex">
            <span className="size-1.5 rounded-full bg-sky-500" />
            HTTP 轮询模式
          </Badge>
        </TooltipTrigger>
        <TooltipContent>已在控制台偏好中切换为传统 HTTP 轮询通道</TooltipContent>
      </Tooltip>
    );
  }

  if (wsStatus === "connected") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge
            variant="secondary"
            className="hidden gap-1.5 border-emerald-500/30 bg-emerald-500/10 text-xs font-normal text-emerald-700 dark:text-emerald-400 sm:inline-flex"
          >
            <span className="relative flex size-2">
              <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-emerald-400 opacity-75" />
              <span className="relative inline-flex size-2 rounded-full bg-emerald-500" />
            </span>
            <Wifi className="size-3" />
            实时同步{rttMs !== null ? ` · ${rttMs}ms` : ""}
          </Badge>
        </TooltipTrigger>
        <TooltipContent>WebSocket 长连接已建立，服务端事件实时推送中</TooltipContent>
      </Tooltip>
    );
  }

  if (wsStatus === "fallback_http") {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <button
            type="button"
            onClick={reconnectNow}
            className="inline-flex cursor-pointer items-center"
          >
            <Badge
              variant="outline"
              className="hidden gap-1.5 border-amber-500/40 bg-amber-500/10 text-xs font-normal text-amber-700 dark:text-amber-400 sm:inline-flex"
            >
              <WifiOff className="size-3" />
              已降级 HTTP（点击重连）
            </Badge>
          </button>
        </TooltipTrigger>
        <TooltipContent>
          WebSocket 多次建连失败，已自动降级为 HTTP 通道并持续后台探活
        </TooltipContent>
      </Tooltip>
    );
  }

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Badge
          variant="outline"
          className={cn(
            "hidden gap-1.5 text-xs font-normal sm:inline-flex",
            wsStatus === "reconnecting" && "border-amber-500/40 text-amber-600 dark:text-amber-400",
          )}
        >
          <RefreshCw className="size-3 animate-spin" />
          {wsStatus === "reconnecting" ? "正在重连…" : "连接中…"}
        </Badge>
      </TooltipTrigger>
      <TooltipContent>正在建立 WebSocket 实时同步通道</TooltipContent>
    </Tooltip>
  );
}

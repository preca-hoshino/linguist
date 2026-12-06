import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import { useAuth } from "@/context/auth-provider";
import { usePreferences } from "@/context/preferences-provider";
import type { TransportMode } from "@/lib/transport";
import { wsClient, type WsConnectionStatus } from "@/lib/ws-client";

export interface RealtimeContextValue {
  wsStatus: WsConnectionStatus;
  rttMs: number | null;
  transportMode: TransportMode;
  isLiveWs: boolean;
  reconnectNow: () => void;
  onEvent: (eventName: string, listener: (data: unknown) => void) => () => void;
}

const RealtimeContext = createContext<RealtimeContextValue | null>(null);

export function RealtimeProvider({ children }: { children: React.ReactNode }) {
  const { handleUnauthorized } = useAuth();
  const { preferences } = usePreferences();
  const [wsStatus, setWsStatus] = useState<WsConnectionStatus>(() => wsClient.getStatus());
  const [rttMs, setRttMs] = useState<number | null>(() => wsClient.getRttMs());

  useEffect(() => {
    const unsub = wsClient.subscribeStatus((nextStatus, nextRtt) => {
      setWsStatus(nextStatus);
      setRttMs(nextRtt);
      if (nextStatus === "unauthorized") {
        handleUnauthorized();
      }
    });
    return unsub;
  }, [handleUnauthorized]);

  useEffect(() => {
    if (preferences.transportMode === "ws") {
      wsClient.connect();
    } else {
      wsClient.disconnect();
    }
  }, [preferences.transportMode]);

  useEffect(() => {
    return () => {
      wsClient.disconnect();
    };
  }, []);

  const reconnectNow = useCallback(() => {
    wsClient.reconnectNow();
  }, []);

  const onEvent = useCallback((eventName: string, listener: (data: unknown) => void) => {
    return wsClient.onEvent(eventName, listener);
  }, []);

  const isLiveWs =
    preferences.transportMode === "ws" &&
    wsStatus !== "fallback_http" &&
    wsStatus !== "unauthorized";

  const value = useMemo<RealtimeContextValue>(
    () => ({
      wsStatus,
      rttMs,
      transportMode: preferences.transportMode,
      isLiveWs,
      reconnectNow,
      onEvent,
    }),
    [wsStatus, rttMs, preferences.transportMode, isLiveWs, reconnectNow, onEvent],
  );

  return <RealtimeContext value={value}>{children}</RealtimeContext>;
}

// eslint-disable-next-line react-refresh/only-export-components
export function useRealtime(): RealtimeContextValue {
  const ctx = useContext(RealtimeContext);
  if (!ctx) {
    throw new Error("useRealtime must be used within RealtimeProvider");
  }
  return ctx;
}

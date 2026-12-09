import { useCallback, useEffect, useRef, useState } from "react";
import { useRealtime } from "@/context/realtime-provider";
import { wsClient, type PushMode, type WsRpcError } from "@/lib/ws-client";

export interface UseRealtimeSubscriptionOptions<T> {
  topic: string;
  params?: Record<string, unknown>;
  enabled?: boolean;
  pollIntervalMs?: number;
  autoRefresh?: boolean;
  trackLastUpdated?: boolean;
  onData: (data: T, mode: PushMode) => void;
  onError?: (error: unknown) => void;
  httpFetcher: (signal: AbortSignal) => Promise<T>;
}

export interface UseRealtimeSubscriptionResult {
  isLiveWs: boolean;
  isRefreshing: boolean;
  lastUpdated: string | null;
  errorMsg: string | null;
  refreshNow: () => void;
}

export function useRealtimeSubscription<T>(
  options: UseRealtimeSubscriptionOptions<T>,
): UseRealtimeSubscriptionResult {
  const {
    topic,
    params,
    enabled = true,
    pollIntervalMs = 5000,
    autoRefresh = true,
    trackLastUpdated = true,
    onData,
    onError,
    httpFetcher,
  } = options;
  const { isLiveWs } = useRealtime();
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [lastUpdated, setLastUpdated] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const onDataRef = useRef(onData);
  const onErrorRef = useRef(onError);
  const httpFetcherRef = useRef(httpFetcher);
  onDataRef.current = onData;
  onErrorRef.current = onError;
  httpFetcherRef.current = httpFetcher;

  const paramsKey = JSON.stringify(params ?? {});
  const pendingHttp = useRef<AbortController | null>(null);

  const fetchViaHttp = useCallback(async (skipIfPending = false) => {
    if (skipIfPending && pendingHttp.current) return;
    pendingHttp.current?.abort();
    const controller = new AbortController();
    pendingHttp.current = controller;
    setIsRefreshing(true);
    try {
      const data = await httpFetcherRef.current(controller.signal);
      if (controller.signal.aborted) return;
      onDataRef.current(data, "snapshot");
      setErrorMsg(null);
      if (trackLastUpdated) setLastUpdated(new Date().toLocaleTimeString("zh-CN", { hour12: false }));
    } catch (err) {
      if (!controller.signal.aborted) {
        const msg = err instanceof Error ? err.message : "Failed to load data";
        setErrorMsg(msg);
        onErrorRef.current?.(err);
      }
    } finally {
      if (pendingHttp.current === controller) {
        pendingHttp.current = null;
        if (!controller.signal.aborted) setIsRefreshing(false);
      }
    }
  }, [trackLastUpdated]);

  const refreshNow = useCallback(() => {
    if (isLiveWs && wsClient.isConnected()) {
      const controller = new AbortController();
      setIsRefreshing(true);
      const parsedParams = JSON.parse(paramsKey) as Record<string, unknown>;
      void wsClient
        .request<T>(topic, parsedParams, { signal: controller.signal })
        .then((data) => {
          onDataRef.current(data, "snapshot");
          setErrorMsg(null);
          if (trackLastUpdated) setLastUpdated(new Date().toLocaleTimeString("zh-CN", { hour12: false }));
        })
        .catch((err: unknown) => {
          const msg = err instanceof Error ? err.message : "Failed to refresh";
          setErrorMsg(msg);
          onErrorRef.current?.(err);
        })
        .finally(() => {
          setIsRefreshing(false);
        });
      return;
    }
    void fetchViaHttp(false);
  }, [fetchViaHttp, isLiveWs, paramsKey, topic, trackLastUpdated]);

  useEffect(() => {
    if (!enabled) return;

    if (isLiveWs) {
      if (!autoRefresh) {
        // When paused in WS mode, perform one-shot initial fetch via WS (or HTTP fallback) without subscribing.
        refreshNow();
        return;
      }
      setIsRefreshing(true);
      const parsedParams = JSON.parse(paramsKey) as Record<string, unknown>;
      const unsub = wsClient.subscribe(
        topic,
        parsedParams,
        (data, mode) => {
          onDataRef.current(data as T, mode);
          setErrorMsg(null);
          setIsRefreshing(false);
          if (trackLastUpdated) setLastUpdated(new Date().toLocaleTimeString("zh-CN", { hour12: false }));
        },
        (err: WsRpcError) => {
          setErrorMsg(err.message);
          setIsRefreshing(false);
          onErrorRef.current?.(err);
        },
      );
      return () => {
        unsub();
      };
    }

    // HTTP parallel / fallback mode
    void fetchViaHttp(false);
    if (!autoRefresh || pollIntervalMs <= 0) {
      return () => {
        pendingHttp.current?.abort();
        pendingHttp.current = null;
      };
    }
    const timer = window.setInterval(() => {
      void fetchViaHttp(true);
    }, pollIntervalMs);
    return () => {
      window.clearInterval(timer);
      pendingHttp.current?.abort();
      pendingHttp.current = null;
    };
  }, [autoRefresh, enabled, fetchViaHttp, isLiveWs, paramsKey, pollIntervalMs, refreshNow, topic, trackLastUpdated]);

  return {
    isLiveWs,
    isRefreshing,
    lastUpdated,
    errorMsg,
    refreshNow,
  };
}

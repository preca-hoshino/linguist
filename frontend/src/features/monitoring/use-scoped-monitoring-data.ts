import { useEffect, useState } from "react";
import type { ModelType } from "@/features/catalog/types";
import type { MonitoringQueryParams } from "./api";

interface ScopedMonitoringOptions<T> {
  modelType: ModelType | "";
  baseData: T | null;
  baseLoading: boolean;
  queryParams: MonitoringQueryParams;
  autoRefresh: boolean;
  pollIntervalMs: number;
  fetcher: (params: MonitoringQueryParams, signal: AbortSignal) => Promise<T>;
}

/**
 * Reuses `baseData` with zero extra network calls when `modelType` is `""` (all types),
 * and fetches a sliced response only while a specific model type is selected on that card.
 */
export function useScopedMonitoringData<T>({
  modelType,
  baseData,
  baseLoading,
  queryParams,
  autoRefresh,
  pollIntervalMs,
  fetcher,
}: ScopedMonitoringOptions<T>): { data: T | null; loading: boolean } {
  const [state, setState] = useState<{ key: string; data: T } | null>(null);
  const [fetchingKey, setFetchingKey] = useState<string | null>(null);
  const requestKey = modelType ? JSON.stringify({ ...queryParams, modelType }) : "";

  useEffect(() => {
    if (!modelType) return;
    let active = true;
    const controller = new AbortController();
    const scopedParams: MonitoringQueryParams = { ...queryParams, modelType };

    const load = (showSkeleton: boolean) => {
      if (showSkeleton) setFetchingKey(requestKey);
      void fetcher(scopedParams, controller.signal)
        .then((res) => {
          if (active) setState({ key: requestKey, data: res });
        })
        .catch(() => {})
        .finally(() => {
          if (active) setFetchingKey((prev) => (prev === requestKey ? null : prev));
        });
    };

    load(true);
    const timer = autoRefresh
      ? window.setInterval(() => {
          load(false);
        }, pollIntervalMs)
      : null;
    return () => {
      active = false;
      controller.abort();
      if (timer !== null) window.clearInterval(timer);
    };
  }, [autoRefresh, fetcher, modelType, pollIntervalMs, queryParams, requestKey]);

  if (!modelType) {
    return { data: baseData, loading: baseLoading };
  }
  const matched = state?.key === requestKey ? state.data : null;
  return {
    data: matched,
    loading: matched === null && fetchingKey === requestKey,
  };
}

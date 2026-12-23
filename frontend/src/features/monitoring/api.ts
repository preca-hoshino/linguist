import { transportRpc } from "@/lib/transport";
import type {
  CostMonitoringResponse,
  ErrorsMonitoringResponse,
  PerformanceMonitoringResponse,
  RoutingMonitoringResponse,
  RuntimeMonitoringResponse,
  ScriptsMonitoringResponse,
  StorageMonitoringResponse,
  TimeRangeKey,
  TrafficMonitoringResponse,
} from "./types";

export interface MonitoringQueryParams {
  range: TimeRangeKey;
  modelType?: string;
  startTime?: string;
  endTime?: string;
}

function buildMonitoringQuery(params: MonitoringQueryParams): string {
  const search = new URLSearchParams();
  search.set("range", params.range);
  search.set("granularity", "auto");
  if (params.modelType) search.set("model_type", params.modelType);
  if (params.startTime) search.set("start_time", params.startTime);
  if (params.endTime) search.set("end_time", params.endTime);
  return `?${search.toString()}`;
}

async function fetchMonitoringJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  const res = await fetch(url, { credentials: "same-origin", signal });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} loading ${url}`);
  }
  return (await res.json()) as T;
}

export function toWsMonitoringParams(params: MonitoringQueryParams): Record<string, unknown> {
  return {
    range: params.range,
    granularity: "auto",
    ...(params.modelType ? { modelType: params.modelType } : {}),
    ...(params.startTime ? { startTime: params.startTime } : {}),
    ...(params.endTime ? { endTime: params.endTime } : {}),
  };
}

export function fetchTrafficMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<TrafficMonitoringResponse> {
  return transportRpc<TrafficMonitoringResponse>({
    method: "monitoring.traffic",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<TrafficMonitoringResponse>(
        `/api/v1/stats/monitoring/traffic${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchPerformanceMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<PerformanceMonitoringResponse> {
  return transportRpc<PerformanceMonitoringResponse>({
    method: "monitoring.performance",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<PerformanceMonitoringResponse>(
        `/api/v1/stats/monitoring/performance${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchRoutingMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<RoutingMonitoringResponse> {
  return transportRpc<RoutingMonitoringResponse>({
    method: "monitoring.routing",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<RoutingMonitoringResponse>(
        `/api/v1/stats/monitoring/routing${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchErrorsMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<ErrorsMonitoringResponse> {
  return transportRpc<ErrorsMonitoringResponse>({
    method: "monitoring.errors",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<ErrorsMonitoringResponse>(
        `/api/v1/stats/monitoring/errors${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchCostMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<CostMonitoringResponse> {
  return transportRpc<CostMonitoringResponse>({
    method: "monitoring.cost",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<CostMonitoringResponse>(
        `/api/v1/stats/monitoring/cost${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchScriptsMonitoring(
  params: MonitoringQueryParams,
  signal?: AbortSignal,
): Promise<ScriptsMonitoringResponse> {
  return transportRpc<ScriptsMonitoringResponse>({
    method: "monitoring.scripts",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<ScriptsMonitoringResponse>(
        `/api/v1/stats/monitoring/scripts${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchRuntimeMonitoring(
  params: MonitoringQueryParams | string,
  signal?: AbortSignal,
): Promise<RuntimeMonitoringResponse> {
  if (typeof params === "string") {
    return transportRpc<RuntimeMonitoringResponse>({
      method: "monitoring.runtime",
      params: { window: params },
      signal,
      httpFallback: (sig) =>
        fetchMonitoringJson<RuntimeMonitoringResponse>(
          `/api/v1/stats/monitoring/runtime?window=${encodeURIComponent(params)}`,
          sig,
        ),
    });
  }
  return transportRpc<RuntimeMonitoringResponse>({
    method: "monitoring.runtime",
    params: toWsMonitoringParams(params),
    signal,
    httpFallback: (sig) =>
      fetchMonitoringJson<RuntimeMonitoringResponse>(
        `/api/v1/stats/monitoring/runtime${buildMonitoringQuery(params)}`,
        sig,
      ),
  });
}

export function fetchStorageMonitoring(
  signal?: AbortSignal,
): Promise<StorageMonitoringResponse> {
  return fetchMonitoringJson<StorageMonitoringResponse>(
    "/api/v1/stats/monitoring/storage",
    signal,
  );
}

export function formatCompactNumber(value: number): string {
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(2)}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}K`;
  return Math.round(value).toLocaleString("en-US");
}

export function formatMs(value: number): string {
  if (value >= 60_000) return `${(value / 60_000).toFixed(2)} min`;
  if (value >= 1000) return `${(value / 1000).toFixed(2)}s`;
  if (value > 0 && value < 10) return `${value.toFixed(1)}ms`;
  return `${Math.round(value)}ms`;
}

export function formatMoney(value: number, currency: string | null): string {
  const prefix = currency === "CNY" ? "¥" : currency === "USD" ? "$" : currency ? `${currency} ` : "$";
  if (value > 0 && value < 0.01) return `${prefix}${value.toFixed(4)}`;
  return `${prefix}${value.toFixed(2)}`;
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${Math.round(bytes)} B`;
}

export function formatBps(bps: number): string {
  return `${formatBytes(bps)}/s`;
}

export function formatUptime(secs: number): string {
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h ${mins}m`;
  if (hours > 0) return `${hours}h ${mins}m`;
  return `${mins}m ${secs % 60}s`;
}

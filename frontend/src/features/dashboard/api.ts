import { transportRpc } from "@/lib/transport";
import type {
  DailyModelDay,
  LeaderboardItem,
  LeaderboardSort,
  OverviewResponse,
  RecentRequestsResponse,
} from "./types";

const MODEL_PALETTE = [
  "#4B7FFF",
  "#14B8A6",
  "#6366F1",
  "#F59E0B",
  "#EC4899",
  "#0EA5E9",
  "#10B981",
  "#8B5CF6",
  "#EF4444",
  "#06B6D4",
] as const;

export function modelColor(modelKey: string): string {
  let hash = 2166136261;
  for (let i = 0; i < modelKey.length; i += 1) {
    hash ^= modelKey.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  const idx = Math.abs(hash) % MODEL_PALETTE.length;
  return MODEL_PALETTE[idx] ?? "#4B7FFF";
}

export function formatTokens(value: number): string {
  if (value >= 1_000_000_000) {
    return `${(value / 1_000_000_000).toFixed(2)}B`;
  }
  if (value >= 1_000_000) {
    return `${(value / 1_000_000).toFixed(2)}M`;
  }
  if (value >= 1_000) {
    return `${(value / 1_000).toFixed(1)}K`;
  }
  return value.toLocaleString("en-US");
}

export function formatInteger(value: number): string {
  return Math.round(value).toLocaleString("en-US");
}

export function formatLatencyParts(ms: number | null | undefined): { value: string; unit: string } {
  if (ms == null || !Number.isFinite(ms) || ms <= 0) {
    return { value: "—", unit: "" };
  }
  if (ms < 1000) {
    return { value: String(Math.round(ms)), unit: "ms" };
  }
  return { value: (ms / 1000).toFixed(2), unit: "s" };
}

async function fetchJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  const res = await fetch(url, { credentials: "same-origin", signal });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} loading ${url}`);
  }
  return (await res.json()) as T;
}

function buildQuery(params: Record<string, string | number | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, val] of Object.entries(params)) {
    if (val !== undefined && val !== "") {
      search.set(key, String(val));
    }
  }
  const qs = search.toString();
  return qs ? `?${qs}` : "";
}

export async function fetchOverview(
  projectId: string,
  providerId: string,
  days = 365,
  signal?: AbortSignal,
  modelType?: string,
): Promise<OverviewResponse> {
  const qs = buildQuery({
    project_id: projectId,
    provider_id: providerId,
    model_type: modelType,
    days,
  });
  return transportRpc<OverviewResponse>({
    method: "stats.overview",
    params: {
      projectId,
      providerId,
      ...(modelType ? { modelType } : {}),
      days,
    },
    signal,
    httpFallback: (sig) => fetchJson<OverviewResponse>(`/api/v1/stats/overview${qs}`, sig),
  });
}

export async function fetchLeaderboard(
  projectId: string,
  providerId: string,
  days: number | undefined,
  sort: LeaderboardSort,
  signal?: AbortSignal,
  modelType?: string,
): Promise<LeaderboardItem[]> {
  const qs = buildQuery({
    project_id: projectId,
    provider_id: providerId,
    model_type: modelType,
    days,
    sort,
  });
  return transportRpc<LeaderboardItem[]>({
    method: "stats.leaderboard",
    params: {
      projectId,
      providerId,
      ...(modelType ? { modelType } : {}),
      ...(days !== undefined ? { days } : {}),
      sort,
    },
    signal,
    httpFallback: (sig) => fetchJson<LeaderboardItem[]>(`/api/v1/stats/leaderboard${qs}`, sig),
  });
}

export async function fetchDailyModels(
  projectId: string,
  providerId: string,
  days: number,
  signal?: AbortSignal,
  modelType?: string,
): Promise<DailyModelDay[]> {
  const qs = buildQuery({
    project_id: projectId,
    provider_id: providerId,
    model_type: modelType,
    days,
  });
  return transportRpc<DailyModelDay[]>({
    method: "stats.dailyModels",
    params: {
      projectId,
      providerId,
      ...(modelType ? { modelType } : {}),
      days,
    },
    signal,
    httpFallback: (sig) => fetchJson<DailyModelDay[]>(`/api/v1/stats/daily-models${qs}`, sig),
  });
}

export interface RecentRequestsParams {
  projectId?: string;
  providerId?: string;
  modelId?: string;
  modelType?: string;
  status?: string;
  startTime?: string;
  endTime?: string;
  page?: number;
  pageSize?: number;
}

export async function fetchRecentRequests(
  params: RecentRequestsParams,
  signal?: AbortSignal,
): Promise<RecentRequestsResponse> {
  const qs = buildQuery({
    project_id: params.projectId,
    provider_id: params.providerId,
    model_id: params.modelId,
    model_type: params.modelType,
    status: params.status,
    start_time: params.startTime,
    end_time: params.endTime,
    page: params.page,
    page_size: params.pageSize,
  });
  return transportRpc<RecentRequestsResponse>({
    method: "stats.recentRequests",
    params: {
      projectId: params.projectId,
      providerId: params.providerId,
      modelId: params.modelId,
      ...(params.modelType ? { modelType: params.modelType } : {}),
      status: params.status,
      startTime: params.startTime,
      endTime: params.endTime,
      page: params.page,
      pageSize: params.pageSize,
    },
    signal,
    httpFallback: (sig) =>
      fetchJson<RecentRequestsResponse>(`/api/v1/stats/recent-requests${qs}`, sig),
  });
}

export interface McpOverviewResponse {
  summary: {
    totalCalls: number;
    todayCalls: number;
    successCalls: number;
    errorCalls: number;
    transportErrors: number;
    rpcErrors: number;
    toolErrors: number;
    totalBytes: number;
    avgDurationMs: number;
    currentRpm: number;
    costTotals: { currency: string; amount: number }[];
  };
  days: { date: string; callCount: number; successCount: number }[];
}

export interface McpLeaderboardItem {
  mcpServerId: string;
  mcpServerSlug: string;
  mcpServerName: string;
  mcpServerIcon: string;
  toolName: string;
  callCount: number;
  successCount: number;
  totalBytes: number;
  avgDurationMs: number;
  successRate: number;
}

export interface DailyMcpDay {
  date: string;
  totalCalls: number;
  servers: {
    serverId: string;
    serverSlug?: string;
    serverName: string;
    serverIcon: string;
    calls: number;
  }[];
}

export function fetchMcpOverview(
  days: number,
  signal?: AbortSignal,
): Promise<McpOverviewResponse> {
  return fetchJson<McpOverviewResponse>(`/api/v1/stats/overview/mcp?days=${days}`, signal);
}

export function fetchMcpLeaderboard(
  days: number,
  sort = "calls",
  signal?: AbortSignal,
): Promise<McpLeaderboardItem[]> {
  return fetchJson<McpLeaderboardItem[]>(
    `/api/v1/stats/mcp-leaderboard?days=${days}&sort=${encodeURIComponent(sort)}`,
    signal,
  );
}

export function fetchDailyMcp(
  days: number,
  signal?: AbortSignal,
): Promise<DailyMcpDay[]> {
  return fetchJson<DailyMcpDay[]>(`/api/v1/stats/daily-mcp?days=${days}`, signal);
}

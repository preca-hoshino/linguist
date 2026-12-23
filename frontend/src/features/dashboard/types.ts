import type { ModelType } from "@/features/catalog/types";

export interface FilterEntityItem {
  id: string;
  slug?: string;
  name: string;
  icon: string;
}

export interface TopModelSummary {
  modelId: string;
  modelSlug?: string;
  modelName: string;
  modelIcon: string;
  totalTokens: number;
}

export interface OverviewSummary {
  totalTokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheHitRate: number;
  totalRequests: number;
  todayRequests?: number;
  errorRequests?: number;
  avgTtftMs?: number | null;
  avgDecodeTps?: number | null;
  avgTotalDurationMs?: number | null;
  avgGatewayOverheadMs?: number | null;
  currentRpm?: number;
  currentTpm?: number;
  activeStreakDays: number;
  topModel: TopModelSummary | null;
}

export interface ContributionDayCell {
  date: string;
  totalTokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  requestCount: number;
  successCount?: number;
}

export interface OverviewResponse {
  title: string;
  timezone: string;
  projects: FilterEntityItem[];
  providers: FilterEntityItem[];
  summary: OverviewSummary;
  days: ContributionDayCell[];
}

export interface LeaderboardItem {
  modelId: string;
  modelSlug?: string;
  modelName: string;
  modelIcon: string;
  providerId: string;
  providerSlug?: string;
  providerName: string;
  providerIcon: string;
  avgDecodeTps: number;
  weightedDecodeTps?: number;
  p50DecodeTps: number;
  p90DecodeTps: number;
  avgE2eTps: number;
  avgTtftMs: number;
  p50TtftMs?: number;
  p90TtftMs?: number;
  avgTotalDurationMs?: number;
  successRate?: number;
  httpSuccessRate?: number;
  requestCount: number;
  totalRequests?: number;
  totalTokens: number;
}

export interface DailyModelSlice {
  modelId: string;
  modelSlug?: string;
  modelName: string;
  modelIcon?: string;
  providerId: string;
  providerName?: string;
  providerIcon?: string;
  totalTokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
}

export interface DailyModelDay {
  date: string;
  models: DailyModelSlice[];
}

export interface RecentRequestItem {
  probe?: {
    status: "healthy" | "degraded" | "error";
    reasons: string[];
    decision?: { kind: string; reason?: string; scriptName?: string; applied?: boolean; failed?: boolean };
  };
  requestUid: string;
  createdAt: string;
  projectId: string;
  projectSlug?: string;
  projectName: string;
  projectIcon: string;
  callModelId: string;
  callModelSlug?: string;
  callModelName: string;
  callModelIcon: string;
  providerId: string;
  providerSlug?: string;
  providerName: string;
  providerIcon: string;
  modelId: string;
  modelSlug?: string;
  modelName: string;
  modelIcon: string;
  routeRuleId: string | null;
  routeRuleName?: string | null;
  routeRuleIcon?: string | null;
  routeRuleUnavailable?: boolean;
  attemptIndex: number;
  hasRetries?: boolean;
  statusCode: number;
  upstreamStatusCode?: number | null;
  downstreamStatusCode?: number | null;
  upstreamOutcome: string | null;
  downstreamOutcome: string | null;
  tokenSource: string;
  cacheHitRate: number | null;
  modelType?: ModelType;
  routeReason?: string | null;
  isStream: boolean;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  reasoningTokens: number;
  extraTokens: Record<string, number>;
  totalTokens: number;
  ttftMs: number;
  firstTokenObserved?: boolean | null;
  totalDurationMs: number;
  decodeTps: number;
  e2eTps: number;
  billingCurrency: string | null;
  billingAmount: string | null;
  billingConvertedAmount: string | null;
  billingStatus: string | null;
}

export interface RecentRequestsResponse {
  items: RecentRequestItem[];
  page: number;
  pageSize: number;
  total: number;
  totalPages: number;
  hasNext: boolean;
  displayCurrency: string | null;
  projects: FilterEntityItem[];
  providers: FilterEntityItem[];
  models: FilterEntityItem[];
}

export type WallMetric = "totalTokens" | "requestCount" | "cost";
export type LeaderboardSort =
  | "p50_decode_tps"
  | "weighted_decode_tps"
  | "p90_decode_tps"
  | "avg_e2e_tps"
  | "avg_decode_tps"
  | "p50_ttft_ms"
  | "p90_ttft_ms"
  | "avg_ttft_ms"
  | "avg_total_duration_ms"
  | "success_rate"
  | "http_success_rate";
export type DailyMetric = "totalTokens" | "inputTokens" | "outputTokens" | "cacheReadTokens";

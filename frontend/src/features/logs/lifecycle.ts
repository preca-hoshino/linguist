import type { ModelType } from "@/features/catalog/types";
import type { RecentRequestItem } from "@/features/dashboard/types";

export const REQUEST_PHASES = ["received", "sending", "waiting", "transferring", "completed", "failed"] as const;
export type RequestPhase = (typeof REQUEST_PHASES)[number];

export function parseRequestPhase(value?: string | null): RequestPhase | "" {
  if (value === "success") return "completed";
  if (value === "error") return "failed";
  return REQUEST_PHASES.find((phase) => phase === value) ?? "";
}

export function getLoggedRequestPhase(item: RecentRequestItem): "completed" | "failed" {
  const failed = item.statusCode >= 400 || item.upstreamOutcome === "stream_error"
    || item.downstreamOutcome === "error" || item.downstreamOutcome === "disconnected";
  return failed ? "failed" : "completed";
}

export interface LiveRequest {
  requestUid: string;
  attemptUid: string | null;
  version: number;
  phase: RequestPhase;
  createdAt: string;
  updatedAt: string;
  projectId: string;
  projectSlug: string;
  projectName: string;
  projectIcon: string;
  callModelId: string;
  callModelSlug: string;
  callModelName: string;
  callModelIcon: string;
  routeRuleId?: string | null;
  routeRuleName?: string | null;
  routeRuleIcon?: string | null;
  providerId: string;
  providerSlug: string;
  providerName: string;
  providerIcon: string;
  modelId: string;
  modelSlug: string;
  modelName: string;
  modelIcon: string;
  attemptIndex: number;
  statusCode: number | null;
  errorCategory: string | null;
  modelType?: ModelType;
  isStream: boolean;
}

export function isTerminal(phase: RequestPhase): boolean {
  return phase === "completed" || phase === "failed";
}

export function isActivePhase(phase?: RequestPhase | ""): boolean {
  return !!phase && !isTerminal(phase);
}

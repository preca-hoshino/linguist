import type { RequestPhase } from "@/features/logs/lifecycle";

export interface ScriptEntity {
  id: string;
  name: string;
  slug: string;
  icon: string;
}
export type ScriptOwnerKind =
  | "provider"
  | "model"
  | "project"
  | "callModel"
  | "route"
  | "mcpServer"
  | "mcpTool"
  | "mcpEndpoint"
  | "mcpRoute";

export interface ScriptLog {
  invocationId: string;
  startedAt: string;
  executionStartedAt: string | null;
  completedAt: string | null;
  status: RequestPhase;
  durationMs: number | null;
  scriptId: string;
  scriptName: string;
  scriptSlug: string;
  owner: { kind: ScriptOwnerKind; entity: ScriptEntity; parent: ScriptEntity | null };
  hook: string;
  domain?: "model" | "mcp";
  decision?: string | null;
  requestUid: string | null;
  errorCategory: string | null;
  errorMessage: string | null;
  errorDetailSuppressed: boolean;
}
export interface ScriptLogsResponse {
  items: ScriptLog[];
  liveItems: ScriptLog[];
  available: Record<string, string[]>;
  dropped: number;
  page: number;
  pageSize: number;
  total: number;
  totalPages: number;
}

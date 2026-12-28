import type { McpCompiledBinding, ScriptItem } from "@/features/catalog/types";

export class McpApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = "McpApiError";
  }
}

async function fetchMcpJson<T>(path: string, signal: AbortSignal): Promise<T> {
  const response = await fetch(`/api/v1/mcp/${path}`, {
    credentials: "same-origin",
    signal,
  });
  const body: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const code =
      typeof body === "object" && body !== null && "error" in body && typeof body.error === "string"
        ? body.error
        : response.statusText;
    throw new McpApiError(response.status, code || `HTTP ${response.status}`);
  }
  return body as T;
}

export interface McpAuthoredTool {
  name?: string;
  description?: string;
}

export interface McpServerInfo {
  name?: string;
  version?: string;
}

export interface McpServerDetailItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  isSystem?: boolean;
  transportType: string;
  transportConfig?: Record<string, unknown>;
  healthEnabled?: boolean;
  healthMode?: string;
  healthToolName?: string | null;
  healthToolArgs?: Record<string, unknown> | null;
  hasCredentials?: boolean;
  is_system?: boolean;
  derivedTags?: string[];
  derivedHooks?: string[];
  toolCount?: number;
  scriptCount?: number;
  lastError?: string | null;
  protocolVersion?: string | null;
  syncedAt?: string | null;
  serverInfo?: McpServerInfo | null;
  tools?: McpAuthoredTool[];
  resources?: unknown[];
  prompts?: unknown[];
  scripts?: ScriptItem[];
}

export interface McpEndpointBindingItem {
  id: string;
  mcpServerId: string;
  serverSlug?: string;
  serverName?: string;
  serverIcon?: string;
  transportType?: string;
  fallbackServerId?: string | null;
  position?: number;
  enabled?: boolean;
  namespacePrefix?: string;
  allowTools?: string[] | null;
  denyTools?: string[];
  readOnlyOnly?: boolean;
}

export interface McpEndpointDetailItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  isSystem?: boolean;
  position?: number | null;
  allowQueryToken?: boolean;
  apiKey?: string;
  previousApiKeyExpiresAt?: string | null;
  bindingCount?: number;
  routeCount?: number;
  scriptCount?: number;
  derivedTags?: string[];
  derivedHooks?: string[];
  bindings?: McpEndpointBindingItem[];
  scripts?: ScriptItem[];
}

export interface McpRouteDetailItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  position?: number | null;
  bindingCount?: number;
  scriptCount?: number;
  derivedTags?: string[];
  derivedHooks?: string[];
  derivedBindings?: McpCompiledBinding[];
  scripts?: ScriptItem[];
}

async function fetchMcpDetail(
  path: string,
  id: string,
  signal: AbortSignal,
): Promise<{ item: unknown }> {
  const data = await fetchMcpJson<{ item?: unknown }>(
    `${path}/detail?id=${encodeURIComponent(id)}`,
    signal,
  );
  if (data.item === null || data.item === undefined) {
    throw new McpApiError(404, "not_found");
  }
  return { item: data.item };
}

export async function getMcpServerDetail(id: string, signal: AbortSignal) {
  const data = await fetchMcpDetail("servers", id, signal);
  return { item: data.item as McpServerDetailItem };
}

export async function getMcpEndpointDetail(id: string, signal: AbortSignal) {
  const data = await fetchMcpDetail("endpoints", id, signal);
  return { item: data.item as McpEndpointDetailItem };
}

export async function getMcpRouteDetail(id: string, signal: AbortSignal) {
  const data = await fetchMcpDetail("routes", id, signal);
  return { item: data.item as McpRouteDetailItem };
}

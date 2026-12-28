import { transportRpc } from "@/lib/transport";
import { WsRpcError } from "@/lib/ws-client";

export interface McpLimits {
  maxApiCalls: number;
  cpuTimeoutMs: number;
  wallTimeoutMs: number;
  maxOutputChars: number;
}

export interface McpInfo {
  enabled: boolean;
  path: string;
  authMode: string;
  tokenSource: "env" | "config" | "database" | "static" | null;
  canRotate: boolean;
  token: string | null;
  tokenUpdatedAt: string | null;
  readOnly: boolean;
  redactSecrets: boolean;
  limits: McpLimits;
}

export class McpApiError extends Error {
  constructor(
    readonly status: number,
    readonly code?: string,
    readonly detail?: string,
  ) {
    super(detail ? `${code ?? "error"}: ${detail}` : `MCP request failed: HTTP ${status}`);
  }
}

async function requestJson<T>(path: string, init: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    credentials: "same-origin",
  });
  const body: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const code =
      typeof body === "object" && body !== null && "error" in body && typeof body.error === "string"
        ? body.error
        : undefined;
    const message =
      typeof body === "object" && body !== null && "message" in body && typeof body.message === "string"
        ? body.message
        : undefined;
    throw new McpApiError(response.status, code, message);
  }
  return body as T;
}

async function mcpTransport<T>(options: Parameters<typeof transportRpc<T>>[0]): Promise<T> {
  try {
    return await transportRpc<T>(options);
  } catch (err) {
    if (err instanceof WsRpcError) {
      throw new McpApiError(err.status, err.code, err.detail);
    }
    throw err;
  }
}

export function fetchMcpInfo(signal?: AbortSignal): Promise<McpInfo> {
  return mcpTransport<McpInfo>({
    method: "mcp.info",
    signal,
    httpFallback: (s) =>
      requestJson<McpInfo>("/api/v1/mcp/info", {
        method: "GET",
        signal: s,
      }),
  });
}

export interface McpHourlyBucket {
  hour: string;
  calls: number;
  errors: number;
  emptySearches: number;
  truncated: number;
}

export interface McpMetrics {
  summary: {
    calls: number;
    errors: number;
    errorRate: number;
    emptySearches: number;
    emptySearchRate: number;
    truncated: number;
    avgDurationMs: number;
    avgResultBytes: number;
    startedAt: number;
  };
  tools: Record<string, number>;
  operations: Record<string, number>;
  errorsByCode: Record<string, number>;
  hourly: McpHourlyBucket[];
}

export function fetchMcpMetrics(signal?: AbortSignal): Promise<McpMetrics> {
  return mcpTransport<McpMetrics>({
    method: "mcp.metrics",
    signal,
    httpFallback: (s) =>
      requestJson<McpMetrics>("/api/v1/mcp/metrics", {
        method: "GET",
        signal: s,
      }),
  });
}

export function rotateMcpToken(csrfToken: string): Promise<McpInfo> {
  return mcpTransport<McpInfo>({
    method: "mcp.token.rotate",
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<McpInfo>("/api/v1/mcp/token/rotate", {
        method: "POST",
        headers: {
          "X-CSRF-Token": csrfToken,
        },
      }),
  });
}

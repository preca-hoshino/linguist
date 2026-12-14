/**
 * Linguist v2 script authoring contract.
 * Scripts are standalone TypeScript/JavaScript modules exporting only named lifecycle hooks,
 * `tags`, and `meta`. Legacy `onRequest`, inline script bodies, and default exports are invalid.
 */
type ScriptScope =
  | "project"
  | "callModel"
  | "route"
  | "model"
  | "provider"
  | "mcpEndpoint"
  | "mcpServer"
  | "mcpTool";
type JsonPrimitive = string | number | boolean | null;
type JsonValue = JsonPrimitive | JsonValue[] | { [key: string]: JsonValue };

interface EntityInfo {
  readonly id: string;
  readonly slug: string;
  readonly name: string;
  readonly icon: string;
  readonly tags: readonly string[];
  readonly meta: Readonly<Record<string, unknown>>;
}

interface RequestSummary {
  readonly requestId: string;
  readonly attemptId?: string;
  readonly attempt: number;
  readonly isStream: boolean;
  readonly project: EntityInfo;
  readonly callModel: EntityInfo;
}

type ProbeStatus = "healthy" | "degraded" | "error";
interface HealthStats {
  readonly total: number;
  readonly healthy: number;
  readonly degraded: number;
  readonly error: number;
  readonly healthyRate: number | null;
  readonly availabilityRate: number | null;
  readonly avgDurationMs: number | null;
}
interface HealthCheckContext {
  readonly provider: EntityInfo;
  readonly model: EntityInfo;
  readonly result: { readonly status: ProbeStatus; readonly reasons: readonly string[]; readonly durationMs: number; readonly statusCode: number | null; readonly checkedAt: string };
  readonly previousStatus: ProbeStatus | null;
  readonly streak: Readonly<Record<ProbeStatus | "unhealthy", number>>;
  readonly stats: { readonly lastHour: HealthStats; readonly last24Hours: HealthStats };
  readonly availability: { readonly suspended: boolean; readonly suspendedAt: string | null; readonly reason: string | null };
}
type HealthCheckDecision = { readonly kind: "continue" | "suspend" | "resume"; readonly reason?: string };
interface CandidateItem {
  /** Provider's designated probe model, not this endpoint's business metrics. */
  readonly health: {
    readonly status: ProbeStatus | "unknown";
    readonly durationMs: number | null;
    readonly checkedAt: string | null;
    readonly healthyRate1h: number | null;
    readonly healthyRate24h: number | null;
    readonly consecutiveErrors: number;
    readonly probeModelId: string | null;
  };
  readonly provider: EntityInfo;
  readonly model: EntityInfo;
  readonly metrics: {
    readonly avgDecodeTps?: number;
    readonly p50DecodeTps?: number;
    readonly avgTtftMs?: number;
    readonly errorRate?: number;
  };
}

interface RouteEndpoint {
  readonly providerId: string;
  readonly modelId: string;
  /** Maximum attempts for this endpoint, including its initial request. */
  readonly maxAttempts?: number;
}

interface RequestPatch {
  readonly headers?: Readonly<Record<string, string | null>>;
  readonly body?: Readonly<Record<string, JsonValue>>;
  readonly timeoutMs?: number;
}

/** Input presented after client authentication, once per client request. */
interface IngressContext {
  readonly request: RequestSummary & {
    readonly method: string;
    readonly path: string;
    readonly headers: Readonly<Record<string, string>>;
    readonly body: Readonly<Record<string, JsonValue>>;
  };
  readonly constraints: {
    readonly allowedProviderIds: readonly string[] | null;
    readonly maxAttempts: number | null;
    readonly state: Readonly<Record<string, JsonValue>>;
  };
}

interface IngressConstraintsPatch {
  readonly allowedProviderIds?: readonly string[];
  readonly maxAttempts?: number;
}

type IngressDecision =
  | { readonly kind: "continue"; readonly request?: RequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>>; readonly constraints?: IngressConstraintsPatch }
  | { readonly kind: "reject"; readonly statusCode: number; readonly message: string }
  | { readonly kind: "respondLocal"; readonly statusCode: number; readonly headers?: Readonly<Record<string, string>>; readonly body: JsonValue };

/** Candidate selection happens once; the host validates and freezes the resulting plan. */
interface RouteContext {
  readonly request: RequestSummary & { readonly body: Readonly<Record<string, JsonValue>> };
  readonly candidates: readonly CandidateItem[];
  readonly constraints: {
    readonly allowedProviderIds: readonly string[] | null;
    readonly maxAttempts: number | null;
  };
  readonly state: Readonly<Record<string, JsonValue>>;
}

type RouteDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "skip"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "selectRoute"; readonly target: RouteEndpoint; readonly fallbacks?: readonly RouteEndpoint[]; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "reject"; readonly statusCode: number; readonly message: string };

/** Per-upstream-attempt preparation. Credentials are host-bound references, never secrets. */
interface PrepareAttemptContext {
  readonly request: RequestSummary & { readonly body: Readonly<Record<string, JsonValue>>; readonly headers: Readonly<Record<string, string>> };
  readonly route: { readonly ruleId: string | null; readonly target: RouteEndpoint; readonly attempt: number };
  readonly provider: EntityInfo & { readonly credentialRef: string };
  readonly model: EntityInfo & { readonly upstreamModel: string };
}

type PrepareAttemptDecision =
  | { readonly kind: "continue"; readonly request?: RequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "patchRequest"; readonly patch: RequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "reject"; readonly statusCode: number; readonly message: string };

interface UpstreamResponseSummary {
  readonly statusCode: number;
  readonly protocol: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly contentType: string | null;
}

interface ResponseHeadersContext {
  readonly request: RequestSummary;
  readonly upstream: UpstreamResponseSummary;
  readonly state: Readonly<Record<string, JsonValue>>;
}

type ResponseHeadersDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "configureResponse"; readonly headers?: Readonly<Record<string, string | null>>; readonly buffer: "none" | "prefix" | "whole"; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface ResponseContext {
  readonly request: RequestSummary;
  readonly upstream: UpstreamResponseSummary;
  readonly originalJson: JsonValue;
  readonly responseState: Readonly<Record<string, JsonValue>>;
}

type ResponseDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceJson"; readonly body: JsonValue; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface StreamEventContext {
  readonly request: RequestSummary;
  readonly upstream: UpstreamResponseSummary;
  /** One parsed SSE event; transport chunks and protected protocol events are host-owned. */
  readonly event: { readonly event: string | null; readonly data: string };
  readonly responseState: Readonly<Record<string, JsonValue>>;
}

type StreamEventDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceDelta"; readonly delta: string; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "dropDelta"; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface UpstreamErrorContext {
  readonly request: RequestSummary;
  readonly error: {
    readonly category: "http" | "application" | "connection" | "timeout" | "protocol" | "stream";
    readonly message: string;
    readonly statusCode: number | null;
    readonly code: string | null;
    readonly type: string | null;
  };
  readonly downstream: { readonly committed: boolean; readonly statusCode: number | null };
}

type UpstreamErrorDecision =
  | { readonly kind: "continue" }
  | { readonly kind: "passThrough" }
  | { readonly kind: "nextCandidate" }
  | { readonly kind: "normalizeError"; readonly statusCode: number; readonly body: JsonValue }
  | { readonly kind: "emptyCompletion" };

type CostItemKind = "input" | "output" | "cache_read" | "cache_write" | "other";
interface BillingLineItem {
  readonly label: string;
  readonly amount: string | number;
  readonly kind?: CostItemKind;
  readonly quantity?: string;
  readonly unitPrice?: string;
}

/** Draft mutations are consumed only by the host billing pipeline after an upstream attempt. */
interface BillingDraft {
  setCurrency(currency: string): void;
  setStatus(status: "priced" | "estimated" | "free" | "unpriced"): void;
  addItem(item: BillingLineItem): void;
  addInput(label: string, amount: string | number, quantity?: string, unitPrice?: string): void;
  addOutput(label: string, amount: string | number, quantity?: string, unitPrice?: string): void;
  addCacheRead(label: string, amount: string | number, quantity?: string, unitPrice?: string): void;
  addCacheWrite(label: string, amount: string | number, quantity?: string, unitPrice?: string): void;
  addOther(label: string, amount: string | number, quantity?: string, unitPrice?: string): void;
  setTotal(currency: string, amount: string | number, label?: string): void;
  reset(): void;
  freeze(): void;
  setMeta(key: string, value: JsonValue): void;
  overrideUsage(patch: {
    inputTokens?: number;
    outputTokens?: number;
    cacheReadTokens?: number;
    cacheCreationTokens?: number;
    reasoningTokens?: number;
    extraTokens?: Record<string, number>;
  }): void;
}

interface ProviderInfo extends EntityInfo {
  /** Host-bound credential reference only; the secret remains in the gateway. */
  readonly credentialRef: string;
}

interface BillingContext {
  readonly requestStartedAtUtc: string;
  readonly completedAtUtc: string;
  readonly attempt: number;
  /** Upstream HTTP status code recorded for this attempt. */
  readonly statusCode: number;
  readonly isStream: boolean;
  readonly interrupted: boolean;
  readonly project: EntityInfo;
  readonly callModel: EntityInfo;
  readonly provider: ProviderInfo;
  readonly model: EntityInfo;
  readonly state: Readonly<Record<string, JsonValue>>;
  readonly timings: {
    readonly ttftMs: number;
    readonly totalDurationMs: number;
    readonly generationDurationMs: number;
    readonly decodeTps: number;
  };
  readonly tokens: {
    readonly input: number;
    readonly output: number;
    readonly cacheRead: number;
    readonly cacheCreation: number;
    readonly reasoning: number;
    readonly total: number;
    readonly extra: Readonly<Record<string, number>>;
    readonly source: "upstream_usage" | "fallback_estimated" | "upstream_error";
  };
  readonly rawUsage: JsonValue | null;
  readonly draft: BillingDraft;
}

interface FinalizeContext {
  readonly request: RequestSummary;
  readonly route: { readonly ruleId: string | null; readonly attempts: number };
  readonly upstream: { readonly statusCode: number | null; readonly outcome: string };
  readonly downstream: { readonly statusCode: number | null; readonly outcome: string };
  readonly state: Readonly<Record<string, JsonValue>>;
}

type FinalizeDecision =
  | { readonly kind: "continue"; readonly audit?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "audit"; readonly fields: Readonly<Record<string, JsonValue>> };

interface McpRequestPatch {
  readonly headers?: Readonly<Record<string, string | null>>;
  readonly query?: Readonly<Record<string, string | null>>;
  readonly env?: Readonly<Record<string, string | null>>;
  readonly body?: Readonly<Record<string, JsonValue>>;
  readonly timeoutMs?: number;
  readonly credentialSlot?: string;
}

interface McpCredentialSlotDescriptor {
  readonly id: string;
  readonly enabled: boolean;
}

interface McpIngressContext {
  readonly request: {
    readonly requestId: string;
    readonly attempt: number;
    readonly method: string;
    readonly callKind: "business" | "protocol";
    readonly toolName: string | null;
    readonly upstreamToolName: string | null;
    readonly endpoint: EntityInfo;
    readonly server: EntityInfo;
    readonly body: Readonly<Record<string, JsonValue>>;
    readonly headers: Readonly<Record<string, string | null>>;
    readonly query: Readonly<Record<string, string | null>>;
    readonly env: Readonly<Record<string, string | null>>;
  };
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpIngressDecision =
  | { readonly kind: "continue"; readonly request?: McpRequestPatch; readonly patch?: McpRequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>>; readonly timeoutMs?: number }
  | { readonly kind: "reject"; readonly statusCode?: number; readonly rpcErrorCode?: number; readonly message: string }
  | { readonly kind: "respondLocal"; readonly result?: JsonValue; readonly body?: JsonValue };

interface McpPrepareAttemptContext {
  readonly request: {
    readonly requestId: string;
    readonly attemptId: string;
    readonly attempt: number;
    readonly method: string;
    readonly callKind: "business" | "protocol" | "probe";
    readonly toolName: string | null;
    readonly upstreamToolName: string | null;
    readonly body: Readonly<Record<string, JsonValue>>;
    readonly headers: Readonly<Record<string, string | null>>;
    readonly query: Readonly<Record<string, string | null>>;
    readonly env: Readonly<Record<string, string | null>>;
  };
  readonly server: EntityInfo & {
    readonly transportType: "streamable_http" | "sse" | "stdio" | "builtin";
    readonly credentialRef: string;
    readonly credentialSlots: readonly McpCredentialSlotDescriptor[];
  };
  readonly tool: EntityInfo | null;
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpPrepareAttemptDecision =
  | { readonly kind: "continue"; readonly request?: McpRequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "patchRequest"; readonly patch: McpRequestPatch; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "reject"; readonly statusCode?: number; readonly rpcErrorCode?: number; readonly message: string };

interface McpStreamEventContext {
  readonly request: { readonly requestId: string; readonly attempt: number; readonly method: string; readonly toolName: string | null };
  readonly upstream: { readonly statusCode: number; readonly protocol: string };
  readonly event: { readonly event: string | null; readonly data: string; readonly json: JsonValue };
  readonly responseState: Readonly<Record<string, JsonValue>>;
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpStreamEventDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceDelta"; readonly delta: JsonValue; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "dropDelta"; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface McpResponseContext {
  readonly request: { readonly requestId: string; readonly attempt: number; readonly method: string; readonly toolName: string | null };
  readonly upstream: { readonly statusCode: number; readonly protocol: string; readonly isStream: boolean };
  readonly originalJson: JsonValue;
  readonly responseState: Readonly<Record<string, JsonValue>>;
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpResponseDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceJson"; readonly body: JsonValue; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface McpUpstreamErrorContext {
  readonly request: { readonly requestId: string; readonly attemptId: string; readonly attempt: number; readonly method: string; readonly toolName: string | null };
  readonly server: {
    readonly id: string;
    readonly slug: string;
    readonly name: string;
    readonly transportType: string;
    readonly credentialSlots: readonly McpCredentialSlotDescriptor[];
  };
  readonly error: {
    readonly category: "transport" | "http" | "jsonrpc";
    readonly statusCode: number | null;
    readonly rpcErrorCode: number | null;
    readonly message: string;
  };
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpUpstreamErrorDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "passThrough"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "retryAttempt"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "nextCandidate"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "normalizeError"; readonly statusCode: number; readonly rpcErrorCode?: number; readonly message?: string; readonly body?: JsonValue };

interface McpBillingContext {
  readonly request: { readonly requestId: string; readonly attempt: number; readonly method: string; readonly toolName: string | null };
  readonly endpoint: EntityInfo;
  readonly server: ProviderInfo;
  readonly tool: EntityInfo | null;
  readonly statusCode: number;
  readonly errorLayer: string | null;
  readonly durationMs: number;
  readonly requestBytes: number;
  readonly responseBytes: number;
  readonly state: Readonly<Record<string, JsonValue>>;
}

interface McpBillingResult {
  readonly status?: "priced" | "estimated" | "free" | "unpriced";
  readonly currency?: string;
  readonly amount?: string | number;
  readonly items?: readonly JsonValue[];
  readonly details?: JsonValue;
}

interface McpFinalizeContext {
  readonly request: { readonly requestId: string; readonly attempts: number; readonly method: string; readonly toolName: string | null };
  readonly endpoint: EntityInfo;
  readonly server: EntityInfo;
  readonly upstream: { readonly statusCode: number; readonly outcome: string };
  readonly downstream: { readonly statusCode: number; readonly outcome: string };
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpFinalizeDecision =
  | { readonly kind: "continue"; readonly audit?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "audit"; readonly fields: Readonly<Record<string, JsonValue>> };

interface McpRouteBindingSpec {
  /** Target MCP endpoint slug or ID (`mep_...`), or `"*"` for all endpoints. */
  readonly endpoint?: string;
  /** Multiple target MCP endpoint slugs or IDs. */
  readonly endpoints?: readonly string[];
  /** Primary upstream MCP server slug or ID (`msv_...`). */
  readonly server: string;
  /** Optional single fallback upstream MCP server slug or ID. */
  readonly fallbackServer?: string;
  /** Optional ordered fallback upstream MCP server slugs or IDs. */
  readonly fallbacks?: readonly string[];
  /** Optional tool-name namespace prefix (e.g. `"gh__"`). */
  readonly prefix?: string;
  /** Canonical alias for `prefix`. */
  readonly namespacePrefix?: string;
  /** Optional tool allowlist patterns (supports trailing `*`). */
  readonly allowTools?: readonly string[];
  /** Optional tool denylist patterns (supports trailing `*`). */
  readonly denyTools?: readonly string[];
  /** Restrict exposed and callable tools to read-only hints. */
  readonly readOnly?: boolean;
  /** Canonical alias for `readOnly`. */
  readonly readOnlyOnly?: boolean;
  /** Whether this static binding entry is active (default `true`). */
  readonly enabled?: boolean;
}

interface McpRouteServerCandidate {
  readonly id: string;
  readonly slug: string;
  readonly name: string;
  readonly icon: string;
  readonly transportType: "streamable_http" | "sse" | "stdio" | "builtin";
  readonly tags: readonly string[];
  readonly meta: Readonly<Record<string, JsonValue>>;
  readonly health: {
    readonly status: string;
    readonly suspended: boolean;
  };
}

interface McpListedTool {
  readonly name: string;
  readonly description?: string;
  readonly inputSchema?: JsonValue;
  readonly annotations?: Readonly<Record<string, JsonValue>>;
  readonly readOnlyHint?: boolean;
  readonly _serverId?: string;
  readonly _serverSlug?: string;
  readonly _upstreamName?: string;
  readonly [key: string]: JsonValue | undefined;
}

interface McpListToolsContext {
  readonly request: {
    readonly requestId: string;
    readonly endpoint: EntityInfo;
    readonly headers: Readonly<Record<string, string>>;
  };
  readonly route: EntityInfo;
  readonly tools: readonly McpListedTool[];
  readonly servers: readonly McpRouteServerCandidate[];
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpListToolsDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "skip"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceTools"; readonly tools: readonly McpListedTool[]; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "reject"; readonly statusCode?: number; readonly rpcErrorCode?: number; readonly message: string };

interface McpRouteContext {
  readonly request: {
    readonly requestId: string;
    readonly method: string;
    readonly callKind: "business" | "protocol";
    readonly toolName: string | null;
    readonly endpoint: EntityInfo;
    readonly body: Readonly<Record<string, JsonValue>>;
    readonly headers: Readonly<Record<string, string>>;
  };
  readonly route: EntityInfo;
  readonly matched: {
    readonly routeId: string | null;
    readonly serverId: string;
    readonly serverSlug: string;
    readonly fallbacks: readonly string[];
    readonly namespacePrefix: string;
    readonly upstreamToolName: string | null;
    readonly readOnlyOnly: boolean;
  } | null;
  readonly servers: readonly McpRouteServerCandidate[];
  readonly state: Readonly<Record<string, JsonValue>>;
}

type McpRouteDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "skip"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | {
      readonly kind: "selectRoute";
      readonly server: string;
      readonly fallbacks?: readonly string[];
      readonly upstreamToolName?: string;
      readonly readOnlyOnly?: boolean;
      readonly statePatch?: Readonly<Record<string, JsonValue>>;
    }
  | { readonly kind: "reject"; readonly statusCode?: number; readonly rpcErrorCode?: number; readonly message: string };

/** The only executable exports accepted by the v2 compiler. */
interface LifecycleHooks {
  onHealthCheck?: (context: HealthCheckContext) => Promise<HealthCheckDecision | undefined>;
  onIngress?: (context: IngressContext) => Promise<IngressDecision | undefined>;
  onRoute?: (context: RouteContext) => Promise<RouteDecision | undefined>;
  onPrepareAttempt?: (context: PrepareAttemptContext) => Promise<PrepareAttemptDecision | undefined>;
  onResponseHeaders?: (context: ResponseHeadersContext) => ResponseHeadersDecision | undefined;
  onResponse?: (context: ResponseContext) => ResponseDecision | undefined;
  onStreamEvent?: (context: StreamEventContext) => StreamEventDecision | undefined;
  onUpstreamError?: (context: UpstreamErrorContext) => Promise<UpstreamErrorDecision | undefined>;
  onBilling?: (context: BillingContext) => Promise<void | undefined>;
  onFinalize?: (context: FinalizeContext) => Promise<FinalizeDecision | undefined>;
  onMcpIngress?: (context: McpIngressContext) => Promise<McpIngressDecision | undefined>;
  onMcpListTools?: (context: McpListToolsContext) => Promise<McpListToolsDecision | undefined>;
  onMcpRoute?: (context: McpRouteContext) => Promise<McpRouteDecision | undefined>;
  onMcpPrepareAttempt?: (context: McpPrepareAttemptContext) => Promise<McpPrepareAttemptDecision | undefined>;
  onMcpStreamEvent?: (context: McpStreamEventContext) => McpStreamEventDecision | undefined;
  onMcpResponse?: (context: McpResponseContext) => McpResponseDecision | undefined;
  onMcpUpstreamError?: (context: McpUpstreamErrorContext) => Promise<McpUpstreamErrorDecision | undefined>;
  onMcpBilling?: (context: McpBillingContext) => Promise<McpBillingResult | undefined>;
  onMcpFinalize?: (context: McpFinalizeContext) => Promise<McpFinalizeDecision | undefined>;
}

interface HttpFetchOptions {
  method?: "GET" | "POST" | "PUT" | "DELETE";
  headers?: Record<string, string>;
  body?: string | Record<string, JsonValue>;
  timeoutMs?: number;
  cacheKey?: string;
  cacheTtlSecs?: number;
}

/** Host helpers are capability-gated by lifecycle stage; response hooks are synchronous/no-network. */
declare const linguist: {
  costPerMillion(tokens: number, ratePerMillion: string | number): string;
  decAdd(...values: Array<string | number>): string;
  decSub(a: string | number, b: string | number): string;
  decMul(a: string | number, b: string | number): string;
  tierBilling(ctx: BillingContext, spec: StandardPricingSpec): void;
  http: {
    fetchJson<T = unknown>(url: string, options?: HttpFetchOptions): Promise<T>;
    fetchText(url: string, options?: HttpFetchOptions): Promise<{ status: number; body: string }>;
  };
  /** Owner-scoped bounded runtime state (`msv_*`, `mep_*`, `prv_*`, etc.) shared across requests. */
  kv: {
    get<T = JsonValue>(key: string): T | null;
    set(key: string, value: JsonValue, ttlSecs?: number): boolean;
    del(key: string): boolean;
    incr(key: string, delta?: number, ttlSecs?: number): number | null;
  };
};

interface StandardPriceTier {
  minInputTokens: number;
  inputPrice: string;
  outputPrice: string;
  cacheReadPrice?: string | null;
  cacheWriteMode: "input" | "separate" | "unsupported";
  cacheWritePrice?: string | null;
}

interface StandardPricingSpec {
  currency: string;
  source?: string;
  maxInputTokens?: number | null;
  tiers: StandardPriceTier[];
}

const tags: readonly string[];
const meta: Readonly<Record<string, unknown>>;
const bindings: readonly McpRouteBindingSpec[];
const onIngress: LifecycleHooks["onIngress"];
const onRoute: LifecycleHooks["onRoute"];
const onPrepareAttempt: LifecycleHooks["onPrepareAttempt"];
const onResponseHeaders: LifecycleHooks["onResponseHeaders"];
const onResponse: LifecycleHooks["onResponse"];
const onStreamEvent: LifecycleHooks["onStreamEvent"];
const onUpstreamError: LifecycleHooks["onUpstreamError"];
const onBilling: LifecycleHooks["onBilling"];
const onHealthCheck: LifecycleHooks["onHealthCheck"];
const onFinalize: LifecycleHooks["onFinalize"];
const onMcpIngress: LifecycleHooks["onMcpIngress"];
const onMcpListTools: LifecycleHooks["onMcpListTools"];
const onMcpRoute: LifecycleHooks["onMcpRoute"];
const onMcpPrepareAttempt: LifecycleHooks["onMcpPrepareAttempt"];
const onMcpStreamEvent: LifecycleHooks["onMcpStreamEvent"];
const onMcpResponse: LifecycleHooks["onMcpResponse"];
const onMcpUpstreamError: LifecycleHooks["onMcpUpstreamError"];
const onMcpBilling: LifecycleHooks["onMcpBilling"];
const onMcpFinalize: LifecycleHooks["onMcpFinalize"];

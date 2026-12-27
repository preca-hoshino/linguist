/**
 * Linguist v2 script authoring contract.
 * Scripts are standalone TypeScript/JavaScript modules exporting only named lifecycle hooks,
 * `tags`, `meta`, `bindings`, and `configVersion`. Legacy `onRequest`, inline script bodies,
 * and default exports are invalid.
 */
type ScriptScope =
  | "project"
  | "callModel"
  | "route"
  | "model"
  | "provider"
  | "mcpEndpoint"
  | "mcpServer"
  | "mcpRoute"
  | "mcpTool";
type JsonPrimitive = string | number | boolean | null;
type JsonValue = JsonPrimitive | JsonValue[] | { [key: string]: JsonValue };

type ModelType = "chat" | "rerank" | "embedding" | "decision" | "image";

interface RequestSignals {
  readonly isStream: boolean;
  readonly hasTools: boolean;
  readonly hasImages: boolean;
  readonly messageCount: number;
  readonly estimatedInputChars: number;
  readonly details?: Readonly<Record<string, JsonValue>>;
}

interface EntityInfo {
  readonly id: string;
  readonly slug: string;
  readonly name: string;
  readonly icon: string;
  readonly modelType?: ModelType;
  readonly tags: readonly string[];
  readonly meta: Readonly<Record<string, unknown>>;
}

interface RequestSummary {
  readonly requestId: string;
  readonly attemptId?: string;
  readonly attempt: number;
  readonly modelType: ModelType;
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
    readonly avgLatencyMs?: number;
    readonly p95LatencyMs?: number;
    readonly sampleCount: number;
    readonly consecutiveErrors: number;
  };
}

interface RouteEndpoint {
  readonly providerId: string;
  readonly modelId: string;
  /** Maximum attempts for this endpoint, including its initial request (1..=5). */
  readonly maxAttempts?: number;
  /** Optional per-endpoint upstream timeout override in milliseconds. */
  readonly timeoutMs?: number;
  /** Optional per-endpoint HTTP status codes that trigger fallback. */
  readonly retryStatusCodes?: readonly number[];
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
  readonly request: RequestSummary & {
    readonly path: string;
    readonly headers: Readonly<Record<string, string>>;
    readonly signals: RequestSignals;
    readonly body: Readonly<Record<string, JsonValue>>;
  };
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
  | {
      readonly kind: "selectRoute";
      readonly target: RouteEndpoint;
      readonly fallbacks?: readonly RouteEndpoint[];
      readonly reason?: string;
      readonly rewriteResponseModel?: boolean;
      readonly statePatch?: Readonly<Record<string, JsonValue>>;
    }
  | { readonly kind: "reject"; readonly statusCode: number; readonly message: string };

/** Per-upstream-attempt preparation. Credentials are host-bound references, never secrets. */
interface PrepareAttemptContext {
  readonly request: RequestSummary & {
    readonly url: string;
    readonly body: Readonly<Record<string, JsonValue>>;
    readonly headers: Readonly<Record<string, string>>;
  };
  readonly route: { readonly ruleId: string | null; readonly target: RouteEndpoint; readonly attempt: number };
  readonly provider: EntityInfo & { readonly credentialRef: string };
  readonly model: EntityInfo & { readonly upstreamModel: string };
  readonly state: Readonly<Record<string, JsonValue>>;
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
  readonly attemptState: Readonly<Record<string, JsonValue>>;
  readonly state: Readonly<Record<string, JsonValue>>;
}

type ResponseHeadersDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "configureResponse"; readonly headers?: Readonly<Record<string, string | null>>; readonly buffer: "none" | "prefix" | "whole"; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface ResponseContext {
  readonly request: RequestSummary;
  readonly upstream: UpstreamResponseSummary;
  readonly originalJson: JsonValue;
  readonly attemptState: Readonly<Record<string, JsonValue>>;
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

interface StreamDeltaEmit {
  /** Ordinary assistant content text. */
  readonly content?: string;
  /** Reasoning/thinking text mapped to `delta.reasoning_content`. */
  readonly reasoningContent?: string;
}

type StreamEventDecision =
  | { readonly kind: "continue"; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "replaceDelta"; readonly delta: string; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "emitDeltas"; readonly deltas: readonly StreamDeltaEmit[]; readonly statePatch?: Readonly<Record<string, JsonValue>> }
  | { readonly kind: "dropDelta"; readonly statePatch?: Readonly<Record<string, JsonValue>> };

interface UpstreamErrorContext {
  readonly request: RequestSummary;
  readonly error: {
    readonly category: "http" | "application" | "connection" | "timeout" | "protocol" | "stream";
    readonly message: string;
    readonly statusCode: number | null;
    readonly code: string | null;
    readonly type: string | null;
    readonly rawBody?: string | null;
    readonly upstreamHeaders?: Readonly<Record<string, string>> | null;
  };
  readonly attemptState: Readonly<Record<string, JsonValue>>;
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
  readonly modelType: ModelType;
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

type UiTone = "neutral" | "info" | "success" | "warning" | "danger";

type UiIconName =
  | "activity"
  | "alert-triangle"
  | "bell"
  | "boxes"
  | "check-circle"
  | "clock"
  | "code"
  | "coins"
  | "cpu"
  | "database"
  | "filter"
  | "flame"
  | "gauge"
  | "git-branch"
  | "globe"
  | "heart-pulse"
  | "info"
  | "key"
  | "layers"
  | "lock"
  | "plug"
  | "refresh-cw"
  | "route"
  | "server"
  | "settings"
  | "shield"
  | "sliders"
  | "sparkles"
  | "tag"
  | "terminal"
  | "wrench"
  | "zap";

type UiEntityType =
  | "provider"
  | "model"
  | "project"
  | "callModel"
  | "route"
  | "mcpServer"
  | "mcpEndpoint"
  | "mcpRoute";

type UiConfig = Record<string, JsonValue>;

type UiBadgeSpec = string | { readonly text: string; readonly tone?: UiTone };

type UiSelectOption =
  | string
  | {
      readonly value: string;
      readonly label?: string;
      readonly description?: string;
      readonly disabled?: boolean;
    };

interface UiControlLayoutOptions {
  readonly label?: string;
  readonly tooltip?: string;
  readonly span?: 1 | 2 | 3 | 4;
  readonly width?: "auto" | "full" | "sm" | "md" | "lg";
  readonly disabled?: boolean;
  readonly reactive?: boolean;
}

interface UiBoundControlOptions<T> extends UiControlLayoutOptions {
  readonly default?: T;
  readonly defaultValue?: T;
  readonly publishToMeta?: boolean | string;
  readonly onChange?: (next: T, prev: T, ctx: InspectorChangeContext) => void;
}

interface UiGroupOptions {
  readonly description?: string;
  readonly icon?: UiIconName;
  readonly collapsible?: boolean;
  readonly defaultCollapsed?: boolean;
  readonly badge?: UiBadgeSpec;
  readonly order?: number;
  readonly placement?: "properties" | "tab";
}

interface UiToggleGroupOptions extends UiGroupOptions {
  readonly default?: boolean;
  readonly onChange?: (next: boolean, prev: boolean, ctx: InspectorChangeContext) => void;
}

interface UiRowOptions {
  readonly tooltip?: string;
  readonly description?: string;
  readonly layout?: "auto" | "grid" | "split" | "inline";
  readonly columns?: 1 | 2 | 3 | 4;
  readonly align?: "start" | "center" | "end" | "stretch";
  readonly gap?: "sm" | "md" | "lg";
}

interface UiTabsOptions {
  readonly bind?: string;
  readonly default?: string;
  readonly variant?: "pills" | "underline" | "boxed";
  readonly onChange?: (nextTab: string, prevTab: string, ctx: InspectorChangeContext) => void;
}

interface UiTabOptions {
  readonly icon?: UiIconName;
  readonly badge?: string;
  readonly disabled?: boolean;
}

interface UiRepeaterOptions<T extends Record<string, JsonValue> = Record<string, JsonValue>> {
  readonly label?: string;
  readonly description?: string;
  readonly itemLabel?: string;
  readonly addLabel?: string;
  readonly minItems?: number;
  readonly maxItems?: number;
  readonly reorderable?: boolean;
  readonly defaultItem?: T;
  readonly default?: readonly T[];
  readonly onChange?: (next: T[], prev: T[], ctx: InspectorChangeContext) => void;
}

interface UiButtonConfirm {
  readonly title?: string;
  readonly description: string;
  readonly destructive?: boolean;
}

interface UiButtonOptions extends UiControlLayoutOptions {
  readonly variant?: "default" | "secondary" | "outline" | "destructive" | "ghost";
  readonly icon?: UiIconName;
  readonly loadingLabel?: string;
  readonly confirm?: UiButtonConfirm;
}

interface UiRowBuilder {
  text(
    content: string,
    opts?: UiControlLayoutOptions & {
      readonly variant?: "default" | "muted" | "title" | "mono" | "code";
      readonly copyable?: boolean;
      readonly truncate?: boolean;
    },
  ): void;
  badge(text: string, tone?: UiTone, opts?: UiControlLayoutOptions): void;
  stat(
    title: string,
    value: string | number,
    opts?: UiControlLayoutOptions & { readonly unit?: string; readonly hint?: string },
  ): void;
  progress(
    value: number,
    max: number,
    opts?: UiControlLayoutOptions & { readonly tone?: UiTone },
  ): void;
  helpBox(message: string, tone?: UiTone, title?: string): void;
  spacer(opts?: UiControlLayoutOptions): void;
  textInput(
    key: string,
    opts?: UiBoundControlOptions<string> & {
      readonly placeholder?: string;
      readonly mono?: boolean;
      readonly prefix?: string;
      readonly suffix?: string;
      readonly maxLength?: number;
      readonly pattern?: string;
      readonly clearable?: boolean;
    },
  ): string;
  textarea(
    key: string,
    opts?: UiBoundControlOptions<string> & {
      readonly placeholder?: string;
      readonly rows?: number;
      readonly mono?: boolean;
      readonly maxLength?: number;
    },
  ): string;
  /** Encrypted secret field. Returns `true` when stored; never returns plaintext. */
  secretInput(
    key: string,
    opts?: UiControlLayoutOptions & {
      readonly placeholder?: string;
      readonly onChange?: (hasValue: boolean, prevHasValue: boolean, ctx: InspectorChangeContext) => void;
    },
  ): boolean;
  number(
    key: string,
    opts?: UiBoundControlOptions<number | string> & {
      readonly integer?: boolean;
      readonly decimalString?: boolean;
      readonly min?: number;
      readonly max?: number;
      readonly step?: number;
      readonly unit?: string;
      readonly placeholder?: string;
    },
  ): number | string;
  slider(
    key: string,
    opts: UiBoundControlOptions<number> & {
      readonly min: number;
      readonly max: number;
      readonly step?: number;
      readonly showInput?: boolean;
      readonly unit?: string;
    },
  ): number;
  jsonInput<T extends JsonValue = JsonValue>(
    key: string,
    opts?: UiBoundControlOptions<T> & {
      readonly rows?: number;
      readonly placeholder?: string;
    },
  ): T;
  toggle(
    key: string,
    opts?: UiBoundControlOptions<boolean> & {
      readonly style?: "switch" | "checkbox";
    },
  ): boolean;
  select(
    key: string,
    opts: UiBoundControlOptions<string> & {
      readonly options: readonly UiSelectOption[];
      readonly placeholder?: string;
      readonly searchable?: boolean;
      readonly clearable?: boolean;
    },
  ): string;
  radio(
    key: string,
    opts: UiBoundControlOptions<string> & {
      readonly options: readonly UiSelectOption[];
      readonly variant?: "radio" | "segmented";
      readonly orientation?: "horizontal" | "vertical";
    },
  ): string;
  multiSelect(
    key: string,
    opts: UiBoundControlOptions<string[]> & {
      readonly options: readonly UiSelectOption[];
      readonly maxSelected?: number;
    },
  ): string[];
  tagsInput(
    key: string,
    opts?: UiBoundControlOptions<string[]> & {
      readonly placeholder?: string;
      readonly suggestions?: readonly string[];
      readonly maxItems?: number;
    },
  ): string[];
  kvList(
    key: string,
    opts?: UiBoundControlOptions<Record<string, string>> & {
      readonly keyPlaceholder?: string;
      readonly valuePlaceholder?: string;
      readonly addLabel?: string;
      readonly secretValues?: boolean;
      readonly maxRows?: number;
    },
  ): Record<string, string>;
  entityPicker(
    key: string,
    opts: UiBoundControlOptions<string | string[]> & {
      readonly entityType: UiEntityType;
      readonly multiple?: boolean;
      readonly valueField?: "id" | "slug";
      readonly filterTags?: readonly string[];
      readonly placeholder?: string;
    },
  ): string | string[];
  button(
    id: string,
    label: string,
    onClick: (ctx: InspectorClickContext) => Promise<void> | void,
  ): void;
  button(
    id: string,
    label: string,
    opts: UiButtonOptions,
    onClick: (ctx: InspectorClickContext) => Promise<void> | void,
  ): void;
}

interface UiTabsBuilder {
  tab(id: string, label: string, build: (panel: UiPanelBuilder) => void): void;
  tab(id: string, label: string, opts: UiTabOptions, build: (panel: UiPanelBuilder) => void): void;
}

interface UiPanelBuilder {
  row(build: (r: UiRowBuilder) => void): void;
  row(label: string, build: (r: UiRowBuilder) => void): void;
  row(label: string, opts: UiRowOptions, build: (r: UiRowBuilder) => void): void;
  tabs(id: string, build: (t: UiTabsBuilder) => void): string;
  tabs(id: string, opts: UiTabsOptions, build: (t: UiTabsBuilder) => void): string;
  repeater<T extends Record<string, JsonValue> = Record<string, JsonValue>>(
    key: string,
    buildItem: (item: T, index: number, r: UiPanelBuilder) => void,
  ): T[];
  repeater<T extends Record<string, JsonValue> = Record<string, JsonValue>>(
    key: string,
    opts: UiRepeaterOptions<T>,
    buildItem: (item: T, index: number, r: UiPanelBuilder) => void,
  ): T[];
  helpBox(message: string, tone?: UiTone, title?: string): void;
  divider(label?: string): void;
  spacer(size?: "sm" | "md" | "lg"): void;
  disabled(isDisabled: boolean, build: (g: UiPanelBuilder) => void): void;
  indent(level: 1 | 2 | 3, build: (g: UiPanelBuilder) => void): void;
}

type UiGroupBuilder = UiPanelBuilder;

interface UiBuilder {
  group(id: string, title: string, build: (g: UiGroupBuilder) => void): void;
  group(id: string, title: string, opts: UiGroupOptions, build: (g: UiGroupBuilder) => void): void;
  toggleGroup(
    id: string,
    title: string,
    key: string,
    build?: (g: UiGroupBuilder) => void,
  ): boolean;
  toggleGroup(
    id: string,
    title: string,
    key: string,
    opts: UiToggleGroupOptions,
    build?: (g: UiGroupBuilder) => void,
  ): boolean;
  /** Allowed only inside callbacks (`onInspectorInit`, `onChange`, `button.onClick`). */
  toast(message: string, tone?: UiTone): void;
  /** Allowed only inside callbacks (`onChange`, `button.onClick`). */
  modal(opts: {
    readonly title?: string;
    readonly content: string;
    readonly format?: "text" | "json" | "code";
  }): void;
}

interface InspectorEntityContext extends EntityInfo {
  readonly enabled: boolean;
  readonly parent?: {
    readonly id: string;
    readonly slug: string;
    readonly name: string;
    readonly icon: string;
  };
}

interface InspectorContext {
  readonly scope: ScriptScope;
  readonly mode: "create" | "edit" | "compile";
  readonly entity: InspectorEntityContext;
  readonly script: {
    readonly id: string;
    readonly slug: string;
    readonly name: string;
    readonly enabled: boolean;
  };
  readonly uiState: Readonly<Record<string, JsonValue>>;
  readonly errors: Readonly<Record<string, string>>;
  setState(key: string, value: JsonValue | null): void;
  hasSecret(key: string): boolean;
}

interface InspectorInitContext extends InspectorContext {
  readonly config: UiConfig;
}

interface InspectorChangeContext extends InspectorContext {
  readonly config: UiConfig;
  readonly ui: UiBuilder;
}

interface InspectorClickContext extends InspectorContext {
  readonly config: UiConfig;
  readonly ui: UiBuilder;
}

interface ConfigMigrateContext {
  readonly fromVersion: number;
  readonly toVersion: number;
  readonly config: UiConfig;
  readonly scope: ScriptScope;
}

interface ValidateMessage {
  readonly key?: string;
  readonly groupId?: string;
  readonly message: string;
}

interface ValidateResult {
  readonly valid?: boolean;
  readonly errors?: readonly ValidateMessage[];
  readonly warnings?: readonly ValidateMessage[];
  readonly normalizedConfig?: UiConfig;
}

interface ScriptLifecycleContext {
  readonly transition: "enabled" | "disabled";
  readonly script: {
    readonly id: string;
    readonly slug: string;
    readonly name: string;
  };
  readonly owner: Readonly<Record<string, JsonValue>>;
  readonly config: Readonly<UiConfig>;
}

/** The only executable exports accepted by the v2 compiler. */
interface LifecycleHooks {
  onConfigMigrate?: (context: ConfigMigrateContext) => UiConfig | undefined;
  onValidate?: (config: Readonly<UiConfig>, context: InspectorContext) => ValidateResult | undefined;
  onInspectorInit?: (context: InspectorInitContext, ui: UiBuilder) => Promise<void> | void;
  onInspector?: (ui: UiBuilder, config: UiConfig, context: InspectorContext) => void;
  onInspectorReset?: (context: InspectorContext) => UiConfig | undefined;
  onScriptEnable?: (context: ScriptLifecycleContext) => Promise<void> | void;
  onScriptDisable?: (context: ScriptLifecycleContext) => Promise<void> | void;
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
  /** Pre-frozen read-only configuration populated by this script's `onInspector` UI. */
  config: {
    get<T = JsonValue>(key: string, fallback?: T): T;
    has(key: string): boolean;
    all(): Readonly<UiConfig>;
  };
  /** Encrypted script-scoped secrets (available in async hooks & button `onClick`, disabled in response/stream hooks). */
  secrets: {
    get(key: string): string | null;
    has(key: string): boolean;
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
const configVersion: number;
const onConfigMigrate: LifecycleHooks["onConfigMigrate"];
const onValidate: LifecycleHooks["onValidate"];
const onInspectorInit: LifecycleHooks["onInspectorInit"];
const onInspector: LifecycleHooks["onInspector"];
const onInspectorReset: LifecycleHooks["onInspectorReset"];
const onScriptEnable: LifecycleHooks["onScriptEnable"];
const onScriptDisable: LifecycleHooks["onScriptDisable"];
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

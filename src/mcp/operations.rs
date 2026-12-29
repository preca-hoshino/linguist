//! Single-source metadata for MCP-executable Linguist API operations.
//!
//! The legacy `code` tool continues to use its existing REST-shaped request contract; this
//! registry makes its exposed route set and read-only policy explicit before typed `op` calls
//! are layered on top.

pub(super) mod catalog_api;
pub mod discover;
pub mod execute;

use crate::mcp::auth::{McpAccessPolicy, McpScope};

/// Bitmask for Model catalog CRUD.
pub const SCOPE_MODEL_CATALOG: u8 = McpScope::ModelCatalog as u8;
/// Bitmask for MCP Gateway catalog CRUD & probes.
pub const SCOPE_MCP_CATALOG: u8 = McpScope::McpCatalog as u8;
/// Bitmask for Model logs, overview, and monitoring.
pub const SCOPE_MODEL_TELEMETRY: u8 = McpScope::ModelTelemetry as u8;
/// Bitmask for MCP logs, overview, and monitoring.
pub const SCOPE_MCP_TELEMETRY: u8 = McpScope::McpTelemetry as u8;
/// Bitmask for Core monitoring, runtime, scripts, and health checks.
pub const SCOPE_CORE_MONITORING: u8 = McpScope::CoreMonitoring as u8;
/// Bitmask for billing & dual-domain cost analytics.
pub const SCOPE_BILLING: u8 = McpScope::Billing as u8;
/// Bitmask for shared catalog utilities (`status`, `icons`, `scripts/validate`).
pub const SCOPE_SHARED_CATALOG: u8 =
    SCOPE_MODEL_CATALOG | SCOPE_MCP_CATALOG | SCOPE_CORE_MONITORING;
/// Bitmask for cross-domain entity resolution (`catalog.resolve`).
pub const SCOPE_CATALOG_RESOLVE: u8 = SCOPE_MODEL_CATALOG | SCOPE_MCP_CATALOG;

impl McpAccessPolicy {
    /// Returns `true` when `op` is allowed by both domain access level and side-effect rules.
    #[must_use]
    pub const fn allows_operation(self, op: &OperationDescriptor) -> bool {
        op.side_effect.allowed_for(self, op.scope_mask)
    }

    /// Returns `true` when a typed operation is allowed under this policy.
    #[must_use]
    pub const fn allows_typed(self, op: &TypedOperation) -> bool {
        op.side_effect.allowed_for(self, op.scope_mask)
    }
}

/// Persistent side-effect classification for an MCP-exposed operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEffect {
    /// Reads data without persistent changes.
    Read,
    /// Performs validation or compilation without persistent changes.
    Validate,
    /// Creates or updates persistent state.
    Write,
    /// Deletes persistent state or performs an equivalently destructive action.
    Destructive,
}

impl SideEffect {
    /// Whether the operation is available under a simple read-only toggle.
    #[must_use]
    pub const fn allowed(self, read_only: bool) -> bool {
        !read_only || matches!(self, Self::Read | Self::Validate)
    }

    /// Whether the operation is available under the granular [`McpAccessPolicy`].
    ///
    /// `scope_mask` identifies the domain(s) the operation belongs to; any allowed domain
    /// grants the operation (matching the historical `allows_any_mask` semantics).
    #[must_use]
    pub const fn allowed_for(self, policy: McpAccessPolicy, scope_mask: u8) -> bool {
        match self {
            Self::Read | Self::Validate => policy.scopes.allows_any_mask(scope_mask),
            Self::Write => policy.write_scopes.allows_any_mask(scope_mask),
            Self::Destructive => {
                policy.write_scopes.allows_any_mask(scope_mask) && policy.allow_destructive
            }
        }
    }
}

/// One method/path alias in the MCP operation registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationDescriptor {
    /// Stable business operation identifier; aliases share the same identifier.
    pub id: &'static str,
    /// HTTP method accepted by the legacy `linguist.request` contract.
    pub method: &'static str,
    /// Exact path or catalog-resource path template.
    pub path: &'static str,
    /// Required [`McpScope`] bitmask (any matching bit permits access).
    pub scope_mask: u8,
    /// Persistent side-effect classification independent of HTTP method.
    pub side_effect: SideEffect,
}

/// Read-only operation classification.
const READ: SideEffect = SideEffect::Read;
/// Non-persistent validation operation classification.
const VALIDATE: SideEffect = SideEffect::Validate;
/// Persistent create or update classification.
const WRITE: SideEffect = SideEffect::Write;
/// Destructive operation classification.
const DELETE: SideEffect = SideEffect::Destructive;

/// Metadata for a discoverable typed operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedOperation {
    /// Stable operation ID passed to execute.
    pub id: &'static str,
    /// Canonical HTTP method, or `OP` for a business-level operation.
    pub method: &'static str,
    /// Canonical route or stable business-level operation ID.
    pub path: &'static str,
    /// Brief purpose summary.
    pub summary: &'static str,
    /// Searchable aliases and domain keywords.
    pub keywords: &'static str,
    /// Compact argument signature for discovery results.
    pub arguments: &'static str,
    /// A valid typed invocation example.
    pub example: &'static str,
    /// Required [`McpScope`] bitmask.
    pub scope_mask: u8,
    /// Side-effect policy classification.
    pub side_effect: SideEffect,
}

/// High-frequency typed operations surfaced by query-style MCP search.
pub const TYPED_OPERATIONS: &[TypedOperation] = &[
    TypedOperation {
        id: "system.health",
        method: "GET",
        path: "/healthz",
        summary: "Read service and dependency health without diagnostic text.",
        keywords: "health status readiness database redis 健康 状态 服务 可用性 检查",
        arguments: "none",
        example: "{\"op\":\"system.health\"}",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    TypedOperation {
        id: "core.runtime",
        method: "GET",
        path: "/api/v1/stats/monitoring/runtime",
        summary: "Read gateway runtime metrics (CPU, RSS, PG pool, Redis, WS, Boa sandboxes).",
        keywords: "runtime cpu memory postgres redis boa sandbox 运行时 核心 内存 数据库",
        arguments: "range? (1h|6h|24h|7d|30d|90d), startTime?, endTime?",
        example: "{\"op\":\"core.runtime\",\"args\":{\"range\":\"1h\"}}",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    TypedOperation {
        id: "logs.recent",
        method: "GET",
        path: "/api/v1/stats/recent-requests",
        summary: "Read one bounded page of recent model requests with optional time/status/entity filters.",
        keywords: "logs requests recent failures retry time range 日志 请求 失败 重试 最近 流量 用量 最近请求日志 近期请求日志 请求错误 最近失败日志 模型请求日志",
        arguments: "startTime?, endTime?, status? (all|success|error), projectId?, providerId?, modelId?, page? (default 1), limit? (1..20; default 5)",
        example: "{\"op\":\"logs.recent\",\"args\":{\"status\":\"error\",\"limit\":5}}",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    TypedOperation {
        id: "mcp.logs.recent",
        method: "GET",
        path: "/api/v1/stats/mcp-recent-requests",
        summary: "Read one bounded page of recent MCP gateway calls with errorLayer/endpoint/server filters.",
        keywords: "mcp logs calls tool errors transport jsonrpc probe MCP日志 工具调用 错误",
        arguments: "endpointId?, serverId?, errorLayer? (ok|error|transport|jsonrpc|tool), includeProtocol?, startTime?, endTime?, page? (default 1), limit? (1..20; default 5)",
        example: "{\"op\":\"mcp.logs.recent\",\"args\":{\"errorLayer\":\"error\",\"limit\":5}}",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    TypedOperation {
        id: "mcp.overview",
        method: "GET",
        path: "/api/v1/stats/overview/mcp",
        summary: "Read MCP gateway overview KPIs, error breakdown, latency, and daily call series.",
        keywords: "mcp overview summary calls traffic bytes 概览 MCP指标 调用量",
        arguments: "days? (1..371; default 30)",
        example: "{\"op\":\"mcp.overview\",\"args\":{\"days\":30}}",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    TypedOperation {
        id: "mcp.server.test",
        method: "OP",
        path: "mcp.server.test",
        summary: "Probe an upstream MCP server via tools/list and sync its discovered tool capabilities.",
        keywords: "mcp server test probe tools sync capability 测试 连接 同步工具",
        arguments: "id: string (msv_...)",
        example: "{\"op\":\"mcp.server.test\",\"args\":{\"id\":\"msv_github01\"}}",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    TypedOperation {
        id: "scripts.logs",
        method: "OP",
        path: "scripts.logs",
        summary: "Read recent script invocation logs with safe error diagnostics.",
        keywords: "script logs errors failures hook execution 脚本 日志 失败 错误 钩子",
        arguments: "status?, hook?, owner?, q?, startTime?, endTime?, page? (default 1), limit? (1..20; default 5)",
        example: "{\"op\":\"scripts.logs\",\"args\":{\"status\":\"failed\"}}",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    TypedOperation {
        id: "billing.attempts",
        method: "GET",
        path: "/api/v1/billing/attempts",
        summary: "Read all bounded upstream attempts and original-currency totals for one request UUID.",
        keywords: "billing retry attempts cost currency request uid 账单 费用 成本 币种 货币 计价 尝试 账单费用 账单尝试 请求成本 重试成本 费用重试",
        arguments: "requestUid: UUID, page?: integer, limit?: integer (1..20; default 5)",
        example: "{\"op\":\"billing.attempts\",\"args\":{\"requestUid\":\"00000000-0000-0000-0000-000000000001\"}}",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    TypedOperation {
        id: "catalog.resolve",
        method: "OP",
        path: "catalog.resolve",
        summary: "Resolve exact Model or MCP catalog ID/kind/slug/owner without credentials or scripts.",
        keywords: "catalog resolve find provider project model route mcp server endpoint slug owner 目录 查找 提供商 项目 模型 路由 服务 接入点",
        arguments: "exactly one of id or slug; slug requires kind (provider|provider_model|project|project_model|route|mcp_server|mcp_endpoint); owner?; limit? (1..5; default 5)",
        example: "{\"op\":\"catalog.resolve\",\"args\":{\"kind\":\"provider\",\"slug\":\"deep-blue\"}}",
        scope_mask: SCOPE_CATALOG_RESOLVE,
        side_effect: READ,
    },
    TypedOperation {
        id: "logs.investigate",
        method: "OP",
        path: "logs.investigate",
        summary: "Investigate recent failed requests with bounded retry grouping and optional billing attempts.",
        keywords: "logs investigate failures errors retry attempts billing recent 日志 调查 失败 错误 重试 根请求 故障",
        arguments: "range? (1h|6h|24h|7d|30d; default 24h), status? (all|success|error; default error), projectId?, providerId?, limit? (1..10; default 5)",
        example: "{\"op\":\"logs.investigate\",\"args\":{\"range\":\"24h\",\"limit\":5}}",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    TypedOperation {
        id: "billing.compare",
        method: "OP",
        path: "billing.compare",
        summary: "Aggregate original-currency billing totals and attempt counts for one bounded period.",
        keywords: "billing compare cost report totals currencies period 账单 对比 费用 成本 币种 期间 汇总",
        arguments: "from? (YYYY-MM-DD; default 7 days ago), to? (YYYY-MM-DD; default today), projectId?, providerId?, modelId?",
        example: "{\"op\":\"billing.compare\",\"args\":{\"from\":\"2026-01-01\",\"to\":\"2026-01-07\"}}",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    TypedOperation {
        id: "read.batch",
        method: "OP",
        path: "read.batch",
        summary: "Run up to four independent read-only operations in one call, bounded and with a shared budget.",
        keywords: "batch read multiple operations parallel combine 批量 并行 多个 只读 组合",
        arguments: "operations: array (1..4 of {op, args?, view?, fields?}); only read/validate operations",
        example: "{\"op\":\"read.batch\",\"args\":{\"operations\":[{\"op\":\"system.health\"},{\"op\":\"logs.recent\",\"args\":{\"limit\":2}}]}}",
        scope_mask: crate::mcp::auth::McpScopeSet::ALL_MASK,
        side_effect: READ,
    },
];

/// Explicit MCP route aliases. Catalog resource templates are expanded by [`lookup`].
pub const OPERATIONS: &[OperationDescriptor] = &[
    OperationDescriptor {
        id: "catalog.status",
        method: "GET",
        path: "/api/v1/catalog/status",
        scope_mask: SCOPE_SHARED_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "catalog.icons",
        method: "GET",
        path: "/api/v1/catalog/icons",
        scope_mask: SCOPE_SHARED_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "catalog.scripts.validate",
        method: "POST",
        path: "/api/v1/catalog/scripts/validate",
        scope_mask: SCOPE_SHARED_CATALOG,
        side_effect: VALIDATE,
    },
    OperationDescriptor {
        id: "batch.read",
        method: "POST",
        path: "/api/v1/batch:read",
        scope_mask: SCOPE_MODEL_TELEMETRY
            | SCOPE_MCP_TELEMETRY
            | SCOPE_CORE_MONITORING
            | SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.overview",
        method: "GET",
        path: "/api/v1/stats/overview",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.leaderboard",
        method: "GET",
        path: "/api/v1/stats/leaderboard",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.daily_models",
        method: "GET",
        path: "/api/v1/stats/daily-models",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.mcp_leaderboard",
        method: "GET",
        path: "/api/v1/stats/mcp-leaderboard",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.daily_mcp",
        method: "GET",
        path: "/api/v1/stats/daily-mcp",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.traffic",
        method: "GET",
        path: "/api/v1/stats/monitoring/traffic",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.performance",
        method: "GET",
        path: "/api/v1/stats/monitoring/performance",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.routing",
        method: "GET",
        path: "/api/v1/stats/monitoring/routing",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.errors",
        method: "GET",
        path: "/api/v1/stats/monitoring/errors",
        scope_mask: SCOPE_MODEL_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.cost",
        method: "GET",
        path: "/api/v1/stats/monitoring/cost",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.scripts",
        method: "GET",
        path: "/api/v1/stats/monitoring/scripts",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.runtime",
        method: "GET",
        path: "/api/v1/stats/monitoring/runtime",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.core.usage",
        method: "GET",
        path: "/api/v1/stats/monitoring/core/usage",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.core.cost",
        method: "GET",
        path: "/api/v1/stats/monitoring/core/cost",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.core.errors",
        method: "GET",
        path: "/api/v1/stats/monitoring/core/errors",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.usage",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/usage",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.performance",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/performance",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.forwarding",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/forwarding",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.errors",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/errors",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.cost",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/cost",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.mcp.sessions",
        method: "GET",
        path: "/api/v1/stats/monitoring/mcp/sessions",
        scope_mask: SCOPE_MCP_TELEMETRY,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.reliability",
        method: "GET",
        path: "/api/v1/stats/reliability",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "health.model.settings.get",
        method: "GET",
        path: "/api/v1/health/settings",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "health.model.settings.update",
        method: "PUT",
        path: "/api/v1/health/settings",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "health.mcp.settings.get",
        method: "GET",
        path: "/api/v1/health/mcp/settings",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "health.mcp.settings.update",
        method: "PUT",
        path: "/api/v1/health/mcp/settings",
        scope_mask: SCOPE_CORE_MONITORING,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.servers.list",
        method: "GET",
        path: "/api/v1/mcp/servers",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.servers.detail",
        method: "GET",
        path: "/api/v1/mcp/servers/detail",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.servers.create",
        method: "POST",
        path: "/api/v1/mcp/servers",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.servers.update",
        method: "PUT",
        path: "/api/v1/mcp/servers",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.servers.delete",
        method: "DELETE",
        path: "/api/v1/mcp/servers",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: DELETE,
    },
    OperationDescriptor {
        id: "mcp.endpoints.list",
        method: "GET",
        path: "/api/v1/mcp/endpoints",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.endpoints.detail",
        method: "GET",
        path: "/api/v1/mcp/endpoints/detail",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.endpoints.create",
        method: "POST",
        path: "/api/v1/mcp/endpoints",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.endpoints.update",
        method: "PUT",
        path: "/api/v1/mcp/endpoints",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.endpoints.delete",
        method: "DELETE",
        path: "/api/v1/mcp/endpoints",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: DELETE,
    },
    OperationDescriptor {
        id: "mcp.routes.list",
        method: "GET",
        path: "/api/v1/mcp/routes",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.routes.detail",
        method: "GET",
        path: "/api/v1/mcp/routes/detail",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "mcp.routes.create",
        method: "POST",
        path: "/api/v1/mcp/routes",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.routes.update",
        method: "PUT",
        path: "/api/v1/mcp/routes",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "mcp.routes.delete",
        method: "DELETE",
        path: "/api/v1/mcp/routes",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: DELETE,
    },
    OperationDescriptor {
        id: "mcp.routes.reorder",
        method: "POST",
        path: "/api/v1/mcp/routes/reorder",
        scope_mask: SCOPE_MCP_CATALOG,
        side_effect: WRITE,
    },
    OperationDescriptor {
        id: "billing.fx",
        method: "GET",
        path: "/api/v1/billing/fx",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.report",
        method: "GET",
        path: "/api/v1/billing/report",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.attempts",
        method: "GET",
        path: "/api/v1/stats/billing/attempts",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.dashboard",
        method: "POST",
        path: "/api/v1/stats/billing",
        scope_mask: SCOPE_BILLING,
        side_effect: READ,
    },
];

/// Looks up an exposed operation by its stable business identifier.
#[must_use]
pub fn lookup_id(id: &str) -> Option<&'static TypedOperation> {
    TYPED_OPERATIONS.iter().find(|operation| operation.id == id)
}

/// Resolves an operation name case-insensitively and across common separators/plural forms.
///
/// Returns the canonical identifier only when it resolves to one policy-allowed operation.
#[must_use]
pub fn resolve_operation_name(policy: McpAccessPolicy, name: &str) -> Option<String> {
    let trimmed = name.trim();
    if let Some(operation) = TYPED_OPERATIONS
        .iter()
        .find(|operation| operation.id.eq_ignore_ascii_case(trimmed))
    {
        return policy
            .allows_typed(operation)
            .then(|| operation.id.to_string());
    }
    if let Some(route) =
        catalog_api::catalog_operations().find(|route| route.id.eq_ignore_ascii_case(trimmed))
    {
        return policy
            .allows_operation(&route.descriptor)
            .then(|| route.id.to_string());
    }
    let normalized = normalize_operation_key(trimmed);
    if normalized.is_empty() {
        return None;
    }
    let candidates = TYPED_OPERATIONS
        .iter()
        .filter(|operation| policy.allows_typed(operation))
        .map(|operation| (normalize_operation_key(operation.id), operation.id))
        .chain(
            catalog_api::catalog_operations()
                .filter(|route| policy.allows_operation(&route.descriptor))
                .map(|route| (normalize_operation_key(route.id), route.id)),
        )
        .filter(|(candidate, _)| {
            *candidate == normalized
                || *candidate == format!("{normalized}s")
                || normalized == format!("{candidate}s")
        })
        .collect::<Vec<_>>();
    if candidates.len() == 1 {
        return candidates.first().map(|(_, id)| (*id).to_string());
    }
    None
}

/// Normalizes an operation identifier for case-insensitive separator-insensitive matching.
fn normalize_operation_key(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Matches parameterized `POST` routes using `(prefix, suffix, descriptor)` tuples.
fn lookup_parameterized_post(path: &str) -> Option<OperationDescriptor> {
    const POST_PATTERNS: &[(&str, &str, &str, &str, u8)] = &[
        (
            "/api/v1/mcp/servers/",
            "/test",
            "mcp.servers.test",
            "/api/v1/mcp/servers/{id}/test",
            SCOPE_MCP_CATALOG,
        ),
        (
            "/api/v1/mcp/endpoints/",
            "/rotate-key",
            "mcp.endpoints.rotate_key",
            "/api/v1/mcp/endpoints/{id}/rotate-key",
            SCOPE_MCP_CATALOG,
        ),
        (
            "/api/v1/health/providers/",
            "/resume",
            "health.providers.resume",
            "/api/v1/health/providers/{id}/resume",
            SCOPE_CORE_MONITORING,
        ),
        (
            "/api/v1/health/mcp-servers/",
            "/resume",
            "health.mcp_servers.resume",
            "/api/v1/health/mcp-servers/{id}/resume",
            SCOPE_CORE_MONITORING,
        ),
    ];
    for &(prefix, suffix, id, template, scope_mask) in POST_PATTERNS {
        if let Some(entity_id) = path
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            && !entity_id.is_empty()
            && !entity_id.contains('/')
        {
            return Some(OperationDescriptor {
                id,
                method: "POST",
                path: template,
                scope_mask,
                side_effect: WRITE,
            });
        }
    }
    None
}

/// Looks up an exposed operation by method and normalized path.
///
/// Catalog templates intentionally cover only the existing five resources and their currently
/// supported actions. Authentication, MCP transport, and admin routes are never included.
#[must_use]
pub fn lookup(method: &str, path: &str) -> Option<OperationDescriptor> {
    let method = method.trim();
    let method = method.to_ascii_uppercase();
    let path = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };

    if let Some(operation) = TYPED_OPERATIONS
        .iter()
        .find(|operation| operation.method == method && operation.path == path)
    {
        return Some(OperationDescriptor {
            id: operation.id,
            method: operation.method,
            path: operation.path,
            scope_mask: operation.scope_mask,
            side_effect: operation.side_effect,
        });
    }
    if let Some(operation) = OPERATIONS
        .iter()
        .find(|operation| operation.method == method && operation.path == path)
    {
        return Some(*operation);
    }

    if method == "POST"
        && let Some(op) = lookup_parameterized_post(path)
    {
        return Some(op);
    }

    let rest = path.strip_prefix("/api/v1/catalog/")?;
    let (resource, action) = rest
        .split_once('/')
        .map_or((rest, None), |(r, a)| (r, Some(a)));
    if !matches!(
        resource,
        "providers" | "provider-models" | "projects" | "project-models" | "routes"
    ) {
        return None;
    }

    let (id, side_effect, valid) = match (method.as_str(), action) {
        ("GET", None) => ("catalog.list", READ, true),
        ("GET", Some("detail")) => ("catalog.detail", READ, true),
        ("POST", None) => ("catalog.create", WRITE, true),
        ("PUT", None) => ("catalog.update", WRITE, true),
        ("DELETE", None) => ("catalog.delete", DELETE, true),
        ("POST", Some("reorder")) => ("catalog.reorder", WRITE, true),
        ("POST", Some("batch")) => ("catalog.batch", WRITE, true),
        _ => ("", READ, false),
    };
    valid.then_some(OperationDescriptor {
        id,
        method: if method == "GET" {
            "GET"
        } else if method == "PUT" {
            "PUT"
        } else if method == "DELETE" {
            "DELETE"
        } else {
            "POST"
        },
        path: match action {
            Some("detail") => "/api/v1/catalog/{resource}/detail",
            Some("reorder") => "/api/v1/catalog/{resource}/reorder",
            Some("batch") => "/api/v1/catalog/{resource}/batch",
            _ => "/api/v1/catalog/{resource}",
        },
        scope_mask: SCOPE_MODEL_CATALOG,
        side_effect,
    })
}

#[cfg(test)]
mod tests {
    use super::{SideEffect, TYPED_OPERATIONS, lookup};

    #[test]
    fn catalog_registry_is_resource_and_action_allowlisted() {
        for resource in [
            "providers",
            "provider-models",
            "projects",
            "project-models",
            "routes",
        ] {
            assert_eq!(
                lookup("GET", &format!("/api/v1/catalog/{resource}")).map(|op| op.id),
                Some("catalog.list")
            );
            assert_eq!(
                lookup("GET", &format!("/api/v1/catalog/{resource}/detail")).map(|op| op.id),
                Some("catalog.detail")
            );
            assert_eq!(
                lookup("POST", &format!("/api/v1/catalog/{resource}/batch"))
                    .map(|op| op.side_effect),
                Some(SideEffect::Write)
            );
        }
        assert!(lookup("GET", "/api/v1/catalog/providers/secrets").is_none());
        assert!(lookup("GET", "/api/v1/catalog/unknown").is_none());
    }

    #[test]
    fn typed_http_operations_are_registered_in_the_same_route_policy() {
        for operation in TYPED_OPERATIONS
            .iter()
            .filter(|operation| operation.method != "OP")
        {
            let registered = lookup(operation.method, operation.path);
            assert!(
                registered.is_some(),
                "missing route alias for {}",
                operation.id
            );
            assert_eq!(registered.map(|route| route.id), Some(operation.id));
            assert_eq!(
                registered.map(|route| route.side_effect),
                Some(operation.side_effect)
            );
        }
    }

    #[test]
    fn side_effect_policy_does_not_infer_writes_from_post() {
        assert!(
            lookup("POST", "/api/v1/catalog/scripts/validate")
                .is_some_and(|op| op.side_effect.allowed(true))
        );
        assert!(
            lookup("POST", "/api/v1/stats/billing")
                .is_some_and(|op| op.side_effect == SideEffect::Read)
        );
        assert!(
            !lookup("POST", "/api/v1/catalog/providers")
                .is_some_and(|op| op.side_effect.allowed(true))
        );
        assert!(
            !lookup("DELETE", "/api/v1/catalog/providers")
                .is_some_and(|op| op.side_effect.allowed(true))
        );
    }
}

//! Single-source metadata for MCP-executable Linguist API operations.
//!
//! The legacy `code` tool continues to use its existing REST-shaped request contract; this
//! registry makes its exposed route set and read-only policy explicit before typed `op` calls
//! are layered on top.

pub(super) mod catalog_api;
pub mod discover;
pub mod execute;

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
    /// Whether the operation is available under the current read-only policy.
    #[must_use]
    pub const fn allowed(self, read_only: bool) -> bool {
        !read_only || matches!(self, Self::Read | Self::Validate)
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
        side_effect: READ,
    },
    TypedOperation {
        id: "logs.recent",
        method: "GET",
        path: "/api/v1/stats/recent-requests",
        summary: "Read one bounded page of recent requests with optional time/status/entity filters.",
        keywords: "logs requests recent failures retry time range 日志 请求 失败 重试 最近 流量 用量 最近请求日志 近期请求日志 请求错误 最近失败日志",
        arguments: "startTime?, endTime?, status? (all|success|error), projectId?, providerId?, modelId?, page? (default 1), limit? (1..20; default 5)",
        example: "{\"op\":\"logs.recent\",\"args\":{\"status\":\"error\",\"limit\":5}}",
        side_effect: READ,
    },
    TypedOperation {
        id: "scripts.logs",
        method: "OP",
        path: "scripts.logs",
        summary: "Read recent script invocation logs with safe error diagnostics.",
        keywords: "script logs errors failures hook execution 脚本 日志 失败 错误 钩子",
        arguments: "status?, hook?, owner?, q?, startTime?, endTime?, page? (default 1), limit? (1..20; default 5)",
        example: "{\"op\":\"scripts.logs\",\"args\":{\"status\":\"failed\"}}",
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
        side_effect: READ,
    },
    TypedOperation {
        id: "catalog.resolve",
        method: "OP",
        path: "catalog.resolve",
        summary: "Resolve exact catalog ID or kind/slug/owner; return bounded candidates without credentials or scripts.",
        keywords: "catalog resolve find provider project model route slug owner name 目录 查找 提供商 项目 模型 路由 所有者 标识 目录解析 提供商查找 模型查找 项目查找",
        arguments: "exactly one of id or slug; slug requires kind; owner scopes child entities; limit? (1..5; default 5)",
        example: "{\"op\":\"catalog.resolve\",\"args\":{\"kind\":\"provider\",\"slug\":\"deep-blue\"}}",
        side_effect: READ,
    },
];

/// Explicit MCP route aliases. Catalog resource templates are expanded by [`lookup`].
pub const OPERATIONS: &[OperationDescriptor] = &[
    OperationDescriptor {
        id: "catalog.status",
        method: "GET",
        path: "/api/v1/catalog/status",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "catalog.icons",
        method: "GET",
        path: "/api/v1/catalog/icons",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "catalog.scripts.validate",
        method: "POST",
        path: "/api/v1/catalog/scripts/validate",
        side_effect: VALIDATE,
    },
    OperationDescriptor {
        id: "stats.overview",
        method: "GET",
        path: "/api/v1/stats/overview",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.leaderboard",
        method: "GET",
        path: "/api/v1/stats/leaderboard",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "stats.daily_models",
        method: "GET",
        path: "/api/v1/stats/daily-models",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.traffic",
        method: "GET",
        path: "/api/v1/stats/monitoring/traffic",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.performance",
        method: "GET",
        path: "/api/v1/stats/monitoring/performance",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.routing",
        method: "GET",
        path: "/api/v1/stats/monitoring/routing",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.errors",
        method: "GET",
        path: "/api/v1/stats/monitoring/errors",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.cost",
        method: "GET",
        path: "/api/v1/stats/monitoring/cost",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.scripts",
        method: "GET",
        path: "/api/v1/stats/monitoring/scripts",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "monitoring.runtime",
        method: "GET",
        path: "/api/v1/stats/monitoring/runtime",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.fx",
        method: "GET",
        path: "/api/v1/billing/fx",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.report",
        method: "GET",
        path: "/api/v1/billing/report",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.attempts",
        method: "GET",
        path: "/api/v1/stats/billing/attempts",
        side_effect: READ,
    },
    OperationDescriptor {
        id: "billing.dashboard",
        method: "POST",
        path: "/api/v1/stats/billing",
        side_effect: READ,
    },
];

/// Looks up an exposed operation by its stable business identifier.
#[must_use]
pub fn lookup_id(id: &str) -> Option<&'static TypedOperation> {
    TYPED_OPERATIONS.iter().find(|operation| operation.id == id)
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
            side_effect: operation.side_effect,
        });
    }
    if let Some(operation) = OPERATIONS
        .iter()
        .find(|operation| operation.method == method && operation.path == path)
    {
        return Some(*operation);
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

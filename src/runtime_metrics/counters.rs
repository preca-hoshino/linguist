//! Lock-free inbound, outbound, and WebSocket counters.

use std::sync::atomic::AtomicU64;

/// Route-group index for inbound HTTP breakdowns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum RouteGroup {
    /// `POST /model/{project_id}/v1/chat/completions`
    ProxyChat = 0,
    /// `GET /model/{project_id}/v1/models`
    ProxyModels = 1,
    /// `GET /api/v1/stats/*`
    StatsApi = 2,
    /// `/api/v1/catalog/*` and `/api/v1/billing/*`
    AdminApi = 3,
    /// `/auth/*` OIDC routes
    Auth = 4,
    /// `GET /healthz`
    Healthz = 5,
    /// Static SPA assets and `/icons/*`
    Static = 6,
    /// `GET /api/v1/ws` WebSocket real-time sync channel
    WebSocket = 7,
    /// `POST /mcp` Streamable HTTP API MCP endpoint
    Mcp = 8,
}

impl RouteGroup {
    /// Total number of route groups.
    pub(super) const COUNT: usize = 9;

    /// Classifies an incoming request URI path into a `RouteGroup`.
    #[must_use]
    pub fn classify(path: &str) -> Self {
        if path == "/api/v1/ws" {
            Self::WebSocket
        } else if path == "/mcp" || path.starts_with("/mcp/") {
            Self::Mcp
        } else if path.starts_with("/model/") {
            if path.ends_with("/chat/completions") {
                Self::ProxyChat
            } else {
                Self::ProxyModels
            }
        } else if path.starts_with("/api/v1/stats/") {
            Self::StatsApi
        } else if path.starts_with("/api/") {
            Self::AdminApi
        } else if path.starts_with("/auth/") {
            Self::Auth
        } else if path == "/healthz" {
            Self::Healthz
        } else {
            Self::Static
        }
    }

    /// Human-readable Chinese label and route pattern for UI tables.
    #[must_use]
    pub const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::ProxyChat => ("proxy_chat", "AI 代理 (/model/*/chat/completions)"),
            Self::ProxyModels => ("proxy_models", "模型列表 (/model/*/models)"),
            Self::StatsApi => ("stats_api", "统计与日志 (/api/v1/stats/*)"),
            Self::AdminApi => ("admin_api", "配置与计费 (/api/v1/*)"),
            Self::Auth => ("auth", "OIDC 鉴权 (/auth/*)"),
            Self::Healthz => ("healthz", "健康检查 (/healthz)"),
            Self::Static => ("static", "前端静态资源与图标"),
            Self::WebSocket => ("ws_realtime", "实时同步 WebSocket (/api/v1/ws)"),
            Self::Mcp => ("mcp_api", "API MCP (/mcp)"),
        }
    }

    /// Iterates over all route groups in display order.
    pub(super) const fn all() -> [Self; Self::COUNT] {
        [
            Self::ProxyChat,
            Self::ProxyModels,
            Self::StatsApi,
            Self::AdminApi,
            Self::WebSocket,
            Self::Mcp,
            Self::Auth,
            Self::Healthz,
            Self::Static,
        ]
    }
}

/// Atomic counters for one inbound HTTP route group.
#[derive(Debug, Default)]
pub(super) struct RouteGroupCounters {
    /// Total completed + active requests.
    pub(super) total: AtomicU64,
    /// Active inflight requests.
    pub(super) inflight: AtomicU64,
    /// HTTP 2xx responses.
    pub(super) s2xx: AtomicU64,
    /// HTTP 4xx responses.
    pub(super) s4xx: AtomicU64,
    /// HTTP 5xx responses.
    pub(super) s5xx: AtomicU64,
    /// Inbound request bytes (`Content-Length`).
    pub(super) req_bytes: AtomicU64,
    /// Outbound response bytes streamed/sent to client.
    pub(super) resp_bytes: AtomicU64,
    /// Cumulative response duration in microseconds.
    pub(super) duration_us_sum: AtomicU64,
    /// Completed request count for duration average.
    pub(super) completed_count: AtomicU64,
}

/// Lock-free atomic counters updated on hot paths across the gateway.
#[derive(Debug, Default)]
pub struct RuntimeCounters {
    /// Active inbound HTTP requests.
    pub inbound_inflight: AtomicU64,
    /// Active open SSE response streams.
    pub active_sse_streams: AtomicU64,
    /// Total inbound HTTP requests received.
    pub inbound_total: AtomicU64,
    /// Inbound 2xx responses.
    pub inbound_2xx: AtomicU64,
    /// Inbound 3xx responses.
    pub inbound_3xx: AtomicU64,
    /// Inbound 4xx responses.
    pub inbound_4xx: AtomicU64,
    /// Inbound 5xx responses.
    pub inbound_5xx: AtomicU64,
    /// Total inbound request bytes received.
    pub inbound_req_bytes: AtomicU64,
    /// Total inbound response bytes sent to downstream clients.
    pub inbound_resp_bytes: AtomicU64,
    /// Per-route-group counters.
    pub(super) groups: [RouteGroupCounters; RouteGroup::COUNT],

    /// Active outbound upstream requests.
    pub outbound_inflight: AtomicU64,
    /// Total outbound upstream HTTP attempts.
    pub outbound_total: AtomicU64,
    /// Outbound upstream 2xx responses.
    pub outbound_2xx: AtomicU64,
    /// Outbound upstream 429 rate-limit responses.
    pub outbound_429: AtomicU64,
    /// Outbound upstream 4xx (excluding 429) responses.
    pub outbound_4xx: AtomicU64,
    /// Outbound upstream 5xx responses.
    pub outbound_5xx: AtomicU64,
    /// Outbound upstream transport/timeout errors.
    pub outbound_conn_err: AtomicU64,
    /// Total outbound request bytes sent to upstream providers.
    pub outbound_req_bytes: AtomicU64,
    /// Total outbound response bytes received from upstream providers.
    pub outbound_resp_bytes: AtomicU64,
    /// Upstream fallback/retry count (`attempt > 1`).
    pub outbound_retry_count: AtomicU64,
    /// Interrupted SSE streams.
    pub outbound_sse_interrupted: AtomicU64,
    /// Cumulative outbound upstream duration in microseconds.
    pub outbound_duration_us_sum: AtomicU64,
    /// Completed outbound upstream attempts for duration average.
    pub outbound_completed_count: AtomicU64,

    /// Cumulative gateway routing stage duration in microseconds.
    pub routing_us_sum: AtomicU64,
    /// Count of recorded routing durations.
    pub routing_count: AtomicU64,
    /// Cumulative attempt preparation duration in microseconds.
    pub prep_us_sum: AtomicU64,
    /// Count of recorded prep durations.
    pub prep_count: AtomicU64,

    /// Active authenticated WebSocket connections.
    pub active_ws_connections: AtomicU64,
    /// Cumulative inbound WebSocket frames/messages.
    pub ws_messages_in: AtomicU64,
    /// Cumulative outbound WebSocket frames/messages.
    pub ws_messages_out: AtomicU64,
    /// Cumulative inbound WebSocket payload bytes.
    pub ws_bytes_in: AtomicU64,
    /// Cumulative outbound WebSocket payload bytes.
    pub ws_bytes_out: AtomicU64,
}

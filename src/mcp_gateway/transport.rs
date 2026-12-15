//! Upstream MCP transport adapters (`streamable_http`, `sse`, `stdio`, `builtin`).

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::models::{McpServerConfig, McpTransportType};
use crate::state::AppState;

/// Per-attempt transport overrides produced by `onMcpIngress` / `onMcpPrepareAttempt`.
#[derive(Debug, Default, Clone)]
pub struct UpstreamRequestOverrides {
    /// Header additions/replacements (`None` deletes).
    pub headers: BTreeMap<String, Option<String>>,
    /// URL query parameter additions/replacements (`None` deletes).
    pub query: BTreeMap<String, Option<String>>,
    /// Stdio subprocess environment variable overrides (`None` deletes).
    pub env: BTreeMap<String, Option<String>>,
    /// Selected slot ID when `server.credentials.authType == "pool"`.
    pub credential_slot: Option<String>,
    /// Forces read-only Admin MCP execution when the endpoint binding has `read_only_only`.
    pub force_read_only: bool,
}

/// Normalized response from calling an upstream MCP server.
#[derive(Debug, Clone)]
pub struct UpstreamMcpResponse {
    /// Upstream HTTP status code (when HTTP-based).
    pub upstream_status_code: Option<i32>,
    /// Negotiated protocol version.
    pub protocol_version: Option<String>,
    /// Upstream session ID if returned.
    pub upstream_session_id: Option<String>,
    /// Parsed JSON-RPC response object.
    pub body: Value,
    /// Whether the upstream responded via SSE stream.
    pub is_stream: bool,
    /// Number of SSE events observed.
    pub stream_event_count: i32,
    /// Parsed SSE JSON events captured in arrival order (when `is_stream == true`).
    pub stream_events: Vec<Value>,
    /// Latency to first byte in ms.
    pub first_byte_ms: f64,
    /// Captured stderr tail (for `stdio` errors).
    pub stderr_excerpt: Option<String>,
}

/// Dispatches a JSON-RPC request to the configured upstream MCP transport.
///
/// Calls `on_stream_start` when the first upstream SSE JSON event is received.
///
/// # Errors
/// Returns an error on connection, protocol, timeout, or process failure.
pub async fn call_upstream(
    state: &AppState,
    server: &McpServerConfig,
    payload: &Value,
    overrides: &UpstreamRequestOverrides,
    timeout_ms: u64,
    on_stream_start: impl FnOnce() + Send,
) -> Result<UpstreamMcpResponse> {
    match server.transport_type {
        McpTransportType::Builtin => {
            call_builtin_admin(state, overrides.force_read_only, payload).await
        }
        McpTransportType::StreamableHttp => {
            call_streamable_http(
                &state.http_client,
                server,
                payload,
                overrides,
                timeout_ms,
                on_stream_start,
            )
            .await
        }
        McpTransportType::Sse => {
            call_legacy_sse(
                &state.http_client,
                server,
                payload,
                overrides,
                timeout_ms,
                on_stream_start,
            )
            .await
        }
        McpTransportType::Stdio => call_stdio(server, payload, overrides, timeout_ms).await,
    }
}

/// In-process dispatch to the built-in Linguist Admin MCP runtime.
///
/// # Errors
/// Returns an error when built-in Admin MCP is disabled in settings or unavailable.
pub async fn call_builtin_admin(
    state: &AppState,
    force_read_only: bool,
    payload: &Value,
) -> Result<UpstreamMcpResponse> {
    let started = Instant::now();
    let Some(runtime) = state.mcp.as_ref() else {
        bail!("Built-in Linguist Admin MCP runtime is disabled");
    };

    let policy = if let Some(pool) = state.db_pool.as_ref() {
        match crate::mcp_gateway::admin_api::load_admin_settings_dto(pool).await {
            Ok(settings) => {
                if !settings.enabled {
                    bail!("Built-in Linguist Admin MCP is disabled in settings");
                }
                crate::mcp::auth::McpAccessPolicy {
                    read_only: !settings.allow_write_operations || force_read_only,
                    allow_destructive: settings.allow_destructive_operations && !force_read_only,
                    allow_code_mode: settings.allow_code_mode,
                    redact_secrets: settings.redact_secrets,
                    scopes: crate::mcp::auth::McpScopeSet::from_flags(
                        settings.allow_model_catalog,
                        settings.allow_mcp_catalog,
                        settings.allow_model_telemetry,
                        settings.allow_mcp_telemetry,
                        settings.allow_core_monitoring,
                        settings.allow_billing,
                    ),
                }
            }
            Err(_) => crate::mcp::auth::McpAccessPolicy::full_access(true),
        }
    } else if force_read_only {
        crate::mcp::auth::McpAccessPolicy::read_only_all(true)
    } else {
        crate::mcp::auth::McpAccessPolicy::full_access(true)
    };
    let body = crate::mcp::protocol::handle_single_message(runtime, policy, payload.clone())
        .await
        .unwrap_or_else(|| json!({}));
    Ok(UpstreamMcpResponse {
        upstream_status_code: Some(200),
        protocol_version: Some("2025-11-25".to_string()),
        upstream_session_id: None,
        body,
        is_stream: false,
        stream_event_count: 0,
        stream_events: Vec::new(),
        first_byte_ms: started.elapsed().as_secs_f64() * 1000.0,
        stderr_excerpt: None,
    })
}

/// Calls a Streamable HTTP upstream MCP server (supports JSON and SSE responses).
#[allow(clippy::too_many_lines)]
async fn call_streamable_http(
    client: &reqwest::Client,
    server: &McpServerConfig,
    payload: &Value,
    overrides: &UpstreamRequestOverrides,
    timeout_ms: u64,
    on_stream_start: impl FnOnce(),
) -> Result<UpstreamMcpResponse> {
    let started = Instant::now();
    let url = server
        .transport_config
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("mcpServer '{}' missing transportConfig.url", server.slug))?;

    let protocol_version = server
        .transport_config
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("2025-11-25")
        .to_string();

    let mut req = client
        .post(url)
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", &protocol_version);

    req = apply_config_headers(req, server, overrides);

    let resp = req
        .json(payload)
        .send()
        .await
        .with_context(|| format!("failed to reach Streamable HTTP MCP server '{url}'"))?;

    let status = i32::from(resp.status().as_u16());
    let first_byte_ms = started.elapsed().as_secs_f64() * 1000.0;
    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if content_type.contains("text/event-stream") {
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut events = Vec::new();
        let mut on_stream_start = Some(on_stream_start);

        while let Some(chunk) = stream.next().await {
            let bytes = chunk.context("error reading upstream MCP SSE stream")?;
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                if let Some(data) = line.strip_prefix("data:") {
                    let trimmed = data.trim();
                    if !trimmed.is_empty()
                        && let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
                    {
                        if let Some(notify) = on_stream_start.take() {
                            notify();
                        }
                        events.push(parsed);
                    }
                }
            }
        }
        let body = events
            .last()
            .cloned()
            .ok_or_else(|| anyhow!("empty SSE stream from MCP server"))?;
        let event_count = i32::try_from(events.len()).unwrap_or(i32::MAX);
        return Ok(UpstreamMcpResponse {
            upstream_status_code: Some(status),
            protocol_version: Some(protocol_version),
            upstream_session_id: session_id,
            body,
            is_stream: true,
            stream_event_count: event_count,
            stream_events: events,
            first_byte_ms,
            stderr_excerpt: None,
        });
    }

    let text = resp
        .text()
        .await
        .context("failed reading upstream MCP response body")?;
    let body = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&text)
            .unwrap_or_else(|_| json!({ "error": { "code": -32000, "message": text } }))
    };

    Ok(UpstreamMcpResponse {
        upstream_status_code: Some(status),
        protocol_version: Some(protocol_version),
        upstream_session_id: session_id,
        body,
        is_stream: false,
        stream_event_count: 0,
        stream_events: Vec::new(),
        first_byte_ms,
        stderr_excerpt: None,
    })
}

/// Calls a Legacy HTTP+SSE upstream MCP server (`GET /sse` -> `event: endpoint` -> `POST`).
#[allow(clippy::too_many_lines)]
async fn call_legacy_sse(
    client: &reqwest::Client,
    server: &McpServerConfig,
    payload: &Value,
    overrides: &UpstreamRequestOverrides,
    timeout_ms: u64,
    on_stream_start: impl FnOnce(),
) -> Result<UpstreamMcpResponse> {
    let started = Instant::now();
    let sse_url = server
        .transport_config
        .get("sseUrl")
        .or_else(|| server.transport_config.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("mcpServer '{}' missing transportConfig.sseUrl", server.slug))?;

    let mut get_req = client
        .get(sse_url)
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .header("accept", "text/event-stream");
    get_req = apply_config_headers(get_req, server, overrides);

    let resp = get_req
        .send()
        .await
        .with_context(|| format!("failed to open legacy SSE stream at '{sse_url}'"))?;
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut post_endpoint: Option<String> = None;
    let mut current_event = String::new();

    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms.max(1000));
    while post_endpoint.is_none() {
        let next = tokio::time::timeout_at(deadline, stream.next())
            .await
            .map_err(|_| anyhow!("timed out waiting for SSE endpoint event"))?;
        let Some(chunk) = next else {
            bail!("SSE stream closed before receiving endpoint event");
        };
        let bytes = chunk.context("error reading SSE handshake")?;
        buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim_end_matches('\r').to_string();
            buf.drain(..=pos);
            if let Some(ev) = line.strip_prefix("event:") {
                current_event = ev.trim().to_string();
            } else if let Some(data) = line.strip_prefix("data:")
                && current_event == "endpoint"
            {
                let ep = data.trim();
                let resolved = if ep.starts_with("http://") || ep.starts_with("https://") {
                    ep.to_string()
                } else {
                    let base = reqwest::Url::parse(sse_url)?;
                    base.join(ep)?.to_string()
                };
                post_endpoint = Some(resolved);
            }
        }
    }

    let post_url = post_endpoint.ok_or_else(|| anyhow!("missing SSE post endpoint"))?;
    let mut post_req = client
        .post(&post_url)
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .header("content-type", "application/json");
    post_req = apply_config_headers(post_req, server, overrides);
    let post_resp = post_req.json(payload).send().await?;
    let post_status = i32::from(post_resp.status().as_u16());
    let first_byte_ms = started.elapsed().as_secs_f64() * 1000.0;

    let target_id = payload.get("id").cloned();
    let mut events = Vec::new();
    let mut on_stream_start = Some(on_stream_start);
    loop {
        let next = tokio::time::timeout_at(deadline, stream.next())
            .await
            .map_err(|_| anyhow!("timed out waiting for SSE JSON-RPC response"))?;
        let Some(chunk) = next else {
            bail!("SSE stream closed before response arrived");
        };
        let bytes = chunk?;
        buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim_end_matches('\r').to_string();
            buf.drain(..=pos);
            if let Some(data) = line.strip_prefix("data:") {
                let trimmed = data.trim();
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    if let Some(notify) = on_stream_start.take() {
                        notify();
                    }
                    let is_match = target_id.is_none() || parsed.get("id") == target_id.as_ref();
                    events.push(parsed.clone());
                    if is_match {
                        let event_count = i32::try_from(events.len()).unwrap_or(i32::MAX);
                        return Ok(UpstreamMcpResponse {
                            upstream_status_code: Some(post_status),
                            protocol_version: Some("2024-11-05".to_string()),
                            upstream_session_id: None,
                            body: parsed,
                            is_stream: true,
                            stream_event_count: event_count,
                            stream_events: events,
                            first_byte_ms,
                            stderr_excerpt: None,
                        });
                    }
                }
            }
        }
    }
}

/// Spawns a controlled local `stdio` MCP subprocess and exchanges newline-delimited JSON-RPC.
#[allow(clippy::too_many_lines)]
async fn call_stdio(
    server: &McpServerConfig,
    payload: &Value,
    overrides: &UpstreamRequestOverrides,
    timeout_ms: u64,
) -> Result<UpstreamMcpResponse> {
    let started = Instant::now();
    let command = server
        .transport_config
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "mcpServer '{}' missing transportConfig.command",
                server.slug
            )
        })?;

    let mut cmd = Command::new(command);
    cmd.env_clear();
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }
    if let Some(args) = server
        .transport_config
        .get("args")
        .and_then(Value::as_array)
    {
        for arg in args.iter().filter_map(Value::as_str) {
            cmd.arg(arg);
        }
    }
    if let Some(cwd) = server
        .transport_config
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        cmd.current_dir(cwd);
    }
    if let Some(env_obj) = server
        .transport_config
        .get("envStatic")
        .and_then(Value::as_object)
    {
        for (k, v) in env_obj {
            if let Some(val) = v.as_str() {
                cmd.env(k, val);
            }
        }
    }
    if let Some(env_obj) = server.credentials.get("env").and_then(Value::as_object) {
        for (k, v) in env_obj {
            let key = k.trim();
            if !key.is_empty()
                && let Some(val) = v.as_str()
            {
                cmd.env(key, val);
            }
        }
    }
    if server.credentials.get("authType").and_then(Value::as_str) == Some("pool")
        && let Some((key, secret)) =
            resolve_pool_stdio_env(server, overrides.credential_slot.as_deref())
    {
        cmd.env(key, secret);
    }
    for (k, v) in &overrides.env {
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        match v {
            Some(val) => {
                cmd.env(key, val);
            }
            None => {
                cmd.env_remove(key);
            }
        }
    }

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn stdio MCP command '{command}'"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("missing child stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("missing child stdout"))?;
    let mut stderr = child.stderr.take();

    let mut reader = BufReader::new(stdout).lines();

    let method = payload.get("method").and_then(Value::as_str).unwrap_or("");
    if method != "initialize" {
        let init_msg = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "linguist-mcp-gateway", "version": "0.2.1" }
            }
        });
        let line = serde_json::to_string(&init_msg)? + "\n";
        stdin.write_all(line.as_bytes()).await?;
        let _ = tokio::time::timeout(
            Duration::from_millis(timeout_ms.max(2000)),
            reader.next_line(),
        )
        .await;
        let inited = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let inited_line = serde_json::to_string(&inited)? + "\n";
        stdin.write_all(inited_line.as_bytes()).await?;
    }

    let req_line = serde_json::to_string(payload)? + "\n";
    stdin.write_all(req_line.as_bytes()).await?;
    stdin.flush().await?;

    let line = tokio::time::timeout(
        Duration::from_millis(timeout_ms.max(2000)),
        reader.next_line(),
    )
    .await
    .map_err(|_| anyhow!("stdio MCP command timed out waiting for response"))?
    .context("failed reading stdio MCP stdout")?;

    let first_byte_ms = started.elapsed().as_secs_f64() * 1000.0;
    let body: Value = if let Some(raw) = line {
        serde_json::from_str(&raw)
            .with_context(|| format!("invalid JSON-RPC line from stdio MCP: {raw}"))?
    } else {
        let mut err_buf = String::new();
        if let Some(mut se) = stderr.take() {
            let _ = tokio::io::AsyncReadExt::read_to_string(&mut se, &mut err_buf).await;
        }
        return Err(anyhow!(
            "stdio MCP exited without response: {}",
            err_buf.chars().take(500).collect::<String>()
        ));
    };

    Ok(UpstreamMcpResponse {
        upstream_status_code: None,
        protocol_version: Some("2025-11-25".to_string()),
        upstream_session_id: None,
        body,
        is_stream: false,
        stream_event_count: 0,
        stream_events: Vec::new(),
        first_byte_ms,
        stderr_excerpt: None,
    })
}

/// Inserts a valid header name/value pair, replacing any existing case-insensitive entry.
fn insert_header(map: &mut HeaderMap, key: &str, val: &str) {
    if let Ok(name) = HeaderName::from_bytes(key.trim().as_bytes())
        && let Ok(value) = HeaderValue::from_str(val)
    {
        map.insert(name, value);
    }
}

/// Resolves an enabled slot secret from `credentials.slots` by `slot_id`, or first enabled slot.
fn resolve_pool_slot<'a>(server: &'a McpServerConfig, slot_id: Option<&str>) -> Option<&'a str> {
    let slots = server.credentials.get("slots").and_then(Value::as_array)?;
    let requested = slot_id.map(str::trim).filter(|s| !s.is_empty());
    let chosen = requested
        .and_then(|target| {
            slots.iter().find(|s| {
                s.get("id").and_then(Value::as_str).map(str::trim) == Some(target)
                    && s.get("enabled").and_then(Value::as_bool).unwrap_or(true)
            })
        })
        .or_else(|| {
            slots
                .iter()
                .find(|s| s.get("enabled").and_then(Value::as_bool).unwrap_or(true))
        })?;
    chosen
        .get("secret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Resolves the Stdio env `(VAR_NAME, SECRET)` for `authType == "pool"`.
fn resolve_pool_stdio_env<'a>(
    server: &'a McpServerConfig,
    slot_id: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let secret = resolve_pool_slot(server, slot_id)?;
    let env_name = server
        .credentials
        .get("envName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("MCP_API_KEY");
    Some((env_name, secret))
}

/// Applies non-sensitive config headers, encrypted credentials (`bearer`/`headers`/`query`/`pool`),
/// and script overrides using case-insensitive header replacement (`script > credentials > static`).
#[allow(clippy::too_many_lines)]
fn apply_config_headers(
    mut req: reqwest::RequestBuilder,
    server: &McpServerConfig,
    overrides: &UpstreamRequestOverrides,
) -> reqwest::RequestBuilder {
    let mut hdrs = HeaderMap::new();
    let mut query_map: BTreeMap<String, String> = BTreeMap::new();

    if let Some(headers) = server
        .transport_config
        .get("headers")
        .and_then(Value::as_object)
    {
        for (k, v) in headers {
            if let Some(val) = v.as_str() {
                insert_header(&mut hdrs, k, val);
            }
        }
    }

    match server
        .credentials
        .get("authType")
        .and_then(Value::as_str)
        .unwrap_or("none")
    {
        "bearer" => {
            if let Some(token) = server
                .credentials
                .get("token")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                insert_header(&mut hdrs, "authorization", &format!("Bearer {token}"));
            }
        }
        "headers" => {
            if let Some(headers) = server.credentials.get("headers").and_then(Value::as_object) {
                for (k, v) in headers {
                    let key = k.trim();
                    if !key.is_empty()
                        && let Some(val) = v.as_str().map(str::trim).filter(|s| !s.is_empty())
                    {
                        insert_header(&mut hdrs, key, val);
                    }
                }
            }
        }
        "query" => {
            if let Some(params) = server.credentials.get("query").and_then(Value::as_object) {
                for (k, v) in params {
                    let key = k.trim();
                    if !key.is_empty()
                        && let Some(val) = v.as_str().map(str::trim).filter(|s| !s.is_empty())
                    {
                        query_map.insert(key.to_string(), val.to_string());
                    }
                }
            }
        }
        "pool" => {
            if let Some(secret) = resolve_pool_slot(server, overrides.credential_slot.as_deref()) {
                let header_name = server
                    .credentials
                    .get("headerName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("authorization");
                let default_prefix = if header_name.eq_ignore_ascii_case("authorization") {
                    "Bearer "
                } else {
                    ""
                };
                let prefix = server
                    .credentials
                    .get("valuePrefix")
                    .and_then(Value::as_str)
                    .unwrap_or(default_prefix);
                insert_header(&mut hdrs, header_name, &format!("{prefix}{secret}"));
            }
        }
        _ => {}
    }

    for (k, opt_val) in &overrides.headers {
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        match opt_val {
            Some(val) => insert_header(&mut hdrs, key, val),
            None => {
                if let Ok(name) = HeaderName::from_bytes(key.as_bytes()) {
                    hdrs.remove(name);
                }
            }
        }
    }

    for (k, opt_val) in &overrides.query {
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        match opt_val {
            Some(val) => {
                query_map.insert(key.to_string(), val.clone());
            }
            None => {
                query_map.remove(key);
            }
        }
    }

    if !hdrs.is_empty() {
        req = req.headers(hdrs);
    }
    if !query_map.is_empty() {
        let pairs: Vec<(&str, &str)> = query_map
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        req = req.query(&pairs);
    }
    req
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CompiledScriptChain;

    fn mock_server(credentials: Value) -> McpServerConfig {
        McpServerConfig {
            id: "msv_deadbeef".to_string(),
            slug: "test-mcp".to_string(),
            name: "Test MCP".to_string(),
            icon: "mcp".to_string(),
            enabled: true,
            is_system: false,
            transport_type: McpTransportType::StreamableHttp,
            transport_config: json!({
                "url": "https://example.com/mcp",
                "headers": { "X-Static": "old", "X-Remove": "bye" }
            }),
            credentials,
            health_enabled: true,
            health_mode: "ping".to_string(),
            health_tool_name: None,
            health_tool_args: None,
            scripts: Vec::new(),
            compiled: CompiledScriptChain::default(),
            tool_overrides: Vec::new(),
        }
    }

    #[test]
    fn applies_bearer_headers_query_pool_and_case_insensitive_overrides() -> Result<()> {
        let client = reqwest::Client::new();
        let empty = UpstreamRequestOverrides::default();

        let bearer_srv = mock_server(json!({ "authType": "bearer", "token": "tok_123" }));
        let mut override_auth = UpstreamRequestOverrides::default();
        override_auth.headers.insert(
            "Authorization".to_string(),
            Some("Bearer pool_key_2".to_string()),
        );
        override_auth.headers.insert("X-Remove".to_string(), None);
        override_auth
            .query
            .insert("tenant".to_string(), Some("acme".to_string()));

        let req = apply_config_headers(
            client.post("https://example.com/mcp"),
            &bearer_srv,
            &override_auth,
        )
        .build()?;
        let auth_vals: Vec<_> = req
            .headers()
            .get_all("authorization")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(auth_vals, vec!["Bearer pool_key_2"]);
        assert!(req.headers().get("x-remove").is_none());
        assert_eq!(
            req.headers().get("x-static").and_then(|v| v.to_str().ok()),
            Some("old")
        );
        assert_eq!(req.url().query(), Some("tenant=acme"));

        let pool_srv = mock_server(json!({
            "authType": "pool",
            "headerName": "X-API-Key",
            "valuePrefix": "",
            "slots": [
                { "id": "k1", "secret": "sec_1", "enabled": false },
                { "id": "k2", "secret": "sec_2", "enabled": true },
                { "id": "k3", "secret": "sec_3", "enabled": true }
            ]
        }));
        let default_pool_req =
            apply_config_headers(client.post("https://example.com/mcp"), &pool_srv, &empty)
                .build()?;
        assert_eq!(
            default_pool_req
                .headers()
                .get("x-api-key")
                .and_then(|v| v.to_str().ok()),
            Some("sec_2")
        );

        let pick_k3 = UpstreamRequestOverrides {
            credential_slot: Some("k3".to_string()),
            ..Default::default()
        };
        let picked_req =
            apply_config_headers(client.post("https://example.com/mcp"), &pool_srv, &pick_k3)
                .build()?;
        assert_eq!(
            picked_req
                .headers()
                .get("x-api-key")
                .and_then(|v| v.to_str().ok()),
            Some("sec_3")
        );
        Ok(())
    }
}

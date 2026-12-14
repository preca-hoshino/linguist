//! Upstream MCP transport adapters (`streamable_http`, `sse`, `stdio`, `builtin`).

use std::collections::HashMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::models::{McpServerConfig, McpTransportType};
use crate::state::AppState;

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
    /// Latency to first byte in ms.
    pub first_byte_ms: f64,
    /// Captured stderr tail (for `stdio` errors).
    pub stderr_excerpt: Option<String>,
}

/// Dispatches a JSON-RPC request to the configured upstream MCP transport.
///
/// # Errors
/// Returns an error on connection, protocol, timeout, or process failure.
#[allow(clippy::implicit_hasher)]
pub async fn call_upstream(
    state: &AppState,
    server: &McpServerConfig,
    payload: &Value,
    extra_headers: &HashMap<String, String>,
    timeout_ms: u64,
) -> Result<UpstreamMcpResponse> {
    match server.transport_type {
        McpTransportType::Builtin => call_builtin(state, payload).await,
        McpTransportType::StreamableHttp => {
            call_streamable_http(
                &state.http_client,
                server,
                payload,
                extra_headers,
                timeout_ms,
            )
            .await
        }
        McpTransportType::Sse => {
            call_legacy_sse(
                &state.http_client,
                server,
                payload,
                extra_headers,
                timeout_ms,
            )
            .await
        }
        McpTransportType::Stdio => call_stdio(server, payload, timeout_ms).await,
    }
}

/// In-process dispatch to the built-in Linguist Admin MCP runtime.
async fn call_builtin(state: &AppState, payload: &Value) -> Result<UpstreamMcpResponse> {
    let started = Instant::now();
    let Some(runtime) = state.mcp.as_ref() else {
        bail!("Built-in Linguist Admin MCP runtime is disabled");
    };

    let allow_write: bool = if let Some(pool) = state.db_pool.as_ref() {
        let row: Option<(bool, bool)> = sqlx::query_as(
            "SELECT enabled, allow_write_operations FROM mcp_admin_settings WHERE singleton",
        )
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
        if let Some((enabled, allow_write)) = row {
            if !enabled {
                bail!("Built-in Linguist Admin MCP is disabled in settings");
            }
            allow_write
        } else {
            true
        }
    } else {
        true
    };

    let policy = crate::mcp::auth::McpAccessPolicy {
        read_only: !allow_write,
        redact_secrets: true,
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
        first_byte_ms: started.elapsed().as_secs_f64() * 1000.0,
        stderr_excerpt: None,
    })
}

/// Calls a Streamable HTTP upstream MCP server (supports JSON and SSE responses).
async fn call_streamable_http(
    client: &reqwest::Client,
    server: &McpServerConfig,
    payload: &Value,
    extra_headers: &HashMap<String, String>,
    timeout_ms: u64,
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

    req = apply_config_headers(req, server, extra_headers);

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
        let mut last_json: Option<Value> = None;
        let mut event_count = 0i32;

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
                        event_count = event_count.saturating_add(1);
                        last_json = Some(parsed);
                    }
                }
            }
        }
        let body = last_json.ok_or_else(|| anyhow!("empty SSE stream from MCP server"))?;
        return Ok(UpstreamMcpResponse {
            upstream_status_code: Some(status),
            protocol_version: Some(protocol_version),
            upstream_session_id: session_id,
            body,
            is_stream: true,
            stream_event_count: event_count,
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
        first_byte_ms,
        stderr_excerpt: None,
    })
}

/// Calls a Legacy HTTP+SSE upstream MCP server (`GET /sse` -> `event: endpoint` -> `POST`).
async fn call_legacy_sse(
    client: &reqwest::Client,
    server: &McpServerConfig,
    payload: &Value,
    extra_headers: &HashMap<String, String>,
    timeout_ms: u64,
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
    get_req = apply_config_headers(get_req, server, extra_headers);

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
    post_req = apply_config_headers(post_req, server, extra_headers);
    let post_resp = post_req.json(payload).send().await?;
    let post_status = i32::from(post_resp.status().as_u16());
    let first_byte_ms = started.elapsed().as_secs_f64() * 1000.0;

    let target_id = payload.get("id").cloned();
    let mut event_count = 0i32;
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
                    event_count = event_count.saturating_add(1);
                    if target_id.is_none() || parsed.get("id") == target_id.as_ref() {
                        return Ok(UpstreamMcpResponse {
                            upstream_status_code: Some(post_status),
                            protocol_version: Some("2024-11-05".to_string()),
                            upstream_session_id: None,
                            body: parsed,
                            is_stream: true,
                            stream_event_count: event_count,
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
            if let Some(val) = v.as_str() {
                cmd.env(k, val);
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
        first_byte_ms,
        stderr_excerpt: None,
    })
}

/// Applies non-sensitive config headers, encrypted credentials, and script overrides.
fn apply_config_headers(
    mut req: reqwest::RequestBuilder,
    server: &McpServerConfig,
    extra_headers: &HashMap<String, String>,
) -> reqwest::RequestBuilder {
    if let Some(headers) = server
        .transport_config
        .get("headers")
        .and_then(Value::as_object)
    {
        for (k, v) in headers {
            if let Some(val) = v.as_str() {
                req = req.header(k.as_str(), val);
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
                .filter(|t| !t.trim().is_empty())
            {
                req = req.bearer_auth(token);
            }
        }
        "headers" => {
            if let Some(headers) = server.credentials.get("headers").and_then(Value::as_object) {
                for (k, v) in headers {
                    if let Some(val) = v.as_str() {
                        req = req.header(k.as_str(), val);
                    }
                }
            }
        }
        _ => {}
    }
    for (k, v) in extra_headers {
        req = req.header(k.as_str(), v.as_str());
    }
    req
}

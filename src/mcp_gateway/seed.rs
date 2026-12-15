//! Rich demonstration MCP catalog and 180-day dual-domain telemetry seeding.

use anyhow::Result;
use chrono::{Duration, NaiveDate, Utc};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::short_id::{EntityKind, generate_random};
use crate::db::local_stat_date;

/// Seeds realistic MCP servers, endpoints, bindings, capabilities, and 180-day MCP + cost + script logs.
///
/// # Errors
/// Returns an error if any PostgreSQL write fails.
#[allow(clippy::too_many_lines)]
pub async fn seed_mcp_demo(
    pool: &PgPool,
    secrets: &CatalogSecrets,
    tz_offset_secs: i32,
    days: u32,
) -> Result<usize> {
    let existing_eps: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalog_mcp_endpoints WHERE NOT is_deleted AND NOT is_system",
    )
    .fetch_one(pool)
    .await?;

    let (srv_admin, srv_gh, srv_brave, srv_pg, ep_admin, ep_coding, ep_sre, ep_ro) = if existing_eps
        == 0
    {
        seed_mcp_catalog(pool, secrets).await?
    } else {
        let first_ep: String = sqlx::query_scalar(
                "SELECT id FROM catalog_mcp_endpoints WHERE NOT is_deleted ORDER BY position ASC LIMIT 1",
            )
            .fetch_one(pool)
            .await?;
        (
            "msv_00000000".to_string(),
            "msv_00000000".to_string(),
            "msv_00000000".to_string(),
            "msv_00000000".to_string(),
            first_ep.clone(),
            first_ep.clone(),
            first_ep.clone(),
            first_ep,
        )
    };

    // Backfill daily_model_cost_stats from existing request_logs
    sqlx::query(
        "INSERT INTO daily_model_cost_stats (stat_date, project_id, currency, total_amount, priced_count, unpriced_count, updated_at) \
         SELECT (created_at AT TIME ZONE 'UTC' + make_interval(secs => $1::int))::date AS d, \
                project_id, \
                COALESCE(billing_currency, 'CNY'), \
                COALESCE(SUM(billing_amount), 0), \
                COUNT(*) FILTER (WHERE billing_amount IS NOT NULL), \
                COUNT(*) FILTER (WHERE billing_amount IS NULL), \
                NOW() \
         FROM business_request_logs \
         GROUP BY d, project_id, COALESCE(billing_currency, 'CNY') \
         ON CONFLICT (stat_date, project_id, currency) DO UPDATE SET \
         total_amount = EXCLUDED.total_amount, priced_count = EXCLUDED.priced_count, \
         unpriced_count = EXCLUDED.unpriced_count, updated_at = NOW()",
    )
    .bind(tz_offset_secs)
    .execute(pool)
    .await?;

    let now = Utc::now();
    let total_days = i64::from(days.max(1));
    let mut tx = pool.begin().await?;
    let mut inserted = 0usize;
    let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;

    let profiles = [
        (
            &ep_coding,
            &srv_gh,
            "streamable_http",
            "gh__search_code",
            "search_code",
            0.008_f64,
            145.0_f64,
        ),
        (
            &ep_coding,
            &srv_gh,
            "streamable_http",
            "gh__create_issue",
            "create_issue",
            0.015_f64,
            290.0_f64,
        ),
        (
            &ep_sre,
            &srv_pg,
            "stdio",
            "pg__query_readonly",
            "query_readonly",
            0.005_f64,
            65.0_f64,
        ),
        (
            &ep_sre,
            &srv_brave,
            "sse",
            "brave__web_search",
            "web_search",
            0.025_f64,
            420.0_f64,
        ),
        (
            &ep_admin, &srv_admin, "builtin", "execute", "execute", 0.0_f64, 38.0_f64,
        ),
        (
            &ep_ro, &srv_admin, "builtin", "search", "search", 0.0_f64, 14.0_f64,
        ),
    ];

    for offset in (0..total_days).rev() {
        let day_base = now - Duration::days(offset);
        let calls_today = if offset < 7 {
            14 + (next_rand(&mut rng) % 16)
        } else {
            5 + (next_rand(&mut rng) % 12)
        };

        for idx in 0..calls_today {
            let p_idx = usize::try_from(next_rand(&mut rng)).unwrap_or(0) % profiles.len();
            let (ep_id, srv_id, transport, tool_name, up_tool, unit_cost, base_ms) =
                profiles[p_idx];
            let jitter = i64::try_from((next_rand(&mut rng) % 40_000) + idx * 19).unwrap_or(60);
            let ts = day_base - Duration::seconds(jitter);
            let uid = Uuid::new_v4();

            let err_roll = next_rand(&mut rng) % 100;
            let (status_code, rpc_error_code, tool_is_error, error_layer, outcome) = if err_roll < 2
            {
                (502, None, false, Some("transport"), "transport_error")
            } else if err_roll < 4 {
                (200, Some(-32602), false, Some("jsonrpc"), "rpc_error")
            } else if err_roll < 7 {
                (200, None, true, Some("tool"), "tool_error")
            } else {
                (200, None, false, None, "success")
            };

            let req_bytes = i64::try_from(240 + (next_rand(&mut rng) % 1_800)).unwrap_or(400);
            let resp_bytes = i64::try_from(600 + (next_rand(&mut rng) % 18_000)).unwrap_or(1_200);
            #[allow(clippy::cast_precision_loss)]
            let dur_ms = (base_ms * (0.6 + ((next_rand(&mut rng) % 90) as f64) / 100.0)).max(8.0);
            let init_ms = if transport == "builtin" { 0.0 } else { 12.0 };
            let bill_amt = if unit_cost > 0.0 && error_layer != Some("transport") {
                Some(unit_cost)
            } else {
                None
            };
            let bill_status = if bill_amt.is_some() { "priced" } else { "free" };

            sqlx::query(
                "INSERT INTO mcp_request_logs ( \
                    request_uid, parent_request_uid, attempt_index, is_fallback, created_at, \
                    mcp_endpoint_id, mcp_server_id, call_kind, transport_type, is_stream, \
                    protocol_version, rpc_method, tool_name, upstream_tool_name, status_code, \
                    rpc_error_code, tool_is_error, error_layer, upstream_outcome, downstream_status_code, \
                    downstream_outcome, request_bytes, response_bytes, total_duration_ms, \
                    gateway_overhead_ms, binding_ms, attempt_prep_ms, session_init_ms, upstream_first_byte_ms, \
                    billing_amount, billing_currency, billing_status \
                 ) VALUES ( \
                    $1,$1,1,FALSE,$2,$3,$4,'business',$5,FALSE,'2025-11-25','tools/call',$6,$7,$8, \
                    $9,$10,$11,$12,$8,'delivered',$13,$14,$15,3.2,1.8,1.4,$16,$17,$18,'CNY',$19 \
                 ) ON CONFLICT (request_uid) DO NOTHING",
            )
            .bind(uid)
            .bind(ts)
            .bind(ep_id)
            .bind(srv_id)
            .bind(transport)
            .bind(tool_name)
            .bind(up_tool)
            .bind(status_code)
            .bind(rpc_error_code)
            .bind(tool_is_error)
            .bind(error_layer)
            .bind(outcome)
            .bind(req_bytes)
            .bind(resp_bytes)
            .bind(dur_ms)
            .bind(init_ms)
            .bind(dur_ms * 0.4)
            .bind(bill_amt)
            .bind(bill_status)
            .execute(&mut *tx)
            .await?;

            let stat_date: NaiveDate = local_stat_date(ts, tz_offset_secs);
            let is_ok = i64::from(error_layer.is_none());
            let is_tr = i64::from(error_layer == Some("transport"));
            let is_rpc = i64::from(error_layer == Some("jsonrpc"));
            let is_tool_err = i64::from(tool_is_error);

            sqlx::query(
                "INSERT INTO daily_mcp_stats \
                 (stat_date, mcp_endpoint_id, mcp_server_id, tool_name, call_count, success_count, \
                  transport_error_count, rpc_error_count, tool_error_count, request_bytes, response_bytes, \
                  sum_duration_ms, sum_session_init_ms, updated_at) \
                 VALUES ($1,$2,$3,$4,1,$5,$6,$7,$8,$9,$10,$11,$12,NOW()) \
                 ON CONFLICT (stat_date, mcp_endpoint_id, mcp_server_id, tool_name) DO UPDATE SET \
                 call_count = daily_mcp_stats.call_count + 1, \
                 success_count = daily_mcp_stats.success_count + EXCLUDED.success_count, \
                 transport_error_count = daily_mcp_stats.transport_error_count + EXCLUDED.transport_error_count, \
                 rpc_error_count = daily_mcp_stats.rpc_error_count + EXCLUDED.rpc_error_count, \
                 tool_error_count = daily_mcp_stats.tool_error_count + EXCLUDED.tool_error_count, \
                 request_bytes = daily_mcp_stats.request_bytes + EXCLUDED.request_bytes, \
                 response_bytes = daily_mcp_stats.response_bytes + EXCLUDED.response_bytes, \
                 sum_duration_ms = daily_mcp_stats.sum_duration_ms + EXCLUDED.sum_duration_ms, \
                 sum_session_init_ms = daily_mcp_stats.sum_session_init_ms + EXCLUDED.sum_session_init_ms, \
                 updated_at = NOW()",
            )
            .bind(stat_date)
            .bind(ep_id)
            .bind(srv_id)
            .bind(up_tool)
            .bind(is_ok)
            .bind(is_tr)
            .bind(is_rpc)
            .bind(is_tool_err)
            .bind(req_bytes)
            .bind(resp_bytes)
            .bind(dur_ms)
            .bind(init_ms)
            .execute(&mut *tx)
            .await?;

            if let Some(amt) = bill_amt {
                sqlx::query(
                    "INSERT INTO daily_mcp_cost_stats (stat_date, mcp_endpoint_id, currency, total_amount, priced_count, unpriced_count, updated_at) \
                     VALUES ($1, $2, 'CNY', $3, 1, 0, NOW()) \
                     ON CONFLICT (stat_date, mcp_endpoint_id, currency) DO UPDATE SET \
                     total_amount = daily_mcp_cost_stats.total_amount + EXCLUDED.total_amount, \
                     priced_count = daily_mcp_cost_stats.priced_count + 1, updated_at = NOW()",
                )
                .bind(stat_date)
                .bind(ep_id.as_str())
                .bind(amt)
                .execute(&mut *tx)
                .await?;
            }

            // Seed matching script execution logs for both MCP & Model domains on recent 14 days
            if offset < 14 && idx % 3 == 0 {
                let is_mcp = idx % 2 == 0;
                let (hook, dom, o_type, o_id, o_name, o_slug, o_icon) = if is_mcp {
                    (
                        "onMcpIngress",
                        "mcp",
                        "mcpEndpoint",
                        ep_id.as_str(),
                        "MCP Endpoint",
                        "coding-agent",
                        "webhook",
                    )
                } else {
                    (
                        "onIngress",
                        "model",
                        "project",
                        "prj_demo0001",
                        "VS Code Coding",
                        "coding",
                        "githubcopilot",
                    )
                };
                sqlx::query(
                    "INSERT INTO script_execution_logs \
                     (invocation_id, started_at, completed_at, status, duration_ms, script_id, script_name, script_slug, \
                      owner_type, owner_id, owner_name, owner_slug, owner_icon, hook, domain, request_uid) \
                     VALUES ($1, $2, $2 + interval '2 milliseconds', 'completed', 2.1, 'scr_demo0001', 'Demo Policy', 'demo-policy', \
                      $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT DO NOTHING",
                )
                .bind(Uuid::new_v4())
                .bind(ts)
                .bind(o_type)
                .bind(o_id)
                .bind(o_name)
                .bind(o_slug)
                .bind(o_icon)
                .bind(hook)
                .bind(dom)
                .bind(uid)
                .execute(&mut *tx)
                .await?;
            }

            inserted += 1;
        }
    }

    tx.commit().await?;
    Ok(inserted)
}

/// Seeds 3 external MCP servers (Streamable HTTP, SSE, Stdio) + 4 MCP endpoints.
#[allow(clippy::type_complexity, clippy::too_many_lines)]
async fn seed_mcp_catalog(
    pool: &PgPool,
    secrets: &CatalogSecrets,
) -> Result<(
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
)> {
    let srv_gh = generate_random(EntityKind::McpServer)?;
    let srv_brave = generate_random(EntityKind::McpServer)?;
    let srv_pg = generate_random(EntityKind::McpServer)?;

    let servers = [
        (
            &srv_gh,
            1i64,
            "github-mcp",
            "GitHub MCP",
            "github",
            "streamable_http",
            json!({ "url": "https://api.githubcopilot.com/mcp/", "protocolMode": "auto", "protocolVersion": "2025-11-25", "timeoutMs": 15000 }),
            json!([
                {"name":"search_code","description":"Search repositories and code","readOnlyHint":true},
                {"name":"create_issue","description":"Create a GitHub issue","readOnlyHint":false},
                {"name":"get_pull_request","description":"Inspect pull request diff","readOnlyHint":true}
            ]),
        ),
        (
            &srv_brave,
            2i64,
            "brave-search-mcp",
            "Brave Search MCP",
            "search",
            "sse",
            json!({ "sseUrl": "https://mcp.brave.example.com/sse", "connectTimeoutMs": 5000, "requestTimeoutMs": 20000 }),
            json!([
                {"name":"web_search","description":"Real-time web search","readOnlyHint":true},
                {"name":"news_search","description":"Search recent news articles","readOnlyHint":true}
            ]),
        ),
        (
            &srv_pg,
            3i64,
            "postgres-mcp",
            "PostgreSQL Local MCP",
            "database",
            "stdio",
            json!({ "command": "npx", "args": ["-y", "@modelcontextprotocol/server-postgres"], "poolMode": "shared", "maxInstances": 4, "idleTtlSecs": 300 }),
            json!([
                {"name":"query_readonly","description":"Execute read-only SQL query","readOnlyHint":true},
                {"name":"list_tables","description":"List PostgreSQL schema tables","readOnlyHint":true}
            ]),
        ),
    ];

    for (id, pos, slug, name, icon, transport, cfg, tools) in servers {
        let creds =
            secrets.seal_provider(id, r#"{"authType":"bearer","token":"demo-mcp-secret"}"#)?;
        sqlx::query(
            "INSERT INTO catalog_mcp_servers \
             (id, slug, position, name, icon, enabled, is_system, transport_type, transport_config, encrypted_credentials, health_enabled, health_mode) \
             VALUES ($1,$2,$3,$4,$5,TRUE,FALSE,$6,$7,$8,TRUE,'ping')",
        )
        .bind(id)
        .bind(slug)
        .bind(pos)
        .bind(name)
        .bind(icon)
        .bind(transport)
        .bind(&cfg)
        .bind(creds)
        .execute(pool)
        .await?;

        sqlx::query(
            "INSERT INTO mcp_server_capabilities (mcp_server_id, protocol_version, tools_json, schema_hash, synced_at) \
             VALUES ($1, '2025-11-25', $2, 'demo_v1', NOW()) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(&tools)
        .execute(pool)
        .await?;
    }

    let ep_admin: String = if let Some(existing_sys) = sqlx::query_scalar::<_, String>(
        "SELECT id FROM catalog_mcp_endpoints WHERE is_system AND NOT is_deleted LIMIT 1",
    )
    .fetch_optional(pool)
    .await?
    {
        existing_sys
    } else {
        let id = "mep_00000000".to_string();
        sqlx::query(
            "INSERT INTO catalog_mcp_endpoints (id, slug, position, name, icon, enabled, is_system, api_key, allow_query_token) \
             VALUES ($1,'linguist-admin',0,'Linguist 管理端 MCP','system',TRUE,TRUE,'lin-mcp-DemoAdminKey0001_LinguistAdminSeed01',TRUE)",
        )
        .bind(&id)
        .execute(pool)
        .await?;
        id
    };
    let ep_coding = generate_random(EntityKind::McpEndpoint)?;
    let ep_sre = generate_random(EntityKind::McpEndpoint)?;
    let ep_ro = generate_random(EntityKind::McpEndpoint)?;

    let endpoints = [
        (
            &ep_coding,
            1i64,
            "coding-agent",
            "Coding Agent 工具集",
            "githubcopilot",
            "lin-mcp-DemoCodingKey0002_LinguistCodingSeed",
            false,
        ),
        (
            &ep_sre,
            2i64,
            "sre-hub",
            "SRE 聚合运维中心",
            "shield-check",
            "lin-mcp-DemoSreHubKey0003_LinguistSreHubSeed",
            false,
        ),
        (
            &ep_ro,
            3i64,
            "readonly-ops",
            "只读审计观测入口",
            "eye",
            "lin-mcp-DemoReadonly0004_LinguistReadonly04",
            false,
        ),
    ];

    for (id, pos, slug, name, icon, key, allow_q) in endpoints {
        sqlx::query(
            "INSERT INTO catalog_mcp_endpoints (id, slug, position, name, icon, enabled, api_key, allow_query_token) \
             VALUES ($1,$2,$3,$4,$5,TRUE,$6,$7)",
        )
        .bind(id)
        .bind(slug)
        .bind(pos)
        .bind(name)
        .bind(icon)
        .bind(key)
        .bind(allow_q)
        .execute(pool)
        .await?;
    }

    let routes = [
        (
            "readonly-ops-route",
            0i64,
            "只读管理审计路由",
            "eye",
            vec!["readonly", "admin"],
            vec!["onMcpListTools"],
            json!([
                { "endpoints": ["readonly-ops"], "server": "linguist-admin", "fallbacks": [], "enabled": true, "namespacePrefix": "", "allowTools": null, "denyTools": [], "readOnlyOnly": true }
            ]),
            r#"export const tags = ["readonly", "admin"];

export const bindings: McpRouteBindingSpec[] = [
  { endpoint: "readonly-ops", server: "linguist-admin", readOnly: true },
];

export async function onMcpListTools(ctx: McpListToolsContext): Promise<McpListToolsDecision> {
  if (ctx.request.endpoint.slug === "readonly-ops") {
    return {
      kind: "replaceTools",
      tools: ctx.tools.filter((t) => Boolean(t.readOnlyHint ?? t.annotations?.readOnlyHint)),
    };
  }
  return { kind: "continue" };
}
"#,
        ),
        (
            "coding-agent-route",
            1i64,
            "Coding Agent 聚合路由",
            "github",
            vec!["coding", "multi-server"],
            vec!["onMcpRoute"],
            json!([
                { "endpoints": ["coding-agent"], "server": "github-mcp", "fallbacks": [], "enabled": true, "namespacePrefix": "gh__", "allowTools": null, "denyTools": ["delete_*"], "readOnlyOnly": false }
            ]),
            r#"export const tags = ["coding", "multi-server"];

export const bindings: McpRouteBindingSpec[] = [
  {
    endpoint: "coding-agent",
    server: "github-mcp",
    prefix: "gh__",
    denyTools: ["delete_*"],
  },
];

export async function onMcpRoute(ctx: McpRouteContext): Promise<McpRouteDecision> {
  if (ctx.request.endpoint.slug !== "coding-agent") {
    return { kind: "skip" };
  }
  return { kind: "continue" };
}
"#,
        ),
        (
            "sre-hub-route",
            2i64,
            "SRE 聚合运维路由",
            "shield-check",
            vec!["sre", "ops"],
            vec![],
            json!([
                { "endpoints": ["sre-hub"], "server": "postgres-stdio", "fallbacks": [], "enabled": true, "namespacePrefix": "pg__", "allowTools": null, "denyTools": [], "readOnlyOnly": true },
                { "endpoints": ["sre-hub"], "server": "brave-search", "fallbacks": [], "enabled": true, "namespacePrefix": "brave__", "allowTools": null, "denyTools": [], "readOnlyOnly": true },
                { "endpoints": ["sre-hub"], "server": "linguist-admin", "fallbacks": [], "enabled": true, "namespacePrefix": "admin__", "allowTools": null, "denyTools": [], "readOnlyOnly": false }
            ]),
            r#"export const tags = ["sre", "ops"];

export const bindings: McpRouteBindingSpec[] = [
  { endpoint: "sre-hub", server: "postgres-stdio", prefix: "pg__", readOnly: true },
  { endpoint: "sre-hub", server: "brave-search", prefix: "brave__", readOnly: true },
  { endpoint: "sre-hub", server: "linguist-admin", prefix: "admin__" },
];
"#,
        ),
    ];

    for (slug, pos, name, icon, tags, hooks, derived_bindings, code) in routes {
        let rid = generate_random(EntityKind::McpRoute)?;
        let sid = generate_random(EntityKind::Script)?;
        sqlx::query(
            "INSERT INTO catalog_mcp_routes \
             (id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, derived_bindings) \
             VALUES ($1,$2,$3,$4,$5,TRUE,$6,'{}'::jsonb,$7,$8)",
        )
        .bind(&rid)
        .bind(slug)
        .bind(pos)
        .bind(name)
        .bind(icon)
        .bind(&tags)
        .bind(&hooks)
        .bind(&derived_bindings)
        .execute(pool)
        .await?;

        sqlx::query(
            "INSERT INTO catalog_scripts \
             (id, owner_type, mcp_route_id, slug, position, name, enabled, code, derived_tags, derived_meta, derived_hooks) \
             VALUES ($1,'mcp_route',$2,'mcp-route.ts',0,$3,TRUE,$4,$5,'{}'::jsonb,$6)",
        )
        .bind(&sid)
        .bind(&rid)
        .bind(name)
        .bind(code)
        .bind(&tags)
        .bind(&hooks)
        .execute(pool)
        .await?;
    }

    sqlx::query(
        "UPDATE catalog_state SET revision = revision + 1, updated_at = NOW() WHERE singleton",
    )
    .execute(pool)
    .await?;

    Ok((
        "msv_00000000".to_string(),
        srv_gh,
        srv_brave,
        srv_pg,
        ep_admin,
        ep_coding,
        ep_sre,
        ep_ro,
    ))
}

/// Deterministic Xorshift64 helper.
fn next_rand(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

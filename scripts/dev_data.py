#!/usr/bin/env python3
"""Local development telemetry toolkit for Linguist (Model + MCP Gateway).

Subcommands:
  sync-prod     Pull Model catalog & last N days of production telemetry from ARTS-JP-HND-01 PostgreSQL.
  seed-mcp      Seed massive multi-site / multi-format MCP catalog & historical telemetry.
  all           Run both `sync-prod` and `seed-mcp`.
  live-runtime  Continuously drive live HTTP/MCP traffic and stream realistic telemetry ticks into PG.

Zero third-party dependencies required: uses Python 3.12 stdlib, system `ssh`, and `psql`.
"""

from __future__ import annotations

import argparse
import base64
import csv
import datetime as dt
import gzip
import hashlib
import http.client
import io
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable

ROOT = Path(__file__).resolve().parent.parent
SHANGHAI_TZ = dt.timezone(dt.timedelta(hours=8))

REMOTE_HOST_DEFAULT = "ARTS-JP-HND-01"
REMOTE_PG_CONTAINER = "1Panel-postgresql-1VUu"
REMOTE_PG_USER = "user_QHbJX7"
REMOTE_PG_DB = "linguist"

SERVER_PROTOCOLS = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"]

# Multi-site MCP servers (preserving existing 4 IDs + 6 additional multi-region upstreams)
MCP_SERVERS = [
    {
        "id": "msv_00000000",
        "slug": "linguist-admin",
        "name": "Linguist 管理端 MCP",
        "icon": "system",
        "transport_type": "builtin",
        "is_system": True,
        "transport_config": {"mode": "in_process", "namespace": "linguist"},
        "protocol_version": "2025-11-25",
        "tools": ["search", "execute", "catalog_overview", "metrics_query"],
        "sync_error": None,
        "weight": 15,
        "base_ms": 18,
    },
    {
        "id": "msv_d16aa78d",
        "slug": "github-mcp",
        "name": "GitHub MCP (US-East)",
        "icon": "github",
        "transport_type": "streamable_http",
        "is_system": False,
        "transport_config": {"url": "https://api.githubcopilot.com/mcp/", "timeout_ms": 15000},
        "protocol_version": "2025-11-25",
        "tools": ["gh__create_issue", "gh__search_code", "gh__get_pull_request", "gh__list_commits"],
        "sync_error": None,
        "weight": 22,
        "base_ms": 185,
    },
    {
        "id": "msv_b5f23e9f",
        "slug": "brave-search-mcp",
        "name": "Tavily & Search MCP (SG)",
        "icon": "tavily-color",
        "transport_type": "sse",
        "is_system": False,
        "transport_config": {"url": "https://mcp.tavily.sg/sse", "timeout_ms": 12000},
        "protocol_version": "2025-06-18",
        "tools": ["web_search", "news_search", "extract_page"],
        "sync_error": None,
        "weight": 14,
        "base_ms": 290,
    },
    {
        "id": "msv_66794f1c",
        "slug": "postgres-mcp",
        "name": "PostgreSQL Local MCP",
        "icon": "googlecloud-color",
        "transport_type": "stdio",
        "is_system": False,
        "transport_config": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-postgres"]},
        "protocol_version": "2025-03-26",
        "tools": ["pg__query_readonly", "pg__describe_schema", "pg__explain_plan"],
        "sync_error": None,
        "weight": 13,
        "base_ms": 58,
    },
    {
        "id": "msv_a1000001",
        "slug": "cloudflare-workers-mcp",
        "name": "Cloudflare Edge MCP (JP-HND)",
        "icon": "cloudflare-color",
        "transport_type": "streamable_http",
        "is_system": False,
        "transport_config": {"url": "https://mcp.hnd.cloudflare.dev/mcp", "timeout_ms": 10000},
        "protocol_version": "2025-11-25",
        "tools": ["cf__kv_get", "cf__d1_query", "cf__deploy_worker", "cf__tail_logs"],
        "sync_error": None,
        "weight": 12,
        "base_ms": 96,
    },
    {
        "id": "msv_a1000002",
        "slug": "exa-research-mcp",
        "name": "Exa Neural Search MCP (US-DLS)",
        "icon": "exa-color",
        "transport_type": "streamable_http",
        "is_system": False,
        "transport_config": {"url": "https://mcp.exa.ai/v2/mcp", "timeout_ms": 15000},
        "protocol_version": "2025-11-25",
        "tools": ["exa__semantic_search", "exa__find_similar", "exa__crawl_contents"],
        "sync_error": None,
        "weight": 10,
        "base_ms": 245,
    },
    {
        "id": "msv_a1000003",
        "slug": "notion-workspace-mcp",
        "name": "Notion Knowledge MCP (EU-FRA)",
        "icon": "notion",
        "transport_type": "sse",
        "is_system": False,
        "transport_config": {"url": "https://mcp.fra.notion.so/sse", "timeout_ms": 14000},
        "protocol_version": "2025-06-18",
        "tools": ["notion__search_docs", "notion__append_block", "notion__query_database"],
        "sync_error": None,
        "weight": 8,
        "base_ms": 210,
    },
    {
        "id": "msv_a1000004",
        "slug": "figma-design-mcp",
        "name": "Figma Design Tokens MCP",
        "icon": "figma-color",
        "transport_type": "sse",
        "is_system": False,
        "transport_config": {"url": "https://mcp.figma.com/sse", "timeout_ms": 12000},
        "protocol_version": "2025-03-26",
        "tools": ["figma__get_node", "figma__export_tokens", "figma__render_preview"],
        "sync_error": None,
        "weight": 5,
        "base_ms": 340,
    },
    {
        "id": "msv_a1000005",
        "slug": "vercel-deploy-mcp",
        "name": "Vercel Edge Deploy MCP",
        "icon": "vercel",
        "transport_type": "streamable_http",
        "is_system": False,
        "transport_config": {"url": "https://mcp.vercel.com/mcp", "timeout_ms": 18000},
        "protocol_version": "2025-11-25",
        "tools": ["vercel__list_deployments", "vercel__inspect_build", "vercel__promote_release"],
        "sync_error": None,
        "weight": 6,
        "base_ms": 160,
    },
    {
        "id": "msv_a1000006",
        "slug": "aws-cloudwatch-mcp",
        "name": "AWS CloudWatch Stdio MCP",
        "icon": "aws-color",
        "transport_type": "stdio",
        "is_system": False,
        "transport_config": {"command": "uvx", "args": ["awslabs.cloudwatch-mcp-server@latest"]},
        "protocol_version": "2024-11-05",
        "tools": ["cw__query_logs", "cw__list_alarms"],
        "sync_error": "stdio subprocess health probe timeout after 5000ms",
        "weight": 4,
        "base_ms": 420,
    },
]

MCP_ENDPOINTS = [
    {
        "id": "mep_00000000",
        "slug": "linguist-admin",
        "name": "Linguist 管理端 MCP",
        "icon": "system",
        "is_system": True,
        "api_key": "lin-mcp-DemoAdminKey0001_LinguistAdminSeed01",
        "currency": "CNY",
        "servers": [],
    },
    {
        "id": "mep_21efbf1f",
        "slug": "coding-agent",
        "name": "Coding Agent 工具集",
        "icon": "githubcopilot",
        "api_key": "lin-mcp-DemoCodingKey0002_LinguistCodingSeed",
        "currency": "CNY",
        "servers": [
            ("msv_d16aa78d", "msv_a1000005", "gh", False),
            ("msv_a1000001", None, "cf", False),
            ("msv_66794f1c", None, "pg", True),
        ],
    },
    {
        "id": "mep_c684e6b5",
        "slug": "sre-hub",
        "name": "SRE 聚合运维中心",
        "icon": "cloudflare-color",
        "api_key": "lin-mcp-DemoSreHubKey0003_LinguistSreHubSeed",
        "currency": "CNY",
        "servers": [
            ("msv_66794f1c", None, "pg", True),
            ("msv_b5f23e9f", "msv_a1000002", "search", False),
            ("msv_a1000006", "msv_a1000001", "cw", True),
            ("msv_00000000", None, "admin", False),
        ],
    },
    {
        "id": "mep_6d35b4f5",
        "slug": "readonly-ops",
        "name": "只读审计观测入口",
        "icon": "dify-color",
        "api_key": "lin-mcp-DemoReadonly0004_LinguistReadonly04",
        "currency": "CNY",
        "servers": [
            ("msv_00000000", None, "obs", True),
            ("msv_66794f1c", None, "pg", True),
        ],
    },
    {
        "id": "mep_b1000001",
        "slug": "claude-code-jp",
        "name": "Claude Code · Tokyo",
        "icon": "claudecode-color",
        "api_key": "lin-mcp-DemoClaudeJp0005_LinguistClaudeJp05",
        "currency": "USD",
        "servers": [
            ("msv_d16aa78d", None, "gh", False),
            ("msv_a1000002", "msv_b5f23e9f", "exa", True),
            ("msv_a1000001", None, "cf", False),
        ],
    },
    {
        "id": "mep_b1000002",
        "slug": "cursor-ide-us",
        "name": "Cursor IDE · Dallas",
        "icon": "cursor",
        "api_key": "lin-mcp-DemoCursorUs0006_LinguistCursorUs06",
        "currency": "USD",
        "servers": [
            ("msv_d16aa78d", None, "gh", False),
            ("msv_a1000005", "msv_a1000001", "vercel", False),
            ("msv_a1000003", None, "notion", True),
        ],
    },
    {
        "id": "mep_b1000003",
        "slug": "n8n-workflow-eu",
        "name": "n8n Workflow · Frankfurt",
        "icon": "n8n-color",
        "api_key": "lin-mcp-DemoN8nEuKey0007_LinguistN8nEu0007",
        "currency": "USD",
        "servers": [
            ("msv_a1000003", None, "notion", False),
            ("msv_b5f23e9f", None, "search", True),
        ],
    },
    {
        "id": "mep_b1000004",
        "slug": "design-studio",
        "name": "Design-to-Code · Studio",
        "icon": "figma-color",
        "api_key": "lin-mcp-DemoDesign0008_LinguistDesign0008",
        "currency": "CNY",
        "servers": [
            ("msv_a1000004", None, "figma", False),
            ("msv_a1000005", None, "vercel", False),
        ],
    },
]

MCP_TOOL_OVERRIDES = [
    ("mtl_a0000001", "msv_d16aa78d", "gh__create_issue", "Create GitHub Issue", "github", "创建仓库 Issue 并支持自动化标签分配"),
    ("mtl_a0000002", "msv_66794f1c", "pg__query_readonly", "PostgreSQL Readonly SQL", "googlecloud-color", "强制只读事务执行的审计 SQL 查询工具"),
    ("mtl_a0000003", "msv_a1000001", "cf__deploy_worker", "Cloudflare Worker Publish", "cloudflare-color", "边缘节点灰度发布 Worker 入口"),
]

MCP_SCRIPTS = [
    (
        "scr_e1000001",
        "mcp_endpoint",
        "mcp_endpoint_id",
        "mep_21efbf1f",
        "coding-agent-guard.ts",
        "Coding Agent 入口安全护栏",
        ["onMcpIngress", "onMcpResponse"],
        ["guard", "audit", "coding"],
        "export const tags = ['guard', 'audit', 'coding'];\n\nexport async function onMcpIngress(_ctx: McpIngressContext): Promise<McpIngressDecision> {\n  return { kind: 'continue' };\n}\n\nexport function onMcpResponse(_ctx: McpResponseContext): McpResponseDecision {\n  return { kind: 'continue' };\n}",
    ),
    (
        "scr_e1000002",
        "mcp_server",
        "mcp_server_id",
        "msv_d16aa78d",
        "github-mcp-billing.ts",
        "GitHub MCP 按次计费策略",
        ["onMcpBilling"],
        ["billing", "github", "us-east"],
        "export const tags = ['billing', 'github', 'us-east'];\n\nexport async function onMcpBilling(_ctx: McpBillingContext): Promise<McpBillingResult> {\n  return { status: 'priced', currency: 'USD', amount: 0.002 };\n}",
    ),
    (
        "scr_e1000003",
        "mcp_server",
        "mcp_server_id",
        "msv_b5f23e9f",
        "search-key-pool.ts",
        "Tavily 搜索密钥池轮转与响应校验",
        ["onMcpPrepareAttempt", "onMcpResponse"],
        ["key-pool", "rate-limit", "search"],
        "export const tags = ['key-pool', 'rate-limit', 'search'];\n\nexport async function onMcpPrepareAttempt(_ctx: McpPrepareAttemptContext): Promise<McpPrepareAttemptDecision> {\n  return { kind: 'continue' };\n}\n\nexport function onMcpResponse(_ctx: McpResponseContext): McpResponseDecision {\n  return { kind: 'continue' };\n}",
    ),
    (
        "scr_e1000004",
        "mcp_tool",
        "mcp_tool_id",
        "mtl_a0000002",
        "pg-sql-sanitizer.ts",
        "PostgreSQL SQL 只读守卫",
        ["onMcpPrepareAttempt"],
        ["readonly", "sql-guard"],
        "export const tags = ['readonly', 'sql-guard'];\n\nexport async function onMcpPrepareAttempt(_ctx: McpPrepareAttemptContext): Promise<McpPrepareAttemptDecision> {\n  return { kind: 'continue' };\n}",
    ),
]


def find_psql() -> str:
    """Resolve `psql` executable path across PATH and Windows default PostgreSQL 16-18 installs."""
    on_path = shutil.which("psql")
    if on_path:
        return on_path
    for ver in ("18", "17", "16", "15"):
        candidate = Path(rf"C:\Program Files\PostgreSQL\{ver}\bin\psql.exe")
        if candidate.exists():
            return str(candidate)
    raise FileNotFoundError("Could not locate `psql` executable. Install PostgreSQL client or add to PATH.")


def read_local_db_url(cli_url: str | None) -> str:
    """Load local PostgreSQL connection URL from CLI override or `config.toml`."""
    if cli_url:
        return cli_url
    cfg_path = ROOT / "config.toml"
    with cfg_path.open("rb") as f:
        cfg = tomllib.load(f)
    url = cfg.get("database", {}).get("url")
    if not url:
        raise RuntimeError("Missing [database].url in config.toml")
    return str(url)


def run_local_psql(psql_bin: str, db_url: str, sql: str, stdin_data: bytes | None = None, capture: bool = False) -> str:
    """Execute SQL or COPY command against local PostgreSQL."""
    cmd = [psql_bin, db_url, "-v", "ON_ERROR_STOP=1", "-q"]
    if capture:
        cmd.extend(["-At"])
    cmd.extend(["-c", sql] if stdin_data is None else ["-c", sql])
    env = os.environ.copy()
    env.setdefault("PGCLIENTENCODING", "UTF8")
    res = subprocess.run(
        cmd,
        input=stdin_data,
        capture_output=True,
        check=False,
        env=env,
    )
    if res.returncode != 0:
        err = res.stderr.decode("utf-8", errors="replace")
        out = res.stdout.decode("utf-8", errors="replace")
        raise RuntimeError(f"local psql failed (exit {res.returncode}):\n{err}\n{out}")
    return res.stdout.decode("utf-8", errors="replace")


def run_local_psql_file(psql_bin: str, db_url: str, sql_text: str) -> str:
    """Execute a multi-statement SQL script against local PostgreSQL via temp file."""
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".sql", delete=False) as tf:
        tf.write(sql_text)
        tmp_path = tf.name
    try:
        env = os.environ.copy()
        env.setdefault("PGCLIENTENCODING", "UTF8")
        res = subprocess.run(
            [psql_bin, db_url, "-v", "ON_ERROR_STOP=1", "-q", "-f", tmp_path],
            capture_output=True,
            check=False,
            env=env,
        )
        if res.returncode != 0:
            err = res.stderr.decode("utf-8", errors="replace")
            out = res.stdout.decode("utf-8", errors="replace")
            raise RuntimeError(f"local psql -f failed (exit {res.returncode}):\n{err}\n{out}")
        return res.stdout.decode("utf-8", errors="replace")
    finally:
        Path(tmp_path).unlink(missing_ok=True)


def run_remote_sql(host: str, sql: str, compress: bool = True) -> bytes:
    """Run SQL on remote PostgreSQL via base64-encoded pipe over `ssh` (gzip-compressed when large)."""
    b64 = base64.b64encode(sql.encode("utf-8")).decode("ascii")
    pipe_tail = " | gzip -1" if compress else ""
    remote_cmd = (
        f"echo {b64} | base64 -d | "
        f"docker exec -i {REMOTE_PG_CONTAINER} psql -U {REMOTE_PG_USER} -d {REMOTE_PG_DB} -v ON_ERROR_STOP=1"
        f"{pipe_tail}"
    )
    res = subprocess.run(["ssh", host, remote_cmd], capture_output=True, check=False)
    if res.returncode != 0:
        err = res.stderr.decode("utf-8", errors="replace")
        raise RuntimeError(f"remote psql over ssh ({host}) failed:\n{err}")
    return gzip.decompress(res.stdout) if compress and res.stdout else res.stdout


def csv_row_count(csv_bytes: bytes) -> int:
    """Count data rows in a CSV buffer with a header line."""
    if not csv_bytes.strip():
        return 0
    lines = csv_bytes.splitlines()
    return max(0, len(lines) - 1)


def copy_remote_table(
    host: str,
    psql_bin: str,
    db_url: str,
    table: str,
    columns: list[str],
    select_exprs: list[str] | None = None,
    where_sql: str = "",
) -> int:
    """Stream table rows from remote PostgreSQL into local PostgreSQL via CSV COPY."""
    select_list = ", ".join(select_exprs if select_exprs else columns)
    where_clause = f" WHERE {where_sql}" if where_sql else ""
    remote_sql = f"\\copy (SELECT {select_list} FROM {table}{where_clause}) TO STDOUT WITH (FORMAT csv, HEADER true)"
    csv_bytes = run_remote_sql(host, remote_sql)
    rows = csv_row_count(csv_bytes)
    if rows == 0:
        return 0
    col_list = ", ".join(columns)
    local_sql = f"\\copy {table} ({col_list}) FROM STDIN WITH (FORMAT csv, HEADER true)"
    run_local_psql(psql_bin, db_url, local_sql, stdin_data=csv_bytes)
    return rows


def fetch_table_columns(psql_bin: str, db_url: str, tables: list[str]) -> dict[str, list[str]]:
    """Fetch local PostgreSQL column names per table."""
    quoted = ", ".join(f"'{t}'" for t in tables)
    sql = (
        "SELECT table_name || '|' || string_agg(column_name, ',' ORDER BY ordinal_position) "
        f"FROM information_schema.columns WHERE table_schema='public' AND table_name IN ({quoted}) "
        "GROUP BY table_name;"
    )
    out = run_local_psql(psql_bin, db_url, sql, capture=True)
    result: dict[str, list[str]] = {}
    for line in out.splitlines():
        if "|" in line:
            tbl, cols = line.split("|", 1)
            result[tbl.strip()] = [c.strip() for c in cols.split(",") if c.strip()]
    return result


def cmd_sync_prod(args: argparse.Namespace) -> None:
    """Import production Model catalog & last N days of telemetry from ARTS-JP-HND-01."""
    psql_bin = find_psql()
    db_url = read_local_db_url(args.db_url)
    days = max(1, int(args.days))
    host = args.host

    print(f"[sync-prod] Source: ssh:{host} ({REMOTE_PG_DB}), window: last {days} days -> local PG")

    tables_needed = [
        "catalog_providers",
        "catalog_provider_models",
        "catalog_projects",
        "catalog_project_models",
        "catalog_route_rules",
        "catalog_scripts",
        "provider_health",
        "project_outcomes",
        "request_logs",
        "request_payloads",
        "daily_model_stats",
        "daily_model_cost_stats",
        "script_execution_logs",
        "runtime_metrics_samples",
    ]
    local_cols = fetch_table_columns(psql_bin, db_url, tables_needed)

    print("[sync-prod] Clearing existing local Model catalog & Model telemetry (keeping MCP intact)...")
    clear_sql = """
    BEGIN;
    DELETE FROM request_payloads;
    DELETE FROM request_logs;
    DELETE FROM daily_model_cost_stats;
    DELETE FROM daily_model_stats;
    DELETE FROM project_outcomes;
    DELETE FROM provider_health;
    DELETE FROM script_execution_logs WHERE domain = 'model';
    DELETE FROM runtime_metrics_samples;
    UPDATE catalog_providers SET health_enabled = false, health_model_id = NULL;
    DELETE FROM catalog_scripts
     WHERE mcp_server_id IS NULL AND mcp_tool_id IS NULL AND mcp_endpoint_id IS NULL;
    DELETE FROM catalog_route_rules;
    DELETE FROM catalog_project_models;
    DELETE FROM catalog_provider_models;
    DELETE FROM catalog_projects;
    DELETE FROM catalog_providers;
    COMMIT;
    """
    run_local_psql_file(psql_bin, db_url, clear_sql)

    # 1) catalog_providers (sanitized secret & temporarily null circular health_model_id)
    prov_cols = local_cols["catalog_providers"]
    prov_exprs = []
    for c in prov_cols:
        if c == "encrypted_key":
            prov_exprs.append("NULL::bytea AS encrypted_key")
        elif c == "health_enabled":
            prov_exprs.append("false AS health_enabled")
        elif c == "health_model_id":
            prov_exprs.append("NULL::text AS health_model_id")
        else:
            prov_exprs.append(c)
    n_prov = copy_remote_table(host, psql_bin, db_url, "catalog_providers", prov_cols, prov_exprs)

    n_pmodels = copy_remote_table(
        host, psql_bin, db_url, "catalog_provider_models", local_cols["catalog_provider_models"]
    )

    # Restore health_enabled / health_model_id from remote
    health_cfg_csv = run_remote_sql(
        host,
        "\\copy (SELECT id, health_enabled, health_model_id FROM catalog_providers WHERE health_model_id IS NOT NULL) TO STDOUT WITH (FORMAT csv, HEADER true)",
    )
    if csv_row_count(health_cfg_csv) > 0:
        reader = csv.DictReader(io.StringIO(health_cfg_csv.decode("utf-8")))
        updates = []
        for row in reader:
            pid = row["id"].replace("'", "''")
            hmid = row["health_model_id"].replace("'", "''")
            he = "true" if row["health_enabled"].lower() in ("t", "true", "1") else "false"
            updates.append(
                f"UPDATE catalog_providers SET health_enabled={he}, health_model_id='{hmid}' WHERE id='{pid}';"
            )
        if updates:
            run_local_psql_file(psql_bin, db_url, "BEGIN;\n" + "\n".join(updates) + "\nCOMMIT;\n")

    # 2) catalog_projects (sanitized api_key for active projects)
    proj_cols = local_cols["catalog_projects"]
    proj_exprs = []
    for c in proj_cols:
        if c == "api_key":
            proj_exprs.append(
                "CASE WHEN is_deleted THEN NULL ELSE 'sk-dev-' || substring(id from 5) END AS api_key"
            )
        elif c == "previous_api_key":
            proj_exprs.append("NULL::text AS previous_api_key")
        elif c == "previous_api_key_expires_at":
            proj_exprs.append("NULL::timestamptz AS previous_api_key_expires_at")
        else:
            proj_exprs.append(c)
    n_proj = copy_remote_table(host, psql_bin, db_url, "catalog_projects", proj_cols, proj_exprs)

    n_cmodels = copy_remote_table(
        host, psql_bin, db_url, "catalog_project_models", local_cols["catalog_project_models"]
    )
    n_routes = copy_remote_table(
        host, psql_bin, db_url, "catalog_route_rules", local_cols["catalog_route_rules"]
    )
    n_scripts = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "catalog_scripts",
        local_cols["catalog_scripts"],
        where_sql="mcp_server_id IS NULL AND mcp_tool_id IS NULL AND mcp_endpoint_id IS NULL",
    )

    run_local_psql(psql_bin, db_url, "DELETE FROM provider_health;")
    n_ph = copy_remote_table(host, psql_bin, db_url, "provider_health", local_cols["provider_health"])
    n_po = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "project_outcomes",
        local_cols["project_outcomes"],
        where_sql=f"created_at >= now() - interval '{days} days'",
    )

    # 3) Last N days telemetry (freeze upper timestamp so request_logs and request_payloads match 100%)
    upper_ts = run_remote_sql(host, "\\copy (SELECT now()) TO STDOUT").decode("utf-8").strip()
    win_cond = f"created_at >= ('{upper_ts}'::timestamptz - interval '{days} days') AND created_at <= '{upper_ts}'::timestamptz"
    n_logs = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "request_logs",
        local_cols["request_logs"],
        where_sql=win_cond,
    )
    pay_cols = local_cols["request_payloads"]
    if args.full_payloads:
        pay_exprs = pay_cols
    else:
        pay_exprs = [
            "NULL::jsonb AS request_headers"
            if c == "request_headers"
            else "NULL::jsonb AS request_body"
            if c == "request_body"
            else "NULL::jsonb AS response_body"
            if c == "response_body"
            else c
            for c in pay_cols
        ]
    n_pay = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "request_payloads",
        pay_cols,
        pay_exprs,
        where_sql=f"request_log_id IN (SELECT id FROM request_logs WHERE {win_cond})",
    )
    n_dm = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "daily_model_stats",
        local_cols["daily_model_stats"],
        where_sql=f"stat_date >= (now() AT TIME ZONE 'Asia/Shanghai')::date - {days}",
    )
    n_dmc = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "daily_model_cost_stats",
        local_cols["daily_model_cost_stats"],
        where_sql=f"stat_date >= (now() AT TIME ZONE 'Asia/Shanghai')::date - {days}",
    )
    n_sl = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "script_execution_logs",
        local_cols["script_execution_logs"],
        where_sql=f"domain = 'model' AND started_at >= now() - interval '{days} days'",
    )
    rt_cols = [c for c in local_cols["runtime_metrics_samples"] if c != "id"]
    run_local_psql(psql_bin, db_url, "DELETE FROM runtime_metrics_samples;")
    n_rt = copy_remote_table(
        host,
        psql_bin,
        db_url,
        "runtime_metrics_samples",
        rt_cols,
        where_sql=f"sampled_at >= now() - interval '{days} days'",
    )

    # Backfill daily_model_stats / daily_model_cost_stats if remote rollups were empty or partial,
    # and advance sequences + catalog revision.
    post_sql = """
    BEGIN;
    INSERT INTO daily_model_cost_stats (stat_date, project_id, currency, total_amount, priced_count, unpriced_count, updated_at)
    SELECT (created_at AT TIME ZONE 'Asia/Shanghai')::date AS stat_date,
           project_id,
           COALESCE(billing_currency, 'CNY') AS currency,
           COALESCE(SUM(billing_amount) FILTER (WHERE billing_status = 'priced'), 0) AS total_amount,
           COUNT(*) FILTER (WHERE billing_status = 'priced') AS priced_count,
           COUNT(*) FILTER (WHERE billing_status IS DISTINCT FROM 'priced') AS unpriced_count,
           now()
      FROM request_logs
     WHERE project_id IS NOT NULL
     GROUP BY 1, 2, 3
    ON CONFLICT (stat_date, project_id, currency) DO UPDATE
       SET total_amount   = GREATEST(daily_model_cost_stats.total_amount, EXCLUDED.total_amount),
           priced_count   = GREATEST(daily_model_cost_stats.priced_count, EXCLUDED.priced_count),
           unpriced_count = GREATEST(daily_model_cost_stats.unpriced_count, EXCLUDED.unpriced_count),
           updated_at     = now();

    SELECT setval('request_logs_id_seq', COALESCE((SELECT MAX(id) FROM request_logs), 1), true);
    SELECT setval('runtime_metrics_samples_id_seq', COALESCE((SELECT MAX(id) FROM runtime_metrics_samples), 1), true);
    UPDATE catalog_state SET revision = revision + 1, updated_at = now() WHERE singleton = true;
    COMMIT;
    """
    run_local_psql_file(psql_bin, db_url, post_sql)

    print(
        "[sync-prod] Imported successfully:\n"
        f"  Catalog : providers={n_prov}, provider_models={n_pmodels}, projects={n_proj}, "
        f"project_models={n_cmodels}, routes={n_routes}, scripts={n_scripts}\n"
        f"  7d Logs : request_logs={n_logs}, payloads={n_pay}, daily_model_stats={n_dm}, "
        f"daily_model_cost_stats(remote)={n_dmc} (backfilled from logs), script_logs={n_sl}, runtime_samples={n_rt}\n"
        f"  Health  : provider_health={n_ph}, project_outcomes={n_po}"
    )


def build_tools_json(server: dict) -> list[dict]:
    """Build realistic MCP `tools_json` capability manifest for a server."""
    tools = []
    for name in server["tools"]:
        tools.append(
            {
                "name": name,
                "description": f"{server['name']} tool `{name}`",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "Primary input parameter"},
                        "limit": {"type": "integer", "default": 20},
                    },
                    "required": ["query"],
                },
            }
        )
    return tools


def sql_literal(val: object) -> str:
    """Format Python value as safe PostgreSQL SQL literal for catalog upsert scripts."""
    if val is None:
        return "NULL"
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, (int, float)):
        return repr(val)
    if isinstance(val, (dict, list)):
        s = json.dumps(val, ensure_ascii=False).replace("'", "''")
        return f"'{s}'::jsonb"
    s = str(val).replace("'", "''")
    return f"'{s}'"


def cmd_seed_mcp(args: argparse.Namespace) -> None:
    """Seed multi-site MCP topology & massive synthetic MCP telemetry."""
    psql_bin = find_psql()
    db_url = read_local_db_url(args.db_url)
    days = max(1, int(args.days))
    total_calls = max(500, int(args.calls))
    rng = random.Random(20261214)

    print(f"[seed-mcp] Seeding 10 MCP servers, 8 endpoints, capabilities, and ~{total_calls} calls across {days} days...")

    # 1) Upsert rich multi-site MCP catalog
    stmts: list[str] = ["BEGIN;"]
    # Clear old generated MCP telemetry before seeding clean multi-site dataset
    stmts.extend(
        [
            "DELETE FROM mcp_request_payloads;",
            "DELETE FROM mcp_request_logs;",
            "DELETE FROM daily_mcp_cost_stats;",
            "DELETE FROM daily_mcp_stats;",
            "DELETE FROM mcp_endpoint_outcomes;",
            "DELETE FROM mcp_server_health;",
            "DELETE FROM script_execution_logs WHERE domain = 'mcp';",
        ]
    )

    # Clear existing non-system routes/bindings & tool overrides & MCP scripts so positions stay conflict-free
    stmts.extend(
        [
            "DELETE FROM catalog_scripts WHERE mcp_server_id IS NOT NULL OR mcp_tool_id IS NOT NULL OR mcp_endpoint_id IS NOT NULL OR mcp_route_id IS NOT NULL;",
            "DELETE FROM catalog_mcp_endpoint_bindings;",
            "DELETE FROM catalog_mcp_routes;",
            "DELETE FROM catalog_mcp_tool_overrides;",
            "UPDATE catalog_mcp_servers SET position = position + 1000 WHERE NOT is_deleted;",
            "UPDATE catalog_mcp_endpoints SET position = position + 1000 WHERE NOT is_deleted;",
        ]
    )

    for pos, srv in enumerate(MCP_SERVERS):
        tools_json = build_tools_json(srv)
        schema_hash = hashlib.sha256(json.dumps(tools_json, sort_keys=True).encode()).hexdigest()[:16]
        stmts.append(
            f"""
            INSERT INTO catalog_mcp_servers (
                id, slug, position, name, icon, enabled, is_system, transport_type,
                transport_config, health_enabled, health_mode, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(srv['id'])}, {sql_literal(srv['slug'])}, {pos}, {sql_literal(srv['name'])},
                {sql_literal(srv['icon'])}, true, {sql_literal(srv['is_system'])}, {sql_literal(srv['transport_type'])},
                {sql_literal(srv['transport_config'])}, {sql_literal(not srv['is_system'])}, 'list_tools', false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = EXCLUDED.slug,
                position = EXCLUDED.position,
                name = EXCLUDED.name,
                icon = EXCLUDED.icon,
                enabled = EXCLUDED.enabled,
                transport_type = EXCLUDED.transport_type,
                transport_config = EXCLUDED.transport_config,
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )
        stmts.append(
            f"""
            INSERT INTO mcp_server_capabilities (
                mcp_server_id, protocol_version, server_info, capabilities, tools_json,
                resources_json, prompts_json, schema_hash, synced_at, last_error
            ) VALUES (
                {sql_literal(srv['id'])}, {sql_literal(srv['protocol_version'])},
                {sql_literal({'name': srv['name'], 'version': '2.4.0'})},
                {sql_literal({'tools': {'listChanged': True}, 'resources': {'subscribe': False}})},
                {sql_literal(tools_json)}, '[]'::jsonb, '[]'::jsonb,
                {sql_literal(schema_hash)}, now() - interval '{rng.randint(1, 20)} minutes',
                {sql_literal(srv['sync_error'])}
            )
            ON CONFLICT (mcp_server_id) DO UPDATE SET
                protocol_version = EXCLUDED.protocol_version,
                server_info = EXCLUDED.server_info,
                tools_json = EXCLUDED.tools_json,
                schema_hash = EXCLUDED.schema_hash,
                synced_at = EXCLUDED.synced_at,
                last_error = EXCLUDED.last_error;
            """.strip()
        )
        if not srv["is_system"]:
            health_status = "degraded" if srv["sync_error"] else "healthy"
            stmts.append(
                f"""
                INSERT INTO mcp_server_health (mcp_server_id, next_at, lease, lease_until, suspended_at, reason, snapshot)
                VALUES (
                    {sql_literal(srv['id'])}, now() + interval '5 minutes', NULL, NULL,
                    {'now() - interval \'12 minutes\'' if srv['sync_error'] else 'NULL'},
                    {sql_literal(srv['sync_error'])},
                    {sql_literal({'status': health_status, 'latency_ms': srv['base_ms'], 'checked_at': dt.datetime.now(dt.timezone.utc).isoformat()})}
                )
                ON CONFLICT (mcp_server_id) DO UPDATE SET
                    next_at = EXCLUDED.next_at,
                    suspended_at = EXCLUDED.suspended_at,
                    reason = EXCLUDED.reason,
                    snapshot = EXCLUDED.snapshot;
                """.strip()
            )

    srv_slug_by_id = {s["id"]: s["slug"] for s in MCP_SERVERS}
    for pos, ep in enumerate(MCP_ENDPOINTS):
        ep_is_system = bool(ep.get("is_system", False))
        stmts.append(
            f"""
            INSERT INTO catalog_mcp_endpoints (
                id, slug, position, name, icon, enabled, is_system, api_key, allow_query_token,
                is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(ep['id'])}, {sql_literal(ep['slug'])}, {pos}, {sql_literal(ep['name'])},
                {sql_literal(ep['icon'])}, true, {sql_literal(ep_is_system)}, {sql_literal(ep['api_key'])}, false,
                false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = EXCLUDED.slug,
                position = EXCLUDED.position,
                name = EXCLUDED.name,
                icon = EXCLUDED.icon,
                enabled = true,
                is_system = EXCLUDED.is_system,
                api_key = EXCLUDED.api_key,
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )
        if ep_is_system:
            continue
        route_bindings = []
        for srv_id, fb_id, ns, ro in ep["servers"]:
            route_bindings.append(
                {
                    "endpoints": [ep["slug"]],
                    "server": srv_slug_by_id.get(srv_id, srv_id),
                    "fallbacks": [srv_slug_by_id.get(fb_id, fb_id)] if fb_id else [],
                    "enabled": True,
                    "namespacePrefix": ns,
                    "allowTools": None,
                    "denyTools": [],
                    "readOnlyOnly": ro,
                }
            )
        mrt_hash = hashlib.md5(f"mcp-route:{ep['id']}".encode()).hexdigest()[:8]
        mrt_id = f"mrt_{mrt_hash}"
        scr_hash = hashlib.md5(f"mcp-route-script:{ep['id']}".encode()).hexdigest()[:8]
        scr_id = f"scr_{scr_hash}"
        route_tags = ["mcp-route", ep["slug"]]
        route_hooks = ["onMcpRoute"]
        route_code = (
            f'export const tags = {json.dumps(route_tags)};\n\n'
            f'export const bindings: McpRouteBindingSpec[] = {json.dumps(route_bindings, indent=2)};\n\n'
            f'export async function onMcpRoute(ctx: McpRouteContext): Promise<McpRouteDecision> {{\n'
            f'  if (ctx.request.endpoint.slug !== {json.dumps(ep["slug"])}) {{\n'
            f'    return {{ kind: "skip" }};\n'
            f'  }}\n'
            f'  return {{ kind: "continue" }};\n'
            f'}}\n'
        )
        tags_pg = "'{" + ",".join(route_tags) + "}'::text[]"
        hooks_pg = "'{" + ",".join(route_hooks) + "}'::text[]"
        stmts.append(
            f"""
            INSERT INTO catalog_mcp_routes (
                id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, derived_bindings
            ) VALUES (
                {sql_literal(mrt_id)}, {sql_literal(ep['slug'] + '-route')}, {pos},
                {sql_literal(ep['name'] + ' 路由')}, {sql_literal(ep['icon'])}, true,
                {tags_pg}, '{{}}'::jsonb, {hooks_pg}, {sql_literal(route_bindings)}
            );
            """.strip()
        )
        stmts.append(
            f"""
            INSERT INTO catalog_scripts (
                id, owner_type, mcp_route_id, slug, position, name, enabled, code, derived_tags, derived_meta, derived_hooks
            ) VALUES (
                {sql_literal(scr_id)}, 'mcp_route', {sql_literal(mrt_id)}, 'mcp-route.ts', 0,
                {sql_literal(ep['name'] + ' 路由规则')}, true, {sql_literal(route_code)}, {tags_pg}, '{{}}'::jsonb, {hooks_pg}
            );
            """.strip()
        )

    for pos, (mtl_id, srv_id, slug, name, icon, desc) in enumerate(MCP_TOOL_OVERRIDES):
        stmts.append(
            f"""
            INSERT INTO catalog_mcp_tool_overrides (
                id, mcp_server_id, slug, position, name, icon, enabled, description
            ) VALUES (
                {sql_literal(mtl_id)}, {sql_literal(srv_id)}, {sql_literal(slug)}, {pos},
                {sql_literal(name)}, {sql_literal(icon)}, true, {sql_literal(desc)}
            );
            """.strip()
        )

    for pos, (scr_id, otype, col, oid, slug, name, hooks, tags, code) in enumerate(MCP_SCRIPTS):
        hooks_pg = "'{" + ",".join(hooks) + "}'::text[]"
        tags_pg = "'{" + ",".join(tags) + "}'::text[]"
        stmts.append(
            f"""
            INSERT INTO catalog_scripts (
                id, owner_type, {col}, slug, position, name, enabled, code, derived_tags, derived_hooks
            ) VALUES (
                {sql_literal(scr_id)}, {sql_literal(otype)}, {sql_literal(oid)}, {sql_literal(slug)},
                {pos}, {sql_literal(name)}, true, {sql_literal(code)}, {tags_pg}, {hooks_pg}
            );
            """.strip()
        )
        if otype == "mcp_server":
            stmts.append(
                f"UPDATE catalog_mcp_servers SET derived_tags = {tags_pg}, derived_hooks = {hooks_pg} WHERE id = {sql_literal(oid)};"
            )
        elif otype == "mcp_endpoint":
            stmts.append(
                f"UPDATE catalog_mcp_endpoints SET derived_tags = {tags_pg}, derived_hooks = {hooks_pg} WHERE id = {sql_literal(oid)};"
            )

    stmts.append("COMMIT;")
    run_local_psql_file(psql_bin, db_url, "\n".join(stmts))

    # 2) Generate bulk historical MCP telemetry into CSV buffers and stream via COPY
    server_by_id = {s["id"]: s for s in MCP_SERVERS}
    override_by_key = {(srv_id, slug): mtl_id for mtl_id, srv_id, slug, *_ in MCP_TOOL_OVERRIDES}

    now_utc = dt.datetime.now(dt.timezone.utc)
    start_utc = now_utc - dt.timedelta(days=days)

    logs_buf = io.StringIO()
    logs_writer = csv.writer(logs_buf)
    logs_cols = [
        "request_uid",
        "parent_request_uid",
        "attempt_index",
        "is_fallback",
        "created_at",
        "mcp_endpoint_id",
        "mcp_server_id",
        "mcp_tool_id",
        "call_kind",
        "transport_type",
        "is_stream",
        "mcp_session_id",
        "protocol_version",
        "jsonrpc_id",
        "rpc_method",
        "tool_name",
        "upstream_tool_name",
        "status_code",
        "upstream_status_code",
        "rpc_error_code",
        "tool_is_error",
        "error_layer",
        "upstream_outcome",
        "downstream_status_code",
        "downstream_outcome",
        "request_bytes",
        "response_bytes",
        "stream_event_count",
        "total_duration_ms",
        "gateway_overhead_ms",
        "binding_ms",
        "attempt_prep_ms",
        "session_init_ms",
        "upstream_first_byte_ms",
        "script_state",
        "billing_amount",
        "billing_currency",
        "billing_status",
        "billing_details",
    ]
    logs_writer.writerow(logs_cols)

    script_logs_buf = io.StringIO()
    sl_writer = csv.writer(script_logs_buf)
    sl_cols = [
        "invocation_id",
        "started_at",
        "completed_at",
        "status",
        "duration_ms",
        "script_id",
        "script_name",
        "script_slug",
        "owner_type",
        "owner_id",
        "owner_name",
        "owner_slug",
        "owner_icon",
        "hook",
        "request_uid",
        "error_category",
        "error_message",
        "decision",
        "domain",
    ]
    sl_writer.writerow(sl_cols)

    outcomes_buf = io.StringIO()
    out_writer = csv.writer(outcomes_buf)
    out_writer.writerow(["request_uid", "mcp_endpoint_id", "created_at", "outcome"])

    # In-memory rollup dictionaries matching daily_mcp_stats & daily_mcp_cost_stats
    daily_stats: dict[tuple[dt.date, str, str, str], list[float | int]] = {}
    daily_costs: dict[tuple[dt.date, str, str], list[float | int]] = {}

    endpoint_weights = [len(ep["servers"]) * 3 + (4 if "coding" in ep["slug"] or "claude" in ep["slug"] else 1) for ep in MCP_ENDPOINTS]

    for i in range(total_calls):
        # Bias more traffic toward recent days & daytime hours for natural curves
        day_offset = int((rng.random() ** 0.72) * days)
        day_dt = start_utc + dt.timedelta(days=day_offset)
        hour_offset = rng.randint(0, 23)
        sec_offset = rng.randint(0, 3599)
        ts = day_dt.replace(minute=0, second=0, microsecond=0) + dt.timedelta(hours=hour_offset, seconds=sec_offset)
        if ts > now_utc:
            ts = now_utc - dt.timedelta(seconds=rng.randint(5, 3600))

        ep = rng.choices(MCP_ENDPOINTS, weights=endpoint_weights, k=1)[0]
        binding = rng.choice(ep["servers"])
        primary_srv_id, fb_srv_id, ns_prefix, _ = binding

        is_fb = bool(fb_srv_id and rng.random() < 0.045)
        srv_id = fb_srv_id if (is_fb and fb_srv_id) else primary_srv_id
        srv = server_by_id[srv_id]

        roll_kind = rng.random()
        if roll_kind < 0.80:
            call_kind = "business"
            rpc_method = "tools/call" if rng.random() < 0.90 else ("resources/read" if rng.random() < 0.65 else "prompts/get")
        else:
            call_kind = "protocol"
            rpc_method = rng.choice(["initialize", "tools/list", "ping", "resources/list"])

        upstream_tool = rng.choice(srv["tools"]) if (call_kind == "business" and rpc_method == "tools/call") else None
        tool_name = f"{ns_prefix}__{upstream_tool}" if (upstream_tool and ns_prefix) else (upstream_tool or "")
        mtl_id = override_by_key.get((srv_id, upstream_tool)) if upstream_tool else None

        # Multi-layer error injection (~5.5% across transport, jsonrpc, tool isError)
        err_roll = rng.random()
        error_layer = ""
        rpc_err_code = ""
        tool_is_error = False
        status_code = 200
        upstream_status = 200
        outcome = "success"

        err_bias = 1.8 if srv_id == "msv_a1000006" else 1.0
        if call_kind == "business" and err_roll < 0.018 * err_bias:
            error_layer = "transport"
            status_code = rng.choice([502, 504, 429, 503])
            upstream_status = status_code
            outcome = "upstream_error"
        elif err_roll < 0.032 * err_bias:
            error_layer = "jsonrpc"
            rpc_err_code = str(rng.choice([-32601, -32602, -32603, -32000]))
            outcome = "rpc_error"
        elif call_kind == "business" and err_roll < 0.055 * err_bias:
            error_layer = "tool"
            tool_is_error = True
            outcome = "tool_error"

        is_stream = srv["transport_type"] in ("streamable_http", "sse") and rng.random() < 0.55
        req_bytes = rng.randint(180, 3200) if call_kind == "business" else rng.randint(64, 420)
        resp_bytes = rng.randint(420, 18500) if call_kind == "business" else rng.randint(120, 4800)

        gw_ms = round(rng.uniform(1.4, 8.5), 2)
        bind_ms = round(rng.uniform(0.3, 1.9), 2)
        prep_ms = round(rng.uniform(0.4, 2.2), 2)
        sess_init_ms = round(rng.uniform(8.0, 46.0), 2) if rpc_method == "initialize" else 0.0
        upstream_ms = srv["base_ms"] * rng.uniform(0.45, 2.3) + (rng.uniform(400, 1800) if error_layer == "transport" else 0.0)
        total_ms = round(gw_ms + sess_init_ms + upstream_ms, 2)
        fb_ms = round(upstream_ms * rng.uniform(0.25, 0.7), 2) if is_stream else total_ms

        currency = ep["currency"]
        if srv["is_system"]:
            bill_status = "unpriced"
            bill_amt = None
        elif call_kind == "business" and not error_layer:
            bill_status = "priced"
            base_cny = rng.uniform(0.004, 0.038)
            bill_amt = round(base_cny if currency == "CNY" else base_cny / 7.2, 6)
        elif call_kind == "business":
            bill_status = "unpriced"
            bill_amt = None
        else:
            bill_status = "unpriced"
            bill_amt = None

        req_uid = str(uuid.uuid4())
        proto_ver = srv["protocol_version"]
        sess_id = f"sess_{hashlib.md5(f'{ep['id']}:{srv_id}:{ts:%Y%m%d%H}'.encode()).hexdigest()[:12]}"

        logs_writer.writerow(
            [
                req_uid,
                "",
                2 if is_fb else 1,
                "true" if is_fb else "false",
                ts.isoformat(),
                ep["id"],
                srv_id,
                mtl_id or "",
                call_kind,
                srv["transport_type"],
                "true" if is_stream else "false",
                sess_id,
                proto_ver,
                str(i + 1),
                rpc_method,
                tool_name,
                upstream_tool or "",
                status_code,
                upstream_status,
                rpc_err_code,
                "true" if tool_is_error else "false",
                error_layer,
                outcome,
                status_code,
                outcome,
                req_bytes,
                resp_bytes,
                rng.randint(2, 12) if is_stream else 0,
                total_ms,
                gw_ms,
                bind_ms,
                prep_ms,
                sess_init_ms,
                fb_ms,
                json.dumps({"site": ep["slug"], "env": "multi-region"}),
                "" if bill_amt is None else f"{bill_amt:.6f}",
                currency if bill_amt is not None else "",
                bill_status,
                json.dumps({"mode": "onMcpBilling"}) if bill_amt is not None else "",
            ]
        )

        out_writer.writerow([req_uid, ep["id"], ts.isoformat(), outcome])

        # Accumulate rollups in Asia/Shanghai stat_date
        stat_date = ts.astimezone(SHANGHAI_TZ).date()
        rollup_tool = upstream_tool or rpc_method
        st_key = (stat_date, ep["id"], srv_id, rollup_tool)
        acc = daily_stats.get(st_key)
        if acc is None:
            acc = [0, 0, 0, 0, 0, 0, 0, 0.0, 0.0]
            daily_stats[st_key] = acc
        acc[0] += 1
        if not error_layer:
            acc[1] += 1
        elif error_layer == "transport":
            acc[2] += 1
        elif error_layer == "jsonrpc":
            acc[3] += 1
        elif error_layer == "tool":
            acc[4] += 1
        acc[5] += req_bytes
        acc[6] += resp_bytes
        acc[7] += total_ms
        acc[8] += sess_init_ms

        c_key = (stat_date, ep["id"], currency)
        c_acc = daily_costs.get(c_key)
        if c_acc is None:
            c_acc = [0.0, 0, 0]
            daily_costs[c_key] = c_acc
        if bill_amt is not None:
            c_acc[0] += bill_amt
            c_acc[1] += 1
        else:
            c_acc[2] += 1

        # Sample matching MCP script execution logs (~18% of calls trigger configured hooks)
        if rng.random() < 0.18:
            scr = rng.choice(MCP_SCRIPTS)
            scr_id, otype, _, oid, scr_slug, scr_name, hooks, _ = scr
            hook = rng.choice(hooks)
            s_dur = round(rng.uniform(0.35, 4.8), 3)
            s_end = ts + dt.timedelta(milliseconds=s_dur)
            s_fail = rng.random() < 0.015
            sl_writer.writerow(
                [
                    str(uuid.uuid4()),
                    ts.isoformat(),
                    s_end.isoformat(),
                    "failed" if s_fail else "completed",
                    s_dur,
                    scr_id,
                    scr_name,
                    scr_slug,
                    otype,
                    oid,
                    ep["name"] if otype == "mcp_endpoint" else srv["name"],
                    ep["slug"] if otype == "mcp_endpoint" else srv["slug"],
                    ep["icon"] if otype == "mcp_endpoint" else srv["icon"],
                    hook,
                    req_uid,
                    "script_runtime_error" if s_fail else "",
                    "timeout exceeded in sandbox" if s_fail else "",
                    "allow" if not s_fail else "fallback",
                    "mcp",
                ]
            )

    # Stream COPY buffers into PostgreSQL
    col_sql = ", ".join(logs_cols)
    run_local_psql(psql_bin, db_url, f"\\copy mcp_request_logs ({col_sql}) FROM STDIN WITH (FORMAT csv, HEADER true)", stdin_data=logs_buf.getvalue().encode("utf-8"))

    run_local_psql(psql_bin, db_url, "\\copy mcp_endpoint_outcomes (request_uid, mcp_endpoint_id, created_at, outcome) FROM STDIN WITH (FORMAT csv, HEADER true)", stdin_data=outcomes_buf.getvalue().encode("utf-8"))

    sl_col_sql = ", ".join(sl_cols)
    run_local_psql(psql_bin, db_url, f"\\copy script_execution_logs ({sl_col_sql}) FROM STDIN WITH (FORMAT csv, HEADER true)", stdin_data=script_logs_buf.getvalue().encode("utf-8"))

    # Copy pre-aggregated daily_mcp_stats and daily_mcp_cost_stats
    ds_buf = io.StringIO()
    ds_w = csv.writer(ds_buf)
    ds_cols = [
        "stat_date",
        "mcp_endpoint_id",
        "mcp_server_id",
        "tool_name",
        "call_count",
        "success_count",
        "transport_error_count",
        "rpc_error_count",
        "tool_error_count",
        "request_bytes",
        "response_bytes",
        "sum_duration_ms",
        "sum_session_init_ms",
    ]
    ds_w.writerow(ds_cols)
    for (sdate, ep_id, srv_id, tname), acc in daily_stats.items():
        ds_w.writerow([sdate.isoformat(), ep_id, srv_id, tname, acc[0], acc[1], acc[2], acc[3], acc[4], acc[5], acc[6], round(acc[7], 3), round(acc[8], 3)])
    run_local_psql(psql_bin, db_url, f"\\copy daily_mcp_stats ({', '.join(ds_cols)}) FROM STDIN WITH (FORMAT csv, HEADER true)", stdin_data=ds_buf.getvalue().encode("utf-8"))

    dc_buf = io.StringIO()
    dc_w = csv.writer(dc_buf)
    dc_cols = ["stat_date", "mcp_endpoint_id", "currency", "total_amount", "priced_count", "unpriced_count"]
    dc_w.writerow(dc_cols)
    for (sdate, ep_id, curr), c_acc in daily_costs.items():
        dc_w.writerow([sdate.isoformat(), ep_id, curr, f"{c_acc[0]:.6f}", c_acc[1], c_acc[2]])
    run_local_psql(psql_bin, db_url, f"\\copy daily_mcp_cost_stats ({', '.join(dc_cols)}) FROM STDIN WITH (FORMAT csv, HEADER true)", stdin_data=dc_buf.getvalue().encode("utf-8"))

    # Insert compact error messages for latest 60 MCP error rows without storing request/response bodies
    payload_sql = """
    BEGIN;
    INSERT INTO mcp_request_payloads (request_log_id, error_message, stderr_excerpt, truncated, created_at)
    SELECT id,
           CASE error_layer
             WHEN 'transport' THEN 'Upstream transport error: HTTP ' || status_code || ' connection reset'
             WHEN 'jsonrpc'   THEN 'JSON-RPC error ' || COALESCE(rpc_error_code::text, '-32602') || ': Invalid params'
             ELSE 'Tool returned isError: true during execution'
           END,
           CASE WHEN transport_type = 'stdio' THEN 'stderr: timeout waiting on child pipe' ELSE NULL END,
           false,
           created_at
      FROM mcp_request_logs
     WHERE error_layer IS NOT NULL
     ORDER BY created_at DESC
     LIMIT 60;
    SELECT setval('mcp_request_logs_id_seq', COALESCE((SELECT MAX(id) FROM mcp_request_logs), 1), true);
    UPDATE catalog_state SET revision = revision + 1, updated_at = now() WHERE singleton = true;
    COMMIT;
    """
    run_local_psql_file(psql_bin, db_url, payload_sql)

    print(
        f"[seed-mcp] Done! Inserted {total_calls} mcp_request_logs, "
        f"{len(daily_stats)} daily_mcp_stats rows, {len(daily_costs)} daily_mcp_cost_stats rows."
    )


def fire_live_http_burst(api_url: str, rng: random.Random) -> int:
    """Send real HTTP/MCP calls against the running local server so in-process RuntimeMetrics stay alive."""
    parsed = urllib.parse.urlparse(api_url)
    host = parsed.hostname or "127.0.0.1"
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    ok_count = 0

    conn = http.client.HTTPConnection(host, port, timeout=3)
    try:
        # 1) Real built-in Admin MCP JSON-RPC calls (drives MCP runtime, auth, script queue, log queue)
        mcp_calls = [
            {"jsonrpc": "2.0", "id": rng.randint(1, 99999), "method": "tools/list"},
            {"jsonrpc": "2.0", "id": rng.randint(1, 99999), "method": "tools/call", "params": {"name": "search", "arguments": {"query": "providers"}}},
            {"jsonrpc": "2.0", "id": rng.randint(1, 99999), "method": "ping"},
        ]
        for body in rng.sample(mcp_calls, k=2):
            conn.request(
                "POST",
                "/mcp/linguist-admin",
                body=json.dumps(body),
                headers={
                    "Content-Type": "application/json",
                    "Accept": "application/json, text/event-stream",
                    "Authorization": "Bearer lin-mcp-DemoAdminKey0001_LinguistAdminSeed01",
                },
            )
            resp = conn.getresponse()
            resp.read()
            if resp.status < 500:
                ok_count += 1

        # 2) Real console API & health hits (drives inbound API/other RPS, PG pool, Redis)
        for path in ("/health", "/api/v1/stats/overview", "/api/v1/stats/monitoring/runtime?window=5m"):
            conn.request("GET", path)
            resp = conn.getresponse()
            resp.read()
            if resp.status < 500:
                ok_count += 1
    except OSError:
        pass
    finally:
        conn.close()
    return ok_count


def emit_live_pg_tick(psql_bin: str, db_url: str, rng: random.Random, model_pool: list[dict]) -> tuple[int, int]:
    """Append fresh Model + MCP + Script + Runtime sample rows for instant dashboard movement."""
    now_utc = dt.datetime.now(dt.timezone.utc)
    stat_date = now_utc.astimezone(SHANGHAI_TZ).date().isoformat()
    stmts: list[str] = ["BEGIN;"]

    mcp_n = rng.randint(4, 8)
    for _ in range(mcp_n):
        ep = rng.choice(MCP_ENDPOINTS)
        srv_id, fb_id, ns, _ = rng.choice(ep["servers"])
        srv = next(s for s in MCP_SERVERS if s["id"] == srv_id)
        tool = rng.choice(srv["tools"])
        tname = f"{ns}__{tool}" if ns else tool
        err = ""
        if rng.random() < 0.08:
            err = rng.choice(["transport", "jsonrpc", "tool"])
        dur = round(srv["base_ms"] * rng.uniform(0.6, 1.8), 2)
        gw = round(rng.uniform(1.5, 6.0), 2)
        rq_b = rng.randint(240, 2400)
        rp_b = rng.randint(512, 12000)
        curr = ep["currency"]
        amt = 0.0 if (srv["is_system"] or err) else round(rng.uniform(0.005, 0.025), 6)
        b_status = "priced" if amt > 0 else "unpriced"
        ruid = str(uuid.uuid4())
        ts_str = (now_utc - dt.timedelta(milliseconds=rng.randint(10, 1500))).isoformat()

        stmts.append(
            f"""
            INSERT INTO mcp_request_logs (
                request_uid, attempt_index, is_fallback, created_at, mcp_endpoint_id, mcp_server_id,
                call_kind, transport_type, is_stream, protocol_version, jsonrpc_id, rpc_method,
                tool_name, upstream_tool_name, status_code, upstream_status_code, tool_is_error,
                error_layer, upstream_outcome, downstream_status_code, downstream_outcome,
                request_bytes, response_bytes, total_duration_ms, gateway_overhead_ms,
                binding_ms, attempt_prep_ms, session_init_ms, upstream_first_byte_ms,
                script_state, billing_amount, billing_currency, billing_status
            ) VALUES (
                '{ruid}', 1, false, '{ts_str}', '{ep['id']}', '{srv_id}',
                'business', '{srv['transport_type']}', true, '{srv['protocol_version']}', 'live', 'tools/call',
                '{tname}', '{tool}', {502 if err == 'transport' else 200}, {502 if err == 'transport' else 200},
                {'true' if err == 'tool' else 'false'}, {sql_literal(err or None)}, {sql_literal(err or 'success')},
                {502 if err == 'transport' else 200}, {sql_literal(err or 'success')},
                {rq_b}, {rp_b}, {dur}, {gw}, 0.8, 0.7, 0, {round(dur * 0.4, 2)},
                '{{"live":true}}'::jsonb, {amt if amt > 0 else 'NULL'}, {sql_literal(curr if amt > 0 else None)}, '{b_status}'
            );
            INSERT INTO daily_mcp_stats (
                stat_date, mcp_endpoint_id, mcp_server_id, tool_name, call_count, success_count,
                transport_error_count, rpc_error_count, tool_error_count, request_bytes, response_bytes,
                sum_duration_ms, sum_session_init_ms, updated_at
            ) VALUES (
                '{stat_date}', '{ep['id']}', '{srv_id}', '{tool}', 1, {0 if err else 1},
                {1 if err == 'transport' else 0}, {1 if err == 'jsonrpc' else 0}, {1 if err == 'tool' else 0},
                {rq_b}, {rp_b}, {dur}, 0, now()
            )
            ON CONFLICT (stat_date, mcp_endpoint_id, mcp_server_id, tool_name) DO UPDATE SET
                call_count = daily_mcp_stats.call_count + 1,
                success_count = daily_mcp_stats.success_count + EXCLUDED.success_count,
                transport_error_count = daily_mcp_stats.transport_error_count + EXCLUDED.transport_error_count,
                rpc_error_count = daily_mcp_stats.rpc_error_count + EXCLUDED.rpc_error_count,
                tool_error_count = daily_mcp_stats.tool_error_count + EXCLUDED.tool_error_count,
                request_bytes = daily_mcp_stats.request_bytes + EXCLUDED.request_bytes,
                response_bytes = daily_mcp_stats.response_bytes + EXCLUDED.response_bytes,
                sum_duration_ms = daily_mcp_stats.sum_duration_ms + EXCLUDED.sum_duration_ms,
                updated_at = now();
            INSERT INTO daily_mcp_cost_stats (stat_date, mcp_endpoint_id, currency, total_amount, priced_count, unpriced_count, updated_at)
            VALUES ('{stat_date}', '{ep['id']}', '{curr}', {amt}, {1 if amt > 0 else 0}, {0 if amt > 0 else 1}, now())
            ON CONFLICT (stat_date, mcp_endpoint_id, currency) DO UPDATE SET
                total_amount = daily_mcp_cost_stats.total_amount + EXCLUDED.total_amount,
                priced_count = daily_mcp_cost_stats.priced_count + EXCLUDED.priced_count,
                unpriced_count = daily_mcp_cost_stats.unpriced_count + EXCLUDED.unpriced_count,
                updated_at = now();
            """.strip()
        )

    model_n = 0
    if model_pool:
        model_n = rng.randint(3, 6)
        for _ in range(model_n):
            m = rng.choice(model_pool)
            inp = rng.randint(800, 18000)
            out = rng.randint(180, 3200)
            cr = int(inp * rng.uniform(0.1, 0.55))
            tot = inp + out + cr
            is_err = rng.random() < 0.04
            sc = rng.choice([429, 502]) if is_err else 200
            ttft = round(rng.uniform(220, 1150), 2)
            gen_ms = round(out / rng.uniform(35, 95) * 1000, 2)
            tot_ms = round(ttft + gen_ms + rng.uniform(4, 15), 2)
            amt = round((inp * 0.002 + out * 0.008) / 1000, 6) if not is_err else 0.0
            ruid = str(uuid.uuid4())
            ts_str = (now_utc - dt.timedelta(milliseconds=rng.randint(10, 1500))).isoformat()

            stmts.append(
                f"""
                INSERT INTO request_logs (
                    request_uid, attempt_index, created_at, project_id, call_model_id, provider_id, model_id,
                    is_stream, status_code, upstream_status_code, upstream_outcome, downstream_status_code, downstream_outcome,
                    input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, reasoning_tokens, total_tokens,
                    ttft_ms, total_duration_ms, generation_duration_ms, decode_tps, e2e_tps,
                    gateway_overhead_ms, routing_ms, attempt_prep_ms, upstream_header_ms,
                    finish_reason, token_source, billing_amount, billing_currency, billing_status,
                    cache_read_reported, first_token_observed
                ) VALUES (
                    '{ruid}', 1, '{ts_str}', '{m['project_id']}', '{m['call_model_id']}', '{m['provider_id']}', '{m['model_id']}',
                    true, {sc}, {sc}, '{'error' if is_err else 'success'}', {sc}, '{'error' if is_err else 'success'}',
                    {inp}, {out}, {cr}, 0, 0, {tot},
                    {ttft}, {tot_ms}, {gen_ms}, {round(out / max(0.01, gen_ms / 1000), 2)}, {round(out / max(0.01, tot_ms / 1000), 2)},
                    5.2, 1.6, 1.4, {round(ttft * 0.6, 2)},
                    '{'error' if is_err else 'stop'}', 'upstream_usage', {amt if amt > 0 else 'NULL'},
                    {'\'CNY\'' if amt > 0 else 'NULL'}, '{'priced' if amt > 0 else 'unpriced'}', true, true
                );
                INSERT INTO daily_model_stats (
                    stat_date, model_type, project_id, provider_id, model_id, request_count, success_count,
                    input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                    reasoning_tokens, total_tokens, sum_ttft_ms, sum_generation_duration_ms, sum_total_duration_ms, updated_at
                ) VALUES (
                    '{stat_date}', 'chat', '{m['project_id']}', '{m['provider_id']}', '{m['model_id']}',
                    1, {0 if is_err else 1}, {inp}, {out}, {cr}, 0, 0, {tot}, {ttft}, {gen_ms}, {tot_ms}, now()
                )
                ON CONFLICT (stat_date, model_type, project_id, provider_id, model_id) DO UPDATE SET
                    request_count = daily_model_stats.request_count + 1,
                    success_count = daily_model_stats.success_count + EXCLUDED.success_count,
                    input_tokens = daily_model_stats.input_tokens + EXCLUDED.input_tokens,
                    output_tokens = daily_model_stats.output_tokens + EXCLUDED.output_tokens,
                    cache_read_tokens = daily_model_stats.cache_read_tokens + EXCLUDED.cache_read_tokens,
                    total_tokens = daily_model_stats.total_tokens + EXCLUDED.total_tokens,
                    sum_ttft_ms = daily_model_stats.sum_ttft_ms + EXCLUDED.sum_ttft_ms,
                    sum_generation_duration_ms = daily_model_stats.sum_generation_duration_ms + EXCLUDED.sum_generation_duration_ms,
                    sum_total_duration_ms = daily_model_stats.sum_total_duration_ms + EXCLUDED.sum_total_duration_ms,
                    updated_at = now();
                INSERT INTO daily_model_cost_stats (stat_date, project_id, currency, total_amount, priced_count, unpriced_count, updated_at)
                VALUES ('{stat_date}', '{m['project_id']}', 'CNY', {amt}, {1 if amt > 0 else 0}, {0 if amt > 0 else 1}, now())
                ON CONFLICT (stat_date, project_id, currency) DO UPDATE SET
                    total_amount = daily_model_cost_stats.total_amount + EXCLUDED.total_amount,
                    priced_count = daily_model_cost_stats.priced_count + EXCLUDED.priced_count,
                    unpriced_count = daily_model_cost_stats.unpriced_count + EXCLUDED.unpriced_count,
                    updated_at = now();
                """.strip()
            )

    # Append a dynamic runtime_metrics_samples point as well
    stmts.append(
        f"""
        INSERT INTO script_execution_logs (
            invocation_id, started_at, completed_at, status, duration_ms,
            script_id, script_name, script_slug, owner_type, owner_id, owner_name, owner_slug, owner_icon,
            hook, error_category, error_message, decision, domain
        ) VALUES (
            '{uuid.uuid4()}', now() - interval '12 milliseconds', now(), 'completed', {round(rng.uniform(0.6, 3.4), 2)},
            'scr_e1000001', 'Coding Agent 入口安全护栏', 'coding-agent-guard',
            'mcp_endpoint', 'mep_21efbf1f', 'Coding Agent 工具集', 'coding-agent', 'githubcopilot',
            'onMcpIngress', NULL, NULL, 'allow', 'mcp'
        );
        INSERT INTO runtime_metrics_samples (
            sampled_at, rss_mb, peak_rss_mb, cgroup_mb, cpu_percent, open_fds, threads,
            inbound_inflight, active_sse_streams, outbound_inflight,
            inbound_rps, inbound_proxy_rps, inbound_api_rps, inbound_other_rps,
            inbound_2xx, inbound_3xx, inbound_4xx, inbound_5xx, inbound_rx_bps, inbound_tx_bps,
            outbound_rps, outbound_2xx, outbound_429, outbound_err, outbound_conn_err, outbound_sse_interrupted,
            outbound_tx_bps, outbound_rx_bps, avg_routing_ms, avg_prep_ms,
            pg_active, pg_idle, log_queue_depth, log_persisted_rps, script_calls_rps, script_errors,
            redis_hits_rps, redis_misses_rps, redis_writes_rps, redis_errors, redis_avg_latency_ms
        ) VALUES (
            now(), {round(rng.uniform(118, 168), 2)}, 196.4, 1024.0, {round(rng.uniform(4.5, 22.0), 2)},
            {rng.randint(84, 128)}, 18,
            {rng.randint(2, 16)}, {rng.randint(1, 10)}, {rng.randint(2, 14)},
            {round(rng.uniform(8.0, 26.0), 2)}, {round(rng.uniform(5.0, 18.0), 2)}, {round(rng.uniform(2.0, 6.0), 2)}, 0.6,
            {rng.randint(120, 420)}, 0, {rng.randint(0, 6)}, {rng.randint(0, 2)},
            {round(rng.uniform(28000, 140000), 1)}, {round(rng.uniform(95000, 520000), 1)},
            {round(rng.uniform(6.0, 20.0), 2)}, {rng.randint(110, 390)}, {rng.randint(0, 4)}, {rng.randint(0, 3)}, 0, 0,
            {round(rng.uniform(24000, 120000), 1)}, {round(rng.uniform(90000, 480000), 1)},
            {round(rng.uniform(1.1, 3.8), 2)}, {round(rng.uniform(0.9, 2.9), 2)},
            {rng.randint(2, 6)}, {rng.randint(4, 8)}, {rng.randint(0, 18)},
            {round(rng.uniform(6.0, 22.0), 2)}, {round(rng.uniform(2.5, 11.0), 2)}, 0,
            {round(rng.uniform(12.0, 44.0), 2)}, {round(rng.uniform(0.5, 4.0), 2)}, {round(rng.uniform(4.0, 14.0), 2)}, 0,
            {round(rng.uniform(1.2, 4.5), 2)}
        );
        COMMIT;
        """.strip()
    )

    run_local_psql_file(psql_bin, db_url, "\n".join(stmts))
    return model_n, mcp_n


def load_model_pair_pool(psql_bin: str, db_url: str) -> list[dict]:
    """Load real active `(project_id, call_model_id, provider_id, model_id)` combos from local request_logs."""
    sql = (
        "SELECT DISTINCT project_id || '|' || call_model_id || '|' || provider_id || '|' || model_id "
        "FROM request_logs WHERE project_id IS NOT NULL AND call_model_id IS NOT NULL LIMIT 40;"
    )
    out = run_local_psql(psql_bin, db_url, sql, capture=True)
    pool = []
    for line in out.splitlines():
        parts = line.strip().split("|")
        if len(parts) == 4 and all(parts):
            pool.append(
                {
                    "project_id": parts[0],
                    "call_model_id": parts[1],
                    "provider_id": parts[2],
                    "model_id": parts[3],
                }
            )
    return pool


def cmd_live_runtime(args: argparse.Namespace) -> None:
    """Continuously stream live HTTP requests & dynamic PG telemetry for UI debugging."""
    import time

    psql_bin = find_psql()
    db_url = read_local_db_url(args.db_url)
    rng = random.Random()
    model_pool = load_model_pair_pool(psql_bin, db_url)
    interval = max(0.5, float(args.interval))
    duration = float(args.duration)
    deadline = time.monotonic() + duration if duration > 0 else None

    print(
        f"[live-runtime] Streaming dynamic data every {interval:.1f}s "
        f"-> API {args.api_url} + PG (model_combos={len(model_pool)}, duration={'infinite' if duration <= 0 else f'{duration}s'})"
    )
    tick = 0
    try:
        while True:
            tick += 1
            http_ok = fire_live_http_burst(args.api_url, rng)
            m_n, mcp_n = emit_live_pg_tick(psql_bin, db_url, rng, model_pool)
            ts = dt.datetime.now().strftime("%H:%M:%S")
            print(f"  [{ts}] tick #{tick}: live_http={http_ok} reqs, +model_logs={m_n}, +mcp_logs={mcp_n}, +runtime_sample=1", flush=True)
            if deadline is not None and time.monotonic() >= deadline:
                break
            time.sleep(interval)
    except KeyboardInterrupt:
        print("\n[live-runtime] Stopped by user.")


def cmd_seed_multimodel(args: argparse.Namespace) -> None:
    """Idempotently augment the local PostgreSQL catalog & logs with all 5 multi-model types."""
    psql_bin = find_psql()
    db_url = read_local_db_url(args.db_url)
    days = max(1, int(args.days))
    rng = random.Random(20261225)

    # Resolve existing active providers by slug (fallback to first available provider)
    prov_out = run_local_psql(
        psql_bin,
        db_url,
        "SELECT id || '|' || slug FROM catalog_providers WHERE NOT is_deleted ORDER BY position ASC;",
        capture=True,
    )
    providers_by_slug: dict[str, str] = {}
    first_provider_id = ""
    for line in prov_out.splitlines():
        parts = line.strip().split("|")
        if len(parts) == 2 and parts[0]:
            providers_by_slug[parts[1]] = parts[0]
            if not first_provider_id:
                first_provider_id = parts[0]

    if not first_provider_id:
        raise SystemExit("[seed-multimodel] No active providers found in catalog_providers.")

    def pick_provider(*preferred_slugs: str) -> str:
        for slug in preferred_slugs:
            if slug in providers_by_slug:
                return providers_by_slug[slug]
        return first_provider_id

    p_sf = pick_provider("siliconflow", "deepseek")
    p_volc = pick_provider("volcengine", "siliconflow")
    p_gcp = pick_provider("gcp", "antigravity-proxy")
    p_moyuzi = pick_provider("moyuzi", "nijika", "lonnets")

    proj_out = run_local_psql(
        psql_bin,
        db_url,
        "SELECT id || '|' || slug FROM catalog_projects WHERE NOT is_deleted ORDER BY position ASC;",
        capture=True,
    )
    projects_by_slug: dict[str, str] = {}
    for line in proj_out.splitlines():
        parts = line.strip().split("|")
        if len(parts) == 2 and parts[0]:
            projects_by_slug[parts[1]] = parts[0]

    # Pick an existing chat provider model for rag-studio chat route demo
    chat_pm_out = run_local_psql(
        psql_bin,
        db_url,
        "SELECT provider_id || '|' || id FROM catalog_provider_models WHERE NOT is_deleted AND enabled AND model_type = 'chat' ORDER BY id LIMIT 3;",
        capture=True,
    )
    chat_targets = [
        {"providerId": line.split("|")[0], "modelId": line.split("|")[1], "maxAttempts": 1, "weight": 100}
        for line in chat_pm_out.splitlines()
        if "|" in line
    ]

    provider_models = [
        # Rerank
        ("mdl_aa100001", p_sf, "bge-reranker-v2-m3", "BGE Reranker v2 M3", "baai", "rerank", ["rerank", "multilingual", "fast"], {"url": "https://api.siliconflow.cn/v1/rerank", "upstreamModel": "BAAI/bge-reranker-v2-m3"}),
        ("mdl_aa100002", p_volc, "qwen3-rerank-8b", "Qwen3 Rerank 8B", "qwen-color", "rerank", ["rerank", "qwen"], {"url": "https://ark.cn-beijing.volces.com/api/v3/rerank", "upstreamModel": "qwen3-rerank-8b"}),
        ("mdl_aa100003", p_moyuzi, "bce-reranker-base-v1", "BCE Reranker Base v1", "netease", "rerank", ["rerank", "cn"], {"url": "https://api.example.test/v1/rerank", "upstreamModel": "bce-reranker-base_v1"}),
        # Embedding
        ("mdl_aa200001", p_sf, "bge-m3", "BGE-M3 1024d", "baai", "embedding", ["embedding", "multilingual", "1024d"], {"url": "https://api.siliconflow.cn/v1/embeddings", "upstreamModel": "BAAI/bge-m3"}),
        ("mdl_aa200002", p_volc, "doubao-embedding-large", "豆包 Embedding Large", "doubao-color", "embedding", ["embedding", "cn", "2048d"], {"url": "https://ark.cn-beijing.volces.com/api/v3/embeddings", "upstreamModel": "doubao-embedding-large-text-250515"}),
        ("mdl_aa200003", p_gcp, "text-embedding-3-large", "Text Embedding 3 Large", "openai", "embedding", ["embedding", "3072d"], {"url": "https://api.openai.com/v1/embeddings", "upstreamModel": "text-embedding-3-large"}),
        # Decision
        ("mdl_aa300001", p_sf, "intent-router-guard-v2", "意图分类与风控决策 v2", "qwen-color", "decision", ["decision", "guardrail", "low-latency"], {"url": "https://api.siliconflow.cn/v1/decisions", "upstreamModel": "linguist-decision-v2"}),
        ("mdl_aa300002", p_volc, "doubao-risk-scorer", "豆包业务风控评分模型", "doubao-color", "decision", ["decision", "risk-score"], {"url": "https://ark.cn-beijing.volces.com/api/v3/decisions", "upstreamModel": "doubao-risk-scorer-v1"}),
        # Image Generation (demo placeholder URLs)
        ("mdl_aa400001", p_sf, "flux-1-pro", "FLUX.1 Pro 文生图", "flux", "image", ["image-gen", "photorealistic", "hd"], {"url": "https://api.siliconflow.cn/v1/images/generations", "upstreamModel": "black-forest-labs/FLUX.1-pro"}),
        ("mdl_aa400002", p_volc, "seedream-3-0", "即梦 Seedream 3.0 文生图", "doubao-color", "image", ["image-gen", "cn-typography"], {"url": "https://ark.cn-beijing.volces.com/api/v3/images/generations", "upstreamModel": "doubao-seedream-3-0-t2i-250415"}),
        ("mdl_aa400003", p_gcp, "imagen-3-demo", "Imagen 3 图片生成 (演示占位)", "gemini-color", "image", ["image-gen", "studio"], {"url": "https://generativelanguage.googleapis.com/v1beta/openai/images/generations", "upstreamModel": "imagen-3.0-generate-002"}),
    ]

    stmts: list[str] = ["BEGIN;"]

    # Upsert showcase provider models (pure OpenAI format) with declaration scripts
    for idx, (mid, pid, slug, name, icon, mtype, tags, meta) in enumerate(provider_models):
        pos = 200 + idx
        tags_sql = "ARRAY[" + ",".join(sql_literal(t) for t in tags) + "]::text[]"
        stmts.append(
            f"""
            INSERT INTO catalog_provider_models (
                id, provider_id, slug, position, name, icon, enabled,
                model_type, derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(mid)}, {sql_literal(pid)}, {sql_literal(slug)}, {pos}, {sql_literal(name)},
                {sql_literal(icon)}, true, {sql_literal(mtype)},
                {tags_sql}, {sql_literal(meta)}, '{{}}'::text[], false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                provider_id = EXCLUDED.provider_id,
                slug = EXCLUDED.slug,
                name = EXCLUDED.name,
                icon = EXCLUDED.icon,
                enabled = true,
                model_type = EXCLUDED.model_type,
                derived_tags = EXCLUDED.derived_tags,
                derived_meta = EXCLUDED.derived_meta,
                derived_hooks = '{{}}'::text[],
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )
        decl_sid = "scr_" + mid[4:]
        decl_code = (
            f"export const tags = {json.dumps(tags, ensure_ascii=False)};\n"
            f"export const meta = {json.dumps(meta, ensure_ascii=False)};\n"
        )
        stmts.append(
            f"""
            INSERT INTO catalog_scripts (
                id, owner_type, provider_model_id, slug, position, name, enabled, code,
                derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(decl_sid)}, 'provider_model', {sql_literal(mid)}, 'endpoint-meta', 0,
                '端点与标签声明', true, {sql_literal(decl_code)},
                {tags_sql}, {sql_literal(meta)}, '{{}}'::text[], false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = EXCLUDED.slug,
                name = EXCLUDED.name,
                code = EXCLUDED.code,
                derived_tags = EXCLUDED.derived_tags,
                derived_meta = EXCLUDED.derived_meta,
                derived_hooks = '{{}}'::text[],
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )

    # Upsert showcase 5-type project `rag-studio`
    stmts.append(
        """
        INSERT INTO catalog_projects (
            id, slug, position, name, icon, enabled, api_key, allowed_model_types,
            derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
        ) VALUES (
            'prj_aa000001', 'rag-studio', 200, '全模态 RAG & 创意工坊', 'dify-color', true,
            'lin-proj-rag-studio-multimodel-demo-key', '{}'::text[],
            ARRAY['rag','multimodal']::text[], '{}'::jsonb, '{}'::text[], false, NULL, now()
        )
        ON CONFLICT (id) DO UPDATE SET
            slug = EXCLUDED.slug,
            name = EXCLUDED.name,
            icon = EXCLUDED.icon,
            enabled = true,
            allowed_model_types = EXCLUDED.allowed_model_types,
            is_deleted = false,
            deleted_at = NULL,
            updated_at = now();
        """.strip()
    )

    project_models = [
        ("cml_aa000001", "prj_aa000001", "rag-chat", "RAG 主对话模型", "deepseek-color", "chat"),
        ("cml_aa000002", "prj_aa000001", "rag-rerank", "文档相关性重排", "baai", "rerank"),
        ("cml_aa000003", "prj_aa000001", "rag-embed", "知识库语义向量", "baai", "embedding"),
        ("cml_aa000004", "prj_aa000001", "intent-gate", "意图分流与风控决策", "qwen-color", "decision"),
        ("cml_aa000005", "prj_aa000001", "studio-painter", "创意海报文生图", "flux", "image"),
    ]
    coding_pid = projects_by_slug.get("coding")
    if coding_pid:
        project_models.extend(
            [
                ("cml_aa000011", coding_pid, "code-embed", "代码库语义索引向量", "baai", "embedding"),
                ("cml_aa000012", coding_pid, "code-rerank", "代码片段检索重排", "baai", "rerank"),
            ]
        )

    for idx, (cmid, prid, slug, name, icon, mtype) in enumerate(project_models):
        pos = 200 + idx
        stmts.append(
            f"""
            INSERT INTO catalog_project_models (
                id, project_id, slug, position, name, icon, enabled, model_type,
                derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(cmid)}, {sql_literal(prid)}, {sql_literal(slug)}, {pos},
                {sql_literal(name)}, {sql_literal(icon)}, true, {sql_literal(mtype)},
                '{{}}'::text[], '{{}}'::jsonb, '{{}}'::text[], false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                project_id = EXCLUDED.project_id,
                slug = EXCLUDED.slug,
                name = EXCLUDED.name,
                icon = EXCLUDED.icon,
                enabled = true,
                model_type = EXCLUDED.model_type,
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )

    # Upsert script-driven multi-model routes across all 5 types
    def _route_script(
        projects: list[str],
        call_patterns: list[str],
        targets: list[dict[str, object]],
        max_fallbacks: int,
        reason: str,
        sort_expr: str | None = None,
    ) -> str:
        lines = [
            "export async function onRoute(ctx: RouteContext): Promise<RouteDecision | undefined> {",
        ]
        if projects:
            lines.append(f"  const projects = {json.dumps(projects, ensure_ascii=False)};")
            lines.append(
                "  if (!projects.includes(ctx.request.project.slug) && !projects.includes(ctx.request.project.id)) return { kind: 'skip' };"
            )
        if call_patterns:
            lines.append(f"  const patterns = {json.dumps(call_patterns, ensure_ascii=False)};")
            lines.append(
                "  const matched = patterns.some((p) => p.endsWith('*') ? ctx.request.callModel.slug.startsWith(p.slice(0, -1)) : (ctx.request.callModel.slug === p || ctx.request.callModel.id === p));"
            )
            lines.append("  if (!matched) return { kind: 'skip' };")
        lines.append(f"  const desired = {json.dumps(targets, ensure_ascii=False)};")
        lines.append(
            "  const pool = desired.map((spec) => ({ spec, cand: ctx.candidates.find((c) => c.provider.id === spec.providerId && c.model.id === spec.modelId) })).filter((x) => Boolean(x.cand));"
        )
        lines.append("  if (pool.length === 0) return { kind: 'skip' };")
        if sort_expr:
            lines.append(f"  pool.sort({sort_expr});")
        lines.append("  const [primary, ...rest] = pool;")
        lines.append("  return {")
        lines.append("    kind: 'selectRoute',")
        lines.append("    target: primary.spec,")
        lines.append(f"    fallbacks: rest.slice(0, {max_fallbacks}).map((x) => x.spec),")
        lines.append("    rewriteResponseModel: true,")
        lines.append(f"    reason: {json.dumps(reason, ensure_ascii=False)},")
        lines.append("  };")
        lines.append("}")
        return "\n".join(lines) + "\n"

    routes = [
        (
            "rte_aa000001",
            "rerank-low-latency",
            "重排最低延迟容灾路由",
            "baai",
            "rerank",
            _route_script(
                [],
                ["rag-rerank", "code-rerank", "rerank-*"],
                [
                    {"providerId": p_sf, "modelId": "mdl_aa100001", "maxAttempts": 2, "timeoutMs": 6000},
                    {"providerId": p_volc, "modelId": "mdl_aa100002", "maxAttempts": 1, "timeoutMs": 8000},
                    {"providerId": p_moyuzi, "modelId": "mdl_aa100003", "maxAttempts": 1, "timeoutMs": 8000},
                ],
                2,
                "script:rerank-low-latency:p95",
                "(a, b) => ((a.cand?.metrics.p95LatencyMs ?? 1e9) - (b.cand?.metrics.p95LatencyMs ?? 1e9))",
            ),
        ),
        (
            "rte_aa000002",
            "embedding-priority",
            "向量主备优先路由",
            "doubao-color",
            "embedding",
            _route_script(
                [],
                ["rag-embed", "code-embed", "embed-*"],
                [
                    {"providerId": p_sf, "modelId": "mdl_aa200001", "maxAttempts": 2, "timeoutMs": 8000},
                    {"providerId": p_volc, "modelId": "mdl_aa200002", "maxAttempts": 1, "timeoutMs": 10000},
                    {"providerId": p_gcp, "modelId": "mdl_aa200003", "maxAttempts": 1, "timeoutMs": 10000},
                ],
                2,
                "script:embedding-priority",
            ),
        ),
        (
            "rte_aa000003",
            "decision-reliable",
            "决策最低错误率路由",
            "qwen-color",
            "decision",
            _route_script(
                ["rag-studio"],
                ["intent-gate"],
                [
                    {"providerId": p_sf, "modelId": "mdl_aa300001", "maxAttempts": 2, "timeoutMs": 4000},
                    {"providerId": p_volc, "modelId": "mdl_aa300002", "maxAttempts": 1, "timeoutMs": 5000},
                ],
                1,
                "script:decision-reliable",
                "(a, b) => ((a.cand?.metrics.errorRate ?? 0) - (b.cand?.metrics.errorRate ?? 0))",
            ),
        ),
        (
            "rte_aa000004",
            "image-priority",
            "图片生成主备路由",
            "flux",
            "image",
            _route_script(
                ["rag-studio"],
                ["studio-painter"],
                [
                    {"providerId": p_sf, "modelId": "mdl_aa400001", "maxAttempts": 1, "timeoutMs": 60000},
                    {"providerId": p_volc, "modelId": "mdl_aa400002", "maxAttempts": 1, "timeoutMs": 60000},
                    {"providerId": p_gcp, "modelId": "mdl_aa400003", "maxAttempts": 1, "timeoutMs": 60000},
                ],
                2,
                "script:image-priority",
            ),
        ),
    ]
    if chat_targets:
        routes.append(
            (
                "rte_aa000006",
                "rag-chat-fastest-tps",
                "RAG 对话最高吞吐 TPS 路由",
                "deepseek-color",
                "chat",
                _route_script(
                    ["rag-studio"],
                    ["rag-chat"],
                    [
                        {"providerId": t["providerId"], "modelId": t["modelId"], "maxAttempts": 1}
                        for t in chat_targets
                    ],
                    2,
                    "script:rag-chat-fastest-tps",
                    "(a, b) => ((b.cand?.metrics.avgDecodeTps ?? -1) - (a.cand?.metrics.avgDecodeTps ?? -1))",
                ),
            )
        )

    for idx, (rid, rslug, rname, ricon, mtype, rcode) in enumerate(routes):
        pos = 200 + idx
        route_sid = "scr_aa9" + rid[7:]
        stmts.append(
            f"""
            INSERT INTO catalog_route_rules (
                id, slug, position, name, icon, enabled, model_type,
                derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(rid)}, {sql_literal(rslug)}, {pos}, {sql_literal(rname)},
                {sql_literal(ricon)}, true, {sql_literal(mtype)},
                ARRAY[{sql_literal(mtype)}]::text[], '{{}}'::jsonb, ARRAY['onRoute']::text[],
                false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = EXCLUDED.slug,
                name = EXCLUDED.name,
                icon = EXCLUDED.icon,
                enabled = true,
                model_type = EXCLUDED.model_type,
                derived_tags = EXCLUDED.derived_tags,
                derived_hooks = ARRAY['onRoute']::text[],
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )
        stmts.append(
            f"""
            INSERT INTO catalog_scripts (
                id, owner_type, route_rule_id, slug, position, name, enabled, code,
                derived_tags, derived_meta, derived_hooks, is_deleted, deleted_at, updated_at
            ) VALUES (
                {sql_literal(route_sid)}, 'route', {sql_literal(rid)}, 'select', 0,
                '路由选路脚本', true, {sql_literal(rcode)},
                '{{}}'::text[], '{{}}'::jsonb, ARRAY['onRoute']::text[], false, NULL, now()
            )
            ON CONFLICT (id) DO UPDATE SET
                slug = EXCLUDED.slug,
                name = EXCLUDED.name,
                code = EXCLUDED.code,
                derived_hooks = ARRAY['onRoute']::text[],
                enabled = true,
                is_deleted = false,
                deleted_at = NULL,
                updated_at = now();
            """.strip()
        )

    # Seed realistic multi-model logs (or refresh when --refresh-logs is passed)
    refresh_logs = bool(getattr(args, "refresh_logs", False))
    if refresh_logs:
        stmts.append("DELETE FROM request_logs WHERE project_id = 'prj_aa000001';")
        stmts.append("DELETE FROM daily_model_stats WHERE project_id = 'prj_aa000001';")
    existing_mm_logs = (
        0
        if refresh_logs
        else int(
            run_local_psql(
                psql_bin,
                db_url,
                "SELECT COUNT(*) FROM request_logs WHERE project_id = 'prj_aa000001';",
                capture=True,
            ).strip()
            or "0"
        )
    )
    seeded_logs = 0
    if existing_mm_logs == 0:
        now_utc = dt.datetime.now(dt.timezone.utc)
        scenarios = [
            ("rerank", "prj_aa000001", "cml_aa000002", p_sf, "mdl_aa100001", "rte_aa000001", "script:rerank-low-latency:p95", (45, 180), (400, 3200), 0, "results", (3, 12), 0.0008),
            ("embedding", "prj_aa000001", "cml_aa000003", p_sf, "mdl_aa200001", "rte_aa000002", "script:embedding-priority", (35, 140), (150, 2400), 0, "embeddings", (1, 16), 0.0004),
            ("decision", "prj_aa000001", "cml_aa000004", p_sf, "mdl_aa300001", "rte_aa000003", "script:decision-reliable", (25, 95), (120, 600), 0, "decisions", (1, 3), 0.0005),
            ("image", "prj_aa000001", "cml_aa000005", p_sf, "mdl_aa400001", "rte_aa000004", "script:image-priority", (3200, 8800), (40, 220), 0, "images", (1, 2), 0.25),
        ]
        for sc in scenarios:
            mtype, prid, cmid, pid, mid, rid, reason, dur_range, inp_range, out_tok, extra_key, extra_range, base_cost = sc
            for _ in range(90):
                offset_secs = rng.randint(60, days * 86400)
                ts = now_utc - dt.timedelta(seconds=offset_secs)
                stat_date = ts.astimezone(SHANGHAI_TZ).date().isoformat()
                dur_ms = round(rng.uniform(*dur_range), 2)
                ttft_ms = 0.0
                inp_tok = rng.randint(*inp_range)
                extra_val = rng.randint(*extra_range)
                is_err = rng.random() < 0.03
                status_code = 502 if is_err else 200
                amt = round(base_cost * rng.uniform(0.7, 1.5), 6) if not is_err else 0.0
                ruid = str(uuid.uuid4())
                extra_json = json.dumps({extra_key: extra_val})
                stmts.append(
                    f"""
                    INSERT INTO request_logs (
                        request_uid, attempt_index, created_at, project_id, call_model_id, provider_id, model_id,
                        route_rule_id, model_type, route_reason,
                        is_stream, status_code, upstream_status_code, upstream_outcome, downstream_status_code, downstream_outcome,
                        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, reasoning_tokens, extra_tokens, total_tokens,
                        ttft_ms, total_duration_ms, generation_duration_ms, decode_tps, e2e_tps,
                        gateway_overhead_ms, routing_ms, attempt_prep_ms, upstream_header_ms,
                        finish_reason, token_source, billing_amount, billing_currency, billing_status,
                        cache_read_reported, first_token_observed
                    ) VALUES (
                        '{ruid}', 1, '{ts.isoformat()}', '{prid}', '{cmid}', '{pid}', '{mid}',
                        '{rid}', '{mtype}', {sql_literal(reason)},
                        false, {status_code}, {status_code},
                        '{'error' if is_err else 'success'}', {status_code}, '{'error' if is_err else 'delivered'}',
                        {inp_tok}, {out_tok}, 0, 0, 0, '{extra_json}'::jsonb, {inp_tok + out_tok},
                        {ttft_ms}, {dur_ms}, 0.0, 0.0, 0.0,
                        2.1, 0.4, 0.8, {round(dur_ms * 0.7, 2)},
                        '{'error' if is_err else 'stop'}', 'upstream_usage',
                        {amt if amt > 0 else 'NULL'}, {'\'CNY\'' if amt > 0 else 'NULL'}, '{'priced' if amt > 0 else 'unpriced'}',
                        false, false
                    );
                    INSERT INTO daily_model_stats (
                        stat_date, model_type, project_id, provider_id, model_id, request_count, success_count,
                        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                        reasoning_tokens, total_tokens, sum_ttft_ms, ttft_count, sum_generation_duration_ms, sum_total_duration_ms, updated_at
                    ) VALUES (
                        '{stat_date}', '{mtype}', '{prid}', '{pid}', '{mid}',
                        1, {0 if is_err else 1}, {inp_tok}, {out_tok}, 0, 0, 0, {inp_tok + out_tok}, {ttft_ms}, 0, 0.0, {dur_ms}, now()
                    )
                    ON CONFLICT (stat_date, model_type, project_id, provider_id, model_id) DO UPDATE SET
                        request_count = daily_model_stats.request_count + 1,
                        success_count = daily_model_stats.success_count + EXCLUDED.success_count,
                        input_tokens = daily_model_stats.input_tokens + EXCLUDED.input_tokens,
                        output_tokens = daily_model_stats.output_tokens + EXCLUDED.output_tokens,
                        total_tokens = daily_model_stats.total_tokens + EXCLUDED.total_tokens,
                        sum_ttft_ms = daily_model_stats.sum_ttft_ms + EXCLUDED.sum_ttft_ms,
                        ttft_count = daily_model_stats.ttft_count + EXCLUDED.ttft_count,
                        sum_total_duration_ms = daily_model_stats.sum_total_duration_ms + EXCLUDED.sum_total_duration_ms,
                        updated_at = now();
                    """.strip()
                )
                seeded_logs += 1

    stmts.append("UPDATE catalog_state SET revision = revision + 1, updated_at = now() WHERE singleton = true;")
    stmts.append("SELECT pg_notify('linguist_catalog_changed', (SELECT revision::text FROM catalog_state WHERE singleton = true));")
    stmts.append("COMMIT;")
    run_local_psql_file(psql_bin, db_url, "\n".join(stmts))
    print(
        f"[seed-multimodel] Seeded multi-model catalog cleanly: "
        f"provider_models={len(provider_models)}, "
        f"project_models={len(project_models)}, routes={len(routes)}, logs={seeded_logs}."
    )


def main() -> None:
    parser = argparse.ArgumentParser(description="Linguist local dev telemetry seeding & live simulation CLI.")
    parser.add_argument("--db-url", help="Override local PostgreSQL URL (defaults to config.toml [database].url).")
    sub = parser.add_subparsers(dest="command", required=True)

    p_sync = sub.add_parser("sync-prod", help="Download Model catalog & last N days of Model logs from ARTS-JP-HND-01.")
    p_sync.add_argument("--host", default=REMOTE_HOST_DEFAULT, help=f"SSH host alias (default: {REMOTE_HOST_DEFAULT})")
    p_sync.add_argument("--days", type=int, default=7, help="Trailing days of telemetry to pull (default: 7)")
    p_sync.add_argument("--full-payloads", action="store_true", help="Copy full untruncated request/response bodies (slow if DB is large)")

    p_mcp = sub.add_parser("seed-mcp", help="Seed massive multi-site MCP catalog & synthetic telemetry.")
    p_mcp.add_argument("--days", type=int, default=30, help="Historical days to synthesize (default: 30)")
    p_mcp.add_argument("--calls", type=int, default=18000, help="Approximate MCP call count to generate (default: 18000)")

    p_all = sub.add_parser("all", help="Run both `sync-prod` and `seed-mcp`.")
    p_all.add_argument("--host", default=REMOTE_HOST_DEFAULT)
    p_all.add_argument("--model-days", type=int, default=7)
    p_all.add_argument("--mcp-days", type=int, default=30)
    p_all.add_argument("--mcp-calls", type=int, default=18000)
    p_all.add_argument("--full-payloads", action="store_true", help="Copy full untruncated request/response bodies")

    p_live = sub.add_parser("live-runtime", help="Continuously drive live HTTP/MCP traffic + DB telemetry ticks.")
    p_live.add_argument("--api-url", default="http://127.0.0.1:9527", help="Running local Linguist base URL")
    p_live.add_argument("--interval", type=float, default=2.0, help="Seconds between ticks (default: 2.0)")
    p_live.add_argument("--duration", type=float, default=0.0, help="Run for N seconds (0 = forever until Ctrl+C)")

    p_mm = sub.add_parser("seed-multimodel", help="Idempotently augment local PG with all 5 multi-model types, declarative routes, and sample telemetry.")
    p_mm.add_argument("--days", type=int, default=7, help="Trailing days for synthetic multi-model logs (default: 7)")
    p_mm.add_argument("--refresh-logs", action="store_true", help="Delete and regenerate synthetic non-chat logs for prj_aa000001 with ttft_ms=0.")

    args = parser.parse_args()
    if args.command == "sync-prod":
        cmd_sync_prod(args)
    elif args.command == "seed-mcp":
        cmd_seed_mcp(args)
    elif args.command == "seed-multimodel":
        cmd_seed_multimodel(args)
    elif args.command == "all":
        cmd_sync_prod(argparse.Namespace(db_url=args.db_url, host=args.host, days=args.model_days, full_payloads=args.full_payloads))
        cmd_seed_mcp(argparse.Namespace(db_url=args.db_url, days=args.mcp_days, calls=args.mcp_calls))
        cmd_seed_multimodel(argparse.Namespace(db_url=args.db_url, days=args.model_days))
    elif args.command == "live-runtime":
        cmd_live_runtime(args)


if __name__ == "__main__":
    main()

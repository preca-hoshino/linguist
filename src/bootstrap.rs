//! Linguist CLI entrypoint (`serve`, `check-config`, `seed-demo`).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;
use tokio::net::TcpListener;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::auth::oidc::OidcClient;
use crate::catalog::postgres::PgCatalogProvider;
use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::{CatalogProvider, RuntimeCatalog, sync};
use crate::config::AppConfig;
use crate::db::{self, LogWriterHandle};
use crate::mcp::McpRuntime;
use crate::metrics_cache::MetricsCache;
use crate::realtime::RealtimeHub;
use crate::redis_store::RedisStore;
use crate::script_engine::ScriptEngine;
use crate::state::AppState;
use crate::web;

/// Command-line flags for the Linguist gateway binary.
#[derive(Debug, Parser)]
#[command(
    name = "linguist",
    version,
    about = "Linguist OpenAI Chat Gateway & Telemetry"
)]
struct Cli {
    /// Path to `config.toml` configuration file.
    #[arg(long, global = true, default_value = "config.toml")]
    config: PathBuf,

    /// Subcommand to execute (defaults to `serve`).
    #[command(subcommand)]
    command: Option<Commands>,
}

/// Supported Linguist subcommands.
#[derive(Debug, Subcommand)]
enum Commands {
    /// Start the HTTP proxy gateway and embedded telemetry web dashboard.
    Serve,
    /// Validate the PostgreSQL catalog and compile all five script chains.
    CheckConfig,
    /// Initialize PostgreSQL schema and populate realistic multi-day demo telemetry.
    SeedDemo {
        /// Number of historical days to generate.
        #[arg(long, default_value_t = 180)]
        days: u32,
    },
}

/// Parses command-line options and dispatches to the requested bootstrap command.
///
/// # Errors
/// Returns an error when configuration loading, service initialization, or server startup fails.
pub async fn run() -> Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("linguist=info,tower_http=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();
    let cfg = AppConfig::load_from_path(&cli.config)?;

    match cli.command.unwrap_or(Commands::Serve) {
        Commands::CheckConfig => {
            let catalog = load_for_cli(&cfg, None).await?;
            let script_count = count_catalog_scripts(&catalog);
            println!(
                "Config OK: source=postgres, providers={}, models={}, projects={}, routes={}, compiled_scripts={}",
                catalog.providers.len(),
                catalog.total_models(),
                catalog.projects.len(),
                catalog.routes.len(),
                script_count
            );
        }
        Commands::SeedDemo { days } => {
            let secrets = CatalogSecrets::from_env()?;
            let pool = db::init_db_pool(&cfg.database).await?;
            let engine = ScriptEngine::new(cfg.script_engine.clone());
            let provider = PgCatalogProvider::new(pool.clone(), secrets.clone(), engine.clone());
            provider.seed_demo_catalog_if_empty().await?;
            let catalog = provider.load_catalog().await?;
            let tz_offset = db::timezone_offset_secs(&cfg.ui.timezone);
            let inserted = db::seed_demo(&pool, &catalog, &engine, tz_offset, days).await?;
            let mcp_inserted =
                crate::mcp_gateway::seed::seed_mcp_demo(&pool, &secrets, tz_offset, days).await?;
            println!(
                "Seeded {inserted} model requests and {mcp_inserted} MCP calls across {days} days into PostgreSQL"
            );
        }
        Commands::Serve => {
            run_serve(cfg).await?;
        }
    }

    Ok(())
}

/// Counts total script units across all 5 catalog dimensions.
fn count_catalog_scripts(catalog: &RuntimeCatalog) -> usize {
    let mut count = 0usize;
    for p in &catalog.providers {
        count += p.scripts.len();
        for m in &p.models {
            count += m.scripts.len();
        }
    }
    for proj in &catalog.projects {
        count += proj.scripts.len();
        for cm in &proj.call_models {
            count += cm.scripts.len();
        }
    }
    for r in &catalog.routes {
        count += r.scripts.len();
    }
    count
}

/// Loads the committed PostgreSQL catalog for CLI commands.
async fn load_for_cli(cfg: &AppConfig, pool: Option<sqlx::PgPool>) -> Result<RuntimeCatalog> {
    let engine = ScriptEngine::new(cfg.script_engine.clone());
    let secrets = CatalogSecrets::from_env()?;
    let pool = match pool {
        Some(pool) => pool,
        None => db::init_db_pool(&cfg.database).await?,
    };
    PgCatalogProvider::new(pool, secrets, engine)
        .load_catalog()
        .await
}

/// Starts PostgreSQL-backed configuration, telemetry, and the HTTP gateway.
#[allow(clippy::too_many_lines)]
async fn run_serve(cfg: AppConfig) -> Result<()> {
    let secrets = CatalogSecrets::from_env()?;
    let dev_no_auth = std::env::var("LINGUIST_DEV_NO_AUTH").as_deref() == Ok("1");
    let oidc_client = if dev_no_auth {
        warn!(
            "LINGUIST_DEV_NO_AUTH=1 is active: admin console authentication is bypassed for local development"
        );
        None
    } else {
        let admin_sub = std::env::var("LINGUIST_OIDC_ADMIN_SUB").ok();
        let oidc_config = cfg.oidc.validate_for_serve(admin_sub.as_deref())?;
        Some(OidcClient::new(oidc_config)?)
    };
    let pool = db::init_db_pool(&cfg.database).await?;
    let redis_store = RedisStore::connect(&cfg.redis).await?;
    let realtime = RealtimeHub::new();
    realtime.attach_redis(redis_store.clone()).await;
    let script_logs =
        crate::script_logs::ScriptLogSink::spawn(pool.clone(), std::sync::Arc::clone(&realtime));
    let script_logs_shutdown = script_logs.clone();
    let engine = ScriptEngine::new(cfg.script_engine.clone()).with_script_logs(script_logs);
    let catalog_swap = sync::start_with_realtime(
        PgCatalogProvider::new(pool.clone(), secrets.clone(), engine.clone()),
        redis_store.clone(),
        Some(std::sync::Arc::clone(&realtime)),
    )
    .await?;
    let metrics = MetricsCache::new(&cfg.metrics);
    match db::warmup_metrics_cache(&pool, &metrics, cfg.metrics.warmup_days_from_db).await {
        Ok(samples) => info!(samples, "warmed up MetricsCache from PostgreSQL"),
        Err(err) => warn!(error = %err, "failed to warm up MetricsCache from PostgreSQL"),
    }

    let tz_offset = db::timezone_offset_secs(&cfg.ui.timezone);
    let log_writer = LogWriterHandle::spawn_with_realtime(
        pool.clone(),
        cfg.database.clone(),
        tz_offset,
        engine.clone(),
        Some(std::sync::Arc::clone(&realtime)),
    );
    let log_writer_shutdown = log_writer.clone();
    let mcp_log_writer = crate::mcp_gateway::McpLogWriterHandle::spawn(
        pool.clone(),
        cfg.database.clone(),
        tz_offset,
        std::sync::Arc::clone(&realtime),
    );
    let mcp_log_writer_shutdown = mcp_log_writer.clone();
    let realtime_shutdown = std::sync::Arc::clone(&realtime);

    db::log_system_event(
        &pool,
        "gateway_started",
        "info",
        "Linguist gateway started",
        json!({ "host": cfg.server.host, "port": cfg.server.port }),
    )
    .await;

    let mut state = AppState::new(
        cfg.clone(),
        catalog_swap,
        metrics,
        engine,
        Some(pool.clone()),
        Some(log_writer),
    )?
    .with_mcp_log_writer(Some(mcp_log_writer))
    .with_redis(redis_store.clone())
    .with_realtime(realtime);
    if let Some(oidc) = oidc_client {
        state = state.with_oidc(oidc);
    }

    if cfg.mcp.enabled {
        let mcp_runtime = McpRuntime::init(
            cfg.mcp.clone(),
            state.clone(),
            Some(pool),
            Some(secrets),
            redis_store,
            tokio::runtime::Handle::current(),
        )
        .await?;
        let auth_source = mcp_runtime.auth().snapshot().source;
        info!(
            path = %cfg.mcp.normalized_path(),
            redact_secrets = cfg.mcp.redact_secrets,
            ?auth_source,
            "API MCP server enabled (temporary token auth)"
        );
        state = state.with_mcp(Some(std::sync::Arc::new(mcp_runtime)));
    }

    crate::billing::fx::start(&state);
    crate::billing::fx_history::start(&state);
    crate::runtime_metrics::start_sampler(&state);

    let addr_str = format!("{}:{}", cfg.server.host, cfg.server.port);
    let addr: SocketAddr = addr_str
        .parse()
        .with_context(|| format!("invalid bind address '{addr_str}'"))?;
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind TCP listener on {addr}"))?;

    let probes = crate::health::start(&state).await?;
    let app = web::build_router(state);
    info!(%addr, "Linguist gateway & telemetry dashboard listening");
    let graceful_secs = cfg.server.graceful_shutdown_secs.max(1);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            probes.abort();
            realtime_shutdown.shutdown();
        })
        .await
        .context("Axum HTTP server terminated unexpectedly")?;

    info!(
        timeout_secs = graceful_secs,
        "HTTP server drained; flushing telemetry log writer"
    );
    log_writer_shutdown
        .flush_and_shutdown(Duration::from_secs(graceful_secs.min(15)))
        .await;
    mcp_log_writer_shutdown
        .flush_and_shutdown(Duration::from_secs(graceful_secs.min(15)))
        .await;
    script_logs_shutdown
        .flush_and_shutdown(Duration::from_secs(graceful_secs.min(15)))
        .await;

    Ok(())
}

/// Waits for `Ctrl+C` (SIGINT) or `SIGTERM` (on Unix) to initiate graceful shutdown.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            warn!(error = %err, "failed to install Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(err) => {
                warn!(error = %err, "failed to install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => info!("received Ctrl+C; draining active requests"),
        () = terminate => info!("received SIGTERM; draining active requests"),
    }
}

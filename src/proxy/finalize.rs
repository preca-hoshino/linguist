//! Terminal script lifecycle hooks and bounded audit persistence.

use std::sync::Arc;

use axum::body::Body;
use axum::response::Response;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing::warn;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::{CompiledScriptUnit, ScriptContext};
use crate::state::AppState;

/// Per-body stream wrapper that invokes `onFinalize` once delivery completes or disconnects.
struct FinalizeBodyState {
    /// Underlying response body byte stream.
    source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    /// Shared gateway application state.
    state: AppState,
    /// Catalog snapshot captured for this request.
    catalog: Arc<RuntimeCatalog>,
    /// Frozen request context snapshot.
    ctx: ScriptContext,
    /// Number of upstream attempts executed.
    attempt_count: usize,
    /// Final upstream HTTP status code, if any.
    upstream_status: Option<u16>,
    /// Final upstream outcome classification.
    upstream_outcome: String,
    /// Downstream HTTP status code returned to caller.
    downstream_status: u16,
    /// Guards against running `onFinalize` more than once.
    finalized: bool,
}

impl FinalizeBodyState {
    /// Runs `onFinalize` once with the observed `downstream_outcome`.
    async fn finalize(&mut self, downstream_outcome: &str) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        let status = self.downstream_status;
        if let Ok(id) = Uuid::parse_str(&self.ctx.request.uid) {
            self.state.realtime.update_request(id, |item| {
                item.phase = if downstream_outcome == "delivered" && status < 400 {
                    "completed"
                } else {
                    "failed"
                }
                .into();
                item.status_code = Some(status);
                if item.phase == "failed" {
                    item.error_category = Some(
                        if downstream_outcome == "disconnected" {
                            "disconnected"
                        } else {
                            "request_failed"
                        }
                        .into(),
                    );
                }
            });
        }
        match run_finalize_hooks(
            &self.state,
            &self.catalog,
            &self.ctx,
            self.attempt_count,
            self.upstream_status,
            &self.upstream_outcome,
            self.downstream_status,
            downstream_outcome,
        )
        .await
        {
            Ok(audit) => schedule_finalize_audit(&self.state, &self.ctx, &audit),
            Err(err) => {
                warn!(target: "linguist::proxy", request_id = %self.ctx.request.uid, error = %err, "onFinalize script failed");
            }
        }
    }
}

impl Drop for FinalizeBodyState {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        if let Ok(id) = Uuid::parse_str(&self.ctx.request.uid) {
            self.state.realtime.update_request(id, |item| {
                item.phase = "failed".into();
                item.status_code = Some(self.downstream_status);
                item.error_category = Some("disconnected".into());
            });
            crate::health::record_outcome(&self.state, id, &self.ctx.project.id, "disconnected");
        }
        let state = self.state.clone();
        let catalog = Arc::clone(&self.catalog);
        let ctx = self.ctx.clone();
        let attempt_count = self.attempt_count;
        let upstream_status = self.upstream_status;
        let upstream_outcome = self.upstream_outcome.clone();
        let downstream_status = self.downstream_status;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                match run_finalize_hooks(
                    &state,
                    &catalog,
                    &ctx,
                    attempt_count,
                    upstream_status,
                    &upstream_outcome,
                    downstream_status,
                    "disconnected",
                )
                .await
                {
                    Ok(audit) => schedule_finalize_audit(&state, &ctx, &audit),
                    Err(err) => warn!(target: "linguist::proxy", request_id = %ctx.request.uid, error = %err, "onFinalize script failed after client disconnect"),
                }
            });
        }
    }
}

/// Wraps the response body stream so `onFinalize` fires on normal completion or client disconnect.
#[allow(clippy::too_many_arguments)]
pub(super) fn finalize_response_body(
    response: Response,
    state: AppState,
    catalog: Arc<RuntimeCatalog>,
    ctx: ScriptContext,
    attempt_count: usize,
    upstream_status: Option<u16>,
    upstream_outcome: &str,
    downstream_status: u16,
) -> Response {
    let (parts, body) = response.into_parts();
    let source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>> = Box::pin(
        body.into_data_stream()
            .map(|item| item.map_err(std::io::Error::other)),
    );
    let wrapped = stream::unfold(
        FinalizeBodyState {
            source,
            state,
            catalog,
            ctx,
            attempt_count,
            upstream_status,
            upstream_outcome: upstream_outcome.to_string(),
            downstream_status,
            finalized: false,
        },
        |mut wrapped| async move {
            match wrapped.source.next().await {
                Some(Ok(bytes)) => Some((Ok(bytes), wrapped)),
                Some(Err(err)) => {
                    wrapped.finalize("disconnected").await;
                    Some((Err(err), wrapped))
                }
                None => {
                    let outcome = if (200..300).contains(&wrapped.downstream_status) {
                        "delivered"
                    } else {
                        "rejected"
                    };
                    wrapped.finalize(outcome).await;
                    None
                }
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(wrapped))
}

/// Decision returned by `onFinalize` lifecycle hooks.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum FinalizeDecision {
    /// Continue without extra audit fields or with an optional audit map.
    Continue {
        /// Optional audit fields.
        #[serde(default)]
        audit: Map<String, Value>,
    },
    /// Record explicit audit fields in system logs.
    Audit {
        /// Audit fields map.
        fields: Map<String, Value>,
    },
}

/// Schedules bounded finalization audit fields for asynchronous persistence.
pub(super) fn schedule_finalize_audit(state: &AppState, ctx: &ScriptContext, audit: &[Value]) {
    if audit.is_empty() {
        return;
    }
    let Some(pool) = state.db_pool.clone() else {
        warn!(request_id = %ctx.request.uid, "onFinalize audit fields were not persisted: database is unavailable");
        return;
    };
    let details = json!({
        "requestId": ctx.request.uid,
        "routeId": ctx.route.rule_id,
        "audits": audit,
    });
    tokio::spawn(async move {
        crate::db::log_system_event(
            &pool,
            "script_finalize_audit",
            "info",
            "Script lifecycle audit fields",
            details,
        )
        .await;
    });
}

/// Executes terminal route, call-model, and project hooks with a compact final outcome summary.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_finalize_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ctx: &ScriptContext,
    attempt_count: usize,
    upstream_status: Option<u16>,
    upstream_outcome: &str,
    downstream_status: u16,
    downstream_outcome: &str,
) -> anyhow::Result<Vec<Value>> {
    let mut units = finalize_hook_units(catalog, ctx)?;
    let request = json!({
        "requestId": ctx.request.uid,
        "attempt": ctx.request.attempt,
        "isStream": ctx.request.signals.is_stream,
        "project": &ctx.project,
        "callModel": &ctx.call_model,
    });
    let final_context = json!({
        "request": request,
        "route": { "ruleId": ctx.route.rule_id, "attempts": attempt_count },
        "upstream": { "statusCode": upstream_status, "outcome": upstream_outcome },
        "downstream": { "statusCode": downstream_status, "outcome": downstream_outcome },
        "state": &ctx.state,
    });
    let mut audits = Vec::new();
    let mut audit_field_count = 0usize;
    for unit in units.drain(..) {
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onFinalize", &final_context)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onFinalize failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: FinalizeDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onFinalize returned invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        let fields = match decision {
            FinalizeDecision::Continue { audit } => audit,
            FinalizeDecision::Audit { fields } => fields,
        };
        audit_field_count = audit_field_count.saturating_add(fields.len());
        if audit_field_count > 64 {
            anyhow::bail!("onFinalize chain returned more than 64 audit fields");
        }
        if !fields.is_empty() {
            audits.push(json!({ "scriptId": unit.id, "scriptName": unit.name, "fields": fields }));
        }
    }
    if serde_json::to_vec(&audits)?.len() > 16 * 1024 {
        anyhow::bail!("onFinalize chain audit output exceeded 16 KiB");
    }
    Ok(audits)
}

/// Resolves the ordered route, call-model, and project finalize hooks.
fn finalize_hook_units<'a>(
    catalog: &'a RuntimeCatalog,
    ctx: &ScriptContext,
) -> anyhow::Result<Vec<&'a CompiledScriptUnit>> {
    let project = catalog.find_project(&ctx.project.id).ok_or_else(|| {
        anyhow::anyhow!(
            "finalize project '{}' is missing from catalog",
            ctx.project.id
        )
    })?;
    let call_model = project
        .call_models
        .iter()
        .find(|item| item.id == ctx.call_model.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "finalize call model '{}/{}' is missing from catalog",
                ctx.project.id,
                ctx.call_model.id
            )
        })?;
    let route_id = ctx.route.rule_id.as_deref();
    let route = route_id.and_then(|id| catalog.routes.iter().find(|item| item.id == id));
    if route_id.is_some() && route.is_none() {
        anyhow::bail!(
            "finalize route '{}' is missing from catalog",
            route_id.unwrap_or_default()
        );
    }
    let mut units = Vec::new();
    if let Some(route) = route {
        units.extend(
            route
                .compiled
                .units
                .iter()
                .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
        );
    }
    units.extend(
        call_model
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
    );
    units.extend(
        project
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
    );
    Ok(units)
}

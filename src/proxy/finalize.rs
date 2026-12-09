//! Terminal script lifecycle hooks and bounded audit persistence.

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing::warn;

use crate::catalog::RuntimeCatalog;
use crate::models::{CompiledScriptUnit, ScriptContext};
use crate::state::AppState;

/// Decision returned by `onFinalize` lifecycle hooks.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FinalizeDecision {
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

//! Model and provider preparation stages for a single `OpenAI`-compatible upstream attempt.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::catalog::RuntimeCatalog;
use crate::models::{
    ModelConfig, ProviderConfig, RejectDirective, ScriptContext, ScriptStage,
    normalize_model_endpoint_url,
};
use crate::script_engine::ScriptEngine;

use super::{RequestPatch, StageOutcome, validate_error_status};

/// Structured action returned by a per-attempt preparation lifecycle hook.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum PrepareAttemptDecision {
    /// Continue with an optional outbound patch.
    Continue {
        /// Optional request mutation patch.
        #[serde(default)]
        request: Option<RequestPatch>,
        /// Optional attempt state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Explicitly patch only validated request fields.
    PatchRequest {
        /// Request mutation patch.
        patch: RequestPatch,
        /// Optional attempt state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Reject this attempt without triggering fallback.
    Reject {
        /// HTTP status code to return.
        status_code: u16,
        /// Error message to return.
        message: String,
    },
}

/// Clones the Post-Stage-③ snapshot and executes Stages ④ (`model`) and ⑤ (`provider`)
/// cleanly for a specific upstream `(provider, model)` attempt.
///
/// # Errors
/// Returns an error if script execution fails unexpectedly or leaves the URL empty.
pub async fn prepare_attempt_context(
    catalog: &Arc<RuntimeCatalog>,
    snapshot: &ScriptContext,
    attempt: u16,
    provider: &ProviderConfig,
    model: &ModelConfig,
    engine: &ScriptEngine,
) -> Result<StageOutcome<ScriptContext>> {
    let mut ctx = snapshot.clone();
    ctx.request.attempt = attempt;
    ctx.provider = Some(provider.to_provider_info());
    ctx.model = Some(model.to_entity_info());
    ctx.request.inject_stream_options = model.model_type.auto_inject_stream_options();

    let default_base = model
        .compiled
        .meta
        .get("url")
        .and_then(Value::as_str)
        .or_else(|| {
            provider
                .compiled
                .meta
                .get("baseUrl")
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    ctx.request.url = normalize_model_endpoint_url(default_base, model.model_type);

    let upstream_model = model
        .compiled
        .meta
        .get("upstreamModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&model.slug);
    ctx.request.body.insert(
        "model".to_string(),
        Value::String(upstream_model.to_string()),
    );
    ctx.stage = ScriptStage::Model;

    let (ctx, decision) = run_prepare_attempt_hooks(catalog, engine, provider, model, ctx).await?;
    let ctx = match decision {
        None | Some(PrepareAttemptExit::Continue) => ctx,
        Some(PrepareAttemptExit::Rejected(reject)) => return Ok(StageOutcome::Rejected(reject)),
    };

    if ctx.request.url.trim().is_empty() {
        return Err(anyhow!(
            "Stage ④/⑤ left outbound request URL empty for {}/{} (set meta.url or provider meta.baseUrl)",
            provider.id,
            model.id
        ));
    }

    Ok(StageOutcome::Ready(ctx))
}

/// Outcome from per-attempt `onPrepareAttempt` hooks.
enum PrepareAttemptExit {
    /// Proceed with upstream attempt.
    Continue,
    /// Abort attempt with an explicit rejection.
    Rejected(RejectDirective),
}

/// Applies validated header patches for `onPrepareAttempt`, allowing custom headers while blocking
/// hop-by-hop and host-bound credential headers.
fn apply_attempt_headers(
    ctx: &mut ScriptContext,
    headers_view: &mut BTreeMap<String, String>,
    patch: BTreeMap<String, Option<String>>,
) -> Result<()> {
    for (name, value) in patch {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            bail!("header name must not be empty");
        }
        if matches!(
            lower.as_str(),
            "host"
                | "connection"
                | "transfer-encoding"
                | "content-length"
                | "upgrade"
                | "te"
                | "trailer"
                | "keep-alive"
                | "proxy-authorization"
                | "cookie"
                | "authorization"
        ) {
            bail!("onPrepareAttempt cannot modify protected header '{name}'");
        }
        axum::http::HeaderName::try_from(lower.as_str())
            .map_err(|_| anyhow!("invalid outbound header name '{name}'"))?;
        if let Some(value) = value {
            axum::http::HeaderValue::try_from(value.as_str())
                .map_err(|_| anyhow!("invalid outbound header value for '{name}'"))?;
            ctx.request.headers.insert(lower.clone(), value.clone());
            headers_view.insert(lower, value);
        } else {
            ctx.request.headers.remove(&lower);
            headers_view.remove(&lower);
        }
    }
    Ok(())
}

/// Applies a `RequestPatch` during `onPrepareAttempt`.
fn apply_attempt_patch(
    ctx: &mut ScriptContext,
    headers_view: &mut BTreeMap<String, String>,
    patch: RequestPatch,
) -> Result<()> {
    if let Some(body) = patch.body {
        for (key, value) in body {
            if value.is_null() {
                ctx.request.body.remove(&key);
            } else {
                ctx.request.body.insert(key, value);
            }
        }
    }
    if let Some(headers) = patch.headers {
        apply_attempt_headers(ctx, headers_view, headers)?;
    }
    if let Some(timeout_ms) = patch.timeout_ms {
        if timeout_ms == 0 {
            bail!("timeoutMs must be greater than zero");
        }
        ctx.request.timeout_ms = Some(
            ctx.request
                .timeout_ms
                .map_or(timeout_ms, |current| current.min(timeout_ms)),
        );
    }
    Ok(())
}

/// Executes `onPrepareAttempt` hooks (`model` -> `provider`) for one candidate attempt.
#[allow(clippy::too_many_lines)]
async fn run_prepare_attempt_hooks(
    catalog: &RuntimeCatalog,
    engine: &ScriptEngine,
    provider: &ProviderConfig,
    model: &ModelConfig,
    mut ctx: ScriptContext,
) -> Result<(ScriptContext, Option<PrepareAttemptExit>)> {
    let mut headers = ctx.request.headers.clone();
    for (scope, entity) in [("model", &model.compiled), ("provider", &provider.compiled)] {
        for unit in entity
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onPrepareAttempt"))
        {
            ctx.stage = if scope == "model" {
                ScriptStage::Model
            } else {
                ScriptStage::Provider
            };
            let provider_info = provider.to_entity_info();
            let model_info = model.to_entity_info();
            let upstream_model = ctx
                .request
                .body
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(&model.slug);
            let context = json!({
                "request": {
                    "requestId": ctx.request.uid,
                    "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                    "attempt": ctx.request.attempt,
                    "modelType": ctx.request.model_type.as_str(),
                    "url": &ctx.request.url,
                    "isStream": ctx.request.signals.is_stream,
                    "project": &ctx.project,
                    "callModel": &ctx.call_model,
                    "body": &ctx.request.body,
                    "headers": &headers,
                },
                "route": {
                    "ruleId": ctx.route.rule_id,
                    "target": {"providerId": provider.id, "modelId": model.id, "maxAttempts": ctx.route.target.as_ref().map_or(1, |target| target.max_attempts)},
                    "attempt": ctx.request.attempt,
                },
                "provider": {"id": provider_info.id, "slug": provider_info.slug, "name": provider_info.name, "icon": provider_info.icon, "tags": provider_info.tags, "meta": provider_info.meta, "credentialRef": provider.id},
                "model": {"id": model_info.id, "slug": model_info.slug, "name": model_info.name, "icon": model_info.icon, "modelType": model.model_type.as_str(), "tags": model_info.tags, "meta": model_info.meta, "upstreamModel": upstream_model},
                "state": &ctx.state,
            });
            let output = engine
                .execute_lifecycle_hook(unit, "onPrepareAttempt", &context)
                .await
                .with_context(|| {
                    format!(
                        "{scope} '{}' script '{}' ('{}') hook onPrepareAttempt failed",
                        if scope == "model" {
                            &model.id
                        } else {
                            &provider.id
                        },
                        unit.name,
                        unit.id
                    )
                })?;
            let Some(output) = output else { continue };
            let decision: PrepareAttemptDecision =
                serde_json::from_value(output).with_context(|| {
                    format!(
                        "{scope} script '{}' ('{}') hook onPrepareAttempt returned invalid action",
                        unit.name, unit.id
                    )
                })?;
            match decision {
                PrepareAttemptDecision::Continue {
                    request,
                    state_patch,
                } => {
                    if let Some(patch) = request {
                        apply_attempt_patch(&mut ctx, &mut headers, patch).with_context(|| {
                            format!(
                                "{scope} script '{}' ('{}') hook onPrepareAttempt request patch is invalid",
                                unit.name, unit.id
                            )
                        })?;
                    }
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                }
                PrepareAttemptDecision::PatchRequest { patch, state_patch } => {
                    apply_attempt_patch(&mut ctx, &mut headers, patch).with_context(|| {
                        format!(
                            "{scope} script '{}' ('{}') hook onPrepareAttempt request patch is invalid",
                            unit.name, unit.id
                        )
                    })?;
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                }
                PrepareAttemptDecision::Reject {
                    status_code,
                    message,
                } => {
                    validate_error_status(status_code).with_context(|| {
                        format!(
                            "{scope} script '{}' ('{}') hook onPrepareAttempt reject action is invalid",
                            unit.name, unit.id
                        )
                    })?;
                    return Ok((
                        ctx,
                        Some(PrepareAttemptExit::Rejected(RejectDirective {
                            status_code,
                            message,
                        })),
                    ));
                }
            }
        }
    }
    ctx.request.headers = headers;
    ctx.stage = ScriptStage::Provider;
    if ctx.request.url.trim().is_empty() {
        bail!(
            "onPrepareAttempt left the registered upstream URL empty for {}/{}",
            provider.id,
            model.id
        );
    }
    let _ = catalog;
    Ok((ctx, Some(PrepareAttemptExit::Continue)))
}

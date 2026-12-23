//! Gateway response lifecycle hooks, error decisions, and sanitized upstream context.

use std::collections::BTreeMap;

use axum::Json;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::headers::is_protected_response_header;
use crate::catalog::RuntimeCatalog;
use crate::models::{CompiledScriptUnit, ModelType, ScriptContext};
use crate::state::AppState;

/// Structured action returned by an upstream failure hook before downstream commitment.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum UpstreamErrorDecision {
    /// Proceed with default gateway error handling / configured retry codes.
    Continue,
    /// Pass the upstream error through without retrying fallback candidates.
    PassThrough,
    /// Advance to the next planned fallback candidate if one remains.
    NextCandidate,
    /// Return a normalized JSON error response to the caller.
    NormalizeError {
        /// HTTP status code (`400..=599`).
        status_code: u16,
        /// JSON error payload.
        body: Value,
    },
    /// Return a valid empty chat completion to conclude the caller's turn (`chat` only).
    EmptyCompletion,
}

/// Executes scoped upstream-error hooks and validates their structured terminal action.
pub(super) async fn run_upstream_error_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ctx: &ScriptContext,
    error: Value,
) -> anyhow::Result<Option<UpstreamErrorDecision>> {
    let units = response_hook_units(catalog, ctx, "onUpstreamError")?;
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "modelType": ctx.request.model_type.as_str(),
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "error": error,
            "attemptState": &ctx.state,
            "downstream": { "committed": false, "statusCode": null },
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onUpstreamError", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onUpstreamError failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: UpstreamErrorDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onUpstreamError returned invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        if let UpstreamErrorDecision::NormalizeError { status_code, .. } = &decision
            && !(400..=599).contains(status_code)
        {
            anyhow::bail!(
                "script '{}' ('{}'), hook onUpstreamError normalizeError statusCode must be 400..=599",
                unit.name,
                unit.id
            );
        }
        if matches!(decision, UpstreamErrorDecision::EmptyCompletion)
            && ctx.request.model_type != ModelType::Chat
        {
            anyhow::bail!(
                "script '{}' ('{}'), hook onUpstreamError emptyCompletion is only valid for 'chat' requests (got '{}')",
                unit.name,
                unit.id,
                ctx.request.model_type.as_str()
            );
        }
        return Ok(Some(decision));
    }
    Ok(None)
}

/// Formats a valid empty `OpenAI` completion requested by an upstream-error action.
pub(super) fn empty_completion_response(ctx: &ScriptContext) -> Response {
    if ctx.request.signals.is_stream {
        let body = format!(
            "data: {{\"id\":\"{}\",\"object\":\"chat.completion.chunk\",\"model\":{},\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n",
            ctx.request.uid,
            serde_json::to_string(&ctx.call_model.id).unwrap_or_else(|_| "\"unknown\"".to_string())
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        return (StatusCode::OK, headers, body).into_response();
    }
    Json(json!({
        "id": ctx.request.uid.clone(),
        "object": "chat.completion",
        "model": ctx.call_model.id,
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": "" }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 }
    })).into_response()
}

/// Structured response-header action returned before downstream commitment.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum ResponseHeadersDecision {
    /// Continue with default pass-through buffering.
    Continue {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Configure permitted response headers and buffering mode.
    ConfigureResponse {
        /// Header additions/removals (`null` removes a header).
        #[serde(default)]
        headers: BTreeMap<String, Option<String>>,
        /// Buffering mode (`none`, `prefix`, or `whole`).
        buffer: String,
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Validates sync response-header actions and collects permitted header edits and state.
pub(super) async fn apply_response_headers(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    units: Vec<&CompiledScriptUnit>,
    mut headers: HeaderMap,
) -> anyhow::Result<(HeaderMap, Map<String, Value>, String)> {
    let mut response_state = Map::new();
    let mut buffer_mode = "none".to_string();
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "modelType": ctx.request.model_type.as_str(),
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "upstream": upstream,
            "attemptState": &ctx.state,
            "state": &response_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onResponseHeaders", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onResponseHeaders failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: ResponseHeadersDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onResponseHeaders returned an invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        match decision {
            ResponseHeadersDecision::Continue { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
            ResponseHeadersDecision::ConfigureResponse {
                headers: patch,
                buffer,
                state_patch,
            } => {
                if buffer == "whole" || (buffer == "prefix" && buffer_mode == "none") {
                    buffer_mode.clone_from(&buffer);
                }
                if !matches!(buffer.as_str(), "none" | "prefix" | "whole") {
                    anyhow::bail!(
                        "script '{}' ('{}'), hook onResponseHeaders returned unknown buffer mode '{buffer}'",
                        unit.name,
                        unit.id
                    );
                }
                for (name, value) in patch {
                    let header_name = HeaderName::try_from(name.as_str()).map_err(|err| {
                        anyhow::anyhow!(
                            "script '{}' ('{}'), hook onResponseHeaders supplied invalid header name: {err}",
                            unit.name,
                            unit.id
                        )
                    })?;
                    if is_protected_response_header(&header_name) {
                        anyhow::bail!(
                            "script '{}' ('{}'), hook onResponseHeaders cannot modify protected header '{}'",
                            unit.name,
                            unit.id,
                            header_name
                        );
                    }
                    match value {
                        Some(value) => {
                            let header_value = HeaderValue::from_str(&value).map_err(|err| {
                                anyhow::anyhow!(
                                    "script '{}' ('{}'), hook onResponseHeaders supplied invalid value for '{}': {err}",
                                    unit.name,
                                    unit.id,
                                    header_name
                                )
                            })?;
                            headers.insert(header_name, header_value);
                        }
                        None => {
                            headers.remove(header_name);
                        }
                    }
                }
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
        }
    }
    Ok((headers, response_state, buffer_mode))
}

/// Structured response transformation action returned by `onResponse`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum ResponseDecision {
    /// Keep the JSON response unchanged, optionally updating response state.
    Continue {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace the non-streaming JSON response payload.
    ReplaceJson {
        /// Replacement JSON response body.
        body: Value,
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Executes an ordered `onResponse` hook chain over a buffered JSON body.
pub(super) async fn apply_response_hooks(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    original_json: Value,
    mut response_state: Map<String, Value>,
    units: Vec<&CompiledScriptUnit>,
) -> anyhow::Result<Value> {
    let mut body = original_json;
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "modelType": ctx.request.model_type.as_str(),
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "upstream": upstream,
            "originalJson": &body,
            "attemptState": &ctx.state,
            "responseState": &response_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onResponse", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onResponse failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: ResponseDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onResponse returned an invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        match decision {
            ResponseDecision::Continue { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
            ResponseDecision::ReplaceJson {
                body: replacement,
                state_patch,
            } => {
                body = replacement;
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
        }
    }
    Ok(body)
}

/// Resolves hooks in the required provider, supply model, route, call-model, project order.
pub(super) fn response_hook_units<'a>(
    catalog: &'a RuntimeCatalog,
    ctx: &ScriptContext,
    hook_name: &str,
) -> anyhow::Result<Vec<&'a CompiledScriptUnit>> {
    let mut units = Vec::new();
    let Some(provider) = ctx.provider.as_ref() else {
        anyhow::bail!("response hook context is missing provider")
    };
    let Some(model) = ctx.model.as_ref() else {
        anyhow::bail!("response hook context is missing model")
    };
    let provider_cfg = catalog.find_provider(&provider.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response provider '{}' is missing from catalog",
            provider.id
        )
    })?;
    let (_, model_cfg) = catalog.find_model(&provider.id, &model.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response model '{}/{}' is missing from catalog",
            provider.id,
            model.id
        )
    })?;
    for chain in [&provider_cfg.compiled, &model_cfg.compiled] {
        units.extend(
            chain
                .units
                .iter()
                .filter(|unit| unit.hooks.iter().any(|hook| hook == hook_name)),
        );
    }
    if ctx.project.id == "system" {
        return Ok(units);
    }
    let project = catalog.find_project(&ctx.project.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response project '{}' is missing from catalog",
            ctx.project.id
        )
    })?;
    let call_model = project
        .call_models
        .iter()
        .find(|item| item.id == ctx.call_model.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "response call model '{}/{}' is missing from catalog",
                ctx.project.id,
                ctx.call_model.id
            )
        })?;
    let route = catalog
        .routes
        .iter()
        .find(|item| item.id == ctx.route.rule_id.as_deref().unwrap_or_default())
        .ok_or_else(|| anyhow::anyhow!("selected response route is missing from catalog"))?;
    for chain in [&route.compiled, &call_model.compiled, &project.compiled] {
        units.extend(
            chain
                .units
                .iter()
                .filter(|unit| unit.hooks.iter().any(|hook| hook == hook_name)),
        );
    }
    Ok(units)
}

/// Reads upstream response metadata while filtering credentials and cookies.
pub(super) fn sanitized_upstream_context(
    status: StatusCode,
    content_type: Option<&str>,
    headers: &HeaderMap,
) -> Value {
    let safe_headers: BTreeMap<_, _> = headers
        .iter()
        .filter_map(|(name, value)| {
            let key = name.as_str().to_ascii_lowercase();
            if matches!(
                key.as_str(),
                "authorization"
                    | "cookie"
                    | "set-cookie"
                    | "proxy-authorization"
                    | "www-authenticate"
                    | "proxy-authenticate"
                    | "x-api-key"
            ) {
                return None;
            }
            value.to_str().ok().map(|value| (key, value.to_string()))
        })
        .collect();
    json!({
        "statusCode": status.as_u16(),
        "protocol": "http",
        "headers": safe_headers,
        "contentType": content_type,
    })
}

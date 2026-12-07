//! Five-stage ordered multi-script outbound routing pipeline and Post-Stage-③ snapshot isolation.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::metrics_cache::MetricsCache;
use crate::models::{
    ModelConfig, ProviderConfig, RejectDirective, RequestState, RouteEndpoint, RouteState,
    ScriptContext, ScriptStage, extract_request_signals, normalize_chat_completions_url,
};
use crate::script_engine::ScriptEngine;

/// Local response requested by an authenticated `onIngress` hook.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalResponse {
    /// HTTP status returned without contacting an upstream.
    pub status_code: u16,
    /// Optional response headers.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// JSON response body.
    pub body: Value,
}

/// Outcome of authenticated ingress policy evaluation.
#[derive(Debug, Clone)]
pub enum IngressExit {
    /// Continue to route selection.
    Continue,
    /// Reject with a structured client error.
    Rejected(RejectDirective),
    /// Respond locally without calling an upstream.
    RespondLocal(LocalResponse),
}

/// Project-level and call-model lifecycle restrictions, always monotonically narrowing candidates.
/// Narrowed project and call-model constraints accumulated during `onIngress`.
#[derive(Debug, Clone, Default)]
struct IngressConstraints {
    /// Providers which remain eligible for this request.
    allowed_provider_ids: Option<Vec<String>>,
    /// Upper bound on the total attempts across every endpoint.
    max_attempts: Option<u8>,
}

/// Optional constraint narrowing returned by `onIngress`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IngressConstraintPatch {
    /// Allowed provider IDs subset.
    #[serde(default)]
    allowed_provider_ids: Option<Vec<String>>,
    /// Maximum total attempts across endpoints.
    #[serde(default)]
    max_attempts: Option<u8>,
}

/// Outbound request mutation patch returned by `onIngress` or `onPrepareAttempt`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RequestPatch {
    /// Header additions/removals (`null` removes a header).
    #[serde(default)]
    headers: Option<BTreeMap<String, Option<String>>>,
    /// Body field additions/updates (`null` removes a field).
    #[serde(default)]
    body: Option<Map<String, Value>>,
    /// Tightened upstream timeout in milliseconds.
    #[serde(default)]
    timeout_ms: Option<u64>,
}

/// Structured action returned by an ingress lifecycle hook.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum IngressDecision {
    /// Continue with optional request and policy patches.
    Continue {
        /// Optional request mutation patch.
        #[serde(default)]
        request: Option<RequestPatch>,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
        /// Optional routing constraints narrowing.
        #[serde(default)]
        constraints: Option<IngressConstraintPatch>,
    },
    /// Reject the request with an explicit HTTP error.
    Reject {
        /// HTTP status code to return.
        status_code: u16,
        /// Error message to return.
        message: String,
    },
    /// Return an authenticated local JSON response without contacting an upstream.
    RespondLocal {
        /// HTTP status code to return.
        status_code: u16,
        /// Optional response headers.
        #[serde(default)]
        headers: BTreeMap<String, String>,
        /// JSON response body.
        body: Value,
    },
}

/// Structured action returned by a per-attempt preparation lifecycle hook.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum PrepareAttemptDecision {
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

/// Structured action returned by a route-selection hook.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum RouteDecision {
    /// Continue to another script in this route rule.
    Continue {
        /// Optional route state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Stop evaluating this route rule and proceed to the next enabled rule.
    Skip {
        /// Optional route state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Select and freeze the primary and fallback endpoint list.
    SelectRoute {
        /// Primary upstream endpoint.
        target: RouteEndpoint,
        /// Ordered fallback endpoints.
        #[serde(default)]
        fallbacks: Vec<RouteEndpoint>,
        /// Optional route state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Reject with an explicit HTTP error.
    Reject {
        /// HTTP status code to return.
        status_code: u16,
        /// Error message to return.
        message: String,
    },
}

/// Prepared routing plan after running Stages ① -> ③.
#[derive(Debug, Clone)]
pub struct RoutingPlan {
    /// Consume-side project display name.
    pub project_name: String,
    /// Consume-side call model display name.
    pub call_model_name: String,
    /// Ordered list of upstream targets: `[primary, fallback1, fallback2, ...]`.
    pub endpoints: Vec<RouteEndpoint>,
    /// Immutable Post-Stage-③ context snapshot cloned before each attempt's Stages ④ & ⑤.
    pub snapshot_ctx: ScriptContext,
    /// Optional authenticated local response; no upstream is contacted when present.
    pub local_response: Option<LocalResponse>,
}

/// Outcome returned by Stages ①..③ or ④..⑤ preparation.
#[derive(Debug, Clone)]
pub enum StageOutcome<T> {
    /// Proceed with the prepared value.
    Ready(T),
    /// Reject the request immediately with HTTP status code and message.
    Rejected(RejectDirective),
}

/// Runs Stages ① (`project`), ② (`callModel`), and ③ (ordered `routes[]`) to produce a
/// `RoutingPlan` containing the ordered endpoints and the Post-Stage-③ snapshot.
///
/// # Errors
/// Returns an error if script execution fails unexpectedly.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn run_routing_stages(
    catalog: &Arc<RuntimeCatalog>,
    metrics: &MetricsCache,
    engine: &ScriptEngine,
    request_uid: Uuid,
    project_id: &str,
    requested_model: &str,
    incoming_body: Map<String, Value>,
    incoming_headers: BTreeMap<String, String>,
) -> Result<StageOutcome<RoutingPlan>> {
    let Some((project, call_model)) =
        catalog.resolve_project_and_call_model(project_id, requested_model)
    else {
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 404,
            message: format!(
                "Project '{project_id}' or call model '{requested_model}' is not configured or disabled"
            ),
        }));
    };

    let candidates = catalog.build_all_candidates(|pid, mid| metrics.get_metrics(pid, mid));
    let signals = extract_request_signals(&incoming_body);
    let mut headers = BTreeMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());

    let ctx = ScriptContext {
        stage: ScriptStage::Project,
        project: project.to_entity_info(),
        call_model: call_model.to_entity_info(),
        route_info: None,
        provider: None,
        model: None,
        route: RouteState {
            rule_id: None,
            candidates,
            target: None,
            fallbacks: Vec::new(),
            continue_routing: false,
            rewrite_response_model: false,
        },
        request: RequestState {
            uid: request_uid.to_string(),
            attempt: 1,
            url: String::new(),
            headers,
            body: incoming_body,
            inject_stream_options: true,
            timeout_ms: None,
            retry_status_codes: None,
            signals,
        },
        state: Map::new(),
        reject: None,
    };

    let (ctx, constraints, ingress_exit) = run_ingress_hooks(
        catalog,
        engine,
        project,
        call_model,
        request_uid,
        incoming_headers,
        ctx,
    )
    .await?;
    match ingress_exit {
        IngressExit::Continue => {}
        IngressExit::Rejected(reject) => return Ok(StageOutcome::Rejected(reject)),
        IngressExit::RespondLocal(response) => {
            return Ok(StageOutcome::Ready(RoutingPlan {
                project_name: project.name.clone(),
                call_model_name: call_model.name.clone(),
                endpoints: Vec::new(),
                snapshot_ctx: ctx,
                local_response: Some(response),
            }));
        }
    }

    let route_result =
        run_route_hooks(catalog, engine, project, call_model, ctx, &constraints).await;
    let (ctx, selected_rule) = match route_result {
        Ok(result) => result,
        Err(RouteHookError::Rejected(reject)) => return Ok(StageOutcome::Rejected(reject)),
        Err(RouteHookError::Failed(error)) => return Err(error),
    };
    let Some((rule_id, target, fallbacks)) = selected_rule else {
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 404,
            message: format!(
                "No enabled route selected a target model for '{project_id}/{requested_model}'"
            ),
        }));
    };

    let mut ctx = ctx;
    ctx.route.rule_id = Some(rule_id);
    ctx.route.target = Some(target.clone());
    ctx.route.fallbacks.clone_from(&fallbacks);

    let mut endpoints = Vec::with_capacity(1 + fallbacks.len());
    for endpoint in std::iter::once(&target).chain(&fallbacks) {
        endpoints.extend(std::iter::repeat_n(
            endpoint.clone(),
            usize::from(endpoint.max_attempts),
        ));
    }

    Ok(StageOutcome::Ready(RoutingPlan {
        project_name: project.name.clone(),
        call_model_name: call_model.name.clone(),
        endpoints,
        snapshot_ctx: ctx,
        local_response: None,
    }))
}

/// Executes `onIngress` hooks across project and call-model scopes.
#[allow(clippy::too_many_lines)]
async fn run_ingress_hooks(
    catalog: &RuntimeCatalog,
    engine: &ScriptEngine,
    project: &crate::models::ProjectConfig,
    call_model: &crate::models::CallModelConfig,
    request_uid: Uuid,
    incoming_headers: BTreeMap<String, String>,
    mut ctx: ScriptContext,
) -> Result<(ScriptContext, IngressConstraints, IngressExit)> {
    let mut constraints = IngressConstraints::default();
    let mut ingress_headers = incoming_headers;
    for (scope, entity_id, units) in [
        (
            "project",
            project.id.as_str(),
            project.compiled.units.as_slice(),
        ),
        (
            "callModel",
            call_model.id.as_str(),
            call_model.compiled.units.as_slice(),
        ),
    ] {
        for unit in units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onIngress"))
        {
            let context = json!({
                "request": {
                    "requestId": request_uid.to_string(),
                    "attempt": 1,
                    "isStream": ctx.request.signals.is_stream,
                    "project": project.to_entity_info(),
                    "callModel": call_model.to_entity_info(),
                    "method": "POST",
                    "path": format!("/model/{}/v1/chat/completions", project.slug),
                    "headers": &ingress_headers,
                    "body": &ctx.request.body,
                },
                "constraints": {
                    "allowedProviderIds": &constraints.allowed_provider_ids,
                    "maxAttempts": constraints.max_attempts,
                    "state": &ctx.state,
                }
            });
            let output = engine
                .execute_lifecycle_hook(unit, "onIngress", &context)
                .await
                .with_context(|| {
                    format!(
                        "{scope} '{entity_id}', script '{}' ('{}'), hook onIngress failed",
                        unit.name, unit.id
                    )
                })?;
            let Some(output) = output else { continue };
            let decision: IngressDecision = serde_json::from_value(output)
                .with_context(|| format!("{scope} '{entity_id}', script '{}' ('{}'), hook onIngress returned an invalid action", unit.name, unit.id))?;
            match decision {
                IngressDecision::Continue {
                    request,
                    state_patch,
                    constraints: patch,
                } => {
                    if let Some(patch) = request {
                        apply_request_patch(&mut ctx, &mut ingress_headers, patch)
                            .with_context(|| format!("{scope} '{}', script '{}' ('{}'), hook onIngress request patch is invalid", entity_id, unit.name, unit.id))?;
                    }
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                    if let Some(patch) = patch {
                        apply_ingress_constraints(catalog, &mut constraints, patch)
                            .with_context(|| format!("{scope} '{}', script '{}' ('{}'), hook onIngress constraints are invalid", entity_id, unit.name, unit.id))?;
                    }
                }
                IngressDecision::Reject {
                    status_code,
                    message,
                } => {
                    validate_error_status(status_code).with_context(|| format!("{scope} '{}', script '{}' ('{}'), hook onIngress reject action is invalid", entity_id, unit.name, unit.id))?;
                    return Ok((
                        ctx,
                        constraints,
                        IngressExit::Rejected(RejectDirective {
                            status_code,
                            message,
                        }),
                    ));
                }
                IngressDecision::RespondLocal {
                    status_code,
                    headers,
                    body,
                } => {
                    validate_response_status(status_code).with_context(|| format!("{scope} '{}', script '{}' ('{}'), hook onIngress respondLocal action is invalid", entity_id, unit.name, unit.id))?;
                    validate_response_headers(&headers).with_context(|| format!("{scope} '{}', script '{}' ('{}'), hook onIngress local response headers are invalid", entity_id, unit.name, unit.id))?;
                    return Ok((
                        ctx,
                        constraints,
                        IngressExit::RespondLocal(LocalResponse {
                            status_code,
                            headers,
                            body,
                        }),
                    ));
                }
            }
        }
    }
    ctx.request.signals = extract_request_signals(&ctx.request.body);
    Ok((ctx, constraints, IngressExit::Continue))
}

/// Applies a validated request header, body, and timeout patch (`null` removes keys).
fn apply_request_patch(
    ctx: &mut ScriptContext,
    ingress_headers: &mut BTreeMap<String, String>,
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
        for (name, value) in headers {
            let lower = name.to_ascii_lowercase();
            if !lower.starts_with("x-") && lower != "content-type" && lower != "accept" {
                bail!(
                    "ingress may patch only x-*, content-type, and accept headers (got '{name}')"
                );
            }
            if let Some(value) = value {
                ctx.request.headers.insert(lower.clone(), value.clone());
                ingress_headers.insert(lower, value);
            } else {
                ctx.request.headers.remove(&lower);
                ingress_headers.remove(&lower);
            }
        }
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

/// Monotonically narrows allowed providers and attempt budget from `onIngress`.
fn apply_ingress_constraints(
    catalog: &RuntimeCatalog,
    current: &mut IngressConstraints,
    patch: IngressConstraintPatch,
) -> Result<()> {
    if let Some(allowed) = patch.allowed_provider_ids {
        for id in &allowed {
            if catalog
                .find_provider(id)
                .is_none_or(|provider| !provider.enabled)
            {
                bail!("allowedProviderIds contains unknown or disabled provider '{id}'");
            }
        }
        if let Some(existing) = &current.allowed_provider_ids {
            let outside: Vec<_> = allowed
                .iter()
                .filter(|id| !existing.contains(id))
                .cloned()
                .collect();
            if !outside.is_empty() {
                bail!(
                    "allowedProviderIds cannot widen an earlier restriction: {}",
                    outside.join(", ")
                );
            }
        }
        let mut unique = Vec::new();
        for id in allowed {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        current.allowed_provider_ids = Some(unique);
    }
    if let Some(max_attempts) = patch.max_attempts {
        if !(1..=5).contains(&max_attempts) {
            bail!("maxAttempts must be between 1 and 5");
        }
        if current
            .max_attempts
            .is_some_and(|existing| max_attempts > existing)
        {
            bail!("maxAttempts cannot widen an earlier restriction");
        }
        current.max_attempts = Some(max_attempts);
    }
    Ok(())
}

/// Validates an HTTP rejection status code (`400..=599`).
fn validate_error_status(status: u16) -> Result<()> {
    if (400..=599).contains(&status) {
        Ok(())
    } else {
        bail!("reject statusCode must be 400..599")
    }
}

/// Validates local response headers against gateway-controlled headers.
fn validate_response_headers(headers: &BTreeMap<String, String>) -> Result<()> {
    for (name, value) in headers {
        let parsed = axum::http::HeaderName::try_from(name.as_str())
            .map_err(|_| anyhow!("invalid response header name '{name}'"))?;
        if matches!(
            parsed.as_str(),
            "connection"
                | "transfer-encoding"
                | "content-length"
                | "set-cookie"
                | "www-authenticate"
                | "proxy-authenticate"
        ) {
            bail!(
                "response header '{}' is controlled by the gateway",
                parsed.as_str()
            );
        }
        axum::http::HeaderValue::try_from(value.as_str())
            .map_err(|_| anyhow!("invalid response header value for '{}'", parsed.as_str()))?;
    }
    Ok(())
}

/// Validates a local HTTP response status code (`200..=599`).
fn validate_response_status(status: u16) -> Result<()> {
    if (200..=599).contains(&status) {
        Ok(())
    } else {
        bail!("response statusCode must be 200..599")
    }
}

/// Control flow outcome from evaluating `onRoute` rules.
enum RouteHookError {
    /// Route explicitly rejected the request.
    Rejected(RejectDirective),
    /// Route execution failed unexpectedly.
    Failed(anyhow::Error),
}

/// Executes enabled `onRoute` rules in position order until one selects a route or rejects.
#[allow(clippy::too_many_lines)]
async fn run_route_hooks(
    catalog: &RuntimeCatalog,
    engine: &ScriptEngine,
    project: &crate::models::ProjectConfig,
    call_model: &crate::models::CallModelConfig,
    mut ctx: ScriptContext,
    constraints: &IngressConstraints,
) -> std::result::Result<
    (
        ScriptContext,
        Option<(String, RouteEndpoint, Vec<RouteEndpoint>)>,
    ),
    RouteHookError,
> {
    let candidates: Vec<_> = ctx
        .route
        .candidates
        .iter()
        .filter(|candidate| {
            constraints
                .allowed_provider_ids
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&candidate.provider.id))
        })
        .collect();
    let mut selected = None;
    for rule in catalog.routes.iter().filter(|rule| rule.enabled) {
        let mut skip_rule = false;
        for unit in rule
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onRoute"))
        {
            let context = json!({
                "request": {
                    "requestId": ctx.request.uid,
                    "attempt": 1,
                    "isStream": ctx.request.signals.is_stream,
                    "project": project.to_entity_info(),
                    "callModel": call_model.to_entity_info(),
                    "body": &ctx.request.body,
                },
                "candidates": &candidates,
                "constraints": {
                    "allowedProviderIds": &constraints.allowed_provider_ids,
                    "maxAttempts": constraints.max_attempts,
                },
                "state": &ctx.state,
            });
            let output = engine
                .execute_lifecycle_hook(unit, "onRoute", &context)
                .await
                .with_context(|| {
                    format!(
                        "route '{}' ('{}'), script '{}' ('{}'), hook onRoute failed",
                        rule.name, rule.id, unit.name, unit.id
                    )
                })
                .map_err(RouteHookError::Failed)?;
            let Some(output) = output else { continue };
            let decision: RouteDecision = serde_json::from_value(output)
                .with_context(|| format!("route '{}' ('{}'), script '{}' ('{}'), hook onRoute returned an invalid action", rule.name, rule.id, unit.name, unit.id))
                .map_err(RouteHookError::Failed)?;
            match decision {
                RouteDecision::Continue { state_patch } => {
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                }
                RouteDecision::Skip { state_patch } => {
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                    skip_rule = true;
                    break;
                }
                RouteDecision::SelectRoute {
                    target,
                    fallbacks,
                    state_patch,
                } => {
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                    validate_route_selection(catalog, &candidates, &target, &fallbacks, constraints)
                        .with_context(|| format!("route '{}' ('{}'), script '{}' ('{}'), hook onRoute selected an invalid route", rule.name, rule.id, unit.name, unit.id))
                        .map_err(RouteHookError::Failed)?;
                    selected = Some((rule.id.clone(), target, fallbacks));
                    break;
                }
                RouteDecision::Reject {
                    status_code,
                    message,
                } => {
                    validate_error_status(status_code).with_context(|| format!("route '{}' ('{}'), script '{}' ('{}'), hook onRoute reject action is invalid", rule.name, rule.id, unit.name, unit.id)).map_err(RouteHookError::Failed)?;
                    return Err(RouteHookError::Rejected(RejectDirective {
                        status_code,
                        message,
                    }));
                }
            }
            if selected.is_some() {
                break;
            }
        }
        if selected.is_some() {
            break;
        }
        let _ = skip_rule;
    }
    if let Some((_, ref target, ref fallbacks)) = selected {
        ctx.route.candidates.retain(|candidate| {
            constraints
                .allowed_provider_ids
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&candidate.provider.id))
        });
        ctx.route.target = Some(target.clone());
        ctx.route.fallbacks.clone_from(fallbacks);
        ctx.route.rewrite_response_model = true;
    }
    Ok((ctx, selected))
}

/// Validates selected primary and fallback route endpoints against ingress constraints.
fn validate_route_selection(
    catalog: &RuntimeCatalog,
    candidates: &[&crate::models::CandidateItem],
    target: &RouteEndpoint,
    fallbacks: &[RouteEndpoint],
    constraints: &IngressConstraints,
) -> Result<()> {
    let mut seen = Vec::new();
    for endpoint in std::iter::once(target).chain(fallbacks) {
        if !(1..=5).contains(&endpoint.max_attempts) {
            bail!("maxAttempts must be between 1 and 5");
        }
        if constraints
            .max_attempts
            .is_some_and(|limit| endpoint.max_attempts > limit)
        {
            bail!("endpoint maxAttempts exceeds the ingress constraint");
        }
        if !candidates.iter().any(|candidate| {
            candidate.provider.id == endpoint.provider_id && candidate.model.id == endpoint.model_id
        }) {
            bail!(
                "endpoint {}/{} is not an eligible candidate",
                endpoint.provider_id,
                endpoint.model_id
            );
        }
        if seen.iter().any(|existing: &RouteEndpoint| {
            existing.provider_id == endpoint.provider_id && existing.model_id == endpoint.model_id
        }) {
            bail!(
                "duplicate primary/fallback endpoint {}/{}",
                endpoint.provider_id,
                endpoint.model_id
            );
        }
        let Some((provider, model)) = catalog.find_model(&endpoint.provider_id, &endpoint.model_id)
        else {
            bail!(
                "unknown endpoint {}/{}",
                endpoint.provider_id,
                endpoint.model_id
            );
        };
        if !provider.enabled || !model.enabled {
            bail!(
                "endpoint {}/{} is disabled",
                endpoint.provider_id,
                endpoint.model_id
            );
        }
        seen.push(endpoint.clone());
    }
    let total_attempts = std::iter::once(target)
        .chain(fallbacks)
        .map(|endpoint| u16::from(endpoint.max_attempts))
        .sum::<u16>();
    if constraints
        .max_attempts
        .is_some_and(|limit| total_attempts > u16::from(limit))
    {
        bail!(
            "selected route plan has {total_attempts} attempts, exceeding the ingress maxAttempts constraint"
        );
    }
    Ok(())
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
    ctx.request.url = normalize_chat_completions_url(default_base);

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
            "Stage ④/⑤ left outbound request URL empty for {}/{} (set meta.url/baseUrl or ctx.request.url)",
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
                .unwrap_or(&model.id);
            let context = json!({
                "request": {
                    "requestId": ctx.request.uid,
                    "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                    "attempt": ctx.request.attempt,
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
                "model": {"id": model_info.id, "slug": model_info.slug, "name": model_info.name, "icon": model_info.icon, "tags": model_info.tags, "meta": model_info.meta, "upstreamModel": upstream_model},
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
            let (patch, state_patch) = match decision {
                PrepareAttemptDecision::Continue {
                    request,
                    state_patch,
                } => (request, state_patch),
                PrepareAttemptDecision::PatchRequest { patch, state_patch } => {
                    (Some(patch), state_patch)
                }
                PrepareAttemptDecision::Reject {
                    status_code,
                    message,
                } => {
                    validate_error_status(status_code).with_context(|| format!("{scope} script '{}' ('{}') hook onPrepareAttempt reject action is invalid", unit.name, unit.id))?;
                    return Ok((
                        ctx,
                        Some(PrepareAttemptExit::Rejected(RejectDirective {
                            status_code,
                            message,
                        })),
                    ));
                }
            };
            if let Some(patch) = patch {
                apply_request_patch(&mut ctx, &mut headers, patch).with_context(|| {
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
    }
    ctx.request.headers = headers;
    ctx.stage = ScriptStage::Provider;
    // Provider endpoint and upstream key are host-bound and cannot be changed by script actions.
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::ScriptEngineConfig;
    use crate::models::{CallModelConfig, ProjectConfig, RouteRuleConfig, ScriptItem};
    use crate::script_engine::compiler::ScriptScope;

    fn make_chain(
        engine: &ScriptEngine,
        code: &str,
        scope: ScriptScope,
    ) -> (Vec<ScriptItem>, crate::models::CompiledScriptChain) {
        let items = vec![ScriptItem {
            id: "scr_00000001".to_string(),
            slug: "s1".to_string(),
            name: "Main".to_string(),
            enabled: true,
            code: code.to_string(),
        }];
        let compiled = engine.compile_chain(&items, scope).unwrap_or_default();
        (items, compiled)
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn ordered_routes_and_post_stage_3_snapshot_isolation_work() {
        let engine = ScriptEngine::new(ScriptEngineConfig::default());

        let (m1_scripts, m1_comp) = make_chain(
            &engine,
            r#"
            export const tags = ["thinking"];
            export const meta = { url: "http://127.0.0.1:9991/v1" };
            export async function onPrepareAttempt() {
                return {
                    kind: "patchRequest",
                    patch: {
                        body: { reasoning_effort: "xhigh" },
                        headers: { "x-primary-only": "polluted" }
                    },
                    statePatch: { touched_by_primary: true }
                };
            }
            "#,
            ScriptScope::Model,
        );
        let (m2_scripts, m2_comp) = make_chain(
            &engine,
            r#"
            export const meta = { url: "http://127.0.0.1:9992" };
            "#,
            ScriptScope::Model,
        );
        let (p2_scripts, p2_comp) = make_chain(
            &engine,
            "export async function onPrepareAttempt() { return { kind: 'continue', request: { headers: { 'x-p2': 'clean' } } }; }",
            ScriptScope::Provider,
        );
        let (proj_scripts, proj_comp) = make_chain(
            &engine,
            "export async function onIngress() { return { kind: 'continue', statePatch: { from_stage_1: 'yes' } }; }",
            ScriptScope::Project,
        );
        let (cm_scripts, cm_comp) = make_chain(
            &engine,
            "export async function onIngress() { return { kind: 'continue', request: { body: { reasoning_effort: 'high' } } }; }",
            ScriptScope::CallModel,
        );
        let (r1_scripts, r1_comp) = make_chain(
            &engine,
            r#"
            export async function onRoute() {
                // Route 1 leaves the eligible candidates untouched and passes through.
                return { kind: "continue", statePatch: { guard_ran: true } };
            }
            "#,
            ScriptScope::Route,
        );
        let (r2_scripts, r2_comp) = make_chain(
            &engine,
            r#"
            export async function onRoute() {
                return {
                    kind: "selectRoute",
                    target: { providerId: "p1", modelId: "primary-m" },
                    fallbacks: [{ providerId: "p2", modelId: "fallback-m" }]
                };
            }
            "#,
            ScriptScope::Route,
        );

        let catalog = Arc::new(RuntimeCatalog::new(
            vec![
                ProviderConfig {
                    id: "p1".to_string(),
                    slug: "p1".to_string(),
                    name: "P1".to_string(),
                    icon: "openai".to_string(),
                    enabled: true,
                    api_key: "sk-p1".to_string(),
                    scripts: Vec::new(),
                    compiled: crate::models::CompiledScriptChain::default(),
                    models: vec![ModelConfig {
                        id: "primary-m".to_string(),
                        provider_id: "p1".to_string(),
                        slug: "primary-m".to_string(),
                        name: "Primary".to_string(),
                        icon: "openai".to_string(),
                        enabled: true,
                        scripts: m1_scripts,
                        compiled: m1_comp,
                    }],
                },
                ProviderConfig {
                    id: "p2".to_string(),
                    slug: "p2".to_string(),
                    name: "P2".to_string(),
                    icon: "qwen-color".to_string(),
                    enabled: true,
                    api_key: "sk-p2".to_string(),
                    scripts: p2_scripts,
                    compiled: p2_comp,
                    models: vec![ModelConfig {
                        id: "fallback-m".to_string(),
                        provider_id: "p2".to_string(),
                        slug: "fallback-m".to_string(),
                        name: "Fallback".to_string(),
                        icon: "qwen-color".to_string(),
                        enabled: true,
                        scripts: m2_scripts,
                        compiled: m2_comp,
                    }],
                },
            ],
            vec![ProjectConfig {
                id: "coding".to_string(),
                slug: "coding".to_string(),
                name: "Coding".to_string(),
                icon: "githubcopilot".to_string(),
                enabled: true,
                api_key: "lin-proj-coding".to_string(),
                previous_api_key: None,
                previous_api_key_expires_at: None,
                scripts: proj_scripts,
                compiled: proj_comp,
                call_models: vec![CallModelConfig {
                    id: "smart".to_string(),
                    project_id: "coding".to_string(),
                    slug: "smart".to_string(),
                    name: "Smart".to_string(),
                    icon: "cursor".to_string(),
                    enabled: true,
                    scripts: cm_scripts,
                    compiled: cm_comp,
                }],
            }],
            vec![
                RouteRuleConfig {
                    id: "r-guard".to_string(),
                    slug: "r-guard".to_string(),
                    name: "Guard".to_string(),
                    icon: "route".to_string(),
                    enabled: true,
                    position: 0,
                    scripts: r1_scripts,
                    compiled: r1_comp,
                },
                RouteRuleConfig {
                    id: "r-smart".to_string(),
                    slug: "r-smart".to_string(),
                    name: "Smart Route".to_string(),
                    icon: "route".to_string(),
                    enabled: true,
                    position: 1,
                    scripts: r2_scripts,
                    compiled: r2_comp,
                },
            ],
        ));

        let metrics = MetricsCache::new(&crate::config::MetricsConfig::default());
        let mut body = Map::new();
        body.insert("model".to_string(), json!("smart"));
        body.insert(
            "messages".to_string(),
            json!([{"role": "user", "content": "hi"}]),
        );

        let plan_res = run_routing_stages(
            &catalog,
            &metrics,
            &engine,
            Uuid::new_v4(),
            "coding",
            "smart",
            body,
            BTreeMap::new(),
        )
        .await;
        assert!(plan_res.is_ok(), "plan failed: {plan_res:?}");
        let Ok(StageOutcome::Ready(plan)) = plan_res else {
            return;
        };
        assert_eq!(plan.snapshot_ctx.route.rule_id.as_deref(), Some("r-smart"));
        assert_eq!(
            plan.snapshot_ctx
                .route
                .target
                .as_ref()
                .map(|endpoint| endpoint.provider_id.as_str()),
            Some("p1")
        );
        assert_eq!(
            plan.snapshot_ctx.state.get("from_stage_1"),
            Some(&json!("yes"))
        );
        assert_eq!(plan.snapshot_ctx.state.get("guard_ran"), Some(&json!(true)));

        let Some(mut constrained_project) = catalog.find_project("coding").cloned() else {
            return;
        };
        let (constraint_scripts, constraint_compiled) = make_chain(
            &engine,
            "export async function onIngress() { return { kind: 'continue', constraints: { maxAttempts: 1 } }; }",
            ScriptScope::Project,
        );
        constrained_project.scripts = constraint_scripts;
        constrained_project.compiled = constraint_compiled;
        let constrained_catalog = Arc::new(RuntimeCatalog::new(
            catalog.providers.clone(),
            vec![constrained_project],
            catalog.routes.clone(),
        ));
        let mut constrained_body = Map::new();
        constrained_body.insert("model".to_string(), json!("smart"));
        constrained_body.insert(
            "messages".to_string(),
            json!([{"role": "user", "content": "hi"}]),
        );
        let constrained_result = run_routing_stages(
            &constrained_catalog,
            &metrics,
            &engine,
            Uuid::new_v4(),
            "coding",
            "smart",
            constrained_body,
            BTreeMap::new(),
        )
        .await;
        let route_error = constrained_result.err();
        assert!(route_error.as_ref().is_some_and(|error| {
            format!("{error:#}").contains("exceeding the ingress maxAttempts constraint")
        }));

        let Some((p1, m1)) = catalog.find_model("p1", "primary-m") else {
            return;
        };
        let Ok(StageOutcome::Ready(ctx1)) =
            prepare_attempt_context(&catalog, &plan.snapshot_ctx, 1, p1, m1, &engine).await
        else {
            return;
        };
        assert_eq!(
            ctx1.request.body.get("reasoning_effort"),
            Some(&json!("xhigh"))
        );
        assert!(ctx1.request.headers.contains_key("x-primary-only"));

        let Some((p2, m2)) = catalog.find_model("p2", "fallback-m") else {
            return;
        };
        let Ok(StageOutcome::Ready(ctx2)) =
            prepare_attempt_context(&catalog, &plan.snapshot_ctx, 2, p2, m2, &engine).await
        else {
            return;
        };
        assert_eq!(ctx2.request.attempt, 2);
        assert_eq!(
            ctx2.request.body.get("reasoning_effort"),
            Some(&json!("high"))
        );
        assert_eq!(ctx2.request.body.get("model"), Some(&json!("fallback-m")));
        assert_eq!(
            ctx2.request.url,
            "http://127.0.0.1:9992/v1/chat/completions"
        );
        assert!(!ctx2.request.headers.contains_key("x-primary-only"));
        assert_eq!(
            ctx2.request.headers.get("x-p2").map(String::as_str),
            Some("clean")
        );
        assert!(!ctx2.state.contains_key("touched_by_primary"));
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn patch_request_body_null_removes_field_and_production_scripts_compile() {
        use crate::models::EntityInfo;
        let engine = ScriptEngine::new(ScriptEngineConfig::default());
        let (codex_scripts, codex_comp) = make_chain(
            &engine,
            r#"export async function onPrepareAttempt(ctx: PrepareAttemptContext): Promise<PrepareAttemptDecision | undefined> {
  const effort = ctx.request.body.reasoning_effort;
  if (effort === "xhigh" || effort === "max") {
    return { kind: "patchRequest", patch: { body: { reasoning_effort: "high" } } };
  }
  if (effort === "minimal") {
    return { kind: "patchRequest", patch: { body: { reasoning_effort: "low" } } };
  }
  if (effort === "none") {
    return { kind: "patchRequest", patch: { body: { reasoning_effort: null } } };
  }
}"#,
            ScriptScope::Provider,
        );
        let (_, model_comp) = make_chain(
            &engine,
            r#"export const tags = ["tools", "streaming"];
export const meta = { url: "http://127.0.0.1:8318/v1/chat/completions" };
export async function onBilling(b: BillingContext): Promise<void> {
  linguist.tierBilling(b, {
    currency: "USD",
    tiers: [{ minInputTokens: 0, inputPrice: "2", outputPrice: "10" }]
  });
}"#,
            ScriptScope::Model,
        );
        let (_, nijika_comp) = make_chain(
            &engine,
            r#"export async function onUpstreamError(ctx: UpstreamErrorContext): Promise<UpstreamErrorDecision | undefined> {
  if (!ctx.downstream.committed && ctx.error.category === "http" && ctx.error.statusCode != null && [401, 403, 429, 500, 502, 503, 504].includes(ctx.error.statusCode)) {
    return { kind: "nextCandidate" };
  }
}"#,
            ScriptScope::Provider,
        );
        assert_eq!(nijika_comp.hooks, vec!["onUpstreamError"]);

        let (_, route_comp) = make_chain(
            &engine,
            r#"export async function onRoute(ctx: RouteContext): Promise<RouteDecision | undefined> {
  if (ctx.request.project.id !== "coding") return undefined;
  const targetModelId = ctx.request.callModel.id;
  const target = ctx.candidates.find(c => c.provider.id === "codex-proxy" && c.model.id === targetModelId);
  if (!target) return { kind: "reject", statusCode: 404, message: `Model not found: ${ctx.request.callModel.id}` };
  return { kind: "selectRoute", target: { providerId: target.provider.id, modelId: target.model.id } };
}"#,
            ScriptScope::Route,
        );
        assert_eq!(route_comp.hooks, vec!["onRoute"]);

        let provider = ProviderConfig {
            id: "codex-proxy".to_string(),
            slug: "codex-proxy".to_string(),
            name: "Codex".to_string(),
            icon: "openai".to_string(),
            enabled: true,
            api_key: "sk-test".to_string(),
            scripts: codex_scripts,
            compiled: codex_comp,
            models: vec![ModelConfig {
                id: "gpt-6.2-sol".to_string(),
                provider_id: "codex-proxy".to_string(),
                slug: "gpt-6.2-sol".to_string(),
                name: "GPT 6.2 Sol".to_string(),
                icon: "openai".to_string(),
                enabled: true,
                scripts: Vec::new(),
                compiled: model_comp,
            }],
        };
        let catalog = Arc::new(RuntimeCatalog::new(vec![provider.clone()], vec![], vec![]));
        let mut body = Map::new();
        body.insert("model".to_string(), json!("gpt-6.2-sol"));
        body.insert("reasoning_effort".to_string(), json!("none"));
        body.insert("messages".to_string(), json!([]));

        let snapshot = ScriptContext {
            stage: ScriptStage::Route,
            project: EntityInfo {
                id: "coding".to_string(),
                slug: "coding".to_string(),
                name: "Coding".to_string(),
                icon: "openai".to_string(),
                tags: Vec::new(),
                meta: Map::new(),
            },
            call_model: EntityInfo {
                id: "gpt-6.2-sol".to_string(),
                slug: "gpt-6.2-sol".to_string(),
                name: "GPT 6.2 Sol".to_string(),
                icon: "openai".to_string(),
                tags: Vec::new(),
                meta: Map::new(),
            },
            route_info: None,
            provider: None,
            model: None,
            route: RouteState {
                rule_id: Some("coding-direct-route".to_string()),
                candidates: Vec::new(),
                target: Some(RouteEndpoint {
                    provider_id: "codex-proxy".to_string(),
                    model_id: "gpt-6.2-sol".to_string(),
                    max_attempts: 1,
                }),
                fallbacks: Vec::new(),
                continue_routing: false,
                rewrite_response_model: true,
            },
            request: RequestState {
                uid: Uuid::new_v4().to_string(),
                attempt: 1,
                url: String::new(),
                headers: BTreeMap::new(),
                body,
                inject_stream_options: true,
                timeout_ms: None,
                retry_status_codes: None,
                signals: extract_request_signals(&Map::new()),
            },
            state: Map::new(),
            reject: None,
        };

        let outcome = prepare_attempt_context(
            &catalog,
            &snapshot,
            1,
            &provider,
            &provider.models[0],
            &engine,
        )
        .await;
        assert!(
            outcome.is_ok(),
            "prepare_attempt_context failed: {outcome:?}"
        );
        if let Ok(StageOutcome::Ready(prepared)) = outcome {
            assert!(!prepared.request.body.contains_key("reasoning_effort"));
        }
    }
}

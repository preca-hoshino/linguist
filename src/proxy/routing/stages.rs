//! Ingress and route selection stages and their frozen routing plan.

pub(crate) mod attempt;
pub use attempt::prepare_attempt_context;

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::metrics_cache::MetricsCache;
use crate::models::{
    CallModelConfig, CandidateItem, DeclarativeRouteConfig, DeclarativeRouteStrategy, ModelType,
    ProjectConfig, RejectDirective, RequestState, RouteEndpoint, RouteRuleConfig, RouteState,
    ScriptContext, ScriptStage, extract_request_signals_for_type,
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
pub(crate) struct IngressConstraintPatch {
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
pub(crate) struct RequestPatch {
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
pub(crate) enum IngressDecision {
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

/// Structured action returned by a route-selection hook.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum RouteDecision {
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
        /// Optional human-readable selection reason persisted on logs.
        #[serde(default)]
        reason: Option<String>,
        /// Optional override for rewriting response `model` back to `callModel.slug`.
        #[serde(default)]
        rewrite_response_model: Option<bool>,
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
    model_type: ModelType,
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

    if !project.allowed_model_types.is_empty() && !project.allowed_model_types.contains(&model_type)
    {
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 403,
            message: format!(
                "Project '{}' does not allow '{}' model requests",
                project.slug,
                model_type.as_str()
            ),
        }));
    }

    if call_model.model_type != model_type {
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 400,
            message: format!(
                "Call model '{}' is of type '{}'; please call /model/{}{}",
                call_model.slug,
                call_model.model_type.as_str(),
                project.slug,
                call_model.model_type.endpoint_suffix()
            ),
        }));
    }

    if let Err(reason) = model_type.validate_ingress_body(&incoming_body) {
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 400,
            message: reason.to_string(),
        }));
    }

    let mut candidates =
        catalog.build_candidates_for_type(model_type, |pid, mid| metrics.get_metrics(pid, mid));
    let health = metrics.health.load_full();
    candidates.retain_mut(|candidate| {
        if let Some(entry) = health.get(&candidate.provider.id) {
            if entry.suspended {
                return false;
            }
            candidate.health = entry.health.clone();
        }
        true
    });
    let signals = extract_request_signals_for_type(model_type, &incoming_body);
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
            reason: None,
            candidates,
            target: None,
            fallbacks: Vec::new(),
            continue_routing: false,
            rewrite_response_model: false,
        },
        request: RequestState {
            uid: request_uid.to_string(),
            attempt: 1,
            model_type,
            url: String::new(),
            headers,
            body: incoming_body,
            inject_stream_options: model_type.auto_inject_stream_options(),
            timeout_ms: None,
            retry_status_codes: None,
            signals,
        },
        state: Map::new(),
        reject: None,
    };

    let (ctx, constraints, ingress_headers, ingress_exit) = run_ingress_hooks(
        catalog,
        engine,
        project,
        call_model,
        model_type,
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

    let route_result = run_route_hooks(
        catalog,
        engine,
        project,
        call_model,
        model_type,
        request_uid,
        &ingress_headers,
        ctx,
        &constraints,
        &health,
        None,
    )
    .await;
    let (mut ctx, selected_rule) = match route_result {
        Ok(result) => result,
        Err(RouteHookError::Rejected(reject)) => return Ok(StageOutcome::Rejected(reject)),
        Err(RouteHookError::Failed(error)) => return Err(error),
    };
    let Some(selection) = selected_rule else {
        if health.values().any(|p| p.suspended) && ctx.route.candidates.is_empty() {
            return Ok(StageOutcome::Rejected(RejectDirective {
                status_code: 503,
                message: "No available upstream: providers suspended".into(),
            }));
        }
        return Ok(StageOutcome::Rejected(RejectDirective {
            status_code: 404,
            message: format!(
                "No enabled route selected a '{}' target model for '{project_id}/{requested_model}'",
                model_type.as_str()
            ),
        }));
    };

    ctx.route.rule_id = Some(selection.rule_id);
    ctx.route.reason = selection.reason;
    ctx.route.rewrite_response_model = selection.rewrite_response_model;
    ctx.route.target = Some(selection.target.clone());
    ctx.route.fallbacks.clone_from(&selection.fallbacks);

    let mut endpoints = Vec::with_capacity(1 + selection.fallbacks.len());
    for endpoint in std::iter::once(&selection.target).chain(&selection.fallbacks) {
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
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_ingress_hooks(
    catalog: &RuntimeCatalog,
    engine: &ScriptEngine,
    project: &ProjectConfig,
    call_model: &CallModelConfig,
    model_type: ModelType,
    request_uid: Uuid,
    incoming_headers: BTreeMap<String, String>,
    mut ctx: ScriptContext,
) -> Result<(
    ScriptContext,
    IngressConstraints,
    BTreeMap<String, String>,
    IngressExit,
)> {
    let mut constraints = IngressConstraints::default();
    let mut ingress_headers = incoming_headers;
    let ingress_path = format!("/model/{}{}", project.slug, model_type.endpoint_suffix());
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
                    "modelType": model_type.as_str(),
                    "isStream": ctx.request.signals.is_stream,
                    "project": project.to_entity_info(),
                    "callModel": call_model.to_entity_info(),
                    "method": "POST",
                    "path": &ingress_path,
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
                        ingress_headers,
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
                        ingress_headers,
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
    ctx.request.signals = extract_request_signals_for_type(model_type, &ctx.request.body);
    Ok((ctx, constraints, ingress_headers, IngressExit::Continue))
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

/// Selected route output produced by either declarative or script routing.
struct RouteSelection {
    /// Winning route rule ID.
    rule_id: String,
    /// Primary upstream target endpoint.
    target: RouteEndpoint,
    /// Ordered fallback target endpoints.
    fallbacks: Vec<RouteEndpoint>,
    /// Optional human-readable selection reason persisted on logs.
    reason: Option<String>,
    /// Whether response `model` field should be rewritten back to `callModel.slug`.
    rewrite_response_model: bool,
}

/// Evaluates whether a call model identifier/slug matches a declarative pattern (`*` or trailing `*`).
fn matches_pattern(pattern: &str, id: &str, slug: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p == "*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix('*') {
        id.starts_with(prefix) || slug.starts_with(prefix)
    } else {
        id == p || slug == p
    }
}

/// Evaluates whether a declarative route's `match` block matches the incoming request.
fn matches_declarative_predicate(
    cfg: &DeclarativeRouteConfig,
    project: &ProjectConfig,
    call_model: &CallModelConfig,
    is_stream: bool,
) -> bool {
    let m = &cfg.match_rule;
    if !m.projects.is_empty()
        && !m
            .projects
            .iter()
            .any(|p| matches_pattern(p, &project.id, &project.slug))
    {
        return false;
    }
    if !m.call_models.is_empty()
        && !m
            .call_models
            .iter()
            .any(|p| matches_pattern(p, &call_model.id, &call_model.slug))
    {
        return false;
    }
    if let Some(want_stream) = m.only_when_stream
        && is_stream != want_stream
    {
        return false;
    }
    true
}

/// Evaluates a zero-VM declarative route rule against the filtered candidate pool.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn evaluate_declarative_route(
    rule: &RouteRuleConfig,
    cfg: &DeclarativeRouteConfig,
    project: &ProjectConfig,
    call_model: &CallModelConfig,
    is_stream: bool,
    request_uid: Uuid,
    candidates: &[&CandidateItem],
    constraints: &IngressConstraints,
    health: &crate::health::Directory,
) -> DeclarativeEvalOutcome {
    if !matches_declarative_predicate(cfg, project, call_model, is_stream) {
        return DeclarativeEvalOutcome::SkippedByMatch;
    }

    let required_tags = &cfg.match_rule.require_model_tags;
    let has_required_tags = |c: &CandidateItem| {
        required_tags
            .iter()
            .all(|tag| c.model.tags.iter().any(|t| t == tag))
    };

    let mut ranked: Vec<(&CandidateItem, RouteEndpoint, u32)> = Vec::new();
    let mut had_suspended_explicit = false;

    if cfg.targets.is_empty() {
        for &cand in candidates {
            if !has_required_tags(cand) {
                continue;
            }
            ranked.push((
                cand,
                RouteEndpoint {
                    provider_id: cand.provider.id.clone(),
                    model_id: cand.model.id.clone(),
                    max_attempts: 1,
                    timeout_ms: None,
                    retry_status_codes: None,
                },
                100,
            ));
        }
    } else {
        for target in &cfg.targets {
            if health.get(&target.provider_id).is_some_and(|h| h.suspended) {
                had_suspended_explicit = true;
                continue;
            }
            let Some(&cand) = candidates
                .iter()
                .find(|c| c.provider.id == target.provider_id && c.model.id == target.model_id)
            else {
                continue;
            };
            if !has_required_tags(cand) {
                continue;
            }
            ranked.push((
                cand,
                RouteEndpoint {
                    provider_id: target.provider_id.clone(),
                    model_id: target.model_id.clone(),
                    max_attempts: target.max_attempts.clamp(1, 5),
                    timeout_ms: target.timeout_ms,
                    retry_status_codes: target.retry_status_codes.clone(),
                },
                target.weight,
            ));
        }
    }

    if ranked.is_empty() {
        return if had_suspended_explicit {
            DeclarativeEvalOutcome::AllSuspended
        } else {
            DeclarativeEvalOutcome::NoEligibleCandidates
        };
    }

    let strategy_label = match &cfg.strategy {
        DeclarativeRouteStrategy::Priority => "priority",
        DeclarativeRouteStrategy::LowestLatency { metric } => {
            let use_p95 = metric.as_deref() == Some("p95");
            ranked.sort_by(|(a, _, _), (b, _, _)| {
                let lat = |c: &CandidateItem| {
                    let primary = if use_p95 {
                        c.metrics.p95_latency_ms
                    } else {
                        c.metrics.avg_latency_ms
                    };
                    let val = primary.or(c.metrics.avg_ttft_ms);
                    match val {
                        Some(v) if c.metrics.sample_count > 0 && v > 0.0 => v,
                        _ => f64::INFINITY,
                    }
                };
                lat(a).total_cmp(&lat(b)).then_with(|| {
                    a.metrics
                        .error_rate
                        .unwrap_or(0.0)
                        .total_cmp(&b.metrics.error_rate.unwrap_or(0.0))
                })
            });
            if use_p95 {
                "lowest_latency_p95"
            } else {
                "lowest_latency_avg"
            }
        }
        DeclarativeRouteStrategy::FastestTps => {
            ranked.sort_by(|(a, _, _), (b, _, _)| {
                let tps = |c: &CandidateItem| {
                    c.metrics
                        .avg_decode_tps
                        .filter(|v| *v > 0.0)
                        .unwrap_or(-1.0)
                };
                tps(b).total_cmp(&tps(a)).then_with(|| {
                    a.metrics
                        .error_rate
                        .unwrap_or(0.0)
                        .total_cmp(&b.metrics.error_rate.unwrap_or(0.0))
                })
            });
            "fastest_tps"
        }
        DeclarativeRouteStrategy::LowestErrorRate => {
            ranked.sort_by(|(a, _, _), (b, _, _)| {
                a.metrics
                    .error_rate
                    .unwrap_or(0.0)
                    .total_cmp(&b.metrics.error_rate.unwrap_or(0.0))
                    .then_with(|| {
                        a.metrics
                            .avg_latency_ms
                            .unwrap_or(f64::INFINITY)
                            .total_cmp(&b.metrics.avg_latency_ms.unwrap_or(f64::INFINITY))
                    })
            });
            "lowest_error_rate"
        }
        DeclarativeRouteStrategy::Weighted => {
            let total_weight: u64 = ranked.iter().map(|(_, _, w)| u64::from(*w)).sum();
            if total_weight > 0 {
                let seed = u128::from_be_bytes(*request_uid.as_bytes());
                let ticket = u64::try_from(seed % u128::from(total_weight)).unwrap_or(0);
                let mut acc = 0u64;
                let mut winner_idx = 0usize;
                for (i, (_, _, w)) in ranked.iter().enumerate() {
                    acc = acc.saturating_add(u64::from(*w));
                    if ticket < acc {
                        winner_idx = i;
                        break;
                    }
                }
                let primary = ranked.remove(winner_idx);
                ranked.sort_by(|(_, _, wa), (_, _, wb)| wb.cmp(wa));
                ranked.insert(0, primary);
            }
            "weighted"
        }
    };

    let max_fallbacks = usize::from(cfg.max_fallbacks.unwrap_or(3));
    let mut endpoints: Vec<RouteEndpoint> = ranked
        .into_iter()
        .take(1 + max_fallbacks)
        .map(|(_, ep, _)| ep)
        .collect();

    // Respect ingress max_attempts budget cleanly without throwing errors for declarative routes.
    if let Some(budget) = constraints.max_attempts {
        let mut remaining = budget;
        let mut budgeted = Vec::new();
        for mut ep in endpoints {
            if remaining == 0 {
                break;
            }
            ep.max_attempts = ep.max_attempts.min(remaining).max(1);
            remaining = remaining.saturating_sub(ep.max_attempts);
            budgeted.push(ep);
        }
        endpoints = budgeted;
    }

    let mut iter = endpoints.into_iter();
    let Some(target) = iter.next() else {
        return DeclarativeEvalOutcome::NoEligibleCandidates;
    };
    let fallbacks: Vec<RouteEndpoint> = iter.collect();
    DeclarativeEvalOutcome::Selected(RouteSelection {
        rule_id: rule.id.clone(),
        target,
        fallbacks,
        reason: Some(format!("declarative:{}:{strategy_label}", rule.slug)),
        rewrite_response_model: cfg.rewrite_response_model,
    })
}

/// Result of evaluating a single declarative route rule.
enum DeclarativeEvalOutcome {
    /// Request did not match `routeConfig.match`.
    SkippedByMatch,
    /// Rule matched, but no enabled/eligible candidates exist in the pool.
    NoEligibleCandidates,
    /// All explicit targets in this rule are currently suspended.
    AllSuspended,
    /// Rule selected a valid primary + fallback route.
    Selected(RouteSelection),
}

/// Executes enabled routes (declarative zero-VM or `onRoute` scripts) in position order until
/// one selects a route or rejects.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_route_hooks(
    catalog: &RuntimeCatalog,
    engine: &ScriptEngine,
    project: &ProjectConfig,
    call_model: &CallModelConfig,
    model_type: ModelType,
    request_uid: Uuid,
    ingress_headers: &BTreeMap<String, String>,
    mut ctx: ScriptContext,
    constraints: &IngressConstraints,
    health: &crate::health::Directory,
    mut trace: Option<&mut Vec<Value>>,
) -> std::result::Result<(ScriptContext, Option<RouteSelection>), RouteHookError> {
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
    let route_path = format!("/model/{}{}", project.slug, model_type.endpoint_suffix());
    let mut selected: Option<RouteSelection> = None;
    let mut blocked = false;
    for rule in catalog.routes.iter().filter(|rule| rule.enabled) {
        // O(1) zero-VM model_type scope short-circuit.
        if let Some(rule_mt) = rule.model_type
            && rule_mt != model_type
        {
            if let Some(t) = trace.as_deref_mut() {
                t.push(json!({
                    "ruleId": rule.id,
                    "slug": rule.slug,
                    "name": rule.name,
                    "modelType": rule_mt.as_str(),
                    "mode": if rule.route_config.is_some() { "declarative" } else { "script" },
                    "outcome": "skipped_by_type",
                    "detail": format!("Route scoped to '{}', request is '{}'", rule_mt.as_str(), model_type.as_str()),
                }));
            }
            continue;
        }

        let route_units: Vec<_> = rule
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onRoute"))
            .collect();

        // Pure declarative route (zero VM entry!).
        if route_units.is_empty() {
            if let Some(cfg) = rule.route_config.as_ref() {
                match evaluate_declarative_route(
                    rule,
                    cfg,
                    project,
                    call_model,
                    ctx.request.signals.is_stream,
                    request_uid,
                    &candidates,
                    constraints,
                    health,
                ) {
                    DeclarativeEvalOutcome::SkippedByMatch => {
                        if let Some(t) = trace.as_deref_mut() {
                            t.push(json!({
                                "ruleId": rule.id,
                                "slug": rule.slug,
                                "name": rule.name,
                                "modelType": rule.model_type.map(ModelType::as_str),
                                "mode": "declarative",
                                "outcome": "skipped_by_match",
                                "detail": "Request did not match declarative project/callModel/stream filters",
                            }));
                        }
                    }
                    DeclarativeEvalOutcome::NoEligibleCandidates => {
                        if let Some(t) = trace.as_deref_mut() {
                            t.push(json!({
                                "ruleId": rule.id,
                                "slug": rule.slug,
                                "name": rule.name,
                                "modelType": rule.model_type.map(ModelType::as_str),
                                "mode": "declarative",
                                "outcome": "skipped_by_no_candidates",
                                "detail": "No eligible upstream candidates matched configured targets/tags",
                            }));
                        }
                    }
                    DeclarativeEvalOutcome::AllSuspended => {
                        blocked = true;
                        if let Some(t) = trace.as_deref_mut() {
                            t.push(json!({
                                "ruleId": rule.id,
                                "slug": rule.slug,
                                "name": rule.name,
                                "modelType": rule.model_type.map(ModelType::as_str),
                                "mode": "declarative",
                                "outcome": "all_suspended",
                                "detail": "All configured target providers are suspended",
                            }));
                        }
                    }
                    DeclarativeEvalOutcome::Selected(sel) => {
                        validate_route_selection(
                            catalog,
                            model_type,
                            &candidates,
                            &sel.target,
                            &sel.fallbacks,
                            constraints,
                        )
                        .with_context(|| {
                            format!(
                                "declarative route '{}' ('{}') selected an invalid route",
                                rule.name, rule.id
                            )
                        })
                        .map_err(RouteHookError::Failed)?;
                        if let Some(t) = trace.as_deref_mut() {
                            t.push(json!({
                                "ruleId": rule.id,
                                "slug": rule.slug,
                                "name": rule.name,
                                "modelType": rule.model_type.map(ModelType::as_str),
                                "mode": "declarative",
                                "outcome": "selected",
                                "detail": sel.reason.as_deref().unwrap_or("declarative"),
                                "target": &sel.target,
                                "fallbacks": &sel.fallbacks,
                            }));
                        }
                        selected = Some(sel);
                        break;
                    }
                }
            }
            continue;
        }

        // Optional declarative match pre-filter even when script hooks exist.
        if let Some(cfg) = rule.route_config.as_ref()
            && !matches_declarative_predicate(
                cfg,
                project,
                call_model,
                ctx.request.signals.is_stream,
            )
        {
            if let Some(t) = trace.as_deref_mut() {
                t.push(json!({
                    "ruleId": rule.id,
                    "slug": rule.slug,
                    "name": rule.name,
                    "modelType": rule.model_type.map(ModelType::as_str),
                    "mode": "hybrid",
                    "outcome": "skipped_by_match",
                    "detail": "Skipped script execution via declarative match pre-filter",
                }));
            }
            continue;
        }

        let mut skip_rule = false;
        let mut script_outcome_recorded = false;
        for unit in route_units {
            let context = json!({
                "request": {
                    "requestId": ctx.request.uid,
                    "attempt": 1,
                    "modelType": model_type.as_str(),
                    "isStream": ctx.request.signals.is_stream,
                    "path": &route_path,
                    "headers": ingress_headers,
                    "signals": &ctx.request.signals,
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
                    script_outcome_recorded = true;
                    if let Some(t) = trace.as_deref_mut() {
                        t.push(json!({
                            "ruleId": rule.id,
                            "slug": rule.slug,
                            "name": rule.name,
                            "modelType": rule.model_type.map(ModelType::as_str),
                            "mode": "script",
                            "outcome": "script_skip",
                            "detail": format!("Script '{}' returned skip", unit.name),
                        }));
                    }
                    break;
                }
                RouteDecision::SelectRoute {
                    target,
                    fallbacks,
                    reason,
                    rewrite_response_model,
                    state_patch,
                } => {
                    if let Some(patch) = state_patch {
                        ctx.state.extend(patch);
                    }
                    // Fixed-ID scripts can still return a suspended primary. Promote the next
                    // eligible target, but never skip normal validation for the remaining plan.
                    let mut available = std::iter::once(target)
                        .chain(fallbacks)
                        .filter(|ep| !health.get(&ep.provider_id).is_some_and(|v| v.suspended));
                    let Some(target) = available.next() else {
                        blocked = true;
                        script_outcome_recorded = true;
                        if let Some(t) = trace.as_deref_mut() {
                            t.push(json!({
                                "ruleId": rule.id,
                                "slug": rule.slug,
                                "name": rule.name,
                                "modelType": rule.model_type.map(ModelType::as_str),
                                "mode": "script",
                                "outcome": "all_suspended",
                                "detail": "Selected targets are all suspended",
                            }));
                        }
                        break;
                    };
                    let fallbacks: Vec<_> = available.collect();
                    validate_route_selection(
                        catalog,
                        model_type,
                        &candidates,
                        &target,
                        &fallbacks,
                        constraints,
                    )
                    .with_context(|| format!("route '{}' ('{}'), script '{}' ('{}'), hook onRoute selected an invalid route", rule.name, rule.id, unit.name, unit.id))
                    .map_err(RouteHookError::Failed)?;
                    let effective_reason = reason
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .or_else(|| Some(format!("script:{}", rule.slug)));
                    script_outcome_recorded = true;
                    if let Some(t) = trace.as_deref_mut() {
                        t.push(json!({
                            "ruleId": rule.id,
                            "slug": rule.slug,
                            "name": rule.name,
                            "modelType": rule.model_type.map(ModelType::as_str),
                            "mode": "script",
                            "outcome": "selected",
                            "detail": effective_reason.as_deref().unwrap_or("script"),
                            "target": &target,
                            "fallbacks": &fallbacks,
                        }));
                    }
                    selected = Some(RouteSelection {
                        rule_id: rule.id.clone(),
                        target,
                        fallbacks,
                        reason: effective_reason,
                        rewrite_response_model: rewrite_response_model.unwrap_or(true),
                    });
                    break;
                }
                RouteDecision::Reject {
                    status_code,
                    message,
                } => {
                    validate_error_status(status_code).with_context(|| format!("route '{}' ('{}'), script '{}' ('{}'), hook onRoute reject action is invalid", rule.name, rule.id, unit.name, unit.id)).map_err(RouteHookError::Failed)?;
                    if let Some(t) = trace.as_deref_mut() {
                        t.push(json!({
                            "ruleId": rule.id,
                            "slug": rule.slug,
                            "name": rule.name,
                            "modelType": rule.model_type.map(ModelType::as_str),
                            "mode": "script",
                            "outcome": "rejected",
                            "detail": format!("HTTP {status_code}: {message}"),
                        }));
                    }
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
        if !script_outcome_recorded
            && selected.is_none()
            && let Some(t) = trace.as_deref_mut()
        {
            t.push(json!({
                "ruleId": rule.id,
                "slug": rule.slug,
                "name": rule.name,
                "modelType": rule.model_type.map(ModelType::as_str),
                "mode": "script",
                "outcome": "script_continue",
                "detail": "Script returned undefined / continue without selecting a route",
            }));
        }
        if selected.is_some() {
            break;
        }
        let _ = skip_rule;
    }
    if blocked && selected.is_none() {
        return Err(RouteHookError::Rejected(RejectDirective {
            status_code: 503,
            message: "Selected upstream providers are suspended".into(),
        }));
    }
    if let Some(ref sel) = selected {
        ctx.route.candidates.retain(|candidate| {
            constraints
                .allowed_provider_ids
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&candidate.provider.id))
        });
        ctx.route.target = Some(sel.target.clone());
        ctx.route.fallbacks.clone_from(&sel.fallbacks);
        ctx.route.reason.clone_from(&sel.reason);
        ctx.route.rewrite_response_model = sel.rewrite_response_model;
    }
    Ok((ctx, selected))
}

/// Validates selected primary and fallback route endpoints against `model_type` and ingress constraints.
fn validate_route_selection(
    catalog: &RuntimeCatalog,
    model_type: ModelType,
    candidates: &[&CandidateItem],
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
                "endpoint {}/{} is not an eligible '{}' candidate",
                endpoint.provider_id,
                endpoint.model_id,
                model_type.as_str()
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
        if model.model_type != model_type {
            bail!(
                "endpoint {}/{} has modelType '{}' which does not match request type '{}'",
                endpoint.provider_id,
                endpoint.model_id,
                model.model_type.as_str(),
                model_type.as_str()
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

/// Dry-runs the full ingress + routing + `onPrepareAttempt` pipeline without sending any upstream
/// HTTP traffic, returning a rich diagnostic trace for the Route Simulator UI.
///
/// # Errors
/// Returns an error only on internal serialization failures; routing/script failures are returned
/// in the structured JSON simulation result.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn simulate_routing(
    catalog: &Arc<RuntimeCatalog>,
    metrics: &MetricsCache,
    engine: &ScriptEngine,
    project_ref: &str,
    call_model_ref: &str,
    model_type_override: Option<ModelType>,
    incoming_body: Map<String, Value>,
    incoming_headers: BTreeMap<String, String>,
) -> Result<Value> {
    let project = catalog
        .find_project(project_ref)
        .or_else(|| catalog.find_project_by_slug(project_ref));
    let Some(project) = project else {
        return Ok(json!({
            "ok": false,
            "stage": "lookup",
            "statusCode": 404,
            "error": format!("Project '{project_ref}' not found"),
            "trace": [],
            "candidates": [],
            "attemptPreviews": [],
        }));
    };

    let call_model = project
        .call_models
        .iter()
        .find(|cm| cm.id == call_model_ref || cm.slug == call_model_ref);
    let Some(call_model) = call_model else {
        return Ok(json!({
            "ok": false,
            "stage": "lookup",
            "statusCode": 404,
            "error": format!("Call model '{call_model_ref}' not found in project '{}'", project.slug),
            "trace": [],
            "candidates": [],
            "attemptPreviews": [],
        }));
    };

    let model_type = model_type_override.unwrap_or(call_model.model_type);
    let endpoint_path = format!("/model/{}{}", project.slug, model_type.endpoint_suffix());

    if !project.enabled || !call_model.enabled {
        return Ok(json!({
            "ok": false,
            "stage": "ingress_guard",
            "modelType": model_type.as_str(),
            "endpointPath": endpoint_path,
            "statusCode": 404,
            "error": "Project or call model is currently disabled",
            "trace": [],
            "candidates": [],
            "attemptPreviews": [],
        }));
    }

    if !project.allowed_model_types.is_empty() && !project.allowed_model_types.contains(&model_type)
    {
        return Ok(json!({
            "ok": false,
            "stage": "ingress_guard",
            "modelType": model_type.as_str(),
            "endpointPath": endpoint_path,
            "statusCode": 403,
            "error": format!("Project '{}' does not allow '{}' requests", project.slug, model_type.as_str()),
            "trace": [],
            "candidates": [],
            "attemptPreviews": [],
        }));
    }

    if call_model.model_type != model_type {
        return Ok(json!({
            "ok": false,
            "stage": "ingress_guard",
            "modelType": model_type.as_str(),
            "endpointPath": endpoint_path,
            "statusCode": 400,
            "error": format!(
                "Call model '{}' has type '{}', expected '{}'",
                call_model.slug,
                call_model.model_type.as_str(),
                model_type.as_str()
            ),
            "trace": [],
            "candidates": [],
            "attemptPreviews": [],
        }));
    }

    let mut body = incoming_body;
    body.entry("model".to_string())
        .or_insert_with(|| Value::String(call_model.slug.clone()));

    let validation_warning = model_type.validate_ingress_body(&body).err();

    let total_enabled_models: usize = catalog
        .providers
        .iter()
        .filter(|p| p.enabled)
        .flat_map(|p| p.models.iter())
        .filter(|m| m.enabled)
        .count();

    let mut candidates =
        catalog.build_candidates_for_type(model_type, |pid, mid| metrics.get_metrics(pid, mid));
    let same_type_count = candidates.len();
    let health = metrics.health.load_full();
    let mut suspended_count = 0usize;
    candidates.retain_mut(|candidate| {
        if let Some(entry) = health.get(&candidate.provider.id) {
            if entry.suspended {
                suspended_count += 1;
                return false;
            }
            candidate.health = entry.health.clone();
        }
        true
    });

    let candidate_summary: Vec<Value> = candidates
        .iter()
        .map(|c| {
            json!({
                "providerId": c.provider.id,
                "providerSlug": c.provider.slug,
                "providerName": c.provider.name,
                "modelId": c.model.id,
                "modelSlug": c.model.slug,
                "modelName": c.model.name,
                "modelType": c.model.model_type,
                "tags": c.model.tags,
                "metrics": c.metrics,
                "health": c.health,
            })
        })
        .collect();

    let request_uid = Uuid::new_v4();
    let signals = extract_request_signals_for_type(model_type, &body);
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
            reason: None,
            candidates,
            target: None,
            fallbacks: Vec::new(),
            continue_routing: false,
            rewrite_response_model: false,
        },
        request: RequestState {
            uid: request_uid.to_string(),
            attempt: 1,
            model_type,
            url: String::new(),
            headers,
            body,
            inject_stream_options: model_type.auto_inject_stream_options(),
            timeout_ms: None,
            retry_status_codes: None,
            signals,
        },
        state: Map::new(),
        reject: None,
    };

    let (ctx, constraints, ingress_headers, ingress_exit) = match run_ingress_hooks(
        catalog,
        engine,
        project,
        call_model,
        model_type,
        request_uid,
        incoming_headers,
        ctx,
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            return Ok(json!({
                "ok": false,
                "stage": "ingress",
                "modelType": model_type.as_str(),
                "endpointPath": endpoint_path,
                "statusCode": 500,
                "error": format!("{err:#}"),
                "candidates": candidate_summary,
                "candidateStats": {
                    "totalEnabled": total_enabled_models,
                    "matchingType": same_type_count,
                    "excludedByType": total_enabled_models.saturating_sub(same_type_count),
                    "excludedSuspended": suspended_count,
                },
                "trace": [],
                "attemptPreviews": [],
            }));
        }
    };

    match ingress_exit {
        IngressExit::Continue => {}
        IngressExit::Rejected(reject) => {
            return Ok(json!({
                "ok": false,
                "stage": "ingress",
                "modelType": model_type.as_str(),
                "endpointPath": endpoint_path,
                "statusCode": reject.status_code,
                "error": reject.message,
                "candidates": candidate_summary,
                "trace": [],
                "attemptPreviews": [],
            }));
        }
        IngressExit::RespondLocal(local) => {
            return Ok(json!({
                "ok": true,
                "stage": "ingress_local",
                "modelType": model_type.as_str(),
                "endpointPath": endpoint_path,
                "localResponse": {
                    "statusCode": local.status_code,
                    "headers": local.headers,
                    "body": local.body,
                },
                "candidates": candidate_summary,
                "trace": [],
                "attemptPreviews": [],
            }));
        }
    }

    let mut trace = Vec::new();
    let route_result = run_route_hooks(
        catalog,
        engine,
        project,
        call_model,
        model_type,
        request_uid,
        &ingress_headers,
        ctx,
        &constraints,
        &health,
        Some(&mut trace),
    )
    .await;

    let (ctx, selected) = match route_result {
        Ok(res) => res,
        Err(RouteHookError::Rejected(reject)) => {
            return Ok(json!({
                "ok": false,
                "stage": "route",
                "modelType": model_type.as_str(),
                "endpointPath": endpoint_path,
                "statusCode": reject.status_code,
                "error": reject.message,
                "validationWarning": validation_warning,
                "candidates": candidate_summary,
                "candidateStats": {
                    "totalEnabled": total_enabled_models,
                    "matchingType": same_type_count,
                    "excludedByType": total_enabled_models.saturating_sub(same_type_count),
                    "excludedSuspended": suspended_count,
                },
                "trace": trace,
                "attemptPreviews": [],
            }));
        }
        Err(RouteHookError::Failed(err)) => {
            return Ok(json!({
                "ok": false,
                "stage": "route",
                "modelType": model_type.as_str(),
                "endpointPath": endpoint_path,
                "statusCode": 500,
                "error": format!("{err:#}"),
                "validationWarning": validation_warning,
                "candidates": candidate_summary,
                "trace": trace,
                "attemptPreviews": [],
            }));
        }
    };

    let Some(sel) = selected else {
        return Ok(json!({
            "ok": false,
            "stage": "route",
            "modelType": model_type.as_str(),
            "endpointPath": endpoint_path,
            "statusCode": 404,
            "error": format!("No enabled route selected a '{}' upstream target", model_type.as_str()),
            "validationWarning": validation_warning,
            "candidates": candidate_summary,
            "candidateStats": {
                "totalEnabled": total_enabled_models,
                "matchingType": same_type_count,
                "excludedByType": total_enabled_models.saturating_sub(same_type_count),
                "excludedSuspended": suspended_count,
            },
            "trace": trace,
            "attemptPreviews": [],
        }));
    };

    let mut attempt_previews = Vec::new();
    for (idx, ep) in std::iter::once(&sel.target)
        .chain(&sel.fallbacks)
        .enumerate()
    {
        let Some((provider, model)) = catalog.find_model(&ep.provider_id, &ep.model_id) else {
            continue;
        };
        let attempt_num = u16::try_from(idx + 1).unwrap_or(u16::MAX);
        match prepare_attempt_context(catalog, &ctx, attempt_num, provider, model, engine).await {
            Ok(StageOutcome::Ready(prepared)) => {
                let safe_headers: BTreeMap<String, String> = prepared
                    .request
                    .headers
                    .into_iter()
                    .map(|(k, v)| {
                        let lower = k.to_ascii_lowercase();
                        if matches!(
                            lower.as_str(),
                            "authorization" | "x-api-key" | "api-key" | "cookie"
                        ) {
                            (k, "[REDACTED]".to_string())
                        } else {
                            (k, v)
                        }
                    })
                    .collect();
                attempt_previews.push(json!({
                    "role": if idx == 0 { "primary" } else { "fallback" },
                    "providerId": provider.id,
                    "providerName": provider.name,
                    "modelId": model.id,
                    "modelName": model.name,
                    "modelType": model.model_type.as_str(),
                    "maxAttempts": ep.max_attempts,
                    "timeoutMs": ep.timeout_ms.or(prepared.request.timeout_ms),
                    "retryStatusCodes": ep.retry_status_codes.as_ref().or(prepared.request.retry_status_codes.as_ref()),
                    "url": prepared.request.url,
                    "headers": safe_headers,
                    "body": prepared.request.body,
                }));
            }
            Ok(StageOutcome::Rejected(reject)) => {
                attempt_previews.push(json!({
                    "role": if idx == 0 { "primary" } else { "fallback" },
                    "providerId": provider.id,
                    "providerName": provider.name,
                    "modelId": model.id,
                    "modelName": model.name,
                    "rejected": { "statusCode": reject.status_code, "message": reject.message },
                }));
            }
            Err(err) => {
                attempt_previews.push(json!({
                    "role": if idx == 0 { "primary" } else { "fallback" },
                    "providerId": provider.id,
                    "providerName": provider.name,
                    "modelId": model.id,
                    "modelName": model.name,
                    "error": format!("{err:#}"),
                }));
            }
        }
    }

    let selected_rule_name = catalog
        .routes
        .iter()
        .find(|r| r.id == sel.rule_id)
        .map(|r| r.name.clone());

    Ok(json!({
        "ok": true,
        "stage": "ready",
        "modelType": model_type.as_str(),
        "endpointPath": endpoint_path,
        "validationWarning": validation_warning,
        "signals": ctx.request.signals,
        "selectedRule": {
            "id": sel.rule_id,
            "name": selected_rule_name,
            "reason": sel.reason,
            "rewriteResponseModel": sel.rewrite_response_model,
            "target": sel.target,
            "fallbacks": sel.fallbacks,
        },
        "candidateStats": {
            "totalEnabled": total_enabled_models,
            "matchingType": same_type_count,
            "excludedByType": total_enabled_models.saturating_sub(same_type_count),
            "excludedSuspended": suspended_count,
        },
        "candidates": candidate_summary,
        "trace": trace,
        "attemptPreviews": attempt_previews,
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::ScriptEngineConfig;
    use crate::models::{
        CallModelConfig, ModelConfig, ProjectConfig, ProviderConfig, RouteRuleConfig, ScriptItem,
    };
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
            ..ScriptItem::default()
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
                        model_type: ModelType::Chat,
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
                        model_type: ModelType::Chat,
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
                allowed_model_types: Vec::new(),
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
                    model_type: ModelType::Chat,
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
                    model_type: None,
                    route_config: None,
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
                    model_type: None,
                    route_config: None,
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
            ModelType::Chat,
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
            ModelType::Chat,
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
                model_type: ModelType::Chat,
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
                model_type: None,
                tags: Vec::new(),
                meta: Map::new(),
            },
            call_model: EntityInfo {
                id: "gpt-6.2-sol".to_string(),
                slug: "gpt-6.2-sol".to_string(),
                name: "GPT 6.2 Sol".to_string(),
                icon: "openai".to_string(),
                model_type: Some(ModelType::Chat),
                tags: Vec::new(),
                meta: Map::new(),
            },
            route_info: None,
            provider: None,
            model: None,
            route: RouteState {
                rule_id: Some("coding-direct-route".to_string()),
                reason: None,
                candidates: Vec::new(),
                target: Some(RouteEndpoint {
                    provider_id: "codex-proxy".to_string(),
                    model_id: "gpt-6.2-sol".to_string(),
                    max_attempts: 1,
                    timeout_ms: None,
                    retry_status_codes: None,
                }),
                fallbacks: Vec::new(),
                continue_routing: false,
                rewrite_response_model: true,
            },
            request: RequestState {
                uid: Uuid::new_v4().to_string(),
                attempt: 1,
                model_type: ModelType::Chat,
                url: String::new(),
                headers: BTreeMap::new(),
                body,
                inject_stream_options: true,
                timeout_ms: None,
                retry_status_codes: None,
                signals: extract_request_signals_for_type(ModelType::Chat, &Map::new()),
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

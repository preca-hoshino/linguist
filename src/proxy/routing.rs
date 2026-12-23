//! Stages ①–③: authenticated request routing and realtime request lifecycle.

pub(crate) mod stages;

use std::sync::Arc;
use std::time::Instant;

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use chrono::Utc;
use serde_json::Value;
use tracing::warn;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::ModelType;
use crate::state::AppState;

use super::dispatch::dispatch_plan;
use super::headers::script_visible_headers;
use super::openai_error;
use stages::{StageOutcome, run_routing_stages};

/// Marks a request failed if its handler is cancelled before the response body takes over.
struct PendingRequestGuard {
    /// Live request registry.
    hub: Arc<crate::realtime::RealtimeHub>,
    /// Root request identifier.
    id: Uuid,
    /// Whether response-body finalization has taken responsibility.
    handed_off: bool,
}

impl Drop for PendingRequestGuard {
    fn drop(&mut self) {
        if !self.handed_off {
            self.hub.update_request(self.id, |item| {
                item.phase = "failed".into();
                item.error_category = Some("cancelled".into());
            });
        }
    }
}

/// Shared Stages ①..③ + upstream dispatch pipeline for `/model/{project_id}/v1/...`.
#[allow(clippy::too_many_lines)]
pub(super) async fn handle_routed_request(
    state: AppState,
    catalog: Arc<RuntimeCatalog>,
    project_id: &str,
    model_type: ModelType,
    body: Value,
    t_ingress: Instant,
    incoming_headers: HeaderMap,
) -> Response {
    let Value::Object(body_map) = body else {
        return openai_error(
            StatusCode::BAD_REQUEST,
            "Request body must be a JSON object",
            "invalid_request_error",
        );
    };
    let Some(requested_model) = body_map
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return openai_error(
            StatusCode::BAD_REQUEST,
            "Missing required 'model' string field",
            "invalid_request_error",
        );
    };

    let parent_uid = Uuid::new_v4();
    let now = Utc::now();
    let project = catalog.find_project_by_slug(project_id);
    let call_model = catalog
        .resolve_project_and_call_model(project_id, &requested_model)
        .map(|(_, model)| model);
    state.realtime.start_request(crate::realtime::LiveRequest {
        request_uid: parent_uid,
        attempt_uid: None,
        route_rule_id: None,
        route_rule_name: None,
        route_rule_icon: None,
        version: 1,
        phase: "received".into(),
        created_at: now,
        updated_at: now,
        project_id: project.map_or_else(|| project_id.to_string(), |p| p.id.clone()),
        project_slug: project.map_or_else(|| project_id.to_string(), |p| p.slug.clone()),
        project_name: project.map_or_else(|| project_id.to_string(), |p| p.name.clone()),
        project_icon: project.map_or_else(String::new, |p| p.icon.clone()),
        call_model_id: call_model.map_or_else(String::new, |m| m.id.clone()),
        call_model_slug: call_model.map_or_else(String::new, |m| m.slug.clone()),
        call_model_name: call_model.map_or_else(String::new, |m| m.name.clone()),
        call_model_icon: call_model.map_or_else(String::new, |m| m.icon.clone()),
        provider_id: String::new(),
        provider_slug: String::new(),
        provider_name: String::new(),
        provider_icon: String::new(),
        model_id: String::new(),
        model_slug: String::new(),
        model_name: String::new(),
        model_icon: String::new(),
        attempt_index: 0,
        status_code: None,
        error_category: None,
        model_type: model_type.as_str().to_string(),
        is_stream: model_type == ModelType::Chat
            && body_map
                .get("stream")
                .and_then(Value::as_bool)
                .unwrap_or(false),
    });
    let mut pending_guard = PendingRequestGuard {
        hub: Arc::clone(&state.realtime),
        id: parent_uid,
        handed_off: false,
    };
    let mut local_outcome = true;
    let response = match run_routing_stages(
        &catalog,
        &state.metrics,
        &state.engine,
        parent_uid,
        project_id,
        model_type,
        &requested_model,
        body_map,
        script_visible_headers(&incoming_headers),
    )
    .await
    {
        Ok(StageOutcome::Ready(plan)) => {
            local_outcome = plan.local_response.is_some();
            let routing_ms = t_ingress.elapsed().as_secs_f64() * 1000.0;
            dispatch_plan(&state, &catalog, parent_uid, plan, routing_ms).await
        }
        Ok(StageOutcome::Rejected(reject)) => {
            let status =
                StatusCode::from_u16(reject.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            state.realtime.update_request(parent_uid, |item| {
                item.phase = "failed".into();
                item.status_code = Some(status.as_u16());
                item.error_category = Some("routing_rejected".into());
            });
            openai_error(status, &reject.message, "script_rejected")
        }
        Err(err) => {
            state.realtime.update_request(parent_uid, |item| {
                item.phase = "failed".into();
                item.status_code = Some(500);
                item.error_category = Some("routing_error".into());
            });
            warn!(target: "linguist::proxy", error = %err, "routing script stage failed");
            openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Routing script execution error: {err}"),
                "script_error",
            )
        }
    };
    if local_outcome && let Some(project) = project {
        crate::health::record_outcome(
            &state,
            parent_uid,
            &project.id,
            if response.status().is_success() {
                "delivered"
            } else {
                "error"
            },
        );
    }
    pending_guard.handed_off = true;
    response
}

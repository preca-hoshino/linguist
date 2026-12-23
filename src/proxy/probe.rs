//! One direct attempt; no ingress, route selection or business metrics.
use super::{
    dispatch::dispatch_plan_inner, routing::stages::RoutingPlan,
    stream_inspector::StreamTelemetryTracker, telemetry::build_inspection_metadata,
};
use crate::{
    catalog::RuntimeCatalog,
    models::{
        EntityInfo, ModelType, RequestLogRecord, RequestState, RouteEndpoint, RouteState,
        ScriptContext, ScriptStage, extract_request_signals_for_type,
    },
    state::AppState,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Executes a bounded system probe against one selected endpoint.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    provider: &str,
    model: &str,
    prompt: &str,
    timeout_ms: u64,
) -> Result<(RequestLogRecord, Value)> {
    let id = Uuid::new_v4();
    let model_type = catalog
        .find_model(provider, model)
        .map_or(ModelType::Chat, |(_, m)| m.model_type);
    ensure!(
        model_type == ModelType::Chat,
        "health probes only support chat models (got '{}')",
        model_type.as_str()
    );
    let entity = |key: &str, name: &str| EntityInfo {
        id: key.into(),
        slug: key.into(),
        name: name.into(),
        icon: String::new(),
        tags: vec![],
        meta: serde_json::Map::default(),
        model_type: Some(model_type),
    };
    let target = RouteEndpoint {
        provider_id: provider.into(),
        model_id: model.into(),
        max_attempts: 1,
        timeout_ms: None,
        retry_status_codes: None,
    };
    let body = serde_json::Map::from_iter([
        ("stream".into(), json!(false)),
        ("messages".into(), json!([{"role":"user","content":prompt}])),
    ]);
    let ctx = ScriptContext {
        stage: ScriptStage::Model,
        project: entity("system", "系统"),
        call_model: entity("health_probe", "健康检测"),
        provider: None,
        model: None,
        route_info: None,
        reject: None,
        state: serde_json::Map::default(),
        route: RouteState {
            rule_id: None,
            target: Some(target.clone()),
            candidates: vec![],
            fallbacks: vec![],
            continue_routing: false,
            rewrite_response_model: false,
            reason: None,
        },
        request: RequestState {
            uid: id.to_string(),
            attempt: 1,
            model_type,
            url: String::new(),
            headers: [("content-type".into(), "application/json".into())].into(),
            signals: extract_request_signals_for_type(model_type, &body),
            body,
            inject_stream_options: false,
            timeout_ms: None,
            retry_status_codes: None,
        },
    };
    let plan = RoutingPlan {
        project_name: "系统".into(),
        call_model_name: "健康检测".into(),
        endpoints: vec![target],
        snapshot_ctx: ctx,
        local_response: None,
    };
    let mut local = state.clone();
    local.metrics = crate::metrics_cache::MetricsCache::new(&state.config.metrics);
    let capture = Arc::new(Mutex::new(None));
    local.probe_record = Some(capture.clone());
    let started = Instant::now();
    let at = chrono::Utc::now();
    let response = tokio::time::timeout(Duration::from_millis(timeout_ms), async {
        let (response, _) = dispatch_plan_inner(&local, catalog, id, plan.clone(), 0.).await;
        let status = i32::from(response.status().as_u16());
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .ok();
        (
            status,
            bytes
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .unwrap_or_default(),
        )
    })
    .await;
    let timeout = response.is_err();
    let (code, payload) = response.unwrap_or((504, Value::Null));
    let captured = capture.lock().ok().and_then(|mut c| c.take());
    let mut record = if let Some(record) = captured {
        record
    } else {
        // A deadline or preparation rejection can precede normal attempt telemetry.
        let mut meta = build_inspection_metadata(
            &local,
            catalog,
            &plan.snapshot_ctx,
            &plan,
            None,
            None,
            None,
            String::new(),
            String::new(),
            id,
            id,
            1,
            code,
            false,
            started,
            at,
            super::AttemptTimings::default(),
        );
        meta.provider_id = provider.into();
        meta.model_id = model.into();
        let (_, mut record) = StreamTelemetryTracker::new(meta)
            .finalize(
                Some(
                    if timeout {
                        "probe timeout"
                    } else {
                        "probe preparation failed"
                    }
                    .into(),
                ),
                None,
            )
            .context("missing probe telemetry")?;
        record.upstream_status_code = None;
        record.upstream_outcome = Some(if timeout { "timeout" } else { "script_error" }.into());
        record.token_source = "upstream_error".into();
        record
    };
    record.total_duration_ms = started.elapsed().as_secs_f64() * 1000.;
    if timeout {
        record.status_code = 504;
        record.upstream_outcome = Some("timeout".into());
    }
    Ok((record, payload))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, MetricsConfig, ScriptEngineConfig};
    use crate::metrics_cache::MetricsCache;
    use crate::models::{CompiledScriptChain, ModelConfig, ProviderConfig};
    use crate::script_engine::ScriptEngine;
    use arc_swap::ArcSwap;

    #[tokio::test]
    async fn probe_rejects_non_chat_models() {
        let catalog = Arc::new(RuntimeCatalog::new(
            vec![ProviderConfig {
                id: "prv_1".into(),
                slug: "prv_1".into(),
                name: "P".into(),
                icon: "openai".into(),
                enabled: true,
                api_key: String::new(),
                scripts: vec![],
                compiled: CompiledScriptChain::default(),
                models: vec![ModelConfig {
                    id: "mdl_embed".into(),
                    provider_id: "prv_1".into(),
                    slug: "embed".into(),
                    name: "Embed".into(),
                    icon: "openai".into(),
                    model_type: ModelType::Embedding,
                    enabled: true,
                    scripts: vec![],
                    compiled: CompiledScriptChain::default(),
                }],
            }],
            vec![],
            vec![],
        ));
        let state = AppState::new(
            AppConfig::default(),
            Arc::new(ArcSwap::from_pointee(RuntimeCatalog::new(
                vec![],
                vec![],
                vec![],
            ))),
            MetricsCache::new(&MetricsConfig::default()),
            ScriptEngine::new(ScriptEngineConfig::default()),
            None,
            None,
        )
        .unwrap();
        let err = run(&state, &catalog, "prv_1", "mdl_embed", "ping", 1000)
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("health probes only support chat models"),
            "unexpected error: {err}"
        );
    }
}

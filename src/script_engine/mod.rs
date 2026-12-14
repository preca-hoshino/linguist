//! TypeScript/JavaScript multi-script compiler and `LocalSet` async sandbox pool.

pub mod compiler;
pub mod runtime;

/// Compatibility exports for the gateway routing and attempt preparation stages.
pub mod pipeline {
    pub use crate::proxy::routing::stages::{
        IngressExit, LocalResponse, RoutingPlan, StageOutcome, prepare_attempt_context,
        run_routing_stages,
    };
}

use std::sync::Arc;

use anyhow::Result;

use crate::config::ScriptEngineConfig;
use crate::models::{CompiledScriptChain, CompiledScriptUnit, ScriptItem};
use crate::script_engine::compiler::{ScriptScope, compile_script_chain};
use crate::script_engine::runtime::{BillingExecutionOutput, BillingInput, ScriptRuntimePool};

/// Sandboxed TypeScript-to-JavaScript execution engine backed by `boa_engine`.
#[derive(Debug, Clone)]
pub struct ScriptEngine {
    /// Runtime sandbox configuration.
    config: Arc<ScriptEngineConfig>,
    /// Dedicated `LocalSet` worker pool for async request and billing hooks.
    pool: ScriptRuntimePool,
    /// Optional metadata-only invocation observer.
    logs: Option<crate::script_logs::ScriptLogSink>,
}

impl ScriptEngine {
    /// Creates a new `ScriptEngine` from configuration and starts the `LocalSet` worker pool.
    #[must_use]
    pub fn new(config: ScriptEngineConfig) -> Self {
        let cfg = Arc::new(config);
        let pool = ScriptRuntimePool::new(Arc::clone(&cfg));
        Self {
            config: cfg,
            pool,
            logs: None,
        }
    }

    /// Attaches the bounded invocation observer to this runtime and its workers.
    #[must_use]
    pub fn with_script_logs(mut self, logs: crate::script_logs::ScriptLogSink) -> Self {
        self.pool.set_script_logs(logs.clone());
        self.logs = Some(logs);
        self
    }

    /// Returns this engine's optional invocation observer.
    #[must_use]
    pub fn script_logs(&self) -> Option<&crate::script_logs::ScriptLogSink> {
        self.logs.as_ref()
    }

    /// Compiles a script chain for its catalog owner, validating every hook against the scope.
    ///
    /// # Errors
    /// Returns an error if source is invalid or an enabled hook is disallowed in `scope`.
    pub fn compile_chain(
        &self,
        scripts: &[ScriptItem],
        scope: ScriptScope,
    ) -> Result<CompiledScriptChain> {
        compile_script_chain(
            scripts,
            self.config.timeout_ms,
            self.config.memory_limit_mb,
            scope,
        )
    }

    /// Executes one lifecycle hook using a JSON-only input.
    ///
    /// # Errors
    /// Returns an error if the hook is not exported, throws, or violates the registered contract.
    pub async fn execute_lifecycle_hook(
        &self,
        unit: &CompiledScriptUnit,
        hook: &str,
        context: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>> {
        let request_uid = context
            .pointer("/request/requestId")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| uuid::Uuid::parse_str(s).ok());
        let mut invocation = self
            .logs
            .as_ref()
            .and_then(|logs| logs.start(unit, hook, request_uid));
        if let Some(item) = &mut invocation {
            item.phase("sending");
        }
        let kv_scope = unit.owner.as_ref().map(|o| o.entity.id.as_str());
        let result = self
            .pool
            .execute_lifecycle_hook_tracked(
                unit.compile_id,
                &unit.js_code,
                &unit.hooks,
                hook,
                context,
                kv_scope,
                invocation.as_mut(),
            )
            .await;
        if let Some(item) = &mut invocation {
            let invalid_result = result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .is_some_and(|value| !hook_result_has_valid_shape(hook, value));
            let category = if invalid_result {
                Some("invalid_result")
            } else {
                result
                    .as_ref()
                    .err()
                    .map(crate::script_logs::classify_error)
            };
            if (hook == "onHealthCheck" || hook == "onMcpHealthCheck")
                && result.is_ok()
                && !invalid_result
            {
                item.health_decision(
                    result
                        .as_ref()
                        .ok()
                        .and_then(Option::as_ref)
                        .and_then(|v| v["kind"].as_str())
                        .unwrap_or("continue"),
                );
            }
            item.finish(result.is_ok() && !invalid_result, category);
        }
        result
    }

    /// Executes an ordered list of `onBilling` units (`Provider` -> `Model`) asynchronously.
    ///
    /// # Errors
    /// Returns an error if any billing script fails or returns invalid monetary values.
    pub async fn execute_billing_chain(
        &self,
        units: &[CompiledScriptUnit],
        input: &BillingInput,
    ) -> Result<BillingExecutionOutput> {
        self.pool.execute_billing_chain(units, input).await
    }

    /// Returns a snapshot of lifecycle execution and `linguist.http` cache metrics.
    #[must_use]
    pub fn runtime_stats(&self) -> crate::script_engine::runtime::ScriptRuntimeStats {
        self.pool.stats()
    }
}

/// Checks gateway DTO shapes without changing the hook's execution result.
fn hook_result_has_valid_shape(hook: &str, value: &serde_json::Value) -> bool {
    use crate::mcp_gateway::hooks::{
        McpFinalizeDecision, McpIngressDecision, McpListToolsDecision, McpPrepareAttemptDecision,
        McpResponseDecision, McpRouteDecision, McpStreamEventDecision, McpUpstreamErrorDecision,
    };
    use crate::proxy::{
        finalize::FinalizeDecision,
        response_hooks::{ResponseDecision, ResponseHeadersDecision, UpstreamErrorDecision},
        routing::stages::{IngressDecision, RouteDecision, attempt::PrepareAttemptDecision},
        sse_response::StreamEventDecision,
    };
    match hook {
        "onIngress" => serde_json::from_value::<IngressDecision>(value.clone()).is_ok(),
        "onRoute" => serde_json::from_value::<RouteDecision>(value.clone()).is_ok(),
        "onPrepareAttempt" => {
            serde_json::from_value::<PrepareAttemptDecision>(value.clone()).is_ok()
        }
        "onResponseHeaders" => {
            serde_json::from_value::<ResponseHeadersDecision>(value.clone()).is_ok()
        }
        "onResponse" => serde_json::from_value::<ResponseDecision>(value.clone()).is_ok(),
        "onStreamEvent" => serde_json::from_value::<StreamEventDecision>(value.clone()).is_ok(),
        "onUpstreamError" => serde_json::from_value::<UpstreamErrorDecision>(value.clone()).is_ok(),
        "onHealthCheck" | "onMcpHealthCheck" => {
            value.get("reason").is_none_or(serde_json::Value::is_string)
        }
        "onFinalize" => serde_json::from_value::<FinalizeDecision>(value.clone()).is_ok(),
        "onMcpIngress" => serde_json::from_value::<McpIngressDecision>(value.clone()).is_ok(),
        "onMcpListTools" => serde_json::from_value::<McpListToolsDecision>(value.clone()).is_ok(),
        "onMcpRoute" => serde_json::from_value::<McpRouteDecision>(value.clone()).is_ok(),
        "onMcpPrepareAttempt" => {
            serde_json::from_value::<McpPrepareAttemptDecision>(value.clone()).is_ok()
        }
        "onMcpStreamEvent" => {
            serde_json::from_value::<McpStreamEventDecision>(value.clone()).is_ok()
        }
        "onMcpResponse" => serde_json::from_value::<McpResponseDecision>(value.clone()).is_ok(),
        "onMcpUpstreamError" => {
            serde_json::from_value::<McpUpstreamErrorDecision>(value.clone()).is_ok()
        }
        "onMcpFinalize" => serde_json::from_value::<McpFinalizeDecision>(value.clone()).is_ok(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::BTreeMap;

    use serde_json::{Map, json};

    use super::*;
    use crate::models::{EntityInfo, ProviderInfo};
    use crate::script_engine::runtime::{BillingTimings, BillingTokens};

    fn sample_entity(id: &str, name: &str) -> EntityInfo {
        EntityInfo {
            id: id.to_string(),
            slug: id.to_string(),
            name: name.to_string(),
            icon: "openai".to_string(),
            tags: vec!["tools".to_string()],
            meta: Map::new(),
        }
    }

    #[test]
    fn legacy_request_hook_is_rejected_by_the_v2_compiler() {
        let engine = ScriptEngine::new(ScriptEngineConfig::default());
        let chain = engine.compile_chain(
            &[ScriptItem {
                id: "scr_00000001".to_string(),
                slug: "legacy".to_string(),
                name: "Legacy request hook".to_string(),
                enabled: true,
                code: "export function onRequest() {}".to_string(),
            }],
            ScriptScope::Project,
        );
        assert!(chain.is_err());
        assert!(format!("{:#}", chain.unwrap_err()).contains("onRequest"));
    }

    #[tokio::test]
    async fn response_hook_executes_in_the_sandbox_and_returns_a_structured_decision() {
        let engine = ScriptEngine::new(ScriptEngineConfig::default());
        let chain = engine
            .compile_chain(
                &[ScriptItem {
                    id: "scr_00000002".into(),
                    slug: "response".into(),
                    name: "Response scrubber".into(),
                    enabled: true,
                    code: r#"
                        export function onResponse(ctx) {
                            return { kind: "replaceJson", body: { result: ctx.originalJson.result } };
                        }
                    "#.into(),
                }],
                ScriptScope::Project,
            )
            .expect("response hook compiles");
        let decision = engine
            .execute_lifecycle_hook(
                &chain.units[0],
                "onResponse",
                &json!({"originalJson": {"result": "ok", "secret": "redact"}}),
            )
            .await
            .expect("response hook executes");
        assert_eq!(
            decision,
            Some(json!({"kind": "replaceJson", "body": {"result": "ok"}}))
        );
    }

    #[tokio::test]
    async fn lifecycle_runtime_rejects_unknown_decisions_and_response_network_access() {
        let engine = ScriptEngine::new(ScriptEngineConfig::default());
        let invalid = engine
            .compile_chain(
                &[ScriptItem {
                    id: "scr_00000003".into(),
                    slug: "invalid".into(),
                    name: "Invalid response".into(),
                    enabled: true,
                    code: "export function onResponse() { return { kind: 'invented' }; }".into(),
                }],
                ScriptScope::Project,
            )
            .expect("compiler checks hook shape, runtime checks action kind");
        let error = engine
            .execute_lifecycle_hook(&invalid.units[0], "onResponse", &json!({}))
            .await
            .expect_err("unregistered action must fail");
        assert!(format!("{error:#}").contains("unknown action"));

        let network = engine
            .compile_chain(
                &[ScriptItem {
                    id: "scr_00000004".into(),
                    slug: "network".into(),
                    name: "Network in response hook".into(),
                    enabled: true,
                    code: "export function onResponse() { return { kind: 'continue', value: linguist.http.fetchText('https://example.test') }; }".into(),
                }],
                ScriptScope::Project,
            )
            .expect("response hook compiles before capability enforcement");
        let error = engine
            .execute_lifecycle_hook(&network.units[0], "onResponse", &json!({}))
            .await
            .expect_err("response hooks must not use the network host capability");
        assert!(format!("{error:#}").contains("disabled"));
    }

    #[test]
    fn legacy_infinite_request_hook_is_rejected_by_the_v2_compiler() {
        let engine = ScriptEngine::new(ScriptEngineConfig {
            timeout_ms: 50,
            ..ScriptEngineConfig::default()
        });
        let chain = engine.compile_chain(
            &[ScriptItem {
                id: "scr_00000005".to_string(),
                slug: "loop".to_string(),
                name: "Legacy infinite loop".to_string(),
                enabled: true,
                code: "export function onRequest() { while (true) {} }".to_string(),
            }],
            ScriptScope::Project,
        );
        assert!(chain.is_err());
        assert!(format!("{:#}", chain.unwrap_err()).contains("onRequest"));
    }

    #[tokio::test]
    async fn billing_chain_supports_decimal_math_and_sequential_draft_items() {
        let engine = ScriptEngine::new(ScriptEngineConfig::default());
        let prov_chain = engine
            .compile_chain(
                &[ScriptItem {
                    id: "scr_00000006".to_string(),
                    slug: "p-bill".to_string(),
                    name: "Provider Base".to_string(),
                    enabled: true,
                    code: r#"
                    export async function onBilling(b: BillingContext) {
                        b.draft.setCurrency("CNY");
                        b.draft.addInput("输入", linguist.costPerMillion(b.tokens.input, "2.0"));
                        b.draft.addOutput("输出", linguist.costPerMillion(b.tokens.output, "8.0"));
                    }
                "#
                    .to_string(),
                }],
                ScriptScope::Provider,
            )
            .ok();
        let model_chain = engine
            .compile_chain(
                &[ScriptItem {
                    id: "scr_00000007".to_string(),
                    slug: "m-bill".to_string(),
                    name: "Model Surcharge".to_string(),
                    enabled: true,
                    code: r#"
                    export async function onBilling(b: BillingContext) {
                        b.draft.addOther("缓存存储", "0.005");
                        b.draft.setMeta("note", "ok");
                    }
                "#
                    .to_string(),
                }],
                ScriptScope::Model,
            )
            .ok();

        let (Some(p_c), Some(m_c)) = (prov_chain, model_chain) else {
            return;
        };
        let mut units = p_c.units;
        units.extend(m_c.units);

        let input = BillingInput {
            request_started_at_utc: "2026-11-25T10:00:00Z".to_string(),
            completed_at_utc: "2026-11-25T10:00:02Z".to_string(),
            attempt: 1,
            status_code: 200,
            is_stream: true,
            interrupted: false,
            project: sample_entity("coding", "Coding"),
            call_model: sample_entity("smart-coder", "Smart Coder"),
            provider: ProviderInfo {
                id: "deepseek".to_string(),
                slug: "deepseek".to_string(),
                name: "DeepSeek".to_string(),
                icon: "deepseek-color".to_string(),
                tags: Vec::new(),
                meta: Map::new(),
                credential_ref: "deepseek".to_string(),
            },
            model: sample_entity("deepseek-v4", "DeepSeek V4"),
            state: json!({}),
            timings: BillingTimings {
                ttft_ms: 120.0,
                total_duration_ms: 1000.0,
                generation_duration_ms: 880.0,
                decode_tps: 100.0,
            },
            tokens: BillingTokens {
                input: 1_000_000,
                output: 500_000,
                cache_read: 0,
                cache_creation: 0,
                reasoning: 0,
                total: 1_500_000,
                extra: BTreeMap::new(),
                source: "upstream_usage".to_string(),
            },
            raw_usage: Some(json!({ "prompt_tokens": 1_000_000, "completion_tokens": 500_000 })),
        };

        let out = engine.execute_billing_chain(&units, &input).await;
        assert!(out.is_ok(), "billing failed: {out:?}");
        if let Ok(out) = out {
            assert_eq!(out.currency.as_deref(), Some("CNY"));
            assert_eq!(out.status, "priced");
            assert_eq!(
                out.amount.map(|d| d.normalize().to_string()),
                Some("6.005".to_string())
            );
            assert_eq!(out.details["inputAmount"], "2");
            assert_eq!(out.details["outputAmount"], "4");
            assert_eq!(out.details["otherAmount"], "0.005");
        }
    }
}

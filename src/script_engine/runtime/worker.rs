//! Bounded worker jobs and dispatch for the script runtime pool.

use std::future::Future;
use std::sync::Arc;

use anyhow::Result;
use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot};

use crate::models::{CompiledScriptUnit, EntityInfo, ScriptSecretMap};
use crate::script_engine::inspector::InspectorExecutionResult;

use super::admission::{
    RuntimeAdmissionPermit, TOTAL_CAPACITY, estimate_json_bytes, estimate_json_map_bytes,
};
use super::vm::{run_billing_chain_local, run_inspector_op_local, run_lifecycle_hook_local};
use super::{BillingExecutionOutput, BillingInput, HttpContext, InspectorJobInput};

/// Estimates the retained payload size without cloning the caller's billing input.
pub(super) fn estimate_billing_job_bytes(
    units: &[CompiledScriptUnit],
    input: &BillingInput,
) -> usize {
    let entity_bytes = |entity: &EntityInfo| {
        entity
            .id
            .len()
            .saturating_add(entity.slug.len())
            .saturating_add(entity.name.len())
            .saturating_add(entity.icon.len())
            .saturating_add(entity.tags.iter().map(String::len).sum::<usize>())
            .saturating_add(estimate_json_map_bytes(&entity.meta))
    };
    let provider_bytes = input
        .provider
        .id
        .len()
        .saturating_add(input.provider.slug.len())
        .saturating_add(input.provider.name.len())
        .saturating_add(input.provider.icon.len())
        .saturating_add(input.provider.credential_ref.len())
        .saturating_add(input.provider.tags.iter().map(String::len).sum::<usize>())
        .saturating_add(estimate_json_map_bytes(&input.provider.meta));
    let tokens_bytes = input.tokens.source.len().saturating_add(
        input
            .tokens
            .extra
            .keys()
            .map(|key| key.len().saturating_add(32))
            .sum::<usize>(),
    );
    let script_bytes = units.iter().fold(0usize, |total, unit| {
        total
            .saturating_add(unit.js_code.len().saturating_mul(2))
            .saturating_add(unit.id.len())
            .saturating_add(unit.name.len())
            .saturating_add(unit.hooks.iter().map(String::len).sum::<usize>())
            .saturating_add(256)
    });
    input
        .request_started_at_utc
        .len()
        .saturating_add(input.completed_at_utc.len())
        .saturating_add(entity_bytes(&input.project))
        .saturating_add(entity_bytes(&input.call_model))
        .saturating_add(provider_bytes)
        .saturating_add(entity_bytes(&input.model))
        .saturating_add(estimate_json_bytes(&input.state))
        .saturating_add(input.raw_usage.as_ref().map_or(16, estimate_json_bytes))
        .saturating_add(tokens_bytes)
        .saturating_add(script_bytes)
        .saturating_add(1024)
}

/// Request sent to a `LocalSet` worker thread.
pub(super) enum RuntimeJob {
    /// Execute one `CompiledScriptUnit` lifecycle hook against a JSON context.
    Lifecycle {
        /// Monotonic compile ID for module factory caching.
        compile_id: u64,
        /// Pre-compiled JS factory source.
        js_code: String,
        /// Registered lifecycle hook name.
        hook: String,
        /// Isolated KV namespace (owner entity ID or compile ID).
        kv_scope: String,
        /// Frozen non-sensitive config for `linguist.config`.
        script_config: Arc<Map<String, Value>>,
        /// Decrypted secrets for `linguist.secrets`.
        script_secrets: ScriptSecretMap,
        /// Worker-start marker for invocation timing.
        marker: Option<crate::script_logs::ExecutionMarker>,
        /// JSON context passed as the hook's sole argument.
        input: Box<Value>,
        /// Completion channel.
        reply: oneshot::Sender<Result<Option<Value>>>,
        /// Dropped after the payload, including when cancelled in the queue.
        admission_permit: RuntimeAdmissionPermit,
    },
    /// Execute an ordered list of `onBilling` units against `BillingInput`.
    Billing {
        /// Compiled units exporting `onBilling` (in `Provider` -> `Model` order).
        units: Vec<CompiledScriptUnit>,
        /// Billing context input.
        input: Box<BillingInput>,
        /// Completion channel.
        reply: oneshot::Sender<Result<BillingExecutionOutput>>,
        /// Dropped after the payload, including when cancelled in the queue.
        admission_permit: RuntimeAdmissionPermit,
    },
    /// Execute a Unity-style Inspector operation (`init`, `render`, `change`, `click`, `reset`, `validate`).
    Inspector {
        /// Complete Inspector job input.
        input: Box<InspectorJobInput>,
        /// Completion channel.
        reply: oneshot::Sender<Result<InspectorExecutionResult>>,
        /// Isolated `editor` admission permit.
        admission_permit: RuntimeAdmissionPermit,
    },
}

impl RuntimeJob {
    /// Whether the caller has cancelled its reply while this job is still queued.
    fn reply_is_closed(&self) -> bool {
        match self {
            Self::Lifecycle { reply, .. } => reply.is_closed(),
            Self::Billing { reply, .. } => reply.is_closed(),
            Self::Inspector { reply, .. } => reply.is_closed(),
        }
    }
}

/// Spawns one single-threaded `LocalSet` Boa worker thread and returns its bounded sender.
pub(super) fn spawn_worker_thread(idx: usize, http_ctx: HttpContext) -> mpsc::Sender<RuntimeJob> {
    // Even a worker receiving all admitted jobs can accept them without a second queue wait.
    let (tx, rx) = mpsc::channel::<RuntimeJob>(TOTAL_CAPACITY);
    let _ = std::thread::Builder::new()
        .name(format!("linguist-js-{idx}"))
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&rt, run_worker(rx, http_ctx));
        });
    tx
}

/// Receives already admitted jobs and runs them cooperatively on this worker.
async fn run_worker(mut rx: mpsc::Receiver<RuntimeJob>, http_ctx: HttpContext) {
    while let Some(job) = rx.recv().await {
        if job.reply_is_closed() {
            continue;
        }
        tokio::task::spawn_local(dispatch_runtime_job(job, http_ctx.clone()));
    }
}

/// Dispatches a single `RuntimeJob` inside the worker thread's `LocalSet`.
async fn dispatch_runtime_job(job: RuntimeJob, hc: HttpContext) {
    match job {
        RuntimeJob::Lifecycle {
            compile_id,
            js_code,
            hook,
            kv_scope,
            script_config,
            script_secrets,
            marker,
            input,
            reply,
            admission_permit,
        } => {
            execute_admitted(reply, admission_permit, async move {
                if let Some(marker) = marker {
                    marker.running();
                }
                run_lifecycle_hook_local(
                    compile_id,
                    &js_code,
                    &hook,
                    &kv_scope,
                    script_config,
                    script_secrets,
                    &input,
                    hc,
                )
                .await
            })
            .await;
        }
        RuntimeJob::Billing {
            units,
            input,
            reply,
            admission_permit,
        } => {
            execute_admitted(reply, admission_permit, async move {
                run_billing_chain_local(&units, &input, hc).await
            })
            .await;
        }
        RuntimeJob::Inspector {
            input,
            reply,
            admission_permit,
        } => {
            execute_admitted(reply, admission_permit, async move {
                run_inspector_op_local(*input, hc).await
            })
            .await;
        }
    }
}

/// Skips a cancelled caller before starting JS. If it cancels mid-flight, dropping
/// `run` also drops its VM, invocation slot, payloads, and outstanding host futures.
/// Cancellation cannot interrupt synchronous JS until it returns control to the worker.
async fn execute_admitted<T>(
    mut reply: oneshot::Sender<Result<T>>,
    permit: RuntimeAdmissionPermit,
    run: impl Future<Output = Result<T>>,
) {
    let result = tokio::select! {
        biased;
        () = reply.closed() => return,
        result = run => result,
    };
    drop(permit);
    let _ = reply.send(result);
}

#[cfg(test)]
mod lifecycle_tests;

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_docs_in_private_items)]

    use std::collections::BTreeMap;

    use serde_json::{Map, json};

    use crate::models::{CompiledScriptUnit, EntityInfo, ProviderInfo};
    use crate::script_engine::runtime::{BillingInput, BillingTimings, BillingTokens};

    use super::estimate_billing_job_bytes;

    fn entity(meta: Map<String, serde_json::Value>) -> EntityInfo {
        EntityInfo {
            id: "entity-id".to_string(),
            slug: "entity".to_string(),
            name: "Entity".to_string(),
            icon: "icon".to_string(),
            model_type: None,
            tags: vec!["tag".to_string()],
            meta,
        }
    }

    fn input() -> BillingInput {
        BillingInput {
            request_started_at_utc: "2026-01-01T00:00:00Z".to_string(),
            completed_at_utc: "2026-01-01T00:00:01Z".to_string(),
            attempt: 1,
            model_type: "chat".to_string(),
            status_code: 200,
            is_stream: false,
            interrupted: false,
            project: entity(Map::new()),
            call_model: entity(Map::new()),
            provider: ProviderInfo {
                id: "provider-id".to_string(),
                slug: "provider".to_string(),
                name: "Provider".to_string(),
                icon: "icon".to_string(),
                tags: vec![],
                meta: Map::new(),
                credential_ref: "provider-id".to_string(),
            },
            model: entity(Map::new()),
            state: json!({}),
            timings: BillingTimings {
                ttft_ms: 0.0,
                total_duration_ms: 1.0,
                generation_duration_ms: 1.0,
                decode_tps: 1.0,
            },
            tokens: BillingTokens {
                input: 1,
                output: 1,
                cache_read: 0,
                cache_creation: 0,
                reasoning: 0,
                total: 2,
                extra: BTreeMap::new(),
                source: "upstream_usage".to_string(),
            },
            raw_usage: None,
        }
    }

    fn unit(js_code: String) -> CompiledScriptUnit {
        CompiledScriptUnit {
            compile_id: 1,
            id: "script-id".to_string(),
            name: "Script".to_string(),
            slug: "script.ts".to_string(),
            owner: None,
            js_code,
            hooks: vec!["onBilling".to_string()],
            has_on_billing: true,
            has_inspector: false,
            config_version: 1,
            resolved_config: std::sync::Arc::new(serde_json::Map::new()),
            resolved_secrets: crate::models::ScriptSecretMap::default(),
            declared_secret_keys: Vec::new(),
        }
    }

    #[test]
    fn billing_estimate_accounts_for_nested_json_metadata_and_script_source() {
        let small_input = input();
        let small_unit = unit("export function onBilling() {}".to_string());
        let baseline = estimate_billing_job_bytes(&[small_unit], &small_input);

        let mut large_input = input();
        let large_blob = "x".repeat(32 * 1024);
        large_input.project.meta.insert(
            "nested".to_string(),
            json!({"items": [{"payload": large_blob.clone()}]}),
        );
        large_input.state = json!({"payload": large_blob});
        let large_unit = unit("x".repeat(16 * 1024));
        let expanded = estimate_billing_job_bytes(&[large_unit], &large_input);

        assert!(expanded >= baseline + 96 * 1024);
    }
}

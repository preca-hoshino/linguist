//! TypeScript annotation stripping, module export transformation, and compile-time
//! extraction/merging of `tags`, `meta`, and exported lifecycle hooks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

mod lexer;
use lexer::{
    ParenKind, TokKind, Token, TypeStop, is_as_assertion_context, is_fn_param_open, is_stmt_start,
    is_var_type_annotation, looks_like_arrow_return, next_non_ws_idx, next_non_ws_is_ident,
    next_non_ws_text, prev_non_ws_idx, skip_interface_decl, skip_type_alias, skip_type_expr,
    skip_until_semi_or_newline, tokenize,
};

/// Monotonic ID generator for compiled script units.
static NEXT_COMPILE_ID: AtomicU64 = AtomicU64::new(1);

/// Metadata for one v2 lifecycle hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookSpec {
    /// Exported hook name.
    pub name: &'static str,
    /// Script object kinds permitted to declare this hook.
    pub allowed_scope: &'static [&'static str],
    /// Whether the hook must be declared with `async`.
    pub is_async: bool,
    /// Host capability required by this hook, if any.
    pub required_capability: Option<&'static str>,
    /// Whether this hook returns a validated action object when defined.
    pub has_decision: bool,
    /// Lifecycle phase used by runtime dispatch and diagnostics.
    pub phase: HookPhase,
}

/// Lifecycle phase assigned to each registered hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookPhase {
    /// Authenticated inbound request preprocessing.
    Ingress,
    /// Route candidate selection.
    Route,
    /// Per-attempt outbound request preparation.
    PrepareAttempt,
    /// Upstream headers before downstream response commit.
    ResponseHeaders,
    /// Complete non-streaming success body transformation.
    Response,
    /// Parsed, non-protected SSE event transformation.
    StreamEvent,
    /// Classified upstream failure handling.
    UpstreamError,
    /// Billing after an upstream attempt.
    Billing,
    /// Request finalization and audit.
    Finalize,
    /// Completed provider probe policy.
    HealthCheck,
    /// Configuration migration and validation.
    Config,
    /// Unity-style Inspector UI construction and editor interaction.
    Inspector,
    /// Script activation/deactivation post-commit lifecycle.
    ScriptLifecycle,
}

/// Version of the single script contract understood by this compiler.
pub const SCRIPT_CONTRACT_VERSION: u32 = 2;

/// Directory object type that owns a script chain. Hook scopes are checked at compile time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptScope {
    /// Project-level request policy.
    Project,
    /// Client-facing model alias rules.
    CallModel,
    /// Route-selection policy.
    Route,
    /// Provider-specific upstream model adapter.
    Model,
    /// Provider-wide upstream adapter.
    Provider,
    /// Downstream MCP HTTP endpoint policy.
    McpEndpoint,
    /// Ordered script-driven MCP route rule.
    McpRoute,
    /// Upstream MCP server adapter.
    McpServer,
    /// Per-tool MCP override adapter.
    McpTool,
}

impl ScriptScope {
    /// Canonical name used in diagnostics and APIs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::CallModel => "callModel",
            Self::Route => "route",
            Self::Model => "model",
            Self::Provider => "provider",
            Self::McpEndpoint => "mcpEndpoint",
            Self::McpRoute => "mcpRoute",
            Self::McpServer => "mcpServer",
            Self::McpTool => "mcpTool",
        }
    }
}

/// All nine catalog scopes permitted for Unity-style Inspector and config lifecycle hooks.
const ALL_SCRIPT_SCOPES: &[&str] = &[
    "project",
    "callModel",
    "route",
    "model",
    "provider",
    "mcpEndpoint",
    "mcpRoute",
    "mcpServer",
    "mcpTool",
];

/// Canonical registry of the lifecycle hooks accepted by the compiler.
pub const HOOK_SPECS: [HookSpec; 27] = [
    HookSpec {
        name: "onIngress",
        allowed_scope: &["project", "callModel"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Ingress,
    },
    HookSpec {
        name: "onRoute",
        allowed_scope: &["route"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Route,
    },
    HookSpec {
        name: "onPrepareAttempt",
        allowed_scope: &["model", "provider"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::PrepareAttempt,
    },
    HookSpec {
        name: "onResponseHeaders",
        allowed_scope: &["provider", "model", "route", "callModel", "project"],
        is_async: false,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::ResponseHeaders,
    },
    HookSpec {
        name: "onResponse",
        allowed_scope: &["provider", "model", "route", "callModel", "project"],
        is_async: false,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Response,
    },
    HookSpec {
        name: "onStreamEvent",
        allowed_scope: &["provider", "model", "route", "callModel", "project"],
        is_async: false,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::StreamEvent,
    },
    HookSpec {
        name: "onUpstreamError",
        allowed_scope: &["provider", "model", "route", "callModel", "project"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::UpstreamError,
    },
    HookSpec {
        name: "onBilling",
        allowed_scope: &["provider", "model"],
        is_async: true,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Billing,
    },
    HookSpec {
        name: "onFinalize",
        allowed_scope: &["route", "callModel", "project"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Finalize,
    },
    HookSpec {
        name: "onHealthCheck",
        allowed_scope: &["provider"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::HealthCheck,
    },
    HookSpec {
        name: "onMcpIngress",
        allowed_scope: &["mcpEndpoint"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Ingress,
    },
    HookSpec {
        name: "onMcpListTools",
        allowed_scope: &["mcpRoute"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Route,
    },
    HookSpec {
        name: "onMcpRoute",
        allowed_scope: &["mcpRoute"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Route,
    },
    HookSpec {
        name: "onMcpPrepareAttempt",
        allowed_scope: &["mcpTool", "mcpServer"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::PrepareAttempt,
    },
    HookSpec {
        name: "onMcpResponse",
        allowed_scope: &["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"],
        is_async: false,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Response,
    },
    HookSpec {
        name: "onMcpStreamEvent",
        allowed_scope: &["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"],
        is_async: false,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::StreamEvent,
    },
    HookSpec {
        name: "onMcpUpstreamError",
        allowed_scope: &["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::UpstreamError,
    },
    HookSpec {
        name: "onMcpBilling",
        allowed_scope: &["mcpServer", "mcpTool"],
        is_async: true,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Billing,
    },
    HookSpec {
        name: "onMcpFinalize",
        allowed_scope: &["mcpRoute", "mcpEndpoint"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::Finalize,
    },
    HookSpec {
        name: "onMcpHealthCheck",
        allowed_scope: &["mcpServer"],
        is_async: true,
        required_capability: None,
        has_decision: true,
        phase: HookPhase::HealthCheck,
    },
    HookSpec {
        name: "onConfigMigrate",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: false,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Config,
    },
    HookSpec {
        name: "onValidate",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: false,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Config,
    },
    HookSpec {
        name: "onInspectorInit",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: true,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Inspector,
    },
    HookSpec {
        name: "onInspector",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: false,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Inspector,
    },
    HookSpec {
        name: "onInspectorReset",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: false,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::Inspector,
    },
    HookSpec {
        name: "onScriptEnable",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: true,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::ScriptLifecycle,
    },
    HookSpec {
        name: "onScriptDisable",
        allowed_scope: ALL_SCRIPT_SCOPES,
        is_async: true,
        required_capability: None,
        has_decision: false,
        phase: HookPhase::ScriptLifecycle,
    },
];

use anyhow::{Context as AnyhowContext, Result, anyhow, bail};
use boa_engine::context::HostHooks;
use boa_engine::job::IdleJobQueue;
use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::realm::Realm;
use boa_engine::{
    Context, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use serde_json::{Map, Value, json};

use crate::models::{
    CompiledScriptChain, CompiledScriptUnit, InspectorFieldMessage, McpRouteBindingDecl, ScriptItem,
};
use crate::script_engine::inspector::builder::{
    InspectorBuildState, build_inspector_ctx_object, build_ui_js_object, clear_inspector_slot_key,
    register_inspector_slot,
};
use crate::script_engine::inspector::{parse_validate_result, validate_config_size};

/// Sandboxed host hooks blocking dynamic `eval`/`Function` compilation and capping buffer sizes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LinguistHostHooks {
    /// Maximum allowed `ArrayBuffer` size in bytes.
    pub max_buffer_bytes: u64,
}

/// Returns a static `LinguistHostHooks` reference for the configured memory limit without leaking per call.
pub(crate) fn host_hooks_for_mb(memory_limit_mb: u64) -> &'static LinguistHostHooks {
    static CACHE: OnceLock<Mutex<HashMap<u64, &'static LinguistHostHooks>>> = OnceLock::new();
    static FALLBACK: LinguistHostHooks = LinguistHostHooks {
        max_buffer_bytes: 32 * 1024 * 1024,
    };
    let clamped = memory_limit_mb.clamp(1, 512);
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        if let Some(existing) = guard.get(&clamped) {
            return existing;
        }
        let leaked: &'static LinguistHostHooks = Box::leak(Box::new(LinguistHostHooks {
            max_buffer_bytes: clamped.saturating_mul(1024 * 1024),
        }));
        guard.insert(clamped, leaked);
        return leaked;
    }
    &FALLBACK
}

impl HostHooks for LinguistHostHooks {
    fn ensure_can_compile_strings(
        &self,
        _realm: Realm,
        _parameters: &[JsString],
        _body: &JsString,
        _direct: bool,
        _context: &mut Context,
    ) -> JsResult<()> {
        Err(JsNativeError::typ()
            .with_message("dynamic eval/Function compilation is disabled in Linguist sandbox")
            .into())
    }

    fn max_buffer_size(&self, _context: &mut Context) -> u64 {
        self.max_buffer_bytes
    }
}

/// Offline compile-time result for a single `ScriptItem`.
#[derive(Debug, Clone)]
struct ExtractedUnit {
    /// Declared `tags`.
    tags: Vec<String>,
    /// Declared `meta` (including any `publishToMeta` inspector projections).
    meta: Map<String, Value>,
    /// Declared `bindings` (`mcpRoute` scope only).
    bindings: Vec<McpRouteBindingDecl>,
    /// Whether the script explicitly exported `bindings`.
    has_bindings_export: bool,
    /// Executable JS factory source.
    js_code: String,
    /// Names of registered v2 lifecycle hooks exported by this unit.
    hooks: Vec<String>,
    /// Whether the v2 onBilling hook is exported.
    has_on_billing: bool,
    /// Whether `onInspector` is exported.
    has_inspector: bool,
    /// Effective schema version (`export const configVersion`, default `1`).
    config_version: i32,
    /// Migrated, default-filled, validated configuration object.
    resolved_config: Map<String, Value>,
    /// Secret keys declared by `onInspector`.
    declared_secret_keys: Vec<String>,
    /// Non-blocking validation warnings from `onValidate`.
    config_warnings: Vec<InspectorFieldMessage>,
}

/// Compiles an ordered script chain and validates each exported hook against its owning scope.
///
/// # Errors
/// Returns an error if an enabled script is invalid or exports a hook disallowed in `scope`.
pub fn compile_script_chain(
    scripts: &[ScriptItem],
    cpu_timeout_ms: u64,
    memory_limit_mb: u64,
    scope: ScriptScope,
) -> Result<CompiledScriptChain> {
    let mut chain = CompiledScriptChain::default();
    let mut seen_tags = HashSet::new();
    let mut seen_secret_keys = HashSet::new();

    for (idx, item) in scripts.iter().enumerate() {
        if !item.enabled {
            continue;
        }
        let unit = compile_single_script(item, scope, cpu_timeout_ms, memory_limit_mb)
            .with_context(|| {
                format!(
                    "script #{} ('{}' / '{}') failed compilation",
                    idx + 1,
                    item.name,
                    item.id
                )
            })?;
        if unit.has_bindings_export && scope != ScriptScope::McpRoute {
            bail!(
                "script '{}' ('{}') export `bindings` is only allowed on mcpRoute objects",
                item.name,
                item.id
            );
        }
        for hook in &unit.hooks {
            let Some(spec) = HOOK_SPECS.iter().find(|spec| spec.name == hook) else {
                bail!(
                    "script '{}' ('{}') exports unregistered hook '{hook}'",
                    item.name,
                    item.id
                );
            };
            if !spec.allowed_scope.contains(&scope.as_str()) {
                bail!(
                    "script '{}' ('{}') hook '{}' is not allowed on {} objects",
                    item.name,
                    item.id,
                    hook,
                    scope.as_str()
                );
            }
        }

        for tag in unit.tags {
            if seen_tags.insert(tag.clone()) {
                chain.tags.push(tag);
            }
        }
        for (k, v) in unit.meta {
            chain.meta.insert(k, v);
        }
        chain.mcp_bindings.extend(unit.bindings);
        if unit.has_inspector {
            chain.has_inspector = true;
        }
        chain.config_version = unit.config_version;
        chain.normalized_config.clone_from(&unit.resolved_config);
        for sk in &unit.declared_secret_keys {
            if seen_secret_keys.insert(sk.clone()) {
                chain.declared_secret_keys.push(sk.clone());
            }
        }
        chain.config_warnings.extend(unit.config_warnings);
        if !unit.hooks.is_empty() {
            chain.units.push(CompiledScriptUnit {
                compile_id: NEXT_COMPILE_ID.fetch_add(1, Ordering::Relaxed),
                id: item.id.clone(),
                name: item.name.clone(),
                slug: item.slug.clone(),
                owner: None,
                js_code: unit.js_code,
                hooks: unit.hooks,
                has_on_billing: unit.has_on_billing,
                has_inspector: unit.has_inspector,
                config_version: unit.config_version,
                resolved_config: Arc::new(unit.resolved_config),
                resolved_secrets: item.resolved_secrets.clone(),
                declared_secret_keys: unit.declared_secret_keys,
            });
        }
    }

    for spec in HOOK_SPECS {
        if chain
            .units
            .iter()
            .any(|unit| unit.hooks.iter().any(|name| name == spec.name))
        {
            chain.hooks.push(spec.name.to_string());
        }
    }
    Ok(chain)
}

/// Registers a minimal offline `linguist` stub inside the compile-time Boa VM so `onInspector`
/// dry-runs can safely call `linguist.kv.get(...)` (returns `null`) and decimal helpers without network access.
fn register_compile_time_linguist_stub(
    boa: &mut Context,
    initial_config: &Map<String, Value>,
) -> Result<()> {
    let config_val = JsValue::from_json(&Value::Object(initial_config.clone()), boa)
        .map_err(|err| anyhow!("failed serializing compile-time config: {err}"))?;
    let config_obj = config_val
        .as_object()
        .cloned()
        .unwrap_or_else(|| boa_engine::JsObject::with_object_proto(boa.intrinsics()));

    let kv_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| Ok(JsValue::null())),
            js_string!("get"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| {
                Err(JsNativeError::typ()
                    .with_message("linguist.kv.set is disabled during compile-time evaluation")
                    .into())
            }),
            js_string!("set"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| {
                Err(JsNativeError::typ()
                    .with_message("linguist.kv.del is disabled during compile-time evaluation")
                    .into())
            }),
            js_string!("del"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| {
                Err(JsNativeError::typ()
                    .with_message("linguist.kv.incr is disabled during compile-time evaluation")
                    .into())
            }),
            js_string!("incr"),
            3,
        )
        .build();

    let http_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| {
                Err(JsNativeError::typ()
                    .with_message("linguist.http is disabled during compile-time evaluation")
                    .into())
            }),
            js_string!("fetchJson"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| {
                Err(JsNativeError::typ()
                    .with_message("linguist.http is disabled during compile-time evaluation")
                    .into())
            }),
            js_string!("fetchText"),
            2,
        )
        .build();

    let secrets_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| Ok(JsValue::null())),
            js_string!("get"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, _ctx| Ok(JsValue::new(false))),
            js_string!("has"),
            1,
        )
        .build();

    let cfg_helper_src = b"((raw) => ({
        get(k, fallback) { return Object.prototype.hasOwnProperty.call(raw, k) && raw[k] !== undefined ? raw[k] : (fallback === undefined ? null : fallback); },
        has(k) { return Object.prototype.hasOwnProperty.call(raw, k) && raw[k] !== undefined; },
        all() { return Object.assign({}, raw); }
    }))";
    let cfg_obj = boa_engine::Script::parse(Source::from_bytes(cfg_helper_src), None, boa)
        .ok()
        .and_then(|s| s.evaluate(boa).ok())
        .and_then(|f| f.as_callable().cloned())
        .and_then(|f| {
            f.call(&JsValue::undefined(), &[config_obj.into()], boa)
                .ok()
        })
        .unwrap_or_else(JsValue::undefined);

    let linguist_obj = ObjectInitializer::new(boa)
        .property(js_string!("kv"), kv_obj, Attribute::READONLY)
        .property(js_string!("http"), http_obj, Attribute::READONLY)
        .property(js_string!("config"), cfg_obj, Attribute::READONLY)
        .property(js_string!("secrets"), secrets_obj, Attribute::READONLY)
        .build();

    boa.register_global_property(js_string!("linguist"), linguist_obj, Attribute::READONLY)
        .map_err(|err| anyhow!("failed registering compile-time linguist stub: {err}"))?;
    Ok(())
}

/// Compiles one script source, evaluates top-level declarations in an isolated offline VM,
/// runs `onConfigMigrate` / `onInspector` dry-run / `onValidate`, and extracts metadata and hooks.
#[allow(clippy::too_many_lines)]
fn compile_single_script(
    item: &ScriptItem,
    scope: ScriptScope,
    cpu_timeout_ms: u64,
    memory_limit_mb: u64,
) -> Result<ExtractedUnit> {
    validate_config_size(&item.config)?;
    let js_factory = prepare_module_factory_js(&item.code)?;
    let mut boa = boa_engine::context::ContextBuilder::new()
        .host_hooks(host_hooks_for_mb(memory_limit_mb))
        .job_queue(Rc::new(IdleJobQueue))
        .build()
        .map_err(|err| anyhow!("failed to initialize compile-time Boa VM: {err}"))?;

    let limits = boa.runtime_limits_mut();
    limits.set_loop_iteration_limit(50_000);
    limits.set_recursion_limit(256);
    limits.set_stack_size_limit(8_192);

    register_compile_time_linguist_stub(&mut boa, &item.config)?;

    let probe = format!(
        "{js_factory}\n\
         const __m = __linguist_module();\n\
         globalThis.__linguist_compile_mod = __m;\n\
         const __names = Object.keys(__m);\n\
         const __metaExports = ['tags', 'meta', 'bindings', 'configVersion'];\n\
         JSON.stringify({{\n\
           tags: __m.tags === undefined ? null : __m.tags,\n\
           meta: __m.meta === undefined ? null : __m.meta,\n\
           bindings: __m.bindings === undefined ? null : __m.bindings,\n\
           configVersion: __m.configVersion === undefined ? null : __m.configVersion,\n\
           exports: __names,\n\
           hooks: __names.filter(name => !__metaExports.includes(name) && typeof __m[name] === 'function'),\n\
           asyncHooks: __names.filter(name => !__metaExports.includes(name) && typeof __m[name] === 'function' && Object.prototype.toString.call(__m[name]) === '[object AsyncFunction]')\n\
         }});"
    );

    let started = Instant::now();
    let timeout = Duration::from_millis(cpu_timeout_ms.max(1));

    let script = boa_engine::Script::parse(Source::from_bytes(probe.as_bytes()), None, &mut boa)
        .map_err(|err| anyhow!("script syntax error: {err}"))?;

    let res = script
        .evaluate(&mut boa)
        .map_err(|err| anyhow!("script top-level evaluation error: {err}"))?;

    if started.elapsed() > timeout {
        bail!(
            "compile-time declaration evaluation exceeded {}ms",
            timeout.as_millis()
        );
    }

    let json_str = res
        .as_string()
        .map(boa_engine::JsString::to_std_string_escaped)
        .ok_or_else(|| anyhow!("compile probe did not return JSON string"))?;
    let parsed: Value =
        serde_json::from_str(&json_str).context("failed to parse compile probe JSON")?;

    let tags = match parsed.get("tags") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for val in arr {
                let Some(s) = val.as_str() else {
                    bail!("exported `tags` must contain only strings");
                };
                out.push(s.to_string());
            }
            out
        }
        Some(_) => bail!("exported `tags` must be an array of strings"),
    };

    let mut meta = match parsed.get("meta") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => bail!("exported `meta` must be a plain object"),
    };

    let bindings = match parsed.get("bindings") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => parse_mcp_route_bindings(arr)?,
        Some(_) => bail!("exported `bindings` must be an array of binding objects"),
    };

    let config_version: i32 = match parsed.get("configVersion") {
        None | Some(Value::Null) => 1,
        Some(Value::Number(n)) => {
            let Some(v) = n.as_i64().and_then(|v| i32::try_from(v).ok()) else {
                bail!("exported `configVersion` must be a positive integer");
            };
            if v < 1 {
                bail!("exported `configVersion` must be >= 1");
            }
            v
        }
        Some(_) => bail!("exported `configVersion` must be a positive integer"),
    };

    let exports = parsed
        .get("exports")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("compile probe did not return exported names"))?
        .iter()
        .map(|name| {
            name.as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("export names must be strings"))
        })
        .collect::<Result<Vec<_>>>()?;
    for name in &exports {
        if name == "onRequest" {
            bail!("legacy export `onRequest` is not supported; export a v2 lifecycle hook by name");
        }
        if name == "default" {
            bail!("default exports are not supported; export named v2 lifecycle hooks");
        }
        if name != "tags"
            && name != "meta"
            && name != "bindings"
            && name != "configVersion"
            && !HOOK_SPECS.iter().any(|spec| spec.name == name)
        {
            bail!("unsupported script export `{name}`");
        }
    }

    let hooks = parsed
        .get("hooks")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("compile probe did not return hook exports"))?
        .iter()
        .map(|hook| {
            hook.as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("hook export names must be strings"))
        })
        .collect::<Result<Vec<_>>>()?;
    let async_hooks = parsed
        .get("asyncHooks")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("compile probe did not return async hook exports"))?
        .iter()
        .map(|hook| {
            hook.as_str()
                .ok_or_else(|| anyhow!("async hook names must be strings"))
        })
        .collect::<Result<Vec<_>>>()?;
    for spec in HOOK_SPECS {
        if exports.iter().any(|name| name == spec.name)
            && !hooks.iter().any(|name| name == spec.name)
        {
            bail!("exported hook `{}` must be a function", spec.name);
        }
        let hook_is_async = async_hooks.contains(&spec.name);
        if hooks.iter().any(|name| name == spec.name) && hook_is_async != spec.is_async {
            let expected = if spec.is_async {
                "async"
            } else {
                "synchronous"
            };
            bail!("hook `{}` must be declared {expected}", spec.name);
        }
    }
    let has_on_billing = hooks.iter().any(|hook| hook == "onBilling");
    let has_inspector = hooks.iter().any(|hook| hook == "onInspector");
    let has_on_migrate = hooks.iter().any(|hook| hook == "onConfigMigrate");
    let has_on_validate = hooks.iter().any(|hook| hook == "onValidate");
    let has_bindings_export = exports.iter().any(|name| name == "bindings");

    let mod_obj = boa
        .global_object()
        .get(js_string!("__linguist_compile_mod"), &mut boa)
        .ok()
        .and_then(|v| v.as_object().cloned());

    let mut working_config = item.config.clone();
    let mut declared_secret_keys = Vec::new();
    let mut config_warnings = Vec::new();

    if let Some(module_obj) = mod_obj {
        // 1. Run `onConfigMigrate` if persisted version lags declared `configVersion`.
        if has_on_migrate && item.config_version < config_version {
            let migrate_fn = module_obj
                .get(js_string!("onConfigMigrate"), &mut boa)
                .map_err(|e| anyhow!("failed reading onConfigMigrate: {e}"))?;
            if let Some(callable) = migrate_fn.as_callable() {
                let mig_input = json!({
                    "fromVersion": item.config_version,
                    "toVersion": config_version,
                    "config": working_config,
                    "scope": scope.as_str(),
                });
                let mig_arg = JsValue::from_json(&mig_input, &mut boa)
                    .map_err(|e| anyhow!("failed converting migrate input: {e}"))?;
                let mig_res = callable
                    .call(&JsValue::undefined(), &[mig_arg], &mut boa)
                    .map_err(|e| anyhow!("onConfigMigrate runtime error: {e}"))?;
                if !mig_res.is_null_or_undefined() {
                    let migrated_json = mig_res
                        .to_json(&mut boa)
                        .map_err(|e| anyhow!("onConfigMigrate result is not JSON: {e}"))?;
                    let Some(obj) = migrated_json.as_object() else {
                        bail!("onConfigMigrate must return a plain config object");
                    };
                    validate_config_size(obj)?;
                    working_config.clone_from(obj);
                }
            }
        }

        // Collect known secret keys for `ctx.hasSecret(...)` during compile-time probe.
        let mut stored_secret_keys: HashSet<String> = item.secret_keys.iter().cloned().collect();
        for k in item.resolved_secrets.keys_vec() {
            stored_secret_keys.insert(k);
        }
        if let Some(updates) = &item.secret_values {
            for (k, v) in updates {
                match v {
                    Some(s) if !s.is_empty() => {
                        stored_secret_keys.insert(k.clone());
                    }
                    _ => {
                        stored_secret_keys.remove(k);
                    }
                }
            }
        }

        let base_ctx = json!({
            "scope": scope.as_str(),
            "mode": "compile",
            "entity": {
                "id": "",
                "slug": "",
                "name": "",
                "icon": "",
                "enabled": true,
                "tags": tags,
                "meta": meta,
            },
            "script": {
                "id": item.id,
                "slug": item.slug,
                "name": item.name,
                "enabled": item.enabled,
            },
            "uiState": {},
            "errors": {},
        });

        // 2. Dry-run `onInspector` to validate UI construction, fill defaults, and collect `publishToMeta`.
        if has_inspector {
            let insp_fn = module_obj
                .get(js_string!("onInspector"), &mut boa)
                .map_err(|e| anyhow!("failed reading onInspector: {e}"))?;
            if let Some(callable) = insp_fn.as_callable() {
                let cfg_js_val =
                    JsValue::from_json(&Value::Object(working_config.clone()), &mut boa).map_err(
                        |e| anyhow!("failed converting config for onInspector probe: {e}"),
                    )?;
                let cfg_js_obj = cfg_js_val
                    .as_object()
                    .cloned()
                    .ok_or_else(|| anyhow!("config must be a JSON object"))?;
                let build_state = InspectorBuildState::new(
                    cfg_js_obj.clone(),
                    Map::new(),
                    BTreeMap::new(),
                    stored_secret_keys.clone(),
                    false,
                );
                let (state_rc, slot_guard) = register_inspector_slot(&mut boa, build_state);
                let ui_obj = build_ui_js_object(&mut boa);
                let ctx_obj = build_inspector_ctx_object(&mut boa, &base_ctx)?;
                let call_res = callable.call(
                    &JsValue::undefined(),
                    &[ui_obj.into(), cfg_js_obj.clone().into(), ctx_obj.into()],
                    &mut boa,
                );
                if let Err(err) = call_res {
                    drop(slot_guard);
                    clear_inspector_slot_key(&mut boa);
                    bail!("onInspector compile-time validation error: {err}");
                }
                let updated_cfg = JsValue::from(cfg_js_obj)
                    .to_json(&mut boa)
                    .map_err(|e| anyhow!("onInspector mutated config into non-JSON: {e}"))?;
                if let Some(map) = updated_cfg.as_object() {
                    validate_config_size(map)?;
                    working_config.clone_from(map);
                }
                {
                    let st = state_rc.borrow();
                    declared_secret_keys.clone_from(&st.declared_secret_keys);
                    for (k, v) in &st.published_meta {
                        meta.insert(k.clone(), v.clone());
                    }
                    // Ensure secret keys never leak into plaintext config.
                    for sk in &declared_secret_keys {
                        working_config.remove(sk);
                    }
                }
                drop(slot_guard);
                clear_inspector_slot_key(&mut boa);
            }
        }

        // 3. Run `onValidate(config, ctx)` synchronously to enforce schema invariants on every save.
        if has_on_validate {
            let val_fn = module_obj
                .get(js_string!("onValidate"), &mut boa)
                .map_err(|e| anyhow!("failed reading onValidate: {e}"))?;
            if let Some(callable) = val_fn.as_callable() {
                let cfg_js_val =
                    JsValue::from_json(&Value::Object(working_config.clone()), &mut boa)
                        .map_err(|e| anyhow!("failed converting config for onValidate: {e}"))?;
                let cfg_js_obj = cfg_js_val
                    .as_object()
                    .cloned()
                    .ok_or_else(|| anyhow!("config must be a JSON object"))?;
                let build_state = InspectorBuildState::new(
                    cfg_js_obj.clone(),
                    Map::new(),
                    BTreeMap::new(),
                    stored_secret_keys,
                    false,
                );
                let (_state_rc, slot_guard) = register_inspector_slot(&mut boa, build_state);
                let ctx_obj = build_inspector_ctx_object(&mut boa, &base_ctx)?;
                let res = callable.call(
                    &JsValue::undefined(),
                    &[cfg_js_obj.into(), ctx_obj.into()],
                    &mut boa,
                );
                drop(slot_guard);
                clear_inspector_slot_key(&mut boa);
                let val_out = res.map_err(|e| anyhow!("onValidate runtime error: {e}"))?;
                if !val_out.is_null_or_undefined() {
                    let raw_json = val_out
                        .to_json(&mut boa)
                        .map_err(|e| anyhow!("onValidate result is not JSON: {e}"))?;
                    let (valid, errors, warnings, normalized) = parse_validate_result(&raw_json)?;
                    if !valid {
                        let summary = errors
                            .iter()
                            .map(|e| match &e.key {
                                Some(k) => format!("{k}: {}", e.message),
                                None => e.message.clone(),
                            })
                            .collect::<Vec<_>>()
                            .join("; ");
                        bail!("config_validation_failed: {summary}");
                    }
                    if let Some(norm) = normalized {
                        working_config = norm;
                        for sk in &declared_secret_keys {
                            working_config.remove(sk);
                        }
                    }
                    config_warnings = warnings;
                }
            }
        }

        if started.elapsed() > timeout {
            bail!("compile-time validation exceeded {}ms", timeout.as_millis());
        }
    }

    Ok(ExtractedUnit {
        tags,
        meta,
        bindings,
        has_bindings_export,
        js_code: js_factory,
        hooks,
        has_on_billing,
        has_inspector,
        config_version,
        resolved_config: working_config,
        declared_secret_keys,
        config_warnings,
    })
}

/// Parses and validates compile-time `export const bindings = [...]` entries for MCP route scripts.
#[allow(clippy::too_many_lines)]
fn parse_mcp_route_bindings(arr: &[Value]) -> Result<Vec<McpRouteBindingDecl>> {
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            bail!("bindings[{idx}] must be an object");
        };

        let mut endpoints = Vec::new();
        if let Some(ep) = obj.get("endpoint").and_then(Value::as_str) {
            let trimmed = ep.trim();
            if !trimmed.is_empty() {
                endpoints.push(trimmed.to_string());
            }
        }
        if let Some(eps) = obj.get("endpoints") {
            let Some(ep_arr) = eps.as_array() else {
                bail!("bindings[{idx}].endpoints must be an array of strings");
            };
            for val in ep_arr {
                let Some(s) = val.as_str() else {
                    bail!("bindings[{idx}].endpoints must contain only strings");
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() && !endpoints.iter().any(|e| e == trimmed) {
                    endpoints.push(trimmed.to_string());
                }
            }
        }
        if endpoints.is_empty() {
            bail!("bindings[{idx}] requires non-empty `endpoint` or `endpoints`");
        }

        let server = obj
            .get("server")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("bindings[{idx}] requires non-empty string `server`"))?
            .to_string();

        let mut fallbacks = Vec::new();
        if let Some(fb) = obj.get("fallbackServer").and_then(Value::as_str) {
            let trimmed = fb.trim();
            if !trimmed.is_empty() && trimmed != server {
                fallbacks.push(trimmed.to_string());
            }
        }
        if let Some(fbs) = obj.get("fallbacks") {
            let Some(fb_arr) = fbs.as_array() else {
                bail!("bindings[{idx}].fallbacks must be an array of strings");
            };
            for val in fb_arr {
                let Some(s) = val.as_str() else {
                    bail!("bindings[{idx}].fallbacks must contain only strings");
                };
                let trimmed = s.trim();
                if !trimmed.is_empty()
                    && trimmed != server
                    && !fallbacks.iter().any(|f| f == trimmed)
                {
                    fallbacks.push(trimmed.to_string());
                }
            }
        }

        let enabled = match obj.get("enabled") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => bail!("bindings[{idx}].enabled must be a boolean"),
        };

        let namespace_prefix = obj
            .get("namespacePrefix")
            .or_else(|| obj.get("prefix"))
            .map(|v| {
                v.as_str()
                    .map(|s| s.trim().to_string())
                    .ok_or_else(|| anyhow!("bindings[{idx}].prefix must be a string"))
            })
            .transpose()?
            .unwrap_or_default();

        let allow_tools = match obj.get("allowTools") {
            None | Some(Value::Null) => None,
            Some(Value::Array(list)) => {
                let mut parsed_list = Vec::with_capacity(list.len());
                for val in list {
                    let Some(s) = val.as_str() else {
                        bail!("bindings[{idx}].allowTools must contain only strings");
                    };
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        parsed_list.push(trimmed.to_string());
                    }
                }
                Some(parsed_list)
            }
            Some(_) => bail!("bindings[{idx}].allowTools must be an array of strings"),
        };

        let deny_tools = match obj.get("denyTools") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => {
                let mut parsed_list = Vec::with_capacity(list.len());
                for val in list {
                    let Some(s) = val.as_str() else {
                        bail!("bindings[{idx}].denyTools must contain only strings");
                    };
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        parsed_list.push(trimmed.to_string());
                    }
                }
                parsed_list
            }
            Some(_) => bail!("bindings[{idx}].denyTools must be an array of strings"),
        };

        let read_only_only = match obj.get("readOnlyOnly").or_else(|| obj.get("readOnly")) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => bail!("bindings[{idx}].readOnly must be a boolean"),
        };

        out.push(McpRouteBindingDecl {
            endpoints,
            server,
            fallbacks,
            enabled,
            namespace_prefix,
            allow_tools,
            deny_tools,
            read_only_only,
        });
    }
    Ok(out)
}

/// Transforms named ES module exports into a `function __linguist_module()` factory.
/// Only `tags`, `meta`, and registered v2 lifecycle hooks are allowed. Legacy inline statements,
/// `onRequest`, default exports, and unknown exports return errors.
///
/// # Errors
/// Returns an error for unsupported exports or legacy inline source.
pub fn prepare_module_factory_js(source: &str) -> Result<String> {
    let stripped = strip_typescript_annotations(source);
    let tokens = tokenize(&stripped);
    let (body, exports) = rewrite_exports(&tokens);

    if exports.is_empty() {
        if body.trim().is_empty() {
            return Ok("function __linguist_module() { return {}; }".to_string());
        }
        bail!("legacy inline scripts are not supported; use named exports");
    }

    let mut seen_exports = HashSet::new();
    for (export_name, _) in &exports {
        if !seen_exports.insert(export_name) {
            bail!("duplicate export `{export_name}`");
        }
        if export_name == "onRequest" {
            bail!("legacy export `onRequest` is not supported; export a v2 lifecycle hook by name");
        }
        if export_name == "default" {
            bail!("default exports are not supported; export named v2 lifecycle hooks");
        }
        if export_name != "tags"
            && export_name != "meta"
            && export_name != "bindings"
            && export_name != "configVersion"
            && !HOOK_SPECS.iter().any(|spec| spec.name == export_name)
        {
            bail!("unsupported script export `{export_name}`");
        }
    }

    let ret_entries = exports
        .into_iter()
        .map(|(export_name, local_name)| format!("{export_name}: {local_name}"))
        .collect::<Vec<_>>();

    Ok(format!(
        "function __linguist_module() {{\n{body}\n  return {{ {} }};\n}}",
        ret_entries.join(", ")
    ))
}

/// Rewrites top-level `export` declarations into ordinary local bindings and returns
/// `(rewritten_body, vec_of_(export_name, local_expr))`.
fn rewrite_exports(tokens: &[Token]) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(tokens.len() * 4);
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        let at_top = brace_depth == 0 && paren_depth == 0 && bracket_depth == 0;

        if at_top
            && tok.kind == TokKind::Ident
            && tok.text == "export"
            && is_stmt_start(tokens, i)
            && let Some((next_idx, emitted, mut found)) = try_rewrite_export_stmt(tokens, i)
        {
            out.push_str(&emitted);
            exports.append(&mut found);
            i = next_idx;
            continue;
        }

        if !matches!(
            tok.kind,
            TokKind::Whitespace | TokKind::Comment | TokKind::String | TokKind::Template
        ) {
            match tok.text.as_str() {
                "{" => brace_depth += 1,
                "}" => brace_depth = brace_depth.saturating_sub(1),
                "(" => paren_depth += 1,
                ")" => paren_depth = paren_depth.saturating_sub(1),
                "[" => bracket_depth += 1,
                "]" => bracket_depth = bracket_depth.saturating_sub(1),
                _ => {}
            }
        }
        out.push_str(&tok.text);
        i += 1;
    }

    (out, exports)
}

/// Attempts to rewrite one top-level `export ...` construct starting at token `export_idx`.
/// Result of rewriting one `export` statement: `(next_token_idx, js_code, exported_names)`.
type ExportRewrite = (usize, String, Vec<(String, String)>);

/// Attempts to rewrite one `export` statement starting at `export_idx`.
fn try_rewrite_export_stmt(tokens: &[Token], export_idx: usize) -> Option<ExportRewrite> {
    let mut cursor = next_non_ws_idx(tokens, export_idx)?;
    let first = &tokens[cursor];

    if first.kind == TokKind::Ident && first.text == "default" {
        let after_def = next_non_ws_idx(tokens, cursor)?;
        return Some((
            after_def,
            "const __linguist_default = ".to_string(),
            vec![("default".to_string(), "__linguist_default".to_string())],
        ));
    }

    if first.kind == TokKind::Ident && first.text == "async" {
        let fn_idx = next_non_ws_idx(tokens, cursor)?;
        if tokens[fn_idx].kind == TokKind::Ident && tokens[fn_idx].text == "function" {
            let name_idx = next_non_ws_idx(tokens, fn_idx)?;
            if tokens[name_idx].kind == TokKind::Ident {
                let name = tokens[name_idx].text.clone();
                return Some((cursor, String::new(), vec![(name.clone(), name)]));
            }
        }
        return None;
    }

    if first.kind == TokKind::Ident && first.text == "function" {
        let name_idx = next_non_ws_idx(tokens, cursor)?;
        if tokens[name_idx].kind == TokKind::Ident {
            let name = tokens[name_idx].text.clone();
            return Some((cursor, String::new(), vec![(name.clone(), name)]));
        }
        return None;
    }

    if first.kind == TokKind::Ident && matches!(first.text.as_str(), "const" | "let" | "var") {
        let name_idx = next_non_ws_idx(tokens, cursor)?;
        if tokens[name_idx].kind == TokKind::Ident {
            let name = tokens[name_idx].text.clone();
            return Some((cursor, String::new(), vec![(name.clone(), name)]));
        }
        return None;
    }

    if first.text == "{" {
        cursor += 1;
        let mut inner = Vec::new();
        while cursor < tokens.len() && tokens[cursor].text != "}" {
            if tokens[cursor].kind == TokKind::Ident {
                let local = tokens[cursor].text.clone();
                if next_non_ws_text(tokens, cursor) == Some("as")
                    && let Some(as_idx) = next_non_ws_idx(tokens, cursor)
                    && let Some(alias_idx) = next_non_ws_idx(tokens, as_idx)
                    && tokens[alias_idx].kind == TokKind::Ident
                {
                    inner.push((tokens[alias_idx].text.clone(), local));
                    cursor = alias_idx + 1;
                    continue;
                }
                inner.push((local.clone(), local));
            }
            cursor += 1;
        }
        if cursor < tokens.len() && tokens[cursor].text == "}" {
            cursor += 1;
            if let Some(semi) = next_non_ws_idx(tokens, cursor - 1)
                && tokens[semi].text == ";"
            {
                cursor = semi + 1;
            }
        }
        return Some((cursor, String::new(), inner));
    }

    None
}

/// Mutable parser state tracked while stripping TypeScript annotations.
struct StripState {
    /// Emitted JavaScript code.
    out: String,
    /// Current token index.
    idx: usize,
    /// Open parenthesis classification stack.
    paren_stack: Vec<ParenKind>,
    /// Current ternary `?` depth inside the active statement.
    ternary_depth: usize,
}

/// Lexer-aware TypeScript annotation stripper that preserves string literals,
/// template literals, and comments untouched while stripping:
/// - `interface Foo { ... }` and `type Foo = ...;` declarations
/// - `import type ...;` lines
/// - variable `: Type` annotations (`const x: number = 1`)
/// - parameter `: Type` / `?: Type` annotations (`(ctx: ScriptContext)`)
/// - return `: Type` annotations (`): ScriptContext | void {` or `): number =>`)
/// - `as Type` and `satisfies Type` assertions
#[must_use]
pub fn strip_typescript_annotations(input: &str) -> String {
    let tokens = tokenize(input);
    let mut state = StripState {
        out: String::with_capacity(input.len()),
        idx: 0,
        paren_stack: Vec::new(),
        ternary_depth: 0,
    };

    while state.idx < tokens.len() {
        let tok = &tokens[state.idx];

        if matches!(
            tok.kind,
            TokKind::Whitespace | TokKind::Comment | TokKind::String | TokKind::Template
        ) {
            state.out.push_str(&tok.text);
            state.idx += 1;
            continue;
        }

        if let Some(next_idx) = try_strip_top_level_ts_decl(&tokens, state.idx) {
            state.idx = next_idx;
            continue;
        }

        if tok.kind == TokKind::Ident
            && matches!(tok.text.as_str(), "as" | "satisfies")
            && is_as_assertion_context(&tokens, state.idx)
        {
            state.idx = skip_type_expr(&tokens, state.idx + 1, TypeStop::AsExpr);
            continue;
        }

        step_punctuation_or_emit(&tokens, &mut state);
    }

    state.out
}

/// Attempts to skip `interface`, `type`, `import type`, or `export interface/type` declarations.
fn try_strip_top_level_ts_decl(tokens: &[Token], i: usize) -> Option<usize> {
    let tok = &tokens[i];
    if tok.kind != TokKind::Ident || !is_stmt_start(tokens, i) {
        return None;
    }
    if tok.text == "interface" {
        return Some(skip_interface_decl(tokens, i));
    }
    if tok.text == "type" && next_non_ws_is_ident(tokens, i) {
        return Some(skip_type_alias(tokens, i));
    }
    if tok.text == "import" && next_non_ws_text(tokens, i) == Some("type") {
        return Some(skip_until_semi_or_newline(tokens, i));
    }
    if tok.text == "export"
        && let Some(ni) = next_non_ws_idx(tokens, i)
        && tokens[ni].kind == TokKind::Ident
    {
        if tokens[ni].text == "interface" {
            return Some(skip_interface_decl(tokens, ni));
        }
        if tokens[ni].text == "type" && next_non_ws_is_ident(tokens, ni) {
            return Some(skip_type_alias(tokens, ni));
        }
    }
    None
}

/// Processes punctuation tokens (`?`, `(`, `)`, `:`, `;`, `<`) or emits the token text unchanged.
fn step_punctuation_or_emit(tokens: &[Token], state: &mut StripState) {
    let i = state.idx;
    let tok = &tokens[i];

    if tok.kind == TokKind::Punct && tok.text == "?" {
        if matches!(state.paren_stack.last(), Some(ParenKind::FnParams))
            && next_non_ws_text(tokens, i) == Some(":")
            && let Some(colon_idx) = next_non_ws_idx(tokens, i)
        {
            state.idx = skip_type_expr(tokens, colon_idx + 1, TypeStop::Param);
            return;
        }
        state.ternary_depth = state.ternary_depth.saturating_add(1);
    } else if tok.kind == TokKind::Punct && tok.text == "<" {
        if let Some(after_generics) = try_skip_call_generics(tokens, i) {
            state.idx = after_generics;
            return;
        }
    } else if tok.kind == TokKind::Punct && tok.text == "(" {
        let kind = if is_fn_param_open(tokens, i) {
            ParenKind::FnParams
        } else {
            ParenKind::Expr
        };
        state.paren_stack.push(kind);
    } else if tok.kind == TokKind::Punct && tok.text == ")" {
        let popped = state.paren_stack.pop();
        state.out.push_str(&tok.text);
        state.idx += 1;
        if (matches!(popped, Some(ParenKind::FnParams))
            || looks_like_arrow_return(tokens, state.idx))
            && let Some(colon_idx) = next_non_ws_idx(tokens, state.idx - 1)
            && tokens[colon_idx].text == ":"
        {
            state.idx = skip_type_expr(tokens, colon_idx + 1, TypeStop::ReturnType);
        }
        return;
    } else if tok.kind == TokKind::Punct && tok.text == ":" {
        if matches!(state.paren_stack.last(), Some(ParenKind::FnParams)) {
            state.idx = skip_type_expr(tokens, i + 1, TypeStop::Param);
            return;
        }
        if state.ternary_depth > 0 {
            state.ternary_depth = state.ternary_depth.saturating_sub(1);
        } else if is_var_type_annotation(tokens, i) {
            state.idx = skip_type_expr(tokens, i + 1, TypeStop::VarDecl);
            return;
        }
    } else if tok.kind == TokKind::Punct && tok.text == ";" {
        state.ternary_depth = 0;
    }

    state.out.push_str(&tok.text);
    state.idx += 1;
}

/// Strips explicit type arguments on generic calls like `fetchJson<{ ttl?: number }>(...)`.
fn try_skip_call_generics(tokens: &[Token], open_angle: usize) -> Option<usize> {
    let prev = prev_non_ws_idx(tokens, open_angle)?;
    if tokens[prev].kind != TokKind::Ident {
        return None;
    }
    let mut depth = 0usize;
    let mut i = open_angle;
    while i < tokens.len() {
        let t = &tokens[i];
        if t.kind == TokKind::String || t.kind == TokKind::Template {
            return None;
        }
        match t.text.as_str() {
            "<" => depth += 1,
            ">" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if next_non_ws_text(tokens, i) == Some("(") {
                        return Some(i + 1);
                    }
                    return None;
                }
            }
            ";" => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parenthesis classification for TS parameter list tracking.
#[cfg(test)]
mod v2_contract_tests {
    #![allow(
        clippy::assert_is_empty,
        clippy::cloned_ref_to_slice_refs,
        clippy::expect_used,
        clippy::needless_raw_string_hashes,
        clippy::unwrap_used
    )]
    use super::{HOOK_SPECS, SCRIPT_CONTRACT_VERSION, ScriptScope, compile_script_chain};
    use crate::models::ScriptItem;

    fn item(code: &str) -> ScriptItem {
        ScriptItem {
            id: "scr_00000001".into(),
            slug: "script-1".into(),
            name: "Script One".into(),
            enabled: true,
            code: code.into(),
            ..ScriptItem::default()
        }
    }

    #[test]
    fn registry_is_v2_and_contains_lifecycle_hooks_in_order() {
        assert_eq!(SCRIPT_CONTRACT_VERSION, 2);
        let names: Vec<_> = HOOK_SPECS.iter().map(|spec| spec.name).collect();
        assert_eq!(
            names,
            [
                "onIngress",
                "onRoute",
                "onPrepareAttempt",
                "onResponseHeaders",
                "onResponse",
                "onStreamEvent",
                "onUpstreamError",
                "onBilling",
                "onFinalize",
                "onHealthCheck",
                "onMcpIngress",
                "onMcpListTools",
                "onMcpRoute",
                "onMcpPrepareAttempt",
                "onMcpResponse",
                "onMcpStreamEvent",
                "onMcpUpstreamError",
                "onMcpBilling",
                "onMcpFinalize",
                "onMcpHealthCheck",
                "onConfigMigrate",
                "onValidate",
                "onInspectorInit",
                "onInspector",
                "onInspectorReset",
                "onScriptEnable",
                "onScriptDisable",
            ]
        );
    }

    #[test]
    fn compiles_named_v2_hooks_without_claiming_request_runtime_support() {
        let source = r#"
            export async function onFinalize() {}
            export function onResponse() {}
        "#;
        let chain = compile_script_chain(&[item(source)], 1_000, 32, ScriptScope::Project)
            .expect("project v2 hooks compile");
        assert_eq!(chain.hooks, ["onResponse", "onFinalize"]);
        assert_eq!(chain.units.len(), 1);
        assert_eq!(chain.units[0].hooks, ["onFinalize", "onResponse"]);
        assert!(!chain.units[0].has_on_billing);

        let billing = compile_script_chain(
            &[item("export async function onBilling() {}")],
            1_000,
            32,
            ScriptScope::Model,
        )
        .expect("model billing hook compiles");
        assert_eq!(billing.hooks, ["onBilling"]);
        assert!(billing.units[0].has_on_billing);
    }

    #[test]
    fn rejects_legacy_inline_default_unknown_and_incorrect_hook_definitions() {
        for code in [
            "ctx.request.body.x = 1;",
            "export default function legacy() {}",
            "export function onRequest() {}",
            "export function onUnregistered() {}",
            "export function onIngress() {}",
            "export async function onResponse() {}",
            "export const onResponse = 42;",
        ] {
            assert!(
                compile_script_chain(&[item(code)], 1_000, 32, ScriptScope::Project).is_err(),
                "accepted: {code}"
            );
        }
    }

    #[test]
    #[allow(clippy::assert_is_empty)]
    fn accepts_metadata_exports_without_runtime_units() {
        let chain = compile_script_chain(
            &[item(
                "export const tags = ['vision']; export const meta = { maxTokens: 12 };",
            )],
            1_000,
            32,
            ScriptScope::Project,
        )
        .expect("metadata-only script compiles");
        assert_eq!(chain.tags, ["vision"]);
        assert_eq!(chain.meta["maxTokens"], 12);
        assert!(chain.units.is_empty());
        assert!(chain.hooks.is_empty());
    }

    #[test]
    #[allow(clippy::cloned_ref_to_slice_refs)]
    fn scoped_compilation_accepts_only_hooks_allowed_on_the_owner() {
        let ingress = item("export async function onIngress() {}");
        assert!(compile_script_chain(&[ingress.clone()], 1_000, 32, ScriptScope::Project).is_ok());
        assert!(compile_script_chain(&[ingress], 1_000, 32, ScriptScope::Provider).is_err());

        let route = item("export async function onRoute() {}");
        assert!(compile_script_chain(&[route.clone()], 1_000, 32, ScriptScope::Route).is_ok());
        assert!(compile_script_chain(&[route], 1_000, 32, ScriptScope::CallModel).is_err());

        let billing = item("export async function onBilling() {}");
        assert!(compile_script_chain(&[billing.clone()], 1_000, 32, ScriptScope::Model).is_ok());
        assert!(compile_script_chain(&[billing], 1_000, 32, ScriptScope::Project).is_err());
    }

    #[test]
    #[allow(clippy::assert_is_empty)]
    fn disabled_scripts_do_not_contribute_metadata_or_hooks() {
        let mut disabled = item("export function onResponse() {}");
        disabled.enabled = false;
        let chain = compile_script_chain(&[disabled], 1_000, 32, ScriptScope::Project)
            .expect("disabled unit is skipped");
        assert!(chain.units.is_empty());
        assert!(chain.hooks.is_empty());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn scoped_compilation_validates_every_hook_in_a_unit() {
        let mixed = item("export function onResponse() {} export async function onRoute() {}");
        let err = compile_script_chain(&[mixed], 1_000, 32, ScriptScope::Project)
            .expect_err("onRoute is invalid in the project scope");
        assert!(format!("{err:#}").contains("onRoute"));
    }

    #[test]
    fn registry_execution_contract_matches_compiler_validation() {
        let scope_from_name = |scope: &str| match scope {
            "project" => Some(ScriptScope::Project),
            "callModel" => Some(ScriptScope::CallModel),
            "route" => Some(ScriptScope::Route),
            "model" => Some(ScriptScope::Model),
            "provider" => Some(ScriptScope::Provider),
            "mcpEndpoint" => Some(ScriptScope::McpEndpoint),
            "mcpRoute" => Some(ScriptScope::McpRoute),
            "mcpServer" => Some(ScriptScope::McpServer),
            "mcpTool" => Some(ScriptScope::McpTool),
            _ => None,
        };

        for spec in HOOK_SPECS {
            let scope =
                scope_from_name(spec.allowed_scope[0]).expect("hook registry scopes are canonical");
            let async_keyword = if spec.is_async { "async " } else { "" };
            let valid_source = format!("export {async_keyword}function {}() {{}}", spec.name);
            let valid = compile_script_chain(&[item(&valid_source)], 1_000, 32, scope);
            assert!(
                valid.is_ok(),
                "{} should match its registry entry",
                spec.name
            );

            let wrong_async_keyword = if spec.is_async { "" } else { "async " };
            let wrong_source = format!("export {wrong_async_keyword}function {}() {{}}", spec.name);
            let wrong = compile_script_chain(&[item(&wrong_source)], 1_000, 32, scope);
            assert!(
                wrong.is_err(),
                "{} must enforce async={}",
                spec.name,
                spec.is_async
            );
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn registry_records_scope_and_execution_contract() {
        let spec = |name| HOOK_SPECS.iter().find(|spec| spec.name == name).unwrap();
        assert_eq!(spec("onIngress").allowed_scope, ["project", "callModel"]);
        assert!(spec("onIngress").is_async);
        assert_eq!(spec("onResponse").allowed_scope.len(), 5);
        assert!(!spec("onResponse").is_async);
        assert_eq!(spec("onBilling").allowed_scope, ["provider", "model"]);
        assert!(spec("onBilling").is_async);
        assert_eq!(spec("onBilling").required_capability, None);
    }

    #[test]
    fn mcp_route_compiles_declarative_bindings_and_routing_hooks() {
        let code = r#"
            export const tags = ["coding"];
            export const bindings = [
                {
                    endpoint: "coding-agent",
                    server: "github-mcp",
                    fallbackServer: "github-backup",
                    prefix: "gh__",
                    denyTools: ["delete_*"],
                    readOnly: true,
                },
            ];
            export async function onMcpListTools() {}
            export async function onMcpRoute() {}
        "#;
        let chain = compile_script_chain(&[item(code)], 1_000, 32, ScriptScope::McpRoute)
            .expect("mcpRoute bindings and hooks compile");
        assert_eq!(chain.tags, ["coding"]);
        assert_eq!(chain.hooks, ["onMcpListTools", "onMcpRoute"]);
        assert_eq!(chain.mcp_bindings.len(), 1);
        let b = &chain.mcp_bindings[0];
        assert_eq!(b.endpoints, ["coding-agent"]);
        assert_eq!(b.server, "github-mcp");
        assert_eq!(b.fallbacks, ["github-backup"]);
        assert_eq!(b.namespace_prefix, "gh__");
        assert_eq!(b.deny_tools, ["delete_*"]);
        assert!(b.read_only_only);

        // `bindings` must be rejected outside `McpRoute`
        assert!(
            compile_script_chain(
                &[item(
                    "export const bindings = [{ endpoint: 'a', server: 'b' }];"
                )],
                1_000,
                32,
                ScriptScope::McpEndpoint,
            )
            .is_err()
        );
    }

    #[test]
    fn compiles_pure_code_inspector_defaults_publish_to_meta_migration_and_validation() {
        let code = r#"
            export const configVersion = 2;
            export function onConfigMigrate(ctx) {
                return { mode: ctx.config.legacyMode === "fast" ? "smart" : "fixed", timeoutMs: 12000 };
            }
            export function onInspector(ui, config) {
                ui.group("routing", "路由策略", (g) => {
                    g.row("基础", (r) => {
                        const mode = r.select("mode", { default: "fixed", options: ["fixed", "smart"], publishToMeta: "routingMode" });
                        r.number("timeoutMs", { default: 15000, min: 1000 });
                        if (mode === "smart") {
                            r.slider("threshold", { min: 1, max: 20, default: 7, publishToMeta: true });
                        }
                        r.secretInput("webhookToken", { label: "Webhook Token" });
                    });
                });
            }
            export function onValidate(config) {
                if (Number(config.timeoutMs) < 1000) {
                    return { valid: false, errors: [{ key: "timeoutMs", message: "超时不能小于 1000ms" }] };
                }
                return { valid: true };
            }
        "#;
        let mut s = item(code);
        s.config_version = 1;
        s.config
            .insert("legacyMode".into(), serde_json::json!("fast"));
        let chain = compile_script_chain(&[s], 1_000, 32, ScriptScope::Route)
            .expect("inspector script compiles and migrates");
        assert!(chain.has_inspector);
        assert_eq!(chain.config_version, 2);
        assert_eq!(chain.normalized_config["mode"], "smart");
        assert_eq!(chain.normalized_config["timeoutMs"], 12000);
        assert_eq!(chain.normalized_config["threshold"], 7);
        assert_eq!(chain.meta["routingMode"], "smart");
        assert_eq!(chain.meta["threshold"], 7);
        assert_eq!(chain.declared_secret_keys, ["webhookToken"]);
        assert!(!chain.normalized_config.contains_key("webhookToken"));

        // Invalid config must fail compilation via `onValidate`
        let mut bad = item(code);
        bad.config_version = 2;
        bad.config
            .insert("timeoutMs".into(), serde_json::json!(100));
        let err = compile_script_chain(&[bad], 1_000, 32, ScriptScope::Route)
            .expect_err("onValidate must reject timeoutMs < 1000");
        assert!(format!("{err:#}").contains("config_validation_failed"));

        // secretInput with publishToMeta must be rejected
        let secret_leak = item(
            r#"
            export function onInspector(ui) {
                ui.group("s", "S", (g) => {
                    g.row((r) => { r.secretInput("tok", { publishToMeta: true }); });
                });
            }
        "#,
        );
        assert!(compile_script_chain(&[secret_leak], 1_000, 32, ScriptScope::Provider).is_err());
    }
}

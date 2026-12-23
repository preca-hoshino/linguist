//! Shared Script Inspector service operations (`init`, `render`, `event`, `entity-options`)
//! and post-commit `onScriptEnable` / `onScriptDisable` lifecycle dispatcher.

use std::collections::{BTreeMap, HashMap};

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::catalog::RuntimeCatalog;
use crate::catalog::secrets::CatalogSecrets;
use crate::models::{CompiledScriptUnit, ScriptItem, ScriptSecretMap};
use crate::script_engine::ScriptEngine;
use crate::script_engine::compiler::ScriptScope;
use crate::script_engine::inspector::validate_ui_state_size;
use crate::script_engine::runtime::{InspectorJobInput, InspectorOp};
use crate::service::api_error::ApiError;
use crate::state::AppState;

/// Common payload shared by `/inspector/init`, `/inspector/render`, and `/inspector/event`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InspectorRequestInput {
    /// Owning catalog scope (`provider`, `model`, `project`, `callModel`, `route`, `mcpServer`, `mcpTool`, `mcpEndpoint`, `mcpRoute`).
    pub scope: ScriptScope,
    /// Optional owning entity ID (blank when creating a new unsaved entity).
    #[serde(default)]
    pub entity_id: Option<String>,
    /// Optional unsaved entity display metadata for preview context.
    #[serde(default)]
    pub entity_draft: Option<Value>,
    /// Script being inspected (may be saved or unsaved draft code).
    pub script: ScriptItem,
    /// Current ephemeral session `uiState`.
    #[serde(default)]
    pub ui_state: Map<String, Value>,
    /// Current unbound tab selections (`tabId -> panelId`).
    #[serde(default)]
    pub active_tabs: BTreeMap<String, String>,
    /// Editor mode hint (`"create"`, `"edit"`, `"preview"`).
    #[serde(default = "default_edit_mode")]
    pub mode: String,
}

/// Event payload extending [`InspectorRequestInput`] for `/inspector/event`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InspectorEventInput {
    /// Common inspector request fields.
    #[serde(flatten)]
    pub base: InspectorRequestInput,
    /// Event kind (`"change"`, `"click"`, `"reset"`, `"validate"`).
    pub kind: String,
    /// Bound control key (or `__tab:<id>`) for `kind == "change"`.
    #[serde(default)]
    pub key: Option<String>,
    /// Previous value for `kind == "change"`.
    #[serde(default)]
    pub old_value: Value,
    /// Next value for `kind == "change"`.
    #[serde(default)]
    pub new_value: Value,
    /// Button ID for `kind == "click"`.
    #[serde(default)]
    pub control_id: Option<String>,
}

/// Query parameters for `GET /api/v1/catalog/scripts/inspector/entity-options`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EntityOptionsQuery {
    /// Target entity type (`provider`, `model`, `project`, `callModel`, `route`, `mcpServer`, `mcpEndpoint`, `mcpRoute`).
    pub entity_type: String,
    /// Optional search substring.
    #[serde(default)]
    pub q: Option<String>,
    /// Optional comma-separated tags filter.
    #[serde(default)]
    pub tags: Option<String>,
}

/// Default editor mode string.
fn default_edit_mode() -> String {
    "edit".to_string()
}

/// Executes `onInspectorInit` + `onInspector` render.
pub(crate) async fn run_inspector_init_value(
    state: &AppState,
    input: InspectorRequestInput,
) -> Result<Value, ApiError> {
    execute_inspector(state, input, InspectorOp::Init, "onInspectorInit").await
}

/// Executes pure `onInspector` render.
pub(crate) async fn run_inspector_render_value(
    state: &AppState,
    input: InspectorRequestInput,
) -> Result<Value, ApiError> {
    execute_inspector(state, input, InspectorOp::Render, "onInspector").await
}

/// Executes `change`, `click`, `reset`, or `validate` Inspector event.
pub(crate) async fn run_inspector_event_value(
    state: &AppState,
    input: InspectorEventInput,
) -> Result<Value, ApiError> {
    let (op, hook_label) = match input.kind.as_str() {
        "change" => {
            let key = input
                .key
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| {
                    ApiError::with_message(
                        StatusCode::BAD_REQUEST,
                        "invalid_payload",
                        "change event requires non-empty `key`",
                    )
                })?;
            (
                InspectorOp::Change {
                    key,
                    old_value: input.old_value,
                    new_value: input.new_value,
                },
                "onInspector",
            )
        }
        "click" => {
            let control_id = input
                .control_id
                .filter(|c| !c.trim().is_empty())
                .ok_or_else(|| {
                    ApiError::with_message(
                        StatusCode::BAD_REQUEST,
                        "invalid_payload",
                        "click event requires non-empty `controlId`",
                    )
                })?;
            (InspectorOp::Click { control_id }, "onInspector")
        }
        "reset" => (InspectorOp::Reset, "onInspectorReset"),
        "validate" => (InspectorOp::Validate, "onValidate"),
        other => {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_payload",
                format!("unsupported inspector event kind '{other}'"),
            ));
        }
    };
    execute_inspector(state, input.base, op, hook_label).await
}

/// Core shared Inspector execution flow supporting both saved scripts and unsaved draft code.
#[allow(clippy::too_many_lines)]
async fn execute_inspector(
    state: &AppState,
    mut input: InspectorRequestInput,
    op: InspectorOp,
    hook_label: &str,
) -> Result<Value, ApiError> {
    validate_ui_state_size(&input.ui_state).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_payload", err.to_string())
    })?;

    // Resolve persisted script secrets (if script already exists in DB) + apply any unsaved secret overrides in draft.
    let mut merged_secrets = load_persisted_script_secrets(state, &input.script.id).await;
    if let Some(updates) = &input.script.secret_values {
        for (k, v) in updates {
            match v {
                Some(s) if !s.is_empty() => {
                    merged_secrets.insert(k.clone(), s.clone());
                }
                _ => {
                    merged_secrets.remove(k);
                }
            }
        }
    }
    let stored_secret_keys: Vec<String> = merged_secrets.keys().cloned().collect();
    let resolved_secrets = ScriptSecretMap::new(merged_secrets);
    input.script.secret_keys = stored_secret_keys.clone();
    input.script.resolved_secrets = resolved_secrets.clone();

    // Compile script source off the async runtime (skips `onValidate` blocking so Inspector can render & display field errors).
    let engine = state.engine.clone();
    let script_for_compile = ScriptItem {
        id: input.script.id.clone(),
        slug: input.script.slug.clone(),
        name: input.script.name.clone(),
        enabled: true,
        code: input.script.code.clone(),
        config: Map::new(),
        config_version: input.script.config_version,
        secret_values: None,
        secret_keys: stored_secret_keys.clone(),
        has_inspector: false,
        resolved_secrets: resolved_secrets.clone(),
    };
    let scope = input.scope;
    let compiled_unit = tokio::task::spawn_blocking(move || {
        let js_factory = crate::script_engine::compiler::prepare_module_factory_js(&script_for_compile.code)?;
        // Also run full chain compile when possible, or fall back to extracting hooks/configVersion when `onValidate` is rejecting current draft.
        match engine.compile_chain(std::slice::from_ref(&script_for_compile), scope) {
            Ok(chain) => {
                if let Some(unit) = chain.units.into_iter().next() {
                    Ok((unit.js_code, unit.hooks, unit.config_version))
                } else {
                    Ok((js_factory, Vec::new(), chain.config_version))
                }
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if msg.contains("config_validation_failed:") {
                    // Allow inspector rendering so the user can fix invalid fields in UI!
                    let mut clean = script_for_compile.clone();
                    clean.config = Map::new();
                    if let Ok(chain) = engine.compile_chain(std::slice::from_ref(&clean), scope)
                        && let Some(unit) = chain.units.into_iter().next()
                    {
                        return Ok((unit.js_code, unit.hooks, unit.config_version));
                    }
                }
                Err(err)
            }
        }
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "inspector_panic"))?
    .map_err(|err| {
        ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "script_compile_failed",
            format!("{err:#}"),
        )
    })?;

    let (js_code, hooks, config_version) = compiled_unit;
    let catalog = state.catalog.load();
    let entity_json = build_sanitized_entity_context(
        &catalog,
        scope,
        input.entity_id.as_deref(),
        input.entity_draft.as_ref(),
    );
    let kv_scope = input
        .entity_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                if input.script.id.trim().is_empty() {
                    format!("draft:{}", scope.as_str())
                } else {
                    input.script.id.clone()
                }
            },
            str::to_string,
        );

    let base_context = json!({
        "scope": scope.as_str(),
        "mode": input.mode,
        "entity": entity_json,
        "script": {
            "id": input.script.id,
            "slug": input.script.slug,
            "name": input.script.name,
            "enabled": input.script.enabled,
        },
        "uiState": input.ui_state,
        "errors": {},
    });

    // Reuse cached factory only if script ID matches active compiled unit with identical code; otherwise compile_id = 0.
    let matched_compile_id = find_cached_compile_id(&catalog, &input.script.id, &js_code).unwrap_or(0);

    let job = InspectorJobInput {
        compile_id: matched_compile_id,
        js_code,
        hooks: hooks.clone(),
        kv_scope,
        scope,
        config_version,
        stored_config_version: input.script.config_version,
        config: input.script.config,
        ui_state: input.ui_state,
        active_tabs: input.active_tabs,
        stored_secret_keys,
        resolved_secrets,
        base_context,
        op,
    };

    let unit_for_log = find_compiled_unit(&catalog, &input.script.id);
    let mut invocation = unit_for_log
        .as_ref()
        .and_then(|u| state.engine.script_logs().and_then(|sink| sink.start(u, hook_label, None)));
    if let Some(item) = &mut invocation {
        item.running();
    }

    let result = state.engine.execute_inspector_op(job).await;
    if let Some(item) = &mut invocation {
        item.finish(
            result.is_ok(),
            result.as_ref().err().map(crate::script_logs::classify_error),
        );
    }

    match result {
        Ok(out) => serde_json::to_value(out).map_err(|err| {
            ApiError::with_message(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serialization_error",
                err.to_string(),
            )
        }),
        Err(err) => Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "inspector_execution_failed",
            format!("{err:#}"),
        )),
    }
}

/// Returns lightweight catalog entity options for `entityPicker` controls (never exposing secrets).
#[allow(clippy::too_many_lines)]
pub(crate) fn query_entity_picker_options_value(
    state: &AppState,
    query: &EntityOptionsQuery,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let needle = query
        .q
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let required_tags: Vec<String> = query
        .tags
        .as_deref()
        .map_or_default(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        });

    let mut items: Vec<Value> = Vec::new();
    let matches_filters = |id: &str, slug: &str, name: &str, tags: &[String]| -> bool {
        if let Some(ref q) = needle {
            let hit = id.to_ascii_lowercase().contains(q)
                || slug.to_ascii_lowercase().contains(q)
                || name.to_ascii_lowercase().contains(q);
            if !hit {
                return false;
            }
        }
        required_tags.is_empty() || required_tags.iter().all(|t| tags.contains(t))
    };

    match query.entity_type.as_str() {
        "provider" => {
            for p in &catalog.providers {
                if matches_filters(&p.id, &p.slug, &p.name, &p.compiled.tags) {
                    items.push(json!({
                        "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon, "enabled": p.enabled, "tags": p.compiled.tags
                    }));
                }
            }
        }
        "model" => {
            for p in &catalog.providers {
                for m in &p.models {
                    if matches_filters(&m.id, &m.slug, &m.name, &m.compiled.tags) {
                        items.push(json!({
                            "id": m.id, "slug": m.slug, "name": m.name, "icon": m.icon, "enabled": m.enabled && p.enabled,
                            "parentId": p.id, "parentName": p.name, "parentSlug": p.slug, "tags": m.compiled.tags
                        }));
                    }
                }
            }
        }
        "project" => {
            for p in &catalog.projects {
                if matches_filters(&p.id, &p.slug, &p.name, &p.compiled.tags) {
                    items.push(json!({
                        "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon, "enabled": p.enabled, "tags": p.compiled.tags
                    }));
                }
            }
        }
        "callModel" => {
            for p in &catalog.projects {
                for m in &p.call_models {
                    if matches_filters(&m.id, &m.slug, &m.name, &m.compiled.tags) {
                        items.push(json!({
                            "id": m.id, "slug": m.slug, "name": m.name, "icon": m.icon, "enabled": m.enabled && p.enabled,
                            "parentId": p.id, "parentName": p.name, "parentSlug": p.slug, "tags": m.compiled.tags
                        }));
                    }
                }
            }
        }
        "route" => {
            for r in &catalog.routes {
                if matches_filters(&r.id, &r.slug, &r.name, &r.compiled.tags) {
                    items.push(json!({
                        "id": r.id, "slug": r.slug, "name": r.name, "icon": r.icon, "enabled": r.enabled, "tags": r.compiled.tags
                    }));
                }
            }
        }
        "mcpServer" => {
            for s in &catalog.mcp_servers {
                if matches_filters(&s.id, &s.slug, &s.name, &s.compiled.tags) {
                    items.push(json!({
                        "id": s.id, "slug": s.slug, "name": s.name, "icon": s.icon, "enabled": s.enabled, "tags": s.compiled.tags
                    }));
                }
            }
        }
        "mcpEndpoint" => {
            for e in &catalog.mcp_endpoints {
                if matches_filters(&e.id, &e.slug, &e.name, &e.compiled.tags) {
                    items.push(json!({
                        "id": e.id, "slug": e.slug, "name": e.name, "icon": e.icon, "enabled": e.enabled, "tags": e.compiled.tags
                    }));
                }
            }
        }
        "mcpRoute" => {
            for r in &catalog.mcp_routes {
                if matches_filters(&r.id, &r.slug, &r.name, &r.compiled.tags) {
                    items.push(json!({
                        "id": r.id, "slug": r.slug, "name": r.name, "icon": r.icon, "enabled": r.enabled, "tags": r.compiled.tags
                    }));
                }
            }
        }
        other => {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!("unsupported entityType '{other}'"),
            ));
        }
    }

    items.truncate(200);
    Ok(json!({ "items": items }))
}

/// Loads decrypted script-scoped secrets for an existing script ID (returns empty map on draft/missing).
async fn load_persisted_script_secrets(
    state: &AppState,
    script_id: &str,
) -> BTreeMap<String, String> {
    let trimmed = script_id.trim();
    if trimmed.is_empty() {
        return BTreeMap::new();
    }
    let Some(pool) = state.db_pool.as_ref() else {
        return BTreeMap::new();
    };
    let Ok(secrets) = CatalogSecrets::from_env() else {
        return BTreeMap::new();
    };
    let blob: Option<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT encrypted_secret_config FROM catalog_scripts WHERE id = $1 AND NOT is_deleted",
    )
    .bind(trimmed)
    .fetch_optional(pool)
    .await
    .ok();
    match blob.flatten() {
        Some(data) => secrets
            .open_script_secrets(trimmed, Some(data))
            .unwrap_or_default(),
        None => BTreeMap::new(),
    }
}

/// Builds a sanitized entity descriptor for `ctx.entity` (never exposing credentials or API keys).
fn build_sanitized_entity_context(
    catalog: &RuntimeCatalog,
    scope: ScriptScope,
    entity_id: Option<&str>,
    entity_draft: Option<&Value>,
) -> Value {
    if let Some(id) = entity_id.map(str::trim).filter(|s| !s.is_empty()) {
        match scope {
            ScriptScope::Provider => {
                if let Some(p) = catalog.providers.iter().find(|p| p.id == id) {
                    return json!({
                        "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon,
                        "enabled": p.enabled, "tags": p.compiled.tags, "meta": p.compiled.meta
                    });
                }
            }
            ScriptScope::Model => {
                for p in &catalog.providers {
                    if let Some(m) = p.models.iter().find(|m| m.id == id) {
                        return json!({
                            "id": m.id, "slug": m.slug, "name": m.name, "icon": m.icon,
                            "enabled": m.enabled, "tags": m.compiled.tags, "meta": m.compiled.meta,
                            "parent": { "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon }
                        });
                    }
                }
            }
            ScriptScope::Project => {
                if let Some(p) = catalog.projects.iter().find(|p| p.id == id) {
                    return json!({
                        "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon,
                        "enabled": p.enabled, "tags": p.compiled.tags, "meta": p.compiled.meta
                    });
                }
            }
            ScriptScope::CallModel => {
                for p in &catalog.projects {
                    if let Some(m) = p.call_models.iter().find(|m| m.id == id) {
                        return json!({
                            "id": m.id, "slug": m.slug, "name": m.name, "icon": m.icon,
                            "enabled": m.enabled, "tags": m.compiled.tags, "meta": m.compiled.meta,
                            "parent": { "id": p.id, "slug": p.slug, "name": p.name, "icon": p.icon }
                        });
                    }
                }
            }
            ScriptScope::Route => {
                if let Some(r) = catalog.routes.iter().find(|r| r.id == id) {
                    return json!({
                        "id": r.id, "slug": r.slug, "name": r.name, "icon": r.icon,
                        "enabled": r.enabled, "tags": r.compiled.tags, "meta": r.compiled.meta
                    });
                }
            }
            ScriptScope::McpServer => {
                if let Some(s) = catalog.mcp_servers.iter().find(|s| s.id == id) {
                    return json!({
                        "id": s.id, "slug": s.slug, "name": s.name, "icon": s.icon,
                        "enabled": s.enabled, "tags": s.compiled.tags, "meta": s.compiled.meta
                    });
                }
            }
            ScriptScope::McpTool => {
                for s in &catalog.mcp_servers {
                    if let Some(t) = s.tool_overrides.iter().find(|t| t.id == id) {
                        return json!({
                            "id": t.id, "slug": t.slug, "name": t.name, "icon": t.icon,
                            "enabled": t.enabled, "tags": t.compiled.tags, "meta": t.compiled.meta,
                            "parent": { "id": s.id, "slug": s.slug, "name": s.name, "icon": s.icon }
                        });
                    }
                }
            }
            ScriptScope::McpEndpoint => {
                if let Some(e) = catalog.mcp_endpoints.iter().find(|e| e.id == id) {
                    return json!({
                        "id": e.id, "slug": e.slug, "name": e.name, "icon": e.icon,
                        "enabled": e.enabled, "tags": e.compiled.tags, "meta": e.compiled.meta
                    });
                }
            }
            ScriptScope::McpRoute => {
                if let Some(r) = catalog.mcp_routes.iter().find(|r| r.id == id) {
                    return json!({
                        "id": r.id, "slug": r.slug, "name": r.name, "icon": r.icon,
                        "enabled": r.enabled, "tags": r.compiled.tags, "meta": r.compiled.meta
                    });
                }
            }
        }
    }
    if let Some(draft) = entity_draft.and_then(Value::as_object) {
        return json!({
            "id": draft.get("id").and_then(Value::as_str).unwrap_or_default(),
            "slug": draft.get("slug").and_then(Value::as_str).unwrap_or_default(),
            "name": draft.get("name").and_then(Value::as_str).unwrap_or_default(),
            "icon": draft.get("icon").and_then(Value::as_str).unwrap_or_default(),
            "enabled": draft.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            "tags": [],
            "meta": {},
        });
    }
    json!({ "id": "", "slug": "", "name": "", "icon": "", "enabled": true, "tags": [], "meta": {} })
}

/// Finds an existing `compile_id` matching both `script_id` and transpiled `js_code`.
fn find_cached_compile_id(catalog: &RuntimeCatalog, script_id: &str, js_code: &str) -> Option<u64> {
    if script_id.trim().is_empty() {
        return None;
    }
    all_compiled_units(catalog)
        .into_iter()
        .find(|u| u.id == script_id && u.js_code == js_code)
        .map(|u| u.compile_id)
}

/// Finds a compiled unit by script ID for invocation metadata logging.
fn find_compiled_unit(catalog: &RuntimeCatalog, script_id: &str) -> Option<CompiledScriptUnit> {
    if script_id.trim().is_empty() {
        return None;
    }
    all_compiled_units(catalog)
        .into_iter()
        .find(|u| u.id == script_id)
}

/// Collects every compiled script unit across all 9 scopes in `catalog`.
fn all_compiled_units(catalog: &RuntimeCatalog) -> Vec<CompiledScriptUnit> {
    let mut out = Vec::new();
    for p in &catalog.providers {
        out.extend(p.compiled.units.iter().cloned());
        for m in &p.models {
            out.extend(m.compiled.units.iter().cloned());
        }
    }
    for p in &catalog.projects {
        out.extend(p.compiled.units.iter().cloned());
        for m in &p.call_models {
            out.extend(m.compiled.units.iter().cloned());
        }
    }
    for r in &catalog.routes {
        out.extend(r.compiled.units.iter().cloned());
    }
    for s in &catalog.mcp_servers {
        out.extend(s.compiled.units.iter().cloned());
        for t in &s.tool_overrides {
            out.extend(t.compiled.units.iter().cloned());
        }
    }
    for e in &catalog.mcp_endpoints {
        out.extend(e.compiled.units.iter().cloned());
    }
    for r in &catalog.mcp_routes {
        out.extend(r.compiled.units.iter().cloned());
    }
    out
}

/// Collects currently active (both entity and script enabled) compiled units keyed by script ID.
fn collect_active_units(catalog: &RuntimeCatalog) -> HashMap<String, CompiledScriptUnit> {
    let mut map = HashMap::new();
    for p in &catalog.providers {
        if p.enabled {
            for u in &p.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
            for m in &p.models {
                if m.enabled {
                    for u in &m.compiled.units {
                        map.insert(u.id.clone(), u.clone());
                    }
                }
            }
        }
    }
    for p in &catalog.projects {
        if p.enabled {
            for u in &p.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
            for m in &p.call_models {
                if m.enabled {
                    for u in &m.compiled.units {
                        map.insert(u.id.clone(), u.clone());
                    }
                }
            }
        }
    }
    for r in &catalog.routes {
        if r.enabled {
            for u in &r.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
        }
    }
    for s in &catalog.mcp_servers {
        if s.enabled {
            for u in &s.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
            for t in &s.tool_overrides {
                if t.enabled {
                    for u in &t.compiled.units {
                        map.insert(u.id.clone(), u.clone());
                    }
                }
            }
        }
    }
    for e in &catalog.mcp_endpoints {
        if e.enabled {
            for u in &e.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
        }
    }
    for r in &catalog.mcp_routes {
        if r.enabled {
            for u in &r.compiled.units {
                map.insert(u.id.clone(), u.clone());
            }
        }
    }
    map
}

/// Spawns post-commit best-effort `onScriptEnable` / `onScriptDisable` hooks for any script
/// transitioning active status between `prev` and `next` catalog snapshots.
pub(crate) fn dispatch_script_lifecycle_transitions(
    engine: ScriptEngine,
    prev: &RuntimeCatalog,
    next: &RuntimeCatalog,
) {
    let prev_active = collect_active_units(prev);
    let next_active = collect_active_units(next);

    let mut to_enable: Vec<CompiledScriptUnit> = Vec::new();
    let mut to_disable: Vec<CompiledScriptUnit> = Vec::new();

    for (id, unit) in &next_active {
        if !prev_active.contains_key(id) && unit.hooks.iter().any(|h| h == "onScriptEnable") {
            to_enable.push(unit.clone());
        }
    }
    for (id, unit) in &prev_active {
        if !next_active.contains_key(id) && unit.hooks.iter().any(|h| h == "onScriptDisable") {
            to_disable.push(unit.clone());
        }
    }

    if to_enable.is_empty() && to_disable.is_empty() {
        return;
    }

    tokio::spawn(async move {
        for unit in to_disable {
            let ctx = build_lifecycle_event_ctx(&unit, "disabled");
            if let Err(err) = engine
                .execute_lifecycle_hook(&unit, "onScriptDisable", &ctx)
                .await
            {
                tracing::warn!(script_id = %unit.id, error = %err, "onScriptDisable failed");
            }
        }
        for unit in to_enable {
            let ctx = build_lifecycle_event_ctx(&unit, "enabled");
            if let Err(err) = engine
                .execute_lifecycle_hook(&unit, "onScriptEnable", &ctx)
                .await
            {
                tracing::warn!(script_id = %unit.id, error = %err, "onScriptEnable failed");
            }
        }
    });
}

/// Builds a sanitized context payload for `onScriptEnable` / `onScriptDisable`.
fn build_lifecycle_event_ctx(unit: &CompiledScriptUnit, transition: &str) -> Value {
    json!({
        "transition": transition,
        "script": {
            "id": unit.id,
            "slug": unit.slug,
            "name": unit.name,
        },
        "owner": unit.owner,
        "config": *unit.resolved_config,
    })
}

//! Thread-local Boa `UiBuilder` / `UiGroupBuilder` / `UiTabsBuilder` / `InspectorContext` bindings.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Result, anyhow};
use boa_engine::object::ObjectInitializer;
use boa_engine::{
    Context, JsArgs, JsNativeError, JsObject, JsResult, JsValue, NativeFunction, js_string,
};
use serde_json::{Map, Value};

use super::controls::{
    arg_opts, build_row_js_object, js_string_bounded, opt_bool, opt_str, opt_usize,
    parse_validated_icon, resolve_or_init_config,
};
use super::path::{parse_config_path, qualify_key};
use super::{
    MAX_INSPECTOR_DEPTH, MAX_INSPECTOR_GROUPS, MAX_MODAL_CONTENT_CHARS, MAX_REPEATER_ITEMS,
    MAX_UI_TEXT_CHARS, UiBadgeSpec, UiBlockNode, UiGroupNode, UiModal, UiRepeaterItemNode,
    UiRepeaterNode, UiRowNode, UiTabPanelNode, UiTabsNode, UiToast, UiTone, UiTree,
    validate_ui_state_size,
};

/// Context data tuple distinguishing Inspector slots from `HOST_SLOTS` (`u64`) inside Boa `Context`.
type InspectorSlotData = (u64, ());

/// Next monotonic inspector slot ID.
static NEXT_INSPECTOR_SLOT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Active per-invocation Inspector build states keyed by [`InspectorSlotKey`].
    static INSPECTOR_STATES: RefCell<HashMap<u64, Rc<RefCell<InspectorBuildState>>>> =
        RefCell::new(HashMap::new());
}

/// Mutable accumulation state for one `onInspector` / callback execution.
pub(crate) struct InspectorBuildState {
    /// Completed top-level groups.
    pub(crate) groups: Vec<UiGroupNode>,
    /// Stack of open block lists (`Group` / `TabPanel` / `RepeaterItem`).
    pub(crate) block_stack: Vec<Vec<UiBlockNode>>,
    /// Currently open row (rows do not nest).
    pub(crate) active_row: Option<UiRowNode>,
    /// Stack of open `tabs` builders.
    pub(crate) tabs_stack: Vec<Vec<UiTabPanelNode>>,
    /// Prefix stack for nested repeater control keys (e.g. `tiers[0]`).
    pub(crate) key_prefix_stack: Vec<String>,
    /// Active `disabled(true, ...)` nesting depth.
    pub(crate) disabled_depth: u32,
    /// Active `indent(...)` level stack.
    pub(crate) indent_stack: Vec<u8>,
    /// Current container nesting depth (`<= MAX_INSPECTOR_DEPTH`).
    pub(crate) depth: usize,
    /// Total leaf controls added in this pass.
    pub(crate) control_count: usize,
    /// Group IDs seen in this pass (must be unique).
    pub(crate) seen_group_ids: HashSet<String>,
    /// Bound control keys seen in this pass (must be unique).
    pub(crate) seen_control_keys: HashSet<String>,
    /// Button IDs seen in this pass (must be unique).
    pub(crate) seen_button_ids: HashSet<String>,
    /// Tab container IDs seen in this pass (must be unique).
    pub(crate) seen_tab_ids: HashSet<String>,
    /// Live JS `config` object shared with `onInspector` and callbacks.
    pub(crate) config_obj: JsObject,
    /// Ephemeral session `uiState` map.
    pub(crate) ui_state: Map<String, Value>,
    /// Active unbound tab selection map (`tabContainerId -> activeTabId`).
    pub(crate) active_tabs: BTreeMap<String, String>,
    /// Secret keys known to be persisted for this script (for `ctx.hasSecret`).
    pub(crate) stored_secret_keys: HashSet<String>,
    /// Secret keys declared by `secretInput` / `kvList({ secretValues: true })`.
    pub(crate) declared_secret_keys: Vec<String>,
    /// Config fields marked `publishToMeta` collected during render.
    pub(crate) published_meta: Map<String, Value>,
    /// Registered inline `onChange` callbacks keyed by full control key or tab ID.
    pub(crate) change_callbacks: HashMap<String, JsObject>,
    /// Registered inline button `onClick` callbacks keyed by button ID.
    pub(crate) click_callbacks: HashMap<String, JsObject>,
    /// Toasts emitted during callbacks.
    pub(crate) toasts: Vec<UiToast>,
    /// Optional modal emitted during callbacks.
    pub(crate) modal: Option<UiModal>,
    /// Whether `ui.toast`, `ui.modal`, and `ctx.setState` mutations are currently permitted.
    pub(crate) allow_feedback: bool,
}

impl InspectorBuildState {
    /// Creates a fresh build state bound to `config_obj`.
    pub(crate) fn new(
        config_obj: JsObject,
        ui_state: Map<String, Value>,
        active_tabs: BTreeMap<String, String>,
        stored_secret_keys: HashSet<String>,
        allow_feedback: bool,
    ) -> Self {
        Self {
            groups: Vec::new(),
            block_stack: Vec::new(),
            active_row: None,
            tabs_stack: Vec::new(),
            key_prefix_stack: Vec::new(),
            disabled_depth: 0,
            indent_stack: Vec::new(),
            depth: 0,
            control_count: 0,
            seen_group_ids: HashSet::new(),
            seen_control_keys: HashSet::new(),
            seen_button_ids: HashSet::new(),
            seen_tab_ids: HashSet::new(),
            config_obj,
            ui_state,
            active_tabs,
            stored_secret_keys,
            declared_secret_keys: Vec::new(),
            published_meta: Map::new(),
            change_callbacks: HashMap::new(),
            click_callbacks: HashMap::new(),
            toasts: Vec::new(),
            modal: None,
            allow_feedback,
        }
    }

    /// Resets per-render tree and callback tables while preserving `config_obj`, `ui_state`, `toasts`, and `modal`.
    pub(crate) fn reset_for_render(&mut self) {
        self.groups.clear();
        self.block_stack.clear();
        self.active_row = None;
        self.tabs_stack.clear();
        self.key_prefix_stack.clear();
        self.disabled_depth = 0;
        self.indent_stack.clear();
        self.depth = 0;
        self.control_count = 0;
        self.seen_group_ids.clear();
        self.seen_control_keys.clear();
        self.seen_button_ids.clear();
        self.seen_tab_ids.clear();
        self.declared_secret_keys.clear();
        self.published_meta.clear();
        self.change_callbacks.clear();
        self.click_callbacks.clear();
    }

    /// Returns the built [`UiTree`], preserving declaration order (sorted stably by optional `order`).
    pub(crate) fn take_tree(&self) -> UiTree {
        let mut groups = self.groups.clone();
        groups.sort_by_key(|g| g.order);
        UiTree { groups }
    }

    /// Current indentation level (`0..=3`).
    fn current_indent(&self) -> u8 {
        self.indent_stack.last().copied().unwrap_or(0)
    }
}

/// RAII guard unregistering an [`InspectorBuildState`] slot on drop.
pub(crate) struct InspectorSlotGuard {
    /// Registered slot ID.
    slot_id: u64,
}

impl Drop for InspectorSlotGuard {
    fn drop(&mut self) {
        INSPECTOR_STATES.with(|map| {
            map.borrow_mut().remove(&self.slot_id);
        });
    }
}

/// Registers an [`InspectorBuildState`] on `boa` and returns `(state_rc, guard)`.
pub(crate) fn register_inspector_slot(
    boa: &mut Context,
    state: InspectorBuildState,
) -> (Rc<RefCell<InspectorBuildState>>, InspectorSlotGuard) {
    let slot_id = NEXT_INSPECTOR_SLOT_ID.fetch_add(1, Ordering::Relaxed);
    let rc = Rc::new(RefCell::new(state));
    INSPECTOR_STATES.with(|map| {
        map.borrow_mut().insert(slot_id, Rc::clone(&rc));
    });
    boa.insert_data::<InspectorSlotData>((slot_id, ()));
    (rc, InspectorSlotGuard { slot_id })
}

/// Clears Inspector slot metadata from a reusable Boa VM context.
pub(crate) fn clear_inspector_slot_key(boa: &mut Context) {
    let _ = boa.remove_data::<InspectorSlotData>();
}

/// Borrows the active [`InspectorBuildState`] immutably for the active Boa `Context`.
pub(super) fn with_inspector_state<T, F>(ctx: &mut Context, f: F) -> JsResult<T>
where
    F: FnOnce(&InspectorBuildState) -> JsResult<T>,
{
    let slot_id = ctx
        .get_data::<InspectorSlotData>()
        .map(|k| k.0)
        .ok_or_else(|| JsNativeError::typ().with_message("missing inspector builder slot"))?;
    let rc = INSPECTOR_STATES.with(|map| map.borrow().get(&slot_id).cloned());
    let Some(rc) = rc else {
        return Err(JsNativeError::typ()
            .with_message("expired inspector builder slot")
            .into());
    };
    let borrowed = rc.try_borrow().map_err(|_| {
        JsNativeError::typ().with_message("re-entrant inspector builder state access")
    })?;
    f(&borrowed)
}

/// Borrows the active [`InspectorBuildState`] mutably for the active Boa `Context`.
pub(super) fn with_inspector_state_mut<T, F>(ctx: &mut Context, f: F) -> JsResult<T>
where
    F: FnOnce(&mut InspectorBuildState) -> JsResult<T>,
{
    let slot_id = ctx
        .get_data::<InspectorSlotData>()
        .map(|k| k.0)
        .ok_or_else(|| JsNativeError::typ().with_message("missing inspector builder slot"))?;
    let rc = INSPECTOR_STATES.with(|map| map.borrow().get(&slot_id).cloned());
    let Some(rc) = rc else {
        return Err(JsNativeError::typ()
            .with_message("expired inspector builder slot")
            .into());
    };
    let mut borrowed = rc.try_borrow_mut().map_err(|_| {
        JsNativeError::typ().with_message("re-entrant inspector builder state mutation")
    })?;
    f(&mut borrowed)
}

/// Builds the top-level `UiBuilder` object passed as the first argument to `onInspector(ui, config, ctx)`.
pub(crate) fn build_ui_js_object(boa: &mut Context) -> JsObject {
    ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ui_group(args, ctx)),
            js_string!("group"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ui_toggle_group(args, ctx)),
            js_string!("toggleGroup"),
            5,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ui_toast(args, ctx)),
            js_string!("toast"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ui_modal(args, ctx)),
            js_string!("modal"),
            1,
        )
        .build()
}

/// Builds the `InspectorContext` JS object passed as `ctx` to `onInspector` / `onInspectorInit` / callbacks.
pub(crate) fn build_inspector_ctx_object(
    boa: &mut Context,
    base_context: &Value,
) -> Result<JsObject> {
    let base_val = JsValue::from_json(base_context, boa)
        .map_err(|e| anyhow!("failed converting inspector context to JS: {e}"))?;
    let obj = base_val
        .as_object()
        .cloned()
        .unwrap_or_else(|| JsObject::with_object_proto(boa.intrinsics()));

    let set_state_fn = NativeFunction::from_copy_closure(|_this, args, ctx| {
        let allow = with_inspector_state(ctx, |st| Ok(st.allow_feedback))?;
        if !allow {
            return Err(JsNativeError::typ()
                .with_message("ctx.setState(...) is only allowed inside onInspectorInit, onChange, or button onClick")
                .into());
        }
        let key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
        if key.is_empty() {
            return Err(JsNativeError::typ()
                .with_message("ctx.setState requires a non-empty key")
                .into());
        }
        let raw_val = args.get_or_undefined(1);
        let json_val = if raw_val.is_undefined() {
            Value::Null
        } else {
            raw_val.to_json(ctx)?
        };
        with_inspector_state_mut(ctx, |st| {
            let mut candidate = st.ui_state.clone();
            if json_val.is_null() {
                candidate.remove(&key);
            } else {
                candidate.insert(key.clone(), json_val);
            }
            validate_ui_state_size(&candidate)
                .map_err(|e| JsNativeError::range().with_message(e.to_string()))?;
            st.ui_state = candidate;
            Ok(())
        })?;
        Ok(JsValue::undefined())
    });

    let has_secret_fn = NativeFunction::from_copy_closure(|_this, args, ctx| {
        let key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
        let exists = with_inspector_state(ctx, |st| Ok(st.stored_secret_keys.contains(&key)))?;
        Ok(JsValue::new(exists))
    });

    obj.set(
        js_string!("setState"),
        set_state_fn.to_js_function(boa.realm()),
        false,
        boa,
    )
    .map_err(|e| anyhow!("failed attaching ctx.setState: {e}"))?;
    obj.set(
        js_string!("hasSecret"),
        has_secret_fn.to_js_function(boa.realm()),
        false,
        boa,
    )
    .map_err(|e| anyhow!("failed attaching ctx.hasSecret: {e}"))?;

    Ok(obj)
}

/// Builds a `UiGroupBuilder` / `UiPanelBuilder` JS object for adding rows, tabs, repeaters, etc.
fn build_panel_js_object(boa: &mut Context) -> JsObject {
    ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_row(args, ctx)),
            js_string!("row"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_tabs(args, ctx)),
            js_string!("tabs"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_repeater(args, ctx)),
            js_string!("repeater"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_help_box(args, ctx)),
            js_string!("helpBox"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_divider(args, ctx)),
            js_string!("divider"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_spacer(args, ctx)),
            js_string!("spacer"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_disabled(args, ctx)),
            js_string!("disabled"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_panel_indent(args, ctx)),
            js_string!("indent"),
            2,
        )
        .build()
}

/// Builds a `UiTabsBuilder` JS object (`t.tab(id, label, [opts], build)`).
fn build_tabs_js_object(boa: &mut Context) -> JsObject {
    ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_tabs_tab(args, ctx)),
            js_string!("tab"),
            4,
        )
        .build()
}

/// Parses optional `{ text, tone? }` badge option.
fn parse_badge_opt(opts: Option<&JsObject>, ctx: &mut Context) -> JsResult<Option<UiBadgeSpec>> {
    let Some(obj) = opts else {
        return Ok(None);
    };
    let val = obj.get(js_string!("badge"), ctx)?;
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    if let Some(s) = val.as_string() {
        let text = s.to_std_string_escaped();
        if text.is_empty() {
            return Ok(None);
        }
        return Ok(Some(UiBadgeSpec {
            text: text.chars().take(128).collect(),
            tone: UiTone::Neutral,
        }));
    }
    if let Some(b_obj) = val.as_object() {
        let text = opt_str(Some(b_obj), "text", ctx)?.unwrap_or_default();
        if text.is_empty() {
            return Ok(None);
        }
        let tone = opt_str(Some(b_obj), "tone", ctx)?
            .and_then(|s| UiTone::parse(&s))
            .unwrap_or(UiTone::Neutral);
        return Ok(Some(UiBadgeSpec { text, tone }));
    }
    Err(JsNativeError::typ()
        .with_message("badge must be a string or { text, tone? } object")
        .into())
}

/// `ui.group(id, title, build)` or `ui.group(id, title, opts, build)`
#[allow(clippy::cast_possible_truncation)]
fn js_ui_group(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
    let title = js_string_bounded(args.get_or_undefined(1), ctx, 256)?;
    if id.trim().is_empty() || title.trim().is_empty() {
        return Err(JsNativeError::typ()
            .with_message("ui.group requires non-empty `id` and `title`")
            .into());
    }
    let (opts, build_cb) = if args.get_or_undefined(2).is_callable() {
        (None, args.get_or_undefined(2).as_object().cloned())
    } else {
        let opts = arg_opts(args, 2)?;
        let cb = args
            .get_or_undefined(3)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        (opts, cb)
    };
    let Some(cb) = build_cb else {
        return Err(JsNativeError::typ()
            .with_message(format!("ui.group('{id}') requires a builder callback"))
            .into());
    };
    let description = opt_str(opts.as_ref(), "description", ctx)?;
    let icon = parse_validated_icon(opts.as_ref(), ctx)?;
    let collapsible = opt_bool(opts.as_ref(), "collapsible", ctx)?.unwrap_or(false);
    let default_collapsed = opt_bool(opts.as_ref(), "defaultCollapsed", ctx)?.unwrap_or(false);
    let badge = parse_badge_opt(opts.as_ref(), ctx)?;
    let order = opt_usize(opts.as_ref(), "order", ctx)?
        .map_or(0, |n| i32::try_from(n.min(1000)).unwrap_or(1000));
    let placement =
        opt_str(opts.as_ref(), "placement", ctx)?.unwrap_or_else(|| "properties".to_string());

    enter_group_scope(&id, ctx)?;
    let panel_obj = build_panel_js_object(ctx);
    let call_res = cb.call(&JsValue::undefined(), &[panel_obj.into()], ctx);
    let children = exit_group_scope(ctx)?;
    call_res?;

    with_inspector_state_mut(ctx, |st| {
        st.groups.push(UiGroupNode {
            id,
            title,
            description,
            icon,
            collapsible,
            default_collapsed,
            badge,
            toggle_key: None,
            toggle_value: None,
            toggle_has_on_change: false,
            order,
            placement,
            children,
        });
        Ok(())
    })?;
    Ok(JsValue::undefined())
}

/// `ui.toggleGroup(id, title, key, [opts], [build]) -> boolean`
#[allow(clippy::cast_possible_truncation, clippy::too_many_lines)]
fn js_ui_toggle_group(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
    let title = js_string_bounded(args.get_or_undefined(1), ctx, 256)?;
    let key = js_string_bounded(args.get_or_undefined(2), ctx, 256)?;
    if id.trim().is_empty() || title.trim().is_empty() {
        return Err(JsNativeError::typ()
            .with_message("ui.toggleGroup requires non-empty `id` and `title`")
            .into());
    }
    parse_config_path(&key).map_err(|msg| JsNativeError::typ().with_message(msg))?;
    let (opts, build_cb) = if args.get_or_undefined(3).is_callable() {
        (None, args.get_or_undefined(3).as_object().cloned())
    } else {
        let opts = arg_opts(args, 3)?;
        let cb = args
            .get_or_undefined(4)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        (opts, cb)
    };

    let default_enabled = opt_bool(opts.as_ref(), "default", ctx)?.unwrap_or(true);
    let resolved = resolve_or_init_config(&key, Value::Bool(default_enabled), ctx)?;
    let enabled = resolved.as_bool().unwrap_or(default_enabled);

    let mut has_on_change = false;
    if let Some(obj) = opts.as_ref() {
        let on_change = obj.get(js_string!("onChange"), ctx)?;
        if !on_change.is_null_or_undefined() {
            let Some(cb) = on_change.as_object().filter(|o| o.is_callable()).cloned() else {
                return Err(JsNativeError::typ()
                    .with_message("toggleGroup `onChange` must be a function")
                    .into());
            };
            has_on_change = true;
            with_inspector_state_mut(ctx, |st| {
                st.change_callbacks.insert(key.clone(), cb);
                Ok(())
            })?;
        }
    }
    with_inspector_state_mut(ctx, |st| {
        if !st.seen_control_keys.insert(key.clone()) {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate control key '{key}' in toggleGroup"))
                .into());
        }
        Ok(())
    })?;

    let description = opt_str(opts.as_ref(), "description", ctx)?;
    let icon = parse_validated_icon(opts.as_ref(), ctx)?;
    let collapsible = opt_bool(opts.as_ref(), "collapsible", ctx)?.unwrap_or(false);
    let default_collapsed = opt_bool(opts.as_ref(), "defaultCollapsed", ctx)?.unwrap_or(false);
    let badge = parse_badge_opt(opts.as_ref(), ctx)?;
    let order = opt_usize(opts.as_ref(), "order", ctx)?
        .map_or(0, |n| i32::try_from(n.min(1000)).unwrap_or(1000));
    let placement =
        opt_str(opts.as_ref(), "placement", ctx)?.unwrap_or_else(|| "properties".to_string());

    let children = if let Some(cb) = build_cb {
        enter_group_scope(&id, ctx)?;
        if !enabled {
            with_inspector_state_mut(ctx, |st| {
                st.disabled_depth += 1;
                Ok(())
            })?;
        }
        let panel_obj = build_panel_js_object(ctx);
        let call_res = cb.call(&JsValue::undefined(), &[panel_obj.into()], ctx);
        if !enabled {
            with_inspector_state_mut(ctx, |st| {
                st.disabled_depth = st.disabled_depth.saturating_sub(1);
                Ok(())
            })?;
        }
        let built = exit_group_scope(ctx)?;
        call_res?;
        built
    } else {
        with_inspector_state_mut(ctx, |st| {
            check_group_limit_and_id(st, &id)?;
            Ok(())
        })?;
        Vec::new()
    };

    with_inspector_state_mut(ctx, |st| {
        st.groups.push(UiGroupNode {
            id,
            title,
            description,
            icon,
            collapsible,
            default_collapsed,
            badge,
            toggle_key: Some(key),
            toggle_value: Some(enabled),
            toggle_has_on_change: has_on_change,
            order,
            placement,
            children,
        });
        Ok(())
    })?;
    Ok(JsValue::new(enabled))
}

/// Validates group limit & unique ID.
fn check_group_limit_and_id(st: &mut InspectorBuildState, id: &str) -> JsResult<()> {
    if st.groups.len() >= MAX_INSPECTOR_GROUPS {
        return Err(JsNativeError::range()
            .with_message(format!(
                "onInspector exceeded maximum group count ({MAX_INSPECTOR_GROUPS})"
            ))
            .into());
    }
    if !st.seen_group_ids.insert(id.to_string()) {
        return Err(JsNativeError::typ()
            .with_message(format!("duplicate group id '{id}' in onInspector"))
            .into());
    }
    Ok(())
}

/// Pushes a new top-level group block frame onto `block_stack`.
fn enter_group_scope(id: &str, ctx: &mut Context) -> JsResult<()> {
    with_inspector_state_mut(ctx, |st| {
        if !st.block_stack.is_empty() {
            return Err(JsNativeError::typ()
                .with_message("ui.group cannot be nested inside another group")
                .into());
        }
        check_group_limit_and_id(st, id)?;
        st.depth = 1;
        st.block_stack.push(Vec::new());
        Ok(())
    })
}

/// Pops the top-level group block frame.
fn exit_group_scope(ctx: &mut Context) -> JsResult<Vec<UiBlockNode>> {
    with_inspector_state_mut(ctx, |st| {
        st.depth = 0;
        Ok(st.block_stack.pop().unwrap_or_default())
    })
}

/// `ui.toast(message, tone?)`
fn js_ui_toast(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let allow = with_inspector_state(ctx, |st| Ok(st.allow_feedback))?;
    if !allow {
        return Err(JsNativeError::typ()
            .with_message("ui.toast(...) can only be called inside callbacks (onClick / onChange / onInspectorInit)")
            .into());
    }
    let message = js_string_bounded(args.get_or_undefined(0), ctx, 512)?;
    let tone = if let Some(s) = args.get_or_undefined(1).as_string() {
        UiTone::parse(&s.to_std_string_escaped()).unwrap_or(UiTone::Info)
    } else {
        UiTone::Info
    };
    with_inspector_state_mut(ctx, |st| {
        if st.toasts.len() < 8 && !message.is_empty() {
            st.toasts.push(UiToast { message, tone });
        }
        Ok(())
    })?;
    Ok(JsValue::undefined())
}

/// `ui.modal({ title, content, format? })`
fn js_ui_modal(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let allow = with_inspector_state(ctx, |st| Ok(st.allow_feedback))?;
    if !allow {
        return Err(JsNativeError::typ()
            .with_message("ui.modal(...) can only be called inside callbacks (onClick / onChange)")
            .into());
    }
    let opts = arg_opts(args, 0)?.ok_or_else(|| {
        JsNativeError::typ().with_message("ui.modal expects an object { title, content, format? }")
    })?;
    let title = opt_str(Some(&opts), "title", ctx)?.unwrap_or_else(|| "Result".to_string());
    let content_val = opts.get(js_string!("content"), ctx)?;
    let content = js_string_bounded(&content_val, ctx, MAX_MODAL_CONTENT_CHARS)?;
    let format = opt_str(Some(&opts), "format", ctx)?.unwrap_or_else(|| "text".to_string());
    with_inspector_state_mut(ctx, |st| {
        st.modal = Some(UiModal {
            title,
            content,
            format,
        });
        Ok(())
    })?;
    Ok(JsValue::undefined())
}

/// Appends one block node to the innermost active block container.
fn push_block(ctx: &mut Context, block: UiBlockNode) -> JsResult<()> {
    with_inspector_state_mut(ctx, |st| {
        let Some(top) = st.block_stack.last_mut() else {
            return Err(JsNativeError::typ()
                .with_message("layout elements must be declared inside a group, tab, or repeater")
                .into());
        };
        top.push(block);
        Ok(())
    })
}

/// `g.row(build)` / `g.row(label, build)` / `g.row(label, opts, build)`
#[allow(clippy::cast_possible_truncation)]
fn js_panel_row(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (label, opts, cb) = if args.get_or_undefined(0).is_callable() {
        (None, None, args.get_or_undefined(0).as_object().cloned())
    } else if args.get_or_undefined(1).is_callable() {
        let lbl = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
        (
            (!lbl.is_empty()).then_some(lbl),
            None,
            args.get_or_undefined(1).as_object().cloned(),
        )
    } else {
        let lbl = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
        let opts = arg_opts(args, 1)?;
        let cb = args
            .get_or_undefined(2)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        ((!lbl.is_empty()).then_some(lbl), opts, cb)
    };
    let Some(cb) = cb else {
        return Err(JsNativeError::typ()
            .with_message("row(...) requires a builder callback")
            .into());
    };
    let tooltip = opt_str(opts.as_ref(), "tooltip", ctx)?;
    let description = opt_str(opts.as_ref(), "description", ctx)?;
    let layout = opt_str(opts.as_ref(), "layout", ctx)?.unwrap_or_else(|| "auto".to_string());
    let columns = opt_usize(opts.as_ref(), "columns", ctx)?.map(|n| n.clamp(1, 4) as u8);
    let align = opt_str(opts.as_ref(), "align", ctx)?.unwrap_or_else(|| "center".to_string());
    let gap = opt_str(opts.as_ref(), "gap", ctx)?.unwrap_or_else(|| "md".to_string());

    let (indent, disabled) = with_inspector_state_mut(ctx, |st| {
        if st.active_row.is_some() {
            return Err(JsNativeError::typ()
                .with_message("row(...) cannot be nested inside another row")
                .into());
        }
        let indent = st.current_indent();
        let disabled = st.disabled_depth > 0;
        st.active_row = Some(UiRowNode {
            label,
            tooltip,
            description,
            layout,
            columns,
            align,
            gap,
            indent,
            disabled,
            items: Vec::new(),
        });
        Ok((indent, disabled))
    })?;
    let _ = (indent, disabled);

    let row_obj = build_row_js_object(ctx);
    let call_res = cb.call(&JsValue::undefined(), &[row_obj.into()], ctx);
    let built_row = with_inspector_state_mut(ctx, |st| Ok(st.active_row.take()))?;
    call_res?;
    if let Some(row) = built_row {
        push_block(ctx, UiBlockNode::Row(row))?;
    }
    Ok(JsValue::undefined())
}

/// `g.tabs(id, [opts], build) -> activeTabId`
#[allow(clippy::too_many_lines)]
fn js_panel_tabs(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_id = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
    let prefix = with_inspector_state(ctx, |st| Ok(st.key_prefix_stack.last().cloned()))?;
    let id = qualify_key(prefix.as_deref(), &raw_id);
    if id.is_empty() {
        return Err(JsNativeError::typ()
            .with_message("tabs(...) requires a non-empty `id`")
            .into());
    }
    let (opts, cb) = if args.get_or_undefined(1).is_callable() {
        (None, args.get_or_undefined(1).as_object().cloned())
    } else {
        let opts = arg_opts(args, 1)?;
        let cb = args
            .get_or_undefined(2)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        (opts, cb)
    };
    let Some(cb) = cb else {
        return Err(JsNativeError::typ()
            .with_message(format!("tabs('{id}') requires a builder callback"))
            .into());
    };

    let bind_raw = opt_str(opts.as_ref(), "bind", ctx)?;
    let bind_key = match bind_raw {
        Some(b) => {
            let qualified = qualify_key(prefix.as_deref(), &b);
            parse_config_path(&qualified).map_err(|msg| JsNativeError::typ().with_message(msg))?;
            Some(qualified)
        }
        None => None,
    };
    let default_tab = opt_str(opts.as_ref(), "default", ctx)?.unwrap_or_default();
    let variant = opt_str(opts.as_ref(), "variant", ctx)?.unwrap_or_else(|| "pills".to_string());

    let mut has_on_change = false;
    if let Some(obj) = opts.as_ref() {
        let on_change = obj.get(js_string!("onChange"), ctx)?;
        if !on_change.is_null_or_undefined() {
            let Some(handler) = on_change.as_object().filter(|o| o.is_callable()).cloned() else {
                return Err(JsNativeError::typ()
                    .with_message(format!("tabs('{id}') option `onChange` must be a function"))
                    .into());
            };
            has_on_change = true;
            let cb_key = bind_key.clone().unwrap_or_else(|| format!("__tab:{id}"));
            with_inspector_state_mut(ctx, |st| {
                st.change_callbacks.insert(cb_key, handler);
                Ok(())
            })?;
        }
    }

    let (indent, disabled) = with_inspector_state_mut(ctx, |st| {
        if st.depth >= MAX_INSPECTOR_DEPTH {
            return Err(JsNativeError::range()
                .with_message(format!(
                    "onInspector exceeded maximum nesting depth ({MAX_INSPECTOR_DEPTH})"
                ))
                .into());
        }
        if !st.seen_tab_ids.insert(id.clone()) {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate tabs id '{id}' in onInspector"))
                .into());
        }
        if let Some(ref bk) = bind_key
            && !st.seen_control_keys.insert(bk.clone())
        {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate control key '{bk}' in tabs"))
                .into());
        }
        st.depth += 1;
        st.tabs_stack.push(Vec::new());
        Ok((st.current_indent(), st.disabled_depth > 0))
    })?;

    let tabs_obj = build_tabs_js_object(ctx);
    let call_res = cb.call(&JsValue::undefined(), &[tabs_obj.into()], ctx);
    let built_tabs = with_inspector_state_mut(ctx, |st| {
        st.depth = st.depth.saturating_sub(1);
        Ok(st.tabs_stack.pop().unwrap_or_default())
    })?;
    call_res?;

    let fallback_tab = if !default_tab.is_empty() && built_tabs.iter().any(|t| t.id == default_tab)
    {
        default_tab
    } else {
        built_tabs
            .first()
            .map_or_else(String::new, |t| t.id.clone())
    };

    let active_tab = if let Some(ref bk) = bind_key {
        let resolved = resolve_or_init_config(bk, Value::String(fallback_tab.clone()), ctx)?;
        let current = resolved.as_str().unwrap_or(&fallback_tab).to_string();
        if built_tabs.iter().any(|t| t.id == current) {
            current
        } else {
            fallback_tab
        }
    } else {
        with_inspector_state_mut(ctx, |st| {
            let entry = st
                .active_tabs
                .entry(id.clone())
                .or_insert_with(|| fallback_tab.clone());
            if !built_tabs.iter().any(|t| t.id == *entry) {
                entry.clone_from(&fallback_tab);
            }
            Ok(entry.clone())
        })?
    };

    push_block(
        ctx,
        UiBlockNode::Tabs(UiTabsNode {
            id,
            bind_key,
            active_tab: active_tab.clone(),
            variant,
            indent,
            disabled,
            has_on_change,
            tabs: built_tabs,
        }),
    )?;

    Ok(JsValue::new(js_string!(active_tab)))
}

/// `t.tab(id, label, [opts], build)`
fn js_tabs_tab(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
    let label = js_string_bounded(args.get_or_undefined(1), ctx, 256)?;
    if id.trim().is_empty() || label.trim().is_empty() {
        return Err(JsNativeError::typ()
            .with_message("tab(...) requires non-empty `id` and `label`")
            .into());
    }
    let (opts, cb) = if args.get_or_undefined(2).is_callable() {
        (None, args.get_or_undefined(2).as_object().cloned())
    } else {
        let opts = arg_opts(args, 2)?;
        let cb = args
            .get_or_undefined(3)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        (opts, cb)
    };
    let Some(cb) = cb else {
        return Err(JsNativeError::typ()
            .with_message(format!("tab('{id}') requires a builder callback"))
            .into());
    };
    let icon = parse_validated_icon(opts.as_ref(), ctx)?;
    let badge = opt_str(opts.as_ref(), "badge", ctx)?;
    let disabled = opt_bool(opts.as_ref(), "disabled", ctx)?.unwrap_or(false);

    with_inspector_state_mut(ctx, |st| {
        if st.tabs_stack.is_empty() {
            return Err(JsNativeError::typ()
                .with_message("tab(...) can only be called inside tabs(...)")
                .into());
        }
        st.block_stack.push(Vec::new());
        if disabled {
            st.disabled_depth += 1;
        }
        Ok(())
    })?;

    let panel_obj = build_panel_js_object(ctx);
    let call_res = cb.call(&JsValue::undefined(), &[panel_obj.into()], ctx);
    let children = with_inspector_state_mut(ctx, |st| {
        if disabled {
            st.disabled_depth = st.disabled_depth.saturating_sub(1);
        }
        Ok(st.block_stack.pop().unwrap_or_default())
    })?;
    call_res?;

    with_inspector_state_mut(ctx, |st| {
        if let Some(tabs) = st.tabs_stack.last_mut() {
            tabs.push(UiTabPanelNode {
                id,
                label,
                icon,
                badge,
                disabled,
                children,
            });
        }
        Ok(())
    })?;
    Ok(JsValue::undefined())
}

/// `g.repeater(key, opts, buildItem) -> T[]`
#[allow(clippy::too_many_lines)]
fn js_panel_repeater(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let prefix = with_inspector_state(ctx, |st| Ok(st.key_prefix_stack.last().cloned()))?;
    let key = qualify_key(prefix.as_deref(), &raw_key);
    parse_config_path(&key).map_err(|msg| JsNativeError::typ().with_message(msg))?;

    let (opts, cb) = if args.get_or_undefined(1).is_callable() {
        (None, args.get_or_undefined(1).as_object().cloned())
    } else {
        let opts = arg_opts(args, 1)?;
        let cb = args
            .get_or_undefined(2)
            .as_object()
            .filter(|o| o.is_callable())
            .cloned();
        (opts, cb)
    };
    let Some(cb) = cb else {
        return Err(JsNativeError::typ()
            .with_message(format!("repeater('{key}') requires a buildItem callback"))
            .into());
    };

    let label = opt_str(opts.as_ref(), "label", ctx)?;
    let description = opt_str(opts.as_ref(), "description", ctx)?;
    let item_label = opt_str(opts.as_ref(), "itemLabel", ctx)?;
    let add_label = opt_str(opts.as_ref(), "addLabel", ctx)?;
    let min_items = opt_usize(opts.as_ref(), "minItems", ctx)?.unwrap_or(0);
    let max_items = opt_usize(opts.as_ref(), "maxItems", ctx)?
        .map_or(MAX_REPEATER_ITEMS, |n| n.clamp(1, MAX_REPEATER_ITEMS));
    let reorderable = opt_bool(opts.as_ref(), "reorderable", ctx)?.unwrap_or(true);
    let default_item = if let Some(obj) = opts.as_ref() {
        let d = obj.get(js_string!("defaultItem"), ctx)?;
        if d.is_null_or_undefined() {
            Value::Object(Map::new())
        } else {
            d.to_json(ctx)?
        }
    } else {
        Value::Object(Map::new())
    };
    let default_arr = if let Some(obj) = opts.as_ref() {
        let d = obj.get(js_string!("default"), ctx)?;
        if d.is_null_or_undefined() {
            Vec::new()
        } else {
            d.to_json(ctx)?.as_array().cloned().unwrap_or_default()
        }
    } else {
        Vec::new()
    };

    if let Some(obj) = opts.as_ref() {
        let on_change = obj.get(js_string!("onChange"), ctx)?;
        if !on_change.is_null_or_undefined() {
            let Some(handler) = on_change.as_object().filter(|o| o.is_callable()).cloned() else {
                return Err(JsNativeError::typ()
                    .with_message(format!(
                        "repeater('{key}') option `onChange` must be a function"
                    ))
                    .into());
            };
            with_inspector_state_mut(ctx, |st| {
                st.change_callbacks.insert(key.clone(), handler);
                Ok(())
            })?;
        }
    }

    let resolved = resolve_or_init_config(&key, Value::Array(default_arr), ctx)?;
    let items_arr = resolved.as_array().cloned().unwrap_or_default();
    if items_arr.len() > MAX_REPEATER_ITEMS {
        return Err(JsNativeError::range()
            .with_message(format!(
                "repeater '{key}' item count exceeds maximum ({MAX_REPEATER_ITEMS})"
            ))
            .into());
    }

    let (indent, disabled) = with_inspector_state_mut(ctx, |st| {
        if st.depth >= MAX_INSPECTOR_DEPTH {
            return Err(JsNativeError::range()
                .with_message(format!(
                    "onInspector exceeded maximum nesting depth ({MAX_INSPECTOR_DEPTH})"
                ))
                .into());
        }
        if !st.seen_control_keys.insert(key.clone()) {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate control key '{key}' in repeater"))
                .into());
        }
        st.depth += 1;
        Ok((st.current_indent(), st.disabled_depth > 0))
    })?;

    let mut rendered_items = Vec::with_capacity(items_arr.len());
    let mut item_err: Option<boa_engine::JsError> = None;

    for (idx, elem) in items_arr.iter().enumerate() {
        let item_prefix = format!("{key}[{idx}]");
        let item_js = match JsValue::from_json(elem, ctx) {
            Ok(v) => v,
            Err(e) => {
                item_err = Some(e);
                break;
            }
        };
        if let Err(e) = with_inspector_state_mut(ctx, |st| {
            st.key_prefix_stack.push(item_prefix);
            st.block_stack.push(Vec::new());
            Ok(())
        }) {
            item_err = Some(e);
            break;
        }
        let panel_obj = build_panel_js_object(ctx);
        #[allow(clippy::cast_precision_loss)]
        let call_res = cb.call(
            &JsValue::undefined(),
            &[item_js, JsValue::new(idx as f64), panel_obj.into()],
            ctx,
        );
        let children = with_inspector_state_mut(ctx, |st| {
            let _ = st.key_prefix_stack.pop();
            Ok(st.block_stack.pop().unwrap_or_default())
        })?;
        if let Err(e) = call_res {
            item_err = Some(e);
            break;
        }
        rendered_items.push(UiRepeaterItemNode {
            index: idx,
            children,
        });
    }

    with_inspector_state_mut(ctx, |st| {
        st.depth = st.depth.saturating_sub(1);
        Ok(())
    })?;

    if let Some(err) = item_err {
        return Err(err);
    }

    push_block(
        ctx,
        UiBlockNode::Repeater(UiRepeaterNode {
            key,
            label,
            description,
            item_label,
            add_label,
            min_items,
            max_items,
            reorderable,
            default_item,
            indent,
            disabled,
            items: rendered_items,
        }),
    )?;

    JsValue::from_json(&Value::Array(items_arr), ctx)
}

/// `g.helpBox(message, tone?, title?)`
fn js_panel_help_box(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let message = js_string_bounded(args.get_or_undefined(0), ctx, MAX_UI_TEXT_CHARS)?;
    let tone = if let Some(s) = args.get_or_undefined(1).as_string() {
        UiTone::parse(&s.to_std_string_escaped()).unwrap_or(UiTone::Info)
    } else {
        UiTone::Info
    };
    let title = if args.get_or_undefined(2).is_null_or_undefined() {
        None
    } else {
        Some(js_string_bounded(args.get_or_undefined(2), ctx, 256)?)
    };
    push_block(
        ctx,
        UiBlockNode::HelpBox {
            title,
            message,
            tone,
        },
    )?;
    Ok(JsValue::undefined())
}

/// `g.divider(label?)`
fn js_panel_divider(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let label = if args.get_or_undefined(0).is_null_or_undefined() {
        None
    } else {
        let s = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
        (!s.is_empty()).then_some(s)
    };
    push_block(ctx, UiBlockNode::Divider { label })?;
    Ok(JsValue::undefined())
}

/// `g.spacer(size?)`
fn js_panel_spacer(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let size = if let Some(s) = args.get_or_undefined(0).as_string() {
        s.to_std_string_escaped()
    } else {
        "md".to_string()
    };
    push_block(ctx, UiBlockNode::Spacer { size })?;
    Ok(JsValue::undefined())
}

/// `g.disabled(isDisabled, build)`
fn js_panel_disabled(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let is_disabled = args.get_or_undefined(0).to_boolean();
    let Some(cb) = args
        .get_or_undefined(1)
        .as_object()
        .filter(|o| o.is_callable())
        .cloned()
    else {
        return Err(JsNativeError::typ()
            .with_message("disabled(cond, fn) requires a callback function")
            .into());
    };
    if is_disabled {
        with_inspector_state_mut(ctx, |st| {
            st.disabled_depth += 1;
            Ok(())
        })?;
    }
    let panel_obj = build_panel_js_object(ctx);
    let res = cb.call(&JsValue::undefined(), &[panel_obj.into()], ctx);
    if is_disabled {
        with_inspector_state_mut(ctx, |st| {
            st.disabled_depth = st.disabled_depth.saturating_sub(1);
            Ok(())
        })?;
    }
    res?;
    Ok(JsValue::undefined())
}

/// `g.indent(level, build)`
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn js_panel_indent(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let delta = args.get_or_undefined(0).to_number(ctx)?;
    let step = if delta.is_finite() && delta > 0.0 {
        (delta.floor() as u8).clamp(1, 3)
    } else {
        1
    };
    let Some(cb) = args
        .get_or_undefined(1)
        .as_object()
        .filter(|o| o.is_callable())
        .cloned()
    else {
        return Err(JsNativeError::typ()
            .with_message("indent(level, fn) requires a callback function")
            .into());
    };
    with_inspector_state_mut(ctx, |st| {
        let next = st.current_indent().saturating_add(step).min(3);
        st.indent_stack.push(next);
        Ok(())
    })?;
    let panel_obj = build_panel_js_object(ctx);
    let res = cb.call(&JsValue::undefined(), &[panel_obj.into()], ctx);
    with_inspector_state_mut(ctx, |st| {
        let _ = st.indent_stack.pop();
        Ok(())
    })?;
    res?;
    Ok(JsValue::undefined())
}

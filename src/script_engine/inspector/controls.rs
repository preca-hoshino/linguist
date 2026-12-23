//! Boa native `UiRowBuilder` control bindings for pure-code Unity-style `onInspector` scripts.

use std::collections::BTreeMap;

use boa_engine::object::ObjectInitializer;
use boa_engine::{
    Context, JsArgs, JsNativeError, JsObject, JsResult, JsValue, NativeFunction, js_string,
};
use serde_json::{Map, Value};

use super::builder::{with_inspector_state, with_inspector_state_mut};
use super::path::{parse_config_path, qualify_key, read_js_config_path, write_js_config_path};
use super::{
    MAX_INSPECTOR_CONTROLS, MAX_SELECT_OPTIONS, MAX_UI_TEXT_CHARS, UiButtonConfirm,
    UiControlCommon, UiControlNode, UiSelectOption, UiTone, is_allowed_ui_icon,
};

/// Constructs a Boa `UiRowBuilder` object whose methods append validated controls to the open row.
#[allow(clippy::too_many_lines)]
pub(super) fn build_row_js_object(boa: &mut Context) -> JsObject {
    ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_text(args, ctx)),
            js_string!("text"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_badge(args, ctx)),
            js_string!("badge"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_stat(args, ctx)),
            js_string!("stat"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_progress(args, ctx)),
            js_string!("progress"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_help_box(args, ctx)),
            js_string!("helpBox"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_spacer(args, ctx)),
            js_string!("spacer"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_text_input(args, ctx)),
            js_string!("textInput"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_textarea(args, ctx)),
            js_string!("textarea"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_secret_input(args, ctx)),
            js_string!("secretInput"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_number(args, ctx)),
            js_string!("number"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_slider(args, ctx)),
            js_string!("slider"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_json_input(args, ctx)),
            js_string!("jsonInput"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_toggle(args, ctx)),
            js_string!("toggle"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_select(args, ctx)),
            js_string!("select"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_radio(args, ctx)),
            js_string!("radio"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_multi_select(args, ctx)),
            js_string!("multiSelect"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_tags_input(args, ctx)),
            js_string!("tagsInput"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_kv_list(args, ctx)),
            js_string!("kvList"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_entity_picker(args, ctx)),
            js_string!("entityPicker"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_ctrl_button(args, ctx)),
            js_string!("button"),
            4,
        )
        .build()
}

/// Pushes a control node into the currently active row while enforcing global control budgets.
fn push_control(ctx: &mut Context, node: UiControlNode) -> JsResult<()> {
    with_inspector_state_mut(ctx, |st| {
        if st.control_count >= MAX_INSPECTOR_CONTROLS {
            return Err(JsNativeError::range()
                .with_message(format!(
                    "onInspector exceeded maximum control count ({MAX_INSPECTOR_CONTROLS})"
                ))
                .into());
        }
        let Some(row) = st.active_row.as_mut() else {
            return Err(JsNativeError::typ()
                .with_message("controls can only be declared inside an active row(...) callback")
                .into());
        };
        st.control_count += 1;
        row.items.push(node);
        Ok(())
    })
}

/// Extracts a bounded string from a JS argument.
pub(super) fn js_string_bounded(
    val: &JsValue,
    ctx: &mut Context,
    max_chars: usize,
) -> JsResult<String> {
    if val.is_null_or_undefined() {
        return Ok(String::new());
    }
    let s = val.to_string(ctx)?.to_std_string_escaped();
    Ok(s.chars().take(max_chars).collect())
}

/// Extracts an optional non-empty bounded string property from an options JS object.
pub(super) fn opt_str(
    opts: Option<&JsObject>,
    name: &str,
    ctx: &mut Context,
) -> JsResult<Option<String>> {
    let Some(obj) = opts else {
        return Ok(None);
    };
    let val = obj.get(js_string!(name), ctx)?;
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    let s = val.to_string(ctx)?.to_std_string_escaped();
    if s.is_empty() {
        Ok(None)
    } else {
        Ok(Some(s.chars().take(MAX_UI_TEXT_CHARS).collect()))
    }
}

/// Extracts an optional boolean property from an options JS object.
pub(super) fn opt_bool(
    opts: Option<&JsObject>,
    name: &str,
    ctx: &mut Context,
) -> JsResult<Option<bool>> {
    let Some(obj) = opts else {
        return Ok(None);
    };
    let val = obj.get(js_string!(name), ctx)?;
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    Ok(Some(val.to_boolean()))
}

/// Extracts an optional finite `f64` property from an options JS object.
pub(super) fn opt_f64(
    opts: Option<&JsObject>,
    name: &str,
    ctx: &mut Context,
) -> JsResult<Option<f64>> {
    let Some(obj) = opts else {
        return Ok(None);
    };
    let val = obj.get(js_string!(name), ctx)?;
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    let num = val.to_number(ctx)?;
    if !num.is_finite() {
        return Err(JsNativeError::typ()
            .with_message(format!("option '{name}' must be a finite number"))
            .into());
    }
    Ok(Some(num))
}

/// Extracts an optional `usize` property from an options JS object.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn opt_usize(
    opts: Option<&JsObject>,
    name: &str,
    ctx: &mut Context,
) -> JsResult<Option<usize>> {
    let Some(n) = opt_f64(opts, name, ctx)? else {
        return Ok(None);
    };
    if n < 0.0 {
        return Err(JsNativeError::range()
            .with_message(format!("option '{name}' must be non-negative"))
            .into());
    }
    Ok(Some(n.floor() as usize))
}

/// Extracts an optional JS options object from `args[idx]`.
pub(super) fn arg_opts(args: &[JsValue], idx: usize) -> JsResult<Option<JsObject>> {
    let val = args.get_or_undefined(idx);
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    val.as_object().cloned().map(Some).ok_or_else(|| {
        JsNativeError::typ()
            .with_message("control options must be an object")
            .into()
    })
}

/// Parses common layout metadata (`label`, `tooltip`, `span`, `width`, `disabled`, `reactive`, `onChange`).
fn parse_common(
    opts: Option<&JsObject>,
    full_key: Option<&str>,
    ctx: &mut Context,
) -> JsResult<UiControlCommon> {
    let inherited_disabled = with_inspector_state(ctx, |st| Ok(st.disabled_depth > 0))?;
    let label = opt_str(opts, "label", ctx)?;
    let tooltip = opt_str(opts, "tooltip", ctx)?;
    let span = opt_usize(opts, "span", ctx)?.and_then(|n| u8::try_from(n.clamp(1, 4)).ok());
    let width = opt_str(opts, "width", ctx)?;
    let disabled = inherited_disabled || opt_bool(opts, "disabled", ctx)?.unwrap_or(false);
    let mut reactive = opt_bool(opts, "reactive", ctx)?.unwrap_or(false);

    if let (Some(obj), Some(key)) = (opts, full_key) {
        let on_change = obj.get(js_string!("onChange"), ctx)?;
        if !on_change.is_null_or_undefined() {
            let Some(cb) = on_change.as_object().filter(|o| o.is_callable()).cloned() else {
                return Err(JsNativeError::typ()
                    .with_message(format!(
                        "control '{key}' option `onChange` must be a function"
                    ))
                    .into());
            };
            reactive = true;
            with_inspector_state_mut(ctx, |st| {
                st.change_callbacks.insert(key.to_string(), cb);
                Ok(())
            })?;
        }
    }

    Ok(UiControlCommon {
        label,
        tooltip,
        span,
        width,
        disabled,
        reactive,
    })
}

/// Qualifies, validates, and registers a unique bound control key.
fn register_bound_key(raw_key: &str, ctx: &mut Context) -> JsResult<String> {
    let prefix = with_inspector_state(ctx, |st| Ok(st.key_prefix_stack.last().cloned()))?;
    let full = qualify_key(prefix.as_deref(), raw_key);
    parse_config_path(&full).map_err(|msg| JsNativeError::typ().with_message(msg))?;
    with_inspector_state_mut(ctx, |st| {
        if !st.seen_control_keys.insert(full.clone()) {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate control key '{full}' in onInspector"))
                .into());
        }
        Ok(())
    })?;
    Ok(full)
}

/// Handles `publishToMeta: true | "alias"` for non-secret controls.
fn maybe_publish_meta(
    opts: Option<&JsObject>,
    full_key: &str,
    value: &Value,
    ctx: &mut Context,
) -> JsResult<()> {
    let Some(obj) = opts else {
        return Ok(());
    };
    let pub_val = obj.get(js_string!("publishToMeta"), ctx)?;
    if pub_val.is_null_or_undefined() {
        return Ok(());
    }
    let target_key = if let Some(b) = pub_val.as_boolean() {
        if !b {
            return Ok(());
        }
        full_key.to_string()
    } else if let Some(s) = pub_val.as_string() {
        let trimmed = s.to_std_string_escaped().trim().to_string();
        if trimmed.is_empty() {
            return Ok(());
        }
        trimmed
    } else {
        return Err(JsNativeError::typ()
            .with_message("publishToMeta must be a boolean or non-empty string")
            .into());
    };
    with_inspector_state_mut(ctx, |st| {
        st.published_meta.insert(target_key, value.clone());
        Ok(())
    })
}

/// Reads the resolved config value at `full_key`, writing `default_val` back to `config_obj` if absent.
pub(super) fn resolve_or_init_config(
    full_key: &str,
    default_val: Value,
    ctx: &mut Context,
) -> JsResult<Value> {
    let config_obj = with_inspector_state(ctx, |st| Ok(st.config_obj.clone()))?;
    let current = read_js_config_path(&config_obj, full_key, ctx)?;
    if current.is_undefined() {
        let js_default = JsValue::from_json(&default_val, ctx).map_err(|e| {
            JsNativeError::typ()
                .with_message(format!("invalid default value for '{full_key}': {e}"))
        })?;
        write_js_config_path(&config_obj, full_key, js_default, ctx)?;
        return Ok(default_val);
    }
    current.to_json(ctx).map_err(|e| {
        JsNativeError::typ()
            .with_message(format!(
                "config value for '{full_key}' is not JSON-serializable: {e}"
            ))
            .into()
    })
}

/// Reads `opts.default` (or `opts.defaultValue`) as JSON if provided.
fn opt_default_json(opts: Option<&JsObject>, ctx: &mut Context) -> JsResult<Option<Value>> {
    let Some(obj) = opts else {
        return Ok(None);
    };
    let v = obj.get(js_string!("default"), ctx)?;
    if !v.is_undefined() {
        return Ok(Some(v.to_json(ctx)?));
    }
    let alt = obj.get(js_string!("defaultValue"), ctx)?;
    if !alt.is_undefined() {
        return Ok(Some(alt.to_json(ctx)?));
    }
    Ok(None)
}

/// Parses an array of select options (`string[]` or `{ value, label, description?, disabled? }[]`).
fn parse_select_options(
    opts: Option<&JsObject>,
    ctx: &mut Context,
) -> JsResult<Vec<UiSelectOption>> {
    let Some(obj) = opts else {
        return Err(JsNativeError::typ()
            .with_message("select/radio/multiSelect requires an `options` array")
            .into());
    };
    let raw = obj.get(js_string!("options"), ctx)?.to_json(ctx)?;
    let Some(arr) = raw.as_array() else {
        return Err(JsNativeError::typ()
            .with_message("`options` must be an array")
            .into());
    };
    if arr.len() > MAX_SELECT_OPTIONS {
        return Err(JsNativeError::range()
            .with_message(format!(
                "options length exceeds maximum ({MAX_SELECT_OPTIONS})"
            ))
            .into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        match item {
            Value::String(s) => out.push(UiSelectOption {
                value: s.clone(),
                label: s.clone(),
                description: None,
                disabled: false,
            }),
            Value::Object(map) => {
                let value = map
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        JsNativeError::typ().with_message("option object requires string `value`")
                    })?
                    .to_string();
                let label = map
                    .get("label")
                    .and_then(Value::as_str)
                    .map_or_else(|| value.clone(), str::to_string);
                let description = map
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(MAX_UI_TEXT_CHARS).collect());
                let disabled = map
                    .get("disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                out.push(UiSelectOption {
                    value,
                    label,
                    description,
                    disabled,
                });
            }
            _ => {
                return Err(JsNativeError::typ()
                    .with_message("each option must be a string or { value, label } object")
                    .into());
            }
        }
    }
    Ok(out)
}

/// Validates optional icon string against [`super::ALLOWED_UI_ICONS`].
pub(super) fn parse_validated_icon(
    opts: Option<&JsObject>,
    ctx: &mut Context,
) -> JsResult<Option<String>> {
    let Some(icon) = opt_str(opts, "icon", ctx)? else {
        return Ok(None);
    };
    let trimmed = icon.trim();
    if !is_allowed_ui_icon(trimmed) {
        return Err(JsNativeError::typ()
            .with_message(format!("unsupported inspector icon '{trimmed}'"))
            .into());
    }
    Ok(Some(trimmed.to_string()))
}

/// `r.text(content, opts?)`
fn js_ctrl_text(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let content = js_string_bounded(args.get_or_undefined(0), ctx, MAX_UI_TEXT_CHARS)?;
    let opts = arg_opts(args, 1)?;
    let variant = opt_str(opts.as_ref(), "variant", ctx)?.unwrap_or_else(|| "default".to_string());
    let copyable = opt_bool(opts.as_ref(), "copyable", ctx)?.unwrap_or(false);
    let truncate = opt_bool(opts.as_ref(), "truncate", ctx)?.unwrap_or(false);
    let common = parse_common(opts.as_ref(), None, ctx)?;
    push_control(
        ctx,
        UiControlNode::Text {
            content,
            variant,
            copyable,
            truncate,
            common,
        },
    )?;
    Ok(JsValue::undefined())
}

/// `r.badge(text, tone?, opts?)`
fn js_ctrl_badge(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let text = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let tone = if let Some(s) = args.get_or_undefined(1).as_string() {
        UiTone::parse(&s.to_std_string_escaped()).unwrap_or(UiTone::Neutral)
    } else {
        UiTone::Neutral
    };
    let opts = if args.get_or_undefined(1).is_object() {
        arg_opts(args, 1)?
    } else {
        arg_opts(args, 2)?
    };
    let common = parse_common(opts.as_ref(), None, ctx)?;
    push_control(ctx, UiControlNode::Badge { text, tone, common })?;
    Ok(JsValue::undefined())
}

/// `r.stat(title, value, opts?)`
fn js_ctrl_stat(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let title = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let value = js_string_bounded(args.get_or_undefined(1), ctx, 512)?;
    let opts = arg_opts(args, 2)?;
    let unit = opt_str(opts.as_ref(), "unit", ctx)?;
    let hint = opt_str(opts.as_ref(), "hint", ctx)?;
    let common = parse_common(opts.as_ref(), None, ctx)?;
    push_control(
        ctx,
        UiControlNode::Stat {
            title,
            value,
            unit,
            hint,
            common,
        },
    )?;
    Ok(JsValue::undefined())
}

/// `r.progress(value, max, opts?)`
fn js_ctrl_progress(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.get_or_undefined(0).to_number(ctx)?;
    let max = args.get_or_undefined(1).to_number(ctx)?;
    let safe_val = if value.is_finite() { value } else { 0.0 };
    let safe_max = if max.is_finite() && max > 0.0 {
        max
    } else {
        100.0
    };
    let opts = arg_opts(args, 2)?;
    let tone = opt_str(opts.as_ref(), "tone", ctx)?
        .and_then(|s| UiTone::parse(&s))
        .unwrap_or(UiTone::Info);
    let common = parse_common(opts.as_ref(), None, ctx)?;
    push_control(
        ctx,
        UiControlNode::Progress {
            value: safe_val,
            max: safe_max,
            tone,
            common,
        },
    )?;
    Ok(JsValue::undefined())
}

/// `r.helpBox(message, tone?, title?)`
fn js_ctrl_help_box(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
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
    let common = parse_common(None, None, ctx)?;
    push_control(
        ctx,
        UiControlNode::HelpBox {
            title,
            message,
            tone,
            common,
        },
    )?;
    Ok(JsValue::undefined())
}

/// `r.spacer(opts?)`
fn js_ctrl_spacer(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let opts = arg_opts(args, 0)?;
    let common = parse_common(opts.as_ref(), None, ctx)?;
    push_control(ctx, UiControlNode::Spacer { common })?;
    Ok(JsValue::undefined())
}

/// `r.textInput(key, opts?) -> string`
fn js_ctrl_text_input(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let default_str = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let resolved = resolve_or_init_config(&key, Value::String(default_str), ctx)?;
    let value = match resolved {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    };
    maybe_publish_meta(opts.as_ref(), &key, &Value::String(value.clone()), ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    let mono = opt_bool(opts.as_ref(), "mono", ctx)?.unwrap_or(false);
    let prefix = opt_str(opts.as_ref(), "prefix", ctx)?;
    let suffix = opt_str(opts.as_ref(), "suffix", ctx)?;
    let max_length = opt_usize(opts.as_ref(), "maxLength", ctx)?;
    let pattern = opt_str(opts.as_ref(), "pattern", ctx)?;
    let clearable = opt_bool(opts.as_ref(), "clearable", ctx)?.unwrap_or(false);
    push_control(
        ctx,
        UiControlNode::TextInput {
            key,
            value: value.clone(),
            placeholder,
            mono,
            prefix,
            suffix,
            max_length,
            pattern,
            clearable,
            common,
        },
    )?;
    Ok(JsValue::new(js_string!(value)))
}

/// `r.textarea(key, opts?) -> string`
#[allow(clippy::cast_possible_truncation)]
fn js_ctrl_textarea(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let default_str = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let resolved = resolve_or_init_config(&key, Value::String(default_str), ctx)?;
    let value = match resolved {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    };
    maybe_publish_meta(opts.as_ref(), &key, &Value::String(value.clone()), ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    let rows = opt_usize(opts.as_ref(), "rows", ctx)?.map_or(4, |n| n.clamp(2, 20) as u8);
    let mono = opt_bool(opts.as_ref(), "mono", ctx)?.unwrap_or(false);
    let max_length = opt_usize(opts.as_ref(), "maxLength", ctx)?;
    push_control(
        ctx,
        UiControlNode::Textarea {
            key,
            value: value.clone(),
            placeholder,
            rows,
            mono,
            max_length,
            common,
        },
    )?;
    Ok(JsValue::new(js_string!(value)))
}

/// `r.secretInput(key, opts?) -> boolean` (returns whether a secret is stored; never returns plaintext!)
fn js_ctrl_secret_input(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    if let Some(obj) = opts.as_ref() {
        let pub_val = obj.get(js_string!("publishToMeta"), ctx)?;
        if !pub_val.is_null_or_undefined() && pub_val.to_boolean() {
            return Err(JsNativeError::typ()
                .with_message("secretInput cannot set publishToMeta")
                .into());
        }
    }
    let has_value = with_inspector_state_mut(ctx, |st| {
        if !st.declared_secret_keys.contains(&key) {
            st.declared_secret_keys.push(key.clone());
        }
        Ok(st.stored_secret_keys.contains(&key))
    })?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    push_control(
        ctx,
        UiControlNode::SecretInput {
            key,
            has_value,
            placeholder,
            common,
        },
    )?;
    Ok(JsValue::new(has_value))
}

/// `r.number(key, opts?) -> number | string`
fn js_ctrl_number(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let integer = opt_bool(opts.as_ref(), "integer", ctx)?.unwrap_or(false);
    let decimal_string = opt_bool(opts.as_ref(), "decimalString", ctx)?.unwrap_or(false);
    let min = opt_f64(opts.as_ref(), "min", ctx)?;
    let max = opt_f64(opts.as_ref(), "max", ctx)?;
    let step = opt_f64(opts.as_ref(), "step", ctx)?;
    let unit = opt_str(opts.as_ref(), "unit", ctx)?;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;

    let default_val = match opt_default_json(opts.as_ref(), ctx)? {
        Some(v) => v,
        None if decimal_string => Value::String("0".to_string()),
        None => Value::Number(0.into()),
    };
    let value = resolve_or_init_config(&key, default_val, ctx)?;
    maybe_publish_meta(opts.as_ref(), &key, &value, ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    push_control(
        ctx,
        UiControlNode::Number {
            key,
            value: value.clone(),
            integer,
            decimal_string,
            min,
            max,
            step,
            unit,
            placeholder,
            common,
        },
    )?;
    JsValue::from_json(&value, ctx)
}

/// Converts a finite `f64` into a canonical JSON number (using an integer representation for whole JS safe integers).
#[allow(clippy::cast_possible_truncation)]
fn f64_to_json_value(value: f64) -> Value {
    const MAX_SAFE_INT: f64 = 9_007_199_254_740_991.0;
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INT {
        return Value::Number((value as i64).into());
    }
    serde_json::Number::from_f64(value).map_or_else(|| Value::Number(0.into()), Value::Number)
}

/// `r.slider(key, opts) -> number`
fn js_ctrl_slider(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let min = opt_f64(opts.as_ref(), "min", ctx)?.unwrap_or(0.0);
    let max = opt_f64(opts.as_ref(), "max", ctx)?.unwrap_or(100.0);
    if max <= min {
        return Err(JsNativeError::range()
            .with_message("slider requires max > min")
            .into());
    }
    let step = opt_f64(opts.as_ref(), "step", ctx)?
        .filter(|s| *s > 0.0)
        .unwrap_or(1.0);
    let show_input = opt_bool(opts.as_ref(), "showInput", ctx)?.unwrap_or(true);
    let unit = opt_str(opts.as_ref(), "unit", ctx)?;
    let default_num = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_f64())
        .unwrap_or(min)
        .clamp(min, max);
    let default_json = f64_to_json_value(default_num);
    let resolved = resolve_or_init_config(&key, default_json, ctx)?;
    let value = resolved.as_f64().unwrap_or(default_num).clamp(min, max);
    let val_json = f64_to_json_value(value);
    maybe_publish_meta(opts.as_ref(), &key, &val_json, ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    push_control(
        ctx,
        UiControlNode::Slider {
            key,
            value,
            min,
            max,
            step,
            show_input,
            unit,
            common,
        },
    )?;
    Ok(JsValue::new(value))
}

/// `r.jsonInput(key, opts?) -> JsonValue`
#[allow(clippy::cast_possible_truncation)]
fn js_ctrl_json_input(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let default_val =
        opt_default_json(opts.as_ref(), ctx)?.unwrap_or_else(|| Value::Object(Map::new()));
    let value = resolve_or_init_config(&key, default_val, ctx)?;
    maybe_publish_meta(opts.as_ref(), &key, &value, ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let rows = opt_usize(opts.as_ref(), "rows", ctx)?.map_or(4, |n| n.clamp(2, 20) as u8);
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    push_control(
        ctx,
        UiControlNode::JsonInput {
            key,
            value: value.clone(),
            rows,
            placeholder,
            common,
        },
    )?;
    JsValue::from_json(&value, ctx)
}

/// `r.toggle(key, opts?) -> boolean`
fn js_ctrl_toggle(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let default_bool = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let resolved = resolve_or_init_config(&key, Value::Bool(default_bool), ctx)?;
    let value = resolved.as_bool().unwrap_or(default_bool);
    maybe_publish_meta(opts.as_ref(), &key, &Value::Bool(value), ctx)?;
    let mut common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    common.reactive = true;
    let style = opt_str(opts.as_ref(), "style", ctx)?.unwrap_or_else(|| "switch".to_string());
    push_control(
        ctx,
        UiControlNode::Toggle {
            key,
            value,
            style,
            common,
        },
    )?;
    Ok(JsValue::new(value))
}

/// `r.select(key, opts) -> string`
fn js_ctrl_select(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let options = parse_select_options(opts.as_ref(), ctx)?;
    let default_str = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| {
            options
                .first()
                .map_or_else(String::new, |o| o.value.clone())
        });
    let resolved = resolve_or_init_config(&key, Value::String(default_str), ctx)?;
    let value = resolved.as_str().unwrap_or_default().to_string();
    maybe_publish_meta(opts.as_ref(), &key, &Value::String(value.clone()), ctx)?;
    let mut common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    common.reactive = true;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    let searchable = opt_bool(opts.as_ref(), "searchable", ctx)?.unwrap_or(false);
    let clearable = opt_bool(opts.as_ref(), "clearable", ctx)?.unwrap_or(false);
    push_control(
        ctx,
        UiControlNode::Select {
            key,
            value: value.clone(),
            options,
            placeholder,
            searchable,
            clearable,
            common,
        },
    )?;
    Ok(JsValue::new(js_string!(value)))
}

/// `r.radio(key, opts) -> string`
fn js_ctrl_radio(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let options = parse_select_options(opts.as_ref(), ctx)?;
    let default_str = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| {
            options
                .first()
                .map_or_else(String::new, |o| o.value.clone())
        });
    let resolved = resolve_or_init_config(&key, Value::String(default_str), ctx)?;
    let value = resolved.as_str().unwrap_or_default().to_string();
    maybe_publish_meta(opts.as_ref(), &key, &Value::String(value.clone()), ctx)?;
    let mut common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    common.reactive = true;
    let variant = opt_str(opts.as_ref(), "variant", ctx)?.unwrap_or_else(|| "radio".to_string());
    let orientation =
        opt_str(opts.as_ref(), "orientation", ctx)?.unwrap_or_else(|| "horizontal".to_string());
    push_control(
        ctx,
        UiControlNode::Radio {
            key,
            value: value.clone(),
            options,
            variant,
            orientation,
            common,
        },
    )?;
    Ok(JsValue::new(js_string!(value)))
}

/// `r.multiSelect(key, opts) -> string[]`
fn js_ctrl_multi_select(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let options = parse_select_options(opts.as_ref(), ctx)?;
    let default_arr = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let resolved = resolve_or_init_config(&key, Value::Array(default_arr), ctx)?;
    let value: Vec<String> = resolved.as_array().map_or_else(Vec::new, |arr| {
        arr.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    });
    let json_val = Value::Array(value.iter().cloned().map(Value::String).collect());
    maybe_publish_meta(opts.as_ref(), &key, &json_val, ctx)?;
    let mut common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    common.reactive = true;
    let max_selected = opt_usize(opts.as_ref(), "maxSelected", ctx)?;
    push_control(
        ctx,
        UiControlNode::MultiSelect {
            key,
            value,
            options,
            max_selected,
            common,
        },
    )?;
    JsValue::from_json(&json_val, ctx)
}

/// `r.tagsInput(key, opts?) -> string[]`
fn js_ctrl_tags_input(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let default_arr = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let resolved = resolve_or_init_config(&key, Value::Array(default_arr), ctx)?;
    let value: Vec<String> = resolved.as_array().map_or_else(Vec::new, |arr| {
        arr.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    });
    let json_val = Value::Array(value.iter().cloned().map(Value::String).collect());
    maybe_publish_meta(opts.as_ref(), &key, &json_val, ctx)?;
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    let max_items = opt_usize(opts.as_ref(), "maxItems", ctx)?;
    let suggestions = if let Some(obj) = opts.as_ref() {
        let s_val = obj.get(js_string!("suggestions"), ctx)?;
        if s_val.is_null_or_undefined() {
            Vec::new()
        } else {
            s_val.to_json(ctx)?.as_array().map_or_else(Vec::new, |arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .take(64)
                    .collect()
            })
        }
    } else {
        Vec::new()
    };
    push_control(
        ctx,
        UiControlNode::TagsInput {
            key,
            value,
            placeholder,
            suggestions,
            max_items,
            common,
        },
    )?;
    JsValue::from_json(&json_val, ctx)
}

/// `r.kvList(key, opts?) -> Record<string, string>`
fn js_ctrl_kv_list(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let secret_values = opt_bool(opts.as_ref(), "secretValues", ctx)?.unwrap_or(false);
    if secret_values {
        if let Some(obj) = opts.as_ref() {
            let pub_val = obj.get(js_string!("publishToMeta"), ctx)?;
            if !pub_val.is_null_or_undefined() && pub_val.to_boolean() {
                return Err(JsNativeError::typ()
                    .with_message("kvList with secretValues cannot set publishToMeta")
                    .into());
            }
        }
        with_inspector_state_mut(ctx, |st| {
            if !st.declared_secret_keys.contains(&key) {
                st.declared_secret_keys.push(key.clone());
            }
            Ok(())
        })?;
    }
    let default_obj = opt_default_json(opts.as_ref(), ctx)?
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let resolved = if secret_values {
        Value::Object(Map::new())
    } else {
        resolve_or_init_config(&key, Value::Object(default_obj), ctx)?
    };
    let mut entries = BTreeMap::new();
    if let Some(map) = resolved.as_object() {
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                entries.insert(k.clone(), s.to_string());
            }
        }
    }
    let json_val = Value::Object(
        entries
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect(),
    );
    if !secret_values {
        maybe_publish_meta(opts.as_ref(), &key, &json_val, ctx)?;
    }
    let common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    let key_placeholder = opt_str(opts.as_ref(), "keyPlaceholder", ctx)?;
    let value_placeholder = opt_str(opts.as_ref(), "valuePlaceholder", ctx)?;
    let add_label = opt_str(opts.as_ref(), "addLabel", ctx)?;
    let max_rows = opt_usize(opts.as_ref(), "maxRows", ctx)?.map_or(64, |n| n.clamp(1, 200));
    push_control(
        ctx,
        UiControlNode::KvList {
            key,
            value: entries,
            key_placeholder,
            value_placeholder,
            add_label,
            secret_values,
            max_rows,
            common,
        },
    )?;
    JsValue::from_json(&json_val, ctx)
}

/// `r.entityPicker(key, opts) -> string | string[]`
fn js_ctrl_entity_picker(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_key = js_string_bounded(args.get_or_undefined(0), ctx, 256)?;
    let key = register_bound_key(&raw_key, ctx)?;
    let opts = arg_opts(args, 1)?;
    let entity_type = opt_str(opts.as_ref(), "entityType", ctx)?
        .ok_or_else(|| JsNativeError::typ().with_message("entityPicker requires `entityType`"))?;
    if !matches!(
        entity_type.as_str(),
        "provider"
            | "model"
            | "project"
            | "callModel"
            | "route"
            | "mcpServer"
            | "mcpEndpoint"
            | "mcpRoute"
    ) {
        return Err(JsNativeError::typ()
            .with_message(format!(
                "unsupported entityPicker entityType '{entity_type}'"
            ))
            .into());
    }
    let multiple = opt_bool(opts.as_ref(), "multiple", ctx)?.unwrap_or(false);
    let value_field =
        opt_str(opts.as_ref(), "valueField", ctx)?.unwrap_or_else(|| "id".to_string());
    if !matches!(value_field.as_str(), "id" | "slug") {
        return Err(JsNativeError::typ()
            .with_message("entityPicker `valueField` must be 'id' or 'slug'")
            .into());
    }
    let default_val = opt_default_json(opts.as_ref(), ctx)?.unwrap_or_else(|| {
        if multiple {
            Value::Array(Vec::new())
        } else {
            Value::String(String::new())
        }
    });
    let value = resolve_or_init_config(&key, default_val, ctx)?;
    maybe_publish_meta(opts.as_ref(), &key, &value, ctx)?;
    let mut common = parse_common(opts.as_ref(), Some(&key), ctx)?;
    common.reactive = true;
    let placeholder = opt_str(opts.as_ref(), "placeholder", ctx)?;
    let filter_tags = if let Some(obj) = opts.as_ref() {
        let t = obj.get(js_string!("filterTags"), ctx)?;
        if t.is_null_or_undefined() {
            Vec::new()
        } else {
            t.to_json(ctx)?.as_array().map_or_else(Vec::new, |arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .take(32)
                    .collect()
            })
        }
    } else {
        Vec::new()
    };
    push_control(
        ctx,
        UiControlNode::EntityPicker {
            key,
            value: value.clone(),
            entity_type,
            multiple,
            value_field,
            filter_tags,
            placeholder,
            common,
        },
    )?;
    JsValue::from_json(&value, ctx)
}

/// `r.button(id, label, onClick)` or `r.button(id, label, opts, onClick)`
fn js_ctrl_button(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw_id = js_string_bounded(args.get_or_undefined(0), ctx, 128)?;
    let prefix = with_inspector_state(ctx, |st| Ok(st.key_prefix_stack.last().cloned()))?;
    let id = qualify_key(prefix.as_deref(), &raw_id);
    if id.is_empty() {
        return Err(JsNativeError::typ()
            .with_message("button requires a non-empty `id`")
            .into());
    }
    let text = js_string_bounded(args.get_or_undefined(1), ctx, 256)?;
    let (opts, callback) = if args.get_or_undefined(2).is_callable() {
        (None, args.get_or_undefined(2).as_object().cloned())
    } else {
        let opts = arg_opts(args, 2)?;
        let cb_val = args.get_or_undefined(3);
        let cb = if cb_val.is_callable() {
            cb_val.as_object().cloned()
        } else {
            None
        };
        (opts, cb)
    };
    let Some(cb) = callback else {
        return Err(JsNativeError::typ()
            .with_message(format!(
                "button '{id}' requires an onClick callback function"
            ))
            .into());
    };
    let variant = opt_str(opts.as_ref(), "variant", ctx)?.unwrap_or_else(|| "outline".to_string());
    let icon = parse_validated_icon(opts.as_ref(), ctx)?;
    let loading_label = opt_str(opts.as_ref(), "loadingLabel", ctx)?;
    let confirm = if let Some(obj) = opts.as_ref() {
        let c = obj.get(js_string!("confirm"), ctx)?;
        if let Some(c_obj) = c.as_object() {
            let title = opt_str(Some(c_obj), "title", ctx)?.unwrap_or_else(|| text.clone());
            let description = opt_str(Some(c_obj), "description", ctx)?.unwrap_or_default();
            let destructive = opt_bool(Some(c_obj), "destructive", ctx)?.unwrap_or(false);
            Some(UiButtonConfirm {
                title,
                description,
                destructive,
            })
        } else {
            None
        }
    } else {
        None
    };
    let common = parse_common(opts.as_ref(), None, ctx)?;
    with_inspector_state_mut(ctx, |st| {
        if !st.seen_button_ids.insert(id.clone()) {
            return Err(JsNativeError::typ()
                .with_message(format!("duplicate button id '{id}' in onInspector"))
                .into());
        }
        st.click_callbacks.insert(id.clone(), cb);
        Ok(())
    })?;
    push_control(
        ctx,
        UiControlNode::Button {
            id,
            text,
            variant,
            icon,
            loading_label,
            confirm,
            common,
        },
    )?;
    Ok(JsValue::undefined())
}

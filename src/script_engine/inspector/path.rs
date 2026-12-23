//! Safe dotted/indexed config path parsing and access for both `serde_json` and Boa `JsObject`.

use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsNativeError, JsObject, JsResult, JsValue, js_string};
use serde_json::{Map, Value};

/// One segment of a bound Inspector control path (e.g., `tiers[0].inputPrice`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PathSegment {
    /// Object property name.
    Field(String),
    /// Zero-based array element index.
    Index(usize),
}

/// Parses a control key path such as `"timeoutMs"` or `"tiers[0].inputPrice"`.
///
/// Rejects empty keys, prototype-pollution keys (`__proto__`, `constructor`, `prototype`),
/// malformed brackets, and excessive depth.
///
/// # Errors
/// Returns an error message if the path syntax is invalid or unsafe.
pub(crate) fn parse_config_path(raw: &str) -> Result<Vec<PathSegment>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err("control key must be 1..=256 characters".to_string());
    }
    let mut segments = Vec::new();
    for part in trimmed.split('.') {
        if part.is_empty() {
            return Err(format!("invalid empty segment in control key '{trimmed}'"));
        }
        let mut rest = part;
        if let Some(bracket_pos) = rest.find('[') {
            let field = &rest[..bracket_pos];
            if !field.is_empty() {
                validate_field_name(field)?;
                segments.push(PathSegment::Field(field.to_string()));
            }
            rest = &rest[bracket_pos..];
            while !rest.is_empty() {
                let Some(stripped) = rest.strip_prefix('[') else {
                    return Err(format!("unexpected trailing characters in key '{trimmed}'"));
                };
                let Some(end_pos) = stripped.find(']') else {
                    return Err(format!("unclosed '[' in key '{trimmed}'"));
                };
                let idx_str = &stripped[..end_pos];
                let idx: usize = idx_str
                    .parse()
                    .map_err(|_| format!("invalid array index '{idx_str}' in key '{trimmed}'"))?;
                segments.push(PathSegment::Index(idx));
                rest = &stripped[end_pos + 1..];
            }
        } else {
            validate_field_name(rest)?;
            segments.push(PathSegment::Field(rest.to_string()));
        }
    }
    if segments.is_empty() || segments.len() > 16 {
        return Err(format!("control key '{trimmed}' has invalid segment count"));
    }
    Ok(segments)
}

/// Validates a single identifier field segment against empty or prototype-polluting names.
fn validate_field_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || matches!(name, "__proto__" | "prototype" | "constructor")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(format!("invalid control key identifier '{name}'"));
    }
    Ok(())
}

/// Joins an optional repeater prefix (`"tiers[0]"`) with a relative control key (`"inputPrice"`).
#[must_use]
pub(crate) fn qualify_key(prefix: Option<&str>, key: &str) -> String {
    let trimmed = key.trim();
    match prefix {
        Some(p) if !p.is_empty() => format!("{p}.{trimmed}"),
        _ => trimmed.to_string(),
    }
}

/// Reads a JSON value at `path` from a `serde_json::Map`.
#[must_use]
pub(crate) fn get_json_path<'a>(root: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let segments = parse_config_path(path).ok()?;
    let mut iter = segments.iter();
    let PathSegment::Field(first) = iter.next()? else {
        return None;
    };
    let mut current = root.get(first)?;
    for seg in iter {
        match (current, seg) {
            (Value::Object(map), PathSegment::Field(k)) => current = map.get(k)?,
            (Value::Array(arr), PathSegment::Index(i)) => current = arr.get(*i)?,
            _ => return None,
        }
    }
    Some(current)
}

/// Writes `value` into a `serde_json::Map` at `path`, creating intermediate objects/arrays as needed.
///
/// # Errors
/// Returns an error if `path` is invalid or traverses an incompatible container type.
#[cfg(test)]
pub(crate) fn set_json_path(
    root: &mut Map<String, Value>,
    path: &str,
    value: Value,
) -> Result<(), String> {
    let segments = parse_config_path(path)?;
    let Some((first, rest)) = segments.split_first() else {
        return Err("empty config path".to_string());
    };
    let PathSegment::Field(first_key) = first else {
        return Err("config path must start with an object key".to_string());
    };
    if rest.is_empty() {
        root.insert(first_key.clone(), value);
        return Ok(());
    }
    let entry = root
        .entry(first_key.clone())
        .or_insert_with(|| empty_container_for(&rest[0]));
    set_json_value_recursive(entry, rest, value)
}

/// Recursive helper for [`set_json_path`].
#[cfg(test)]
fn set_json_value_recursive(
    target: &mut Value,
    segments: &[PathSegment],
    value: Value,
) -> Result<(), String> {
    let Some((head, tail)) = segments.split_first() else {
        *target = value;
        return Ok(());
    };
    match head {
        PathSegment::Field(field) => {
            if !target.is_object() {
                *target = Value::Object(Map::new());
            }
            let Some(map) = target.as_object_mut() else {
                return Err("expected object container".to_string());
            };
            if tail.is_empty() {
                map.insert(field.clone(), value);
                return Ok(());
            }
            let child = map
                .entry(field.clone())
                .or_insert_with(|| empty_container_for(&tail[0]));
            set_json_value_recursive(child, tail, value)
        }
        PathSegment::Index(idx) => {
            if *idx >= super::MAX_REPEATER_ITEMS {
                return Err(format!("array index {idx} exceeds maximum repeater size"));
            }
            if !target.is_array() {
                *target = Value::Array(Vec::new());
            }
            let Some(arr) = target.as_array_mut() else {
                return Err("expected array container".to_string());
            };
            while arr.len() <= *idx {
                arr.push(if tail.is_empty() {
                    Value::Null
                } else {
                    empty_container_for(&tail[0])
                });
            }
            if tail.is_empty() {
                arr[*idx] = value;
                return Ok(());
            }
            set_json_value_recursive(&mut arr[*idx], tail, value)
        }
    }
}

/// Allocates an empty JSON object or array matching the next path segment.
#[cfg(test)]
fn empty_container_for(seg: &PathSegment) -> Value {
    match seg {
        PathSegment::Field(_) => Value::Object(Map::new()),
        PathSegment::Index(_) => Value::Array(Vec::new()),
    }
}

/// Reads a value at `path` from a Boa `JsObject`.
pub(crate) fn read_js_config_path(
    root: &JsObject,
    path: &str,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let segments = parse_config_path(path).map_err(|msg| JsNativeError::typ().with_message(msg))?;
    let mut current = JsValue::from(root.clone());
    for seg in &segments {
        let Some(obj) = current.as_object() else {
            return Ok(JsValue::undefined());
        };
        current = match seg {
            PathSegment::Field(name) => obj.get(js_string!(name.as_str()), ctx)?,
            PathSegment::Index(idx) => obj.get(PropertyKey::from(*idx), ctx)?,
        };
        if current.is_null_or_undefined() {
            return Ok(current);
        }
    }
    Ok(current)
}

/// Writes `value` at `path` inside a Boa `JsObject`, creating intermediate objects/arrays if absent.
pub(crate) fn write_js_config_path(
    root: &JsObject,
    path: &str,
    value: JsValue,
    ctx: &mut Context,
) -> JsResult<()> {
    let segments = parse_config_path(path).map_err(|msg| JsNativeError::typ().with_message(msg))?;
    if segments.is_empty() {
        return Ok(());
    }
    let mut current = root.clone();
    for (idx, seg) in segments.iter().enumerate() {
        let is_last = idx + 1 == segments.len();
        if is_last {
            match seg {
                PathSegment::Field(name) => {
                    current.set(js_string!(name.as_str()), value, false, ctx)?;
                }
                PathSegment::Index(i) => {
                    current.set(PropertyKey::from(*i), value, false, ctx)?;
                }
            }
            return Ok(());
        }
        let next_seg = &segments[idx + 1];
        let existing = match seg {
            PathSegment::Field(name) => current.get(js_string!(name.as_str()), ctx)?,
            PathSegment::Index(i) => current.get(PropertyKey::from(*i), ctx)?,
        };
        let next_obj = if let Some(obj) = existing.as_object() {
            obj.clone()
        } else {
            let fresh = match next_seg {
                PathSegment::Field(_) => JsObject::with_object_proto(ctx.intrinsics()),
                PathSegment::Index(_) => boa_engine::object::builtins::JsArray::new(ctx).into(),
            };
            match seg {
                PathSegment::Field(name) => {
                    current.set(js_string!(name.as_str()), fresh.clone(), false, ctx)?;
                }
                PathSegment::Index(i) => {
                    current.set(PropertyKey::from(*i), fresh.clone(), false, ctx)?;
                }
            }
            fresh
        };
        current = next_obj;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_mutates_nested_repeater_paths() {
        let mut root = Map::new();
        assert!(set_json_path(&mut root, "tiers[0].inputPrice", json!("2.0")).is_ok());
        assert!(set_json_path(&mut root, "tiers[1].outputPrice", json!("8.0")).is_ok());
        assert_eq!(
            get_json_path(&root, "tiers[0].inputPrice"),
            Some(&json!("2.0"))
        );
        assert_eq!(
            get_json_path(&root, "tiers[1].outputPrice"),
            Some(&json!("8.0"))
        );
        assert!(parse_config_path("__proto__.polluted").is_err());
        assert!(parse_config_path("a..b").is_err());
    }
}

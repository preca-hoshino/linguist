//! Structural JSON truncation that keeps results valid and preserves their shape.

use serde_json::{Map, Value, json};

/// Marker embedded in truncated strings, arrays, and objects.
const TRUNCATION_MARKER: &str = "--- TRUNCATED ---";
/// Maximum shrink passes for one container.
const MAX_SHRINK_PASSES: usize = 128;

/// Returns the compact serialized character length of a JSON value.
pub(super) fn compact_char_len(value: &Value) -> usize {
    serde_json::to_string(value).map_or(usize::MAX, |text| text.chars().count())
}

/// Truncates one JSON value so its compact serialization fits `max_chars`.
///
/// Returns `true` when any content was shortened or omitted. The output remains valid JSON of
/// the same broad shape (objects keep keys until their values cannot be reduced, arrays drop
/// trailing items with a marker, strings end with the truncation marker).
pub(super) fn truncate_value(value: &mut Value, max_chars: usize) -> bool {
    let budget = max_chars.max(32);
    if compact_char_len(value) <= budget {
        return false;
    }
    shrink(value, budget);
    true
}

/// Shrinks a value in place until its serialized character length is within `budget`.
fn shrink(value: &mut Value, budget: usize) {
    if compact_char_len(value) <= budget {
        return;
    }
    match value {
        Value::String(text) => {
            *text = truncate_string(text, budget);
        }
        Value::Array(_) => shrink_array(value, budget),
        Value::Object(_) => shrink_object(value, budget),
        _ => {
            if budget < TRUNCATION_MARKER.len() + 4 {
                *value = Value::String("…".to_string());
            }
        }
    }
}

/// Truncates a string so its JSON-encoded form fits `budget` characters.
fn truncate_string(text: &str, budget: usize) -> String {
    let marker = format!("…{TRUNCATION_MARKER}");
    let marker_json_len =
        serde_json::to_string(&marker).map_or(marker.len(), |s| s.chars().count());
    if marker_json_len > budget {
        let fallback = "…";
        if serde_json::to_string(fallback).map_or(usize::MAX, |s| s.chars().count()) > budget {
            return String::new();
        }
        return fallback.to_string();
    }
    let available = budget.saturating_sub(marker_json_len);
    let chars = text.chars().collect::<Vec<_>>();
    let mut low = 0usize;
    let mut high = chars.len();
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let prefix = chars[..mid].iter().collect::<String>();
        let len =
            serde_json::to_string(&prefix).map_or(usize::MAX, |encoded| encoded.chars().count());
        if len <= available {
            low = mid;
        } else {
            high = mid.saturating_sub(1);
        }
    }
    let mut result = chars[..low].iter().collect::<String>();
    result.push_str(&marker);
    result
}

/// Shrinks an array by cutting the largest children first and dropping trailing items.
fn shrink_array(value: &mut Value, budget: usize) {
    let Value::Array(items) = value else {
        return;
    };
    if items.is_empty() {
        return;
    }
    let marker = Value::String(format!("... more items omitted {TRUNCATION_MARKER}"));
    let marker_len = compact_char_len(&marker);
    if budget <= marker_len + 2 {
        items.clear();
        return;
    }
    let content_budget = budget.saturating_sub(marker_len + 2);
    let mut cut = false;
    for _ in 0..MAX_SHRINK_PASSES {
        if compact_char_len(&Value::Array(items.clone())) <= content_budget {
            break;
        }
        let Some((index, child_len)) = largest_index(items) else {
            break;
        };
        let total = compact_char_len(&Value::Array(items.clone()));
        let over = total.saturating_sub(content_budget).max(1);
        let target = child_len.saturating_sub(over + 24).max(16);
        if target < child_len {
            shrink(&mut items[index], target);
            cut = true;
        }
        if compact_char_len(&Value::Array(items.clone())) <= content_budget {
            break;
        }
        let after = items.get(index).map_or(0, compact_char_len);
        if after >= child_len {
            if items.len() == 1 {
                if let Some(child) = items.first_mut() {
                    shrink(child, content_budget.saturating_sub(2));
                }
                cut = true;
                break;
            }
            items.pop();
            cut = true;
        }
    }
    while items.len() > 1 && compact_char_len(&Value::Array(items.clone())) > content_budget {
        items.pop();
        cut = true;
    }
    if compact_char_len(&Value::Array(items.clone())) > budget && !items.is_empty() {
        let keep = items.first().cloned().unwrap_or(Value::Null);
        items.clear();
        let mut only = keep;
        shrink(&mut only, budget.saturating_sub(2));
        items.push(only);
        cut = true;
    }
    if cut {
        while !items.is_empty()
            && compact_char_len(&Value::Array(items.clone())) + marker_len >= budget
        {
            items.pop();
        }
        if compact_char_len(&Value::Array(items.clone())) + marker_len < budget {
            items.push(marker);
        }
    }
}

/// Shrinks an object by cutting the largest values first and omitting entries when needed.
fn shrink_object(value: &mut Value, budget: usize) {
    let marker_key = "__truncated__";
    let mut omitted: Vec<String> = Vec::new();
    for _ in 0..MAX_SHRINK_PASSES {
        if !matches!(value, Value::Object(_)) {
            return;
        }
        if value.as_object().is_some_and(Map::is_empty) {
            return;
        }
        let total = compact_char_len(value);
        if total <= budget {
            break;
        }
        let Some((key, child_len)) = value.as_object().and_then(largest_map_entry) else {
            break;
        };
        let over = total.saturating_sub(budget).max(1);
        let target = child_len.saturating_sub(over + 32).max(16);
        if target < child_len
            && let Value::Object(map) = value
            && let Some(child) = map.get_mut(&key)
        {
            shrink(child, target);
        }
        if compact_char_len(value) <= budget {
            break;
        }
        let after = value
            .as_object()
            .and_then(|map| map.get(&key))
            .map_or(0, compact_char_len);
        if after >= child_len
            && key != marker_key
            && let Value::Object(map) = value
        {
            if map.len() <= 1 {
                if let Some(child) = map.get_mut(&key) {
                    shrink(child, budget.saturating_sub(key.len() + 6));
                }
                break;
            }
            map.remove(&key);
            omitted.push(key);
        }
    }
    loop {
        let total = compact_char_len(value);
        if total <= budget {
            break;
        }
        let key = value
            .as_object()
            .and_then(largest_map_entry)
            .map(|(key, _)| key);
        let Some(key) = key else {
            break;
        };
        let Some(object) = value.as_object_mut() else {
            break;
        };
        if key == marker_key || object.len() <= 1 {
            break;
        }
        object.remove(&key);
        omitted.push(key);
    }
    if !omitted.is_empty() {
        let summary = format!("omitted keys: {} {TRUNCATION_MARKER}", omitted.join(", "));
        let marker_len =
            serde_json::to_string(&summary).map_or(0, |text| text.len()) + marker_key.len() + 6;
        if compact_char_len(value) + marker_len <= budget
            && let Some(object) = value.as_object_mut()
        {
            object.insert(marker_key.to_string(), Value::String(summary));
        }
    }
    loop {
        if compact_char_len(value) <= budget {
            break;
        }
        let Some(object) = value.as_object_mut() else {
            break;
        };
        if object.is_empty() {
            break;
        }
        let Some(key) = object.keys().next().cloned() else {
            break;
        };
        object.remove(&key);
    }
}

/// Returns the index and serialized size of the largest array element.
fn largest_index(items: &[Value]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (index, item) in items.iter().enumerate() {
        let len = compact_char_len(item);
        if best.is_none_or(|(_, best_len)| len > best_len) {
            best = Some((index, len));
        }
    }
    best
}

/// Returns the key and serialized size of the largest object value.
fn largest_map_entry(map: &Map<String, Value>) -> Option<(String, usize)> {
    let mut best: Option<(String, usize)> = None;
    for (key, item) in map {
        let len = compact_char_len(item) + key.len() + 4;
        if best.as_ref().is_none_or(|(_, best_len)| len > *best_len) {
            best = Some((key.clone(), len));
        }
    }
    best
}

/// Wraps a value in the standard success envelope and truncates it to `max_chars`.
pub(super) fn bounded_success_envelope(
    mut data: Value,
    logs: Option<Vec<String>>,
    truncated_logs: usize,
    max_chars: usize,
) -> (Value, bool) {
    let payload = if let Some(logs) = logs {
        let mut obj = json!({ "result": data, "logs": logs });
        if truncated_logs > 0 {
            obj["truncatedLogs"] = json!(truncated_logs);
        }
        data = obj;
        data
    } else {
        data
    };
    let mut envelope = json!({ "ok": true, "data": payload });
    let original_chars = compact_char_len(&envelope);
    let truncated = truncate_envelope(&mut envelope, max_chars, original_chars);
    (envelope, truncated)
}

/// Truncates an envelope's `data` value and records truncation metadata.
pub(super) fn truncate_envelope(
    envelope: &mut Value,
    max_chars: usize,
    original_chars: usize,
) -> bool {
    if compact_char_len(envelope) <= max_chars {
        return false;
    }
    let meta_reserve = 160usize;
    let data_budget = max_chars.saturating_sub(meta_reserve).max(128);
    if let Some(data) = envelope.get_mut("data") {
        truncate_value(data, data_budget);
    }
    if let Some(obj) = envelope.as_object_mut() {
        let meta = obj.entry("meta".to_string()).or_insert_with(|| json!({}));
        if let Some(meta) = meta.as_object_mut() {
            meta.insert("truncated".to_string(), Value::Bool(true));
            meta.insert("originalChars".to_string(), json!(original_chars));
            meta.insert(
                "hint".to_string(),
                Value::String(
                    "Result was trimmed structurally. Use fields, a smaller limit, or pagination for full data."
                        .to_string(),
                ),
            );
        }
    }
    if compact_char_len(envelope) > max_chars {
        let over = compact_char_len(envelope).saturating_sub(max_chars);
        if let Some(data) = envelope.get_mut("data") {
            let current = compact_char_len(data);
            truncate_value(data, current.saturating_sub(over + 64).max(64));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{
        TRUNCATION_MARKER, bounded_success_envelope, compact_char_len, truncate_envelope,
        truncate_value,
    };
    use serde_json::{Value, json};

    #[test]
    fn small_values_are_unchanged() {
        let mut value = json!({"ok": true, "items": [1, 2, 3]});
        assert!(!truncate_value(&mut value, 200));
        assert_eq!(value["items"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn oversized_arrays_keep_shape_and_marker() {
        let items = (0..200)
            .map(|i| json!({"id": i, "name": format!("item-{i}")}))
            .collect::<Vec<_>>();
        let mut value = json!({ "items": items });
        assert!(truncate_value(&mut value, 800));
        assert!(compact_char_len(&value) <= 800);
        let array = value["items"].as_array().unwrap();
        assert_ne!(array.len(), 0);
        assert!(
            serde_json::to_string(&value)
                .unwrap()
                .contains(TRUNCATION_MARKER)
        );
    }

    #[test]
    fn oversized_strings_end_with_marker() {
        let mut value = json!({"text": "x".repeat(5000)});
        assert!(truncate_value(&mut value, 300));
        assert!(compact_char_len(&value) <= 300);
        assert!(value["text"].as_str().unwrap().contains(TRUNCATION_MARKER));
    }

    #[test]
    fn envelope_records_truncation_metadata() {
        let (envelope, truncated) = bounded_success_envelope(
            json!({"items": (0..100).map(|i| json!({"id": i, "payload": "y".repeat(50)})).collect::<Vec<_>>() }),
            None,
            0,
            1200,
        );
        assert!(truncated);
        assert_eq!(envelope["ok"], true);
        assert_eq!(envelope["meta"]["truncated"], true);
        assert!(envelope["meta"]["originalChars"].as_u64().unwrap() > 1200);
        assert!(compact_char_len(&envelope) <= 1200);
    }

    #[test]
    fn truncating_twice_keeps_meta_and_valid_json() {
        let mut envelope = json!({"ok": true, "data": {"blob": "z".repeat(4000)}});
        assert!(truncate_envelope(&mut envelope, 500, 4100));
        assert!(compact_char_len(&envelope) <= 500);
        assert_eq!(envelope["meta"]["truncated"], true);
        let parsed: Value =
            serde_json::from_str(&serde_json::to_string(&envelope).unwrap()).unwrap();
        assert_eq!(parsed["ok"], true);
    }
}

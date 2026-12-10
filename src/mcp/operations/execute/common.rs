//! Shared bounded argument validation and service error mapping.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::service::api_error::ApiError;

/// Parses an optional positive integer and enforces an operation-specific maximum.
pub(super) fn positive_integer(
    value: Option<&Value>,
    default: u64,
    max: u64,
    name: &str,
) -> Result<u64> {
    let number = match value {
        Some(Value::Number(value)) => value
            .as_u64()
            .ok_or_else(|| anyhow!("args.{name} must be a positive integer"))?,
        Some(_) => bail!("args.{name} must be an integer from 1 to {max}"),
        None => default,
    };
    if number == 0 || number > max {
        bail!("args.{name} must be an integer from 1 to {max}")
    }
    Ok(number)
}

/// Reads one optional non-empty string argument.
pub(super) fn optional_nonempty_string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value)),
        Some(_) => bail!("args.{key} must be a non-empty string"),
    }
}

/// Bounds all supplied optional string arguments before passing them to service code.
pub(super) fn validate_argument_string_lengths(
    args: &Map<String, Value>,
    keys: &[&str],
    max_chars: usize,
) -> Result<()> {
    for key in keys {
        if let Some(value) = args.get(*key) {
            let Some(value) = value.as_str() else {
                bail!("args.{key} must be a string")
            };
            if value.chars().count() > max_chars {
                bail!("args.{key} exceeds {max_chars} characters")
            }
        }
    }
    Ok(())
}

/// Rejects properties not explicitly supported by a typed operation.
pub(super) fn reject_unknown_keys(args: &Map<String, Value>, supported: &[&str]) -> Result<()> {
    if let Some(unknown) = args.keys().find(|key| !supported.contains(&key.as_str())) {
        bail!("unsupported argument '{unknown}'")
    }
    Ok(())
}

/// Converts an application error to its HTTP-equivalent status and JSON body.
pub(super) fn api_error(error: ApiError) -> (u16, Value) {
    let status = error.status.as_u16();
    let body = match error.message {
        Some(message) => json!({ "error": error.code, "message": message }),
        None => json!({ "error": error.code }),
    };
    (status, body)
}

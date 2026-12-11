//! Query-based discovery for common operations and exposed catalog routes.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::operations::TYPED_OPERATIONS;
use crate::mcp::operations::catalog_api::catalog_operations;

/// Searches operations allowed by the active MCP policy.
///
/// # Errors
/// Returns an error for an empty/oversized query or an invalid result limit.
#[allow(clippy::too_many_lines)]
pub fn discover_operations(
    policy: McpAccessPolicy,
    query: &str,
    detail: bool,
    limit: Option<u64>,
) -> Result<Value> {
    let query = query.trim();
    if query.is_empty() {
        bail!("search q must not be empty")
    }
    if query.chars().count() > 120 {
        bail!("search q exceeds 120 characters")
    }
    let limit = limit.unwrap_or(3);
    if !(1..=5).contains(&limit) {
        bail!("search limit must be an integer from 1 to 5")
    }
    let needle = query.to_ascii_lowercase();
    let terms = needle.split_whitespace().collect::<Vec<_>>();
    let mut matches = TYPED_OPERATIONS
        .iter()
        .filter(|operation| operation.side_effect.allowed(policy.read_only))
        .filter_map(|operation| {
            let haystack = format!(
                "{} {} {}",
                operation.id, operation.summary, operation.keywords
            )
            .to_ascii_lowercase();
            let compact_needle = needle
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>();
            let compact_haystack = haystack
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>();
            let score = if operation.id.eq_ignore_ascii_case(query) {
                0
            } else if operation.id.to_ascii_lowercase().contains(&needle) {
                1
            } else if !terms.is_empty()
                && (terms.iter().all(|term| haystack.contains(term))
                    || compact_haystack.contains(&compact_needle))
            {
                2
            } else {
                return None;
            };
            Some((score, operation))
        })
        .map(|(score, operation)| {
            let value = {
                if detail {
                    json!({
                        "op": operation.id,
                        "summary": operation.summary,
                        "arguments": operation.arguments,
                        "example": operation.example,
                    })
                } else {
                    json!({
                        "op": operation.id,
                        "summary": operation.summary,
                        "arguments": operation.arguments,
                    })
                }
            };
            (score, value)
        })
        .collect::<Vec<_>>();
    for route in
        catalog_operations().filter(|route| route.descriptor.side_effect.allowed(policy.read_only))
    {
        let haystack = format!(
            "{} {} {} {} {}",
            route.id,
            route.path,
            route.descriptor.id,
            route.descriptor.method,
            route.spec["summary"]
        )
        .to_ascii_lowercase();
        let score = if route.id.eq_ignore_ascii_case(query) {
            0
        } else if terms.iter().all(|term| haystack.contains(term)) {
            3
        } else {
            continue;
        };
        matches.push((score, route.discovery(detail && score == 0)));
    }
    matches.sort_by(|(left_score, left), (right_score, right)| {
        left_score
            .cmp(right_score)
            .then_with(|| left["op"].as_str().cmp(&right["op"].as_str()))
    });
    let limit = usize::try_from(limit).unwrap_or(5);
    let has_more = matches.len() > limit;
    let operations = matches
        .into_iter()
        .take(limit)
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    let suggestions = if operations.is_empty() {
        json!(["health", "logs", "billing", "catalog"])
    } else {
        json!([])
    };
    Ok(json!({
        "operations": operations,
        "hasMore": has_more,
        "query": query,
        "suggestions": suggestions,
    }))
}

/// Parses an optional unsigned integer from a query input.
///
/// # Errors
/// Returns an error when the value is not a positive integer.
pub fn parse_search_limit(value: Option<&Value>) -> Result<Option<u64>> {
    match value {
        None => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .map(Some)
            .ok_or_else(|| anyhow!("search limit must be a positive integer")),
        Some(_) => bail!("search limit must be an integer from 1 to 5"),
    }
}

#[cfg(test)]
mod tests {
    use super::discover_operations;
    use crate::mcp::auth::McpAccessPolicy;

    #[test]
    fn query_search_ranks_exact_ids_and_returns_compact_usage() {
        let policy = McpAccessPolicy {
            read_only: true,
            redact_secrets: true,
        };
        let found = discover_operations(policy, "system.health", true, None);
        assert!(found.is_ok());
        if let Ok(found) = found {
            assert_eq!(found["operations"][0]["op"], "system.health");
            assert!(found["operations"][0].get("arguments").is_some());
            assert_eq!(found["hasMore"], false);
        }
    }

    #[test]
    fn unspaced_chinese_query_matches_bilingual_operation_keywords() {
        let policy = McpAccessPolicy {
            read_only: true,
            redact_secrets: true,
        };
        let found = discover_operations(policy, "最近请求日志", false, None);
        assert!(found.is_ok());
        if let Ok(found) = found {
            assert_eq!(found["operations"][0]["op"], "logs.recent");
        }
    }

    #[test]
    fn query_search_limits_results_and_rejects_empty_query() {
        let policy = McpAccessPolicy {
            read_only: true,
            redact_secrets: true,
        };
        assert!(discover_operations(policy, "", false, None).is_err());
        let found = discover_operations(policy, "request", false, Some(1));
        assert!(found.is_ok());
        if let Ok(found) = found {
            assert_eq!(found["operations"].as_array().map(Vec::len), Some(1));
        }
        assert!(discover_operations(policy, "request", false, Some(6)).is_err());
    }
}

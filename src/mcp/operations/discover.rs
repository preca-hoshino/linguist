//! Weighted deterministic discovery for typed operations and exposed catalog routes.

use std::sync::OnceLock;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::operations::catalog_api::catalog_operations;
use crate::mcp::operations::{OperationDescriptor, TYPED_OPERATIONS, TypedOperation, lookup_id};

/// Maximum number of search results returned by one query.
const MAX_SEARCH_LIMIT: u64 = 10;
/// Default number of search results when the caller omits `limit`.
const DEFAULT_SEARCH_LIMIT: u64 = 5;

/// One indexed operation that can be returned by discovery.
#[derive(Debug, Clone)]
struct SearchEntry {
    /// Stable operation identifier.
    id: String,
    /// HTTP method or `OP` for typed business operations.
    method: String,
    /// Canonical route or business operation path.
    path: String,
    /// One-line purpose summary.
    summary: String,
    /// Compact argument signature.
    arguments: String,
    /// Searchable keywords and aliases.
    keywords: String,
    /// Searchable parameter names and descriptions.
    parameters_text: String,
    /// Policy descriptor for this operation.
    descriptor: OperationDescriptor,
    /// Typed operation metadata for typed entries.
    typed: Option<TypedOperation>,
    /// Compact result shape for non-detail searches.
    basic: Value,
    /// Detailed result shape for detail searches.
    detail: Value,
    /// Searchable lowercase haystack.
    haystack: String,
}

/// Returns the cached operation search index.
fn search_index() -> &'static [SearchEntry] {
    static INDEX: OnceLock<Vec<SearchEntry>> = OnceLock::new();
    INDEX.get_or_init(build_index)
}

/// Builds the search index once from typed metadata and the resolved `OpenAPI` spec.
fn build_index() -> Vec<SearchEntry> {
    let mut entries = Vec::new();
    for operation in TYPED_OPERATIONS {
        let descriptor = OperationDescriptor {
            id: operation.id,
            method: operation.method,
            path: operation.path,
            scope_mask: operation.scope_mask,
            side_effect: operation.side_effect,
        };
        let basic = json!({
            "op": operation.id,
            "summary": operation.summary,
            "arguments": operation.arguments,
        });
        let detail = json!({
            "op": operation.id,
            "summary": operation.summary,
            "arguments": operation.arguments,
            "example": operation.example,
        });
        let keywords = operation.keywords.to_string();
        entries.push(build_entry(
            operation.id,
            operation.method,
            operation.path,
            operation.summary,
            operation.arguments,
            keywords,
            String::new(),
            descriptor,
            Some(*operation),
            basic,
            detail,
        ));
    }
    for route in catalog_operations() {
        let id = route.id.to_string();
        let summary = route.spec["summary"].as_str().unwrap_or("").to_string();
        let method = route.descriptor.method.to_string();
        let path = route.path.to_string();
        let basic = route.discovery(false);
        let detail = route.discovery(true);
        let arguments = basic["arguments"].as_str().unwrap_or("").to_string();
        let parameters_text = collect_parameter_text(route.spec);
        let keywords = synthesize_keywords(&id, &path, &summary);
        entries.push(build_entry(
            &id,
            &method,
            &path,
            &summary,
            &arguments,
            keywords,
            parameters_text,
            route.descriptor,
            None,
            basic,
            detail,
        ));
    }
    entries
}

/// Builds one search entry and its normalized haystack.
#[allow(clippy::too_many_arguments)]
fn build_entry(
    id: &str,
    method: &str,
    path: &str,
    summary: &str,
    arguments: &str,
    keywords: String,
    parameters_text: String,
    descriptor: OperationDescriptor,
    typed: Option<TypedOperation>,
    basic: Value,
    detail: Value,
) -> SearchEntry {
    let haystack =
        format!("{id} {method} {path} {summary} {arguments} {keywords} {parameters_text}")
            .to_ascii_lowercase();
    SearchEntry {
        id: id.to_string(),
        method: method.to_string(),
        path: path.to_string(),
        summary: summary.to_string(),
        arguments: arguments.to_string(),
        keywords,
        parameters_text,
        descriptor,
        typed,
        basic,
        detail,
        haystack,
    }
}

/// Extracts parameter names and descriptions from an `OpenAPI` operation spec.
fn collect_parameter_text(spec: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(parameters) = spec.get("parameters").and_then(Value::as_array) {
        for parameter in parameters {
            if let Some(name) = parameter.get("name").and_then(Value::as_str) {
                parts.push(name.to_string());
            }
            if let Some(description) = parameter.get("description").and_then(Value::as_str) {
                parts.push(description.to_string());
            }
        }
    }
    if let Some(properties) = spec
        .pointer("/requestBody/content/application~1json/schema/properties")
        .and_then(Value::as_object)
    {
        for (name, schema) in properties {
            parts.push(name.clone());
            if let Some(description) = schema.get("description").and_then(Value::as_str) {
                parts.push(description.to_string());
            }
        }
    }
    parts.join(" ")
}

/// Adds common resource synonyms derived from route ids and paths.
fn synthesize_keywords(id: &str, path: &str, summary: &str) -> String {
    let mut words = Vec::new();
    words.push(id.to_ascii_lowercase());
    words.push(path.to_ascii_lowercase());
    words.push(summary.to_ascii_lowercase());
    let lower = format!("{id} {path} {summary}").to_ascii_lowercase();
    if lower.contains("provider-model") || lower.contains("providermodel") {
        words.push(
            "provider model models endpoint api key credential base url upstream model".to_string(),
        );
    }
    if lower.contains("project-model") || lower.contains("projectmodel") {
        words.push("project model models call model endpoint credential".to_string());
    }
    if lower.contains("provider") {
        words.push("provider providers credential api key endpoint base url".to_string());
    }
    if lower.contains("mcp") {
        words.push("mcp server endpoint route tool credential bearer token".to_string());
    }
    if lower.contains("route") {
        words.push("route routes routing rule script config".to_string());
    }
    if lower.contains("script") {
        words.push("script validate compile hook code".to_string());
    }
    if lower.contains("log") || lower.contains("recent") {
        words.push("logs recent request requests failures retries payload".to_string());
    }
    if lower.contains("billing") || lower.contains("cost") || lower.contains("attempt") {
        words.push("billing cost attempt retry price currency".to_string());
    }
    if lower.contains("pricing") || lower.contains("price") {
        words.push("pricing price cost token model".to_string());
    }
    words.join(" ")
}

/// Returns whether one operation is allowed under the current policy.
fn entry_allowed(policy: McpAccessPolicy, entry: &SearchEntry) -> bool {
    entry.typed.map_or_else(
        || policy.allows_operation(&entry.descriptor),
        |operation| policy.allows_typed(&operation),
    )
}

/// Searches operations allowed by the active MCP policy.
///
/// # Errors
/// Returns an error for an empty/oversized query or an invalid result limit.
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
    if query.chars().count() > 256 {
        bail!("search q exceeds 256 characters")
    }
    let limit = limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
    if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
        bail!("search limit must be an integer from 1 to {MAX_SEARCH_LIMIT}")
    }
    let query_lower = query.to_ascii_lowercase();
    let terms = tokenize_query(query);
    let mut matches = Vec::new();
    for entry in search_index()
        .iter()
        .filter(|entry| entry_allowed(policy, entry))
    {
        if let Some(score) = score_entry(entry, &query_lower, &terms) {
            matches.push((score, entry));
        }
    }
    matches.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.id.cmp(&right.id))
    });
    let total = matches.len();
    let limit_usize = usize::try_from(limit).unwrap_or(10);
    let operations = matches
        .into_iter()
        .take(limit_usize)
        .map(|(_, entry)| render_entry(entry, detail))
        .collect::<Vec<_>>();
    let suggestions = if operations.is_empty() {
        json!(closest_operation_ids(policy, query, 5))
    } else {
        json!([])
    };
    Ok(json!({
        "operations": operations,
        "hasMore": total > limit_usize,
        "total": total,
        "truncated": total > limit_usize,
        "query": query,
        "suggestions": suggestions,
    }))
}

/// Renders one search hit in compact or detailed form.
fn render_entry(entry: &SearchEntry, detail: bool) -> Value {
    let mut value = if detail {
        entry.detail.clone()
    } else {
        entry.basic.clone()
    };
    if let Some(object) = value.as_object_mut() {
        if entry.typed.is_none() {
            object.insert("method".to_string(), json!(entry.method));
            object.insert("path".to_string(), json!(entry.path));
        }
        if let Some(hint) = usage_hint(entry) {
            object
                .entry("hint".to_string())
                .or_insert_with(|| json!(hint));
        }
        if detail && entry.typed.is_some() {
            object.insert("method".to_string(), json!(entry.method));
            object.insert("path".to_string(), json!(entry.path));
        }
    }
    value
}

/// Returns one concise usage hint for an operation when its workflow is not obvious.
fn usage_hint(entry: &SearchEntry) -> Option<String> {
    let lower = entry.id.to_ascii_lowercase();
    if entry.typed.is_some() {
        if lower == "logs.recent" {
            return Some(
                "Pass filters as flat args: execute({op:'logs.recent',args:{status:'error',limit:5}})."
                    .to_string(),
            );
        }
        return None;
    }
    if lower.starts_with("update") {
        return Some(
            "Read get*Detail first for expectedRevision, then pass updated fields as flat args or {body:{...}}."
                .to_string(),
        );
    }
    if lower.starts_with("list") {
        return Some(
            "Pass query filters flat or under args.query, e.g. {args:{q:'name',pageSize:20}}."
                .to_string(),
        );
    }
    if lower.starts_with("get") && lower.ends_with("detail") {
        return Some(
            "Pass identifiers as {args:{id:'...'}} or {args:{query:{id:'...'}}}.".to_string(),
        );
    }
    None
}

/// Scores one entry against query terms; returns `None` when nothing matched.
fn score_entry(entry: &SearchEntry, query_lower: &str, terms: &[String]) -> Option<u32> {
    let id_lower = entry.id.to_ascii_lowercase();
    let mut score = 0u32;
    if id_lower == query_lower {
        score = score.saturating_add(1000);
    }
    let mut matched_terms = 0usize;
    for term in terms {
        let term_score = score_term(entry, &id_lower, term);
        if term_score > 0 {
            matched_terms += 1;
            score = score.saturating_add(term_score);
        }
    }
    if matched_terms == 0 {
        // Allow CJK phrase matches and full-query path/summary hits without whitespace tokens.
        let compact_query = compact_ascii(query_lower);
        if !compact_query.is_empty() {
            let compact_haystack = compact_ascii(&entry.haystack);
            if compact_haystack.contains(&compact_query) {
                score = score.saturating_add(40);
                matched_terms = 1;
            }
        } else if entry.haystack.contains(query_lower) {
            score = score.saturating_add(40);
            matched_terms = 1;
        }
    }
    if matched_terms == 0 {
        return None;
    }
    if terms.len() > 1 && matched_terms == terms.len() {
        score = score.saturating_mul(13) / 10;
    }
    if query_lower.len() >= 3 && entry.haystack.contains(query_lower) {
        score = score.saturating_add(30);
    }
    if entry.id.to_ascii_lowercase().starts_with(query_lower) && !query_lower.is_empty() {
        score = score.saturating_add(60);
    }
    Some(score)
}

/// Scores one query term against the weighted fields of an entry.
fn score_term(entry: &SearchEntry, id_lower: &str, term: &str) -> u32 {
    if term.is_empty() {
        return 0;
    }
    let mut score = 0u32;
    if id_lower == term {
        score = score.max(80);
    }
    if id_lower.starts_with(term) {
        score = score.max(60);
    }
    if id_lower.contains(term) {
        score = score.max(42);
    }
    if entry.path.to_ascii_lowercase().contains(term) {
        score = score.max(24);
    }
    if entry.parameters_text.to_ascii_lowercase().contains(term) {
        score = score.max(18);
    }
    if entry.summary.to_ascii_lowercase().contains(term) {
        score = score.max(14);
    }
    if entry.keywords.to_ascii_lowercase().contains(term) {
        score = score.max(12);
    }
    if entry.arguments.to_ascii_lowercase().contains(term) {
        score = score.max(8);
    }
    if entry.method.eq_ignore_ascii_case(term) {
        score = score.max(4);
    }
    score
}

/// Splits a query into normalized terms while preserving CJK phrases.
fn tokenize_query(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for raw in query.split_whitespace() {
        let trimmed = raw
            .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '.');
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        terms.push(lower);
    }
    terms.sort();
    terms.dedup();
    terms
}

/// Keeps only ASCII alphanumeric characters for compact phrase comparisons.
fn compact_ascii(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// Returns nearest allowed operation IDs for a query that matched nothing.
fn closest_operation_ids(policy: McpAccessPolicy, query: &str, limit: usize) -> Vec<String> {
    let needle = compact_ascii(&query.to_ascii_lowercase());
    let mut scored = search_index()
        .iter()
        .filter(|entry| entry_allowed(policy, entry))
        .map(|entry| {
            let candidate = compact_ascii(&entry.id.to_ascii_lowercase());
            let distance = if needle.is_empty() {
                0
            } else if candidate.contains(&needle) || needle.contains(&candidate) {
                1
            } else {
                levenshtein(&needle, &candidate).min(9999)
            };
            (distance, entry.id.clone())
        })
        .collect::<Vec<_>>();
    scored.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    scored.into_iter().take(limit).map(|(_, id)| id).collect()
}

/// Computes the Levenshtein edit distance between two ASCII strings.
fn levenshtein(left: &str, right: &str) -> usize {
    let right_chars = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right_chars.len()).collect::<Vec<_>>();
    for (i, left_char) in left.chars().enumerate() {
        let mut current = vec![i + 1; right_chars.len() + 1];
        for (j, right_char) in right_chars.iter().enumerate() {
            let cost = usize::from(left_char != *right_char);
            let deletion = previous[j + 1] + 1;
            let insertion = current[j] + 1;
            let substitution = previous[j] + cost;
            current[j + 1] = deletion.min(insertion).min(substitution);
        }
        previous = current;
    }
    previous.last().copied().unwrap_or(0)
}

/// Returns detailed metadata for one exact operation ID if the current policy allows it.
#[must_use]
pub fn describe_operation(policy: McpAccessPolicy, op: &str) -> Option<Value> {
    search_index()
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(op) && entry_allowed(policy, entry))
        .map(|entry| render_entry(entry, true))
}

/// Returns up to `limit` allowed operation IDs closest to `name`.
#[must_use]
pub fn suggest_operation_ids(policy: McpAccessPolicy, name: &str, limit: usize) -> Vec<String> {
    let needle = compact_ascii(&name.to_ascii_lowercase());
    let needle_lower = name.to_ascii_lowercase();
    let mut scored = search_index()
        .iter()
        .filter(|entry| entry_allowed(policy, entry))
        .map(|entry| {
            let id_lower = entry.id.to_ascii_lowercase();
            let candidate = compact_ascii(&id_lower);
            let score = if id_lower == needle_lower {
                0
            } else if id_lower.starts_with(&needle_lower) || needle_lower.starts_with(&id_lower) {
                1
            } else if candidate.contains(&needle) || needle.contains(&candidate) {
                2
            } else {
                3 + levenshtein(&needle, &candidate)
            };
            (score, entry.id.clone())
        })
        .collect::<Vec<_>>();
    scored.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    scored.into_iter().take(limit).map(|(_, id)| id).collect()
}

/// Returns whether an exact allowed operation exists under the policy.
#[must_use]
pub fn operation_is_allowed(policy: McpAccessPolicy, name: &str) -> bool {
    if let Some(typed) = lookup_id(name) {
        return policy.allows_typed(typed);
    }
    search_index().iter().any(|entry| {
        entry.typed.is_none() && entry.id.eq_ignore_ascii_case(name) && entry_allowed(policy, entry)
    })
}

/// Parses an optional unsigned integer from a search limit input.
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
        Some(_) => bail!("search limit must be an integer from 1 to {MAX_SEARCH_LIMIT}"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{describe_operation, discover_operations, parse_search_limit};
    use crate::mcp::auth::McpAccessPolicy;

    #[test]
    fn query_search_ranks_exact_ids_and_returns_compact_usage() {
        let policy = McpAccessPolicy::read_only_all(true);
        let found = discover_operations(policy, "system.health", true, None).unwrap();
        assert_eq!(found["operations"][0]["op"], "system.health");
        assert!(found["operations"][0].get("arguments").is_some());
        assert!(found["operations"][0].get("example").is_some());
        assert_eq!(found["hasMore"], false);
        assert_eq!(found["total"], 1);
    }

    #[test]
    fn multi_word_queries_are_ranked_instead_of_requiring_all_terms() {
        let policy = McpAccessPolicy::full_access(true);
        let found =
            discover_operations(policy, "getProvidersDetail updateProviders", true, None).unwrap();
        let operations = found["operations"].as_array().unwrap();
        assert!(
            operations
                .iter()
                .any(|item| item["op"] == "getProvidersDetail")
        );
        assert!(
            operations
                .iter()
                .any(|item| item["op"] == "updateProviders")
        );
    }

    #[test]
    fn unspaced_chinese_query_matches_bilingual_operation_keywords() {
        let policy = McpAccessPolicy::read_only_all(true);
        let found = discover_operations(policy, "最近请求日志", false, None).unwrap();
        assert_eq!(found["operations"][0]["op"], "logs.recent");
    }

    #[test]
    fn query_search_limits_results_and_rejects_empty_query() {
        let policy = McpAccessPolicy::read_only_all(true);
        assert!(discover_operations(policy, "", false, None).is_err());
        let found = discover_operations(policy, "request", false, Some(1)).unwrap();
        assert_eq!(found["operations"].as_array().map(Vec::len), Some(1));
        assert!(discover_operations(policy, "request", false, Some(11)).is_err());
        assert!(parse_search_limit(Some(&serde_json::json!(10))).is_ok());
    }

    #[test]
    fn empty_results_return_closest_operation_ids() {
        let policy = McpAccessPolicy::read_only_all(true);
        let found = discover_operations(policy, "utterly-unknown-task", false, None).unwrap();
        assert_eq!(found["operations"], serde_json::json!([]));
        assert!(
            found["suggestions"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
    }

    #[test]
    fn describe_returns_schema_details_for_exact_matches() {
        let policy = McpAccessPolicy::read_only_all(true);
        let described = describe_operation(policy, "listProviders").unwrap();
        assert_eq!(described["op"], "listProviders");
        assert!(described.get("queryParameters").is_some());
    }
}

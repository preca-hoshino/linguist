//! Header filtering, project authentication, and safe outbound HTTP header construction.

use std::collections::BTreeMap;

use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::Response;
use reqwest::header::CONTENT_TYPE;

use super::openai_error;

/// Filters authorization and cookie headers from the inbound lifecycle context.
pub(super) fn script_visible_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let lower = name.as_str().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "authorization" | "cookie" | "set-cookie" | "proxy-authorization" | "x-api-key"
            ) {
                return None;
            }
            value.to_str().ok().map(|value| (lower, value.to_string()))
        })
        .collect()
}

/// Returns whether a response header is reserved for gateway protocol control.
pub(super) fn is_protected_response_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "transfer-encoding"
            | "content-length"
            | "content-encoding"
            | "set-cookie"
            | "www-authenticate"
            | "proxy-authenticate"
    )
}

/// Copies a strict allowlist of non-sensitive diagnostic and rate-limit headers from the upstream
/// response onto the downstream response headers before `onResponseHeaders` hooks execute.
pub(super) fn seed_passthrough_response_headers(upstream: &HeaderMap, dst: &mut HeaderMap) {
    for (name, value) in upstream {
        let lower = name.as_str();
        let allowed = matches!(
            lower,
            "x-request-id"
                | "request-id"
                | "openai-processing-ms"
                | "openai-version"
                | "retry-after"
        ) || lower.starts_with("x-ratelimit-");
        if !allowed || is_protected_response_header(name) {
            continue;
        }
        let raw = value.as_bytes();
        if raw.is_empty() || raw.len() > 256 || raw.iter().any(u8::is_ascii_control) {
            continue;
        }
        if !dst.contains_key(name) {
            dst.insert(name.clone(), value.clone());
        }
    }
}

/// Verifies the request's `Authorization: Bearer <token>` against the path project's `apiKey`.
///
/// Unknown projects, projects without a configured key, and wrong/missing tokens all produce the
/// same `401` response so project IDs cannot be enumerated.
pub(super) fn verify_project_auth(
    catalog: &crate::catalog::RuntimeCatalog,
    project_id: &str,
    headers: &HeaderMap,
) -> Option<Response> {
    let authorized = extract_bearer_token(headers)
        .is_some_and(|token| catalog.verify_project_key(project_id, token));

    if authorized {
        None
    } else {
        Some(openai_error(
            StatusCode::UNAUTHORIZED,
            "Invalid or missing project Bearer API key",
            "authentication_error",
        ))
    }
}

/// Extracts Bearer token from `Authorization` header.
pub(super) fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let auth = headers.get("authorization")?.to_str().ok()?.trim();
    auth.strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Injects `authorization: Bearer <api_key>` unless Stage ⑤ already defined an authorization header.
pub(super) fn inject_provider_auth_if_absent(
    headers: &mut BTreeMap<String, String>,
    api_key: &str,
) {
    if api_key.trim().is_empty() {
        return;
    }
    let has_auth = headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("authorization"));
    if !has_auth {
        headers.insert("authorization".to_string(), format!("Bearer {api_key}"));
    }
}

/// Applies script-prepared outbound headers while ensuring `Content-Type` is sent at most once.
///
/// Stage ① seeds `"content-type": "application/json"`, and scripts may override or remove it.
/// Because `reqwest::RequestBuilder::header` appends rather than replaces, always calling
/// `.header(CONTENT_TYPE, "application/json")` afterward emits duplicate `content-type` headers
/// that strict upstreams (such as `DeepSeek`) reject with HTTP 415.
pub(super) fn apply_outbound_headers(
    mut req_builder: reqwest::RequestBuilder,
    outbound_headers: &BTreeMap<String, String>,
) -> reqwest::RequestBuilder {
    let mut has_content_type = false;
    for (k, v) in outbound_headers {
        if k.eq_ignore_ascii_case("content-type") {
            if has_content_type {
                continue;
            }
            has_content_type = true;
        }
        req_builder = req_builder.header(k, v);
    }
    if !has_content_type {
        req_builder = req_builder.header(CONTENT_TYPE, "application/json");
    }
    req_builder
}

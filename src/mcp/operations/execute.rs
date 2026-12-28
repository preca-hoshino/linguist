//! Direct MCP operation execution without entering the Boa sandbox.

mod billing;
mod catalog;
mod common;
mod health;
mod logs;
mod mcp;
mod projection;
mod workflows;

use anyhow::{Result, bail};
use serde_json::{Map, Value};

use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::dispatcher::{McpApiResponse, dispatch_api_request};
use crate::mcp::operations::catalog_api::catalog_operations;
use crate::mcp::operations::discover::suggest_operation_ids;
use crate::mcp::operations::{lookup_id, resolve_operation_name};
use crate::state::AppState;

use self::billing::execute_billing_attempts;
use self::catalog::execute_catalog_resolve;
use self::health::execute_health;
use self::logs::{execute_recent_logs, execute_script_logs};
use self::mcp::{
    execute_core_runtime, execute_mcp_overview, execute_mcp_recent_logs, execute_mcp_server_test,
};
use self::projection::{apply_view, project_fields_flexible, validate_fields};
use self::workflows::{execute_billing_compare, execute_logs_investigate, execute_read_batch};

/// Runs one allowlisted operation with strict outer argument validation.
///
/// # Errors
/// Returns an error for an unknown, disallowed, or malformed operation request.
#[allow(clippy::too_many_lines)]
pub async fn execute_operation(
    state: &AppState,
    policy: McpAccessPolicy,
    operation: &str,
    args: Option<&Value>,
    view: Option<&str>,
    fields: Option<&Value>,
) -> Result<McpApiResponse> {
    let requested = operation.trim();
    let canonical =
        resolve_operation_name(policy, requested).unwrap_or_else(|| requested.to_string());
    let catalog_route = catalog_operations().find(|route| route.id == canonical);
    if let Some(route) = catalog_route {
        if !policy.allows_operation(&route.descriptor) {
            bail!("operation '{canonical}' is not permitted by the current MCP policy");
        }
        let empty = Map::new();
        let args_map = match args {
            None => &empty,
            Some(Value::Object(map)) => map,
            Some(_) => bail!("operation args must be an object"),
        };
        let mut response = dispatch_api_request(state, policy, route.request(args_map)?).await;
        if response.is_ok() {
            response.body = apply_view(view, response.body);
            if let Some(fields) = fields {
                response.body = project_fields_flexible(&canonical, &response.body, fields, false)?;
            }
        }
        return Ok(response);
    }
    let Some(descriptor) = lookup_id(&canonical) else {
        let suggestions = suggest_operation_ids(policy, requested, 3);
        if suggestions.is_empty() {
            bail!(
                "unknown MCP operation '{requested}'; use search to discover supported operations"
            )
        }
        bail!(
            "unknown MCP operation '{requested}'; did you mean: {}? Use search to inspect supported operations.",
            suggestions.join(", ")
        )
    };
    if !policy.allows_typed(descriptor) {
        bail!("operation '{canonical}' is not permitted by the current MCP policy")
    }
    if view.is_some_and(|value| value != "summary") {
        bail!("unsupported view; supported value: 'summary'")
    }
    if let Some(fields) = fields {
        validate_fields(&canonical, fields)?;
    }
    let normalized = normalize_typed_args(args)?;
    let mut response = match canonical.as_str() {
        "system.health" => execute_health(state, &normalized).await?,
        "core.runtime" => execute_core_runtime(state, &normalized).await?,
        "logs.recent" => execute_recent_logs(state, &normalized).await?,
        "logs.investigate" => execute_logs_investigate(state, policy, &normalized).await?,
        "billing.compare" => execute_billing_compare(state, &normalized).await?,
        "read.batch" => execute_read_batch(state, policy, &normalized).await?,
        "mcp.logs.recent" => execute_mcp_recent_logs(state, &normalized).await?,
        "mcp.overview" => execute_mcp_overview(state, &normalized).await?,
        "mcp.server.test" => execute_mcp_server_test(state, &normalized).await?,
        "scripts.logs" => execute_script_logs(state, &normalized).await?,
        "catalog.resolve" => execute_catalog_resolve(state, policy, &normalized)?,
        "billing.attempts" => execute_billing_attempts(state, &normalized).await?,
        _ => bail!("operation '{canonical}' has no typed handler"),
    };
    if response.is_ok() {
        response.body = apply_view(view, response.body);
        if let Some(fields) = fields {
            response.body = project_fields_flexible(&canonical, &response.body, fields, true)?;
        }
    }
    Ok(response)
}

/// Normalizes typed operation arguments, accepting a single `{query:{...}}` wrapper.
fn normalize_typed_args(args: Option<&Value>) -> Result<Map<String, Value>> {
    let empty = Map::new();
    let Some(value) = args else {
        return Ok(empty);
    };
    let Value::Object(map) = value else {
        bail!("operation args must be an object")
    };
    if map.len() == 1
        && let Some(Value::Object(inner)) = map.get("query")
    {
        return Ok(inner.clone());
    }
    Ok(map.clone())
}

/// Runs one built-in read-only recipe used by sandbox `codemode.run`.
///
/// # Errors
/// Returns an error for an unknown recipe or an upstream operation failure.
pub(crate) async fn run_recipe(
    state: &AppState,
    policy: McpAccessPolicy,
    name: &str,
    args: Option<&Value>,
) -> Result<Value> {
    workflows::execute_recipe(state, policy, name, args).await
}

/// Returns whether `name` resolves to a read or validate-only operation.
#[must_use]
pub(crate) fn operation_is_read_only(policy: McpAccessPolicy, name: &str) -> bool {
    let canonical = resolve_operation_name(policy, name).unwrap_or_else(|| name.to_string());
    if let Some(operation) = lookup_id(&canonical) {
        return policy.allows_typed(operation)
            && matches!(
                operation.side_effect,
                crate::mcp::operations::SideEffect::Read
                    | crate::mcp::operations::SideEffect::Validate
            );
    }
    if let Some(route) = catalog_operations().find(|route| route.id == canonical) {
        return policy.allows_operation(&route.descriptor)
            && matches!(
                route.descriptor.side_effect,
                crate::mcp::operations::SideEffect::Read
                    | crate::mcp::operations::SideEffect::Validate
            );
    }
    false
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{
        billing::compact_billing_attempts,
        catalog::entity_candidate,
        health::stable_dependency,
        logs::{compact_recent_logs, validate_nonempty_filters, validate_recent_status},
        projection::{project_fields_flexible, validate_fields},
    };
    use serde_json::json;

    #[test]
    fn health_dependency_projection_hides_diagnostic_text() {
        assert_eq!(stable_dependency(Some(&json!("ok"))), json!("ok"));
        assert_eq!(
            stable_dependency(Some(&json!("disabled"))),
            json!("disabled")
        );
        assert_eq!(
            stable_dependency(Some(&json!("error: password=secret"))),
            json!("unavailable")
        );
        assert_eq!(
            stable_dependency(Some(&json!("degraded: Redis stack trace"))),
            json!("degraded")
        );
    }

    #[test]
    fn recent_log_projection_is_bounded_and_omits_admin_filters() {
        let value = json!({"items":[{"requestUid":"a","requestBody":"secret","statusCode":200}, {"statusCode":500}, {"statusCode":401}],"hasNext":true,"projects":["private filter options"]});
        let value = compact_recent_logs(value, 2);
        assert_eq!(value["items"].as_array().map(Vec::len), Some(2));
        assert!(value["items"][0].get("requestBody").is_none());
        assert!(value.get("projects").is_none());
    }

    #[test]
    fn recent_filter_validation_rejects_empty_values_that_would_disable_filtering() {
        let args = serde_json::Map::from_iter([("projectId".to_string(), json!("  "))]);
        assert!(validate_nonempty_filters(&args, &["projectId"]).is_err());
        let args = serde_json::Map::from_iter([("projectId".to_string(), json!("prj_123"))]);
        assert!(validate_nonempty_filters(&args, &["projectId"]).is_ok());
    }

    #[test]
    fn recent_status_validation_rejects_values_that_would_disable_filtering() {
        for status in [json!("erro"), json!("SUCCESS"), json!(5)] {
            let args = serde_json::Map::from_iter([("status".to_string(), status)]);
            assert!(validate_recent_status(&args).is_err());
        }
        for status in [json!("all"), json!("success"), json!("error")] {
            let args = serde_json::Map::from_iter([("status".to_string(), status)]);
            assert!(validate_recent_status(&args).is_ok());
        }
    }

    #[test]
    fn billing_projection_omits_detailed_attempt_payloads() {
        let body = compact_billing_attempts(
            json!({"items":[{"requestUid":"a","details":{"secret":"x"},"billingStatus":"priced"}],"hasNext":true}),
        );
        assert_eq!(body["items"][0]["billingStatus"], "priced");
        assert!(body["items"][0].get("details").is_none());
        assert_eq!(body["hasNext"], true);
    }

    #[test]
    fn catalog_projection_contains_no_secrets_or_script_fields() {
        let item = entity_candidate("provider", "p1", "slug", "Provider", true, None);
        assert!(item.get("apiKey").is_none());
        assert!(item.get("scripts").is_none());
    }

    #[test]
    fn field_projection_rejects_unknown_fields() {
        let projected = project_fields_flexible(
            "system.health",
            &json!({"status":"ok","service":"linguist"}),
            &json!(["status"]),
            true,
        );
        assert_eq!(projected.ok(), Some(json!({"status":"ok"})));
        assert!(validate_fields("system.health", &json!(["databaseSecret"])).is_err());
    }
}

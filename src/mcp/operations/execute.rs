//! Direct MCP operation execution without entering the Boa sandbox.

mod billing;
mod catalog;
mod common;
mod health;
mod logs;
mod mcp;
mod projection;

use anyhow::{Result, bail};
use serde_json::{Map, Value};

use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::dispatcher::{McpApiResponse, dispatch_api_request};
use crate::mcp::operations::catalog_api::catalog_operations;
use crate::mcp::operations::lookup_id;
use crate::state::AppState;

use self::billing::execute_billing_attempts;
use self::catalog::execute_catalog_resolve;
use self::health::execute_health;
use self::logs::{execute_recent_logs, execute_script_logs};
use self::mcp::{
    execute_core_runtime, execute_mcp_overview, execute_mcp_recent_logs, execute_mcp_server_test,
};
use self::projection::{project_fields, validate_fields};

/// Runs one allowlisted operation with strict outer argument validation.
///
/// # Errors
/// Returns an error for an unknown, disallowed, or malformed operation request.
pub async fn execute_operation(
    state: &AppState,
    policy: McpAccessPolicy,
    operation: &str,
    args: Option<&Value>,
    view: Option<&str>,
    fields: Option<&Value>,
) -> Result<McpApiResponse> {
    if let Some(route) = catalog_operations().find(|route| route.id == operation) {
        if !policy.allows_operation(&route.descriptor) {
            bail!("operation not permitted by the current MCP policy");
        }
        if view.is_some() || fields.is_some() {
            bail!("catalog API operations do not support view or fields");
        }
        let empty = Map::new();
        let args = match args {
            None => &empty,
            Some(Value::Object(args)) => args,
            Some(_) => bail!("operation args must be an object"),
        };
        return Ok(dispatch_api_request(state, policy, route.request(args)?).await);
    }
    let Some(descriptor) = lookup_id(operation) else {
        bail!("unknown MCP operation '{operation}'; use search to discover supported operations")
    };
    if !policy.allows_typed(descriptor) {
        bail!("operation '{operation}' is not permitted by the current MCP policy")
    }
    if view.is_some_and(|value| value != "summary") {
        bail!("unsupported view; supported value: 'summary'")
    }
    if let Some(fields) = fields {
        validate_fields(operation, fields)?;
    }
    let empty_args = Map::new();
    let args = match args {
        Some(Value::Object(map)) => map,
        Some(_) => bail!("operation args must be an object"),
        None => &empty_args,
    };

    let mut response = match operation {
        "system.health" => execute_health(state, args).await?,
        "core.runtime" => execute_core_runtime(state, args).await?,
        "logs.recent" => execute_recent_logs(state, args).await?,
        "mcp.logs.recent" => execute_mcp_recent_logs(state, args).await?,
        "mcp.overview" => execute_mcp_overview(state, args).await?,
        "mcp.server.test" => execute_mcp_server_test(state, args).await?,
        "scripts.logs" => execute_script_logs(state, args).await?,
        "catalog.resolve" => execute_catalog_resolve(state, policy, args)?,
        "billing.attempts" => execute_billing_attempts(state, args).await?,
        _ => bail!("operation '{operation}' has no typed handler"),
    };

    if response.is_ok()
        && let Some(fields) = fields
    {
        response.body = project_fields(operation, &response.body, fields)?;
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{
        billing::compact_billing_attempts,
        catalog::entity_candidate,
        health::stable_dependency,
        logs::{compact_recent_logs, validate_nonempty_filters, validate_recent_status},
        projection::project_fields,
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
        let projected = project_fields(
            "system.health",
            &json!({"status":"ok","service":"linguist"}),
            &json!(["status"]),
        );
        assert_eq!(projected.ok(), Some(json!({"status":"ok"})));
        assert!(project_fields("system.health", &json!({}), &json!(["databaseSecret"])).is_err());
    }
}

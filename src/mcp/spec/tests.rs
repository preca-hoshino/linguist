//! `OpenAPI` and MCP routing contract tests.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn contains_ref(val: &Value) -> bool {
    match val {
        Value::Object(map) => {
            if map.contains_key("$ref") {
                return true;
            }
            map.values().any(contains_ref)
        }
        Value::Array(arr) => arr.iter().any(contains_ref),
        _ => false,
    }
}

#[test]
fn frozen_http_contract_fixture_matches_openapi_and_mcp_dispatcher() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../scripts/bench/contracts/http-openapi.json"
    ))
    .unwrap();
    assert_eq!(fixture["schemaVersion"], 1);
    assert_eq!(fixture["baselineCommit"], "9633a72");

    let paths = resolved_openapi_spec()["paths"].as_object().unwrap();
    for (path, methods) in fixture["operations"].as_object().unwrap() {
        let actual_methods = paths
            .get(path)
            .unwrap_or_else(|| panic!("OpenAPI contract path disappeared: {path}"));
        for (method, contract) in methods.as_object().unwrap() {
            let operation = actual_methods
                .get(method)
                .unwrap_or_else(|| panic!("OpenAPI contract method disappeared: {method} {path}"));
            assert_eq!(operation["operationId"], contract["operationId"]);
            assert!(crate::mcp::dispatcher::is_supported_route(method, path));

            let parameters = operation["parameters"].as_array();
            for required in contract["requiredQuery"].as_array().unwrap() {
                let name = required.as_str().unwrap();
                assert!(
                    parameters.is_some_and(|params| {
                        params.iter().any(|parameter| {
                            parameter["in"] == "query"
                                && parameter["name"] == name
                                && parameter["required"] == true
                        })
                    }),
                    "missing required query parameter {name} for {method} {path}"
                );
            }
        }
    }

    assert!(crate::mcp::dispatcher::is_supported_route(
        "GET", "/healthz"
    ));
    assert!(!crate::mcp::dispatcher::is_supported_route(
        "GET",
        "/api/v1/mcp/info"
    ));
}

#[test]
fn openapi_search_view_respects_the_shared_side_effect_policy() {
    use crate::mcp::auth::{McpAccessPolicy, McpScopeSet};
    use crate::mcp::operations::lookup;

    let read_only_policy = McpAccessPolicy::read_only_all(true);
    let writable_policy = McpAccessPolicy::full_access(true);
    let full_spec = resolved_openapi_spec();
    let read_only_spec = openapi_spec_for_policy(read_only_policy);
    let writable_spec = openapi_spec_for_policy(writable_policy);
    let summary: Value =
        serde_json::from_str(&openapi_summary_json_for_policy(read_only_policy)).unwrap();
    let advertised = summary["operations"].as_array().unwrap();
    assert!(advertised.iter().any(|operation| {
        operation["method"] == "GET" && operation["path"] == "/api/v1/catalog/providers"
    }));
    assert!(!advertised.iter().any(|operation| {
        operation["path"] == "/api/v1/catalog/providers"
            && ["POST", "PUT", "DELETE"].contains(&operation["method"].as_str().unwrap_or(""))
    }));
    assert!(advertised.iter().any(|operation| {
        operation["method"] == "POST" && operation["path"] == "/api/v1/catalog/scripts/validate"
    }));

    for (path, methods) in full_spec["paths"].as_object().unwrap() {
        for method in methods.as_object().unwrap().keys() {
            let descriptor = lookup(method, path);
            let read_only_allowed = descriptor.is_some_and(|route| route.side_effect.allowed(true));
            let writable_allowed = descriptor.is_some_and(|route| route.side_effect.allowed(false));
            assert_eq!(
                read_only_spec["paths"][path][method].is_object(),
                read_only_allowed,
                "read-only visibility for {method} {path}"
            );
            assert_eq!(
                writable_spec["paths"][path][method].is_object(),
                writable_allowed,
                "writable visibility for {method} {path}"
            );
        }
    }

    assert!(read_only_spec["paths"]["/api/v1/catalog/providers"]["get"].is_object());
    assert!(read_only_spec["paths"]["/api/v1/catalog/providers"]["post"].is_null());
    assert!(read_only_spec["paths"]["/api/v1/catalog/scripts/validate"]["post"].is_object());
    assert!(read_only_spec["components"].is_null());
    assert!(read_only_spec["paths"]["/api/v1/stats/billing"]["post"].is_object());
    assert!(writable_spec["paths"]["/api/v1/catalog/providers"]["post"].is_object());
    assert!(writable_spec["paths"]["/api/v1/mcp/servers"]["post"].is_object());
    assert!(writable_spec["paths"]["/api/v1/mcp/servers"]["delete"].is_object());

    // Granular scope & destructive enforcement:
    let mcp_only_no_delete = McpAccessPolicy {
        read_only: false,
        allow_destructive: false,
        allow_code_mode: false,
        scopes: McpScopeSet::from_flags(false, true, false, true, false, false),
        write_scopes: McpScopeSet::from_flags(false, true, false, true, false, false),
        secret_read_scopes: McpScopeSet::NONE,
        secret_write_scopes: McpScopeSet::NONE,
    };
    let mcp_spec = openapi_spec_for_policy(mcp_only_no_delete);
    assert!(mcp_spec["paths"]["/api/v1/mcp/servers"]["get"].is_object());
    assert!(mcp_spec["paths"]["/api/v1/mcp/servers"]["post"].is_object());
    assert!(mcp_spec["paths"]["/api/v1/mcp/servers"]["delete"].is_null());
    assert!(mcp_spec["paths"]["/api/v1/stats/overview/mcp"]["get"].is_object());
    assert!(mcp_spec["paths"]["/api/v1/catalog/providers"].is_null());
    assert!(mcp_spec["paths"]["/api/v1/billing/report"].is_null());
}

#[test]
fn resolved_spec_has_no_remaining_refs_and_covers_expected_paths() {
    let spec = resolved_openapi_spec();
    assert!(!contains_ref(spec), "resolved spec must not contain $ref");
    let paths = spec.get("paths").and_then(Value::as_object);
    assert!(paths.is_some());
    if let Some(paths) = paths {
        assert!(paths.contains_key("/healthz"));
        assert!(paths.contains_key("/api/v1/catalog/providers"));
        assert!(paths.contains_key("/api/v1/catalog/routes/batch"));
        assert!(paths.contains_key("/api/v1/stats/overview"));
        assert!(paths.contains_key("/api/v1/stats/monitoring/runtime"));
        assert!(paths.contains_key("/api/v1/billing/report"));
        assert!(paths.contains_key("/api/v1/mcp/servers"));
        assert!(paths.contains_key("/api/v1/mcp/endpoints"));
        assert!(paths.contains_key("/api/v1/stats/overview/mcp"));
        assert!(paths.contains_key("/api/v1/stats/monitoring/mcp/usage"));
        assert!(!paths.contains_key("/api/v1/mcp/info"));
    }
}

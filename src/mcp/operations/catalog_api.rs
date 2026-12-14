//! Direct invocation of the catalog routes already described by MCP `OpenAPI`.

use serde_json::{Map, Value, json};

use crate::mcp::dispatcher::McpApiRequest;
use crate::mcp::operations::{OperationDescriptor, lookup};
use crate::mcp::spec::resolved_openapi_spec;

/// A concrete catalog route from the resolved spec and MCP policy registry.
pub(in crate::mcp) struct CatalogOperation<'a> {
    /// Operation ID advertised to clients.
    pub id: &'a str,
    /// Concrete request path.
    pub path: &'a str,
    /// Method and access policy metadata.
    pub descriptor: OperationDescriptor,
    /// Resolved schema for the operation.
    pub spec: &'a Value,
}

/// Iterates catalog routes registered in both the spec and the dispatcher policy.
pub(in crate::mcp) fn catalog_operations() -> impl Iterator<Item = CatalogOperation<'static>> {
    resolved_openapi_spec()["paths"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| {
            !path.contains('{')
                && (path.starts_with("/api/v1/catalog/")
                    || path.starts_with("/api/v1/mcp/")
                    || *path == "/api/v1/health/settings"
                    || *path == "/api/v1/health/mcp/settings")
        })
        .flat_map(|(path, methods)| {
            methods
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(move |(method, spec)| {
                    Some(CatalogOperation {
                        id: spec["operationId"].as_str()?,
                        path,
                        descriptor: lookup(method, path)?,
                        spec,
                    })
                })
        })
}

impl CatalogOperation<'_> {
    /// Validates call arguments and constructs the internal request.
    pub(super) fn request(&self, args: &Map<String, Value>) -> anyhow::Result<McpApiRequest> {
        anyhow::ensure!(
            args.keys()
                .all(|key| matches!(key.as_str(), "query" | "body")),
            "expected only query and body"
        );
        let query = match args.get("query") {
            None => None,
            Some(Value::Object(query)) => Some(query.clone()),
            Some(_) => anyhow::bail!("query must be an object"),
        };
        let body = match args.get("body") {
            None if self.spec.get("requestBody").is_none() => None,
            Some(body @ Value::Object(_)) if self.spec.get("requestBody").is_some() => {
                Some(body.clone())
            }
            _ => anyhow::bail!(
                "body must be an object for routes with a request body and omitted otherwise"
            ),
        };
        Ok(McpApiRequest {
            method: self.descriptor.method.to_string(),
            path: self.path.to_string(),
            query,
            body,
        })
    }

    /// Formats search metadata and, on request, the argument schema.
    pub(super) fn discovery(&self, detail: bool) -> Value {
        let mut result = json!({
            "op":self.id, "summary":self.spec["summary"], "method":self.descriptor.method, "path":self.path,
            "arguments": if self.spec.get("requestBody").is_some() { "body: object" } else if self.spec.get("parameters").is_some() { "query?: object" } else { "none" },
        });
        if detail {
            if let Some(parameters) = self.spec.get("parameters") {
                result["queryParameters"] = parameters.clone();
            }
            if let Some(schema) = self
                .spec
                .pointer("/requestBody/content/application~1json/schema")
            {
                result["bodySchema"] = schema.clone();
            }
        }
        result
    }
}

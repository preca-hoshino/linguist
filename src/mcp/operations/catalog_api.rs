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
    ///
    /// Accepts both the explicit `{query?, body?}` wrapper and flat query/body fields so a
    /// caller does not need to guess which catalog routes use which shape.
    pub(super) fn request(&self, args: &Map<String, Value>) -> anyhow::Result<McpApiRequest> {
        let query_names = self.query_parameter_names();
        let body_names = self.body_property_names();
        let has_body = self.spec.get("requestBody").is_some();
        let wrapped = args
            .keys()
            .all(|key| matches!(key.as_str(), "query" | "body"));
        let (query, body) = if wrapped
            && (!args.is_empty()
                || has_body
                || !query_names.is_empty()
                || self.spec.get("parameters").is_none())
        {
            let query = match args.get("query") {
                None => None,
                Some(Value::Object(query)) => Some(query.clone()),
                Some(_) => anyhow::bail!("args.query must be an object"),
            };
            let body = match args.get("body") {
                None if !has_body => None,
                Some(body @ Value::Object(_)) if has_body => Some(body.clone()),
                _ if has_body => anyhow::bail!(
                    "{} expects a JSON object body; pass fields directly in args or under args.body. {}",
                    self.id,
                    self.argument_example()
                ),
                _ => None,
            };
            (query, body)
        } else {
            let mut query_map = Map::new();
            let mut body_map = Map::new();
            for (key, value) in args {
                if query_names.iter().any(|name| name == key) {
                    query_map.insert(key.clone(), value.clone());
                } else if has_body && body_names.iter().any(|name| name == key) {
                    body_map.insert(key.clone(), value.clone());
                } else if !has_body {
                    query_map.insert(key.clone(), value.clone());
                } else if body_names.is_empty() {
                    body_map.insert(key.clone(), value.clone());
                } else {
                    anyhow::bail!(
                        "unknown argument '{key}' for {}; accepted arguments: {}; {}",
                        self.id,
                        self.accepted_arguments(),
                        self.argument_example()
                    );
                }
            }
            if !has_body && !query_map.is_empty() {
                validate_query_names(self.id, &query_names, &query_map, &self.argument_example())?;
            }
            if has_body && body_names.is_empty() && body_map.is_empty() {
                anyhow::bail!("{} expects a JSON object body", self.id);
            }
            let query = (!query_map.is_empty()).then_some(query_map);
            let body = (has_body && !body_map.is_empty()).then_some(Value::Object(body_map));
            (query, body)
        };
        Ok(McpApiRequest {
            method: self.descriptor.method.to_string(),
            path: self.path.to_string(),
            query,
            body,
        })
    }

    /// Returns query parameter names declared by the `OpenAPI` operation.
    fn query_parameter_names(&self) -> Vec<String> {
        self.spec
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|parameter| parameter.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    }

    /// Returns top-level request body property names when a schema exists.
    fn body_property_names(&self) -> Vec<String> {
        self.spec
            .pointer("/requestBody/content/application~1json/schema/properties")
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |properties| properties.keys().cloned().collect())
    }

    /// Builds a concise list of accepted argument names for diagnostics.
    fn accepted_arguments(&self) -> String {
        let mut names = Vec::new();
        if self.spec.get("parameters").is_some() {
            names.push(format!(
                "query:{{{}}}",
                self.query_parameter_names().join(", ")
            ));
        }
        if self.spec.get("requestBody").is_some() {
            let body_names = self.body_property_names();
            if body_names.is_empty() {
                names.push("body:object".to_string());
            } else {
                names.push(format!("body:{{{}}}", body_names.join(", ")));
            }
        }
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(" or ")
        }
    }

    /// Builds a compact valid invocation example for error hints.
    pub(super) fn argument_example(&self) -> String {
        if self.spec.get("requestBody").is_some() {
            format!(
                "Example: {{\"op\":\"{}\",\"args\":{{\"body\":{{}}}}}}",
                self.id
            )
        } else {
            let query = self.query_parameter_names();
            if query.is_empty() {
                format!("Example: {{\"op\":\"{}\"}}", self.id)
            } else {
                let first = query.first().map_or("id", String::as_str);
                format!(
                    "Example: {{\"op\":\"{}\",\"args\":{{\"{first}\":\"...\"}}}}",
                    self.id
                )
            }
        }
    }

    /// Returns a compact description of parameter names and types for diagnostics.
    pub(super) fn arguments_signature(&self) -> Value {
        let mut query = Map::new();
        if let Some(parameters) = self.spec.get("parameters").and_then(Value::as_array) {
            for parameter in parameters {
                if let Some(name) = parameter.get("name").and_then(Value::as_str) {
                    let required = parameter
                        .get("required")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let schema_type = parameter
                        .pointer("/schema/type")
                        .and_then(Value::as_str)
                        .unwrap_or("string");
                    query.insert(
                        name.to_string(),
                        json!(format!(
                            "{schema_type}{}",
                            if required { " (required)" } else { "?" }
                        )),
                    );
                }
            }
        }
        let mut body = Map::new();
        if let Some(properties) = self
            .spec
            .pointer("/requestBody/content/application~1json/schema/properties")
            .and_then(Value::as_object)
        {
            for (name, schema) in properties {
                let schema_type = schema.get("type").and_then(Value::as_str).unwrap_or("any");
                body.insert(name.clone(), json!(schema_type));
            }
        }
        json!({
            "query": if query.is_empty() { Value::Null } else { Value::Object(query) },
            "body": if body.is_empty() { Value::Null } else { Value::Object(body) },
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
            result["signature"] = self.arguments_signature();
            result["example"] = json!(self.argument_example());
        }
        result
    }
}

/// Rejects unknown query parameter names when the `OpenAPI` operation declares parameters.
fn validate_query_names(
    id: &str,
    declared: &[String],
    query: &Map<String, Value>,
    example: &str,
) -> anyhow::Result<()> {
    if declared.is_empty() {
        return Ok(());
    }
    for key in query.keys() {
        if !declared.contains(key) {
            anyhow::bail!(
                "unknown argument '{key}' for {id}; accepted query arguments: {}; {example}",
                declared.join(", ")
            );
        }
    }
    Ok(())
}

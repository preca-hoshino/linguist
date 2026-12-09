//! System API specification paths.

use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    paths.insert(
        "/healthz".to_string(),
        json!({
            "get": {
                "tags": ["system"],
                "operationId": "getHealthz",
                "summary": "Check service, PostgreSQL, and Redis readiness",
                "responses": {
                    "200": { "description": "Service is healthy or degraded (fail-open)" },
                    "503": { "description": "Database or required Redis is unavailable" }
                }
            }
        }),
    );
}

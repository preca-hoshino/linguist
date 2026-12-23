//! Catalog API specification paths.

use super::{param_query, param_query_required};
use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    // 2. Catalog global endpoints
    paths.insert(
        "/api/v1/catalog/status".to_string(),
        json!({
            "get": {
                "tags": ["catalog"],
                "operationId": "getCatalogStatus",
                "summary": "Get committed PostgreSQL revision and loaded ArcSwap revision",
                "responses": { "200": { "description": "Catalog sync status" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/catalog/icons".to_string(),
        json!({
            "get": {
                "tags": ["catalog"],
                "operationId": "listCatalogIcons",
                "summary": "List bundled and custom icon packs and slugs",
                "responses": { "200": { "description": "Available icon packs" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/catalog/scripts/validate".to_string(),
        json!({
            "post": {
                "tags": ["catalog"],
                "operationId": "validateCatalogScripts",
                "summary": "Compile and validate a v2 TS/JS script chain without saving",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/ValidateScriptsInput" },
                            "example": {
                                "scope": "project",
                                "scripts": [
                                    {
                                        "id": "scr_00000001",
                                        "slug": "default",
                                        "name": "Default",
                                        "enabled": true,
                                        "code": "export const tags = [\"demo\"];\nexport async function onIngress() { return { kind: \"continue\" }; }"
                                    }
                                ]
                            }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Compilation succeeded with extracted tags, meta, and hooks" },
                    "400": { "description": "Script compilation failed" }
                }
            }
        }),
    );

    // 3. Expanded catalog resource endpoints (5 concrete tables)
    let resources: [(&str, &str, &str, &str, bool, bool); 5] = [
        (
            "providers",
            "Providers",
            "ProviderWriteInput",
            "Upstream AI providers (OpenAI, DeepSeek, etc.)",
            false,
            false,
        ),
        (
            "provider-models",
            "ProviderModels",
            "ProviderModelWriteInput",
            "Upstream models belonging to a provider",
            true,
            false,
        ),
        (
            "projects",
            "Projects",
            "ProjectWriteInput",
            "Consumer projects with Bearer API keys",
            false,
            false,
        ),
        (
            "project-models",
            "ProjectModels",
            "ProjectModelWriteInput",
            "Client-facing call models belonging to a project",
            false,
            true,
        ),
        (
            "routes",
            "Routes",
            "RouteWriteInput",
            "Routing rules selecting upstream targets and fallbacks",
            false,
            false,
        ),
    ];

    for (slug, pascal, schema_name, desc, has_provider_scope, has_project_scope) in resources {
        let mut list_params = vec![
            param_query("q", "Search substring (max 200 chars)", "string"),
            param_query("page", "1-based page index (1..100000)", "integer"),
            param_query("pageSize", "Rows per page (1..100, default 25)", "integer"),
            param_query("enabled", "Filter by enabled boolean", "boolean"),
        ];
        if has_provider_scope {
            list_params.push(param_query(
                "providerId",
                "Filter by parent provider ID (prv_...)",
                "string",
            ));
            list_params.push(param_query(
                "modelType",
                "Filter by model type (chat, rerank, embedding, decision, image)",
                "string",
            ));
        }
        if has_project_scope {
            list_params.push(param_query(
                "projectId",
                "Filter by parent project ID (prj_...)",
                "string",
            ));
            list_params.push(param_query(
                "modelType",
                "Filter by model type (chat, rerank, embedding, decision, image)",
                "string",
            ));
        }
        if slug == "routes" {
            list_params.push(param_query(
                "modelType",
                "Filter by route scope (chat, rerank, embedding, decision, image, global)",
                "string",
            ));
        }

        paths.insert(
            format!("/api/v1/catalog/{slug}"),
            json!({
                "get": {
                    "tags": ["catalog"],
                    "operationId": format!("list{pascal}"),
                    "summary": format!("List {desc}"),
                    "parameters": list_params,
                    "responses": { "200": { "description": "Paginated catalog items" } }
                },
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("create{pascal}"),
                    "summary": format!("Create a new {slug} entry"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": format!("#/components/schemas/{schema_name}") }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Created entry revision and allocated short-hash ID" },
                        "400": { "description": "Validation or script compile error" }
                    }
                },
                "put": {
                    "tags": ["catalog"],
                    "operationId": format!("update{pascal}"),
                    "summary": format!("Update an existing {slug} entry (requires id)"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": format!("#/components/schemas/{schema_name}") }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Updated catalog revision" },
                        "409": { "description": "Optimistic concurrency revision_conflict" }
                    }
                },
                "delete": {
                    "tags": ["catalog"],
                    "operationId": format!("delete{pascal}"),
                    "summary": format!("Soft-delete a {slug} entry by id"),
                    "parameters": [
                        param_query_required("id", "Immutable short-hash ID", "string"),
                        param_query("expectedRevision", "Optional optimistic concurrency revision", "integer"),
                    ],
                    "responses": {
                        "200": { "description": "Deleted entry revision" },
                        "409": { "description": "has_children or revision_conflict" }
                    }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/detail"),
            json!({
                "get": {
                    "tags": ["catalog"],
                    "operationId": format!("get{pascal}Detail"),
                    "summary": format!("Get full editable detail for one {slug} entry"),
                    "parameters": [
                        param_query_required("id", "Immutable short-hash ID", "string"),
                    ],
                    "responses": {
                        "200": { "description": "Full item detail including scripts[]" },
                        "404": { "description": "Item not found" }
                    }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/reorder"),
            json!({
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("reorder{pascal}"),
                    "summary": format!("Reorder {slug} entries"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/ReorderInput" }
                            }
                        }
                    },
                    "responses": { "200": { "description": "Updated catalog revision" } }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/catalog/{slug}/batch"),
            json!({
                "post": {
                    "tags": ["catalog"],
                    "operationId": format!("batch{pascal}"),
                    "summary": format!("Batch enable, disable, or delete {slug} entries"),
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/BatchInput" }
                            }
                        }
                    },
                    "responses": { "200": { "description": "Batch result with affectedCount" } }
                }
            }),
        );
    }
}

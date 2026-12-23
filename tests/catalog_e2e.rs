//! PostgreSQL catalog & v0.2.0 administration API integration tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use arc_swap::ArcSwap;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use sqlx::PgPool;
use tower::ServiceExt;

use linguist::auth::oidc::OidcClient;
use linguist::catalog::postgres::PgCatalogProvider;
use linguist::catalog::postgres::write::{
    ProjectModelWriteInput, ProjectWriteInput, ProviderModelWriteInput, ProviderWriteInput,
    RouteWriteInput,
};
use linguist::catalog::read::Resource;
use linguist::catalog::secrets::CatalogSecrets;
use linguist::catalog::{RuntimeCatalog, sync};
use linguist::config::{AppConfig, MetricsConfig, ScriptEngineConfig, ValidatedOidcConfig};
use linguist::metrics_cache::MetricsCache;
use linguist::models::{
    CallModelConfig, CompiledScriptChain, ModelConfig, ProjectConfig, ProviderConfig,
    RouteRuleConfig, ScriptItem,
};
use linguist::script_engine::ScriptEngine;
use linguist::script_engine::compiler::ScriptScope;
use linguist::state::AppState;
use linguist::web;

fn test_secrets() -> CatalogSecrets {
    CatalogSecrets::from_hex("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        .unwrap()
}

fn dummy_oidc() -> OidcClient {
    OidcClient::new(ValidatedOidcConfig {
        issuer: "https://idp.example.test/oidc".into(),
        client_id: "linguist-test".into(),
        client_secret: "secret".into(),
        redirect_uri: "https://linguist.example.test/auth/callback".into(),
        admin_sub: "admin-sub".into(),
        secure_cookies: false,
    })
    .unwrap()
}

fn compile_single(
    engine: &ScriptEngine,
    id: &str,
    code: &str,
    scope: ScriptScope,
) -> (Vec<ScriptItem>, linguist::models::CompiledScriptChain) {
    let items = vec![ScriptItem {
        id: id.to_string(),
        slug: id.to_string(),
        name: id.to_string(),
        enabled: true,
        code: code.to_string(),
        ..ScriptItem::default()
    }];
    let compiled = engine.compile_chain(&items, scope).unwrap();
    (items, compiled)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn catalog_endpoints_require_auth_and_db() {
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let (m_scripts, m_compiled) = compile_single(
        &engine,
        "m",
        "export const meta = { url: 'https://api.openai.com/v1/chat/completions' };",
        ScriptScope::Model,
    );
    let (r_scripts, r_compiled) = compile_single(
        &engine,
        "r",
        "export async function onRoute(ctx) { return undefined; }",
        ScriptScope::Route,
    );
    let catalog = RuntimeCatalog::new(
        vec![ProviderConfig {
            id: "prv_00000001".to_string(),
            slug: "openai".to_string(),
            name: "OpenAI".to_string(),
            icon: "openai".to_string(),
            enabled: true,
            api_key: "sk-test".to_string(),
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            models: vec![ModelConfig {
                id: "mdl_00000001".to_string(),
                provider_id: "prv_00000001".to_string(),
                slug: "gpt-4o".to_string(),
                name: "GPT-4o".to_string(),
                icon: "openai".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: m_scripts,
                compiled: m_compiled,
            }],
        }],
        vec![ProjectConfig {
            id: "prj_00000001".to_string(),
            slug: "app".to_string(),
            name: "App".to_string(),
            icon: "openai".to_string(),
            allowed_model_types: Vec::new(),
            enabled: true,
            api_key: "proj-key".to_string(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            call_models: vec![CallModelConfig {
                id: "cml_00000001".to_string(),
                project_id: "prj_00000001".to_string(),
                slug: "smart".to_string(),
                name: "Smart".to_string(),
                icon: "openai".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: vec![],
                compiled: CompiledScriptChain::default(),
            }],
        }],
        vec![RouteRuleConfig {
            id: "rte_00000001".to_string(),
            slug: "r1".to_string(),
            name: "R1".to_string(),
            icon: "route".to_string(),
            model_type: None,
            route_config: None,
            enabled: true,
            position: 1,
            scripts: r_scripts,
            compiled: r_compiled,
        }],
    );

    let state = AppState::new(
        AppConfig::default(),
        Arc::new(ArcSwap::from_pointee(catalog)),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        None,
        None,
    )
    .unwrap()
    .with_oidc(dummy_oidc());

    let app: Router = web::build_router(state);
    for (method, path) in [
        (Method::GET, "/api/v1/catalog/providers"),
        (Method::POST, "/api/v1/catalog/scripts/validate"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn pg_catalog_crud_reorder_and_runtime_reload(pool: PgPool) {
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let provider = PgCatalogProvider::new(pool.clone(), test_secrets(), engine.clone());

    let (rev1, p1_id) = provider
        .create_provider(ProviderWriteInput {
            id: None,
            slug: "p1".into(),
            name: "Provider One".into(),
            icon: String::new(),
            enabled: true,
            api_key: Some("sk-p1".into()),
            clear_api_key: false,
            health_check_enabled: None,
            health_check_model_id: None,
            scripts: vec![],
            expected_revision: None,
        })
        .await
        .unwrap();
    assert!(rev1 >= 1);
    assert!(p1_id.starts_with("prv_"));

    let (rev2, m1_id) = provider
        .create_provider_model(ProviderModelWriteInput {
            id: None,
            provider_id: p1_id.clone(),
            slug: "m1".into(),
            name: "Model One".into(),
            icon: String::new(),
            model_type: linguist::models::ModelType::Chat,
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "url".into(),
                name: "URL".into(),
                enabled: true,
                code: "export const meta = { url: 'https://example.test/v1' };".into(),
                ..ScriptItem::default()
            }],
            expected_revision: Some(rev1),
        })
        .await
        .unwrap();
    assert!(m1_id.starts_with("mdl_"));

    // Stale expected_revision must fail with revision_conflict.
    let conflict = provider
        .create_project(ProjectWriteInput {
            id: None,
            slug: "proj".into(),
            name: "Proj".into(),
            icon: String::new(),
            allowed_model_types: Vec::new(),
            enabled: true,
            api_key: "plain-key".into(),
            scripts: vec![],
            expected_revision: Some(rev1),
        })
        .await
        .unwrap_err();
    assert!(conflict.to_string().contains("revision_conflict"));

    let (rev3, proj_id) = provider
        .create_project(ProjectWriteInput {
            id: None,
            slug: "proj".into(),
            name: "Proj".into(),
            icon: String::new(),
            allowed_model_types: Vec::new(),
            enabled: true,
            api_key: "plain-key".into(),
            scripts: vec![],
            expected_revision: Some(rev2),
        })
        .await
        .unwrap();
    assert!(proj_id.starts_with("prj_"));

    let (rev4, _cm1_id) = provider
        .create_project_model(ProjectModelWriteInput {
            id: None,
            project_id: proj_id.clone(),
            slug: "cm1".into(),
            name: "CM1".into(),
            icon: String::new(),
            model_type: linguist::models::ModelType::Chat,
            enabled: true,
            scripts: vec![],
            expected_revision: Some(rev3),
        })
        .await
        .unwrap();

    let (_rev5, r1_id) = provider
        .create_route(RouteWriteInput {
            id: None,
            slug: "r1".into(),
            name: "Route 1".into(),
            icon: String::new(),
            model_type: None,
            route_config: None,
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "route".into(),
                name: "Route".into(),
                enabled: true,
                code: "export async function onRoute(ctx) { const candidate = ctx.candidates.find(c => c.provider.slug === 'p1' && c.model.slug === 'm1'); if (!candidate) return { kind: 'reject', statusCode: 404, message: 'Missing test route target' }; return { kind: 'selectRoute', target: { providerId: candidate.provider.id, modelId: candidate.model.id } }; }".into(),
                ..ScriptItem::default()
            }],
            expected_revision: Some(rev4),
        })
        .await
        .unwrap();

    let (_rev6, r2_id) = provider
        .create_route(RouteWriteInput {
            id: None,
            slug: "r2".into(),
            name: "Route 2".into(),
            icon: String::new(),
            model_type: None,
            route_config: None,
            enabled: true,
            scripts: vec![],
            expected_revision: None,
        })
        .await
        .unwrap();

    provider
        .reorder_resource(
            Resource::Routes,
            None,
            &[r2_id.clone(), r1_id.clone()],
            None,
        )
        .await
        .unwrap();

    let swap = sync::start(provider.clone(), None).await.unwrap();
    let loaded = swap.load();
    assert_eq!(loaded.routes.len(), 2);
    assert_eq!(loaded.routes[0].id, r2_id);
    assert_eq!(loaded.routes[1].id, r1_id);
    assert_eq!(loaded.projects[0].api_key, "plain-key");

    // Soft-deleting provider with active children must fail.
    let err = provider
        .delete_resource(Resource::Providers, &p1_id, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("has_children"));

    provider
        .delete_resource(Resource::ProviderModels, &m1_id, None)
        .await
        .unwrap();
    provider
        .delete_resource(Resource::Providers, &p1_id, None)
        .await
        .unwrap();

    let reloaded = sync::reload_now(&provider, &swap).await.unwrap();
    assert!(reloaded > 0);
    assert!(swap.load().providers.is_empty());
    assert!(
        swap.load()
            .directory
            .providers
            .get(&p1_id)
            .is_some_and(|e| e.is_deleted)
    );
}

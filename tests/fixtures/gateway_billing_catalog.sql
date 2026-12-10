-- Foreign-key targets for the disposable gateway billing test's runtime catalog.
INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES
    ('prv_11111111', 'primary-prov', 0, 'Primary', 'openai'),
    ('prv_22222222', 'fallback-prov', 1, 'Fallback', 'qwen-color');

INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES
    ('mdl_11111111', 'prv_11111111', 'm-primary', 0, 'Primary Model', 'openai'),
    ('mdl_22222222', 'prv_22222222', 'm-fallback', 0, 'Fallback Model', 'qwen-color');

INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES
    ('prj_11111111', 'coding', 0, 'VS Code Coding', 'githubcopilot', 'lin-proj-coding-secret');

INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES
    ('cml_11111111', 'prj_11111111', 'smart-coder', 0, 'Smart Coder', 'cursor');

INSERT INTO catalog_route_rules (id, slug, position, name, icon) VALUES
    ('rte_11111111', 'coding-smart', 0, 'Coding Smart', 'route');

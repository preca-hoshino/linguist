-- Seed only an empty database created by the loopback gateway benchmark.
BEGIN;
DO $$
BEGIN
    IF current_database() !~ '^linguist_gateway_bench_[0-9]+$'
       OR EXISTS (SELECT 1 FROM catalog_providers)
       OR EXISTS (SELECT 1 FROM catalog_projects)
       OR EXISTS (SELECT 1 FROM catalog_scripts)
       OR EXISTS (SELECT 1 FROM request_logs) THEN
        RAISE EXCEPTION 'gateway benchmark requires a fresh disposable database';
    END IF;
END;
$$;

INSERT INTO catalog_providers (id, slug, position, name, icon)
VALUES ('prv_00000001', 'bench', 0, 'Benchmark Provider', '');
INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon)
VALUES ('mdl_00000001', 'prv_00000001', 'bench-upstream', 0, 'Benchmark Upstream', '');
INSERT INTO catalog_projects (id, slug, position, name, icon, api_key)
VALUES ('prj_00000001', 'bench', 0, 'Benchmark Project', '', 'synthetic-gateway-bench-key');
INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon)
VALUES ('cml_00000001', 'prj_00000001', 'bench-chat', 0, 'Benchmark Chat', '');
INSERT INTO catalog_route_rules (id, slug, position, name, icon)
VALUES ('rte_00000001', 'bench-route', 0, 'Benchmark Route', '');

INSERT INTO catalog_scripts (id, owner_type, provider_model_id, slug, position, name, code)
VALUES (
    'scr_00000001', 'provider_model', 'mdl_00000001', 'slow-billing', 0, 'Slow benchmark billing',
    $js$export const meta = { url: "$js$ || :'mock_base' || $js$/v1/chat/completions", currencies: ["USD"] };
    export async function onBilling(b) {
        const price = await linguist.http.fetchJson("$js$ || :'mock_base' || $js$/price");
        linguist.tierBilling(b, { currency: "USD", tiers: [{
            minInputTokens: 0, inputPrice: price.inputPrice, outputPrice: price.outputPrice,
            cacheWriteMode: "input"
        }] });
    }$js$
);
INSERT INTO catalog_scripts (id, owner_type, project_id, slug, position, name, code)
VALUES (
    'scr_00000002', 'project', 'prj_00000001', 'ingress', 0, 'Benchmark ingress',
    $js$export async function onIngress() {
        return { kind: "continue", statePatch: { profile: "slow-billing" } };
    }$js$
);
INSERT INTO catalog_scripts (id, owner_type, route_rule_id, slug, position, name, code)
VALUES (
    'scr_00000003', 'route', 'rte_00000001', 'route', 0, 'Benchmark route',
    $js$export async function onRoute() {
        return { kind: "selectRoute", target: { providerId: "prv_00000001", modelId: "mdl_00000001" } };
    }$js$
);
COMMIT;

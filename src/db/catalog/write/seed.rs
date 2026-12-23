//! Demonstration catalog seeding.

use anyhow::Result;

use super::PgCatalogProvider;
use super::types::{
    ProjectModelWriteInput, ProjectWriteInput, ProviderModelWriteInput, ProviderWriteInput,
    RouteWriteInput,
};
use crate::models::ScriptItem;

impl PgCatalogProvider {
    /// Seeds a showcase v0.3.0 catalog when the database has `revision == 0`.
    ///
    /// # Errors
    /// Returns an error if catalog insertion fails.
    #[allow(clippy::too_many_lines)]
    pub async fn seed_demo_catalog_if_empty(&self) -> Result<bool> {
        if self.revision().await? > 0 {
            return Ok(false);
        }

        let (_, deepseek_id) = self
            .create_provider(ProviderWriteInput {
                id: None,
                slug: "deepseek".to_string(),
                name: "深度求索".to_string(),
                icon: "deepseek-color".to_string(),
                enabled: true,
                api_key: Some("sk-demo-deepseek-key".to_string()),
                clear_api_key: false,
                health_check_enabled: None,
                health_check_model_id: None,
                scripts: vec![ScriptItem {
                    id: String::new(),
                    slug: "deepseek-peak".to_string(),
                    name: "峰谷动态计费".to_string(),
                    enabled: true,
                    code: r#"export const meta = { baseUrl: "https://api.deepseek.com", currency: "CNY" };
export async function onBilling(b: BillingContext): Promise<void> {
  const p = b.model.meta.pricing as { input: string; cacheHit: string; output: string } | undefined;
  if (!p || !b.rawUsage) return;
  const started = new Date(b.requestStartedAtUtc);
  const utcMins = started.getUTCHours() * 60 + started.getUTCMinutes();
  const isOffPeak = utcMins >= 16 * 60 + 30 || utcMins < 30;
  const rate = isOffPeak ? "0.5" : "1";
  const hit = b.tokens.cacheRead;
  const miss = Math.max(0, b.tokens.input - hit);
  b.draft.setCurrency("CNY");
  b.draft.addInput("未命中缓存输入", linguist.decMul(linguist.costPerMillion(miss, p.input), rate), `${miss} tok`);
  b.draft.addCacheRead("缓存命中输入", linguist.decMul(linguist.costPerMillion(hit, p.cacheHit), rate), `${hit} tok`);
  b.draft.addOutput("模型输出", linguist.decMul(linguist.costPerMillion(b.tokens.output, p.output), rate), `${b.tokens.output} tok`);
  b.draft.setMeta("billingPeriod", isOffPeak ? "错峰 5 折" : "标准时段");
}"#
                    .to_string(),
                    ..ScriptItem::default()
                }],
                expected_revision: None,
            })
            .await?;

        self.create_provider_model(ProviderModelWriteInput {
            id: None,
            provider_id: deepseek_id,
            slug: "deepseek-v4-pro".to_string(),
            name: "DeepSeek V4 Pro".to_string(),
            icon: "deepseek-color".to_string(),
            model_type: crate::models::ModelType::Chat,
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "decl".to_string(),
                name: "能力与单价声明".to_string(),
                enabled: true,
                code: r#"export const tags = ["thinking", "tools", "streaming"];
export const meta = {
  maxInputTokens: 1000000,
  maxOutputTokens: 384000,
  pricing: { input: "2.0", cacheHit: "0.5", output: "8.0" }
};"#
                .to_string(),
                ..ScriptItem::default()
            }],
            expected_revision: None,
        })
        .await?;

        let (_, coding_id) = self
            .create_project(ProjectWriteInput {
                id: None,
                slug: "coding".to_string(),
                name: "VS Code Coding".to_string(),
                icon: "githubcopilot".to_string(),
                allowed_model_types: Vec::new(),
                enabled: true,
                api_key: "lin-proj-coding-demo".to_string(),
                scripts: vec![ScriptItem {
                    id: String::new(),
                    slug: "budget".to_string(),
                    name: "字符预算拦截".to_string(),
                    enabled: true,
                    code: r#"export const meta = { maxCharsLimit: 400000 };
export async function onIngress(ctx: IngressContext) {
  const limit = Number(ctx.request.project.meta.maxCharsLimit ?? 400000);
  if (ctx.request.body.messages?.length && ctx.request.body.messages.length > limit) {
    return { kind: "reject", statusCode: 400, message: `Exceeded project char budget: ${limit}` };
  }
}"#
                    .to_string(),
                    ..ScriptItem::default()
                }],
                expected_revision: None,
            })
            .await?;

        self.create_project_model(ProjectModelWriteInput {
            id: None,
            project_id: coding_id,
            slug: "smart-coder".to_string(),
            name: "Smart Coder".to_string(),
            icon: "cursor".to_string(),
            model_type: crate::models::ModelType::Chat,
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "defaults".to_string(),
                name: "默认参数预设".to_string(),
                enabled: true,
                code: r#"export const meta = { defaultEffort: "high" };
export async function onIngress(ctx: IngressContext) {
  if (ctx.request.body.reasoning_effort == null) {
    return { kind: "continue", request: { body: { reasoning_effort: ctx.request.callModel.meta.defaultEffort } } };
  }
}"#
                .to_string(),
                ..ScriptItem::default()
            }],
            expected_revision: None,
        })
        .await?;

        self.create_route(RouteWriteInput {
            id: None,
            slug: "coding-smart-coder".to_string(),
            name: "编码助手智能极速路由".to_string(),
            icon: "openrouter".to_string(),
            model_type: Some(crate::models::ModelType::Chat),
            route_config: None,
            enabled: true,
            scripts: vec![ScriptItem {
                id: String::new(),
                slug: "select".to_string(),
                name: "按标签与测速选路".to_string(),
                enabled: true,
                code: r#"export async function onRoute(ctx: RouteContext) {
  if (ctx.request.project.slug !== "coding" || ctx.request.callModel.slug !== "smart-coder") return;
  const pool = ctx.candidates.filter((c) => {
    if (ctx.request.body.messages && ctx.request.body.messages.some((m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === "image_url")) && !c.model.tags.includes("vision")) return false;
    if (Array.isArray(ctx.request.body.tools) && ctx.request.body.tools.length > 0 && !c.model.tags.includes("tools")) return false;
    return true;
  });
  if (pool.length === 0) return { kind: "reject", statusCode: 400, message: "No eligible upstream model" };
  pool.sort((a, b) => (b.metrics.avgDecodeTps ?? 80) - (a.metrics.avgDecodeTps ?? 80));
  return {
    kind: "selectRoute",
    target: { providerId: pool[0].provider.id, modelId: pool[0].model.id, maxAttempts: 2 },
    fallbacks: pool.slice(1, 3).map((c) => ({ providerId: c.provider.id, modelId: c.model.id })),
    statePatch: { rewriteResponseModel: true },
  };
}"#
                .to_string(),
                ..ScriptItem::default()
            }],
            expected_revision: None,
        })
        .await?;

        Ok(true)
    }
}

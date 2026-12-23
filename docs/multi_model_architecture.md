# Linguist 网关多模型扩展与路由升级架构设计（V2）

> **核心原则**：**纯 OpenAI 兼容格式 + 1 个模型类型 = 1 个唯一网关 URL 路径**。全系统统一使用 5 大一等公民模型类型（`chat` / `rerank` / `embedding` / `decision` / `image`），其中明确标注图片能力为 **「图片生成（Image）」**，不包含 TTS / 音频合成，彻底消除多端点与异构协议复杂性，保持存量 Chat 业务 100% 向后兼容。

---

## 1. 五大模型类型与唯一 URL 路径矩阵（全链路 OpenAI 标准格式）

| `model_type` | 控制台类型名称 | 唯一网关端点（Project-Scoped） | 标准上游后缀 | 入站格式 | 响应形态 | 流式 | 关键遥测/计费指标 |
|---|---|---|---|---|---|---|---|
| `chat`（默认） | 对话 Chat | `POST /model/{p}/v1/chat/completions` | `/chat/completions` | JSON (`model`, `messages`) | JSON / SSE | 是（SSE） | `input/output/cache/reasoning_tokens`、`ttft_ms`、`decode_tps` |
| `rerank` | 重排 Rerank | `POST /model/{p}/v1/rerank` | `/rerank` | JSON (`model`, `query`, `documents`) | JSON (`results[]`) | 否 | `input_tokens`、`total_duration_ms`、`extra.results` |
| `embedding` | 向量 Embedding | `POST /model/{p}/v1/embeddings` | `/embeddings` | JSON (`model`, `input`) | JSON (`data[].embedding`) | 否 | `input_tokens`、`total_duration_ms`、`extra.embeddings` |
| `decision` | 决策 Decision | `POST /model/{p}/v1/decisions` | `/decisions` | JSON (`model`, `input`, `labels?`, `criteria?`) | JSON (`data[]`) | 否 | `input_tokens`、`total_duration_ms`、`extra.decisions` |
| `image` | 图片生成 Image | `POST /model/{p}/v1/images/generations` | `/images/generations` | JSON (`model`, `prompt`, `n?`, `size?`) | JSON (`data[].url \| b64_json`) | 否 | `total_duration_ms`、`extra.images`、`input/output_tokens` |
| *(公共发现)* | — | `GET /model/{p}/v1/models` | — | Query 可选 `?model_type=` | JSON (`data[]` 附 `model_type` & `endpoint`) | 否 | — |

---

## 2. 数据库与目录一等公民演进

迁移文件：[202612250001_multi_model_v1.sql](file:///d:/Code%20Library/Linguist-New/migrations/202612250001_multi_model_v1.sql)

- `catalog_provider_models`：新增 `model_type`（默认 `chat`），所有上游统一按 OpenAI 规范拼接端点后缀并用 Bearer 鉴权。
- `catalog_project_models`：新增 `model_type`（默认 `chat`）。
- `catalog_projects`：新增 `allowed_model_types TEXT[]`（空数组 = 自动跟随已启用调用模型开放）。
- `catalog_route_rules`：新增 `model_type TEXT NULL`（`NULL` = 通用路由，非空 = 类型专属路由，Rust 侧 O(1) 零 VM 短路）与 `route_config JSONB NULL`（声明式可视化路由配置）。
- `request_logs` / `daily_model_stats`：新增 `model_type`、`route_reason`、`sum_total_duration_ms`。

---

## 3. 核心架构原则与安全边界

1. **纯 OpenAI 格式协议边界**：网关入站与出站全链路保持标准 OpenAI JSON/SSE 协议格式与 Bearer 鉴权，不再维护异构厂商协议适配层或二进制音频流通道；脚本可通过 `onIngress` / `onPrepareAttempt(patchRequest)` / `onResponse(replaceJson)` 做轻量字段补丁。
2. **密钥永不进 JS 沙箱**：供应商 `apiKey` 由 Rust 宿主在发包前统一注入 `Authorization: Bearer <apiKey>`，落库前统一脱敏。
3. **双轨路由引擎**：
   - 候选池按 `model_type` 强隔离，路由规则按 `model_type` 零 VM 预短路。
   - 支持可视化声明式规则（`route_config` JSONB，Rust 原生零 VM 执行 `priority / lowestLatency / fastestTps / lowestErrorRate / weighted`）与自定义 `onRoute` 脚本双轨共存，并支持路由模拟器（`POST /api/v1/catalog/routes/simulate`）与单节点级 `timeoutMs` / `retryStatusCodes`。
4. **无 `onResponse` 钩子时的零 DOM 直通**：`image` 等大体积 JSON 响应在无 `onResponse` 时不会进入 Boa JS 沙箱，Rust 侧通过借用探针（`JsonResponseProbe` + `IgnoredAny`）仅统计条数与提取 `usage` / `meta.tokens` 遥测，避免 MB 级 `b64_json` 全量 DOM 分配；无 `usage` 的 `image` 请求 Token 记为 `0`（由 `onBilling` 按 `extra.images` 计费），`request_payloads` 仅记录错误摘要。
5. **健康检测仅限对话模型**：数据库触发器（`clear_health_model`）、目录写入校验（`provider.rs`）、调度器（`health.rs`）、探针入口（`probe.rs`）与前端弹窗均强约束 `health_model_id` 必须是本提供商下已启用的 `chat` 模型；无可用对话模型时禁用健康检测开关。
6. **可观测性 `model_type` 全链路隔离**：迁移 [202612260001_multi_model_observability.sql](file:///d:/Code%20Library/Linguist-New/migrations/202612260001_multi_model_observability.sql) 重建 `business_request_logs` 视图并新增 `daily_model_stats.ttft_count`；总览、排行榜、监控 5 维度与请求日志接口/前端/Redis 缓存键均支持 `?model_type=` 筛选，且 TTFT 聚合与直方图严格过滤真实首字观测，避免非 Chat `0ms` 请求稀释 TTFT。`monitoring/traffic` 的 `extra_tokens` 汇总排除 `images` / `results` / `embeddings` / `decisions` / `search_units` 等计件键（不影响 `onBilling` 与日志详情）。

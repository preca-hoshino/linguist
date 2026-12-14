# Linguist 网关多模型扩展与提供商侧脚本协议适配架构设计

## 1. 核心结论与可行性评估

### 1.1 现有架构能否扩展支持多模型类型？
**结论：完全可行，且现有骨架的复用率极高（约 75%~80% 核心资产可直接继承）。**

Linguist 当前已经具备非常优秀的通用 AI 控制面基础：
- **5 维目录解耦**：`Provider / ProviderModel / Project / CallModel / Route` + `ArcSwap` 原子热更新（[src/catalog/mod.rs](file:///d:/Code%20Library/Linguist-New/src/catalog/mod.rs)）。
- **Post-Stage-③ 快照隔离**：主路与备路尝试在 Stages ④/⑤ 完全隔离（[src/script_engine/pipeline.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/pipeline.rs)）——这对**异构协议 Fallback**（例如主路走 Cohere Rerank，备路切阿里百炼 DashScope Rerank）是天然神器。
- **9 阶段 V2 脚本契约与温热 Boa VM 池**：编译期作用域校验 + 声明式 Action 模型 + 安全隔离（[src/script_engine/compiler.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/compiler.rs)、[src/script_engine/runtime.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/runtime.rs)）。
- **脚本化高精度计费**：`onBilling` 已支持 `rust_decimal`、`addOther` 任意按次/按量计费、`overrideUsage` 以及 `extra_tokens` JSONB（[src/billing.rs](file:///d:/Code%20Library/Linguist-New/src/billing.rs)）。

### 1.2 提供商侧能否靠自定义脚本做各厂商协议适配？
**结论：分场景采用「脚本适配为主 + 原生 Codec 兜底高频流式」的双层混合架构（Hybrid Adapter）。**

| 协议形态 | 典型模型/厂商 | 推荐适配层 | 原因分析 |
|---|---|---|---|
| **HTTP + JSON 非流式** | Rerank（Cohere / Jina / 阿里百炼 / SiliconFlow / TEI）、决策/分类/评分/审核模型、Embeddings、非流式私有 Chat | **自定义 TS/JS 脚本（首选）** | 每请求仅执行 1 次 `onPrepareAttempt` + 1 次 `onResponse`，温热 Boa VM 耗时仅 ~0.2–1ms，相对 20–500ms 网络 RTT 可忽略；支持 Web 控制台热更新、零 Rust 发版。 |
| **OpenAI 方言微调（流式/非流式）** | DeepSeek / 火山 / 智谱 / 各类 OpenAI 兼容代理的字段增删与参数映射 | **自定义 TS/JS 脚本（首选）** | 仅改请求头/体或少量响应字段，流式走零拷贝透传。 |
| **高频异构流式 SSE** | Anthropic Messages SSE / Gemini SSE / OpenAI Responses SSE → OpenAI Chat SSE | **Rust 内置原生 Codec（生产推荐）+ 脚本可叠加业务规则** | Boa 是字节码解释器而非 JIT，若每个 token chunk（100–500/s × 并发流）都跨 Rust↔JS 做 JSON 编解码，CPU 和尾延迟会明显放大；原生状态机 Codec 性能最优。 |
| **二进制 / Multipart** | Audio STT（上传音频）、TTS（返回音频流）、Image Edit | **Rust 原生传输处理** | 二进制流不适合进 JS 堆内存或做 Base64 膨胀。 |

---

## 2. 现状代码审计：6 处 Chat-Only 硬编码瓶颈

在动手扩展前，需明确当前代码中把网关锁死在「同构 OpenAI Chat Completions」的 6 个具体位置：

1. **HTTP 入口写死单一端点**
   - [src/proxy/mod.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/mod.rs#L42-L50) 仅暴露 `/model/{project_id}/v1/chat/completions` 和 `/v1/models`。
   - [src/script_engine/pipeline.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/pipeline.rs#L381) 在 `onIngress` 中硬编码了 `path: "/model/{slug}/v1/chat/completions"`。
2. **URL 强行改写且脚本无法指定路径/方法/查询参数**
   - [src/script_engine/pipeline.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/pipeline.rs#L820-L833) 无条件调用 `normalize_chat_completions_url`（[src/models.rs](file:///d:/Code%20Library/Linguist-New/src/models.rs#L1670-L1682)），会把诸如 `https://api.cohere.com/v2/rerank` 错误拼接成 `.../v2/rerank/v1/chat/completions`。
   - `onPrepareAttempt` 的 `RequestPatch`（[src/script_engine/pipeline.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/pipeline.rs#L68-L78)）只能改 `headers/body/timeoutMs`，无法改相对路径 `path`、`query` 或 `method`。
3. **鉴权头与 Header 规则锁死 Bearer + `x-*`**
   - `apply_request_patch`（[src/script_engine/pipeline.rs](file:///d:/Code%20Library/Linguist-New/src/script_engine/pipeline.rs#L475-L481)）被 `onIngress` 和 `onPrepareAttempt` 共用，拒绝除 `x-* / content-type / accept` 外的所有 header。
   - `inject_provider_auth_if_absent`（[src/proxy/mod.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/mod.rs#L2536-L2546)）写死 `Authorization: Bearer <api_key>`，而脚本按安全设计无法读取明文密钥，导致无法适配 `x-api-key`、`api-key`、`Authorization: Token ...`、`?key=...` 等厂商鉴权方式。
4. **Outbound 请求体强耦合 Chat 字段**
   - `prepare_attempt_context` 强制写入 `body.model`（某些厂商用 `model_id` 或将模型名放在 URL 路径中，传未知字段会报 400）。
   - `prepare_outbound_payload`（[src/proxy/mod.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/mod.rs#L1350-L1359)）对所有 `is_stream` 强制注入 `stream_options: { include_usage: true }`。
   - `RequestPatch.body` 仅支持浅层 key merge，缺少全量替换 `replaceBody`，转换嵌套结构完全不同的厂商请求体（如 DashScope `{ model, input, parameters }`）极易残留 OpenAI 字段。
5. **响应链顺序与流式钩子局限**
   - `buffer_json_response`（[src/proxy/mod.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/mod.rs#L2329-L2416)）**先跑 `StreamTelemetryTracker` 再跑 `onResponse`**，导致遥测读的是厂商原始结构而非归一化后的 OpenAI 结构；且 `onResponse` 拿不到 `onPrepareAttempt` 的 `ctx.state`（`apply_response_headers` 从空 map 初始化 `response_state`），也无法向遥测回传自定义用量（如 `search_units`）。
   - `transform_sse_frame`（[src/proxy/mod.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/mod.rs#L1738-L1752)）只对已经存在 `choices[0].delta.content` 字符串的 OpenAI SSE 帧触发 `onStreamEvent`。
6. **遥测信号与数据库未按能力分层**
   - `extract_request_signals`（[src/models.rs](file:///d:/Code%20Library/Linguist-New/src/models.rs#L1697-L1729)）和 `StreamTelemetryTracker`（[src/proxy/stream_inspector.rs](file:///d:/Code%20Library/Linguist-New/src/proxy/stream_inspector.rs#L623-L732)）假设每个请求都有 `messages/choices/prompt_tokens/completion_tokens`。
   - `request_logs` 与 `daily_model_stats`（[migrations/202612060002_v3_short_hash_schema.sql](file:///d:/Code%20Library/Linguist-New/migrations/202612060002_v3_short_hash_schema.sql#L217-L294)）缺少 `operation` 字段，若直接混入 Rerank/决策请求，0 output token 与短延迟会污染 Chat 的 `avg_ttft_ms` 和 `avg_decode_tps`。

---

## 3. 总体目标架构

```mermaid
flowchart TB
    subgraph Caller["调用侧 (统一 OpenAI 兼容协议 + Project Bearer Key)"]
        C1["POST /model/{p}/v1/chat/completions"]
        C2["POST /model/{p}/v1/responses"]
        C3["POST /model/{p}/v1/rerank"]
        C4["POST /model/{p}/v1/embeddings"]
        C5["POST /model/{p}/v1/moderations"]
        C6["POST /model/{p}/v1/classify 或 /v1/score"]
        C7["GET /model/{p}/v1/models"]
    end

    subgraph Ingress["统一接入层 (Operation Registry)"]
        OP["OperationSpec 分发器\n鉴权 · 能力校验 · 通用信号提取"]
        S12["Stage 1-2: Project & CallModel\nonIngress (仅面对 OpenAI 标准格式)"]
        S3["Stage 3: Route\nonRoute (按 capability 预过滤候选池)"]
        SNAP["Post-Stage-3 不可变快照\n(含 originalBody + requestState)"]
    end

    subgraph Attempt["单次尝试隔离区 (Primary -> Fallback 互不污染)"]
        direction TB
        S45["Stage 4-5: Model & Provider\nonPrepareAttempt\n(replaceBody / path / query / authBinding)"]
        HOST["Rust 安全发送层\nHost-Bound Origin 校验 · 宿主密钥注入"]
        UP["异构厂商上游 API\n(OpenAI / Cohere / DashScope / Jina / Anthropic / 自建决策服务)"]
        ADAPT["响应协议归一层\n1. Native Rust Codec (高频流式)\n2. Provider/Model onResponse (非流式脚本)"]
        ERR["onUpstreamError / failAttempt\n错误归一 · 200伪成功判错 · 触发 Fallback"]
    end

    subgraph Post["统一后处理与可观测层 (全链路 OpenAI 标准视角)"]
        TEL["Operation-Aware Telemetry\n(标准 usage + 脚本回传 extraMetrics)"]
        POSTHOOK["消费侧 onResponse / onStreamEvent\n(Route -> CallModel -> Project)"]
        BILL["异步 onBilling 脚本链\n(按 token / search_units / 次数 精确计费)"]
        FIN["onFinalize 审计 + PostgreSQL (带 operation 维度)"]
    end

    Caller --> OP --> S12 --> S3 --> SNAP
    SNAP --> S45 --> HOST --> UP
    UP -->|2xx| ADAPT --> TEL --> POSTHOOK --> FIN
    UP -->|4xx/5xx/超时| ERR
    ADAPT -->|200伪成功错误| ERR
    ERR -->|nextCandidate| SNAP
    TEL --> BILL
```

> [!IMPORTANT]
> **核心架构原则：两侧完全解耦（Symmetric Normalization Boundary）**
> - **调用侧 + 消费侧脚本（`Project` / `CallModel` / `Route`）**：永远只处理「OpenAI 兼容标准格式」，与具体厂商解耦。
> - **供应侧脚本（`ProviderModel` / `Provider`）**：充当「反腐层 / 协议适配器（ACL）」，在 `onPrepareAttempt` 将标准请求转为厂商私有协议，在 `onResponse` / `onUpstreamError` 将厂商私有响应翻译回标准格式。

---

## 4. 分层详细设计

### 4.1 调用侧：OpenAI 兼容端点矩阵与「决策模型」接入策略

建议统一在 `/model/{project_slug}/v1/...` 命名空间下按**能力（`operation`）**扩展端点：

| `operation` 标识 | 调用侧端点 | 协议规范 | 流式 | 适用场景 |
|---|---|---|---|---|
| `chat.completions` | `POST /model/{p}/v1/chat/completions` | OpenAI Chat Completions（现有） | 支持 | 对话、推理、Agent、工具调用 |
| `responses` | `POST /model/{p}/v1/responses` | OpenAI Responses API | 支持 | 新一代有状态/多模态推理接口 |
| `rerank` | `POST /model/{p}/v1/rerank` | OpenAI 生态事实标准（Jina / Cohere v2 / vLLM / SiliconFlow 格式） | 否 | RAG 召回结果重排序 |
| `embeddings` | `POST /model/{p}/v1/embeddings` | OpenAI Embeddings API | 否 | 文本/多模态向量化 |
| `moderations` | `POST /model/{p}/v1/moderations` | OpenAI Moderations API | 否 | 安全合规、风控审核 |
| `classify` / `score` | `POST /model/{p}/v1/classify`<br>`POST /model/{p}/v1/score` | OpenAI 兼容风格 JSON（统一 `model` + `usage` + OpenAI 错误体） | 否 | 专用决策、意图路由、Reward/Judge 打分、NLI |
| `models.list` | `GET /model/{p}/v1/models` | OpenAI Models List（附加只读 `capabilities` 字段） | 否 | 客户端模型发现 |

#### 关于「新的决策模型」的两种调用侧兼容模式（建议同时支持）

业务中「决策模型」（例如意图分类、Agent 路由决策、风控放行/拦截、Reward/Judge 判别、Guardrail）常见两种调用习惯，本架构**同时兼容**：

1. **模式 A：纯 OpenAI SDK 零改动模式（走 `/v1/chat/completions` + Structured Outputs）**
   - 调用方直接用标准 OpenAI SDK（Python/TS/Go）发 `chat.completions`，带 `messages` + `response_format: { type: "json_schema", ... }`（或特定 system prompt）。
   - 供应侧即使对接的是**非对话模型**（如专有决策引擎、分类器、打分 API），只需在该 `ProviderModel` 声明 `capabilities: ["chat.completions"]`，并在 `onPrepareAttempt` 把 `messages` 提取为厂商决策入参，在 `onResponse` 把决策 JSON 包装为标准 `chat.completion`（`choices[0].message.content = JSON.stringify(decision)`）。
   - **优点**：现有所有 Agent 框架和 OpenAI SDK 零代码改造直接接入。

2. **模式 B：专用语义端点模式（走 `/v1/classify`、`/v1/score` 或 `/v1/moderations`）**
   - 当调用方需要低开销、强结构化的批处理决策/打分（如一次传入 50 条候选动作或文档对打分，不需要拼 Chat messages），使用统一 OpenAI 风格的轻量 JSON 契约：
     - **请求（`POST /model/{p}/v1/classify` 示例）**：
       ```json
       {
         "model": "intent-router-v2",
         "input": "帮我查一下上个月的账单",
         "labels": ["billing", "tech_support", "chat"],
         "multi_label": false,
         "extra_context": { "user_tier": "pro" }
       }
       ```
     - **响应**：
       ```json
       {
         "id": "dec_01...",
         "object": "classification",
         "model": "intent-router-v2",
         "data": [
           { "index": 0, "label": "billing", "score": 0.94, "scores": { "billing": 0.94, "tech_support": 0.04, "chat": 0.02 } }
         ],
         "usage": { "prompt_tokens": 18, "total_tokens": 18 }
       }
       ```
   - **优点**：监控统计与 Chat 完全隔离、无多余 Chat 模板拼接、天然支持 batch 决策。

---

### 4.2 Rust 内核抽象：`OperationSpec` 取代 Chat 硬编码

在 `src/proxy/` 引入统一的 `OperationSpec` 抽象，将目前 `handle_routed_chat` 泛化为 `handle_routed_operation(op: OperationKind, ...)`：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OperationKind {
    #[serde(rename = "chat.completions")]
    ChatCompletions,
    #[serde(rename = "responses")]
    Responses,
    #[serde(rename = "rerank")]
    Rerank,
    #[serde(rename = "embeddings")]
    Embeddings,
    #[serde(rename = "moderations")]
    Moderations,
    #[serde(rename = "classify")]
    Classify,
    #[serde(rename = "score")]
    Score,
}
```

每种 `OperationKind` 绑定一份只读策略（`OperationSpec`）：
- `default_upstream_path`: 如 `"/v1/chat/completions"`、`"/v1/rerank"`、`"/v1/embeddings"`。
- `allows_streaming`: 仅 `chat.completions` / `responses` 为 `true`。
- `auto_inject_stream_options`: 仅 `chat.completions` 且 `protocol == "openai"` 时为 `true`。
- `extract_signals(&Map<String, Value>) -> RequestSignals`:
  - 保留通用字段 `operation`、`is_stream`、`estimated_input_chars`；
  - 新增 `details: Map<String, Value>`（如 Rerank 提取 `documentCount`、`queryChars`；Embeddings 提取 `inputCount`；Classify 提取 `labelCount`；Chat 保留 `hasVisionImages`、`hasTools`、`messageCount`）。
- `extract_normalized_usage(&Value) -> ExtractedTelemetry`: 按能力解析标准 `usage`（如 Embeddings/Rerank 允许 `completion_tokens = 0` 且不计算 `decode_tps`）。

---

### 4.3 目录模型与路由过滤（最小侵入）

**无需重构 5 张核心表**，只需做增量能力声明：

1. **能力声明（`capabilities`）**：
   - `ProviderModel` 与 `CallModel` 在脚本 `export const meta`（及可选表字段 `capabilities TEXT[] DEFAULT '{chat.completions}'`）中声明支持的能力列表与协议类型：
     ```ts
     export const meta = {
       capabilities: ["rerank"],          // 默认 ["chat.completions"]，向后 100% 兼容
       protocol: "script",                // "openai" (默认) | "script" | "anthropic" | "gemini" ...
       endpointPath: "/api/v1/services/rerank/text-rerank/text-rerank",
       upstreamModel: "gte-rerank-v2",
     };
     ```
2. **入口能力校验**：
   - 当请求进入 `/model/{p}/v1/rerank` 且 `body.model = "my-reranker"`，网关检查 `callModel.capabilities` 是否包含 `"rerank"`；若不匹配，直接返回 `400 invalid_request_error`，避免误调用。
3. **候选池自动预过滤**：
   - `RuntimeCatalog::build_candidates_for_operation(op, metrics_lookup)` 在进入 `onRoute` 前自动只保留 `model.capabilities.contains(op)` 的 `(provider, model)` 候选。
   - **效果**：即使路由表里有一条全局兜底规则，也不会把 Rerank 请求错发给 Chat 模型；同时在 `onRoute` 的 `ctx.request.operation` 中暴露当前操作类型，便于写统一路由策略。

---

### 4.4 提供商侧自定义脚本协议适配设计（核心）

要在**不破坏 Linguist 安全边界**的前提下赋予脚本完整的厂商协议适配能力，需要对脚本契约做 5 项精准升级：

#### 升级 1：安全的 URL 路径与请求构造（守住 Anti-SSRF 红线）
- **安全不变量**：`Provider` 的 `meta.baseUrl`（或 `meta.allowedOrigins`）是 Host-Bound 信任根，**任何脚本都不可动态修改目标域名/IP/端口**，防止通过脚本发起 SSRF 或把 `provider.api_key` 转发到第三方地址。
- **改动点**：
  - 废除无条件的 `normalize_chat_completions_url`：仅当 `protocol === "openai"` 且未指定 `endpointPath` 时，按 `operation.default_upstream_path` 自动拼接路径。
  - 在 `onPrepareAttempt` 中扩展动作 `replaceRequest`（或增强 `patchRequest`）：
    ```ts
    export interface OutboundRequestAction {
      kind: "replaceRequest"; // 全量构建厂商请求（适合异构协议）
      method?: "POST" | "GET" | "PUT";
      /** 相对路径，必须以 "/" 开头且禁止 ".."，由 Rust 宿主拼在 Provider Origin 下 */
      path?: string;
      query?: Record<string, string | null>;
      /** onPrepareAttempt 阶段放宽厂商自定义头（如 anthropic-version、x-dashscope-*），禁止 Host/Content-Length 等受控头 */
      headers?: Record<string, string | null>;
      /** 全量替换请求体，彻底摆脱 OpenAI 残留字段 */
      body: unknown;
      /** 显式控制是否自动写入 model / stream_options */
      injectStreamOptions?: boolean;
      /** 声明式宿主鉴权绑定（不接触明文密钥） */
      auth?: AuthBinding;
      timeoutMs?: number;
      statePatch?: Record<string, unknown>;
    }
    ```
  - 保留原有 `patchRequest`（浅合并 `body`）以 100% 兼容现有脚本。

#### 升级 2：Host-Bound 声明式鉴权绑定（守住密钥永不进 JS 红线）
不同厂商的鉴权方式差异很大，但**绝不能把 `provider.api_key` 明文暴露给 JS**。解法是由 `Provider.meta.auth`（静态默认）或 `onPrepareAttempt` 返回的 `auth` 字段声明绑定方式，**Rust 宿主在发包前最后一刻注入密钥**：

```ts
export type AuthBinding =
  | { kind: "bearer" }                                      // 默认：Authorization: Bearer <secret>
  | { kind: "header"; name: string; prefix?: string }       // 如 x-api-key: <secret>、api-key: <secret>、Authorization: Token <secret>
  | { kind: "query"; name: string }                         // 如 ?key=<secret>（日志落盘时宿主自动脱敏）
  | { kind: "basic"; username?: string }                    // Authorization: Basic base64(user:secret)
  | { kind: "none" };                                       // 内网免鉴权服务（如本地 TEI / vLLM）
// 远期可扩展：| { kind: "aws_sigv4"; region: string; service: string }（由 Rust 原生签名）
```

> [!TIP]
> 这一设计彻底解决了「厂商鉴权千奇百怪」与「脚本沙箱不能拿明文 Key」之间的矛盾，且复用现有的 `scrub_secret_in_value` 即可对日志、URL query、错误信息做统一脱敏。

#### 升级 3：重构非流式响应管线顺序（协议归一 → 遥测 → 消费侧后处理）

```mermaid
sequenceDiagram
    participant C as 调用方 (OpenAI 格式)
    participant GW as Rust 网关内核
    participant P as Provider/Model 脚本
    participant U as 异构厂商上游
    participant B as 消费侧脚本 (Route/CallModel/Project)

    C->>GW: POST /model/{p}/v1/rerank (OpenAI 格式)
    GW->>B: onIngress -> onRoute (过滤 rerank 候选)
    Note over GW: 冻结 Post-Stage-3 快照 (含 originalBody)
    GW->>P: onPrepareAttempt (输入标准请求)
    P-->>GW: replaceRequest { path, auth, body: 厂商格式, statePatch }
    GW->>U: 校验 Origin + 注入密钥 + 发送 HTTP 请求
    U-->>GW: 200 OK (厂商私有 JSON)
    GW->>P: onResponse (输入 rawJson + attemptState + originalRequest)
    alt 正常响应
        P-->>GW: replaceJson { body: OpenAI标准响应, telemetry: { inputTokens, extraMetrics, rawUsage } }
        GW->>GW: StreamTelemetryTracker 提取指标 & rewrite_response_model
        GW->>B: onResponse (消费侧看到的已是标准 OpenAI 响应!)
        GW-->>C: 200 OK (标准 OpenAI 兼容响应)
        GW->>P: 异步 onBilling (含 operation + tokens + extraMetrics)
    else HTTP 200 伪成功错误 (如限流/余额不足)
        P-->>GW: failAttempt { statusCode: 429, retryable: true, error }
        GW->>GW: 触发 Fallback -> 切换下一候选重新执行 Stage 4-5
    end
```

关键设计点：
1. **将 `onResponse` 拆分为两个清晰层次**（沿用现有钩子名，按作用域顺序自然分层）：
   - **供应侧（`Provider` → `ProviderModel`）**：负责协议翻译，输入包含 `rawJson`、`attemptState`（来自 `onPrepareAttempt`）以及只读 `originalRequestBody`（例如便于回填 `return_documents`）。
   - **遥测提取点（放在供应侧之后、消费侧之前）**：从归一化后的 JSON + 供应侧返回的 `telemetry` 补丁中提取统一的 `tokens` / `extra_metrics` / `raw_usage`。
   - **消费侧（`Route` → `CallModel` → `Project`）**：拿到的永远是已经统一成 OpenAI 标准的 JSON。
2. **新增 `failAttempt` 动作**：很多厂商（尤其国内部分云服务）会在 HTTP `200` 中返回业务错误码（如 `{ code: "Throttling", message: "..." }`）。允许供应侧 `onResponse` 返回 `{ kind: "failAttempt", statusCode, retryable, error }`，在未向下游提交响应前无缝接入现有 Fallback 重试机制！

#### 升级 4：流式协议适配（Rust Native Codec + 扩展脚本双轨）
- **生产高吞吐流式异构协议（Anthropic Messages / Gemini / OpenAI Responses）**：
  - 在 Rust 中定义 `trait ProtocolCodec: Send + Sync`：
    - `encode_request(&self, op, canonical_req, model_meta) -> UpstreamRequest`
    - `decode_response(&self, op, raw_json) -> CanonicalResponse`
    - `create_stream_decoder(&self, op) -> Box<dyn StreamEventDecoder>`（逐帧流式状态机，支持 1-to-N 发射标准 OpenAI SSE chunk，支持 EOF flush）
  - 通过 `Provider.meta.protocol` 声明（如 `"anthropic"`、`"gemini"`），与脚本完美叠加：
    `标准请求 -> [可选 onPrepareAttempt 微调] -> Native Codec 编码 -> 上游 -> Native Codec 解码为 OpenAI SSE -> [消费侧 onStreamEvent] -> 下游`。
- **长尾自定义流式厂商（可选兜底）**：
  - 当 `meta.protocol === "script-sse"` 时，提供原始 SSE 帧钩子 `onRawStreamEvent(ctx)`（支持返回 `{ kind: "emit", frames: [...] }` 实现 1-to-N 转换与 `{ kind: "drop" }`）和 `onRawStreamEnd(ctx)`（用于发送收尾 chunk 与 `[DONE]`），并限制单流最大帧数/CPU 预算，防止恶意脚本拖垮 worker 池。

#### 升级 5：`onUpstreamError` 增强
- 向 `onUpstreamError` 传入完整的 `rawBody`、`upstreamHeaders` 与 `attemptState`，让厂商脚本能精准识别私有错误码，翻译成标准 OpenAI `{ error: { message, type, code } }`，或判定是否 `nextCandidate` 切备。

---

## 5. 实战脚本示例（验证易用性）

### 示例 1：阿里百炼 DashScope Rerank 适配器（Provider/Model 脚本）

调用方使用标准 OpenAI 生态 `/model/rag/v1/rerank`：
`{ "model": "rerank-fast", "query": "Rust 异步运行时", "documents": ["Tokio 是...", "Python 是..."], "top_n": 2, "return_documents": true }`

```ts
export const tags = ["rerank", "dashscope"];
export const meta = {
  capabilities: ["rerank"],
  protocol: "script",
  baseUrl: "https://dashscope.aliyuncs.com",
  upstreamModel: "gte-rerank-v2",
  auth: { kind: "bearer" },
};

export async function onPrepareAttempt(ctx: PrepareAttemptContext) {
  const req = ctx.request.body;
  const docs = Array.isArray(req.documents) ? req.documents : [];
  return {
    kind: "replaceRequest",
    method: "POST",
    path: "/api/v1/services/rerank/text-rerank/text-rerank",
    body: {
      model: ctx.model.upstreamModel,
      input: {
        query: req.query,
        documents: docs.map((d: any) => (typeof d === "string" ? d : d.text)),
      },
      parameters: {
        top_n: req.top_n ?? docs.length,
        return_documents: Boolean(req.return_documents),
      },
    },
    statePatch: { docCount: docs.length, returnDocuments: Boolean(req.return_documents) },
  };
}

export function onResponse(ctx: ResponseContext) {
  const raw = ctx.originalJson as any;
  // 处理厂商 HTTP 200 伪成功错误
  if (raw.code && raw.message) {
    return {
      kind: "failAttempt",
      statusCode: raw.code.includes("Throttling") ? 429 : 502,
      retryable: raw.code.includes("Throttling"),
      error: { message: raw.message, type: "upstream_error", code: raw.code },
    };
  }
  const results = (raw.output?.results ?? []).map((item: any) => ({
    index: item.index,
    relevance_score: item.relevance_score,
    ...(ctx.attemptState.returnDocuments && item.document
      ? { document: { text: item.document.text } }
      : {}),
  }));
  const totalTokens = raw.usage?.total_tokens ?? 0;
  return {
    kind: "replaceJson",
    body: {
      id: raw.request_id ?? ctx.request.requestId,
      object: "list",
      model: ctx.request.callModel.slug,
      results,
      usage: { total_tokens: totalTokens },
    },
    telemetry: {
      inputTokens: totalTokens,
      outputTokens: 0,
      extraMetrics: { documents: Number(ctx.attemptState.docCount ?? 0) },
      rawUsage: raw.usage ?? null,
    },
  };
}

export async function onBilling(b: BillingContext) {
  b.draft.setCurrency("CNY");
  b.draft.addInput("Rerank Token", linguist.costPerMillion(b.tokens.input, "0.5"));
}
```

### 示例 2：自建决策 / 分类服务适配器（支持 `/v1/chat/completions` 零改 SDK 或 `/v1/classify`）

假设上游是内部风控/路由决策服务 `POST /internal/decide`（使用 `x-internal-token` 鉴权，返回 `{ action: "escalate", confidence: 0.91, reason: "high_risk" }`）：

```ts
export const meta = {
  capabilities: ["classify", "chat.completions"],
  protocol: "script",
  baseUrl: "https://decision-svc.internal.corp",
  auth: { kind: "header", name: "x-internal-token", prefix: "" },
};

export async function onPrepareAttempt(ctx: PrepareAttemptContext) {
  const op = ctx.request.operation;
  if (op === "classify") {
    return {
      kind: "replaceRequest",
      path: "/internal/decide",
      body: {
        text: ctx.request.body.input,
        candidates: ctx.request.body.labels ?? [],
      },
      statePatch: { mode: "classify" },
    };
  }
  // 兼容模式：调用方通过标准 OpenAI Chat SDK 调用决策模型
  const messages = (ctx.request.body.messages ?? []) as Array<{ role: string; content: string }>;
  const lastUser = [...messages].reverse().find((m) => m.role === "user")?.content ?? "";
  return {
    kind: "replaceRequest",
    path: "/internal/decide",
    injectStreamOptions: false,
    body: { text: lastUser, schema: ctx.request.body.response_format ?? null },
    statePatch: { mode: "chat_bridge" },
  };
}

export function onResponse(ctx: ResponseContext) {
  const raw = ctx.originalJson as any;
  const body =
    ctx.attemptState.mode === "classify"
      ? {
          id: ctx.request.requestId,
          object: "classification",
          model: ctx.request.callModel.slug,
          data: [{ index: 0, label: raw.action, score: raw.confidence, reason: raw.reason }],
          usage: { prompt_tokens: 0, total_tokens: 0 },
        }
      : {
          id: ctx.request.requestId,
          object: "chat.completion",
          created: Math.floor(Date.now() / 1000),
          model: ctx.request.callModel.slug,
          choices: [
            {
              index: 0,
              message: { role: "assistant", content: JSON.stringify(raw) },
              finish_reason: "stop",
            },
          ],
          usage: { prompt_tokens: 0, completion_tokens: 0, total_tokens: 0 },
        };

  return {
    kind: "replaceJson",
    body,
    telemetry: {
      extraMetrics: { decisions: 1 },
      rawUsage: { decisions: 1, confidence: raw.confidence },
    },
  };
}

export async function onBilling(b: BillingContext) {
  b.draft.setCurrency("CNY");
  const count = b.tokens.extra.decisions ?? 1;
  // 按千次决策计费（例如 1 元 / 千次）
  b.draft.addOther("决策调用", linguist.decMul(String(count), "0.001"));
}
```

---

## 6. 数据库、遥测与控制台影响分析

### 6.1 PostgreSQL Schema 最小化演进（完全向后兼容）
1. `request_logs`：新增列 `operation TEXT NOT NULL DEFAULT 'chat.completions'` + 复合索引 `(operation, created_at DESC, id DESC)`。
2. `daily_model_stats`：新增列 `operation TEXT NOT NULL DEFAULT 'chat.completions'`，主键调整为 `(stat_date, operation, project_id, provider_id, model_id)`，并新增 `sum_total_duration_ms DOUBLE PRECISION NOT NULL DEFAULT 0`（对非流式 Rerank/Decision 统计平均延迟至关重要，因为非流式请求 `sum_ttft_ms` 和 `sum_generation_duration_ms` 均为 0）。
3. `catalog_provider_models` / `catalog_project_models`：可先通过现有 `derived_meta->'capabilities'` 零迁移运行，待稳定后再决定是否提升为显式数组列 `capabilities TEXT[]` 以便 SQL 过滤。

### 6.2 内存指标 `MetricsCache` 隔离
当前 `CandidateMetrics`（[src/models.rs](file:///d:/Code%20Library/Linguist-New/src/models.rs#L350-L364)）仅有 `avg_decode_tps`、`p50_decode_tps`、`avg_ttft_ms`、`error_rate`。建议：
- 增加通用字段 `avg_latency_ms`（端到端耗时，适用于 Rerank / Embedding / Decision 的健康度与速度路由）。
- 非流式能力（Rerank / Decision / Embedding）不写入 `decode_tps` 样本，避免把 0 TPS 混入路由指标。

### 6.3 Web Console & 开发者体验（DX）
- **Monaco `linguist.d.ts` 升级**：补充 `OperationKind`、`replaceRequest`、`AuthBinding`、`telemetry`、`failAttempt`、`attemptState` 完整类型定义与内置适配器代码片段（Cohere Rerank、DashScope Rerank、Anthropic、决策服务模板）。
- **Dry-Run / 协议调试器**：支持在控制台输入一段 OpenAI 格式样例请求 + 选择 `operation`，直接预览 `onPrepareAttempt` 产出的厂商请求体/路径/脱敏头，以及用 Mock 厂商响应预览 `onResponse` 翻译后的 OpenAI 响应（极大降低写适配脚本的试错成本！）。
- **监控看板**：在 Overview / DataMonitoring / Logs 页顶部增加 `Operation` 筛选器（全部 / Chat / Rerank / Embedding / Decision / ...），非 Chat 视图自动将 KPI 从 `TTFT / Decode TPS` 切换为 `Avg Latency / P95 Latency / Units`。

---

## 7. 风险、边界与权衡

> [!WARNING]
> **必须守住的 4 条架构边界**
> 1. **禁止脚本绕过 Host-Bound Origin**：`onPrepareAttempt` 只能改 `path`（必须相对路径且规范化防 `..` 穿越）与 `query`，域名/端口必须锁定在 `Provider.meta.baseUrl` 或白名单 `allowedOrigins`。
> 2. **禁止密钥进入 JS 沙箱**：任何新鉴权协议（Header / Query / Basic / 未来的 SigV4）都通过声明式 `AuthBinding` 由 Rust 宿主注入，且在 `request_payloads` 落库前经过统一脱敏器。
> 3. **控制 Boa JS 执行频率**：非流式 JSON 协议转换 100% 适合脚本；但高频 token 级 SSE 协议转译应使用 Rust `ProtocolCodec`，不要把 Boa 当成每 token 的字节流转码器。
> 4. **避免过早引入 Multipart/Binary 复杂度**：在 JSON 协议体系（Chat / Responses / Rerank / Embedding / Moderation / Decision）跑通前，不要把 Audio/Image 二进制流强行塞进同一套 JSON `ScriptContext`。

---

## 8. 推荐分阶段演进路线

| 阶段 | 核心交付内容 | 工程量 | 业务收益 |
|---|---|---|---|
| **Phase 1: 多能力内核 + 非流式脚本适配 MVP** | 1. 引入 `OperationKind` / `OperationSpec` + `/v1/rerank`、`/v1/embeddings`、`/v1/moderations`、`/v1/classify`（及 `/v1/score`）路由<br>2. 升级 `onPrepareAttempt`（`replaceRequest`、`path/query/method`、`AuthBinding`、放宽厂商 header）<br>3. 重排非流式响应链路（供应侧归一 → 遥测提取 → 消费侧后处理），打通 `attemptState`、`telemetry` 回传与 `failAttempt`<br>4. DB 迁移增加 `operation` 字段与 `sum_total_duration_ms` | 中（纯后端内核改造，完全兼容现有 Chat 配置） | **立即支持通过脚本零发版接入任意 Rerank、Embedding、决策/分类、风控厂商**，且支持异构厂商间 Fallback 与精确计费 |
| **Phase 2: 控制台能力感知 & 调试体验** | 1. 更新 `linguist.d.ts` + 内置主流厂商脚本模板<br>2. 目录页展示 `capabilities` 徽章与筛选<br>3. 监控与日志页支持按 `operation` 分维度统计<br>4. 控制台新增「脚本协议适配 Dry-Run 沙盒测试」 | 中 | 运维/开发编写和验证厂商适配脚本效率大幅提升 |
| **Phase 3: 高吞吐流式原生 Codec 插件层** | 1. Rust 层引入 `ProtocolCodec` trait<br>2. 内置 `anthropic-messages`、`gemini`、`openai-responses` 流式转译器<br>3. 可选开放受控 `script-sse` 兜底长尾流式厂商 | 中~大 | 全面覆盖主流非 OpenAI 对话厂商（Claude / Gemini / Responses）的高并发流式场景 |
| **Phase 4: 多模态二进制端点（按需）** | 引入 `BodyPayload::Json \| Multipart \| Binary` 支持 Audio (STT/TTS) 与 Image 端点 | 按需 | 补齐语音/图像类模型 |

# Linguist 后端 API 优化计划

基线：当前工作树（`8f46e0d` 之后）。范围只覆盖管理/遥测 HTTP API、管理 WS RPC 与前端调用方式；OpenAI 兼容数据面（`/v1/chat/completions` 等）协议不变。

## 1. 目标

1. **统一 API 契约**：一套可检查的资源、方法、错误、分页、缓存、幂等、版本与限流规则；REST、管理 WS、MCP 三个入口共用同一份服务实现。
2. **消除数据密集页面的请求放大与卡死**：一个页面一次往返拿到首屏所需全部数据；慢项不阻塞快项；任何单次查询都有超时预算；大结果集用游标分片而不是全量 `COUNT` + `OFFSET`。
3. **降低后端 DB 压力**：去掉 WS 推送的缓存旁路，合并重复计算，动态 SQL 命中索引，监控多查询并行/合并。
4. **可验证**：每个阶段有可量化验收指标，旧路径和旧 WS 帧保持兼容（契约 fixture 继续通过）。

## 2. 现状诊断（有证据）

### 2.1 接口面

- REST：`/api/v1/stats/*`（12 个 GET，`src/web/stats_api.rs`）、`/api/v1/billing/*`（`src/web/billing_api.rs`）、`/api/v1/catalog/*`（`src/web/catalog_api.rs`）、`/api/v1/health/*`（`src/web/health_api.rs`）、`/api/v1/mcp/*`（`src/mcp_gateway/admin_api.rs`、`src/mcp_gateway/stats_api.rs`）、`/api/v1/stats/script-logs`（`src/web/script_logs_api.rs`）、`/api/auth/*`（`src/web/auth_api.rs`）。
- WS：`/api/v1/ws`，`req` 单方法 RPC + `sub` 订阅推送（`src/web/ws_api/`，协议版本 1，冻结在 `scripts/bench/contracts/ws-protocol.json`）。
- MCP：`/mcp` 与 `/api/v1/mcp/*` 管理面；`read.batch` 只存在于 MCP operations（`src/mcp/operations/execute/workflows.rs`，1–4 项、并发 2）。
- 所有 HTTP handler 返回 `Json(Value)`（`value_or_error_response`），没有生成式 DTO/OpenAPI 全量约束；OpenAPI 只冻结了少量关键操作（`src/mcp/spec`）。

### 2.2 问题清单

| # | 问题 | 位置 | 影响 |
|---|---|---|---|
| 1 | 错误体只有 `{error, message}`，无 `details`、字段级错误、`requestId` | `src/service/api_error.rs` | 前端只能按字符串猜；WS 的 `WsErrorPayload{status,code,message}` 与 HTTP 不同构 |
| 2 | `db_api_error` 把 SQL 错误原文回显给客户端 | `src/service/stats/common.rs` | 信息泄露；错误不可关联日志 |
| 3 | WS 推送在非首次评估时强制 `bypass_cache = !is_initial` | `src/web/ws_api/dispatcher.rs:402` | `LogsPersisted` 每次落库批次触发（`src/db/request_logs/writer.rs:249`），每个订阅各自重算整套监控 SQL，缓存形同虚设 |
| 4 | 监控单端点内部多条 SQL 串行 | `src/monitoring_db/routing.rs`（10 条）、`cost.rs`（8）、`performance.rs`（6）、`scripts.rs`（6） | 一次请求延迟线性叠加，且无并发上限 |
| 5 | 无 `statement_timeout`、无单请求 deadline、无限流 | `src/db/pool.rs`、`src/web/mod.rs` | 慢查询占住连接池，页面“一直卡着”；无 429/`Retry-After` |
| 6 | 日志分页是 `COUNT(*)` + `LIMIT/OFFSET`，每 5s 轮询重算 | `src/db/recent.rs`、`frontend/src/features/logs/index.tsx` | 深分页线性变慢；`EXISTS` 相关子查询逐行算 `has_retries`；每次响应重传 `projects/providers/models` 过滤选项；`fx_history::load_for_log_rows` 额外查询 |
| 7 | SQL 谓词写成 `($n IS NULL OR col = $n)` 与 `COALESCE(...)` | `src/db/recent.rs`、`src/monitoring_db/*` | 通用计划下索引利用率差；status 过滤无索引支撑 |
| 8 | 无批量/复合读 API（管理 HTTP/WS） | 仅有 MCP `read.batch` | 首页 5+ 个订阅/轮询（`frontend/src/features/dashboard/index.tsx`：overview、leaderboard、dailyModels、billing.dashboard、dailyMcp），监控页 MCP 视图直接 `fetch` 两个端点（`mcp-views.tsx:402/411/1046/1055`），卡片 `useScopedMonitoringData` 再发 0–2 个请求 |
| 9 | 成功响应无 `Cache-Control`/`ETag`，无 304 | 仅 billing 错误加 `no-store` | 每次轮询全量 JSON 重传 |
| 10 | 无写幂等 | catalog 写有 `expectedRevision` CAS，但无 `Idempotency-Key` | 网络重试可能重复创建 |
| 11 | 参数命名混用 snake/camel 双别名，部分端点返回 `Value` 拼装 | `src/web/stats_api.rs`、`src/web/script_logs_api.rs` | 契约模糊，生成文档/客户端困难 |
| 12 | REST handler、WS dispatcher、MCP operation 三处各自分派同一批只读服务 | `src/web/stats_api.rs`、`src/web/ws_api/dispatcher.rs`、`src/mcp/operations` | 容易漂移；加新接口要改三处 |

## 3. 规范对比与选型

| 维度 | Google AIP (aip.dev) | Stripe API | Microsoft REST API Guidelines | Zalando RESTful API Guidelines | JSON:API | GitHub REST |
|---|---|---|---|---|---|---|
| 资源/方法 | 资源导向 + 标准方法 + 自定义方法 `:verb`，规则逐条可检查 | 对象 + 动作端点，偏业务 | 资源导向，规则宽泛 | 资源导向，OpenAPI-first | 资源 + relationships | 资源导向 |
| 分页 | `page_size`/`page_token` → `next_page_token`（不透明游标） | `limit` + `starting_after`/`ending_before` + `has_more` | `nextLink` + `$top`/`$skip`（偏移） | 游标优先 + `next` 链接 | `page[cursor]` + `links` | `Link` header + `page/per_page` |
| 错误 | `google.rpc.Status {code,message,details}` + `ErrorInfo.reason/domain/metadata` | `{error:{type,code,message,param,doc_url}}` | `{error:{code,message,target,details,innererror}}` | RFC 9457 `application/problem+json`（MUST） | `{errors:[{status,title,detail,source}]}` | `{message,documentation_url,errors[]}` |
| 批量/复合 | AIP-231 `BatchGet`、AIP-230 批量写、`fields` 部分响应 | `expand[]` 展开关联对象 | `$batch`、`$expand` | 无统一规范 | `include` 复合文档 + `fields[type]` 稀疏字段 | 无 REST 批量（靠 GraphQL） |
| 幂等 | 不强制（`requestId`） | `Idempotency-Key` 行业标杆，落库重放 | `If-Match`/ETag | 推荐 `Idempotency-Key` | 无 | 无 |
| 缓存/条件请求 | 不细 | 弱 | ETag/`If-Match` | ETag MUST | ETag | ETag + 304 + 限流头 |
| 版本 | 不强制 | 日期版本头 `Stripe-Version` | `api-version` 查询参数 | URL 主版本 + `Deprecation`/`Sunset` | 无 | `X-GitHub-Api-Version` |
| 限流 | 不细 | 429 + `Retry-After` + 限流头 | 429 + `Retry-After` | 429 | 429 | 限流头 + 二次限流 |
| 与本项目契合度 | 中高：书面规则最全，但偏公有云资源模型 | **高**：直击自用产品 API 的分页/幂等/错误/expand | 中：`$batch` 模型很合适，其余偏 Azure/OData | 高：OpenAPI-first、ETag、弃用 | 低：分析型聚合不适合 compound document | 中：头部约定可借 |

**按本项目痛点加权打分**（1–5，权重：读接口/分页 30%、批量/首屏 25%、错误/观测 15%、幂等/写 15%、缓存/限流/版本 15%）

| 候选 | 聚合读接口建模 | 深分页 | 异构批量读 | 错误细节 | 写幂等 | 缓存/条件请求 | 加权总分 |
|---|---|---|---|---|---|---|---|
| Stripe | 5 | 5 | 3（expand 强，无异构 batch） | 5 | 5 | 4 | **4.55** |
| Google AIP | 3（资源模型，聚合只能自定义方法） | 5 | 3（AIP-231 只批同类 Get） | 5 | 3 | 2 | 3.60 |
| Microsoft REST | 3 | 2（nextLink 偏移） | 5（`$batch`） | 4 | 3 | 3 | 3.25 |
| Zalando | 3 | 4 | 2 | 5（RFC 9457） | 3 | 5（ETag MUST） | 3.45 |
| JSON:API | 2 | 4 | 4（include/compound） | 4 | 1 | 3 | 3.05 |
| GitHub REST | 3 | 3（Link 偏移） | 1 | 3 | 1 | 5 | 2.90 |

**选型结论（修订）**

上一版把 Google AIP 定为主规范不够准确：AIP 是公有云**资源 API** 的书面规则，对本项目“自用管理台 + 统计聚合读 + 异构批量首屏”的核心痛点覆盖有限——AIP-231 `BatchGet` 只支持同类资源按 name 取，不能表达“5 个不同报表 op 一次取”，AIP 也没有幂等、条件请求、限流约定。按痛点加权，**主规范改为 Stripe API 设计**，并明确每块来源：

- **主规范：Stripe**（产品型 API 事实标准）。
  - 分页：`limit` + `startingAfter`/`endingBefore`（ID 游标）+ `hasMore`；无法用 ID 排序的聚合用不透明 `pageToken`（Stripe Search 的 `page` token 语义）。
  - 错误：Stripe 错误字段语义（`type`/`code`/`message`/`param`）；为兼容旧前端，线上拍平为顶层 `error`（字符串，旧别名）+ `code`/`type`/`message`/`param`/`requestId`/`details`，不采用嵌套 `error` 对象。
  - 写幂等：`Idempotency-Key`（落库保存响应重放 24h，同键不同体 `409`）。
  - `expand`：详情/列表按需展开关联对象，避免 N+1 额外请求（本项目对应“列表内嵌项目/供应商/模型/路由信息”）。
  - 限流：`429` + `Retry-After` + `RateLimit-*` 头。
- **批量读模型：Microsoft Graph JSON `$batch`**。`requests[{id, method, url, headers, body}] → responses[{id, status, headers, body}]`，逐项独立状态；加 `dependsOn` 可选（首版不需要）。这是对“异构批量一次取整页”最成熟的公开设计，比 AIP-231 更贴合。
- **错误细节：Google AIP-193 语义**（`details[]` + `reason`/`domain`/`metadata`），以 Stripe 错误对象的扩展字段承载；若后续对外开放再包一层 RFC 9457 `application/problem+json`。
- **缓存/弃用/契约：Zalando + GitHub**。ETag + `If-None-Match` → 304、`Cache-Control`、`Deprecation`/`Sunset` 头、OpenAPI-first。
- **Google AIP 保留为参考**：资源命名、`fields` 字段投影、自定义方法 `:verb` 命名（用于 catalog 的 `validate`/`simulate`/`reorder`，可选不做）。
- 不引入 Stripe 日期版本头（`Stripe-Version`）、JSON:API compound document、GraphQL、OData `$filter`。

## 4. 目标契约

### 4.1 命名与共享分派

- 只读操作统一注册为一份 `ReadOp` 表：`op 名称 → 参数类型 → service 函数 → 允许的入口（HTTP/WS/MCP）`。REST 路由、WS `req`、批量读、MCP operation 全部查表分派，删除三处重复 `match`。
- 请求参数只认 camelCase 线上名，保留 snake_case 别名一个版本并在响应/文档标注 deprecated。
- 所有响应 DTO 用 `serde` 结构体（不再手拼 `Value`）；OpenAPI 由同一批结构体生成并纳入契约测试。

### 4.2 错误模型

```json
{
  "error": "invalid_query",
  "type": "invalid_request_error",
  "code": "invalid_query",
  "message": "start_time must be strictly earlier than end_time",
  "param": "start_time",
  "status": 400,
  "requestId": "req_01H...",
  "details": [{ "reason": "must_be_before", "field": "start_time", "message": "..." }]
}
```

- Stripe 错误语义 + AIP-193 `details`；顶层 `error` 字符串与 `message` 保留为兼容别名（现有前端按 `body.error` 字符串解析）。WS `WsErrorPayload` 复用 `code/status/message/details/requestId`。
- 内部错误一律 `500` + 通用 `message`，SQL 原文只进服务端日志，用 `requestId` 关联。
- 统一 `x-request-id` 响应头与日志 span 字段；`Server-Timing` 返回各阶段耗时（DB/缓存/序列化）。
- `429` 带 `Retry-After`；`503` 带 `Retry-After`。

### 4.3 分页

- 默认游标分页（Stripe 风格）：`?limit=50&startingAfter=<id>` → `{ "items": [...], "hasMore": true, "nextCursor": "<id>" }`；列表按 `(created_at, id)` 稳定倒序，`startingAfter` 编码为 keyset 游标（不暴露时间戳时用不透明 token）。
- 聚合/无法按 ID 排序的结果用 `limit` + `pageToken`（不透明）→ `nextPageToken`。
- `total` 默认不计算；`includeTotal=true` 时单独执行有超时上限的 count 并缓存；前端只在导出/管理视图使用。
- 旧 `page`/`page_size`/`total`/`total_pages` 继续工作（内部转成 offset 查询），标记 deprecated；过渡期 ≥ 2 个版本。
- 过滤选项从列表响应中拆出：`GET /api/v1/stats/filter-options`（5 分钟缓存 + ETag）。

### 4.4 缓存与条件请求

- 所有只读 stats/monitoring 响应输出 `ETag`（基于 `catalog revision + 参数 + 数据版本/时间桶`）与 `Cache-Control: private, max-age=...`；支持 `If-None-Match` → `304`。
- Redis 缓存加进程内 singleflight：同 key 并发只计算一次；缓存键前缀升 `v2` 并带 catalog revision。
- WS 推送默认读缓存（`bypass_cache=false`），仅初始快照或显式 `refreshNow` 允许绕过；日志落库信号做 500ms–1s 去抖。

### 4.5 写入

- `POST/PUT/PATCH` 支持 `Idempotency-Key`：键 + 请求体哈希 + 响应快照存 PostgreSQL（或 Redis，持久性要求高时用 PG），24h 内同键同体重放，同键不同体返回 `409 idempotency_conflict`。
- catalog 继续用 `expectedRevision` CAS；`If-Match` 可选。

### 4.6 限流与超时预算

- 每请求预算：批量读总预算 15s，单项默认 8s（可到 20s）；超时返回 `504`（批量中为单项错误）。
- 连接级/事务级 `statement_timeout`：默认 5s，监控重查询 10s；超时映射 `timeout` 错误码。
- 管理面只读/写分桶限流（按 session/subject），响应头 `RateLimit-Limit/Remaining/Reset`，超限 `429`。
- 批量读最大 12 项、并发 4、同参数去重；单请求最多占 4 个 DB 连接。

## 5. 数据密集页面方案（核心专题）

### 5.1 根因

1. **页面级请求放大**：首页 5 个订阅/轮询；监控页 tab 1 个订阅 + 卡片额外 scoped 请求；MCP 视图 1–2 个裸 `fetch`；每次轮询都重新下载完整快照。
2. **WS 缓存旁路**：`evaluate_topic_push` 非首次 `bypass_cache=true`，且每个订阅独立重算（routing 10 条 SQL、cost 8 条串行）。
3. **串行多查询**：单端点内 2–10 条 SQL 顺序执行，无超时、无并发上限。
4. **分页成本**：`COUNT(*)` 全表 + `OFFSET` + 相关 `EXISTS` + 每次重传过滤选项。
5. **没有批量/渐进通道**：只能一个个接口等，最慢的接口卡住整页。

### 5.2 方案 A：批量/复合读 API（一次往返拿整页）

新增 `POST /api/v1/batch:read`（仅管理员会话；只读、无副作用、不可嵌套）。请求/响应模型采用 **Microsoft Graph JSON `$batch`** 的 `requests[] → responses[]` 结构（每项带 `id`、独立 `status`，失败不影响其它项），操作体用本项目的 `op` + `params`：

```json
{
  "requests": [
    { "id": "overview", "op": "stats.overview", "params": { "days": 365 } },
    { "id": "traffic",  "op": "monitoring.traffic", "params": { "range": "24h" } },
    { "id": "recent",   "op": "stats.recentRequests", "params": { "limit": 50 } }
  ],
  "mode": "buffered",
  "deadlineMs": 12000
}
```

`mode=buffered` 返回（每项模拟一次独立 HTTP 响应，`status` 为该项的等价状态码）：

```json
{
  "responses": [
    { "id": "overview", "status": 200, "body": { } },
    { "id": "traffic", "status": 504, "body": { "code": "timeout", "message": "op exceeded 8000ms", "requestId": "req_..." } }
  ],
  "partial": true,
  "requestId": "req_..."
}
```

`mode=stream` 返回 `application/x-ndjson`（NDJSON 为自定义渐进层，非标准规范）：每个 op 完成即写一行 `{"id":...,"status":200,"body":...}`，最后一行 `{"done":true,"partial":false}`。要求 `X-Accel-Buffering: no`；反代缓冲时前端自动退回 buffered。

规则：

- op 白名单 = 4.1 的只读操作注册表（`stats.*`、`monitoring.*`、`billing.*` 只读、`catalog.list/detail/status`、MCP 只读统计）；写操作一律 `403`。
- 服务端 `JoinSet` + `Semaphore(4)` 并发执行；单项 `timeout(8s)`；总 `deadlineMs` 到点后未完成项返回 `timeout` 而不是让请求挂起。
- 同 `(op, params)` 批内去重，共享 singleflight/缓存结果。
- 单项失败不影响其它项（HTTP 200 + 每项独立 `status`/`body`，错误体复用 4.2）；整批参数非法才 400。
- 上限参考 Microsoft Graph `$batch`（20 项）取更保守的 12 项；依赖顺序 `dependsOn` 首版不实现。
- WS 增加 `batch.read` RPC（buffered 语义，复用同一执行器）；不新增推送帧类型，协议版本仍为 1（纯增量）。
- MCP `read.batch` 改为复用同一执行器（保留其 1–4 项限制与策略过滤）。

前端页面配方：

| 页面 | 一次 batch 的 ops |
|---|---|
| 首页 dashboard | `stats.overview`、`stats.leaderboard`、`stats.dailyModels`、`billing.dashboard`、`stats.dailyMcp`（5 个订阅/轮询 → 1 次批量 + 渐进渲染） |
| 监控 · model tab | 当前 tab 对应 `monitoring.*`；切 tab 时 `mode=stream` 预取相邻 tab |
| 监控 · mcp tab | usage：`monitoring/mcp/usage`；performance：`monitoring/mcp/performance` + `monitoring/mcp/forwarding`；cost：`monitoring/mcp/cost` + `monitoring/mcp/sessions` |
| 日志页 | `stats.recentRequests`（游标分页）+ `stats.filter-options`；轮询改为 ETag 条件请求 |
| 详情页 | `stats.recentRequests`（定位项）+ `billing.attempts` |

前端行为：先渲染先到的 op（stream 模式）；未完成项显示骨架；某项超时只降级该卡片；批量失败时回退到原单端点调用。

### 5.3 方案 B：大结果集分片

- 日志/脚本日志/MCP 日志改游标：`limit`（默认 50，最大 200）+ `pageToken`；返回 `nextPageToken`、`hasMore`。
- 导出/审计需要大结果集时用流式响应（NDJSON），服务端每 500 行一帧，连接超时与背压受控；不再允许 `pageSize=100` 深 `OFFSET` 轮询。
- 去掉轮询路径的 `COUNT(*)`；总数按需计算并缓存。

### 5.4 方案 C：后端查询与缓存修复

1. **WS 缓存修复**：`evaluate_topic_push` 默认走缓存；`LogsPersisted` 信号对 stats 主题去抖 500ms–1s；同一主题多订阅共享一次评估（按 `topic + params` 合并 singleflight）；`min_interval` 内只标 dirty。
2. **监控多查询并发**：`routing.rs`/`cost.rs`/`performance.rs`/`scripts.rs` 内独立 SQL 用 `try_join!` 或 `JoinSet` 并发（上限 4），或合并为单条 CTE；以 `EXPLAIN (ANALYZE, BUFFERS)` 对比后再定。
3. **动态 SQL**：用 `QueryBuilder` 只拼实际提供的谓词，去掉 `($n IS NULL OR ...)`；status 用生成列 `outcome`（`success`/`error`）并建索引；新增组合索引按真实查询形态评估：`(project_id, model_type, created_at DESC, id DESC)`、`(provider_id, status_code, created_at DESC, id DESC)`、`(model_type, created_at DESC, id DESC)`。
4. **`has_retries` 去相关子查询**：先取当前页 `request_uid` 集合，再一条 `= ANY($1)` 查询取兄弟尝试；或落库时写布尔列。
5. **过滤选项拆分**：`filter-options` 独立端点（catalog 内存快照生成 + 缓存 + ETag）。
6. **超时**：事务内 `SET LOCAL statement_timeout`；池连接参数可配；慢查询 `warn` 日志带 `requestId`。
7. **Redis 可选**：无 Redis 时进程内缓存/singleflight 仍生效。

## 6. 分阶段实施

| 阶段 | 内容 | 主要文件 | 验收 |
|---|---|---|---|
| **P0 基线** | 用 `seed-demo --days 180` 固定数据；记录首页/监控/日志的请求数、p50/p95、响应字节、DB 查询数；给新端点补 OpenAPI 条目与契约 fixture | `scripts/bench/`、`src/mcp/spec` | 基线 JSON 入库；现有契约测试全绿 |
| **P1 错误/超时/观测** | RFC 9457 错误 + `requestId` + `details`（保留 `error` 别名）；屏蔽 SQL 原文；`statement_timeout`；`Server-Timing`；慢查询日志；`429`/`Retry-After` 框架 | `src/service/api_error.rs`、`src/web/mod.rs`、`src/db/pool.rs` | 任何错误响应含 `code/requestId` 且不含 SQL；超时映射正确；旧前端无需改动 |
| **P2 缓存与 WS 扇出** | singleflight；WS 非首次走缓存；信号去抖；ETag/304 + `Cache-Control`；缓存键带 catalog revision | `src/web/ws_api/*`、`src/service/stats/common.rs`、`src/web/stats_api.rs` | 同数据 5 个订阅只触发 1 次计算；缓存命中 ≥ 90%；304 生效 |
| **P3 批量读 API** | `POST /api/v1/batch:read`（buffered + NDJSON stream）；`ReadOp` 注册表；WS `batch.read`；MCP `read.batch` 复用；单项超时/部分成功/去重/并发 4 | 新增 `src/service/read_ops.rs`、`src/web/batch_api.rs`、`src/web/ws_api/dispatcher.rs` | 5 个 op 一次往返；最慢 op 超时不影响其它项；越权/写 op 被拒；契约测试覆盖 |
| **P4 前端接入** | 首页 5 订阅 → 1 batch + 渐进渲染；MCP 视图改走批量/transportRpc；卡片 scoped 请求去重；保留单端点回退 | `frontend/src/features/dashboard/*`、`monitoring/*`、`lib/transport.ts` | 首屏往返 5→1；慢卡片不阻塞其它卡片；回退可用 |
| **P5 分页与 SQL** | 游标分页（recent-requests / script-logs / mcp-recent-requests）；默认不算 total；filter-options 拆分；动态谓词 + 生成列 + 索引；`has_retries` 重写；监控查询并发/合并 | `src/db/recent.rs`、`src/web/script_logs_api.rs`、`migrations/*`、`src/monitoring_db/*` | 深分页 p95 不随页数增长；轮询无 `COUNT(*)`；`EXPLAIN` 命中索引；180d 数据下监控 p95 达标 |
| **P6 写幂等/限流/版本** | `Idempotency-Key`（PG 落库重放）；限流桶 + 响应头；`Deprecation`/`Sunset` 与文档；OpenAPI 全量生成；移除 snake_case 别名（下个版本） | `src/web/catalog_api.rs`、`src/mcp_gateway/admin_api.rs`、新增 middleware | 同键重放返回同结果；限流生效；OpenAPI 与实现一致 |

每阶段独立 PR、可回退；P1/P2 不改前端；P3 只新增；P4 开始切换；P5 保留旧分页参数；P6 最后收口。

## 7. 量化验收指标（180 天 seed 数据，单机）

- 首页首屏 API 往返：**5+ → 1**（batch）；监控 tab 切换：**1**（batch/stream）；MCP 视图：**2 → 1**。
- 批量读 5 项：热缓存 p95 < 300ms，冷缓存 p95 < 1.5s；单项超时 8s 内必返回（不再挂起）。
- 每次首页刷新 DB 查询数下降 ≥ 60%；WS 推送缓存命中 ≥ 90%；`request_logs` 轮询路径无 `COUNT(*)`。
- 日志页翻页（第 100 页）p95 与第 1 页差 < 20%。
- 兼容性：旧 REST 路径、旧 WS 帧、MCP 契约测试全部通过；新增响应字段均为增量。
- 安全：错误响应零 SQL 文本；写接口幂等重放测试通过；429 带 `Retry-After`。

## 8. 风险与回滚

- **批量放大负载**：仅管理员会话、op 白名单、并发 4、总预算 15s、限流；批量内部与单端点共享缓存与 singleflight。
- **NDJSON 被反代缓冲**：文档要求 `X-Accel-Buffering: no`；前端检测首帧超时后降级 buffered/单端点。
- **游标迁移**：旧 `page/page_size` 保留 ≥ 2 个版本；前端按 URL 参数切换。
- **索引迁移**：新索引 `CREATE INDEX CONCURRENTLY` 走独立迁移；先在临时库 `EXPLAIN` 对比；只增不删。
- **Redis 不可用**：singleflight 与进程内缓存在无 Redis 时生效，行为不降级为报错。

## 9. 待拍板

1. 批量端点路径用 `/api/v1/batch:read` 还是 `/api/v1/stats/batch`（AIP 自定义方法风格 vs 简单路径）。
2. `mode=stream` 是否作为前端默认；若默认，反代文档需同步更新。
3. 批量上限 12 项 / 并发 4 是否合适（可配置到 `[server]`）。
4. 是否接受默认不返回 `total`（日志页显示改为 `hasMore` + 按需 total）。
5. `Idempotency-Key` 存储用 PostgreSQL 还是 Redis（持久性 vs 成本）。

# Linguist 管理 MCP 体验优化计划（Code Mode 优先）

状态：调研完成，待评审实施。目标不是新增工具或入口，而是在现有 `/mcp` 的 `search` / `execute` 两个工具内，把 Cloudflare Code Mode MCP 的核心体验补齐：**发现便宜、错误可自纠、结果可读、复杂任务一次脚本完成**。

## 1. 结论摘要

Pi 历史会话（2026-12-09 ~ 2026-12-27，21 个实际调用过 Linguist MCP 的会话）共 410 次工具调用：`search` 143 次、`execute` 267 次（typed `op` 154 次、Code Mode `code` 113 次）。其中有 **73 次失败/错误结果（17.8%）**，且大量调用消耗在发现与试错上：

- **48/143 次 `search` 返回空（33.6%）**，`search` 后紧跟 `search` 的比例高达 75/143（52%）。
- 73 次错误中，**`execution_failed` 29 次、`invalid_operation` 19 次、`result_too_large` 8 次**，三者占 77%；另有传输错误 7 次（ECONNRESET 6、HTTP 525 1）。
- **46/73 次错误后的下一次调用就成功**，说明多数失败不是能力缺失，而是错误反馈没有给出可修正的信息 / 入参约定不一致；有 13 段连续失败链。
- 单会话最长 112 次 MCP 调用；常见流程被拆成大量 round-trip（例如同一条 `listProviders` 因入参形状错误连错 4 次后才改为 `{query:{...}}`）。

对照 Cloudflare 官方 `cloudflare/agents` 中的 Code Mode MCP 实现（`packages/codemode`、`examples/codemode-mcp`、`examples/codemode-mcp-openapi`），差距集中在五点：

1. **错误被吞掉**：JS 异常、参数校验原因、HTTP 响应体、console 日志、行号全被折叠成 `execution_failed` / `invalid_operation` 的固定文案。
2. **发现能力弱**：按“所有词 AND 子串”匹配极少数关键词字段，`detail` 只对精确命中生效，空结果只剩 5 个泛化建议词。
3. **入参约定分裂**：typed op 用扁平 `args`，catalog route 又要求 `{query, body}` 包装；`view/fields` 对 catalog route 直接拒绝；不支持 `fields` 反而引发连续重试。
4. **Code Mode 与 Cloudflare 形态不一致**：`search` 里注入的是同步全局 `spec`，`execute` 里既没有 `spec` 也没有 `codemode.*`，模型按 Cloudflare 习惯写 `linguist.spec()` / `linguist.request(op, args)` / 在 execute 中访问 `spec`，全部报错且看不到原因。
5. **结果超限是硬失败**：typed 8 KiB 预算一超就直接丢数据返回 `result_too_large`，没有 Cloudflare 式的“结构化裁剪、保持 JSON 形状、标记省略内容”。

优化按 P0→P1→P2 分批落地，预计先在错误可自纠、搜索、参数统一、结果裁剪四项上消除历史上约 80% 的无效 round-trip。

## 2. 历史调用取证

### 2.1 数据与方法

- 扫描 `C:\Users\preca\.pi\agent\sessions\**\*.jsonl`，解析 `toolCall` 与 `toolResult`（按 `toolCallId` 配对），只统计 `mcp__Linguist__search` / `mcp__Linguist__execute` 的真实调用；分析所用的临时提取文件已删除，不包含凭据。
- 覆盖 21 个会话、410 次调用；日期跨服务端多次迭代（`docs/mcp-operation-upgrade.md` 之前与之后都存在），但近期（12-23 ~ 12-27）会话仍复现下面 P0 问题，说明并非全部是旧版本残留。
- 抽样会话里有明文 API Key 写入调用，本计划只保留脱敏后的调用形态与结论。

### 2.2 量化基线

| 指标 | 数值 | 说明 |
|---|---:|---|
| 实际调用 Linguist MCP 的会话 | 21 | 跨多个项目目录 |
| 总调用数 | 410 | search 143 / execute 267 |
| typed `op` / Code Mode `code` | 154 / 113 | `execute` 内部占比 58% / 42% |
| 错误调用 | 73（17.8%） | search 14 / execute 60 |
| `search` 空结果 | 48/143（33.6%） | 多词查询几乎全部落空 |
| `search` 后立即再 `search` | 75/143（52.4%） | 发现摩擦的直接证据 |
| 错误后下一次调用成功 | 46/73（63%） | 反馈不足导致纯浪费 |
| 连续失败 ≥2 的片段 | 13 段 | 典型为同参重试或猜参数 |
| 传输层失败 | 7 | ECONNRESET 6、HTTP 525 1 |
| 单会话最大调用数 | 112 | 11-12 的长流程 |
| 调用耗时 p50 / p90 / max | 385ms / 2.2s / 21.5s | 含宿主到服务端网络 |
| 结果字符数 p50 / p90 / max | 293 / 2947 / 20686 | 主要受 8KB/64KB 预算约束 |

错误分类（按主错误码去重计一次）：

| 错误类别 | 次数 | 占比 | 典型表现 |
|---|---:|---:|---|
| `execution_failed` | 29 | 40% | 真实 JS/参数/HTTP 错误被隐藏，固定提示“verify the code” |
| `invalid_operation` | 19 | 26% | 入参形状错、`fields` 不支持、op 名相近但不存在，固定提示“invalid or unavailable” |
| `result_too_large` | 8 | 11% | 8KB 硬失败或 40k 字符截断，无结构化裁剪 |
| 传输错误 | 7 | 10% | `ECONNRESET` / `MCP HTTP request failed with status 525` 裸文本 |
| 客户端 schema 校验失败 | 3 | 4% | `search` 同时传 `code` 与 `q`/`limit` |
| `invalid_query` / `invalid_payload` / `invalid_search` / `api_call_limit_exceeded` | 6 | 8% | 参数或限额错误，原因同样常被压缩 |
| 其他 | 1 | 1% | `TypeError: cannot convert 'null' or 'undefined'` 原样透出 |

### 2.3 典型失败链（均为历史会话实录的脱敏摘要）

**A. catalog 入参形状分裂，连续 4 次同因失败**

```
execute {op:"listProviders", args:{q:"Deepseek", pageSize:100}}   -> invalid_operation（固定文案）
execute {op:"listProviders", args:{q:"Nijika",  pageSize:100}}   -> invalid_operation
execute {op:"listProviders", args:{q:"CCTQ",    pageSize:100}}   -> invalid_operation
search  {q:"listProviders", detail:true}                          -> 才看到 arguments:"query?: object"
execute {op:"listProviders", args:{query:{q:"Deepseek",...}}}     -> ok
```

同一条 `listProviders` 需要 `{query:{q,pageSize}}`，而 `logs.recent` 等 typed op 是扁平 `{status,limit}`。模型把两套约定混用，又在 `logs.recent` 上反向包了一层 `{query:{...}}` 导致 `invalid_operation`。

**B. 不支持 `fields` 反而没有说明，触发多次大结果重试**

```
execute {op:"listProviderModels", args:{query:{q:"gpt-6", pageSize:100}}}
  -> result_too_large
execute {op:"listProviderModels", fields:[...], args:{query:{...}}}
  -> invalid_operation（真实原因“catalog API operations do not support view or fields”被丢弃）
execute {op:"listProviderModels", args:{query:{q:"gpt-6-luna", pageSize:20}}} -> ok
```

**C. Code Mode 吞掉真实 JS 异常，模型只能盲猜签名**

```
execute {code:"async () => Promise.all(ids.map(id => linguist.request({ path:'/api/v1/catalog/project-models/detail', query:{id} })))"}
  -> execution_failed（实际是 serde 报 missing field `method`）
execute {code:"async () => linguist.request('.../detail', {id:'cml_...'})"}
  -> execution_failed（linguist.request 不接受位置参数）
```

类似地，模型按 Cloudflare 习惯写 `linguist.request('mcp.logs.recent', {limit:20})`、`await linguist.spec()`、`search({code:"const spec = await linguist.spec(); ..."})`，全部落入固定 `execution_failed`，没有任何行号、错误名或 console 输出。

**D. 搜索多词 AND，`detail` 失效**

```
search {q:"getProvidersDetail updateProviders", detail:true} -> operations: []（空）
```

`discover_operations` 对 catalog route 要求 `terms.iter().all(|t| haystack.contains(t))`，且 `route.discovery(detail && score == 0)` 让非精确命中的 `detail:true` 被忽略；typed op 的关键词字段也很少。历史里 48 次空查询多为 `provider credentials api key base url`、`list routes project models`、`createRoutes updateRoutes deleteRoutes` 这类自然多词描述。

**E. typed 结果超限直接丢弃**

```
execute {op:"core.runtime"} -> result_too_large（8KB 上限，无 preview、无字段提示）
execute {op:"listProviderModels", args:{query:{pageSize:100}}} -> result_too_large
execute {op:"getProvidersDetail", args:{query:{id:"prv_..."}}} -> result_too_large
```

`MAX_TYPED_RESULT_BYTES = 8*1024` 且 `bounded_json_text` 一旦超限就回退到 `result_too_large_envelope()`；Code Mode 路径的 `truncate_text_with_budget` 则把整个 `data` 替换为带 preview 的错误对象。

**F. 传输层错误裸奔**

同一会话出现 6 次 `ECONNRESET: The socket connection was closed unexpectedly...`，另一会话写入脚本时遇到 `MCP HTTP request failed with status 525`，没有 `retryable`、`requestId` 或可执行的下一步提示。

## 3. 参照：Cloudflare Code Mode MCP 的设计原则

调研对象（临时 clone 自 `github.com/cloudflare/agents`，已删除）：`packages/codemode`（`mcp.ts`、`truncate.ts`、`normalize.ts`、`runtime.ts`，`docs/codemode/index.md`、`runtime.md`、`connectors.md`）、`examples/codemode-mcp`、`examples/codemode-mcp-openapi`。

| Cloudflare 做法 | 具体实现 | Linguist 应对齐的点 |
|---|---|---|
| 代码优先的工具面 | `openApiMcpServer` 只注册 `search({code})` / `execute({code})`；`codeMcpServer` 把上游工具变成 JS 方法 | 保留现有 `search`/`execute` 两工具，不新增端点；把“组合、过滤、循环、翻页”留在一次 `execute({code})` 里 |
| 发现发生在沙箱内 | `codemode.spec()` 返回 `$ref` 已解析的 OpenAPI；新 runtime 提供 `codemode.search/describe/step/run`，结果进入正在运行的代码，不进入上下文 | 在 `search` 和 `execute` 中都提供 `codemode.spec()/search()/describe()/request()`（或等价 `linguist.*`），避免 52% 的 search→search round-trip |
| 按需提供类型与示例 | 工具描述内嵌 `OpenApiSpec`/`RequestOptions` TypeScript 声明和数段可运行示例；`describe` 按目标返回 TS 文档 | 工具描述从“一句话”升级为固定 TS 声明 + 典型配方（ catalog CRUD、日志调查、写后校验）；不在每轮注入全量 schema |
| 认证与 secrets 留在宿主 | 沙箱内 `codemode.request()` 是 RPC，Host 侧注入 token、baseUrl、headers；沙箱无网络 | 保持 Linguist 现有 `linguist.request` 宿主分发与脱敏边界；任何新增 helper 不得绕过同一 `McpAccessPolicy` |
| 真实错误回传 | sandbox 抛错时返回 `Error: ${formatError(error)}` 且 `isError: true`；console 日志与错误共享同一输出预算 | 透出安全化后的 JS 错误类型/消息/行号、失败请求的 HTTP 状态与脱敏 body、console、receipts；禁止泄露密钥 |
| 结构化截断 | `truncateResult` 在 ~24k 字符预算内按“最大字段先裁”保持 JSON 形状，字符串/数组/对象插入 `--- TRUNCATED ---` 标记；结果仍是合法 JSON | 替换“整份丢弃为 result_too_large”；typed 与 code 路径统一裁剪器，附 `meta.truncated/originalChars/hint` |
| 结果解包一致性 | `unwrapMcpResult`：`isError` 抛异常，`structuredContent` 优先，纯文本尝试 JSON.parse | `linguist.request` 成功返回解析后的 body；`throwOnError:false` 时成功/失败都返回统一 `{ok,status,data|error}`，不再“成功裸 body、失败 envelope” |
| 运行时可持久/可审批（新 runtime） | Durable Object 记录调用日志，支持 `requiresApproval` 暂停/重放、`revert` 回滚、`addSnippet` 复用、deterministic `step` | 单次本地 MCP 调用可先借鉴 **snippets/recipes 与调用回执**；写入审批/回滚如需要，作为独立后续设计，不在本轮放宽写权限 |
| 检索排序 | 名称规范化拆词（camelCase/snake_case/点号），字段权重 path 12 / method 10 / connector 8 / description 5，精确/前缀/短语加分，上限 + `truncated` 标记 | 用确定性加权分词匹配替换 AND 子串；索引覆盖 id、path、summary、参数名、keywords、中文别名；返回 `total/hasMore/truncated` |
| 代码规范化 | `normalizeCode` 处理 markdown 代码块、首尾空白等模型常见格式 | 现有 `parse_wrapped_script` 兼容箭头函数/语句块，再补 markdown 包裹归一化与准确行号映射 |

不照搬的部分：Workers/Durable Object 隔离设施（Linguist 已有独立 Boa worker + 限额）、TypeScript 类型全量生成（Rust 侧有静态注册表，只按需输出片段）、向量检索/额外模型调用（确定性索引足够）、新的 MCP 工具名或第二个入口（现有 `docs/backend-restructure-mcp-plan.md` 已确定端点与工具不变）。

## 4. 根因定位（对应当前源码）

| 问题 | 位置 | 现状 |
|---|---|---|
| 搜索空结果率高 | `src/mcp/operations/discover.rs` | typed op 仅匹配 `id/summary/keywords`；catalog route 要求全部 term 出现；无词形/前缀/OR 评分；`suggestions` 固定 5 个领域词；`detail` 只对 catalog `score==0` 生效 |
| 入参约定分裂 | `src/mcp/operations/execute.rs`、`operations/catalog_api.rs` | typed op 用扁平 `args`；catalog route 只接受 `{query?, body?}`；`execute_operation` 对 catalog route 直接 `bail!("...do not support view or fields")` |
| 真实错误被吞 | `src/mcp/tools/execution.rs` | `stable_sandbox_error` 只返回固定 code 与固定文案；`typed_operation_envelope` 把 `Execution(_error)` 折叠为固定 `invalid_operation`；非 catalog 业务失败映射为通用 `operation_failed` 文案；`run_code_tool` 错误路径丢 console |
| JS 异常无诊断 | `src/mcp/sandbox.rs` | `execute_sandbox_job` 对 parse/eval/promise rejection 仅 `anyhow!("JS evaluation error: ...")` 等，外层不保留详情；wrapper 注入增加行号偏移未还原；execute 模式无 console 回传 |
| Code Mode API 弱 | `src/mcp/sandbox.rs` | search 只注入同步全局 `spec`；execute 只注入 `linguist.request({method,path,query,body})`；无 `linguist.op/search/describe`、`codemode.*`；`request` 错误只有 `HTTP {status}: {body}` 且被折叠 |
| 结果超限硬失败 | `src/mcp/tools/output.rs` | `MAX_TYPED_RESULT_BYTES=8KiB`，超限直接 `result_too_large_envelope()`；`truncate_text_with_budget` 丢 `data` 只留 preview；`tool_result` 同时序列化 text+structuredContent 双份计入预算 |
| 工具说明过短/易混 | `src/mcp/tools/definitions.rs`、`src/mcp/protocol.rs` | `search`/`execute` 描述只有一两句话，无类型声明与示例；`anyOf` 同时允许 `q`/`code`、`op`/`code`，但混合时只报 schema 错误；`initialize.instructions` 偏重列举 typed op |
| 传输错误未分类 | `src/mcp/protocol.rs` 及宿主链路 | 525/ECONNRESET 以原始文本或非结构化错误出现，无 `retryable`/关联 ID |
| 缺少调用观测 | `src/mcp/tools/execution.rs` 日志 + 管理端 | 已有 `info!` 日志（tool/op/duration/truncated/is_error），但无按错误码/空搜索率/结果大小聚合，也无管理端展示 |

## 5. 优化目标与验收指标

以当前版本重新跑 `scripts/bench/mcp`（并补充第 8 节的历史场景用例）测基线，目标：

| 指标 | 历史基线 | 目标 |
|---|---:|---:|
| 工具调用错误率 | 17.8% | ≤ 5% |
| `search` 空结果率 | 33.6% | ≤ 10% |
| 相邻 `search→search` 比例 | 52.4% | ≤ 20% |
| `result_too_large` 占调用 | 2.0% | ≤ 0.5%，且无静默丢数据 |
| 有可执行信息的错误占比（含字段/允许值/示例/行号/HTTP body） | 估 <20% | ≥ 95% |
| 常见读单任务调用数（发现+执行） | 常见 2~5 | 1~2 |
| 写入前校验+更新+回读任务调用数 | 4~8 | ≤ 2（一次 `execute({code})`） |
| 单次普通读传输大小 p90 | 2947 字符 | ≤ 2 KB（显式分页/投影） |
| typed/search 服务端 p95 耗时 | p90 2.2s | ≤ 1.5s（不含宿主网络） |
| 同任务基准 token 消耗 | 基线 A | 下降 ≥ 30% |

## 6. 优化方案

### P0：止血——错误可自纠、搜索可用、参数统一、结果不丢

#### P0.1 错误契约增强（最高优先级）

统一 `{ok:false,error:{...}}`，保留已有稳定 code，新增安全化的可操作字段：

```json
{
  "ok": false,
  "error": {
    "code": "invalid_arguments",
    "message": "Unknown arguments: q, pageSize. listProviders accepts {query?:{q,page,pageSize,enabled}}",
    "field": "args",
    "expected": {"query": {"q": "string?"}},
    "received": {"q": "Deepseek", "pageSize": 100},
    "example": {"op":"listProviders","args":{"query":{"q":"Deepseek","pageSize":100}}},
    "suggestions": [{"op":"listProviders","reason":"exact"}],
    "retryable": false
  },
  "receipts": {"items": []}
}
```

- **typed op**：`typed_operation_envelope` 不再丢弃 `TypedOperationFailure::Execution` 的错误文本。对 `execute_operation` 中 `bail!` 的来源分类为 `unknown_operation` / `operation_not_permitted` / `invalid_arguments` / `unsupported_view_or_fields`，保留安全文案与最近似 op 建议（编辑距离 + token 子集，最多 3 条）。
- **catalog route**：保留现有 `error.status/body`，并补充参数校验失败时的期望结构（从 `CatalogOperation.spec` 的 `parameters`/`requestBody` 摘要生成，≤500 字符）。
- **Code Mode**：`stable_sandbox_error` 返回结构体而非静态 code+固定文案。透出：
  - JS 异常类型与消息（`SyntaxError`/`ReferenceError`/`TypeError`），并给出用户代码相对行号/列号；
  - `linguist.request` 参数反序列化错误（例如 `missing field 'method'`）与允许字段列表；
  - 失败请求的 `method/path/status` 及脱敏后的 body（复用 `redact_sensitive_fields`）；
  - 失败路径的 `console` 输出（与成功路径共享 8KB console 预算）；
  - `receipts.items` 中每次调用的 outcome/status，`unknown` 写入明确提示“先回读确认再重试”。
- **安全边界**：所有透出文本先经统一 `sanitize_error`（剔除 apiKey/Authorization/token/脚本正文中的密钥样式字符串），并加针对历史 secret 形态的单测；`redact_secrets` 关闭时也不得在 JS 错误里回显请求体中的密钥（错误来自 HTTP body 时走同样脱敏）。
- **传输错误**：宿主/代理返回 502/503/504/525、连接重置、超时时，输出 `code:"transport_unavailable"`, `retryable:true`, `requestId`, 建议“读操作可重试；写操作先回读”。仅对明显幂等的 GET 类可加一次服务端有界重试（默认关闭，用配置项控制），避免重复写。

验收：单测覆盖每一种 code、secret 脱敏、JS 行号映射、receipts unknown 文案；用历史 A/B/C 例子验证一次错误即可让模型改对。

#### P0.2 搜索重写（确定性加权检索）

- 输入预处理：`camelCase`/`snake_case`/点号/连字符拆词，小写化；保留中文整词匹配；查询按 token 打分而非全部 AND。
- 文档索引来源：
  - typed op：`id`、`summary`、`keywords`、`arguments` 参数名、`example`；
  - catalog route：`operationId`、path、HTTP method、summary、tag、query/body 参数名与描述（从 resolved spec 静态抽取，启动时或 `OnceLock` 缓存，不每次克隆）。
- 权重参考 Cloudflare：精确 id 100、id 前缀 60、path 命中 25、参数名命中 20、摘要/tag 12、keywords/别名 8；多 token 取和并对全 token 命中给 1.3x 加成；无命中 token 不直接归零。
- `detail:true` 对**所有命中**返回紧凑参数契约：typed op 给 `arguments/example`；catalog route 给 `queryParameters`（名称/类型/必填/默认/描述）与 `bodySchema` 顶层属性（过深时截断），不再只在 `score==0` 时给。
- 返回 `total`、`hasMore`、`truncated`，把 `limit` 上限从 5 提到 10（默认 5）；空结果返回**近似 op 候选**（最多 5 个，带一行 summary 与最接近的域）而不是 5 个固定词。
- 典型配方写进结果：命中 `list*` / `get*Detail` / `update*` 时，附上“查询用 `{op,args:{query}}`；更新先 detail 取 revision 再带 expectedRevision”的一行 hint。
- 对中文/英文别名继续保留并补充历史里高频但未命中的别名（如 “provider credentials api key base url” → `getProvidersDetail`/`updateProviders`；“logs recent request failures provider” → `logs.recent`）。

#### P0.3 统一 `execute` 入参约定 + 支持投影

- **统一扁平参数**：优先让 catalog route 也接受直接平铺的 query 参数（`{op:"listProviders", args:{q,pageSize}}`）和 `body`（`{op:"updateRoutes", args:{id,name,...}}` 或 `{args:{body:{...}}}` 二选一均可），内部归一化为 `{query,body}`。同时保留现存的 `{query,body}` 包装（向后兼容），并在错误信息中给出唯一推荐写法。
  - typed op 继续扁平 `args`；为防再次混用，对明显多包一层的 `{query:{...}}` 给出自动解包或明确提示“logs.recent takes flat args, not args.query”。
- **`fields`/`view` 支持 catalog route**：在 `execute_operation` 的 catalog 分支实现白名单字段投影（支持 `items.slug` 这类点路径、视图 `summary` 去掉 scripts/code/时间序列等重字段）。未知字段报错并列出允许字段。
- **`op` 别名与 Did-you-mean**：建立 `snake_case`/小写/去复数/旧 operationId 到标准 op 的别名表；对未知 op 用编辑距离返回最近 3 个标准 ID（例如 `listProjectModel` → `listProjectModels`）。
- **工具 schema 收敛**：`search` 推荐只传 `q`（或只传 `code` 查询 spec，见 P1），`execute` 只接受 `{op,...}` 或 `{code}`。当同时出现互斥参数时，在工具层返回带示例的明确错误，而不是依赖宿主 JSON Schema 的 `anyOf/not` 报错（历史有 3 次 schema 校验失败，客户端文案对模型不友好）。`tools/list` 的 description 增加 3 条高频完整示例（health、listProviders、logs.recent）。

#### P0.4 结构化结果裁剪

把 Cloudflare `truncateResult` 的算法移植为 Rust（`src/mcp/tools/output.rs` + 新 `src/mcp/tools/truncate.rs`）：

- 预算按 token 估算可配置（例如默认 24k 字符 ≈ 6k tokens 的单份结果预算），不再对 typed 结果硬性 8KiB 失败；保留配置 `max_output_chars` 与一个硬安全上限。
- 超限时按“最大字段先裁、数组从尾部丢并插入省略计数、对象丢弃最大可选值并在末尾记录省略键、字符串截断加 `--- TRUNCATED ---` 标记”保持 JSON 形状与类型；输出仍通过 `structuredContent` 校验。
- `tool_result` 不再让 text + structuredContent 双份内容争抢同一个硬预算：预算按单份逻辑结果计，序列化校验只做溢出保护；若客户端不支持 structuredContent，文本本身就是紧凑 JSON。
- 结果附加 `meta: {truncated, originalChars, hasMore, nextPage?, coverage?}`；分页接口保留 `hasNext`，并在截断时提示可用 `fields` 或 `pageSize`。
- 大详情类接口（`get*Detail`、`listProviderModels`）默认省略重字段（`scripts[].code`、长 `derived*`、序列图数组），通过 `fields` 或 `include=scripts` 显式获取；写操作所需字段仍完整可用于构造更新体。
- Code Mode 失败不再把成功部分替换成 preview 错误：保留已收集的 `console`、已完成调用回执与最后返回值（如有），错误对象与部分数据同级返回。

验收：单测覆盖深层嵌套、长数组、Unicode 截断、超小预算回退；用历史 `core.runtime` / `listProviderModels pageSize=100` / `getProvidersDetail` 的输出样本验证首次调用即可得到可读结果。

### P1：Code Mode 对齐 Cloudflare（消除发现与脚本 round-trip）

#### P1.1 沙箱内统一 `codemode.*` API

在 `search` 与 `execute` 两种沙箱中都注入同一套只读发现与受控请求能力（保持 `spec` 全局与现有 `linguist.request` 兼容）：

```ts
declare const codemode: {
  /** 当前策略过滤后的 OpenAPI 3.1，$ref 已解析；按需返回，避免每次全量注入 */
  spec(): Promise<OpenApiSpec>;
  /** 与工具 search 同一套加权检索，返回结果直接进入代码 */
  search(query: string, opts?: { detail?: boolean; limit?: number }): Promise<SearchResult>;
  /** 取一个 op 的紧凑 schema 与示例；等价于 search 精确命中 */
  describe(op: string): Promise<OperationDoc | undefined>;
  /** 与 execute 相同的宿主侧内部请求（仅 method,path,query,body,throwOnError） */
  request(options: RequestOptions): Promise<unknown>;
};

// execute 中额外提供
declare const linguist: {
  request(options: RequestOptions): Promise<unknown>;
  /** 直接按稳定 op 执行，内部复用 typed/catalog 分发，不再要求自己拼 path */
  op(op: string, args?: Record<string, unknown>, opts?: { throwOnError?: boolean }): Promise<unknown>;
};
```

- 实现上 `spec()` / `search()` / `describe()` 桥接回宿主同步函数（Boa native closure + cached static index），不要每次 `clone()` 整个 filtered spec 再 `JsValue::from_json`；仅在脚本实际调用 `codemode.spec()` 时序列化所需部分。
- `linguist.request` 支持字符串简写 `linguist.op("mcp.logs.recent", {limit:5})` 的推荐形态；位置参数误用返回明确 JS TypeError（带期望签名），不再落入 `execution_failed`。
- `codemode.request` 与 `linguist.request` 共享 `throwOnError` 语义：成功返回解析后的数据；失败默认抛带 `status/body/requestId` 的 Error；`throwOnError:false` 则统一返回 `{ok:true,status,data}` / `{ok:false,status,error}`。
- `search({code})` 的 TypeScript 契约与示例写进 `tools/list` 描述（对齐 Cloudflare 的 `SEARCH_TYPES` / `REQUEST_TYPES`），明确 `codemode.spec()` 是异步、`spec` 仍可用作兼容别名；`execute({code})` 同样附 `codemode` 与 `linguist` 声明及 2~3 个完整配方示例（并行读多个实体、先 search 再 request、写入前 validate）。

#### P1.2 沙箱执行与诊断增强

- 对 wrapper 注入行号做偏移修正，错误包含 `line:col` 与源码片段摘录（≤200 字符）。
- 归一化模型代码：剥离 markdown ```js/ts/tsx 代码围栏、`export default async () =>` 等包装；保留现有 TS 注解剥离 fallback。
- `Promise` 拒绝值若为 Error 对象，输出 `name: message` 与安全栈顶若干行（仅用户脚本帧）；若为对象，JSON 安全序列化并截断。
- 超时/CPU/内存/调用次数超限分别返回独立 code（`timeout`/`cpu_limit_exceeded`/`memory_limit_exceeded`/`api_call_limit_exceeded`），并说明剩余预算与已完成调用回执，不再全部归为 `execution_failed`。
- `console.log` 在失败时也回传，且不改变外层 envelope 的 `ok/data` 结构（放在 `console` 字段或 `data.logs`，成功失败一致）。

#### P1.3 写操作体验（不放宽权限）

- 写入配方固化到工具说明与 `search` hint：`get*Detail` 取 `revision` → `update*` 带 `expectedRevision` → 回读校验；脚本写前 `POST /api/v1/catalog/scripts/validate`（或 `linguist.op("validateCatalogScripts",...)`）。
- `expectedRevision` 冲突错误给出当前 revision 与“重新读取后再更新”的提示，但服务端不自动覆盖重写。
- 保持 receipts 的 `committed/unknown` 语义；失败错误中直接带最近一次请求的 method/path/status 与 outcome，减少“inspect any request receipts”这类空提示。
- 不新增审批/回滚持久化运行时；若后续需要人工确认写操作，再单独设计（参考 Cloudflare runtime 的 `requiresApproval/pending/approve/reject` 与 replay，但需要额外的会话存储）。

### P2：任务级效率、可观测性与管理端体验

1. **任务型只读 op（复用现有服务）**：按旧计划与历史高频场景固化 `logs.investigate`（最近错误+重试链+根请求去重）与 `billing.compare`（按币种/期限有界聚合）；提供有界 `read.batch`（最多 4 个独立只读 op，并发 ≤2，各项独立成败）。不追求通用 DSL。
2. **调用观测与仪表**：
   - 服务端结构化指标：按工具/op/错误码/是否截断/是否空搜索/结果字节/沙箱耗时/内部调用数聚合；
   - 管理端 MCP 设置页展示：最近 24h 调用曲线、错误码 Top、空搜索率、`result_too_large` 比率、平均 round-trip/结果大小、Token 最近使用来源；增加“复制宿主配置/示例提示词”的 Quick Connect 片段（只展示已脱敏 token 与插件配置）。
   - 日志不记录参数正文与密钥，只记 op、query 的哈希/前 64 字符白名单与结果统计。
3. **传输健壮性**：明确 525/ECONNRESET 的来源（Cloudflare 代理 TLS 握手失败也可能返回 525，服务端无法完全消除）；给出客户端可重试分类与 `Retry-After`；对 code 模式内部并发请求设总预算并避免同时打满上游；健康检查链路可区分代理层与进程层。
4. **可复用配方（Snippets）**：在 `search`/`describe` 结果里展示 3~5 个内置只读配方（如“列出某 provider 的模型并投影字段”“查最近失败请求的计费尝试”），可通过 `codemode.run("recipe-name", args)` 执行；只读、内置、不可由模型写入，避免持久化状态与权限扩展。
5. **基准与回归**：扩展 `scripts/bench/mtasks.json` 加入从 Pi 历史提取的自然语言任务（多词搜索、catalog 列表投影、详情大结果、JS 参数错误自纠、写前校验+更新+回读），用 `record.py` 记录调用数、错误数、token 与结果大小；把 P0 目标变成 CI 可跑的确定性契约测试（搜索排序、错误契约、截断形状、别名与投影）。
6. **文档**：更新 `docs/mcp-operation-upgrade.md` 的契约（错误 envelope 新字段、投影支持、`codemode.*`/`linguist.op`、截断 meta），同步 `scripts/bench/mcp/legacy-contract.json` 的保留项检查；`README`/管理端 Help 增加“为什么先 search 有时无结果/如何一次脚本完成 CRUD”的说明。

## 7. 实施批次与文件清单

| 批次 | 内容 | 主要文件 | 风险/回滚 |
|---|---|---|---|
| P0-1 | 错误契约增强：保留安全原因、JS/HTTP 诊断、console、suggestions、传输分类 | `src/mcp/tools/execution.rs`、`src/mcp/sandbox.rs`、`src/mcp/operations/execute.rs`、`src/mcp/dispatcher.rs`、新增 `src/mcp/errors.rs` | 仅扩展 envelope，保留 `{ok,data,error.code}`；单提交可 revert；补 secret 脱敏测试 |
| P0-2 | 搜索加权索引、`detail` 修复、候选与示例、缓存 | `src/mcp/operations/discover.rs`、新增 `search_index.rs`、`spec.rs` | 结果排序变化；保留精确 ID 优先；基准对比空结果率 |
| P0-3 | 统一 execute 参数（扁平/包装兼容）、catalog `fields/view`、op 别名与 did-you-mean、schema 清理 | `operations/execute.rs`、`operations/catalog_api.rs`、`operations.rs`、`tools/definitions.rs` | 兼容旧 `{query,body}`；拒绝混合参数改为清晰错误；单提交 |
| P0-4 | 结构化截断、typed 预算调整、meta 与默认投影 | `tools/output.rs`、新增 `tools/truncate.rs`、`operations/execute/*.rs` | 预算与输出变化；保留硬上限与合法 JSON 单测 |
| P1-1 | `codemode.spec/search/describe/request` + `linguist.op`，工具描述 TS 声明与示例，spec 懒加载 | `sandbox.rs`、`tools/definitions.rs`、`protocol.rs`、`operations/discover.rs` | Boa 能力边界不变；限制返回大小与调用预算 |
| P1-2 | 代码归一化、行号映射、细粒度沙箱错误码、失败 console | `sandbox.rs`、`tools/execution.rs` | 语法兼容双路径已有；增加旧写法回归测试 |
| P1-3 | 写入配方/hint、冲突提示、receipts 透出 | `operations.rs`、`operations/execute.rs`、`dispatcher.rs`、`protocol.rs` | 不放宽 `McpAccessPolicy`；写语义测试 |
| P2-1 | `logs.investigate`/`billing.compare`/`read.batch`、内置 recipes | `operations.rs`、`operations/execute/*.rs`、`operations/discover.rs` | 新 op 受 scope/side_effect 管控；只读 |
| P2-2 | 观测指标、管理端展示、Quick Connect 片段 | `src/mcp/tools/execution.rs` 日志、`src/mcp/mod.rs` info、`frontend/src/features/settings/mcp/*` | 不记录敏感参数；新增统计可异步聚合 |
| P2-3 | 基准任务扩展、契约与发布文档 | `scripts/bench/mcp/*`、`tests/mcp_e2e.rs`、`docs/mcp-operation-upgrade.md`、`docs/backend-restructure-mcp-plan.md` | CI 回归门槛 |

建议提交顺序：P0-1 → P0-3 → P0-2 → P0-4 → P1-1 → P1-2 → P1-3 → P2；每批独立可 revert，并在切换后跑一次 `scripts/bench/mcp` A/B。

## 8. 验收场景（来自历史失败，转为回归用例）

| 场景 | 当前历史表现 | 优化后期望 |
|---|---|---|
| `execute {op:"listProviders", args:{q:"Nijika", pageSize:100}}` | 固定 `invalid_operation`，重复 4 次 | 直接成功（扁平 query 归一化），或首错给出 `{query:{...}}` 示例且下一次成功 |
| `execute {op:"logs.recent", args:{query:{status:"all",limit:10}}}` | 固定 `invalid_operation` | 自动兼容扁平 args 或错误明确提示“不要用 args.query” |
| `execute {op:"listProviderModels", fields:[...], args:{query:{q,pageSize:100}}}` | `fields` 被拒；先前 `result_too_large` | 支持投影，一次返回可控大小；超限时结构化裁剪并保留 `items` 摘要 |
| `search {q:"getProvidersDetail updateProviders", detail:true}` | 空结果 | 1 次返回两个操作及参数 schema |
| `search {q:"server test"}` / `{q:"mcp tool probe"}` | 多词 AND 常空 | 命中 `mcp.server.test` 及候选 |
| `execute {code:"... linguist.request({path}) ..."}`（漏 method） | `execution_failed` 固定文案，需 2~3 次猜 | 一次错误显示 “missing field method; expected {method, path, query?, body?}” 并带行号，下一次改对 |
| `search {code:"const spec = await linguist.spec()"}` | `execution_failed` | `codemode.spec()` 文档与函数均已可用；若写错也返回 “use codemode.spec()” 的行号错误 |
| `execute {op:"core.runtime"}` | `result_too_large` 8KB 丢数据 | 返回裁剪后的 JSON，含 `meta.truncated` 与主要指标 |
| `execute {code:"... Promise.all(多个 detail) ..."}` | 结果超 64KB → preview 错误 | 结构化裁剪保留各项关键字段与省略标记，或提示 `codemode.search/describe` 后投影 |
| 写入脚本/路线 | detail→get revision→update→回读多轮 | 一次 `execute({code})` 内 `codemode.op` 读取+validate+update，console 与回执可见；失败明确 unknown 写入 |
| 传输 525/ECONNRESET | 裸文本，无重试信息 | `transport_unavailable`, `retryable:true`, `requestId`，明确读写重试策略 |

## 9. 风险与不做的事

- **安全第一**：所有新增诊断都经过脱敏与长度上限；不把 token、Authorization、apiKey、脚本完整密钥字段放入错误/日志；typed 与 code 路径继续共用同一 `McpAccessPolicy` 与 `operation_semaphore`，不因 `codemode.*` 放宽读写或并发上限。
- **不新增工具/入口**：保持 `search`、`execute` 两个工具名与 `/mcp` 挂载；`initialize.instructions`/`tools/list` 只做精简补强，不整份粘贴 `linguist.d.ts`（按需通过资源或 `describe` 取）。
- **不引入向量库或额外模型调用**：确定性加权检索已能覆盖历史 48 次空查询类型，避免延迟与不确定性。
- **不做静默重试写操作**：未知写入只提示回读，不自动重放；读操作的重试也要有上限与幂等保证。
- **不复制 Cloudflare 的 Durable Runtime 全部设施**：本阶段只需要错误/发现/裁剪/沙箱 API 四项对齐；审批、回滚、跨调用持久状态属独立后续设计。
- **兼容性**：错误 envelope 与截断后才改变的字段需在 `docs/mcp-operation-upgrade.md` 写明；旧 `{query,body}` 包装与 `spec` 全局保留至少一个版本；`legacy-contract.json` 测试同步更新，避免宿主解析失败。

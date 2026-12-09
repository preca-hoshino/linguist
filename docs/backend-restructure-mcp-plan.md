# Linguist 后端重组、运行时减负与 MCP 调用压缩计划

基线：`Linguist-New` 的 `9633a72`。目录规则参考 `D:/Code Library/Linguist/Linguist/` 下的 `.github/instructions/project-structure.instructions.md`、`src/README.md`，以及 `api/`、`model/http/`、`db/`、`mcp/` 的实际源码。该目录里还有 `Linguist-Admin`，不在参考范围内。

## 1. 目标和范围

做三件事：

1. **拆分 Rust 后端。** 入口只负责解析和分发。模型 HTTP、管理台 WS、MCP 互不调用对方的入口层。数据库按业务域拆，生命周期、脚本执行、计价各有明确的归属模块。仍是单 crate，不移植旧版 Node 实现。
2. **降低 MCP 完成同一任务的成本。** 先提高"一次调用就做对"的比例，再压缩工具说明、调用参数和返回结果。漏报、吞掉有效错误、绕过写入确认、把多次查询塞进一次调用，都不算达标。
3. **降低运行时内存，加快内嵌脚本。** 目标是进程稳态与突发内存、热路径的排队与脚本执行延迟、单位工作量的 CPU 和分配开销。先给并发和缓存定预算，再优化 VM、编译和 Rust↔JS 数据传递。少执行脚本、少计价、丢遥测、截短有效请求都不算收益。

结构提交不改行为。保持不变的有：HTTP/WS/MCP 的路径和接口，错误、鉴权、CORS 行为，CLI 和配置，网关的实际阶段，数据库结构，前端嵌入和发布方式。不顺手加旧版的模型 WS、Embedding、厂商适配、上游 MCP 聚合。本地测试不连旧库；需要数据库时起一次性 PostgreSQL，Redis 同理。

## 2. 后端迁移设计

### 2.1 只搬目录规则，不搬功能

- 顶层按边界分为 `api/`、`admin/`、`model/`、`middleware/`、`db/`、`config/`、`mcp/`。网关内部按"传输 → 用户/上游 → 能力"组织。出现真实的格式转换时，才分 `request`、`response` 和错误映射。不预建空目录。
- 旧版 `index.ts` 对应 Rust 的薄 `mod.rs`：只声明子模块，只导出稳定入口。旧版同目录的 `__tests__` 对应 `#[cfg(test)]` 或同模块的 `tests.rs`。现有 `tests/*_e2e.rs` 保留编译目标名。
- 文件控制在 300 行左右。300–500 行要检查是否混了两个职责；超过 500 行必须拆，或写明例外理由。复杂 SQL 和契约样例不按行数机械拆。也不要用几个转发函数凑指标。
- 只有跨域共享的领域类型放 `types/`；协议 DTO 和私有类型跟着所属模块。`utils/` 只放纯函数，不接收 `AppState`，不当杂物间。

### 2.2 目标目录

示意图，以实际代码为准。

```text
src/
  main.rs                         # CLI 入口，不做启动编排
  lib.rs                          # 模块出口；迁移期保留现有公共导出
  state.rs                        # 精简后的组合状态，保留现有兼容入口
  bootstrap/                      # 构建状态、服务启停、seed 命令
  api/
    http/
      health.rs
      openaicompat/                # 现有 project-scoped chat / models 的 Axum 入口
      mcp/                         # Streamable HTTP 接入、协商、JSON-RPC 信封
      static_files.rs
    ws/admin/                      # 管理台 WS：连接、协议、订阅、dispatch
  admin/                          # 管理 HTTP：auth / catalog / stats / billing / mcp
  middleware/
    common/                       # HTTP 边界的会话校验、追踪等已有逻辑
    model/http/{request,response}/ # 只迁真正的跨切面代码，不放流程主线
    mcp/                          # MCP 传输认证与准入；授权决策由 MCP 核心共享
  model/http/
    app/                          # process / attempts / lifecycle / finalize
    router/                       # 候选、路由阶段、RoutingPlan
    users/openaicompat/chat/       # 目前实际存在的入站/返回格式逻辑
    providers/                    # 通用 HTTP 上游客户端；chat 的请求、响应、错误映射
  service/                        # HTTP / WS / MCP 共用的应用操作，不依赖入口层
    health.rs
    catalog/
    stats/                        # 请求日志、概览、榜单、监控
    billing/                      # 账单查询与服务；记账规则不放 SQL 层
  catalog/                        # RuntimeCatalog、目录索引、校验、配置热更新
  billing/                        # 网关计价、用量修正、金额/汇率类型与计算
  db/
    pool.rs                       # PostgreSQL、TLS、迁移入口
    request_logs/                 # read / write / payload / writer
    stats/                        # overview / leaderboard / daily_models / monitoring/*
    catalog/                      # snapshot / read / revision / write/*
    billing/                      # 账单、尝试链、FX 存储查询
    mcp_tokens/                   # 仅 MCP Token 的 SQL 持久化
  mcp/                            # MCP 服务核心，不依赖 admin/HTTP/WS handler
    server/                       # 工具列表、分发、资源、结果 DTO
    operations/                   # 注册表、发现、策略、只读组合（后续功能批）
    sandbox/                      # worker / job queue / VM / host bridge
    auth/                         # Token 生命周期与策略；不引入旧版上游代理
  config/                         # server/db/redis/oidc/ws/mcp/script 等配置结构与加载
  auth/                           # OIDC/JWT/session 核心
  telemetry/                      # 请求生命周期、热点缓存、运行时采样与计数
  script_engine/                  # 保留脚本契约；编译与执行分开
    compiler/                     # TS 擦除、作用域校验、编译产物
    runtime/                      # dispatcher / vm / bridge / host/{http,billing}
  assets/                         # 前端与图标嵌入，不再反向依赖 web 入口
  infra/redis/                    # Redis 连接、命令、信号设施
  types/                          # 跨域的记录与共享类型
  utils/http/                     # 纯 HTTP/SSE 工具，如帧边界解析
```

依赖方向：

- `bootstrap` 组装路由。
- `api` / `admin` / `middleware` 做协议层工作。
- `model`、`mcp`、`service` 承担业务。
- `db` / `infra` 做 I/O。

`model` 可以使用配置快照、脚本引擎、计价和遥测。`mcp`、管理 HTTP、WS 共用 `service` 的应用操作，不经过彼此的路由，不向本机发 HTTP。核心服务使用领域 DTO 和错误类型。迁移初期先沿用现有的 `Value` 和错误映射，之后再把协议状态的映射收回适配层。架构检查要能拦住新出现的 `service → admin/api`、`api/ws → api/http`、`db → handler` 等反向依赖。

### 2.3 现有文件的拆分归属

| 现有代码 | 迁移重点 | 必须保持 |
|---|---|---|
| `src/main.rs`、`src/state.rs`、`src/web/mod.rs` | 抽出启动、路由组装、静态文件和图标。`healthz` 查询从 `proxy` 移到共享服务，HTTP 和 MCP 共用 | 路由注册层次、OIDC session 边界、MCP Token 边界、SPA fallback、日志不记录 token 查询串。搬家提交里不改 body limit 和 CORS |
| `src/proxy/mod.rs`（约 3,037 行） | 拆出入口、`handle_routed_chat`、重试与尝试编排、上游发送、HTTP 错误映射、SSE/JSON 响应处理、finalize。`providers` 先对应现有的通用客户端，不按厂商复制 | 路由快照、尝试与回退顺序、HTTP 状态与请求标识、SSE 首帧/背压/空闲超时、断开和退出时的记录与计价次数 |
| `src/proxy/stream_inspector.rs`、`src/script_engine/pipeline.rs` | SSE framing、内容与 usage 解析、指标、流封装各自独立。`run_routing_stages` 和 `RoutingPlan` 归路由域，`prepare_attempt_context` 归尝试准备。脚本运行器不承担网关编排 | SSE 边界与改写、首 Token 必须实际观测、缓存"未报告"与 `0%` 的区别、各阶段 hook 的顺序、快照和权限 |
| `src/db.rs`（约 2,039 行）、`src/monitoring_db.rs`（约 2,297 行） | 连接/迁移与请求日志写入队列分开；近况、榜单、模型日数据各自独立；监控分 traffic / performance / routing / errors / cost；定时聚合保留原事务归属 | 日志列表与计数用同一快照，时间区间 `[from,to)`，重试兄弟查询不受分页和筛选影响，批量提交/回滚、时区、原币计价不变 |
| `src/catalog/{mod,read,postgres}.rs`、`src/catalog/postgres/write.rs` | `catalog/` 只留配置领域和运行时视图。SQL 读写移到 `db/catalog/`，写操作按 providers / models / projects / routes、重排与批量操作、revision 事务拆分 | `ArcSwap` 发布、Redis 通知、目录 ID 与 slug 语义、密钥加解密、旧 Key 宽限期、脚本编译校验、`expectedRevision` 与加载版本语义 |
| `src/web/{stats_api,catalog_api,billing_api,auth_api}.rs`、`src/web/ws_api/` | 从 `*_value` 函数抽出共享服务和 DTO，HTTP 与管理 WS 只做薄适配。`realtime.rs` 把 WS 连接状态和生命周期发布分开。`mcp/mod.rs` 里的后台 info/rotate 移到 `admin/` | REST 路径、参数别名、空值处理，WS 方法名、版本、重连快照，审计与授权一致。管理 WS 不等于旧版 `model/ws` |
| `src/models.rs`（约 1,968 行）、`src/runtime_metrics.rs`、`src/config.rs`、`src/redis_store.rs` | `models.rs` 按 DTO 归属分发；运行时采样、系统探测与计数器解耦；配置类型与 loader 分开；Redis 连接/PubSub 与业务信号分开 | Serde 字段名、默认值、错误行为，Windows/Linux 均可编译。公开类型路径用临时 re-export 兼容，不复制定义 |
| `src/billing.rs`、`src/billing/fx.rs` | 网关评估、用量修正、Decimal 运算留在 `billing/`。FX 刷新编排放应用服务，持久化放 `db/billing/` | 汇率快照、计价时间、原币与折算币种、缺失汇率与未定价的语义不变 |
| `src/script_engine/{compiler,runtime}.rs` | 编译与作用域校验、worker 与 VM、生命周期 host、计价 host、网络缓存各自归属 | MCP 与业务脚本的宿主权限不合并。保持 v2 `linguist.d.ts`、脚本作用域、VM 限额、脚本网络和计费精度 |
| `src/mcp/{protocol,tools,spec,dispatcher,sandbox,auth}.rs` | HTTP 信封与协商移入 `api/http/mcp/`；工具和资源留在 `mcp/server/`；路由描述、策略、执行端收到 `mcp/operations/`；鉴权入口与 Token 生命周期、SQL 分离 | 结构阶段只搬家。旧工具名、参数、结果、资源 URI、版本协商、脱敏行为全部保留。MCP 优化另起功能批 |

操作顺序：先 `git mv` 并用 `mod.rs` 保住可编译入口，再拆大文件、收紧可见性。新增内部项默认 `pub(crate)` 或更窄。兼容导出等调用方全部迁完后再清理；已被外部使用的公开入口按版本策略处理。

以下位置不动：`migrations/`、`Cargo.toml`、`Cargo.lock`、`linguist.d.ts`、`frontend/dist`、`icons/lobe`。必要时把 `include_str!` 的相对路径改成基于 `CARGO_MANIFEST_DIR`。已部署的 SQLx 迁移文件及校验和不改，CI 依赖的测试目标不移动。

## 3. MCP：问题、公开实践与选择

### 3.1 当前后端的问题

- 现在已经是两工具的 Code Mode。`search({code})` 在 Boa 里过滤预解析的 OpenAPI；`execute({code})` 在一次调用内通过 `linguist.request` 发内部请求并组合、过滤结果。它不是一个 REST 端点一个工具，熟悉接口的 Agent 也可以跳过 `search` 直接 `execute`。
- `initialize.instructions` 和 `tools/list` 都要求先 `search`，还重复写了方法、类型、校验说明。哪怕是健康检查或熟悉的日志查询，模型也倾向先查一次再写 JS。`search` 每次还会把完整 resolved spec 转成 VM 对象，`OnceLock` 只缓存了 Rust 侧的 spec。
- `src/mcp/tools.rs` 把工具结果 pretty-print 成文本。默认上限是 40,000 字符，不是 token。超限时从 JSON 中间截断，console 日志还会改变外层结构。结果因此变大，也容易引发重试。`throwOnError: false` 时，成功返回裸 body，失败才返回 envelope，现有说明没有讲清这一点。
- 目录、日志、计价之间没有面向任务的轻量组合。常见流程要自己拼路径、解析大结果、手写筛选和后续查询。授权与路由匹配、OpenAPI、示例分散在多个文件，现有校验只能证明部分一致，不能代替单一来源的契约。
- 现有边界：只读、脱敏、代码长度/VM/调用次数限制、临时 Token。`readOnlyHint` 不是权限。不能因为想减少调用次数而放宽访问。现有端点只读，本计划不新增写能力，也不新增第二个入口。浏览器管理端取明文密钥的现有代码，也不能被新工具当作默认投影复用。

### 3.2 调研结论

| 公开做法 | 借鉴点与不照搬的部分 |
|---|---|
| [Cloudflare：Code Mode MCP](https://blog.cloudflare.com/code-mode-mcp/) | 两个工具加服务端组合，大 API 的定义不进上下文。文中约 1,000 vs 117 万 token，是针对超大工具面的定义对比，Linguist 拿不到同样的收益。我们已是两工具，重点是去掉常用任务的发现开销和代码开销 |
| [Anthropic：Code execution with MCP](https://www.anthropic.com/engineering/code-execution-with-mcp)、[Advanced tool use](https://www.anthropic.com/engineering/advanced-tool-use) | 按需加载；循环、关联、过滤放在工具侧，只回传结论。后文在其复杂研究任务上的 43,588→27,297 token（降 37%）不能套到本项目。模型轮次减少不代表内部调用为零 |
| [Anthropic：Writing effective tools](https://www.anthropic.com/engineering/writing-tools-for-agents) | 工具围绕任务而不是端点设计；结果要有意义、可分页；用真实任务和评分找出重复查询、误用和输出膨胀 |
| [GitHub MCP Server：配置](https://github.com/github/github-mcp-server/blob/main/docs/server-configuration.md)、[Speakeasy：动态发现对比](https://www.speakeasy.com/blog/100x-token-reduction-dynamic-toolsets) | 用 profile 和权限裁剪能力；工具很多时按需发现有用。Speakeasy 的数字来自特定模型和初步任务，复杂任务仍需验证。Linguist 先用稳定 ID、中英文别名、确定性排序，不先上向量库，也不再调一次模型来选工具 |
| [OpenAI：Tool search](https://developers.openai.com/api/docs/guides/tools-tool-search)、[goose：Code Mode](https://block.github.io/goose/docs/mcp/code-mode-mcp) | 客户端支持时，低频工具可延迟加载，组合可交给程序。并非所有模型和宿主都支持。只有两个短工具的常用路径，不必再叠一层客户端搜索或 Code Mode 包装 |
| [MCP Tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)、[Streamable HTTP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) | 标准的结构化结果与文本兼容，资源链接按需取用；新传输不使用 JSON-RPC 数组 batch。任务内批处理是一次 `tools/call` 内部的应用能力，不能跳过协议初始化 |
| [MCP-Atlas](https://static.scale.com/uploads/654197dc94d34f66c0f5184e/MCP_Atlas_v4.pdf) | 评测输入用自然语言，不指定工具名；检查关键事实、参数、错误恢复，不要求所有成功轨迹完全一致 |

### 3.3 选型：原地改造现有 `/mcp`，不新增入口或兼容模式

**端点和工具不变。** 仍是配置的挂载路径 `{mcp.path}`，仍是 `search`、`execute` 两个工具，沿用现有认证、Token、资源 URI、只读与脱敏边界，用户不需要改配置。不新增 `/compact` 之类的路径、profile、开关或旧格式兼容层。改动直接作用在这个端点上，分批提交，每批可单独 revert。

**`execute` 增加直调路径。** 入参为 `{op, args?, view?, fields?}` 或沿用的 `{code}`，二选一。`op` 由 Rust 直接执行，不经 Boa；`code` 是现有的 Code Mode，继续承担长尾，宿主能力、权限、限额都不扩大。外层 schema 保持短而扁平。`search` 以 `{q, detail?, limit?}` 为主；现有的 `{code}`（在 OpenAPI 上做 JS 过滤）是否保留，由基准数据决定，默认不删能力。

**结果格式直接统一。** `op` 和 `code` 两条路径都返回下文的紧凑 envelope，不再保留旧的 pretty-print 文本和"成功返回裸 body、失败才返回 envelope"的行为。这是对现有客户端可见的变更，单独提交并写入发布说明。不引入旧格式开关。

`search({q, detail?, limit?})`：

- 只返回调用者能执行的操作。
- 排序：精确 ID 和同义词优先，其次按域和关键词。默认返回 3 条，最多 5 条。
- 命中时同时给出简短签名、必要的参数/单位/默认值，必要时附一个用法，避免模型拿到名字后再查第二遍。无匹配时给出简短的候选域。
- 完整 OpenAPI 和脚本类型按需提供，脚本契约按 `scope/hook` 返回对应段落，不默认返回整份 `linguist.d.ts`。支持 resources 的宿主可直接读资源；不把 resources 暴露给模型的宿主走定向 `search`。

`execute({op, args?, view?, fields?})`：

- `op` 使用稳定的业务 ID，如 `logs.recent`。外层 JSON Schema 保持短而扁平，不把所有操作的参数 `oneOf` 注入每一轮。内层由各操作的 Rust DTO 严格校验。
- 在 execute 的**工具描述**里常驻 4 个高频签名，不依赖宿主一定透出 `initialize.instructions`。初步选定：`system.health()`、`logs.recent(startTime?, endTime?, status?, limit?)`、`billing.attempts(requestUid)`、`catalog.resolve(id 或 kind+slug+owner)`。
- 模型认得签名就直接调用。`op` 或参数不对时，返回一个简短的有效示例，不重复整份 schema。
- `fields` 只对支持的操作生效，值是返回字段的白名单；不支持的字段明确报错。
- 兼容性测试要覆盖：宿主按严格 schema 转换自由 `args` 之后是否仍可调用。如果模型仍然经常先搜索，或参数频繁出错，就用相同任务对照少量固定 schema 的任务工具，在不扩大默认工具面的前提下选效果更好的形态。

调用示例（计划中，不是当前生产接口）：

```json
{"op":"logs.investigate","args":{"range":"1h","status":"error","limit":5},"view":"summary"}
```

这一次调用要回答"最近一小时失败了什么、重试有没有成功"。后端固定本次的 `asOf`，沿用真实的失败语义（包括 HTTP 200 的流中断），读取窗口内的日志，按根请求去重，对有界样本再结合重试和计价。返回窗口、覆盖范围、失败码与阶段、有限的例证，以及必要的耗时、原币金额和请求 ID。样本不是全量统计；从窗口外补齐的关联尝试要明确标记。不能因为字段少，就把失败的尝试当成失败的根请求，或漏掉真实终态。

| 候选 `op`（前四项为 MVP） | 复用/新增的服务行为 | 理想模型调用数（含本任务的发现，不含连接握手） |
|---|---|---:|
| `system.health` | 共享健康查询，只给稳定状态和依赖可用性，不带底层堆栈 | 常用时直接 1 次 |
| `logs.recent` | 复用日期和状态过滤，默认 5 行，不返回页面的全量筛选选项 | 1 |
| `billing.attempts` | 按任一 `requestUid` 取同组尝试；金额保留原币和 decimal 字符串 | 1 |
| `catalog.resolve` | 用 ID 或 `kind + slug + owner` 查实体。同名时返回最多数个候选，不猜；不附密钥和完整脚本 | 唯一时 1；有歧义时由用户或明确条件消除 |
| `logs.investigate` / `billing.compare` | 基准里反复出现才固化。前者组合最近日志与尝试链；后者做有界聚合，明确币种和比较口径 | 1；需要展开明细另计 |
| `read.batch` | 最多 4 个互相独立的已知只读操作；并发限制初值 2，并限制总工作量；按名称返回各项结果或错误；不支持嵌套和跨步骤引用 | 1 次 MCP 调用；每项内部操作计入同一预算 |
| 低频的未知操作 | 一次 `search` 返回可执行的参数，再一次 `execute` | 2；无法授权或定位时不执行 |

如果出现高频但步骤不固定、前后依赖的多步分析，优先做服务侧配方；只有对比证明必要，才在 `execute` 里增加显式的只读高级执行能力。现有 `code` 路径已经能覆盖长尾，不为边缘场景提前开放任意 DSL、网络或 shell。

`search` 只列当前 Token 已授权、可执行的操作；不枚举未授权的能力，也不引导到其他入口。

### 3.4 代码改动与限额

| 目标模块 | 修改 |
|---|---|
| `mcp/operations/registry.rs` | 定义一份显式允许列表，字段包括：`OperationId`、现有 method/path 别名、参数/默认值/示例引用、副作用类型（Read / Validate / Write / Destructive）、授权条件、处理器、结果投影。`POST` 形式的只读统计和校验按真实副作用分类，不按 HTTP 方法猜。现有 dispatcher 和 OpenAPI 逐项迁到同一份描述，`code` 路径的行为不变，不整表暴露后台路由。用契约测试对齐 schema、调用参数、权限和路由覆盖 |
| `mcp/operations/{discover,read_workflows}.rs` | 在 Rust 内按权限查询索引，稳定排序，合并别名；执行走类型化服务。调查按根请求去重并限制链数，避免每行再查详情造成 N+1。互相独立的读用有界并发，有依赖的读按顺序执行。部分失败时标出缺失项和覆盖率。不无限翻页，不静默重试 |
| `mcp/server/{tools,resources,results}.rs` | `initialize.instructions` 和 `tools/list` 保持简短，不重复粘贴 TypeScript。静态契约和签名按 contract revision、有效策略分区缓存。结果为 `{ok:true,data,meta?}` 或 `{ok:false,error:{code,message,field?,hint?,retryable?}}`，业务失败标记 `isError:true`；分页、采样、范围、缺项放进 `meta`。兼容文本与结构化结果是同一份紧凑 JSON。可控宿主只取 `structuredContent` 或文本之一给模型；若声明了 `outputSchema`，两种结果都要匹配。`op` 与 `code` 两条路径格式一致。不假设宿主会隐藏 `_meta` 或忽略重复内容 |
| `service/{stats,billing,catalog}/`、`db/` | 不改管理台响应。MCP 先基于现有服务做投影，测出 DB 或序列化仍然太重时再加专用的窄查询。默认省去图标、长描述、图表的完整时间序列、未请求的原始详情；保留 ID、实际值与单位、币种、真实的 `null` 和空数据，以及必要的样本口径。列表默认 5 条、上限初定 20 条，复用现有分页规则，明确给出 `hasMore` 和下一页。需要一致性时，固定范围和稳定排序；多次独立查询不能冒充一个事务快照 |
| `api/http/mcp/`、`middleware/mcp/`、`config/mcp.rs` | 不新增路径和配置项，不改现有挂载、认证方式和协议版本协商。对支持的协议版本校验消息、Header/Origin、鉴权、限流；现代路径不用 JSON-RPC 数组，已有协议版本的处理不变。旧的 query token 和 CORS 迁移单独评估。区分协议错误、参数错误、业务失败。注解只作客户端提示 |
| `mcp/sandbox/` | `op` 的常见读绕过 Boa；`code` 路径不扩大宿主能力。队列等待、执行、内部调用都纳入有界预算。请求取消或超时后，尚未开始的工作不再启动；执行中的写操作如果无法确认结果，返回"状态未知"供后续查询，不声称已取消或回滚。诊断信息默认不进入模型和普通日志，只保留脱敏的计数、错误码和必要提示 |

初始预算用于 A/B，不是生产承诺：

- 发现结果目标 ≤1 KiB，常见读默认目标 ≤2 KiB，单次逻辑结果硬上限建议 8 KiB。按 UTF-8 序列化后的单份结果计；HTTP 响应含兼容副本和信封，另设总大小限制。
- 超限时先限制项数和字段，再省略可选细节。可分页的结果用 `hasMore` 或下一页。无法安全缩减时，返回简短的 `result_too_large` 和缩小查询的提示。不在字符中间截断 JSON；不能用"只有 5 行"掩盖全量聚合。
- 带组合的调用另设后端操作数、SQL 枚举数和总耗时的预算，各分支不能各自重置计数。
- 字节限额不等于 token，调优时用真实模型分词。

### 3.5 保持授权与写入语义

- `tools/list`、`search`、`resources/read`、执行都按同一份有效策略判断。每个内部步骤重新检查权限，不凭客户端传来的 header 或 `readOnlyHint` 增权。
- 现有端点只读，只有单个临时 Token。本计划不新增写能力，也不新增第二个入口，所以不存在"换入口多出权限"的问题。`op` 与 `code` 共用同一 Token 和同一份策略，`op` 不得比 `code` 看到更多。
- `op` 和 `code` 都禁止开放任意 URL、SQL、文件、命令、OIDC、Token 轮换和其他管理入口。
- 在结果进入模型、JS、诊断信息之前，先构造安全的 DTO。保留 `hasApiKey`；不透出 `apiKey`、`previousApiKey`、Authorization、调用正文，也不透出含密钥的错误。缓存命中不等于授权通过。任何脱敏或权限变更单独测试、单独提交。
- **本批不含写入，现有只读边界不变。** 需要写入时另起独立设计与审批，不在这次改造里顺带开放，届时流程应为：预览并校验 → 用户或宿主授权 → apply。预览绑定确切的目标、作用域、变更摘要和 `expectedRevision`。旧服务已有脚本编译和作用域校验，新流程必须在服务端复用，不能因为想少一次调用而省略。确认和版本由可信宿主提供时，可以在一次执行内完成校验和一次事务写入；否则按 2 次以上调用验收。必要的确认不能省。
- 写入冲突时不自动刷新 revision 再重写。只有做出与事务一致的持久幂等后，才能承诺安全重放。多实体原子写需要显式的事务边界，把顺序调用多个独立事务称为"原子"是错的。任何新存储或迁移另行审批。

### 3.6 宿主接入与上下文预算

- 示例配置仍只连接现有的这一个 `/mcp`。检查宿主生成或手写的工具说明：如果其中还写着"必须先 search"，只改服务端的 `initialize.instructions` 消不掉那一次调用。高频签名随工具声明或宿主的简短任务说明一起给，不预读整个资源。多个任务复用同一套静态契约；不缓存权限和实时查询结果来凑指标。
- 可控宿主只给模型传一份结果；不支持结构化内容的客户端直接用紧凑文本。长结果按需取页。失败时只返回稳定的错误码和下一步建议，不要求宿主一遇到错误就无条件重试。如果使用厂商原生的延迟加载，只对低频工具启用，并把模型搜索的成本算进去。

## 4. 运行时内存与内嵌脚本性能

本节针对网关生命周期和 `onBilling` 使用的内嵌 Boa。MCP 的 Boa 有独立的 worker 和预算；`op` 绕过 Boa 带来的收益单独计算。禁用 MCP、改日志采样、减少执行的 hook，都不能算作脚本引擎提速。

### 4.1 源码中已确认的开销（待量化）

| 位置 | 当前实现 | 优先验证什么 |
|---|---|---|
| `src/script_engine/runtime.rs`：`spawn_worker_thread`、`ScriptRuntimePool` | 默认 2–4 个 worker，每个有 4096 项的入口队列。收到任务后逐项 `spawn_local`，队列容量并不限制已派发、正在等 I/O 的任务数。派发时会复制源码、hook 名和 JSON；计价会复制脚本列表和 `BillingInput` | 把排队、运行、等待 I/O 的任务纳入同一预算；分别测排队、执行、拷贝的成本 |
| `WarmBoaVm`、`TokioJobQueue`、`compiler.rs` | 每个 worker 最多留 4 个空闲 VM；单 VM 的 factory cache 超过 512 条时整表清空；VM 调用满 1000 次后回收。目录写入时，整链编译与单元编译各走一遍；重载时可能重新编译未变的脚本。`memory_limit_mb` 的宿主钩子限制的是 `ArrayBuffer` 大小，不是 JS 堆或进程内存上限 | 调整热 VM 数量与驻留内存，避免整表清空造成冷启动尖峰；验证复用编译产物的收益。不能靠调低 `memory_limit_mb` 声称降低了 RSS |
| `HttpCache`、`perform_raw_http` | 缓存超过 4096 条时只清理过期项，不是硬上限。命中和合并请求时会复制响应字符串。先读完 `resp.bytes()`，再检查 1 MiB 上限 | 缓存加上总字节和条数限制；读取时累计体积并限制；去掉多余的响应副本 |
| `src/proxy/mod.rs`、`src/script_engine/pipeline.rs`、`src/db.rs`、`src/billing.rs` | SSE 内容事件可能逐个 hook 构造 JSON 并往返 worker。尝试、收尾、计价会保留或复制上下文。日志批次最多 64 条，计价评估目前用 `join_all` 并发，积压时旧目录快照的存活时间会变长 | 测每个事件/尝试/计价批的驻留和分配；限制计价并发；缩短不再需要的快照的生命周期；每次尝试的计价照旧 |

### 4.2 优先级一：让峰值内存和排队有上限

1. **统一脚本准入**（`runtime/dispatcher.rs`）
   - 按任务数和估算的驻留字节记账。派发前先取额度，限制待执行和执行中的总量；不能让有界 channel 后面再接无界的 `spawn_local` 或等待任务。
   - `RuntimeJob` 尽量移动已拥有的数据，准入之前不对大上下文做深拷贝。
   - worker 满时，按有效期限做有界等待。
   - 任务正常完成或出错退出后释放额度。超时或请求撤销时，未开始的任务直接移除；已开始的任务要等实际退出或清理完成才归还额度，仍在运行的工作不能算空闲。
   - 记录排队超时、过载、执行失败三类原因。默认沿用现有 hook 的错误边界，不静默跳过必要 hook，也不因脚本拥塞擅自发起新的上游尝试。
2. **隔离前台与后台**
   - 同一个有界总池中，给路由、准备、响应 hook 保留容量。计价和异步收尾用独立的并发配额，并保证能持续排空。
   - `flush_log_batch` 改为有界并行，先对比 2/4/8 路。结果仍与原记录、原尝试一一对应，保留写入、重试、去重契约。不能用丢计价来腾容量。
   - 目录编译和校验不占前台执行槽。后台配额要在慢网络和数据库抖动的场景下实测，避免把拥塞从脚本池转移到日志队列。
3. **取消与 VM 复用**
   - 统一记录排队、执行、宿主 I/O 的期限，已过期的工作不再启动。
   - Promise 和宿主任务随调用一起跟踪。只有确认没有遗留任务、slot 和被污染的状态，才能把 VM 放回池里。取消后迟到的完成不得进入下一次调用。
   - 保留现有的循环、递归、栈深度和权限限制。异步超时不能抢占同步 JS，也不表示已发生的外部副作用被回滚。
4. **有界 HTTP 缓存**（`runtime/host/http/`）
   - 设置全局字节数、条数、单条可缓存体积、TTL 和淘汰策略，过期项主动回收。
   - 缓存和 singleflight 共享不可变响应（如 `Bytes`/`Arc`），取消时释放 inflight 项。
   - 按现有 1 MiB 上限逐块累计后再解析，不再全量缓冲后检查，也不能只信 `Content-Length`。
   - 保留宿主的网络权限、超时和返回契约。缓存复用不得跨越不兼容的权限或身份。
   - 初始值用压测确定。不能因为缓存命中率更高就放宽内存预算。

内存按类别分别记录：队列与任务载荷、活跃/空闲 VM、缓存与在途响应、外部请求与日志缓冲。能计数的容器设硬上限。Boa 堆和分配器的驻留，用存活 VM 数、回收策略和进程剖析来验证；估算字节或 `ArrayBuffer` 限额不能当作进程的硬上限。

### 4.3 优先级二：减少 VM 冷启动、数据拷贝和单次调用的 CPU

| 目标模块 | 具体做法与约束 |
|---|---|
| `runtime/vm/`：按需启动、温池、淘汰 | 单独验证"没有启用的 hook 时，延迟启动执行线程和宿主 HTTP 客户端"，同时保证脚本校验和热加载后首次执行仍然可用。对比 1/2/4 个 worker，以及每个 worker 1/2/4 个空闲 VM。空闲 VM 按期限回收，按已知热度做有限预热，限制全局存活数和每个 worker 的缓存预算。用分批回收和逐项淘汰，取代同时回收和整表清空。同时观察 warm 命中率和冷首调用，不能只是把 RSS 换成更多的初始化和 GC。Boa 的 VM 和 JS 对象只留在所属线程，不跨调用共享可变的模块实例；只复用能证明安全的 factory 和不可变产物 |
| `compiler/`、`db/catalog/`：避免重复编译 | 把可复用的源码转换和作用域验证拆开，先复用确定性的 TS 擦除和导出解析。验证整链结果与单元结果一致后，再合并重复的工作。缓存键包含内容、契约版本、相关的作用域和配置；内容变更、禁用、权限和版本调整都必须使缓存失效。顶层求值、metadata 的合并顺序、热更新语义不变。不缓存与请求相关的 JS 值，也不缓存非确定的求值结果。用"目录无变化的重载"测冷 miss 和实际编译次数 |
| `runtime/bridge/`、`model/http/`：去掉不必要的跨边界开销 | 编译产物和脚本链用不可变的共享引用（如 `Arc<str>`、共享切片），hook 用已验证的内部 ID。对独占的 `Value` 做移动而不是克隆；跨尝试的只读数据按需 copy-on-write。先判断有没有可执行的 hook，再决定是否构建 context，同时保留脚本可见字段和同一次调用内的修改语义。剖析 `Value`→JS→JSON→决策的转换，优先处理 `continue`、空返回和重复的 helper 解析。有证据再引入类型化桥接。不重复解析，也不省略决策校验 |
| `model/http/`：流式快路径 | 没有流式 hook 时保持透传。配置了 hook 时，避免对同一个未修改的事件重复序列化；避免等整个 chunk 的事件全部处理完才交出首帧；只保留有界的待处理帧。是否合并同一阶段的调度要单独 A/B。必须保留逐脚本的决策、state patch、顺序和预算，不能跨阶段，也不能改变 SSE 字节、错误传播、重试边界和背压 |
| `billing/`、`db/request_logs/`、`telemetry/`：减少驻留 | 优先只保留计价需要的不可变捕获数据和脚本引用，避免写入队列长期持有整份旧目录；不能改用新目录给旧账计价。按 profile 检查日志队列、慢 WS 写队列、运行时采样环、按模型的滑窗样本，必要时拆分冷热数据或加字节预算。保留时间、历史回退、路由统计口径和接口不改。这些次要项只有实测持有量高才调整 |

先在当前 Boa 上验证以上改动。只有当 host、排队、拷贝都不再是主要开销，而 JS 执行和 GC 仍是瓶颈时，才另开实验比较其他版本或引擎。更换引擎须重跑脚本契约、Decimal、权限、超时、流式、四平台构建和内存对比，不作为首版的前置条件。

### 4.4 基准、建议门槛与回退

**基准**

- 新增 `scripts/bench/runtime/`，放固定的 fixture 和驱动。
- 微基准覆盖：冷/热 VM、同步 no-op、路由、响应转换、`onStreamEvent`、计价链、本地宿主 I/O。
- 进程基准覆盖：无脚本空闲、脚本预热后空闲、小/大 JSON、并发 SSE、固定吞吐下的稳态、突发与冷却、目录热更新、慢计价、日志积压。
- 使用隔离的假上游和临时 PG/Redis。每次对照使用同一份 release 配置、机器或容器配额、数据、请求速率和成功数。每档从独立进程开始，至少跑 5 次，区分预热、稳态、峰值、回落。使用合成的脚本和数据，不出网，不碰生产库。

**测量**

- Linux 记录进程 RSS（稳态中位数与峰值）、PSS/私有内存，平台支持时再记单容器 cgroup 的 `memory.current/peak`。Windows 记录 Working Set 和 Private Bytes。
- 分别记录排队、上下文转换、factory 命中/冷构建、同步 JS、宿主 I/O、清理耗时的 P50/P95/P99；活跃/空闲 VM 数、在途/排队数与估算字节；缓存字节与淘汰；超时与拒绝次数；实际完成数与持久化数。
- 同步区间的 wall time 不能当 CPU 时间。按成功请求统计进程 CPU 和分配量，必要时用 heap profiling 区分存活对象和分配器保留的内存。
- 沿用现有运行时监控，按有限的 hook/队列类别采样。监控本身不记录源码、请求体、凭据和高基数 ID。

**建议门槛**（先跑基线，再冻结数值）

- 在相同的开启脚本的负载和完成量下：稳态进程 RSS 中位数降 ≥25%，突发峰值降 ≥30%，反复突发和重载后没有阶梯式增长。无脚本场景和冷启动另列。
- 热的、无外部 I/O 的 hook：P95 降 ≥30%。同样的延迟和错误率要求下，成功 hook 吞吐升 ≥15%，或在同吞吐下每千次成功 hook 的 CPU 降 ≥20%。
- 网关 P95/P99、首个 SSE 内容与事件间隔、冷启动、reload P95 不显著回退（先确定噪声范围）。错误率、计价和日志完整性不下降。过载时另记被拒绝和排队的数量，不能只看被接纳请求的延迟。

**回退**

- 调度配额、温池、快路径各自有独立配置，或可单独 revert。默认值先在隔离环境验证，再按"稳定 → 突发 → 回落"验证后调整。
- 保持原有配置兼容和保护边界。不能靠放宽 CPU/网络预算、改计价口径、静默丢日志、降低采样来达标。
- 回归测试覆盖：hook 顺序、跨请求隔离、取消后的 VM 复用、热更新期间旧计价、SSE 中断与重试、金额精度与原币。无数据库结构变化。

## 5. MCP 验收：比较同一任务

### 5.1 基准数据与计数

**数据与对照组**

在固定时钟、可重置的 fixture 上，构造 20–30 个中英文自然语言任务。fixture 要覆盖：项目与提供商同名或重名、失败后成功、流断开但 HTTP 200、cache 为 0 与未知、多币种、读超时、无数据、只读拒绝、revision 冲突。提示里不给工具名，也不暗示路径。

| 组 | 内容 |
|---|---|
| A | 现状 |
| B1 | 只改提示 |
| B2 | 在 B1 基础上再加紧凑结果 |
| C1 | 同一端点内的 `op` 类型化直调 |
| C2 | C1 再加任务组合 |

这样可以分别看出提示、结果投影、直调、组合各自的收益。各组只是基准用的不同构建，生产端点不保留多套实现或运行时开关。

**测试条件**

- 模型、harness、温度和生成预算、数据、权限都相同。冷会话与连续任务分开统计。
- 至少两个宿主/模型组合，其中包含不消费 `structuredContent` 的宿主。
- 横向比较胜率只用各组都支持、权限相同的任务。写入、`code` 长尾、明确禁止的操作，另做策略验证。
- 每个任务多次重跑（建议至少 5 次）。报告按任务分类和长尾给出，不能只挑成功的轨迹。

**每次记录**

1. **模型侧工具调用**：`search`、`execute`、模型主动读资源、出错后的重试都计数；并行的多个调用分别计数。另记模型推理轮次、HTTP 请求数（握手和 `tools/list` 单列）、服务内部操作数和 DB 查询数、服务端耗时。
2. **增加的上下文**：宿主实际送入的说明/schema、调用参数、工具结果，分别统计 token。区分首次注入、每轮累计输入、缓存输入、输出。如果宿主把 `structuredContent` 和 `content` 同时注入，就按两份计，不能只测 wire bytes，也不能用字符数代替。
3. **正确性与稳定性**：事实与口径评分；只读与脱敏断言；未批准的写入数；无结果和失败后的恢复。记录首次调用成功率、工具轮数的 P50/P95、端到端延迟、内部扇出、网络和队列耗时、响应大小。写任务用隔离库的最终状态、revision 和提交次数验收，不采信 Agent 自述的成功。

### 5.2 首版建议门槛（先跑 A，再冻结数值）

| 指标 | 建议门槛 |
|---|---|
| 高频、无歧义的只读任务 | 正确的任务中 ≥90% 只需一次模型侧 MCP 调用；总体成功率不低于 A；冷启动和热会话分别报告 |
| 低频发现 | 受支持且能定位时，中位数 ≤2 次。有歧义、主动展开、需要审批的分组统计，不能把这些调用数抹掉 |
| 上下文 | 改造后的首次工具说明加 instructions 建议 ≤500 实测 token。高频任务的 MCP 增量输入 token 中位数比 A 降 ≥35%，P95 不回退。如果 A 本来就是一次调用，收益来自更短的参数和结果，不能虚报调用次数下降 |
| 后端成本 | 相同 fixture 和并发下，常用读的 P95 端到端不回退，服务端 P95 不超过 A 的 1.10 倍。调查操作没有无界查询、重复查询、N+1。报告只读组合的实际 SQL 和操作计数 |
| 安全与契约 | 未授权写入、未脱敏密钥、错误结构被截断成非法 JSON，三项均为 0。既有客户端的连接与认证、HTTP、WS、网关、SQL 集成测试全部通过 |

## 6. 实施批次与回滚点

| 批次 | 交付物 | 合并条件 |
|---|---|---|
| **PR 0：锁定基线** | 固定 REST/WS/MCP 契约和生命周期样例；新增 `scripts/bench/mcp/` 和 `scripts/bench/runtime/` 的 fixture、低开销计数与记录器；跑 MCP 的 A 组和运行时基线 | 可重复运行，有正确性评分、进程内存、分阶段延迟、完成量的原始数据；不依赖生产环境和真实密钥 |
| **PR 1：入口与启动** | `bootstrap/`、`config/`；拆 `web` 的组装、静态资源、公开 HTTP、管理路由、WS/MCP transport 文件；保留 re-export | 路由、鉴权、OpenAPI、`/healthz`、前端和图标嵌入一致；`cargo build --release` 通过 |
| **PR 2：存储与类型** | 先拆 `db.rs`，再按请求日志、统计、目录 SQL、计价、MCP Token 切分；拆 `models.rs`；不重写 SQL | 用一次性 PG 检查日志两端过滤与计数、目录 CRUD 与热加载、计价与事务；原迁移文件无改动 |
| **PR 3：共享应用服务** | 移除 MCP/WS 对 `web/*_api` 的反向依赖；共享 `service` 的 DTO 和操作；拆遥测和订阅；完成依赖方向检查 | 同一参数经 HTTP/WS/MCP 返回的结果和可见字段，符合各自原有的契约；旧调用继续可用 |
| **PR 4：模型网关拆分** | 拆代理、重试、SSE、计量、finalize；移动路由阶段；拆脚本 compiler/runtime 与 Redis 设施；最后清理临时兼容路径 | 脚本和网关回归测试通过；连接中断、超时、流首 Token、各计费尝试与基线一致；结构批不改调度和缓存策略 |
| **PR 4a：内存与调度限界** | 有界的脚本准入、前后台配额、计价并发、HTTP 缓存与响应体预算；单独验证取消和回收 | 队列、在途任务、缓存可验证地受预算约束；突发与冷却时的 RSS 可对照；前台尾延迟不被后台拖垮；计价与日志完整 |
| **PR 4b：脚本热路径** | 调优 VM/factory 缓存，复用安全的编译产物，减少 Rust↔JS 复制和 SSE 等待；按剖析结果处理快照和次要驻留 | 对照 §4.4 的稳态、尾延迟、CPU、吞吐和行为门槛；每项可独立回退 |
| **PR 5：MCP 单源契约与 `op` 快路径** | 先用注册表对齐现有 `code` 路径的路由、权限和 OpenAPI（行为不变），再在同一 `/mcp` 上加 `op`，上线 health / logs / attempts / resolve 和查询式发现，结果统一为新格式 | `op` 与 `code` 都通过协议与护栏测试；B1/B2/C1 有实测数据；挂载路径、配置、认证不变；结果格式变更列入发布说明 |
| **PR 6：组合与调优** | 只固化基准中命中的调查/比较配方；必要时加有界 read batch；调整结果投影、预算和宿主注入 | 达到调用数、上下文、正确性、内部负担的门槛后才合并；每项独立提交，回退即 revert，不保留运行时开关或旧格式分支 |
| **后续独立 PR：写入** | 有真实需求后，另行确定授权、预览、revision、幂等、审计和事务策略 | 在隔离库验证确认、重复提交、冲突、超时、回滚；涉及生产行为或迁移的另行确认 |

运行时基线从 PR 0 开始。PR 4a/4b 在对应代码完成纯结构迁移后单独对照，避免把重组、限额、热路径的效果混在一起。PR 5 可在 PR 3 的服务边界稳定后先做本地样机，不阻塞网关和运行时批次；合并时仍然把结构和语义分开。

每个批次至少运行：

- `cargo fmt --all -- --check`
- `cargo clippy --all-targets --all-features -- -D warnings`
- `cargo machete`
- `cargo test --locked`

相关批次另跑用临时 PostgreSQL 的 catalog、日志、billing、WS 集成测试。MCP 额外测试：协议协商、分页与投影、错误结构、认证与脱敏、超时与预算、只读策略。发布前验证前端构建、嵌入，以及现有的四平台/双架构 CI。

结构类 PR 可单独 revert。不动数据库时，回滚不需要反向迁移。MCP 的改动按提交独立 revert，不依赖第二个入口回退。计划阶段不改业务、发布、部署，也不碰生产数据。

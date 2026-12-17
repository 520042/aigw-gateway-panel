# 需求台账 · REQUIREMENTS-LEDGER

**这个文件是判据。每次改动之前先读它，改动之后回来更新状态。**

规则：

- 每条以 `R<编号>` 开头，**原文引用**用户原话，不改写、不概括。原话是唯一验收基准。
- 状态只有四种：`已交付` / `部分` / `未开始` / `被推翻`。`部分` 必须写清差哪一点。
- 「证据」列必须可复核：测试名、截图路径、命令输出。没有证据就是 `未开始`。
- 我把需求做错了的时候，**保留原条目并把错法记在「走偏记录」里**，不删。

来源文档：`REQUIREMENTS.md`（P0–P9 硬约束，永不作废）、`.workbuddy/memory/2026-10-19.md`（自定义 API 原型规格）、`PLAN-2026-11-20-SOURCE-FORM.md`、`PLAN-2026-11-20-GROUPS.md`。

---

## W6 · 冻结条款逐条回扫（2026-12-06）

回扫对象：`REQUIREMENTS.md` §2（P0–P9）、§3（明确不做）、§4（12 条硬性约束）、§5（验收主链路）。判据是**代码里能找到的机制 + 测试名**；找不到证据的写「未完成」，不拿「设计上支持」顶替。

### §4 硬性约束（12 条）

| # | 条款 | 现状 | 证据 / 缺口 |
|---|---|---|---|
| 1 | 不改写已执行的迁移、不删库、不覆盖用户配置、不自动访问真实上游 | 成立 | `gateway-storage/src/migrations.rs` 只追加 `include_str!`（001–039，039 为 package wire 新增）；`apply` 按已应用集合执行；没有任何迁移 `DROP TABLE`/重写历史；配置写入只经 `configdoc.rs` 的「预览 → 确认 → 备份」路径（`tests/agent_config.rs`）。真实上游调用只在客户端显式请求时发生。 |
| 2 | 凭据只经授权/录入渠道进 Vault；源码/样例/测试/截图/日志无可用凭据；测试凭据运行时生成 | 成立 | `gateway-credentials`（DPAPI 封装）；`tests/boundaries.rs::plugin_list_reports_the_catalog_without_credentials`、`management_and_client_tokens_are_not_interchangeable`；登录/订阅测试的 token 均为运行时生成（`tests/loopback_login.rs` 等）；市场安装记录只存 sha512/integrity。 |
| 3 | 平台差异进接入模块；宿主统一安全/凭据/日志 | 成立 | `gateway-relay/src/adapters/*` 与 provider 包宿主（`gateway-provider-host`）；DNS/IP 防护与日志脱敏在 `gateway-relay/src/security.rs`，各适配器不重复实现。 |
| 4 | 不把声明式描述符说成可执行；不把改名说成协议转换 | 成立 | 市场条目暴露 `supported`/`runnable`/`blocked_reason`（`market.rs`），安装≠执行；适配器只在真实请求形状对上时标 `chat/stream/tools`（`SOURCE-MATRIX.md` 与 `CLIENT-RELAY-CREDENTIALS.md` 逐源标注）。 |
| 5 | 不凭空假定平台协议/授权流程；证据不足列「待资料确认」 | 成立 | 登录/凭据文档只写实测过的端点与形状，未实测的标「未完成真实验收」（`CLIENT-RELAY-CREDENTIALS.md` 第 82/130 行、`SOURCE-MATRIX.md` 第 81 行）；W4 也没有臆造 `agents` 槽位的落点，而是列出不渲染。 |
| 6 | 每阶段报告：改了什么/为什么/命令与结果/截图/遗留 | 成立 | `CHANGELOG.md` 每条都按这四段写；本轮 W4 条目的证据列到测试文件与数量。 |
| 7 | 推送 Git、真实服务调用、订阅授权、部署需明确授权 | 成立 | 本轮没有 `git push`、没有真实上游调用、没有部署；提交/推送仍需用户逐次授权。 |
| 8 | 接入源配置可部署到服务器；不得写死 `127.0.0.1` | 成立（有两处受控例外） | `ProviderConnectionInput.base_url` 由操作者提供，服务器部署时用服务器可达地址；无开发者机器路径依赖。例外一：page 包的本地服务/页面会话走 loopback（它是控制台自己的 UI，不是接入源）；例外二：`agent.rs::base_url` 在没有 `Host` 时回退 `127.0.0.1`（HTTP/1.1 必带 Host，正常路径用请求 Host；操作者也可显式填 base_url）。两处都不写进接入源配置。 |
| 9 | 已输出的流绝不自动重放；不透明重试默认禁止 | 成立 | `tests/failover.rs` 覆盖「首字节前换下一个成员」与「已发字节后不重放」（`a_refused_body_is_not_replayed`，约束 9 写进测试注释）；Chat/Messages 的聚合路径不会重发已写事件。 |
| 10 | 只有模拟测试的来源标「未完成真实验收」 | 成立 | 文档与矩阵逐源标注；目前真实跑通的只有 web-glm 一条链路（登录→入库→绑定→真实对话），其余平台仍按此口径标注。 |
| 11 | 多模态只透传/等价转换；不解码、不落盘、日志只记类型与数量 | 成立 | `tests/multimodal.rs` 3 项（OpenAI parts 原样上行、Anthropic image 块转 canonical、未知 part 显式拒绝）；请求历史 metadata-only tripwire 不含 body；适配器不做图片解码。 |
| 12 | 插件工具可经 MCP 暴露，但网关不执行模型返回的工具调用 | 成立 | `mcp.rs` Streamable HTTP（`initialize`/`tools/list`/`tools/call`，JSON-RPC），`tests/mcp.rs::initialize_advertises_tools_and_nothing_it_cannot_provide`；`tools/call` 只响应调用方显式请求，Chat/Messages 仍只透传工具协议。 |

### §2 P0–P9

| 阶段 | 状态 | 依据 / 缺口 |
|---|---|---|
| P0 需求冻结与可恢复基线 | 已交付 | 本文件与 `REQUIREMENTS.md`；备份/恢复演练记录在 `OPERATIONS.md` 与 ledger 12-02 条。 |
| P1 底座正确性修复 | 已交付 | 迁移兼容、字段映射、检测语义分离、备份恢复均有测试；`storage` 列表 tripwire 防列名漂移。 |
| P2 接入模块边界 | 已交付 | Provider 连接 + 包执行归属 + 路由组三概念分离（`provider_connections.rs`、`groups.rs`、`market.rs`）。 |
| P3 普通 API 来源 + 一个客户端反代来源 | 部分 | API 源已有真实调用：Agnes（API Key，Chat/Anthropic/Responses 三入口，含流式）与 Cloudflare Workers AI，证据见 `FULL-COMPARISON-2026-12-06.md` 实测记录；客户端反代有 web-glm 真实链路。32 条 package 连接另做了非流式冒烟（21/32 为 200）。其余车道仍缺真实账号（`SOURCE-MATRIX.md`）。 |
| P4 订阅来源授权→续期→重启恢复 | 基本达成 | 账号、自动续期、绑定、重启恢复机制齐（`subscriptions.rs`/`login.rs`）；**atomcode / qwenwork / trae-cn** 已走完「导入最新凭据 → 包 `auth.refresh` 续期 → 模型 → 真实调用 → 网关重启后仍可调用」。其余平台多数仍缺真实账号或已过期；导入账号现在会按已安装包自动带 `package_ref`，不再落到通用 `not_refreshable`。 |
| P5 三种入站 + 图文 | 已交付（机制+真实证据） | `/v1/chat/completions`、`/v1/messages`、`/v1/responses` 三条入口；文本、图片 parts、工具透传。真实账号（trae-cn / Doubao-Seed-2.1-Pro）实测：同一张 64×64 字母图在 **Chat、Anthropic Messages、Responses** 三个入口都答出 `X`；Responses **流式**事件序列完整（created→output_item.added→content_part.added→delta→done→completed，无伪造 `[DONE]`），带图流式同样 completed。 |
| P6 目录/别名/路由/检测 | 已交付 | `/v1/models`、别名与降级链、策略组、检测状态；`tests/route_chain.rs`、`route_groups.rs`。 |
| P7 控制台收敛 | 已交付 | 六个页面 + 抽屉；本轮补齐插件面板/菜单/接管页仍在这一 IA 内。 |
| P8 本地+云端部署闭环 | 部分 | `scripts/build.ps1 -Task release` 产出可重复构建；**未部署到外部服务器**（需用户授权，见 §4.7）。 |
| P9 最终交付审查 | 基本达成 | API 源（Agnes 三入口、Cloudflare）、客户端反代（web-glm）、订阅来源（atomcode / qwenwork / trae-cn：导入最新凭据 → 包 `auth.refresh` 续期 → 模型 → 真实调用 → 网关重启后仍可调用）均有真实证据；图片输入与流式 Responses 也已真实调用。订阅链的「授权」一步用的是参考项目已完成的登录态导入，不是本网关重新走平台授权；失败车道按平台/账号事实记录。 |

### 本轮新发现的偏差（已修 / 待处理）

- **已修**：页面 `options` 原先写控制台 `localStorage`，中间件读服务端存储——两边不是一份数据。W4 改为页面会话令牌读写 `store.package_options`。
- **历史待处理项，后续已有证据**：本轮当时还缺真实 Responses 或图片输入；12-08 变更记录补了 trae-cn 三种入站图文及流式 Responses，见上表 P5。12-12 未重跑真实平台；这不代替本网关发起平台授权的 P4/P9 门槛。

### 2026-12-12 · 历史 M0–M7 再审

> 「你确定之前从 M0 到 M7 的功能全部处理完了吗，全部梳理一遍，然后再好好完善一下」

M 编号只用于追踪历史缺口，正式放行仍按 [REQUIREMENTS 的 P0–P9](REQUIREMENTS.md)。本轮比对历史审计、现行实现和测试，**尚未全部完成**。

| 旧里程碑 | 当前可核对的交付 | 未完成或不能替代的证据 |
|---|---|---|
| M0 · 契约、双鉴权、Vault、连接、模型检查、请求记录 | `auth.rs`、Vault、Provider 连接 API、`tests/boundaries.rs`、`tests/retirement.rs`；旧 Sources 路径已按 R25 退役。新增管理端逐模型 `model-check`：独立二进制与假上游验证同步无对话、有效文本／拒绝／空白三态、精确连接和请求记录。真实浏览器从连接模型行发起检查。 | 这是按需短文本检测的本地验收，不等于持续健康监测、原包逐类验收或 P9 真实平台调用；旧批量验证接口仍退役。 |
| M1 · 插件契约、注册、请求映射、指纹 | 插件 API／注册表、relay `local_upstream` 测试、`provider_connections.rs` 校验原包身份与执行指纹。活动版本与匹配原活动版本及摘要的跟随连接在同一事务更新，回滚以当前活动版本为前提。新启用候选的摘要不符或依赖安装失败时不激活；跟随连接改绑到新版本时其旧目录与协议类型同事务撤下。 | O1 的回滚完整预检、统一依赖/能力就绪、显式跟随／固定策略（含固定到当前活动版本）、权限差异预览、执行指纹变更后的目录失效提示及全部在途撤销仍待收口。 |
| M2 · 访问 Key 与归属 | `attribution.rs`、请求记录、路由组 Key 授权；`group_controls.rs` 覆盖已授权、拒绝及目录过滤。 | 默认限流及配额已按用户要求撤销；组访问授权不是配额。 |
| M3 · 响应适配 | 2026-12-12 已补第一方描述符的非流式 JSON `response_fields`；`response-map-integration.mjs` 在隔离新二进制上验证 Chat／Messages／Responses 客户端实收映射字段、用量记账及未配置映射的反向对照。`tool-usage-integration.mjs` 另验证三入口对同一 `tool_calls` 回答的透传与用量记账，且网关不执行工具。另有显式协议转换、`package_wire`、`multimodal` 与 P5 历史真实图文证据。目录和协议类型同事务落库，旧连接修订的同步结果不得覆盖新配置；原包 OpenAI SSE 与 Responses 均已有回环截断负例，半截回答记失败且不重放。 | 映射只支持已知文本完成字段及用量；不覆盖 SSE、原包、工具字段、厂商错误封装或任意协议转换。Anthropic 上游流式工具参数分片已于 2026-12-17 组装（`PlatformAdapter::read_stream` + 聚合器按 index 合并，单测覆盖）；跨入口的流式终态与工具流式参数仍待收口。 |
| M4 · 插件宿主 | `gateway-provider-host` 已运行 Magpie 原包，并有本地协议与负例测试；本轮补了显式停用的三入口准入。 | 原包宿主不等于通用 `AdapterKind::Sidecar`；完整在途撤销和 Linux 环境隔离、依赖及部署尚待验收。 |
| M5 · 指标与日志 | 管理指标、结构化日志、请求、尝试和未发送记录已有实现。`observability-integration.mjs` 在隔离网关和回环假上游验证 Chat／Messages／Responses 三个非流式入口的 200、429、404 各有一条关联日志，指标只增加已转发的六次请求。Responses 成功响应保留网关请求 ID。 | 未覆盖各入口全部流式、取消和包失败场景；分布式追踪无交付证据。 |
| M6 · 运维 | Windows 构建；2026-12-12 在隔离库实测 schema 44 目录备份→校验→恢复→沿用原客户端 Key 调用回环假上游，确认手动路由组、DPAPI 凭据和请求记录均可用，见 [CHANGELOG](CHANGELOG.md)。 | 同机器同账户 Windows DPAPI 通过；本轮未验 ZIP 或跨账户迁移。Linux／容器实机未独立验收；容器最终阶段未随包提供 Node。本轮本机未发现 Docker 命令，WSL 未能列出可用发行版（退出 1）；未安装系统组件或部署外部实例。 |
| M7 · OAuth 和续期 | `oauth.rs`、`subscriptions.rs`、包授权及回环夹具；历史记录有导入的订阅凭据续期、调用和重启后再调用。 | 导入已有登录态不等于由本网关发起并完成真实授权；12-12 已补登录绑定隔离（`loopback_login`、`plugin_hooks`），三入口 Magpie 指定账号经同平台双连接本地回归（`magpie_accounts`），目标不可用时不换号。原包对话凭据轮换已验证下一请求及本地进程重启后生效；通用／预设 OAuth 未改，其他钩子与续期路径的代次统一及真实授权仍待验收。 |

本表保留各项验收的范围；本轮模型检测、目录事务和三入口日志均已用隔离新二进制与回环上游复验，浏览器实操只覆盖 Provider 模型检测。各检查点及门禁日志见 [CHANGELOG](CHANGELOG.md)，不把本地机制证据当成 P9 真实平台验收。

---

## A. 接入源页结构

### R1 · 已接入的源要能折叠

> 「已接入的源也要有可展开的模式，如果后期接入源比较多，你这里就显得很混乱。」

状态：`已交付`。`Sources.tsx` 的 `configured-toggle` + `Collapse`，默认在 ≤3 条时展开（`SOURCES_FOLD_THRESHOLD`），选择存 `localStorage`。
证据：`.local/review/32-sources-folded.png`；`ui-audit` 的 sources 页探测。

### R2 · 添加流程是「先选分类，再选该分类里的源」两级

> 「添加上游一块。我觉得第一栏应该是选择分类，第二栏是该分类内部可以选择的接入源。」

状态：`已交付`。`AddSourceDrawer`：`.drawer-groups`（分类，横向条）+ `.drawer-items`（平台列表）。
证据：`.local/custom/H-phone-open.png`、`.local/custom/J-{official,subscription,client,charity,free}.png`。

### R3 · 三个分类不能平铺在添加源里

> 「也不用把三个分类放在接入源。主页，这样显得。很拥挤，很混乱。」

状态：`已交付`。分类收进抽屉的分类条，页面主体只有「已配置上游」「授权」「模型路由」三个 panel。

---

## B. 自定义端点（**这一条我做错过，见走偏记录**）

### R4 · 自定义只需要三个字段：协议、端点、API Key

> 「我要的自定义，你看看我们的记录，我说的是只需要选择协议、端点和 APIKey」

**这是完整规格，不是「大致这样」**：

| # | 字段 | 说明 |
|---|---|---|
| 1 | 协议 | 必须真的影响出站请求：路径、鉴权头位置、请求体形状、流格式 |
| 2 | 端点 | 一个 URL 输入框 |
| 3 | API Key | 一个密钥输入框（写入 Vault，不回显） |

**明确不要**：名称输入框（从端点主机名派生）、适配插件下拉（由协议决定）、模型 ID 文本框（端点自动拉取）、模型验证开关、启用开关（新建即启用）、`allow_private`。

状态：`已交付`（2026-11-21）。`CustomEndpointDrawer.tsx`，抽屉标题「自定义端点」，字段只有协议（两张卡片）、端点地址、API Key。

派生而非询问的部分（写在组件头注释里，每条都说明理由）：

| 字段 | 来源 |
|---|---|
| `name` | 端点主机名（非默认端口才带端口），`nameFromUrl()` |
| `plugin_id` | 由协议决定：`openai-compatible` 或 `anthropic` |
| `models` | 不发送，保存后由网关拉取；抽屉里提供手动拉取按钮并显示结果 |
| `enabled` | 恒 `true` |
| `allow_private` | 恒 `false`（本表单不提供内网开关，探针与保存用同一策略） |

证据：
- `web-src/tests/customEndpoint.test.tsx`（12 项，全绿）：断言「恰好三个字段」且**不存在** `source-name`/`source-form`/表单内 `select`/模型 ID/启用开关/模型验证——这条在有人把入口接回 `SourceForm` 时会立刻失败。
- 浏览器实测（412×915、1440×900）：`fieldCount: 2`（两个输入框）+ 两个协议卡片，`hasNameField: false`。
- 截图：`.local/custom/K-phone-{1-open,2-anthropic,3-probe}.png`、`K-desktop-*.png`。
- `ui-audit` 新增 `drawer-custom-endpoint` 步骤，三视口全 PASS。

### R5 · 协议选项必须真实可发

> 派生自 `REQUIREMENTS.md` §4：「不凭空假定订阅平台、客户端协议或授权流程」+「只有模拟测试、没有真实平台授权与调用证据的来源，必须标注『未完成真实验收』」。

「协议」下拉里的每一项都必须有对应的出站实现。当前网关只有 OpenAI 兼容出站；`/v1/messages` 只有**入站**（把 Anthropic 请求翻成 OpenAI）。所以要做 Anthropic 出站适配器，否则不能出现这个选项。

状态：`已交付`（2026-11-21）。

**OpenAI 兼容**：`openai-compatible`（原有透传）。

**Anthropic**：新增出站适配器 `crates/gateway-relay/src/adapters/anthropic.rs` + 清单 `examples/plugins/anthropic/plugin.toml`。区别不止路径：`/v1/messages`、`x-api-key`（非 Bearer）、必需头 `anthropic-version: 2023-06-01`、`system` 提到顶层、`max_tokens` 必需、工具用 `input_schema`、工具结果转 `tool_result` 块、SSE 是具名事件 + `content_block_delta`。

**端到端实证**（本地假 Anthropic 上游，非真实厂商账号）：

上游实际收到：

```json
POST /v1/messages
x-api-key: sk-ant-test          (authorization: null —— 没有发 Bearer)
anthropic-version: 2023-06-01
{"max_tokens":16,"messages":[{"content":[{"text":"hi","type":"text"}],"role":"user"}],
 "model":"claude-3-5-sonnet-latest","stream":true,"system":"Be terse."}
```

网关返回给 OpenAI 客户端：

```json
{"choices":[{"finish_reason":"stop","message":{"content":"Hello.","role":"assistant"}}],
 "usage":{"prompt_tokens":9,"completion_tokens":3,"total_tokens":12}}
```

`end_turn → stop` 的翻译、流式聚合、用量统计都已实测。同时发现并修掉一个通用缺陷：`aggregate.rs` 原来用 `self.usage = usage` 整体覆盖，而 Anthropic 的输入/输出计数分两个事件到达，导致每条回复的 `prompt_tokens` 都是 `null`；改为按字段合并后为 `9`。

**未完成**：没有真实 Anthropic 或第三方 Anthropic 兼容代理的凭据，**未做真实验收**；工具调用的 `input_json_delta` 分片参数已于 2026-12-17 组装（`read_stream` 跨帧累加，Chat 主循环 / aggregate / package 三处接入），见 CHANGELOG 2026-12-17 条。

### R6 · 记录里的原型规格（历史依据）

> `.workbuddy/memory/2026-10-19.md:58`：「**自定义 API 弹窗**（CherryStudio 式）：名称/协议(OpenAI兼容|Anthropic协议)/URL/Key → 保存并同步模型（GET {base}/models，8s 超时 AbortController 防卡死，失败 live 兜底）；编辑回填 + 删除。」

R4 在此基础上去掉「名称」，保留「保存并同步模型」。旧项目实现见 `aigw2/crates/aigw-server/src/models.rs:13` `custom_to_spec`：`format` 取 `openai|anthropic`，anthropic 走 `/v1/messages` + `StreamDialect::AnthropicSse`。

状态：`参照`。

---

## C. 模型与分组页

### R7 · 凭据与授权页改为「模型与分组」

> 「凭据与授权这页也没啥用，改为模型与分组，可以预览每个接入源的模型包括模型的协议实现，可按每个源展开折叠；可以自定义路由分组，先弄上auto与free分组」

状态：`已交付`。`ModelsAndGroups.tsx`，每源可折叠，展示模型 + 协议实现；`auto`/`free` 两个组已 seed。
证据：`.local/click/13-models-page.png`、`14-group-added.png`。

---

## D. 概览页

### R8 · 概览不显示单条请求明细，改流水线图

> 「概览界面不要把请求具体信息显示出来，可以显示一个流水线图，以图文的形式展现之前请求过的一个模型、流逝时间，包括每个模型的占用。」

状态：`已交付`。`InFlightGuard` + `gateway_model_in_flight`；insights 端点带 `coverage.complete`。

### R9 · 概览自动刷新

状态：`已交付`。30s，仅前台（`document.visibilityState`）。

---

## E. 工作方式（用户对我提的要求）

### R10 · 每次改动必须真的点击、截图、查验

> 「你为啥每次都不自己点击浏览截图查验呢？？」
>
> 「这些关于测试的方法和步骤，你都要记下来。后续每一次整改之后，你都要现测一下」

状态：`已交付`。`UI-VERIFY.md`（三条铁律 + 陷阱表）+ `scripts/ui-audit.mjs`（三探针、五页三抽屉、两视口，探针自身用注入缺陷证明过）。

### R11 · 改动要符合要求，不许以最小改动敷衍

> 「我每次跟你说什么的时候，你无论改动大小，一定符合我要求来做，而不是每次就以最小改动来做。」

状态：`进行中`。本文件就是为此建立。违反一次记一次在「走偏记录」。

---

## F. 分类准确性

### R12 · 官方 Key 里不能有非厂商签发的 Key

> 「上游源分类还是有问题，官方key里还有不是正规官方的」

状态：`已交付`（2026-11-21）。9 个第三方转售商 official → charity；Vercel / 腾讯云 MaaS / PPIO 三个厂商自营聚合保留在 official（它们运营自己卖的那个端点）。
证据：`a_reseller_is_not_filed_as_an_official_key`；API 实测 official 90 → 81。
走偏记录：迁 140 个条目时只用 `api-` 前缀分类，没看参考项目 notes 里「聚合网关」的自述。

### R13 · 订阅反代里不能有客户端反代

> 「订阅反代里混了客户端反代的」

状态：`已交付`（2026-11-21）。判据用 `REQUIREMENTS.md` §1.1：绑客户端协议适配器（cloudcode / devin / kiro）且凭据来自客户端的，属 client。sub-antigravity、sub-devin、sub-kiro 已移入 client；只改 group 不改 id，避免已有源失联。
证据：`a_client_protocol_adapter_is_never_filed_as_a_subscription`；API 实测 sub 14 → 11，client 32 → 35。

### R14 · 客户端反代要能走通授权登录

> 「客户端反代现在都无法正常跳转授权登陆」
> 「不要再出现这种出错还给我正常输出的」

状态：`已交付（5 个平台实测打通）`（2026-11-21，第二轮修正）。

**我第一版的结论是错的。** 我当时把「我们的请求收到 4xx」写成「上游拒绝自动登录」，还据此加了 `login_refused` 字段和「登录已被上游拒绝」徽章。用户装了 WorkBuddy 截图反驳后我去查参考实现，事实是：

| 平台 | 我们发的 | 参考实现 | 实测 |
|---|---|---|---|
| WorkBuddy | 无 query、无 `X-No-*` 头 | `?platform=workbuddy` + 四个 `X-No-*` | 修正后 **200 + authUrl** |
| Cline | `api.cline.bot` JSON | `api.workos.com/.../authorize/device` form | 修正后 **200 + user_code** |
| MiniMax | 不存在的 `agent.minimax.cn/v1/device/*` | `account.minimax.cn/oauth2/device/code` form+PKCE | 修正后 **200 + user_code** |
| Qoder | 不存在的 `deviceToken/create` | 本地拼授权 URL，轮询 `openapi.qoder.sh` | 修正后 **200 + 授权 URL** |

三层根因（逐层掩盖）：端点参数错 → `device_login_request` 硬编码 `Content-Type: application/json` 覆盖了 form → `security::base_url` 拒绝带 query 的 URL（它守的是聊天目的地），校验在请求发出前就 400，又被错误归因成「平台拒绝」，所以日志里一条上游响应都没有。

证据：`CLIENT-RELAY-REFERENCES.md`（逐源对照，带路径行号）；实测输出见该文件 §6。

**仍差的**：另外 30 个客户端反代源里，15 个在参考实现中有可代跑的登录流程（见该文件 §1），13 个需要人介入（扫码/短信/读客户端存储，§2），6 个参考项目里根本没有实现（§3，不能假装有）。

**补记（2026-11-23）**：这批里最硬的一类——回调被平台钉死在 `127.0.0.1` 的 9 个——已实现 7 个。做法是网关为每次登录临时绑一个本地端口（`gateway-control/src/loopback.rs`），把 `http://127.0.0.1:<port><path>` 交给平台。trae×2、accio×2、antigravity×2、lobster 现在都能「点登录 → 浏览器授权 → 回调 → 落账号」。`apk-raccoon` 仍是 manual：它要 `office-raccoon://` 自定义协议，由操作系统分派，网关收不到。

**这 7 条仍是「未完成真实验收」**——模拟端到端测试通过（`tests/loopback_login.rs`，9 个用例），但我没有这些平台的账号，没走过一次真实授权。

**「必须同机」已被绕过（2026-11-23 下午）**：`POST /api/v1/subscriptions/login/{id}/callback` 接受浏览器地址栏里整条回调 URL，投递到真实回调写的同一个槽位，收尾逻辑完全共用。参考依据：Agent2API `api/session.rs:467-503`（并把它作为其网页端对 Trae/Accio/CodeArts 的正式兜底）、trae2api-cn 本机转发助手、CPA-Manager「粘贴回调 URL」模式。因此部署形态不再是障碍。

### R15 · 搜索要覆盖全部同类平台

> 派生自 R12/R13 的排查过程：搜索 `MiniMax` 只显示 2 条，客户端反代那条被丢弃。

状态：`已交付`（2026-11-21）。搜索结果跨分类并标注所属分类。
证据：`shows every match across categories when searching`；浏览器实测返回 3 条。

### R16 · 调研必须联网，不能只查本地快照

> 「我刚才让你在网络上去寻找有没有参考项目的相关更新或者其他一些反代的项目，你有自己搜索过吗？还是说你只是在本地查找？」

状态：`已交付`（2026-11-22）。

**我之前的错误**：把「本地 `_refs/` 有 44 个目录」当成「我已经调研过参考项目」，从没联网核对。`_refs/` 是 2026-10 前后的快照，此后社区出现了规模大得多的项目（`router-for-me/CLIProxyAPI` 59k 星、`musistudio/claude-code-router` 38k 星，本地都没有）。

**已做**：GitHub REST API，50 组关键词，去重 3,549 个仓库，筛出 139 个 2026 年在更新的相关项目，深度阅读 4 个（逐个文件读源码）。结果写入 `NETWORK-RESEARCH-2026-11-22.md`。

**结论（没有推翻已交付设计，但找出三个真实缺口）**：

| 缺口 | 证据 |
|---|---|
| 本地凭据导入未实现 | `WindsurfAPI` 有 5 条凭据路径，其中 2 条读客户端；`agent-cli-to-api` 全部读 `~/.codex/auth.json` 等。我们的 `LoginKind::OneClick` 在枚举里但无实现 |
| 账号池面板太薄 | `CPA-Manager-Plus`（4.1k★）专门做这件事；`Soju06/codex-lb`（3.5k★）自带 dashboard。我们的 `SubscriptionAccount` 已有 `status`/`last_refresh_*`，数据在但界面没展示 |
| 分类模型缺「一平台多 host」 | Windsurf 有 `server.codeium.com` + `server.self-serve.windsurf.com` 互为 fallback；Kiro 有 `runtime.{region}.kiro.dev` + `q.{region}.amazonaws.com` |

### R17 · 每条登录链路必须走到「真实发一次对话」

> 派生自 `REQUIREMENTS.md` §5 验收主链路。

状态：`已交付`（2026-11-22）——**第一条走完**。

`web-glm` 游客登录 → 账号入库 → 建源 → 绑定账号 → 客户端 key → `/v1/chat/completions` → GLM 真实返回 `"OK"`；流式发出标准 OpenAI chunk + `[DONE]`。

走通时修掉 5 个拦路缺陷（源必须有密钥才能建、对话不算订阅账号、插件 cookie vs bearer、缺三个必需头、content 必须是块数组）+ 1 个影响所有 adapter 平台的架构缺陷（`eof_completes_stream` 让 `stream:true` 静默变 `false`，且流式分支从不调用 `adapter.read`）。

**仍差**：只有 web-glm 一条。另外 6 个已验证登录的平台（cline/minimax/wb×2/qoder/kiro/loomy）没有对应 adapter 的端到端验证——它们的 adapter 是否也有同类字段形状问题，只有真实账号能发现。这一条保持 `部分`。

---

## G. 接入源插件（2026-11-25）

### R18 · 读 magpie 完整功能文档并梳理

> 「看一下magpie-完整功能文档-2026-11-25.md」

状态：`已完成`（2026-11-25 复核修正）。

**更正**：此前记「该文件已不在工作区」是错的。它不在 `C:\Users\liang.zhao\Downloads\网关项目\`，而在同一项目的 **D: 盘 git worktree**：

| 项 | 值 |
|---|---|
| 路径 | `D:\Users\liang.zhao\AppData\Roaming\SPB_Data\.zcode\worktrees\68d7\网关项目\magpie-完整功能文档-2026-11-25.md` |
| 大小 / 行数 | 116,827 bytes / 1,432 行 |
| sha256 | `51237fac36d0b3791d42a50c15eb0e3f3379d52b736eee5758db6bcd28f57f8b` |
| 快照 | `yetone/magpie@5a62ff9`（2026-11-25 14:48 +0800）、`magpie-community/plugins@bbd3a2e` |

已逐章读完（§0–§20 + 附录 A/B/C），并非摘要。v1 计划里与文档冲突的事实（如「52 个 provider 插件」）已在计划 v2 修正为「45 个本地 provider 包 / 52 条 registry 条目 / 72 个 provider id」。上游源码 `83f061e` 与引用副本（`网关项目/magpie_docs/`）继续作为细节复核材料。

### R19 · 梳理"现在项目想要的功能"

> 「里面很多功能都是现在项目想要的」

状态：`已交付`（梳理）/ `未开始`（实现）。差距矩阵与优先级在 `PLAN-2026-11-25-SOURCE-PLUGINS.md` §4（v2 已按文档全文增补目录韧性、模型元数据、凭据导入、同 id 冲突等行）；明确**不做**：Agent 控制台、92 个 Agent、Bun 运行时、iframe 页面插件、Agent 配置手术（本轮）；**撤回** v1 的「网关密钥能力矩阵」（产品边界不做限流配额）。

### R20 · 尤其是接入源插件

> 「尤其是接入源插件」

状态：`部分`（只到规划）。计划把接入源插件拆成 P0 契约 → P1 声明式 → P2 WASM 宿主 → P3 分发 → P4 面板 → P5 观测；v2 在 P0/P1 增了**目录韧性**（last-good/定时刷新/弃用宽限）与**模型元数据 + `/v1/models` 富字段**，新增 D9（凭据默认只读、接管显式）、D10（读数不阻塞聊天）、D11、D12；**代码未开始**。与 `ARCHITECTURE.md:95-100`「不做 Sidecar」的冲突已在计划 §5/§8 裁决为「不做子进程、做 wasm 沙箱」，但**文档措辞已于 2026-11-25 更新**（`ARCHITECTURE.md` §不做的事：wasm 沙箱不算子进程）。

### R21 · 给出完整整改计划

> 「你帮我梳理一下，给出一个完整的整改计划」

状态：`已交付`。`PLAN-2026-11-25-SOURCE-PLUGINS.md`（v2）：R 条目 / 现状证据 / 差距矩阵 / 裁决（D1–D12）/ P0–P5 阶段与验收断言 / 迁移共存 / 既有断言 / 待裁决 Q1–Q8 / 工作量 / 第一批动作 / 文档证据索引。**注意**：计划本身不是完成证据，实现与真实验收仍待做。

### R22 · 依据文档再分析（v1 → v2）

> 「依据这个文档，再分析一下」

状态：`已交付`（2026-11-25）。

产出：
1. 更正 R18 的检索错误，补文档真实路径 / 大小 / 行数 / sha256 / 快照。
2. 计划 v2 新增 §0.1「对 v1 的 13 条实质增量」，包括：目录双源/离线/刷新/弃用、`/v1/models` 富字段、导入即接管、读数不阻塞、`chat.params/usage/events` 等键、同 id 冲突与 `movers`/`min`、签到 6 态、20/30 秒界限与两类 401、request/attempt 字段、SIGTERM drain、供应链规则、规模修正、范围撤回。
3. 现状补证（本轮新查）：`/v1/models` 只有 `id/object/created/owned_by`（`gateway-control/src/sources.rs:769-806`）；`gatewayd` 只处理 `ctrl_c`、Unix SIGTERM 未处理（`gatewayd/src/main.rs:207`）；仓库无 `tar/zip/zstd/flate2` 依赖（D5 因此改用无压缩 `.tar`）。
4. 新增 D9（凭据默认只读、永不回写客户端配置）、D10（目录/额度读取不阻塞聊天）、D11（目录是一等能力、不引入 models.dev）、D12（统一模型元数据契约）。
5. 撤回 v1 的「网关密钥能力矩阵」（§5.1）：我们不做限流配额。

**未做**：任何代码改动；`ARCHITECTURE.md:95-100` 措辞未改。下一批动作见计划 §11。

---

### R23 · 以当前工作树为基线，交付 Magpie 对照与整体整改计划

> 「看一下magpie项目的完整功能」
>
> 「现在项目被改的面目全非，很多的功能与UI bug，这个新项目里面很多功能都是现在项目想要的，你帮我梳理一下，给出一个完整的可供其他AI直接执行的整改计划」

状态：`已交付（规划）/ 实施进行中`。证据：`PLAN-2026-11-26-MAGPIE-REMEDIATION.md` §1 功能地图、§2 当前差距、§3 T0–T6 工单、§3.1 执行状态、§4 验收门禁、§5 交接顺序。现有 UI/后端能力先复验而不是重做；账号归上游源，模型与分组页不重复展示免费模型。截至 2026-11-26：25 项工单中 21 项完成、3 项部分、1 项未开始（剩余 4 项）；T0–T3 全部收口，T4.1/T4.2 完成，T4.3/T4.4 部分完成，T5 全部收口，T6.1 完成，T6.2 部分完成。真实平台验收仍未开始。

### R24 · 按 T0–T6 执行 Magpie 整改

> 「好的，继续吧」（承接 R23 计划；第一批只接 T0/T1/T2）

状态：`已交付（第一批 T0–T2）`（2026-11-26）。

已交付（代码 + 证据）：
- T0 基线：`HEAD=8f7c7da`、87 改/18 未跟踪已记录；隔离数据目录（6 类来源、同名模型、断目录、别名、历史请求）完成备份→恢复→再调用；`backup.ps1` 的 schema 上限 13→16 修复；`verify` exit 0。
- T1.1/T1.3/T1.4：来源六态、显式分组目标、组 CRUD、free 排除持久化；`.local/t1-evidence/report.json` 全部 `true`。
- T1.2/T1.5：五类切换、跨类搜索、单一自定义入口与两协议、A→B 不串态；路由链保存、账号治理、请求调整持久化；`.local/t1b-evidence/report.json` 全部 `true`。
- T2.1–T2.4：`execution.rs` 共用换号/快照策略；Anthropic 遇 task/multihop 明确拒绝；验证读取覆盖 SSE/NDJSON/二进制；清单 `auto_approve_remote_actions=true` 加载即拒绝、宿主硬编码 `false`。
- T3.1/T3.2：登录 flow generation 守卫与 provider 重建已在；`ModelSyncOutcome` 区分 `bind_failed/source_failed/unavailable/sync_failed`；`append_source_account` 原子追加；设备码模拟脚本 12 项通过，并断言登录后目录结果不为 null。
- T4.1：`Provider` 增 `methods`（稳定 id/kind/params/available），旧 `login` 归一化；`/subscriptions/login` 接受 `method` 并拒绝未知/不可用方法；`ARCHITECTURE.md` 增五类标识与所有权。
- T4.2/T4.3：无消费者的 `embeddings/reranking/vision` 声明改为加载即拒绝；同步失败保留上次清单并标 `stale`，成功后清回 `ok`。
- T6.2：Unix SIGTERM + 有界 drain（默认 7 秒，`GATEWAY_DRAIN_SECS` 可调）；Windows 编译通过，Linux 实机未跑。
- 门禁：Rust **482 passed / 0 failed**，契约 51 路径 61 操作通过；前端 typecheck + **257 passed**；设备码模拟 **15 项**通过（含连续闭环与重启）；备份恢复在 schema 22 上通过。
- P1.5 账号池：顺序视图 `GET /api/v1/sources/{id}/accounts`、抽屉重排/移除保存、冷却徽标；Rust/前端测试与浏览器截图各留证据。
- P3 元数据：迁移 022 `source_models`、`catalogue.details`、弃用保留/恢复、模块详情展示；账号级并集与自动刷新未做。
- P4：release 解包启动（health/app/market/Key+`/v1/models`）与 schema 22 备份恢复通过；本机无 Docker/WSL，Linux/container/systemd 与 SIGTERM 未实测。

未收口：
- T3.3 闭环为分段证据（登录→账号；账号→来源→模型→调用→重启），未在同一模拟运行内连成一条。
- T4.3 来源级元数据/弃用、账号级目录并集与单账号同步已做（权限/可见性未做）；T4.4 本地包生命周期仍部分（P3-M 已另记）；T6.2 Linux 实机未跑；T6.3 部分：Kilo 免费池真实目录/非流式/流式/重启已验收；web-glm guest 免费登录后非流式/流式 200（目录同步一次 upstream_request_rejected）；官方客户端反代与付费订阅平台未验收。

---

### R25 · 兼容 Magpie 插件及插件市场

> 「我的项目想要兼容 magpie 的插件，以及插件市场」
>
> 「现在我就是想用现在的框架来加上magpie的插件以及针对插件的兼容性应用，现在你只是添加一个入口，但是关于插件的后续接入，都没有做；现在还没算上插件中的其他分类；你先理解我的需求，然后给我一个完整的整改计划」
>
> 「现有的模型接入源以及接入源页的框架，都不要了，要适配这Magpie项目以及插件来做彻底的整改」

**现行验收（2026-11-30 立，2026-12-02 完成 G6）：旧接入体系整体替换。** 以最后一句为准，不再把 Magpie 当旧接入源页里的附加入口。新版以 Provider 连接和插件执行归属组织来源、账号、目录和转发；旧来源与页面不作为新版正式入口、路由或回退，旧数据仅保留备份／审计。G6 已完成：旧写入口 410、旧选路/目录/主动任务停用、旧前端删除，旧表/凭据/请求只读保留（切换零删除）。此裁决取代历史接入源页和目录流程，但不变更网关定位、账号归连接、模型与账号分工及安全约束。执行以 [Magpie Provider 与插件体系替换计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md) 的 R25-A/B/C/D 与 G0–G6 为准。

**2026-12-03 约束变更（用户裁定）：** 用户原话「桌面能力边界与连图片/多模态一起补，顺带再更新一下约束文件」。据此改 `REQUIREMENTS.md` 三处，并回扫了会自相矛盾的旧措辞。① **P5** 明示为 OpenAI Chat / Anthropic Messages / **OpenAI Responses** 三种入站，内容含**文本与图片**；② **§3 明确不做** 的「不写客户端配置」改为**不自动写**——`agent` 类插件在**逐次确认 + 备份原文件**后可写其他应用配置，写入前必须列出确切路径、越界拒绝；③ **§4** 增第 11 条（多模态只透传/等价转换，不解码、不存储、不落盘，日志只记 part 类型与数量）与第 12 条（插件工具可经 MCP 暴露，但网关仍不执行模型返回的工具调用）。同步更新 `README.md`（能力描述与 agent 一节）、`PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md`（Page/Agent/Tools 三行）、`REQUIREMENTS-DISTANCE-AUDIT.md`（两处）。历史快照类文档（VERIFICATION.md、TOOL-WORKBENCH-UI-EVIDENCE.md、DELIVERY-REVIEW-2026-11-14.md 等）按台账规则保留原样，不回改。**该条「尚未开始」的剩余记录已于 2026-12-04 全部推翻：多模态 + `/v1/responses` 见 CHANGELOG 12-04 第 3 批，agent 写配置（preview/apply + 逐次确认 + 备份 + 路径哈希）与真 MCP server（`POST /mcp`、`initialize`/`tools/list`/`tools/call`）见 CHANGELOG 12-04 第 4 批；各自测试的剩余边界见对应条目，真平台调用仍受账号授权约束。**

**2026-12-02 独立复核（用户要求重新梳理）：** 现状与剩余距离见 `REQUIREMENTS-DISTANCE-AUDIT.md`。要点：市场/G1 连接契约/G3 双闭环（B 型含流式、River A 型目录）/G5 部分已落地并有测试或实测证据；**该条记录的「G6 未开始」已过时**（见下条 G6 完成记录）；Providers 添加仍是 7 字段工程表单（R4 的错误回归），签到开关未做；真实平台验收除历史 web-glm 外均未完成。本轮另修 Anthropic 入口静默第一方回退、执行指纹不校验、市场旧建源入口、备份 schema 漂移四个缺陷。

**2026-12-02 G6 旧体系退场（已完成）：** 按批准计划关闭旧接入链路，**不删除数据**。旧 `/api/v1/sources*` 与 `/market/packages/:id/source` 全部 410 `LEGACY_SOURCES_RETIRED`；新增只读 `/api/v1/retirement/preview`（仅计数，不含凭据）；`RouteTarget::Source` 删除，显式 `@src_`、旧别名、旧分组成员一律 410，裸模型名只在 Provider 连接目录唯一匹配；`/v1/models` 只发连接目录；free 从连接收集并在启动剪旧成员；keepalive 只续期连接账号；登录不再建旧 source；旧 Sources/Subscriptions/号池/验证/市场抽屉前端删除，`LoginDrawer`/`PackageLoginDrawer` 移入 Providers，旧 `#sources` 落 Providers。证据：Rust 工作区全绿（`retirement.rs` 6 项；旧子系统测试删除/迁移）；前端 153；契约 77/93；旧库副本（sources=11/source_models=661/source_accounts=13/aliases=3）切换与重启后计数不变、旧写入口 410、`/v1/models` 无旧模型；backup→verify→restore 后旧行仍在；浏览器复验 zh/en、桌面/390px、深/浅色。剩余：旧号池/legacy verification 代码未物理删除（无入口/无 worker，42 条警告）；旧脚本 49 个仍引用 `/sources`；真实连接调用待真实账号。

**2026-12-03 发现页两套目录：** 用户原话「参考项目里不止这一点啊？是不是漏了？」。magpie 的 Discover 是 `registry.json`（人工整理 158）与 `tagged.json`（GitHub 标签派生 686）的**并集**，并集 809、交集 35；我们早已实现 `/market/tagged`，但前端把它藏在「来源：GitHub 标签」筛选后面（同一筛选还会清空 registry 结果），默认视图两套都不显示。改为默认加载、栏头「GitHub 标签 686」、合计与标签页计数按包名去重取并集（直接相加会显示 844 而页内写 809）。加载失败的根因是**慢不是坏**：同一 7.7MB 文件本机实测 jsDelivr 2s/9s/34s/118s、raw.githubusercontent 69s，而总超时写死 30s；镜像开启时又因缺 `GATEWAY_PLUGIN_DIST_MIRROR` 退回最慢的主源。修：连接/总超时分离（10s/120s）、镜像优先主源兜底、迁移 032 磁盘缓存（重启不再重下 8MB）、失败保留旧副本并带 `error` 标注（5 分钟退避）。证据：Rust 580 过、clippy 零告警；前端 187 过；契约 80/96；浏览器实测 `Discover 809` 与页内一致、686 条渲染、死源重启仍 2.1s 返回并显示「这是本地保存的上一份」，1280/390 无横向溢出。**剩余（已被下一条推翻）：原写「tagged 全是 GitHub 仓库，需构建，不提供安装」——实测 150 条是纯 npm spec（148 个真实存在）、511 条是 github spec，抽 14 个仓库 0 个需要 build。见下条。**

**2026-12-03 page host service：** 补齐上一条的「剩余①」。`page/open` 在包声明 `magpie.page.service{port,option}` 时起 Node 子进程：import 模块 → 找 `{server}` 导出（default 或任一）→ `server({directory: 包目录}, {...options, port})` → 轮询端口直到监听才返回；成功则 `frame_url=http://127.0.0.1:<port>/`，失败保留静态页并把子进程报错读回 `service_error`（界面显示原因）。声明端口被占自动换空闲端口并经 `option` 传入。子进程带父进程看护（Windows 不随父结束子进程，实测留下孤儿占用 8790）；网关被杀 12 秒后端口已关闭。三处实测细节：`--allow-net`/`--allow-fs-write` 必须与 `--permission` 同给才被接受；服务会探测包目录外的机器状态（token-widget 找 tailscale.exe），故服务进程读放开、写限包目录；服务要求 `input.directory`。证据：`magpie-page-token-widget` 打开后 `frame_url=http://127.0.0.1:8790/`，服务自带 index/style/app.js 全 200，iframe sandbox=allow-scripts；Rust 610、clippy 零告警、前端 189、契约 84/100。**剩余：服务网络权限不区分目标；options 仍浏览器本地；安装速度受线路制约；muse-web 枚举期沙箱冲突；agent 写配置未做。**

**2026-12-03 tagged 预览/版本 + 安装失败三因 + page 容器：** 用户原话「点击插件不弹预览」「为啥没有直接显示版本」「安装经常会请求失败」「workbuddy-plus 需要一个新的插件页面」。① tagged 卡片补 `TaggedDetail`（来源/星标/license/最近推送/kind + 安装会取的版本；无发布时说明版本由 commit 定）与卡片版本芯片。② 安装失败三因逐一实测：目录刷新 15s 打 69s 的 raw 且每次打开都刷 → 改为 10s/120s + 镜像回落 + 有缓存时失败不当错误 + 仅在缓存过期时刷新；仓库归档 8.46MB 超 8MB 上限 → 仓库单独 64MB/解压 256MB/4096 文件；GitHub 客户端 90s 而实测需 >290s → 600s，`PACKAGE_DOWNLOAD_FAILED` 带底层原因。`magpie-workbuddy-plus` 修后真装成功（201，304s，版本=commit）。③ 新增 page 容器 `pages.rs`：签发 30 分钟随机 token（非 admin），`/pkg-page/{id}/{token}/…` 提供包内文件并带严格 CSP，iframe `sandbox="allow-scripts"`；`_magpie/bridge.js` 由网关提供且任意深度认；`read` 受包 `permissions` 约束，已实现 providers/groups/requests/usage。④ provider 旁的 page 是附属品：`manifest_plugin_kind` 中 page/middleware/tools 仅在包无模块时才算 kind，否则交枚举、枚举无果再回落；`manifest.page` 决定是否显示「打开页面」。证据：Rust 608、clippy 零告警、前端 189、契约 84/100；页面四类资源全 200、越权 read 403、穿越 400；token 不重复测试抓到 Windows 兜底熵同毫秒重复。**剩余：page host service 未实现（依赖服务的面板会显示服务不可达）；options 仅浏览器本地；安装速度受线路制约；muse-web 沙箱冲突；agent 写配置未做。**

**2026-12-03 tagged 不设独立区块 + 登录入口修复：** 用户原话「为啥单独一列 GitHub 标签？很突兀」「为啥还是没有登录入口？都说了多少次了」。① 独立成栏违背参考项目做法：magpie 把 tagged 按 `package.json` 的 kind 放进同一套 Provider/Middleware/Agent/Tools/Page 货架，kind 过滤器同时统计两套（`provider-plugins.md:276`）。改为 `DiscoverItem` 统一类型 + `taggedCategory()`（hooks→middleware，无声明 kind→provider），货架/计数/搜索/排序都作用于并集，删除独立区块与 `origin !== 'github'` 门控。② 登录入口的真因是入口解析又错了一次：`opencode-orcaterm-auth` 的 `exports["."]` 指向 OpenCode 2.x 工具模块，magpie 插件在 `main`；上一轮的 `declared_entry` 优先 exports 导致枚举为空。改为 `declared_entries` 返回全部候选、逐个试取第一个产出 provider 的。另外包声明 `orcaterm` 而目录是 `apk-orcaterm`，手工别名表漏了——登录入口改走运行时 `providers_runtime`，不再依赖目录 id 对齐。证据：host 10 项单测（含两条回归）、control 全绿、clippy 零告警；前端 188 过（两条测试按新规格改写）；浏览器实测 OrcaTerm 2 个登录按钮、notion-auth 3 个、zszapi 1 个，发现页不再有独立 GitHub 区块。**剩余：muse-web 工厂构造时扫描本机浏览器与沙箱冲突未解；agent 写配置未做；未完成真实验收。**

**2026-12-03 tagged 真正可装（加载器 + GitHub 直装 + 依赖安装）：** 用户原话「都要，而且 686 条 tagged 目录的也需要能安装」。挖出四个「只认一种写法」的缺陷：入口硬编码 `package/index.mjs`（而 `magpie-turn-guard` 是 `src/index.js`）、provider id 只认 `plugin.provider.id`（muse-web 用 `auth.provider`）、扁平点号键 `'chat.headers'` 读不到、声明式类型 `magpie.agent/middleware/page/tools/search/routing` 不认。A 阶段新增 `entry.rs`（`exports`→`main`→`magpie.<hook>`→`index.*`）替换四处硬编码；两个 mjs 加 `providerIdOf` 与 `hoistDotted`；`manifest_plugin_kind` 补声明式并让 `agent` 优先。B 阶段新增 `github.rs`：`github:owner/repo[#ref]` → API 解析 commit sha → codeload 按 sha 取归档，**版本记 commit**、`manifest.spec`/`commit` 各记一份，调用方版本不符返回 409；归档根 `<owner>-<repo>-<sha>/` 与 `pax_global_header` 两处都归一/跳过。C 阶段新增 `materialize.rs`：enable 时解压到 `<data_dir>/plugins/<id>/` 并跑 `npm install --omit=dev --ignore-scripts`（**生命周期脚本从不执行**，与参考项目一致，有假 npm 单测锁定），npm 找不到时探测常见安装路径；依赖失败不算安装失败，界面显示 npm 原话；enable 返回 `dependencies`/`needs_build` 并在物化目录上再枚举一次。证据：Rust **602** 过、clippy 零告警；前端 **188** 过；契约 80/96。真实装通 page/agent/middleware/provider 四类 npm 包 + 两个 GitHub 仓库（版本是 commit）+ `magpie-image-webp`（4 个 `@jsquash/*` 依赖，`node_modules` 实测 2.3M）。浏览器实测 686 条均有可用 Install 按钮、文案已改、失败会显示原因。**剩余：① `magpie-muse-web` 在工厂构造时就 `existsSync` 扫描本机浏览器，权限模型下被拒（沙箱与插件探测本机的冲突，未解）；② page 类无沙箱 iframe 与 bridge 协议，能装不能显示，已标注；③ agent 写配置未做；④ 仍未完成真实验收。**

**2026-12-03 额度趋势与到期预警：** 承接上条。额度原本只存最新一次读数，看不到变化、也不知道会不会作废。迁移 031 新增 `connection_allowance_history`（按小时、留 14 天、`aside` 窗口不入表），后台刷新写趋势点、失败不写（否则「没问到」会画成 0%）；`burn_estimate` 遇到额度回升即截断（那是重置点），样本 <6 或持平时不给估算；新增 `GET /api/v1/allowances`（`hours` 超 336 拒绝而非截断），返回逐时历史、消耗估算与两个 warning：`unused_before_expiry`（≤7 天到期、余量 ≥50%、到期时仍剩 >20%——真正的浪费）与 `expiring_soon`。概览页新面板（折线 + 徽章），Providers 用量面板同源显示；两种空态分开（「无读取器」≠「一切正常」）。证据：Rust 577 过、前端 185 过、契约 80/96；浏览器实测注入曲线/到期/无读取器四种情形，1180 与 390px、zh/en；schema 31 备份 verify 通过，v30→v31 升级旧计数不变。**剩余：仍只有注入的假历史 + 本地假上游，未完成真实验收；历史不回溯，面板已写明。**

**2026-12-03 路由策略（额度到期优先消耗）：** 用户原话「还是需要增加依据额度数据情况来调节的策略，因为有些客户端的返贷，我们要看它的积分情况。比如它有快 7 日或者 3 日内过期的积分，我们就优先去消耗积分」。按批准计划交付：迁移 030（`route_groups.strategy`、成员 `weight`、`connection_allowances`、`connection_cooldowns` 按连接+模型）；额度经包自带 `auth.usage` 钩子在后台每 5 分钟读取并缓存（first_party 借同 provider 的包，无包则如实标「未知」）；五种内置策略 order/rotate/weighted/**expiring**/most_left，`expiring` 按最近到期先消耗、未知夹在中间、耗尽最后；转发与面板预览共用 `plan_group` 一个函数；冷却白名单（请求形状错误不冷却），冷却成员垫底但全员冷却仍应答；别名链同样跳过冷却成员（浏览器实测抓到的缺口，已修并补端到端测试）；恢复别名链编辑器；`/usage` 改读缓存并新增 `/usage/refresh`，用 `readable` 区分「无读取器」与「尚未读取」。诚实化：`runnable = host_available()`、`limitations` 换成 page/agent 与插件路由策略两条；连接状态 `error` 不再显示成「已停用」。证据：Rust 543 过、clippy 零告警；前端 180 过；契约 79/95；本地假上游实测 expiring/weighted/rotate 排序、429 冷却与别名跳过、用量与状态徽章、1280/390、zh/en、深/浅色；schema 30 备份 verify 通过；v25 真实库副本升级到 30 后旧计数不变。**剩余：额度策略未完成真实验收（需真实账号的 usage 读数）；不做 pace/drain/fast/cheap/fit/smart；不执行插件 strategies 钩子；不做请求内跨成员重试。**

**2026-12-02 插件商店三项：** 按批准计划落地国内镜像开关（迁移 028 持久化，npm/dist/search 按开关选源）、任意 npm 包显式安装（allow_unlisted、精确版本+sha512、kind 由 magpie.kind/隔离宿主判定、不自动启用、未审查徽章）、GitHub tagged 目录（/market/tagged 懒加载仅发现，GitHub-only 不安装）。边界：本机文件夹不做、GitHub 不构建、镜像不改 registry.json。证据：后端 45、前端 257、契约 76/92；浏览器实测开关与三项 UI。

**2026-12-02 插件页/商店重做：** 用户指出插件页过简、进入不取最新信息、没有更新、商店不好用；已按参考项目重做为「已安装 + 发现」两页，含自动刷新/自动检查更新/每行与全部更新、今日推荐/下载最多/替代内置/分类计数/来源排序搜索/一键安装，仍用现有 page/panel 框架。新增 `/market/stats`（npm search 1 小时缓存）；修 `replaces` 形状导致的真实白屏、更新检查应按活动版本比较。边界：任意 npm/GitHub/本机目录安装未开放，镜像仍走环境变量，GitHub tagged 目录未并入。证据：后端 43、前端 252、契约 74/89。

**2026-12-02 现场两问（插件登录 / 同步反馈）：** 用户报「这几个插件怎么登录选项无法点击？同步模型点击后无反应」。前者是包自有 `auth.methods[]` 从未执行（按钮被错误地要求匹配第一方 catalogue）；已补 Node 宿主 `auth` op、长驻登录任务与账号绑定，插件页 River/ZCode 按钮实测可点，API Key 型开表单、OAuth 型开原包授权页，`method:"code"` 也支持粘贴授权码；登录成功自动同步绑定连接模型；包账号续期调用原包 `auth.refresh`（到期前/手动/保活），上游 401 自动刷新并重放一次。同步反馈曾是接口 0.17s 成功但结果显示在页顶；已改为卡片就地「同步中 / 已同步 N 个模型」。Agnes 本机浏览器登录在服务器端明确提示改用 API Key；真实授权未在预览发起。另修宿主沙箱：赋值式禁 spawn 对 ESM 无效，已改 Node 权限模型（读限包目录、禁写/禁子进程、枚举禁网）。

**2026-11-27 历史记录（含分批实施证据；非当前状态）：**

状态：`部分`（M1、M2 已交付；M4 的安装/启用/回滚 UI 已交付；M3 的 describe/source 已接入但运行时未闭合，M4 调用闭环未完成，2026-11-27）。取代 R19–R22 中「不接入在线市场、不做 Magpie 插件格式兼容」的旧范围裁决，不改历史实施状态。验收目标不是重画市场界面或逐个把原包翻写成 TOML，而是能从 Magpie 社区目录发现包，并对标为兼容的指定版本使用原包，完成安装、显式启用、配置来源、列模型和经网关调用。首批建议验证 Provider 插件；其他类别可浏览并准确标记未支持，不据此宣称整个生态兼容。实现、隔离验证与真实上游验收分别记证据。**已做 M1**：社区目录缓存与离线浏览、`GET /api/v1/market`、`POST /api/v1/market/refresh`、搜索/分类抽屉、按本项目判定接入源候选/未支持类型；真实样本 128 条（52 provider）。**已做 M2**：迁移 021、安装/列表/启用/禁用/回滚五个接口、精确 semver 与 sha512 校验、tar 路径与限额检查、无生命周期脚本执行、版本保留与重启持久化、源码静态 `requires` 能力清单、npm 404 时社区 `dist` 回退；真实 npm 包 `@magpie-community/opencode-qoder-auth` 0.2.71–0.2.74 与 dist 包 `opencode-river-auth` 0.1.1 已安装并回滚。**已做 M4（部分）**：市场抽屉已安装台账、精确版本安装表单、显式启用/禁用/回滚到指定版本，浏览器实测 0.2.72 安装→启用→回滚；已启用行可经 describe 创建来源（River 0.1.1 实测，密钥入 Vault）、同步账号模型（合成包本地 mock 返回 2 个模型）与检查更新（npm latest 显示更新可用）；合成原包已在本地 mock 完成 source→sync→chat 调用。**未做 M3 与 M4 调用闭环**：受控运行、来源绑定、列模型/真实原包调用；qoder/zen-free 需要 `node:fs`、`node:crypto`、`node:child_process` 等宿主能力，当前没有可运行的隔离运行时。**M3 决策与 PoC 第一/二门已交付**（`M3-RUNTIME-DECISION.md`、`poc/m3-runtime/`：52 包静态盘点、River 作为 PoC、独立 worker + QuickJS；原包加载/认证/目录/负例、CPU/内存限制、kill/重启、tarball 内存解包已演示）；**独立 `gateway-provider-host` 二进制已交付**（JSON-lines `describe`，从 base64 tarball 解包并返回 provider/base_url/models，64 MiB 堆/10 秒中断/无 process/require/fetch），gatewayd 已接入 host：`describe` 从 `installed_packages` BLOB 取包、`source` 在包为活动版本时用 provider 的 base_url/models 与用户密钥创建来源；真实 River 0.1.1 已创建来源。**host fetch/provider.models 已交付**：host `models` 模式只允许 provider origin、无重定向/15 秒/2 MiB，密钥经 stdin 不落日志；`POST /market/packages/{id}/models` 返回原包目录。仍未做：真实 River 调用、流式/续期、市场 UI 同步模型；所有包仍 `runnable:false`。执行入口：`PLAN-2026-11-26-MAGPIE-REMEDIATION.md` 的「P3-M：Magpie 插件与市场兼容」；剩余任务顺序见同文档 §10。既有五项导航、来源/账号职责和不执行模型工具、不写客户端配置、不默认自动安装或更新的边界不变。

---

## 走偏记录

保留错法，供以后避免重犯。

| 日期 | 需求 | 我做成了什么 | 用户反馈 | 正确做法 |
|---|---|---|---|---|
| 2026-11-20 | R4 自定义端点 | 抽屉里出现两个「自定义」：一个自动生成的空分类（点了没反应），一个手写入口（打开完整表单） | 「为啥又两个自定义，其中一个自定义点开啥也没有？另一个自定义还是沿用之前的模块，没有整合好」 | 只留一个入口，且是 R4 的三字段表单 |
| 2026-11-21 | R4 自定义端点 | 修好重复入口后，仍把 `onCustom` 接到 `SourceForm`（`preset` 置空），得到全字段表单 | 「为什么这个自定义点进去之后，其实内部是添加上游的功能？跟我的其他地方的功能不是重复的吗？你为什么老偷懒呢？」 | 新建独立的 `CustomEndpointDrawer`，只有协议/端点/API Key |
| 2026-11-21 | R10 实测 | 只在默认分类（官方 Key，12 项）下测抽屉，漏掉「短分类下剩余空间把搜索框拉高 522px」 | — | 每个分类都要切一遍再截 |
| 2026-11-21 | R10 实测 | 三次挪动「自定义」入口位置，都以为是位置问题 | — | 量 `overflow-y`：列表没设 `overflow` 时是溢出画在下面，不是位置错 |
| 2026-11-21 | R5 协议选项 | 「协议」下拉只做了 `openai-compatible` 就交付，Anthropic 只存在于文案里 | 用户尚未就此反馈；自查发现属能力谎报 | 先做出站适配器再放选项，并用假上游实测请求头/路径/请求体 |
| 2026-11-21 | R4 表单字段 | 新抽屉做完第一版后仍在 API Key 下方重复显示选中的协议名 | 截图自查 | 协议已由卡片表达，删掉重复行 |
| 2026-11-21 | R12 | 迁移 140 个源时按 `api-` 前缀一律归 official，把 9 个转售商当成厂商官方 | 用户：「官方key里还有不是正规官方的」 | 分类要看凭据是谁签发的，前缀只是文件名 |
| 2026-11-21 | R13 | 按 `sub-` 前缀归类，sub-antigravity / sub-devin / sub-kiro 三个绑客户端协议的进了订阅 | 用户：「订阅反代里混了客户端反代的」 | 分类要看网关复刻的是谁的协议 |
| 2026-11-21 | R14 | 登录失败一律折叠成 `LOGIN_START_FAILED`（502 可重试），平台 401/404 也这样 | 用户：「都无法正常跳转授权登陆」 | 上游 4xx 是终局，必须与网关故障区分，并给出可走的路 |
| 2026-11-21 | R14 | 11 个登录错误码在 i18n 里一条未映射，用户只看到「出错了」 | 自查 | 后端发出的每个稳定错误码都要有文案，加测试守住 |
| 2026-11-21 | R14 | **把「我们发错请求」当成「平台拒绝登录」**：四个平台各错一种（缺 query/错域名/错路径/错编码），还把它们写进目录和界面当成事实 | 用户：「不要再出现这种出错还给我正常输出的」，并贴了 WorkBuddy 截图 | 4xx 必须区分「谁的错」：网关侧校验失败 → `LOGIN_REQUEST_MALFORMED`；上游 4xx → 才可能是平台拒绝。报结论前先查参考实现怎么发 |
| 2026-11-23 | R16 | **把「loopback 要同机」写成死路，且没查参考项目怎么处理远程部署**。这不是平台限制，是我没做调研：Agent2API / trae2api-cn / CPA-Manager 都用「粘贴整条回调 URL」解决，代码位置我一条都没看 | 用户：「条路径要求网关与浏览器同机，这一点是可以绕过的吧？你有好好对比参考项目怎么处理的吗？」 | 平台约束的是**回调落点**，不是「必须同机」。凡是准备写下「做不到」之前，必须先把参考实现的部署章节读一遍——`R16` 要求的联网调研同样适用于**部署形态**，不只是协议细节 |
| 2026-11-23 | R14 | 把「平台把回调钉在 127.0.0.1」当成「服务端网关做不到」写进结论表，等于替用户认定这 9 个源只能手填 | 用户：「整个客户端反代里面几十个源，一大半都要手动填写凭据……这已经违背了我要做这个客户端反代组的初衷」 | 平台约束的是**回调地址**，不是「必须有桌面客户端」。自托管单机场景下网关自己就能绑那个端口——先问「这个约束在哪种部署下真的成立」，再决定是否放弃 |
| 2026-11-22 | R16 | **只查本地快照就当调研过了**：把「`_refs/` 有 44 个目录」说成「参考项目我查过了」，从没联网 | 用户：「你有自己搜索过吗？还是说你只是在本地查找？」 | 「调研」的定义包含联网核对当前状态；本地快照只能证明当时存在过什么 |
| 2026-11-25 | R18 | **只搜了 C 盘的 `网关项目/` 就断言 116KB 文档「已不在工作区」**，还让用户重新提供或"我重新生成" | 用户把文档放进同一项目的 D: 盘 worktree，并说「依据这个文档，再分析一下」 | 「文件不存在」是结论，不是印象：同一项目可能有多个 worktree，必须全盘/全 worktree 搜过再写；写进计划与台账的否定判断要有检索范围依据 |

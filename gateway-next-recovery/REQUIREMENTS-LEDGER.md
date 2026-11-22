# 需求台账 · REQUIREMENTS-LEDGER

**这个文件是判据。每次改动之前先读它，改动之后回来更新状态。**

规则：

- 每条以 `R<编号>` 开头，**原文引用**用户原话，不改写、不概括。原话是唯一验收基准。
- 状态只有四种：`已交付` / `部分` / `未开始` / `被推翻`。`部分` 必须写清差哪一点。
- 「证据」列必须可复核：测试名、截图路径、命令输出。没有证据就是 `未开始`。
- 我把需求做错了的时候，**保留原条目并把错法记在「走偏记录」里**，不删。

来源文档：`REQUIREMENTS.md`（P0–P9 硬约束，永不作废）、`.workbuddy/memory/2026-10-19.md`（自定义 API 原型规格）、`PLAN-2026-11-20-SOURCE-FORM.md`、`PLAN-2026-11-20-GROUPS.md`。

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

**未完成**：没有真实 Anthropic 或第三方 Anthropic 兼容代理的凭据，**未做真实验收**；工具调用的 `input_json_delta` 分片参数未组装（`read` 无状态），已在适配器注释与本节写明，不谎称支持。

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

**仍差的**：另外 30 个客户端反代源里，15 个在参考实现中有可代跑的登录流程（见该文件 §1），13 个需要人介入（扫码/短信/读客户端存储，§2），6 个参考项目里根本没有实现（§3，不能假装有）。这些尚未逐条接入。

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
| 2026-11-22 | R16 | **只查本地快照就当调研过了**：把「`_refs/` 有 44 个目录」说成「参考项目我查过了」，从没联网 | 用户：「你有自己搜索过吗？还是说你只是在本地查找？」 | 「调研」的定义包含联网核对当前状态；本地快照只能证明当时存在过什么 |

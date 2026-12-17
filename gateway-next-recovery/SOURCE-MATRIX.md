# 来源矩阵 · SOURCE-MATRIX

> 逐来源记录拟接入的上游。**本文件只登记与核实，不凭空假定任何平台。**
> "验证状态"只有三档：`待资料确认` / `模拟验证通过` / `真实验收通过`。
> 没有真实授权与调用证据的来源，永远不能标第三档。
>
> **G6（2026-12-02）之后：** 本文件是历史来源台账，不是可执行配置。生产接入只经 Provider 连接（`/api/v1/provider-connections`）与插件；旧 `sources*` 写入口全部 410，旧表只读保留。

## 已确定可接入（基于当前代码与本地演示环境）

| # | 来源类型 | 平台/服务 | 协议 | 认证 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|---|
| 1 | API 来源 | 任意 OpenAI 兼容 API（含本地 mock） | OpenAI Chat Completions | Bearer / None | 无需 | 公网或 allow_private | GET models | 模拟验证通过（demo + 集成测试）；真实验收待用户提供真实 Key |
| 2 | API 来源 | 自定义 Header 认证的 OpenAI 兼容 API | OpenAI Chat Completions | 自定义 Header | 无需 | 公网或 allow_private | GET models | 模拟验证通过（protocol profile header placement） |
| **2b** | **API 来源（真实，免费）** | **OVHcloud AI Endpoints（Kepler 匿名车道）**<br>`https://oai.endpoints.kepler.ai.cloud.ovh.net/v1` | OpenAI Chat Completions | **anon（无 Authorization 头）** | 无需 | 公网 | `GET /models` 实测 21 条 | ✅ **真实验收通过（2026-11-15）** |

> **2b 真实证据（全部经网关发起，非直连）**：
> - 端点探测：`reachable=true, auth=ok, models_endpoint=ok, model_count=21, 1673ms, status_applied=true`
> - 模型验证：`Meta-Llama-3_3-70B-Instruct` 与 `Mistral-Small-3.2-24B-Instruct-2506` 均 `available`
> - 客户端调用（非流式）：200，真实 usage `prompt 45 / completion 10 / total 55`
> - 流式：SSE 分块正常
> - 稳定别名 `free-llama` → 该源该模型：200，上游收到 `Meta-Llama-3_3-70B-Instruct`
> - Anthropic 入口 `/v1/messages`：`stop_reason=end_turn`、usage 45/7
> - 工具透传：上游返回 `finish_reason=tool_calls` 与合法 `tool_calls`（网关不执行）
> - 限流：匿名额度按 IP，实测 429 → 正确归类 `upstream_rate_limited`（可重试），冷却后恢复
> - 记录/日志：`key_id` 归属正确，结构化日志 `info 200` / `warn 429` 各一行，无提示词泄漏
>
> **注意**：该车道是 OVH 的公开试用入口（Kepler 平台），**匿名额度按上游 IP 策略控制**，
> 429 属正常限速。它只适合作为免费联调/回归上游，不能当作稳定生产来源。
> 同项目内另一条 `anon-zen`（OpenCode Zen）实测被上游 403 FreeTierError 车道级封锁，未接入。

## 客户端反代来源（代理「只能登录客户端才能用的账户」）

> **定义（2026-11-15 按用户两次纠正后定稿）**：
> **客户端反代 = 代理"只能登录官方客户端才能用的账户"，不是"去代理某个客户端软件"。**
>
> 这类平台不对第三方开放 API，只服务它自己的官方客户端/网页。协议存在，但只给
> 自己的客户端用。网关要做的是把**官方客户端说的那套协议**翻译成标准 API，
> 让本地 agent / IDE / 脚本能共用同一份账号额度。
>
> 关键点：网关是**服务端程序**，自己发 HTTPS、自己维持登录态，
> **不需要本机运行那个官方客户端**，也不读它的本地文件。这正是它能部署到服务器的原因。
>
> 它不是订阅来源：订阅来源按账号订阅计费、需要 OAuth 续期以保住权益；
> 客户端反代的凭据是「那个平台给它的客户端签发的登录态」。

| # | 来源类型 | 平台/服务 | 协议 | 认证 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|---|
| 3a | 客户端反代 | 示例 manifest（`examples/plugins/client-reverse-proxy/`） | `/api/chat` + `/api/models`，自定义头 `X-Api-Key` | 自定义头 | 无 | 内网/私网 | GET models | 机制模拟验证通过（5 项集成） |
| **3b** | **客户端反代（真实）** | **WorkBuddy 上游**（只服务自家客户端）<br>`https://copilot.tencent.com` | `/v2/chat/completions`，**仅流式** | `Bearer <设备授权 JWT>`（约 27 天） | 过期需重新设备授权（网关内可自行发起） | 公网 | 无清单接口 → 静态白名单 | ✅ **真实验收通过（2026-11-15）**（`examples/plugins/client-relay-v2/`） |
| **3c** | **客户端反代 · 登录链路** | **WorkBuddy 设备授权**（服务端完成，无本机客户端） | `POST /v2/plugin/auth/state` → 浏览器登录 → `GET /v2/plugin/auth/token` | 平台签发的 accessToken + domain | 同上，过期后重新走一遍 | 公网 | 同上 | ⚠️ **机制验证通过（8 项集成）；真实平台登录未做**（无账号） |

> **3b 真实证据（全部经网关发起）**：
> - 模型验证：`hy3` / `auto` 均 `available`（流式探测）
> - 流式透传：原始 SSE 帧原样到达客户端
> - 非流式：网关自动改写为流式后**聚合**，返回标准 `chat.completion`，usage `22/4/26`
> - Anthropic 入口 `/v1/messages`：`stop_reason=end_turn`，usage `23/6`，`model` 不带 `@source`
> - 工具透传：上游返回 `finish_reason=tool_calls` + 合法 `tool_calls`（网关不执行）
> - 上游协议差异（已固化为代码与测试）：`function_call:null` 占位、`tool_calls:[]`、
>   `finish_reason:""`、拒绝非流式请求（`11101 Non-stream chat request is currently not supported`）
>
> **注意**：该 token 绑定单个账号（本次用的是设备授权账号），过期后需重新授权；
> 上游对非流式请求直接拒绝，因此 `capabilities.streaming_only` 必须为 true。

## 订阅来源

| # | 来源类型 | 平台/服务 | 授权方式 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|
| 4a | 订阅来源（通用） | 由使用者自填端点的标准 OAuth2 平台 | 授权码 + PKCE（RFC 7636）或设备码（RFC 8628） | `refresh_token` 单飞刷新，轮换后回写 | 使用者填写的公网端点 | `models_path` | 机制模拟验证通过（集成套件内） |
| **4b** | **订阅来源（平台连接器）** | **Claude Code（Anthropic）**<br>连接器预设 `claude_code` | 授权码 + PKCE，**手动粘贴回调码**（`code#state`） | 同上，单飞刷新 + 401 重试一次 | 公网（端点内置，不可改写） | `https://api.anthropic.com/v1/models` | ⚠️ **仅机制验证通过；真实平台验收未完成** |

> **4b 现状（必须如实标注）**：用户**没有订阅账号**，因此本行只做到机制层验证：
> - 平台连接器的授权端点、客户端 ID、scope、回调地址取自参考项目 `_refs/Wei-Shaw-sub2api`
>   （`backend/internal/pkg/oauth/oauth.go`、`repository/claude_oauth_service.go`）的**实际实现值**，
>   不是猜测；但仍不等于官方文档背书，上游若有变更需重新核对。
> - 已用脚本 `scripts/preset-connector-integration.mjs`（7/7 通过）机械验证：
>   预设平台不能靠粘贴凭据创建、未知平台被拒、授权 URL 形状正确（host / client_id / S256 /
>   `code=true` / scope 含 `user:inference` / 不泄露 verifier）、伪造 state 被拒、
>   未知授权 id 返回 410、与通用 PKCE 共用同一套换取与刷新引擎。
> - **未执行**：真实账号的授权跳转、真实换取 token、真实调用 `/v1/models` 与 `/v1/messages`。
>   因此本行**不得**被视为通过真实验收；按 `REQUIREMENTS.md` 的口径它就是「未完成真实验收」。
> - 补齐方式（拿到账号后）：「上游源 → 授权新账号 → 管理账号」抽屉里选「平台授权（Claude Code）」→
>   浏览器打开授权页 → 把页面显示的 `code#state` 粘回 → 完成后按 3b 的方式做一遍全链路真实验收，再改本行状态。

> P4 执行原则：
> 1. 先查参考项目（`_refs/` 各仓的 credentials/refresh 模块）与官方资料，再决定授权方式。
> 2. 不是每种订阅都提供可用的 API 授权方式；逐平台核实，不假造接通。
> 3. 401 后自动重发补全必须考虑重复执行与计费风险；已输出流绝不自动重放。
> 4. 参考项目清单见仓库根 `_refs/`（aigw2 等已有订阅凭据/续期实现可直接核对）。
> 5. 平台连接器（preset）与通用 OAuth2 的区别只有端点来源：前者端点由宿主内置且不可改写，
>    后者全部由使用者填写。两者共用同一套 PKCE 引擎、state 绑定、单飞刷新与失败归类。

## 主项目账号清单核查（2026-11-15，11 个账号）

用户从 aigw2 导出 11 个账号（`accounts-plain-*.txt`）。**仅记录平台、类型与状态，
不记录任何凭据值**；凭据只经网关 Vault 持有。

| 平台 | 类型 | aigw2 状态 | 本次复核结论 |
|---|---|---|---|
| wb-gateway（设备授权 `18e1eeab…`） | token(JWT) | active | ✅ 验活通过 → **已接入网关并完成真实验收**（见 3b） |
| wb-gateway（`4b2e003c…`） | token(JWT) | unknown | ❌ 上游 401（凭据已失效） |
| apk-raccoon | cookie | active | ✅ 已接入（`raccoon` manifest，固定客户端头）；原凭据 401 已过期，**未做真实调用验收** |
| apk-qoder | cookie | active | ✅ 已接入（`qoder` adapter：COSY 签名 + 信封 SSE）；原凭据被上游拒绝，**需新凭据才能验收** |
| apk-doubao / apk-yuanbao | cookie | unknown/active | ✅ 已接入（`doubao` / `yuanbao` adapter，模拟端到端 5+5 项）；**未做真实调用验收** |
| apk-wps / apk-orcaterm | cookie | unknown/active | `orcaterm` 已接入；`apk-wps` 无对话接口，不做 |
| anon-zen | token | unknown | ❌ 上游 403 FreeTierError（车道级封锁，主项目注释亦如此记载） |
| kilo | token | unknown | ✅ manifest 已写入（`kilo-gateway`，免凭据透传）；**未做真实调用验收** |
| web-deepseek | token | unknown | ✅ 已接入（`deepseek` adapter：多跳 + PoW + 补丁流）；**PoW 真机未验收** |

> 结论：11 个账号中**当前只有 wb-gateway 设备授权账号可用**，已接入并完成三条主链路。
> 其余账号的失效/封锁状态已如实记录，未做任何绕过。

## 登记流程

新增一行时必须逐列填写；填不了的列写 `待资料确认`，禁止留空或猜测。
每接入一个来源，把对应行更新为最新验证状态，并附证据（命令、退出码、截图路径）。

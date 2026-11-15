# 来源矩阵 · SOURCE-MATRIX

> 逐来源记录拟接入的上游。**本文件只登记与核实，不凭空假定任何平台。**
> "验证状态"只有三档：`待资料确认` / `模拟验证通过` / `真实验收通过`。
> 没有真实授权与调用证据的来源，永远不能标第三档。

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

## 客户端反代来源（Agent 客户端中继）

> **分类说明（2026-11-15 按用户纠正）**：WorkBuddy / CodeBuddy 这类是**客户端反代**，
> 与「Agent 客户端」属同一类——某个 agent 客户端/CLI 背后那条已被授权的同名中继接口。
> 它不是订阅来源（订阅来源指按账号订阅计费、需要 OAuth 续期以保证订阅权益的官方 API）。

| # | 来源类型 | 平台/服务 | 协议 | 认证 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|---|
| 3a | 客户端反代 | 示例 manifest（`examples/plugins/client-reverse-proxy/`） | `/api/chat` + `/api/models`，自定义头 `X-Api-Key` | 自定义头 | 无 | 内网/私网 | GET models | 机制模拟验证通过（5 项集成） |
| **3b** | **客户端反代（真实）** | **WorkBuddy / CodeBuddy 中继**<br>`https://copilot.tencent.com` | `/v2/chat/completions`，**仅流式** | `Bearer <设备授权 JWT>`（约 27 天） | 过期需重新设备授权 | 公网 | 无清单接口 → 静态白名单 | ✅ **真实验收通过（2026-11-15）**（`examples/plugins/client-relay-v2/`） |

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

## 订阅来源（待登记与核实）

| # | 来源类型 | 平台/服务 | 授权方式 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|
| 4 | 订阅来源 | **待资料确认**（P4 首个闭环平台需用户指定） | 待核实：官方 OAuth / Device Code / 授权码+PKCE / 用户显式提供的会话凭据 | 待核实 | 待核实 | 待核实 | 待资料确认 |

> P4 执行原则：
> 1. 先查参考项目（`_refs/` 各仓的 credentials/refresh 模块）与官方资料，再决定授权方式。
> 2. 不是每种订阅都提供可用的 API 授权方式；逐平台核实，不假造接通。
> 3. 401 后自动重发补全必须考虑重复执行与计费风险；已输出流绝不自动重放。
> 4. 参考项目清单见仓库根 `_refs/`（aigw2 等已有订阅凭据/续期实现可直接核对）。

## 主项目账号清单核查（2026-11-15，11 个账号）

用户从 aigw2 导出 11 个账号（`accounts-plain-*.txt`）。**仅记录平台、类型与状态，
不记录任何凭据值**；凭据只经网关 Vault 持有。

| 平台 | 类型 | aigw2 状态 | 本次复核结论 |
|---|---|---|---|
| wb-gateway（设备授权 `18e1eeab…`） | token(JWT) | active | ✅ 验活通过 → **已接入网关并完成真实验收**（见 3b） |
| wb-gateway（`4b2e003c…`） | token(JWT) | unknown | ❌ 上游 401（凭据已失效） |
| apk-raccoon | cookie | active | ❌ 上游 401（session/access_token 已过期） |
| apk-qoder | cookie | active | ❌ 上游拒绝该凭据 |
| apk-doubao / apk-wps / apk-yuanbao / apk-orcaterm | cookie | unknown/active | 未接入：需逐一口径核实上游协议，且 cookie 类需要完整 Cookie 头 |
| anon-zen | token | unknown | ❌ 上游 403 FreeTierError（车道级封锁，主项目注释亦如此记载） |
| kilo | token | unknown | 未接入：免费池，需核实其协议与配额 |
| web-deepseek | token | unknown | 未接入：需核实网页版协议 |

> 结论：11 个账号中**当前只有 wb-gateway 设备授权账号可用**，已接入并完成三条主链路。
> 其余账号的失效/封锁状态已如实记录，未做任何绕过。

## 登记流程

新增一行时必须逐列填写；填不了的列写 `待资料确认`，禁止留空或猜测。
每接入一个来源，把对应行更新为最新验证状态，并附证据（命令、退出码、截图路径）。

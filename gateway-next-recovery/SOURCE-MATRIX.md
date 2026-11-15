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

## 客户端反代来源（用户已有，待登记）

| # | 来源类型 | 平台/服务 | 协议 | 认证 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|---|
| 3 | 客户端反代来源 | **待资料确认**（用户需提供：反代服务地址、暴露的协议、认证方式） | 待资料确认 | 待资料确认 | 待资料确认 | 同机部署或用户控制的私网；禁默认暴露公网 | 待资料确认 | 接入机制模拟验证通过（`examples/plugins/client-reverse-proxy/` + `scripts/reverse-proxy-integration.mjs` 5 项，2026-11-14）；**真实验收待用户提供实际反代信息** |

> P3 执行原则：先问清用户已有的客户端反代是什么协议（OpenAI 兼容 → 直接接入；
> 轻微差异 → protocol profile；异构 → 适配模块）。不得假定它是 Anthropic/Gemini。
> 机制证据：manifest 声明 /api 路径与 X-Api-Key 头 → 面板出现新适配器 → 探测/对话/
> 凭据放置全部按 manifest 执行（5 项集成检查），零核心代码改动。

## 订阅来源（待登记与核实）

| # | 来源类型 | 平台/服务 | 授权方式 | 续期 | 网络 | 模型清单 | 验证状态 |
|---|---|---|---|---|---|---|---|
| 4 | 订阅来源 | **待资料确认**（P4 首个闭环平台需用户指定） | 待核实：官方 OAuth / Device Code / 授权码+PKCE / 用户显式提供的会话凭据 | 待核实 | 待核实 | 待核实 | 待资料确认 |

> P4 执行原则：
> 1. 先查参考项目（`_refs/` 各仓的 credentials/refresh 模块）与官方资料，再决定授权方式。
> 2. 不是每种订阅都提供可用的 API 授权方式；逐平台核实，不假造接通。
> 3. 401 后自动重发补全必须考虑重复执行与计费风险；已输出流绝不自动重放。
> 4. 参考项目清单见仓库根 `_refs/`（aigw2 等已有订阅凭据/续期实现可直接核对）。

## 登记流程

新增一行时必须逐列填写；填不了的列写 `待资料确认`，禁止留空或猜测。
每接入一个来源，把对应行更新为最新验证状态，并附证据（命令、退出码、截图路径）。

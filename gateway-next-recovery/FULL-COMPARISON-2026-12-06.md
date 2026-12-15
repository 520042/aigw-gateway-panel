# 全量功能与架构对比 · gateway-next vs magpie（2026-12-06）

口径：

- **参考项目**：`yetone/magpie`（commit `83f061e`，2026-12-03 的 docs/reference + 19 份 subsystems 文档 + 本机 `~/.config/magpie` 实际配置 + 社区插件仓库 README）。
- **本项目**：`gateway-next-recovery`（Rust workspace + 内嵌 Web 控制台；2026-12-07 `verify` 全绿：Rust 751、前端 235、契约 101 路径/119 操作、迁移 39）。
- 状态：✅ 对齐；🟡 部分或等价但形状不同；❌ 缺失；— 范围外（桌面/非网关能力，附理由）。
- 本文件只列**能指到代码、文档或实际配置**的东西；「参考有、我们没做」不写成「不适用」，范围外也写理由。

---

## 现状快照（2026-12-07）

> 本文件的逐项表仍是 2026-12-06 的对照；以下是之后的变化与当前数字，避免拿旧数字读进度。

- **测试/契约**：Rust **751/0**（39 个集成测试文件）、前端 **232** 项/32 文件、OpenAPI **101 路径 / 119 操作**、迁移 **39**、`build_exit=0`。
- **接入规模**：安装 **50** 个插件（启用 **47**）、**88** 条账号记录、**33** 条 Provider 连接（其中 **32** 条 package 连接）、**936** 个已同步模型。
- **真实调用**：32 条 package 连接中 **27 条同步 200、21 条非流式对话 200**；另有 Agnes（API Key）在 Chat/Anthropic/Responses 三个入口与 Cloudflare Workers AI 的真实调用。失败项已按平台/账号事实分类（过期、额度 0、平台未开通、需本机桌面端等），不是同一类缺陷。
- **本轮新增**：package 对话按 `api.npm` 选 wire（迁移 039，Kiro 类只认 `/messages` 的插件不再被发 OpenAI 形状）；package 请求记账（此前 151 条全被记成 `cancelled 499`，现在按真实状态与 usage 结算）；请求记录页按宽度/缩放分档（≥1101 八列、901–1100 六列紧凑、≤900 卡片、≤520 两列）。
- **状态计数**：本文件 176 条能力中 **49 ✅ / 63 🟡 / 64 ❌**。❌ 里约一半是明确范围外（桌面 shell、Library/技能/会话、云同步/联邦、Gemini/embedding/图像生成等）；网关内仍可补的集中在**路由深度、隐私遮罩、可观测/OTLP、密钥治理、少量设置项**。
- **仍未达成**：外部服务器部署；Kiro 重新登录后的真实调用；部分失败车道仍受账号/平台事实限制。订阅整链、图片输入与流式 Responses 已跑通。

---

## 0. 一句话结论

参考是「**桌面聚合器 + 本地网关**」：一个菜单栏/窗口/TUI/CLI 应用，负责把 90+ 个 agent 的配置改到同一个模型，网关只服务这些 agent；插件、路由、会话、Library、隐私遮罩、同步、远程都围绕桌面用户体验展开。

我们是「**无头单节点网关 + 浏览器控制台**」：把上游（API 源、订阅、客户端反代、插件 provider）翻译成 OpenAI/Anthropic/Responses，带插件运行时、路由组、额度与成本观察、账号池与降级。桌面专属的部分（托盘/TUI/CLI、90+ agent 配置改写、Library/记忆/Artifacts、会话文件聚合、桌面同步）明确不在范围内；**网关侧**的能力（多协议入口、账号池、路由组、插件宿主、middleware、页面/面板/菜单、市场安装、MCP）是主体，差距集中在协议广度、路由深度、隐私与运营面。

---

## 1. 架构总览

| 维度 | 参考（magpie） | 本项目 | 状态 | 证据 |
|---|---|---|---|---|
| 语言/进程 | Go 单二进制（~30MB，Wails WebView；`main.go` + `internal/*` 100+ 包） | Rust workspace（10 个 crate）+ 内嵌 Web 控制台 | 🟡 不同实现 | `Cargo.toml`、`crates/*` |
| 形态 | 菜单栏面板 + 窗口 + TUI + CLI + Web UI + Docker + Termux | 无头 gatewayd + 浏览器控制台（`/app/`）+ Dockerfile | 🟡 桌面部分范围外 | `README.md`、`deploy/` |
| 网关进程 | 单进程 `127.0.0.1:3425`（`magpie serve/web/app`） | 单进程 `gatewayd`，端口自定，单实例数据锁 | ✅ | `crates/gatewayd/main.rs` |
| 数据 | `~/.config/magpie` 一组 JSON/JSONL；SQLite 仅部分 | SQLite/WAL（39 迁移）+ DPAPI/AES Vault | 🟡 | `crates/gateway-storage` |
| 插件运行时 | Bun 子进程（首次下载），OpenCode/pi 包原样跑；Go 内置插件 | QuickJS 进程内（中间件）+ Node 隔离子进程（provider/hooks/tools/strategy）+ 静态描述符 | 🟡 无 Bun/pi/TS | `middleware.rs`、`gateway-provider-host` |
| 配置写回 | 改 90+ agent 自己的配置文件（保留注释/顺序），profile 一键切换 | agent 插件写其他应用配置（JSON/JSONC/YAML/TOML/ENV，逐次确认+备份） | 🟡 | `agent.rs`、`configdoc.rs` |
| 管理面 | `/v1/magpie/admin/*`（网关密钥鉴权、桌面应用同一套 handler）+ 本地 Web UI | `/api/v1/*`（管理员 token）+ 控制台 | 🟡 | `lib.rs` 路由表 |
| 客户端面 | OpenAI Chat / Responses / Anthropic / **Gemini**；`/v1/models`；Claude Code discovery | OpenAI Chat / Responses / Anthropic；`/v1/models`；无 Gemini 入口 | 🟡 | `chat.rs`、`responses.rs`、`anthropic.rs` |
| 统计面 | Usage/Sessions/Routing/请求流/OTLP，成本按账号与上游 key | requests/attempts/skips、insights、成本、额度趋势、插件统计、Prometheus `/metrics` | 🟡 无 OTLP/会话 | `insights.rs`、`pricing` |
| 测试 | 各子系统文档附 Verification；快照/黄金文件 | 740 Rust + 221 前端 + 100/118 契约 | ✅ 自有口径 | `build.ps1 -Task verify` |

---

## 2. Agents / 客户端接入

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 支持的 agent 数量 | 90+（Claude Code、Codex、Gemini CLI、OpenCode、Cursor、Copilot、Goose、Pi、Cherry Studio、Zed、VS Code Chat、JetBrains、WSL 内 agent…） | 客户端按标准 OpenAI/Anthropic/Responses 接入；agent 配置写入只覆盖带 `magpie.agent` 的包 | ❌/🟡 | 我们的定位是网关，不做 90 个 agent 的发现与改写 |
| Agents 页 | 每个 agent 一行、每个字段一个模型选择器、搜索、profile、短名单、subagent 模型、版本/更新 | 无 Agents 页；插件页「Agent 应用」只列装了 agent 模块的包 | ❌ | `Plugins.tsx` |
| 原子改写 agent 配置 | 保留注释/顺序/格式；profile 一次切全部 | agent 插件逐键改原处、备份、restore；无 profile | 🟡 | `agent.rs`、`tests/agent_config.rs` |
| 配置格式 | 各 agent 自己的格式（JSON/TOML/YAML/…） | JSON/JSONC/TOML/YAML/ENV 编辑器（`jsondoc`/`toml_edit`/行编辑） | ✅ 覆盖面更窄 | `configdoc.rs` |
| 模型名形状 | `provider/model`，group 用 `group/<id>` | 裸名（唯一连接）+ `model@pc_id` + 分组名/别名 | 🟡 | `sources.rs`、`routes.rs` |
| Agent 客户端发现 | Claude Code 的 Gateway Model Discovery | 无 | ❌ | — |
| Agent 版本管理/更新 | Agents 页显示版本并按安装方式更新 | 无 | — | 桌面能力 |
| 本地/远程 agent | 本机、WSL、局域网、Remote magpie | 任何能发 HTTP 的客户端；无 WSL 探测 | 🟡 | `Deploy` 文档 |
| Profile（Budget/Focus 等） | 保存/切换所有 agent 的一整套设置 | 无 | — | 桌面能力 |
| 客户端示例 | — | 控制台生成 curl/OpenAI/Anthropic 示例 | ✅ | `Keys.tsx`、`clientExamples.test.ts` |

---

## 3. Providers、模型目录与元数据

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| Provider 预设 | 30+（Anthropic/OpenAI/Gemini/Vertex/Bedrock/DeepSeek/Kimi/GLM/MiniMax/Qwen/… + OpenAI/Anthropic 兼容 URL） | 160 个第一方 provider 清单（`examples/providers`）+ 插件 provider 包 | ✅/🟡 | 清单是「平台地址+登录方式」，不是 30 个内置鉴权器 |
| 自定义 OpenAI/Anthropic 兼容 URL | 支持 `url=` / `anthropic=` / `responses=` / `catalog=` | 连接填 base_url + 实现 `openai-compatible`；Anthropic 形状上游走包 | 🟡 | 无「一个 provider 同时两套入口」的一等表达 |
| 模型列表来源 | 厂商接口 + models.dev 名称/推理档位；定时刷新、auto-include 模式 | 连接目录：厂商同步、静态清单，或**建连接时显式声明 `models`**（无 `/models` 的厂商，如 Cloudflare 405，也能有目录）；静态清单平台如实 409 | 🟡 | `provider_connections.rs`、`tests/provider_connections.rs` |
| models.dev 起步 | `provider.models` 以 models.dev 条目为底 | 已播种（迁移 038：limit/cost/能力按 provider 隔离） | ✅ | `models_mode.rs`、`prices.rs` |
| 模型元数据 | 名称、上下文、最大输出、模态、推理档位、成本、free | 成本/上下文/最大输出/模态/推理（目录声明 + models.dev + 包） | 🟡 | 无「推理档位」的统一模型 |
| 模型别名/同 id 合一 | 两个 id 算一个模型、显式别名、wire name | 别名链（≤8）、`cost`、`send_model`? | 🟡 | 无「同 id 合一」与 wire name 的一等字段 |
| 模型价格 | models.dev 列表价 + 自定义价 + peak/off-peak 窗口 | models.dev 快照 + 目录 cost + `context_over_200k`；无时段价 | 🟡 | `prices.rs` |
| 模型下架检测 | 厂商 410/弃用后从列表移除，一周/成功恢复 | 无 | ❌ | — |
| 模型可用性测试 | `provider test` 每个 API 一次小请求 + 延迟 | 连接模型同步/最小对话（验证探针已退役） | 🟡 | `verification.rs` 仅历史 |
| Provider 级请求头/UA/解析覆盖 | 自定义 header、User-Agent、`resolve.`、beta 合并 | 连接级 `chat.headers`（包钩子）；无每 provider 头表 | 🟡 | `chathost.mjs` |
| 每 key/账号代理 | 每个 key 或账号单独代理 | 无（仅全局网络） | ❌ | — |
| Embeddings / rerank | 有（OpenAI 形状，跨 provider） | 无 | ❌ | 产品范围外 |
| 图片/视频生成 | 图像工具（任意 agent 经 MCP）、Grok/MiniMax 视频 | 仅图片**输入**透传；无生成/视频 | ❌ | `multimodal.rs` |
| Google Vertex / Bedrock 专用认证 | 有（gcloud/ADC、SigV4） | 无专用签名（`signing.rs` 仅部分） | ❌ | — |
| 决策模型 / System One | `/v1/systemone`、group 分类器、decide/decides 标记 | 无 | ❌ | 见差距表 §12 |
| Provider 导入（CC Switch/Claude Code/Codex/OpenCode/Alma） | 有，自动发现 + 手动导入 | 无 | ❌ | — |
| Add-to-magpie 导入链接 | 有（`/docs/import`，签名参数/预设） | 无 | — | 网站生态能力 |
| Provider 使用人/暴露模型 | `magpie providers`（host/key/模型/谁在用） | 连接卡片显示能力/账号/模型 | 🟡 | — |

---

## 4. 订阅、登录与账号池

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 订阅登录方式 | Claude Pro/Max、ChatGPT、Copilot、Gemini Code Assist、Antigravity、Grok、Qoder、MiniMax、Kiro、Cline… | 通用 OAuth2/静态凭据 + 各平台专用登录（设备码/密码/回调/扫码，见 `CLIENT-RELAY-CREDENTIALS.md`） | 🟡 | 真实账号覆盖仍不全 |
| Claude 订阅桥 | 驱动本机真实 `claude` 二进制，把 agent 的工具经 MCP 桥过去（turn/会话/工具/图片/缓存标记/额度） | 无「把 Claude Code 当 provider」的桥；`claude_code` 连接器只有授权/刷新机制、无真实账号验收 | ❌ | `claude-subscription-bridge.md` |
| 每日暖机 | 按设定时刻启动 Claude/ChatGPT 的 5 小时窗口 | 只有包 checkin/keepalive；无窗口暖机 | ❌ | — |
| 包自有登录 | OpenCode auth 插件/pi 包直接跑 | 包 `auth.methods[]` 经 Node 宿主执行；账号绑定连接 | ✅ | `package_auth.rs` |
| 每 provider 多账号 | 有；账号可命名/暂停/权重/窗口上限 | 一个连接=一个账号；同 provider 多连接可表达多账号 | 🟡 | 无账号级权重/窗口上限 |
| 账号池选择 | 8 种 routing + `stays` 亲和 + sink + 90%/98% 阈值 + 账号窗口 | 5 种组策略 + 冷却 + 繁忙排后；无亲和/阈值/账号窗口 | 🟡 | `routing.rs`、`pool.rs` |
| 凭据保管 | `plugin-auth.json`（磁盘，含 OAuth token）+ Keychain | Vault：Windows DPAPI / 其他 AES-256-GCM，密文只进不出 | ✅ 更严 | `gateway-credentials` |
| 自动续期 | OAuth refresh、5 小时窗口暖机、Claude/Codex 账号 | refresh_token 续期、单飞、401 重试一次；包 `auth.refresh` | ✅/🟡 | 无窗口暖机 |
| 401 语义 | `X-Magpie-Sign-In: expired/kept` | 同头部三入口一致 | ✅ | `error.rs` |
| 账号 pin | `X-Magpie-Account`、`/v1/magpie/accounts` | 同（pin/裸 id） | ✅ | `magpie.rs` |
| 签到/每日领取 | 每插件 checkin、`checkinAt`、插件选项 | 连接级自动签到、包 `auth.checkin`、后台循环 | ✅ | `provider_connections checkin` |
| 额度读数 | 每账号窗口/余额/重置/速率 | 包 `auth.usage` → 缓存 + 逐时趋势 + `expiring/most_left` | 🟡 | 无厂商窗口模型 |
| 账号暂停/恢复 | 有（pause、resting、手动恢复） | 冷却（按连接+模型）、失败退避、401 失效 | 🟡 | 无手动暂停单账号 |
| 账号组 | 命名账号组（account-groups） | 无「账号组」；路由组=连接/模型 | ❌ | — |
| 账号导入/导出 | 管理 API 明确不导出 sign-in | 无 | — | 安全取舍 |

---

## 5. 网关入口、协议与客户端契约

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| OpenAI Chat | ✅ 流式/工具/推理 | ✅ 流式/工具/图片 part | ✅ | `chat.rs` |
| OpenAI Responses | ✅（含翻译/内置工具/搜索） | ✅ 文本+工具，流式只发真实事件 | 🟡 | `responses.rs` |
| Anthropic Messages | ✅（Claude Code 主力） | ✅ 请求/响应/SSE/工具/图片 | ✅ | `anthropic.rs` |
| Gemini 入口 | ✅（`/v1beta` 形状） | ❌ | ❌ | — |
| `/v1/models` | ✅ 目录 + 组 + discovery | ✅ 连接目录（唯一/歧义报错） | 🟡 | 无 group 列表与 discovery |
| 工具透传/执行边界 | 透传；MCP 工具供调用方显式调用 | 同；MCP server | ✅ | `mcp.rs` |
| 未知字段处理 | 拒绝 | 拒绝（三入口） | ✅ | 契约测试 |
| 已完成流不重放 | 有 | 有（首字节前才可换成员） | ✅ | `tests/failover.rs` |
| 多协议翻译 | Chat↔Responses↔Anthropic↔Gemini | Chat↔Responses↔Anthropic | 🟡 | — |
| 推理/思考内容 | reasoning_content、thinking/signature、effort 档位、缓存标记 | 记录 reasoning？中转保留扩展；无 effort 映射 | 🟡 | — |
| 请求级 service tier/fast | tier_asked/sent/served | 无 | ❌ | — |
| Claude Code discovery | `/v1/models` + 特殊形状 | ❌ | ❌ | — |
| 客户端密钥 | gateway keys：模型模式、限额、MCP、短期/OIDC、admin 级别 | 访问密钥：创建/轮换/启停/删除；无模式/限额/短期 | 🟡 | `keys.rs` |
| 客户端归属 | key + session + agent | `key_id` + `X-Magpie-Agent/Purpose` | 🟡 | 无 session id 归一 |
| 请求流/进度/速度 | `/v1/magpie/route`、progress、tok/s 统计 | attempts/skips、insights、无逐请求流/速度 | 🟡 | — |
| Codex 标题/摘要/预测辅助 | 识别并路由 Codex 的 title/summary/prediction 请求，带父会话归属 | 无 | ❌ | — |
| 管理 API | `/v1/magpie/admin/*`（桌面同一 handler） | `/api/v1/*`（admin token） | 🟡 | 形状不同，覆盖面接近 |
| 共享网关 | LAN 密钥 + 每 key 日/周/月 token/成本限额 | 访问密钥；**明确不做**限流/配额 | ❌（产品选择） | `REQUIREMENTS.md` |
| Remote magpie | 一台用另一台的 provider/账号/组 | 无联邦；可部署到服务器自行访问 | ❌ | — |
| OIDC/短期密钥 | GitHub Actions 等 OIDC 换 key | 无 | ❌ | — |

---

## 6. 路由、分组、策略、亲和与降级

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 路由组 | `group/<id>`，跨 provider 成员 | 组名即模型名，成员=连接/模型 | ✅ | `groups.rs` |
| 组内嵌套组 | ✅（group/member 计数为一个成员） | ❌（成员只解析到连接/模型） | ❌ | — |
| 组策略 | smart/quota first、order、rotate、usage、pace、weight、fast、cheapest | order、rotate、weighted、expiring、most_left + 插件策略 | 🟡 | 缺 6 种 |
| 会话亲和（stays） | auto/session/turn/off/strict，按缓存价值 | ❌（每请求独立） | ❌ | 大差距 |
| 账号/组/密钥绑定 | 组成员可 `#account`；组绑 key；key 可限组 | 连接=账号；无组绑 key | 🟡 | — |
| 冷却/休息/上限 | 429/失败休息、账号 90%/98% 阈值、sink | 冷却白名单、失败退避、额度 spent | 🟡 | 无阈值/账号窗口 |
| 繁忙排后 | 厂商负载 `magpie.load`，5 分钟新鲜 | 同（GW-LOAD，`GATEWAY_BUSY_LOAD_PERCENT`） | ✅ | `metrics.rs`、`provider_timer.rs` |
| 组成员过滤 | 停机/未批准/模型不在/冷却/额度 | 同（不可用原因写入 skip） | ✅ | `routes.rs` |
| 失败转移 | 组内换成员/账号；首字节前；已发字节不重放 | 同（组/连接/账号冷却） | ✅ | `failover.rs` |
| 额度驱动排序 | 快到期优先、剩余最多、pace、smart | expiring、most_left（无 pace/smart） | 🟡 | `routing.rs` |
| 权重 | 1–1000 平滑加权 | 1–1000 平滑加权 | ✅ | `routing.rs` |
| 插件策略 | `magpie.gateway` strategies | 同（warm Node，2s 预算） | ✅/🟡 | `strategies.rs` |
| 策略回退说明 | plan 里说明原因 | `strategy_fallback` | ✅ | `groups plan` |
| 意图路由 | classifier 模型按 turn 选模型，trace | ❌ | ❌ | — |
| 决策模型组 | `/v1/systemone`、分类器 | ❌ | ❌ | — |
| 同模型多 id 合一 | ✅ | ❌ | ❌ | — |
| 强制 pin 模型/账号 | key/group/agent pin | `X-Gateway-Account` pin、`model@pc_id` | 🟡 | — |
| 路由实时视图 | Routing 页：谁先、为什么、每次 try | 组 plan 预览 + 请求 attempts/skips | 🟡 | 无 live trace |

---

## 7. 用量、额度、计费、统计与告警

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 请求记录 | Requests 页：按 agent/session/key 分组、失败/重试、try 行 | 200 条请求 + attempts/skips + 详情 | 🟡 | 无 session 分组 |
| Token/缓存/推理计数 | 输入/输出/缓存读/写/推理/调用 | 输入/输出/缓存读/写（prompt_includes_cache 标记） | 🟡 | 无 reasoning token 列 |
| 成本 | 列表价、自定义价、时段价、按账号/上游 key 账单 | 目录/models.dev 价、context_over_200k、按请求写死 | 🟡 | 无时段价/账单维度 |
| 额度窗口 | 5h/周/月、重置时刻、pace、剩余/已用 | 包读数 left/spent/aside/credits、逐时趋势 | 🟡 | 无窗口语义 |
| 额度提醒 | 到期未用、余额/用量告警、限额 | `unused_before_expiry`/`expiring_soon`；无桌面通知 | 🟡 | — |
| 输出速度 tok/s | 首 token、吞吐、按模型/组/agent 汇总、下限标注 | ❌ | ❌ | — |
| 上下文占用 | 每请求窗口占用、缓存占比、构成 | ❌ | ❌ | — |
| Sessions 统计 | 读各 agent 会话文件、每会话成本、子 agent、带宽 | ❌ | ❌ | 桌面/文件读取 |
| 请求流/进度 | 实时请求、进度、响应中速度 | insights + 在飞/峰值（RAII） | 🟡 | 无 SSE 进度流 |
| 插件统计 | 每插件/钩子/策略计数 | 每包中间件/事件/策略/钩子计数 | ✅ | `plugin_stats.rs` |
| OTLP | 导出 traces/metrics 到自建栈 | 无 OTLP；Prometheus 文本 | ❌ | `metrics` 仅拉取 |
| 计费 CSV/导出 | `magpie usage --csv`、字段全 | 无导出 | ❌ | — |
| 预算 | budget 插件：按 key/组/日周月限额 | **明确不做**默认限流/预算 | ❌（产品选择） | `REQUIREMENTS.md` §3 |
| 上游 key 归属 | 每次请求记录上游 key 指纹/名字 | 连接 id/账号 ref（HMAC） | 🟡 | 无上游 key 级账单 |

---

## 8. 隐私、遮罩、PII、脱敏与遥测

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 请求遮罩（masking） | 规则 + 本地模型识别密钥/密码/邮箱/卡号；占位符替换并在回复（含流式/工具参数）还原；Mask/Warn/Block；Never mask；自定义规则 | ❌ | ❌ | 大差距 |
| 遮罩失败关闭 | 开着却跑不了 → 503，不原样发出 | ❌ | ❌ | — |
| Masking 审计页 | 每请求遮罩了什么、厂商看到什么、Try it | ❌ | ❌ | — |
| 日志脱敏 | redact 插件、PII guard | 凭据不入日志；请求历史只存元数据 | ✅/🟡 | `reqlog.rs`、tripwire |
| 每日匿名统计 | 版本/系统/agent/provider/model/插件 id，可关/DNT | 无遥测 | ✅（更少外发） | — |
| OTLP/外部导出 | 可选 | 无 | ❌ | — |
| 本地隐私过滤 native | `native/privacy-filter` | 无 | ❌ | — |

---

## 9. Library、技能、Subagents、Hooks、RTK

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| Instructions | 按 agent/集/逐个开关写入各 agent 指令文件 | ❌（只有 agent 包写配置） | ❌ | 桌面资产库 |
| MCP servers 分发 | Library 里定义，写入各 agent 配置；本地/远程 | ❌ | ❌ | — |
| Skills | 链接或副本、编辑/更新、市场 | ❌ | ❌ | — |
| Subagents | 定义 + 每 subagent 模型 + Codex 子 agent 模型 | ❌ | ❌ | — |
| Hooks（agent 自身 hooks） | 写入各 agent hooks | ❌ | ❌ | — |
| Slash commands / rules | 写入各 agent | ❌ | ❌ | — |
| RTK / billion-context | 参考特有压缩/上下文能力 | ❌ | ❌ | — |
| Skill router | 按任务挑 skill | ❌ | ❌ | — |

---

## 10. MCP、Tools、搜索与 Artifacts

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| MCP server（网关内） | tools 包 → MCP；web_search/web_fetch | ✅ Streamable HTTP `/mcp`、`/mcp/magpie/tools`；tools 包 | ✅ | `mcp.rs`、`plugin_tools.rs` |
| 工具命名/冲突 | `<short>_<tool>` | 同；短名冲突报 `TOOL_NAME_AMBIGUOUS` | ✅ | `plugin_tools.rs` |
| 工具执行预算 | 55s | 55s | ✅ | `mcp.rs` |
| 工具错误语义 | `isError: true` | 同 | ✅ | `tests/mcp.rs` |
| 工具按需加载（MCP router） | ✅（tools on demand，减少上下文） | ❌（一次列出全部） | ❌ | — |
| 其他应用挂 MCP | ✅ | ✅（任何 MCP 客户端） | ✅ | — |
| 远程 MCP/局域网 | ✅ | ✅（网关可远程部署 + MCP） | ✅ | — |
| Web search（模型自搜/搜索 API） | 12+ 搜索 API、顺序/混用/多 key/失败回退、`web_search`/`web_fetch` MCP | search 包 `search` 钩子可被显式调用（`/api/v1/search/ask`、MCP）；无自动「模型自搜」与搜索 API 编排 | 🟡 | `plugin_tools.rs` |
| 厂商自带搜索/引用 | 中转厂商搜索（search=yes）、DeepSeek 聊天页、WorkBuddy 搜索服务、GLM search MCP、翻译后引用 | 无 | ❌ | — |
| Artifacts | MCP server、页面服务、Work/Artifacts、分享 | ❌ | — | 桌面内容工作台 |
| Fast tools | 快速工具路径 | ❌ | ❌ | — |
| 图片/视频工具 | generate_image/video | ❌ | ❌ | — |

---

## 11. Sessions、记忆、接力

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 读各 agent 会话 | Claude Code/Codex/Gemini/OpenCode… 文件聚合 | ❌ | ❌ | 桌面/本机文件 |
| 网关本地会话记录 | 有（gateway sessions） | 请求记录（无对话正文） | 🟡 | 只存摘要，不存正文 |
| 会话接力（换 agent 继续） | ✅ | ❌ | — | 桌面能力 |
| 会话成本/子 agent/带宽 | ✅ | ❌ | ❌ | — |
| 记忆（digest/distill/dream/semantic） | ✅ | ❌ | — | 桌面资产 |
| 会话迁移（文件夹改名） | ✅ | — | — | 桌面 |

---

## 12. 插件体系（核心对照）

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 插件类型 | provider、middleware、hooks、tools、search、agent、page、routing/strategy、budget、observer | provider、middleware、hooks、tools、search、agent、page、routing/strategy | 🟡 无 budget/observer | `packages.rs` kind 映射 |
| 运行时 | Bun 单 host；OpenCode provider 插件/pi 包原样 | QuickJS（中间件）+ Node 隔离 host（provider/hooks/tools/strategy）+ 静态描述符；**pi 包安装时拒绝** | 🟡 | `middleware.rs`、`gateway-provider-host` |
| `magpie.hooks` | onRequest/onResponse/onSignIn，异步 | 同（子进程，1s/2–10s 预算） | ✅ | `hooks.rs` |
| `magpie.middleware`（别名 `magpie.gateway`） | 进程内 moejs：onRequest/onAccount/onProvider/onEvent/onResponse、ctx.state、reject、改 model 重路由、events 过滤、50/250ms 预算、fail-open | 同（QuickJS 进程内），两个入口都接 | ✅ | `middleware.rs`、`tests/middleware.rs` |
| strategies/onUsage | 与中间件同 runtime/模块状态 | warm Node，独立加载；数据面（options/onUsage）已同源，模块状态不共享 | 🟡 | 差距表 W5 |
| 插件工具 | tools 包 → MCP | 同 | ✅ | — |
| 搜索提供方 | search 插件 → 模型自搜/搜索 API | search 包可显式调用；无「代模型搜索」 | 🟡 | — |
| Agent 插件 | 写其他应用配置 | 同（逐次确认+备份+restore） | ✅ | `agent.rs` |
| Page 插件 | 沙箱、桥、read/options/theme/ready/openPlugin | 同；四槽位面板、两类菜单、usage/routing 接管、文件白名单、服务端选项 | ✅ | `pages.rs`、`PLUGIN-PAGE-CONTRACT.md` |
| Provider 插件 | `config`/`models`/loader/fetch/auth/usage/checkin/actions/load | 同（QuickJS+Node，`auth.usage` 的 actions） | ✅/🟡 | `provider_host`、`package_auth` |
| 插件市场 | Discover（registry + GitHub tags）、安装/更新/回滚、图标、README、来源 | 同（809 并集、686 tagged 可装、镜像、未审查标记） | ✅ | `market.rs`、`Plugins.tsx` |
| 插件选项 | `magpie.options` 覆盖 | 同（服务端存储；页面与钩子/中间件共享） | ✅ | `packages options`、`pages options` |
| 插件签名/发布 | 社区包；Discord 流程；无 PR | 安装校验 sha512、GitHub commit 锁定；无签名 | 🟡 | — |
| 插件预算/observer | budget/observer 扩展点 | 无 | ❌ | — |
| 插件 UI 注入 | panels/actions/replaces | 同（Agent 页签、provider/agent 菜单） | ✅ | — |

---

## 13. 管理与共享（网关密钥、远程、密钥级别）

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 网关密钥 | 名称、模型模式、组绑定、账号绑定、MCP 开关、access level、限额、短期/OIDC | 访问密钥：标签、创建/轮换/启停/删 | 🟡 | 无模式/级别/限额 |
| 管理级别密钥 | admin local/any | 管理员 token（全局） | 🟡 | 无 per-key 管理员 |
| 浏览器防 CSRF | 管理 API 拒绝 Origin/Sec-Fetch | 同源判定 + Host/Origin guard | ✅ | `origin_guard.rs` |
| 共享/局域网 | 开关 + 每 key 限额 | 绑定地址 + allow-host；无共享 UI/限额 | 🟡 | — |
| Remote magpie | 跨机联邦 | 无 | ❌ | — |
| 统计 API | `/v1/magpie/stats` 等 | `/api/v1/insights`、`/requests` | 🟡 | — |
| 路由事件流 | `/v1/magpie/route` | 无 | ❌ | — |

---

## 14. 同步、备份、导入、镜像、更新

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 本地备份/恢复 | 自动备份、文件/使用历史、预览/撤销 | `backup.ps1` + `verify`/`restore` 演练 | ✅/🟡 | 无预览/撤销 |
| 云同步 | WebDAV/S3/Azure Blob/GitHub 加密仓 | ❌ | ❌ | — |
| 一次性迁移到新机 | ✅ | 手动数据目录/DPAPI 限制 | 🟡 | `OPERATIONS.md` |
| Provider 导入 | CC Switch/Claude Code/Codex/OpenCode/Alma | ❌ | ❌ | — |
| 导入链接（Add to magpie） | ✅ | ❌ | — | 网站生态 |
| 镜像 | npm/图标/安装/下载镜像 | npm/dist/GitHub 镜像、国内镜像开关 | ✅/🟡 | 无通用 provider 镜像 |
| 更新 | 自更新、通道、签名/attestation | 手动 `build.ps1 release`；无自更新 | — | 桌面能力 |
| Docker | 官方镜像、NAS、web UI | Dockerfile + 部署文档 | 🟡 | 无预构建镜像 |

---

## 15. 设置、桌面 shell、CLI/TUI

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 设置页 | 几十项：主题/语言/字号/托盘/币种/检查更新/镜像/OTel/隐私/遮罩/唤醒/快捷键/通知… | 仅主题/语言（本地偏好）；其余靠环境变量/配置 | 🟡 | 无集中设置页 |
| 托盘/菜单栏 | ✅ | — | — | 桌面 |
| TUI | ✅ 完整 TUI | ❌ | — | 桌面/终端 |
| CLI | `magpie provider/claude/codex/group/quota/settings/tool/search/tui…` | 无 CLI；脚本替代 | 🟡/— | 运维脚本 |
| 主题/语言 | 系统/亮/暗、多语言、字号 | 亮/暗、zh/en | ✅ | — |
| 唤醒/开机启动/快捷键 | ✅ | ❌ | — | 桌面 |
| 通知/告警 | 用量/余额/到期 | 页面提示 | 🟡 | 无系统通知 |
| 保活 | awake | ❌ | — | 桌面 |

### 15.1 参考 `settings.json` 的实际开关（本机配置逐项）

| 设置键 | 参考行为 | 本项目 | 状态 |
|---|---|---|---|
| `theme` / `lang` / `textSize` | 系统/亮/暗、多语言、字号 | 亮/暗、zh/en；无字号 | 🟡 |
| `tray` / `dockNever` | 托盘形态、是否进 Dock | 无 | — |
| `currency` | USD/CNY 展示 | 仅 USD | 🟡 |
| `otel` | OTLP 导出配置 | 无 | ❌ |
| `redact` / `redactModelName` / `redactModelAuto` | 日志脱敏与脱敏模型 | 无 prompt 脱敏 | ❌ |
| `lanKey` | 局域网共享密钥 | 访问密钥（无共享开关） | 🟡 |
| `sessionReads` | 是否读 agent 会话文件 | 无 | — |
| `pluginCheckins` / `checkinAt` / `pluginOptions` | 每插件签到开关与时刻、插件选项 | 连接级签到、包选项；无统一时刻表 | 🟡 |
| `updateEvery` / `updateChannel` | 自动检查更新与通道 | 无自更新 | — |
| `vision` / `auto-picks`（vision/drawer/video） | 视觉/绘图/视频自动选模型 | 无自动选模型；图片仅输入 | ❌ |
| `groupFirstToken` | 组内首 token 策略/超时 | 无 | ❌ |
| `searcher` | 选定搜索提供方 | 无搜索编排 | ❌ |
| `trayUsages` / `trayUsage` / `trayUsageEvery` | 托盘显示哪个用量窗口 | 无托盘 | — |
| `usageAlert` / `balanceAlert` | 用量/余额告警阈值 | 额度到期提醒（页面） | 🟡 |
| `agentCompacts` | agent 上下文压缩设置 | 无 | ❌ |
| `chinaMirror` | 国内镜像总开关 | 市场/npm 镜像开关 | 🟡 |
| `hiddenModels` | 按 provider 隐藏模型 | 无 | ❌ |
| `affinity.json` / `shared-groups.json` / `served.json` | 会话亲和、共享组、已服务账号 | 无亲和/共享组/服务台账 | ❌ |

---

## 16. 安全与运维

| 能力 | 参考 | 本项目 | 状态 | 说明 |
|---|---|---|---|---|
| 凭据加密 | 磁盘 JSON + Keychain；管理 API 明确不导出 | DPAPI/AES-GCM；密文只进不出 | ✅ 更严 | — |
| SSRF/私网防护 | netguard/egress/mTLS | DNS/IP 防护、私网需显式允许、禁重定向 | ✅ | `security.rs` |
| Host/Origin | 有 | 有 | ✅ | `origin_guard` |
| 单实例/数据锁 | 有（app/serve） | 有（run_lock） | ✅ | — |
| 审计/日志 | 请求日志、脱敏 | 固定字段 reqlog、凭据不入日志 | ✅ | — |
| 迁移 | migrations.json | 39 迁移、只追加、tripwire | ✅ | — |
| 发布/签名 | 签名+attestation | 无签名/attestation | ❌ | — |
| 部署形态 | macOS/Windows/Linux/Termux/Docker/NAS | Windows/Linux/Docker | 🟡 | — |

---

## 17. 测试与契约

| 维度 | 参考 | 本项目 | 状态 |
|---|---|---|---|
| 单元/集成 | Go 各包 + 子系统 Verification | Rust 751（含 39 个集成文件）+ 前端 235 | ✅ |
| 契约 | 文档 + 管理 API | OpenAPI 生成器 + 结构正反例 101/119 | ✅ |
| 真实上游验收 | 依赖用户账号 | 已有 web-glm、Agnes（三入口）、Cloudflare 与 21/32 条包连接的真实非流式调用；订阅整链与图片/流式 Responses 仍缺 | 🟡 |
| 浏览器验收 | 桌面/Web | 真实浏览器走查 + 截图 + DOM | ✅ |

---

## 18. 账号实测（用 magpie 的账号）

见文末「实测记录」一节（完成后补）。

---

## 19. 范围外清单（不假装支持）

1. 桌面 shell：托盘、窗口、TUI、CLI、开机启动、保活、快捷键、系统通知、更新器。
2. 90+ agent 的发现/配置改写/模型选择器/Profile：这是桌面聚合器的核心，网关没有「本机 agent 文件」这一层。
3. Library（instructions/MCP/skills/subagents/hooks/slash commands/rules/RTK/billion-context）与 Memory/Artifacts/会话文件聚合/接力：桌面资产与会话层。
4. 云同步（WebDAV/S3/Azure/GitHub）与 Remote magpie 联邦：单节点网关的产品边界；我们保留本地备份/恢复。
5. 每日匿名统计/遥测、图标代理：桌面发行侧行为。
6. 图像/视频生成、embedding/rerank、Gemini 入口、Google Vertex/Bedrock 专用签名：当前网关协议范围外（文本/图片输入/工具为主）。
7. pi 包运行时、TypeScript 直跑、单文件插件：宿主差异，已在 `PLUGIN-GAP` §12 给出理由。
8. 默认客户端限流/配额/预算：`REQUIREMENTS.md` 明确不做（归属记录保留）。

---

## 20. 最有价值的补齐顺序（若继续靠近参考）

1. **入口广度**：Gemini 形状入口、embeddings/rerank（如果产品要）。
2. **路由深度**：会话亲和 `stays`、组内嵌套组、usage/pace/smart 三种策略、per-key 组绑定。
3. **账号池语义**：同一 provider 多账号（而非多连接）、账号窗口/阈值/暂停、额度窗口模型。
4. **可观测**：输出速度、上下文占用、请求流/进度、成本按上游 key 与账号的账单、OTLP。
5. **隐私**：请求遮罩（规则+本地模型、Mask/Warn/Block、流式还原）——参考最有差异化的能力。
6. **管理/共享**：key 模型模式/限额/短期/OIDC、Remote 联邦。

---

## 本轮发现并修复的缺陷（2026-12-06 复测链）

1. **无 `/models` 的厂商连上却没有模型**（Cloudflare 的兼容端点对 `/models` 返回 405）：`ConnectionInput` 新增 `models` 声明，建连接时与静态清单一起播种目录；自定义端点表单新增可选「模型清单」，填了就不再请求 `/models`。契约与测试同步（`provider_connections.rs`、`addConnection.test.tsx`）。
2. **Qoder 家族的静态清单是错的**：`qoder-cn` 只有 4 个大小写不对的“层级名”（Ultimate/…），`qoder-team` 同样且未标记静态；参考 `plugin-providers.json` 里是 14/4 个小写模型 id。已按参考更正并加 `static_models = true`，建连接即得到目录。
3. **模型名以 `@` 开头会被当成 `model@连接` 显式目标**：Cloudflare 的 `@cf/...` 因此返回 `410 LEGACY_SOURCE_TARGET_RETIRED`。解析改为只有 `@` 后缀是 `pc_...`（或旧 `src_...`，保留 410）才算目标，其余整串当模型名；新增 `failover` 测试锁定。
4. **OpenAI 兼容回复里的 `function_call: null` 被判为非法**：Cloudflare 的成功回复带 `function_call: null`（`tool_calls` 也可能为 null），`inspect_message` 只接受“字段不存在”，于是把 200 判成 `upstream_invalid_response`。已改为「null 等同不存在，只有真实的旧 `function_call` 对象才拒绝」，并加单测。
5. **README / ARCHITECTURE 有与代码相反的旧断言**（openPlugin 未实现、options 在 localStorage、agent 只改 JSON、市场包不执行、SourceInput/Source 概念）：已按现状重写，接入单位统一为 Provider 连接。
6. **包内 fetch 被钉在 `config.api` 的 origin**（`chathost.mjs`）：AutoClaw 的 loader 会访问与 API base 不同的登录/资产主机，网关报 `chat fetch left the provider origin`，把可用的账号判成 502。参考 magpie 不钉 origin；改为只拒绝非 `http(s)` scheme，页面插件仍由 CSP 断网。
7. **loader 返回 `baseURL: ""` 时没有读模型自己的 `api.url`**：WorkBuddy 按模型把 chat 放在 `<endpoint>/v2`、Messages 放在 `<endpoint>/v1`，只取 provider 级 base 会拼错路径。现在按 `loaderOut.baseURL → model.api.url → provider api` 的顺序取。
8. **账号导入只留住 token，丢掉了 `metadata` / `accountId` / `uid` / `deviceToken`**：Cloudflare 的 accountId 在 `metadata` 里，导入后插件报“需要 32 位 Account ID”；AutoClaw/WorkBuddy 的设备字段同理。`package_sign_in` 现在保留整条 sign-in 对象（只把 `type` 定成识别出的形状），并把 `expires_at` 镜像成包读的 `expires`。同一 `provider+名称` 重导入原位替换凭据（200），不新建账号、不断开连接（`gateway-storage` 新增 `replace_subscription_credential`）。
9. **上游拒绝的原文被丢掉**：`UPSTREAM_PACKAGE_REFUSED` 只有错误码，WorkBuddy 的 400 与 AtomCode 的 502 看起来一样。现在错误 detail 带最多 400 字的单行响应体；正是它暴露出 WorkBuddy 的 “Non-stream chat request is currently not supported”。
10. **package 同步先读静态描述、后读账号目录**：Qoder CN 因此拿到厂商已不提供的层级名（`efficient`/`lite`），真实账号目录才是活的。现在有账号时先跑 `provider.models(models,{auth})`，拿到行就用，失败才退回描述符/静态目录。
11. **只支持流式的厂商无法服务非流式客户端**：WorkBuddy 明确拒绝 `stream:false`。非流式请求现在“首次被 4xx 且文案指出 non-stream 不支持”时，以 `stream:true` 重问一次，并用与其它聚合路径相同的完成判定把帧折成 `chat.completion`；没有 `finish_reason`/`[DONE]` 仍按截断失败，不返回半截答案。

## 实测记录

账号来源：参考项目本机的 `~/.config/magpie/plugin-auth.json`（用户明确授权「从参考 MAGPIE 里取」）。测试在 `preview` 实例上做，凭据只经脚本读入并写入 Vault，未打印、未写入仓库；测试连接/密钥/账号在结束后删除。

### 成功：Agnes AI（API Key 账号，参考项目的 `agnes`）

| 步骤 | 结果 |
|---|---|
| 建连接（`implementation_id=openai-compatible`，base_url `https://apihub.agnes-ai.com/v1`） | 201 |
| 同步模型 | 200，13 个模型（`agnes-2.5-flash`、`agnes-2.5-pro`…） |
| Chat 非流式 | 200，`finish_reason=stop`，content=`pong`；`reasoning_content` 有值；usage：prompt 317 / completion 27（reasoning 24、cache read 256） |
| Chat 流式 | 200，11 个 SSE data 帧，含真实 `[DONE]` |
| Anthropic `/v1/messages`（非流式） | 200，`type=message`，text=`pong`，usage input 317 / output 33 |
| OpenAI `/v1/responses`（非流式） | 200，`status=completed`，文本=`pong`，usage 317/22/339 |
| 请求记录 | 5 条 `agnes-2.5-flash` 均 `success 200`（其中 1 条流式） |

结论：**同一个真实账号经本网关的三个入口（Chat/Anthropic/Responses）都走通了**，含流式、推理内容与缓存计数；这是本轮新增的真实上游证据（此前只有 web-glm 一条）。

### 第二轮成功：Cloudflare Workers AI（连接级声明模型）

同一个 `cloudflare-workers-ai` 账号（参考项目里存的是 API key + accountId）：

| 步骤 | 结果 |
|---|---|
| 声明式连接（base_url `…/accounts/<id>/ai/v1`，`models` 填 2 个 `@cf/…`，不请求 `/models`） | 201，目录 2 条 |
| `@cf/meta/llama-3.3-70b-instruct-fp8-fast` | 200，`finish=stop`，content=`pong` |
| `@cf/qwen/qwen2.5-coder-32b-instruct` | 200，`finish=stop`，content=`pong` |
| `@cf/meta/llama-3.1-8b-instruct` | 上游 410：该型号已被 Cloudflare 标记 deprecated（厂商事实，不是网关拒绝） |

这一轮顺带修掉了两个只有真实调用才会暴露的缺陷：模型名以 `@` 开头被误判为显式目标；成功回复里的 `function_call: null` 被当成非法响应。

### 仍未通过：Qoder（账号登录态不可静态搬运）

- **Qoder CN**：静态目录已按参考更正为 14 个小写 id（建连接即可见），但把 `plugin-auth.json` 的 access 当静态凭据导入后，对话 401 `upstream_authentication_failed`。参考保存的 token 与本网关 Qoder 适配器需要的 job token / COSY 登录态不是同一种；要测必须走本网关自己的设备码/PAT 登录流程。
- **Qoder 国际版**：用参考 `qoder` 账号 + 临时声明模型（8 个）建连接，流式与非流式都是 502 `upstream_invalid_response`。目录与凭据都已到位，问题在适配器与上游会话形状（需要单独对照参考插件的请求/帧格式排查），本轮不把它写成“平台拒绝”。

### 清理

测试用的 6 条连接、3 把客户端密钥、2 个静态账号已删除；`.local/data` 只留下原有的 demo 连接与历史账号，测试凭据未写进任何文档/日志。

---

## 批量移植记录（2026-12-07，参考项目 → 本网关）

### 移植规模

| 项 | 数量 | 说明 |
|---|---|---|
| 参考 `plugins.json` 插件 | 51 | 48 个安装并启用 |
| 未安装 | 3 | 安装器按 `PLUGIN_TYPE_UNSUPPORTED` 拒绝（包未声明可识别的 kind/hook）：`@kevinfx/magpie-wps-lingxi`、`github:mu-zi-lee/magpie-our-free-model`、`github:asterwyx/magpie-agentrouter` |
| 参考 `plugin-auth.json` 账号 | 69 | 68 个可导入；`github-copilot` 只有 refresh、没有可用 token，跳过 |
| 重导入修复 | 68 | 同一 `provider+名称` 原位替换，保留连接绑定，补回 `metadata`/`accountId`/`uid`/`deviceToken` |
| package 连接 | 32 | 按包声明的 provider id；同 provider 多账号用 `magpie · provider#label` 区分 |

`.local/data` 保留这批插件/账号/连接（运行时数据，不入库）；本机到 npm/dist 主源的大响应会被截断，`market.mirror` 保持开启（npmmirror + jsDelivr），dist 索引下载另有 Range 续传。

### 冒烟方法

每条连接：`POST /api/v1/provider-connections/{id}/sync` → `GET .../models` → 用客户端密钥发一次真实**非流式** `POST /v1/chat/completions`（提示词固定 “Reply with exactly: pong”，`max_tokens=32`）。同步失败记录错误码；对话失败记录厂商原文（≤400 字）；成功的判定是 HTTP 200。

### 结果：27/32 同步成功，20/32 非流式对话成功

首轮 20 条 200；`officeace` 首轮同步瞬时 422 `PROVIDER_DESCRIBE_FAILED`，单独复测同步 200、对话 200（`deepseek-v4-flash-0731`，content=`pong`），计入后为 **21/32**。

| 结果 | 连接 |
|---|---|
| 对话 200（21） | agnes、atomcode、autoclaw-cn、cline、cloudflare-workers-ai、codearts、kilo-free-all、loomy、officeace（复测）、orcaterm、qoder-cn、qwenwork、raccoon、trae-cn、trae-global、workbuddy、workbuddy#bxd32s、workbuddy#coan5n、workbuddy#zbfflg、workbuddy-ai |
| 同步 200 但对话非 200（7） | kiro 404、marvis 503、minimax-code 503、opencode-zen-free 429、qoder 429、teleagent 502、zen-free-all 429 |
| 同步非 200（4） | doubao-work/doubaowork-direct/dumate/zcode：401 `SUBSCRIPTION_EXPIRED` |

说明：`codearts` 与 `loomy` 返回 200 且 `finish_reason=length`，32 token 预算被推理段占满，content 为空——是正常的 200，不是空回答缺陷。

### 失败原因（逐条原文已在上面的缺陷记录与运行日志中）

| 连接 | 厂商/账号事实 | 归属 |
|---|---|---|
| kiro | 包只接受 Anthropic `/v1/messages`，对 `/chat/completions` 返回 404；网关已按 `api.npm` 改发 Messages 形状（迁移 039，见 CHANGELOG 2026-12-07），但本机账号 token 已过期且 `not_refreshable`，本轮无法重跑真实调用 | 机制已补，缺真实验收 |
| marvis | 上游风控要求按请求上下文现算 `Ual-Access-MarvisExt.uskey`，依赖包内 `native/` 4 个文件与真实 qimei36 | 包/本机环境 |
| minimax-code | 上游 `direct_route_not_configured`（平台未为该账号开通直连路由） | 账号/平台 |
| opencode-zen-free、zen-free-all | `FreeUsageLimitError`：免费额度只在 OpenCode 客户端内可用 | 账号/平台 |
| qoder | 账号 0/0 credits，模型被标为不可用直到额度刷新 | 账号 |
| teleagent | 需要本机安装 TeleAgent ≥2.7.1 桌面端，服务器上不可得 | 不可部署（范围外） |
| doubao-work、doubaowork-direct、dumate、zcode | 参考项目保存的会话已过期（`expires` 已过） | 账号时效 |

### 本轮由冒烟暴露并修掉的缺陷

1. 包内 `fetch` 被钉在 `config.api` 的 origin → AutoClaw 502。
2. loader `baseURL: ""` 时没用模型自己的 `api.url` → WorkBuddy `/v2` 路径错误。
3. 导入只存 token、丢 `metadata`/`accountId`/`uid`/`deviceToken` → Cloudflare“需要 32 位 Account ID”；重导入还支持原位替换。
4. 上游拒绝原文被吞 → 无法区分账号坏与请求形状不对。
5. package 同步先读静态描述 → Qoder CN 拿到已下线的层级名；改为账号目录优先。
6. 只支持流式的厂商拒绝非流式 → 以流式重问并聚合；无 `finish_reason`/`[DONE]` 仍按截断失败。

### 控制台实测

- `#providers`：33 条连接（32 magpie + demo），逐卡渲染；agnes 展开 7 个模型。
- `#plugins`：已安装/已启用 48，接入连接 33，发现 170。
- 1280×900 与 390×844 均无横向溢出（`scrollWidth == clientWidth`：1265/1265、375/375）。
- 一次“控制台无法显示”来自重建前打开的旧 bundle 在哈希切换时取到过期懒加载块；`reload()` 后恢复，新开页面不复现。

---

## 接入连接页对齐（2026-12-07）

参考项目的 Providers 页是「一行一个供应商」的紧凑列表：左图标/拖拽手柄、供应商名与徽章、`signed in as <user> · N models`、账号/密钥胶囊（已登录方案、密钥掩码、needs a key、signed out）、启用开关、右箭头；点行打开编辑器，登录方式、账号、模型和代理都在编辑器里，不在行上平铺。

本轮把本项目的接入连接页改成同一层级：

| 参考 | 本项目 |
|---|---|
| 行：图标 + 名称 + 状态 + 账号/模型数 + 密钥胶囊 + 开关 + 箭头 | 行：头像 + Provider 名 + 状态徽章 + `provider_id`/站点 + 模型数 + 账号身份/状态 + 最近同步 + 单个「账号/登录」+ 开关 + 箭头 |
| 点行打开编辑器 | 点行/账号按钮打开抽屉：账号 / 模型 / 用量 / 高级四个页签 |
| 编辑器内登录方式与账号管理 | 已绑定账号卡（续期）+ 包运行时 methods + 第一方 methods + API Key 表单；没有方式时说明原因 |
| 停用的供应商折叠 | 「已停用」折叠；搜索与 全部/已启用/需要登录/已停用 筛选 |
| 包信息不占行 | 包名/版本、指纹、能力、删除移到「高级」 |

与参考仍有意的差异：本项目的账号跟连接走（一个账号一条连接），所以同名 Provider 的多个账号是同一列表里的多行，而不是参考那样一个 Provider 行内挂多个账号；多账号分组留作后续。

插件与接入连接现在共用一张三段式卡片：左侧图标；第一行名称 + 启用开关 + 删除；第二行完整简介（不裁切）；第三行登录/账号入口默认折叠，在卡片内展开。列数由 `auto-fit, minmax(min(100%, 21.25rem), 1fr)` 决定：1440px 三列、1280/1152/1000/960 两列、900 及以下单列；九个宽度下无横向溢出，名称/简介/账号无省略裁切。原来的右侧“选择登录方式”抽屉已删除；API Key 方法直接在卡片内出表单，OAuth/设备码仍用专用登录窗。接入连接的账号/续期/Key 在卡片内，模型/用量/高级保留抽屉。豆包工作原先没有登录入口，是因为静态扫描只读 `exports["."]`（2.x helper 无 methods）、运行时枚举又被桌面 App 探测的 `child_process` 禁令拦下；现在扫描全部 JS 模块并在运行时为空时回退 `auth_methods`，豆包显示「在豆包窗口中登录」。

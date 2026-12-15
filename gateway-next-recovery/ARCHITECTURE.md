# 架构边界 · ARCHITECTURE

> 本文描述**当前**实现（2026-12-06）。旧「接入源（Source）」体系已于 2026-12-02（G6）退出生产路径，旧表只读保留；现行接入单位是 **Provider 连接**。Magpie 插件兼容的完整契约见 `PLUGIN-GAP-2026-12-05.md`、`PLUGIN-PAGE-CONTRACT.md`；功能与参考项目的全量对比见 `FULL-COMPARISON-2026-12-06.md`。

## 三个概念

| 概念 | 定义 | 代码位置 |
|---|---|---|
| **平台目录**（Provider preset） | 某平台的地址、登录方式、固定模型清单与分类；只是描述，不含凭据 | `examples/providers/*/provider.toml`、`gateway-plugin-registry::providers` |
| **Provider 连接**（Connection） | 用户配置的一条接入：平台 + 实现（第一方适配器或已安装包）+ 地址 + 凭据引用/密钥 + 批准的能力 + 模型目录 + 启停 | `crates/gateway-control/src/provider_connections.rs`、`gateway-storage/src/provider_connections.rs` |
| **路由**（Route / Alias / Group） | 客户端可见的模型名 → 一个连接的某个模型；别名可带备选链，分组按策略对成员排序 | `routes.rs`、`groups.rs`、`routing.rs` |

补充：**账号**（Vault 里的登录态）由连接通过 `credential_ref` 引用；删除连接不删账号，删除账号解除绑定。一条连接 = 一个账号；同一平台的多账号用多条连接表达。

## 标识符与所有权

| 标识 | 归属 | 含义 | 不能拿来代替 |
|---|---|---|---|
| `provider_id` | 平台目录 | 平台稳定 id（地址、登录方式、静态清单） | 不是实现，也不是连接 |
| `implementation_id` / 包指纹 | 执行实现 | 实际发请求的适配器（第一方）或包版本+sha256+执行指纹 | 不是平台身份 |
| 连接 id（`pc_…`） | 连接实例 | 地址、能力、启停、凭据引用、模型目录 | 不是账号；删连接不删账号 |
| Vault 账号 id | 凭据 | 可轮换的登录态，可被多条连接引用 | 不是连接；API 只回元数据 |
| 模型名 / 别名 / 组名 | 路由 | 客户端调用的名字；最终落到 `(连接, 模型)` | 名字不拥有连接 |

## 一条请求的职责链

```text
客户端 ──Bearer gwk_…──▶ 客户端鉴权（keys）
                          │
                          ▼
              归属记录（attribution：key_id、X-Magpie-Agent/Purpose；只记录不拒绝）
                          │
                          ▼
        入口协议解析（Chat 透传 / Anthropic 显式转换 / Responses 显式转换）
                          │
                          ▼
              领域校验（relay::validate_request：角色/工具/字节上限/图片 part）
                          │
                          ▼
        异步 hooks（magpie.hooks：onRequest 可换 body，不可改 model/stream/tools）
                          │
                          ▼
        中间件（进程内 QuickJS：onRequest 可改 model 并重选路 / ctx.reject）
                          │
                          ▼
        选路（别名链 / 分组策略 / 冷却 / 繁忙 / 额度排序，插件策略可参与）
                          │
                          ▼
   每个候选：onAccount（可 skip）→ onProvider（只影响该次尝试）→ 适配器/包宿主发出
                          │
                          ▼
   回复：非流式 onResponse；流式逐事件 onEvent（可改/可丢）→ 客户端
                          │
                          ▼
   记录：requests + attempts + skips；额度趋势；插件统计；成本（按当时价目写死）
```

## 入口协议与转换

- **OpenAI Chat**（`/v1/chat/completions`）：透传上游原始字节；文本、图片引用与 function tools。
- **Anthropic Messages**（`/v1/messages`）：请求翻译为规范请求，上游 OpenAI/Anthropic 形状再翻译回 Messages（JSON 与 SSE、工具、finish_reason、usage）。
- **OpenAI Responses**（`/v1/responses`）：文本 + 工具；流式只发真实事件（`response.output_text.delta`、`response.completed`），未知事件不伪造。
- 三个入口都拒绝未知字段/块类型；图片只透传/等价转换，不解码、不落盘；上游不支持图片时**发请求前**拒绝。
- 工具只透传，网关不执行模型返回的工具调用；MCP 的 `tools/call` 只响应调用方显式请求。

## 各职责归属

| 职责 | 归属 | 位置 |
|---|---|---|
| 配置校验 | 宿主 + 连接契约 | `provider_connections.rs`、`plugin-api::validate` |
| 认证与凭据保管 | Vault（Windows DPAPI / 其他 AES-GCM） | `gateway-credentials` |
| 模型目录 | 连接级；厂商同步、静态清单或声明的模型列表 | `provider_connections sync`、`examples/providers` |
| 请求编码 | 第一方适配器 / 包 loader；描述符只改路径与字段名 | `gateway-relay/src/adapters`、`gateway-provider-host` |
| 响应与流式解码 | 宿主与适配器；插件不能声明的响应语义 | `relay::inspect_chat_json`、`sse.rs` |
| 错误分类 | 宿主固定码 + `X-Magpie-Sign-In` | `error.rs` |
| 账号池与冷却 | 宿主 | `pool.rs`、`execution.rs` |
| 路由 | 宿主；插件策略只排序 | `routes.rs`、`groups.rs`、`strategies.rs` |

## 订阅凭据的三条来源

| 来源 | 代码位置 | 说明 |
|---|---|---|
| OAuth2 授权流程 | `oauth.rs` | PKCE 授权码、设备码，端点由操作者或平台清单给出 |
| 导入续期凭据 | `subscriptions.rs` | refresh token + token 端点，可自动续期 |
| 静态凭据 | `subscriptions.rs` | 已知过期，不可续期 |
| 包自有登录 | `package_auth.rs` | 包 `auth.methods[]` 在隔离宿主执行；账号绑定连接 |

共同点：凭据只进 Vault；临期主动续期、单飞、401 重试一次；对外只回元数据；`X-Magpie-Sign-In` 区分 `expired` / `kept`。待授权状态仅在进程内存、单次使用、有 TTL（单节点假设）。

## 插件运行时

- **进程内中间件**：`magpie.middleware`（别名 `magpie.gateway`）在 QuickJS worker 池里跑 `onRequest/onAccount/onProvider/onEvent/onResponse`；每包编译一次、按请求 id 粘到同一 worker 以便 `ctx.state` 共享；250ms/50ms 预算，fail-open；可改 model 并重选路、可 `ctx.reject`。
- **隔离子进程（Node）**：provider 包、`magpie.hooks`、tools、路由策略、包自有登录与 agent 连接在 `gateway-provider-host` 里执行；权限模型只读包目录、禁写/子进程（页面服务例外）。
- **页面**：`page` 包在 `sandbox=allow-scripts` 的 opaque origin 帧里运行，CSP 禁网；桥提供 `ready/theme/read/options/openPlugin/onAction`；面板四槽位、两类菜单、`replaces`；选项写服务端存储。
- **agent 包**：只写其他应用的配置，预览路径 → 确认 → 逐文件备份 → 写入；不运行被配置的应用。
- **pi 包**：安装时 `PI_PACKAGE_UNSUPPORTED` 拒绝（网关没有 pi/Bun 运行时）。

## 观测性

- 每次完成的请求写一行固定字段的 JSON 到 stderr（`reqlog.rs`），不含提示词、正文、上游报文、带查询串 URL 或凭据。
- `requests` 保留最近 200 条摘要；`attempts`/`skips` 记录每次候选与跳过原因；`insights` 聚合调用方；`allowances` 给出额度趋势与到期提醒；`plugin_stats` 记录每包钩子/中间件/策略计数。
- `GET /api/v1/metrics` 提供 Prometheus 文本指标（管理员认证、无标签）。没有 OTLP 导出。

## 前端约束

- 页面只识别**字段类型与能力**（`PluginFields` 按 binding/kind 渲染），不出现 `if provider === "xxx"` 的平台分支。
- 声明的能力与实际宿主能力不符时（`unavailable_reason` / `blocked_reason`）明确拒绝并展示原因，绝不显示为可运行。
- 六个导航项是契约（`navLabels.test.ts`）；插件面板/接管用页签或页内区块承载，不新增导航项。

## 不做的事

- 不执行模型返回的工具/代码/命令（协议透传与调用方显式 MCP `tools/call` 除外）。
- 不做默认客户端限流/配额/预算（归属记录保留）。
- 不做桌面 shell（托盘/TUI/CLI/开机启动/保活/系统通知）、90+ agent 的配置改写与 Profile、Library/Memory/Artifacts/会话文件聚合、云同步与 Remote 联邦——范围与理由见 `FULL-COMPARISON-2026-12-06.md` §19。
- 不做 Gemini 入口、embeddings/rerank、图片/视频生成、Google Vertex/Bedrock 专用签名（当前协议范围）。
- 不把声明式描述符宣传成「可执行第三方插件」；市场可浏览、包已安装、插件可运行、真实上游已验收是四种不同状态。

# 架构边界 · ARCHITECTURE

> 三个概念必须区分。平台差异只允许出现在接入模块；安全、存储、转发治理由核心统一提供。

## 三个概念

| 概念 | 定义 | 代码位置 |
|---|---|---|
| **接入模块**（Adapter / Plugin） | 某类平台的协议、认证与模型规则。声明式描述符 + 协议 profile，不含可执行第三方代码 | `gateway-plugin-api`（契约）、`gateway-plugin-registry`（目录与内置模块）、`crates/gateway-plugin-registry/manifests/` |
| **来源实例**（Source） | 用户配置的一个具体上游：地址、凭据、启停、模型清单。同一家服务商可以有任意多个实例 | `gateway-domain::Source`、`gateway-storage::sources`、面板"接入源"页 |
| **模型路由**（Route） | 客户端请求的模型名 → 哪个来源实例的哪个上游模型 | 当前以 `model@source` 显式选择（`/v1/models` 目录 + chat 请求的 model 字段） |

## 一条请求的职责链

```text
客户端 ──Bearer gwk_…──▶ 客户端鉴权（control/auth）
                          │
                          ▼
              归属记录（control/attribution，只记录不拒绝）
                          │
                          ▼
        入口协议解析（OpenAI 原生 /v1/chat/completions 透传；
        Anthropic /v1/messages 经 control/anthropic 转换为规范请求）
                          │
                          ▼
              领域校验（relay::validate_request：角色/工具/字节上限）
                          │
                          ▼
              接入模块 profile（plugin-registry：路径/认证位置/字段映射）
                          │
                          ▼
              宿主统一出站（relay：超时/重定向禁用/私网防护/SSE）
                          │
                          ▼
                       上游来源实例
```

## 入口协议与转换（P5 边界）

- **OpenAI 兼容入口**（`/v1/chat/completions`）：原样透传，不转换。
- **Anthropic 入口**（`/v1/messages`）：显式的单一转换对——请求翻译为规范请求、
  上游 OpenAI 响应翻译回 Anthropic 形状（JSON 与 SSE 事件流、工具定义/调用/结果、
  finish_reason、usage）。未知字段**拒绝**而非丢弃。
- 不支持的协议对不在声明里夸大：新增入口协议时按同一模式实现新的转换模块并配
  端到端集成测试；"配置几个 JSON 路径"不构成协议转换。
- 网关不执行工具：两个入口都只传输工具协议。

## 各职责归属（P2 边界确认）

| 职责 | 归属 | 位置 |
|---|---|---|
| 配置校验 | 宿主 + 模块契约 | `plugin-api::validate`、`control/sources::save` |
| 认证与凭据保管 | 宿主 Vault | `gateway-credentials`（DPAPI / AES-GCM 密钥文件） |
| 模型清单 | 宿主 relay 按模块 profile 执行 | `relay::models_with_profile` |
| 请求编码 | 模块声明，宿主执行 | `protocol_profile.request_fields` → `relay::request_body` |
| 响应与流式解码 | **仅宿主**；模块不得声明响应语义 | `relay::inspect_chat_json` / `sse.rs` |
| 错误分类 | 宿主固定码 | `relay::check_status` / `inspect_error` |
| 可用性探测 | 宿主（端点探测 + 模型验证队列） | `control/sources::probe_endpoint`、`control/verification` |

## 新增来源的路径

1. **标准 OpenAI 兼容 API**：面板添加来源实例即可，零代码。
2. **路径/认证头差异**：新增 plugin manifest（`plugin.toml`）声明 protocol profile，
   放入 `--plugin-dir` 扫描目录；不改核心路由。
3. **订阅认证 / 异构协议**：新增独立接入模块（遵循 `gateway-plugin-api` 契约扩展），
   网络仍由宿主执行；禁止把平台逻辑堆回 `sources.rs`。

## 订阅凭据的三条来源（P4 边界）

| 来源 | 代码位置 | 说明 |
|---|---|---|
| OAuth2 授权流程 | `control/oauth.rs` | PKCE 授权码（RFC 7636）与设备码（RFC 8628）；端点由操作者显式填写，网关不预设平台 |
| 导入续期凭据 | `control/subscriptions.rs` | 已有 refresh token + token 端点，可自动续期 |
| 静态凭据 | `control/subscriptions.rs` | 已知过期，不可续期 |

共同点：凭据只进 Vault；来源通过 `source_subscription` 映射表引用账号，
切换账号会 bump `config_revision` 使旧验证结果失效（迁移 008）；
临期主动续期、单飞、401 重试一次；对外只回元数据。

待授权状态（PKCE verifier、device code）仅存进程内存、单次使用、有 TTL —
单节点假设的一部分，不适用于多节点。

## 观测性

每次完成的 `/v1/chat/completions` 输出一行 JSON 到 stderr（`control/reqlog.rs`）：
固定 13 字段白名单，`request_id` 与响应一致，按设计不含提示词、响应正文、
上游报文、带查询串 URL 或凭据。结构化日志不替代分布式追踪（未实现）。

## 前端约束

- 页面只识别**字段类型与能力**（`PluginFields` 按 binding/kind 渲染），
  不出现 `if provider === "xxx"` 之类的平台分支（已审计，2026-11-14）。
- 声明的能力与实际宿主能力不符时（`unavailable_reason`）明确拒绝并展示原因，
  绝不显示为可运行。

## 不做的事

- 不做 Sidecar/子进程插件宿主：进程隔离是一种执行方式，不是接入模块化的前提。
  只有确定需要额外运行时或隔离时，再单独立项。
- 不把声明式描述符宣传成"可执行第三方插件"。

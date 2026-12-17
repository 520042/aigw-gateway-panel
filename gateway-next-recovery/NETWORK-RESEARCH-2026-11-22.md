# 网络调研：同类项目如何处理客户端反代

**这份文件记录 2026-11-22 一次真实的网络调研**，用来回答一个此前没被诚实回答过的问题：本地 `_refs/` 里的 44 个目录是不是全部可参考的实践？

答案是否。`_refs/` 是 2026-10 前后拉取的一批仓库快照，此后社区出现了规模大得多的项目（最大的一个 59k 星），而本仓库从未联网核对过。这份文件补上那段空白。

---

## 0. 调研方法（可复核）

- 接口：GitHub REST API `/search/repositories`，`sort=stars&order=desc`
- 关键词：50 组，覆盖 5 个方向（LLM 网关聚合 / 客户端协议反代 / Web 转 API / 订阅池化 / Key 轮换）
- 规模：去重后 3,549 个仓库；筛出 **139 个** `pushed_at >= 2026-05-22` 且确实与「AI 网关/反代」相关的项目
- 深度阅读：4 个代表性项目（逐文件读源码，见 §2）
- 未做：运行任何外部项目、真实调用其上游端点

**网络限制（影响结论的边界）**：`api.github.com` 与 `github.com` 可用；`accounts.google.com` 与 `www.google.com` 返回 HTTP 000（不可达）；`raw.githubusercontent.com` 时通时不通，必要时用 `ghfast.top` 镜像。

---

## 1. 结论先行：三条架构路线，我们选了第三条

这些项目不是同类。按**它如何拿到上游凭据**可分三派，每派对「客户端反代」的处理方式根本不同。

| 路线 | 代表 | 凭据来源 | 对上游的假设 |
|---|---|---|---|
| **API 聚合** | `BerriAI/litellm`（63k）、`QuantumNous/new-api`（52k）、`Portkey-AI/gateway`（13k） | 用户自己填 API Key | 上游是公开 API，协议是 OpenAI/Anthropic/Gemini 三种之一 |
| **客户端协议复刻** | `router-for-me/CLIProxyAPI`（59k）、`justlovemaki/AIClient2API`（9k）、`dwgx/WindsurfAPI`（3k） | 复用官方客户端的登录态 | 上游只服务自家客户端，必须伪装成那个客户端 |
| **订阅池化 / 转售** | `Wei-Shaw/claude-relay-service`（13k）、`tbphp/gpt-load`（7k）、`Soju06/codex-lb`（3k） | 多个订阅账号池化 | 上游是订阅制，重点在多账号调度与配额分摊 |

**我们做的是第二种**（`REQUIREMENTS.md` §1.1 的定义），但我们的实现方式与它们有一个根本差异：

| 维度 | CLIProxyAPI 类 | 我们 |
|---|---|---|
| 扩展新平台的成本 | 改 Go/TS 源码，通常要动多个文件 | 新建一个 `.rs` 实现 3 个方法 + 一行注册 |
| 声明式部分 | 多数项目无 manifest，端点写死在代码 | `provider.toml` + `plugin.toml` 声明端点/字段/登录参数 |
| 平台数量 | 单个项目覆盖 4-8 个平台 | 157 条目录 + 21 个 adapter |
| 内容策略对抗 | 大量（见 §2.1 的 562KB 单文件） | 基本不做，留给 host |

**这不是「我们比别人好」，而是问题不同**：它们每个项目只深挖少数几个平台，能把全部复杂度堆在一个文件里做内容策略对抗；我们要装下 157 条目录，只能把「协议翻译」压缩成 trait 的三个方法。

---

## 2. 四个项目的深度阅读

选这四个是因为它们各自代表一种极端做法。每条事实都带文件路径，可复核。

### 2.1 `dwgx/WindsurfAPI`（3,159★，2026-11-22）— 单上游深挖的极限

**它是什么**：不是多平台网关，是 **Windsurf / Codeium / Devin 一个上游的三协议门面**。把 Codeium 的 Connect-RPC/gRPC 私有 protobuf 翻译成 OpenAI/Anthropic/Gemini 三套。「100+ models」指同一上游的模型数。

**凭据获取有 5 条独立路径**（这点值得学）：

| 路径 | 端点 / 文件 |
|---|---|
| 邮箱+密码 | `POST https://windsurf.com/_devin-auth/password/login` |
| 邮箱验证码 | `POST /_devin-auth/email/start` → `/complete` |
| Auth1 → session 交换 | `POST .../SeatManagementService/WindsurfPostAuth`，header `X-Devin-Auth1-Token` |
| 读本地客户端 | VSCode `state.vscdb` 的 `windsurfAuthStatus`；Devin CLI `~/.devin/credentials.toml` |
| 手动粘贴 | `devin-session-token$…` 直接当 pool key |

**关键技术事实**：它的 session token **没有过期时间也不能刷新**（`src/auth.js:3079`）——「once the server retires it, the ONLY way back is a full re-login」。刷新机制是「靠密码重登」+ 60 秒冷却 + 全局并发闸防 login stampede。

**协议层的两件事我们没有**：
1. 手写无依赖 protobuf codec（`src/proto.js`），字段号硬编码
2. Connect envelope vs gRPC 5 字节帧的**结构性判别**（`src/connect.js`）——因为 field number 0 非法，所以首字节 `0x00-0x03` 只可能是 envelope，无歧义

**它的规模代价**：`handlers/chat.js` **562KB 单文件**、`src/auth.js` 344KB、`tool-emulation.js` 135KB。全部为对抗上游内容策略。

### 2.2 `jwadow/kiro-gateway`（2,362★，2026-05-18）— 与我们同一个上游的相反选择

**它是什么**：单上游（Kiro/Q Developer/CodeWhisperer）的 Python 网关，**没有任何交互式登录**——只读本地文件/SQLite。

**与我们 `adapters/kiro.rs` 的直接对比（同一个协议，两条相反的抽象路线）**：

| 维度 | kiro-gateway | 我们 |
|---|---|---|
| 二进制 framing | **不解帧**：按 UTF-8 文本扫 `{"content":` 字面前缀，括号计数截 JSON | **真解帧**：读 prelude 12 字节、大端 `total`/`headers_len`、跳尾 4 字节 CRC |
| 帧完整性 | 截断的响应**会被当成正常结束**（EOF 时静默丢残留 buffer） | `transform_finish()` 在 buffer 非空时返回 `Err("STREAM_TRUNCATED")` |
| 平台数 | 1 | 21 |
| 代码组织 | 按功能层切（converters 61KB / streaming 39KB / parsers） | 按平台切（`kiro.rs` 17KB） |

**它比我们多做的**（这些是真实的边际知识，值得记录）：
- 工具描述超长 → 移到 system prompt，字段变成 `"[Full documentation in system prompt under '## Tool: {name}']"`
- 无 tools 时 `strip_all_tool_content()` —— Kiro 拒绝「有 toolResults 但无 tools」的请求
- `ensure_assistant_before_tool_results()` —— Kiro 要求 tool_result 前必须有 assistant
- 截断恢复：`truncation_recovery.py` + system prompt 注入 legitimization

**一个可直接验证的事实差异**：它无法校验帧完整性，我们能。这是 `transform_finish()` 这个 trait 方法存在的理由，此前没有外部证据支持这个设计，现在有了。

### 2.3 `lanqian528/chat2api`（3,839★）— 伪装成浏览器

**凭据**：手动粘贴 access_token / refresh_token，无 OAuth。

**反风控手段（全部硬功夫）**：
- `curl_cffi` TLS 指纹，`impersonate=safari15_3` 等 11 种
- **PoW 完整实现**：SHA3-512 碰撞，50 万次迭代，返回 `gAAAAAB` 前缀
- **Turnstile 是个纯 Python 的 JS 字节码解释器**（`chatgpt/turnstile.py` 13.7KB）——base64 解码 + XOR 出 JSON 指令序列，再用 20+ 操作码逐条执行。不调外部服务，直接模拟 VM
- Arkose 走外部服务
- Cloudflare **只做字符串探测就报错**，靠 WARP 换 IP 硬扛

**可借鉴的具体协议细节**（这些是真正的边际知识）：
- 对话请求四个 sentinel header：`openai-sentinel-chat-requirements-token` / `-proof-token` / `-arkose-token` / `-turnstile-token`
- `message.content.parts[0]` 是**累积全文而非增量**，下游要自己 diff
- 帧判定：`message.status == "in_progress"` 且 `role` 不是 user/system
- mirror 模式的 header 白名单（`reverseProxy.py:76-91`）说明了 ChatGPT 前端实际依赖哪些头

### 2.4 `leeguooooo/agent-cli-to-api`（85★）— 伪装成官方 CLI

**这条路线最值得注意**：它不需要任何反风控，因为**它伪装的是官方 CLI 而不是浏览器**。

| 上游 | 端点 | 关键 header |
|---|---|---|
| Codex | `POST chatgpt.com/backend-api/codex/responses` | `originator: codex_cli_rs` + `session_id` + `chatgpt-account-id` |
| Claude | `POST api.anthropic.com/v1/messages` | `Authorization: Bearer`（OAuth token 用 Bearer 而非 x-api-key） |
| Gemini | `POST cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse` | `User-Agent: google-api-nodejs-client/9.15.1` + `Client-Metadata: ideType=…,pluginType=GEMINI` |

**Codex 的一个硬约束**：`instructions` 必须**逐字匹配官方 allowlist 里的 prompt 原文**，所以仓库内置了 5 个官方 prompt 文件（4.3KB ~ 28KB）。

**它的结论性对比**（我认同）：
> chat2api 是「让服务端相信我是浏览器」，agent-cli-to-api 是「让服务端相信我是官方客户端」。后者的维护成本显著更低——官方 CLI 自己会跟进协议变更，而浏览器指纹和 PoW 难度需要持续逆向。

**这对我们有直接含义**：我们的 21 个 adapter 走的就是「伪装成客户端」路线，维护成本天然低于 `chat2api` 那类。但我们缺一件它们有的事：**它们读本地客户端的已登录凭据**（`~/.codex/auth.json`、`~/.claude/oauth_creds.json`）。我们目前只能自建登录。

---

## 3. 我们缺的能力（按证据分类）

### 3.1 真实缺口：本地凭据导入

`WindsurfAPI`（5 条路径里的 2 条）和 `agent-cli-to-api`（全部）都支持**读官方客户端已登录的凭据文件**。我们的 `LoginKind::OneClick` 在枚举里存在，注释写着「Read a credential already present on this machine」，但**没有任何实现**。

这是我们应该补的，因为：
- 它不需要用户再登录一次（客户端已经登过了）
- 它不需要任何反风控
- 我们已有 7 个平台的登录流程，加起来仍不如「直接读客户端」省事

**代价**：与 `REQUIREMENTS.md` §1.1 的「网关是服务端程序，不读客户端本地文件」有冲突。那一条当时是为了反驳「客户端反代 = 要连本地客户端」的误解。**读凭据文件是可选加速，不是运行依赖**——两条不矛盾，但需要在文档里写清边界。

### 3.2 真实缺口：账号池管理面板

`CPA-Manager-Plus`（4,099★）是**专门给 CLIProxyAPI 做的管理面板**，`Soju06/codex-lb`（3,456★）自带 dashboard。我们的「授权」页只有账号列表和几个按钮。

我们的 `SubscriptionAccount` 已有 `status` / `last_refresh_at` / `last_refresh_error` / `linked_sources`，**数据在，界面没展示**。

### 3.3 不是缺口：PoW / Turnstile / Cloudflare

这些是「伪装成浏览器」路线必需的。我们走客户端路线，不需要。**不引入是正确决策**，但要在文档里记住这个判断依据。

### 3.4 分类模型的一个已知不足

`WindsurfAPI` 和 `kiro-gateway` 都证明「一个上游可以有多个 host 面」：
- Windsurf：`server.codeium.com` + `server.self-serve.windsurf.com`（互为 fallback）
- Kiro：`runtime.{region}.kiro.dev`（现行）+ `q.{region}.amazonaws.com`（旧，`ListAvailableModels` 专用）

我们的 `provider.toml` 假设「一个源 = 一个 `base_url`」。遇到这类平台要么选一个，要么建两条目录项。**当前 157 条里没有这种情况**，但新增平台时会遇到。

---

## 4. 2026 年仍在更新的相关项目（139 个中挑出与我们最相关的）

### LLM 网关聚合
`BerriAI/litellm`（63k）、`QuantumNous/new-api`（52k）、`Portkey-AI/gateway`（13k）、`tensorzero/tensorzero`（11k，Rust）、`maximhq/bifrost`（9k）、`tbphp/gpt-load`（7k）、`respanai/respan-gateway`（988，Rust）、`smg-project/smg`（736，Rust）

### 客户端协议反代
`router-for-me/CLIProxyAPI`（59k）、`musistudio/claude-code-router`（38k）、`lidge-jun/opencodex`（18k）、`justlovemaki/AIClient2API`（9k）、`HarnessRouter/harnessrouter`（4k）、`badrisnarayanan/antigravity-claude-proxy`（4k）、`BenedictKing/ccx`（4k）、`Soju06/codex-lb`（3k）、`dwgx/WindsurfAPI`（3k）、`aimod-cc/Agent2API`（2.6k，Rust）、`shuishuipingan/qoder2api-hub`（658）、`TsinHzl/kiro2cc-proxy`（360，Rust）、`caigee-cmd/cli2api`（314）、`wicm84266964/Buddy2api`（148）

### Web 转 API
`chenyme/grok2api`（7.9k）、`basketikun/chatgpt2api`（7k）、`HanaokaYuzu/Gemini-API`（3.8k）、`xiaoY233/Chat2API`（1.7k）

### 订阅池化
`Wei-Shaw/claude-relay-service`（13k）、`nguyenphutrong/quotio`（4.9k，Rust）、`KarpelesLab/teamclaude`（527）、`AprilNEA/BYOKEY`（141，Rust）

### 账号池 / Key 轮换
`qixing-jk/all-api-hub`（5k）、`seakee/CPA-Manager-Plus`（4.1k）

---

## 5. 这份调研没有改变什么

诚实记录：**这次调研没有推翻我们任何一条已交付的设计**。

- 21 个 adapter 的 trait 设计 ✓（`kiro-gateway` 的不解帧做法反而印证了我们 `transform_finish()` 的价值）
- manifest + adapter 双分 ✓（对比项目的单文件方案，我们的选择在 157 条目录下是必要的）
- 不引入 PoW/TLS 指纹 ✓（走客户端路线不需要）
- `login_refused` 的撤销 ✓（这些项目里没有任何一个把「我们发错请求」当成「平台拒绝」）

它改变的是三件具体的事：**本地凭据导入是真实缺口**、**账号池面板是真实缺口**、**分类模型缺「一平台多 host」的表达**。这三条已记入 `REMEDIATION-2026-11-18.md` 的后续项。

# 全量接入计划 · 2026-11-15

你说「每个都要接入」。我把「每个」精确数出来了，也量了工作量。先说结论，
再说怎么走。

## 一、先说结论

**能全部接入，但不能一次做完，也不该由我一个人闷头写完再交给你。**

原因不是难，是三件事：

1. **约 1.8 万行平台特化代码**。主项目 21 个平台模块，单平台 196–1470 行。
2. **每个平台都要真实账号才能验收**。没有账号我只能证明「代码跑通了模拟」，
   不能证明「接上了」。按 `REQUIREMENTS.md` 第 10 条，那只能算机制验证。
3. **风险不对称**。写错一个平台的签名，你花时间配好、贴上账号，然后用不了，
   排查成本远高于我一次只交一个、当场能验一个。

所以我的计划是：**分批交付，每批可独立验收**。你想全要，我就按批全部做完，
但你要知道每一批的验收条件是什么。

## 二、「每个」到底是哪些

主项目 159 个来源里，**120 个不需要专门工作**（标准 OpenAI 兼容 + API Key，
面板添加即可，其中 7 个已写好 manifest）。剩下的 **39 个**需要专门接入：

### 按工作量分四类

| 类型 | 数量 | 需要的代码量 | 说明 |
|---|---|---|---|
| **A · 纯路径/签名差异** | 2 | 小 | `joycode`（✅ 已接入）、`codearts`（需 adapter） |
| **B · 仅认证方式不同** | 3 | 小 | `officeace`(Basic，✅ 已接入)、`loomy`(固定头，✅ 已接入)、`wb-gateway`×2(客户端头族) |
| **B2 · Cookie 但协议也私有** | 6 | 大 | `web-glm`、`apk-yuanbao`、`sub-kiro`、`web-monkeycode`×2、`apk-metaso`、`mimo` |
| **C · 设备码/扫码登录** | 4 | 中 | `cline`(WorkOS)、`apk-doubao`(扫码)、`apk-kuku`(扫码)、`apk-raccoon`(扫码) |
| **D · 完整私有协议** | 18 | 大 | accio×2、autoclaw×2、cloudcode×2、qoder×2、trae×2、coze、commandcode、devin、deepseek-web、chatglm、qwen-web、monkeycode×2、opencode、orcaterm |
| **E · 上游已失效** | 3 | 不做 | `anon-zen`(403 车道级封锁)、`apk-nano`、`apk-wps`（后两者**根本没有对话接口**，主项目自己也只保留登录/验活） |

> **2026-11-15 第二次更正**：此前说「4 个纯 Cookie 来源只差写 manifest」也是错的。
> `mimo` 与 `apk-metaso` 虽然认证方式是 Cookie，但**协议本身是私有的**：
> - `mimo`：两步调用（先 `POST /open-apis/chat/conversation/save` 建会话拿
>   `conversationId`，再 `POST /open-apis/bot/chat`），请求体字段是
>   `{msgId, conversationId, query, modelConfig, multiMedias}`，与 OpenAI 完全不同。
> - `apk-metaso`：打的是搜索接口 `/api/search/chat`，消息对象有 12 个字段
>   （`key`/`conversationId`/`engineType`/`markdownContent`…）外加 3 个随机 UUID。
>
> `request_fields` 只能**重命名**已有字段，不能凭空构造 `conversationId`，也不能
> 把 `messages` 数组压成一个 `query` 字符串。**这两个必须写 adapter**（主项目分别
> 700+ 与 1100+ 行）。

> **2026-11-15 更正（重要）**：此前把 6 个来源归为「签名类」是错的。逐个核实后：
> `officeace` 是 **Basic Auth**、`loomy` 是**额外请求头**（token 双写 + 随机 traceparent）、
> `wb-gateway`×2 是**整族客户端头**、`web-glm` 是**私有协议**。
> 真正需要签名计算的只有 `joycode` 与 `codearts`，其余四个被错分了。

> 注：`web-monkeycode` 在两个类别里都出现，因为它既是 Cookie 登录又是私有协议，
> 归到 D。分类表按「最难的那一项」定级。

## 二点五、adapter 机制的实际进展（2026-11-15 更新）

已完成并逐项端到端验证的内置 adapter（19 个）：

| adapter | 验证的协议特性 |
|---|---|
| `glm` | 私有请求体、模型后缀、MD5 签名头组、**累积快照流** |
| `accio` | Gemini/ADK `contents`、**凭据在请求体里**、增量流 + thought 过滤 |
| `coze` | bot_id 当模型、**HTTP 200 里的业务错误**、event 名在 SSE 行里 |
| `orcaterm` | **预备请求建会话** + 固定查询参数 + 纯文本错误帧 |
| `mimo` | 预备请求 + **命名凭据字段进查询串**（不是整段 Cookie） |
| `qwen` | 预备请求 + **token/Cookie 双凭据拆分** + phase 分流思考与正文 |
| `trae` | **非 Bearer 认证方案**（Cloud-IDE-JWT）+ SOLO 信封 + 自定义 SSE 事件 |
| `commandcode` | **NDJSON 第二套响应分帧** + SDK v5 信封 + HTTP 200 内错误事件 |
| `devin` | **任务型会话轮询**：POST 建会话 → 宿主轮询 GET → 终态取最后一条消息；不是一请求一流 |
| `cloudcode` | **GCP 项目号探测**（loadCodeAssist + onboardUser 轮询）+ 复合 OAuth 凭据取 token + Gemini 信封 + thought 过滤；覆盖 `sub-antigravity` |
| `kiro` | **AWS Event Stream 二进制帧**（第三套分帧，分片安全）+ CodeWhisperer 信封 + 复合凭据取 token/profileArn + 思考过滤；覆盖 `sub-kiro` |
| `deepseek` | **多跳协议链**（token→会话→PoW→补丁流）+ DeepSeekHashV1 wasm 求解 + 对象补丁聚合成 OpenAI 帧；覆盖 `web-deepseek`。**PoW 真机未验收** |
| `doubao` | **派生客户端身份进查询串**（19 位 device_id/web_id）+ Cookie 凭据 + `event_data` 嵌套 JSON 二次解析 + content_type 白名单；覆盖 `apk-doubao` |
| `yuanbao` | **会话号进 URL 路径**（`{id}` 替换）+ Cookie 只重建 hy_user/hy_token + `event: message` 的 think/text 分流；覆盖 `apk-yuanbao` |
| `autoclaw` | **非标准认证头名**（`X-Authorization`）+ **system 身份句风控白名单改写** + `max_tokens` 归一；覆盖 `apk-autoclaw` |
| `metaso` | **首页 HTML 提取引导 token**（GET + `<meta>` 解析）+ 门票 Cookie 存在性 + 登录 uid/sid 解析；覆盖 `apk-metaso` |
| `kuku` | **同一端点连调两次分配两个 id**（chat_id + query_id）+ chat_create 信封 + HTTP 200 内业务码校验 + TAG 帧分流；覆盖 `apk-kuku` |
| `qoder` | **COSY 签名**（RSA 包裹会话密钥 + AES-CBC 身份体 + 自定义 base64 + 五段 MD5）+ 官方 baseprompt 模板 + **信封 SSE**（内层 body 再解析）；覆盖 `apk-qoder` |
| `opencode` | **客户端指纹闸门**：`x-opencode-*` 会话头组 + 会话 id 形状 + `read`/`shell` 占位工具逐字声明（冲突工具改名让位）+ 禁发 `tool_choice:none`；覆盖 `anon-zen` 免费车道 |

另有 2 个**只需 manifest、无需 adapter** 的 OpenAI 兼容来源：

| manifest | 差异点 |
|---|---|
| `raccoon` | 两个固定客户端头（`X-Client-Platform` / `X-Client-Version`），缺了上游按未授权处理 |
| `lobster` | Bearer + 代理前缀；模型名必须精确小写，混排会被判「不支持的模型」 |
| `codex` | 纯标准透传（用户自有 Key），无平台特化 |
| `cline` | Cline register 换码后的 token 直接 Bearer；`/models` 公开，不能当验活依据（本仓库验活本就是对话探测） |

复用的宿主能力：`build(request, secret, prepared)`、`read(frame)`、
`headers(request, secret)`、`prepare()`、SSE event 名、增量/快照两种帧语义、
预备请求与命名凭据字段注入、**SSE / NDJSON / AWS Event Stream 三套响应分帧**、
**任务型 `is_task()` 分流（`run_task`：建会话 + 轮询 + 终态 + 超时）**、
**项目号探测钩子（`ProjectProbe`：复合凭据取 token + 项目探测/onboarding 轮询）**、
**adapter 派生查询串（`query()`）、URL 路径 id 替换（`id_in_path`）、
GET 预备请求与 HTML `<meta>` 提取（`PrepareMethod` / `ExtractRule`）、
多跳 runner（`run_deepseek` / `run_kuku` / `run_qoder`：凭据解析 + 多跳 + 单次聚合）**。

注：`deepseek` 的 PoW 求解 wasm 复制自参考项目（`deepseek_sha3.wasm`，26 KB，无 import），
字节码未经独立审计；wasmi 为解释执行。**合成挑战不可解，真机挑战未取得，故 PoW 求解与完整链路未完成真实验收**；
已验证的是凭据解析、请求摊平、对象补丁流、wasm 可加载、前序 token/会话/挑战三跳与失败封闭。

注：`cloudcode` 已覆盖「项目号探测」；「OAuth 访问令牌续期」仍依赖真实账号，
本项目无订阅账号、未做真实授权（见 `REQUIREMENTS.md` 与 `SOURCE-STATUS-2026-11-15.md`），
凭据刷新机制在订阅模块已有模拟验证，此处不重复声明为真实验收。

**仍未覆盖的协议机制**（诚实清单，不是"已无"）：

| 机制 | 影响来源 | 为什么没并入现有抽象 |
|---|---|---|
| **WebSocket 任务流** | `web-monkeycode`（×2） | 一次对话 = 建任务 + 挂 WS + 等上行事件；只在 WS 上一条流式会话，无 HTTP 响应体可读。**本次尝试未完成**：`tokio-tungstenite 0.21` 的 TLS 特性要求 rustls 0.22 / webpki 0.102，本机缓存只有 0.23 / 0.103，且当前无网络无法下载；去掉 TLS 特性只能走明文 ws://，不可接受 |

`raccoon` / `lobster` 已接入（只需 manifest，属 OpenAI 兼容透传，见 §二点五）。
`qoder` 也已接入（COSY 签名 + 信封 SSE）；其原凭据在主线记录里被上游拒绝，
**接入后仍需新凭据才能验收**。
剩余未接入只有 `web-monkeycode`（依赖阻塞，见下）。

注意 `autoclaw` 的身份句白名单是**平台风控规则而非协议**，会无预告变化，需要持续跟踪；
这是唯一不稳定的已接入来源。

两条已标注不做：`apk-nano`/`apk-wps` 没有对话接口。
`anon-zen` 已接入（`opencode` adapter），但其车道在某些出口地址会回 403
（FreeTierError），**未做真实调用验收**。

## 三、按什么顺序做

原则：**先做能立刻验收的，先做复用度高的，最后做一次性的。**

### 第 0 批 · 基础设施（先做，一次投入长期复用）

| # | 内容 | 为什么先做 |
|---|---|---|
| 0.1 | **Cookie 凭据录入与保管** | 7 个平台只需要它。当前 `auth_schema` 只能存单个 secret，Cookie 是一整段头 |
| 0.2 | **请求签名框架** | ✅ **已完成**。`joycode` 已用它真实验证通过；`codearts` 的算法（签规范化头列表 + 二次哈希 + 特定 Authorization 格式）超出通用部件拼接，走 adapter 更诚实 |
| 0.3 | **扫码登录框架** | doubao/kuku/raccoon 都是「出二维码→轮询→换 token」，差异只在端点和字段名 |
| 0.4 | **私有协议 adapter 骨架** | D 类 18 个需要共同的骨架：请求构造、响应转换、错误分类 |

这四项做完，A/B/C 三类大部分就只剩声明式配置。

### 第 1 批 · 签名类（6 个，不需要账号也能测签名算法）

`joycode` ✅ 已完成（模拟平台独立验算签名通过）→ `codearts`（需 adapter）

**验收条件**：签名算法对得上参考实现。`joycode` 已达成：测试里的平台按参考实现
重建签名材料并独立验算，不一致即 401。

### 第 2 批 · Cookie 类（7 个，需要你给 Cookie）

`web-glm` → `apk-yuanbao` → `apk-metaso` → `mimo` → `apk-nano` → `apk-wps` → `sub-kiro`

**验收条件**：你粘贴自己的 Cookie，经网关完成一次真实对话。

### 第 3 批 · 扫码/设备码类（3 个，需要你在浏览器扫一次）

`cline` → `apk-doubao` → `apk-kuku`（`apk-raccoon` 上游 401，先跳过）

**验收条件**：你在控制台点登录、在浏览器完成授权，网关拿到凭据后真实调用成功。

### 第 4 批 · 私有协议（18 个，最大的工作量）

按「你实际会用到的优先」排序，建议顺序：

1. `web-deepseek`、`chatglm`、`qwen-web` — 网页版逆向，参考实现多
2. `coze`、`commandcode`、`devin` — 有开放接口但协议不同
3. `qoder`×2、`trae`×2 — 各 1200–1500 行
4. `accio`×2、`autoclaw`×2、`cloudcode`×2 — 双站点，可共用大部分
5. `orcaterm`、`monkeycode`×2、`opencode` — 最后

**验收条件**：每个都要真实账号 + 真实对话。

## 四、必须说清的三件事

1. **我做不完一次 1.8 万行**。不是能力问题，是**没办法保证质量**——没有真实账号，
   我写完只能证明「代码能编译、模拟能过」。这类代码最容易出的错是字段名差一个字母、
   签名少一个参数，只有真实调用才暴露。

2. **D 类 18 个里有几个可能不值得做**。主项目自己记录的失效来源：`anon-zen`（403）、
   `apk-raccoon`（401）、`apk-qoder`（上游拒绝）。照搬过来一样不可用。

3. **有些平台的协议我没有独立验证过**。我读的是主项目实现和 `_refs` 里的参考项目，
   它们之间也会互相矛盾。遇到这种情况我会标明「按 X 项目实现，未独立验证」。

## 五、我建议的下一步

**先做第 0 批 + 第 1 批**（基础设施 + 6 个签名类）。理由：

- 不需要你提供任何账号：签名算法可以离线比对参考实现
- 覆盖 6 个来源，且为后面 7 个 Cookie 类和 3 个扫码类铺好路
- 做完你能立刻看到「39 个里已经接了 6 个」，而不是等我把 1.8 万行写完

如果你同意，我现在就开始。若你想调整顺序（比如先做你最常用的几个平台），
告诉我平台名，我按你的顺序来。

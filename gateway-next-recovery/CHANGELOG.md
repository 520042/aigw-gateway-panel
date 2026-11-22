# 变更流水账

按时间**倒序**记录每一次改动。目的只有一个：后面忘了当时为什么这么改、改到哪一步、还差什么，看这里。

规则：

- 每次改动落一个条目，写清**改了什么 / 为什么 / 证据 / 剩余**。只有结论、没有依据的条目没有价值。
- 提交号、测试数量、截图路径都要能对上；对不上就写「未验证」，不写「应该没问题」。
- 只记事实与判断依据。不把「写了 manifest」写成「已接入」，不把「模拟测试通过」写成「真实验收通过」。

相关文档：`REQUIREMENTS.md`（需求权威）、`REQUIREMENTS-AUDIT-2026-11-17.md`（需求一致性）、`SOURCE-MATRIX.md`（来源矩阵）、`SOURCE-STATUS-2026-11-15.md`（接入现状）、`UI-CHECKLIST.md`（UI 验收）、`FULL-REVIEW-2026-11-17.md`（独立审查）。

---

## 2026-11-22

### 客户端反代凭据：先去真实浏览器里点，再改能改的，并把做不到的原因写清楚

用户两句话都成立：**「这些跳转登录的接入源，你都点击过吗」**——没有，我此前只在 App 内模拟点击；**「一大半都要手动填写凭据，这已经违背了客户端反代组的初衷」**——35 个源里 27 个要手填，确实是问题。

**第一步做了此前从未做过的事：在真实 Chromium 里逐个打开 15 个授权页。**

这一步立刻纠正了我三个错误判断：

| 平台 | 真实浏览器看到 | 我此前的判断 |
|---|---|---|
| 豆包 | `login_url` 指向的 `/chat/login` 是**不存在的页面**（「未找到页面」） | 以为可用 |
| Trae | 授权 URL **缺参数时直接报「登录失败 网络错误」**，不降级 | 以为能打开 |
| Qoder | 授权页是**邮箱+密码+短信验证码** | 我按纯设备码实现的 |
| 秘塔 | 匿名即可搜索 | 标成了手动 |
| Raccoon | 「商汤小浣熊客户端 希望使用你的账号登录 → 登录并继续」 | 标成了手动 |
| Antigravity | `accounts.google.com` **连接超时**（本机不可达） | 未验证 |

**改掉的（2 个）**

- `apk-metaso`：`manual` → **`none`**。实测 `GET /api/my-info` 返回 `errCode:401` 但搜索照常出结果；凭据是页面 `meta-token` + `JSESSIONID`，adapter 每次自取，不是账号。
- `web-qoder`：`manual` → **`device`**。实测 `openapi.qoder.sh` 的 poll 端点返回 404（会话未就绪）而非 401，端点仍有效。

**同时修掉两个框架缺陷**（没有它们上面两条表达不出来）：

1. `LoginKind::Qr` 在校验里**同时**出现在「不能带 login_params」和「必须带 login_params」两个分支——任何 qr 条目都无法通过校验。
2. 「只有 `free` 组可以免凭据」把「无凭据」和「免费池」混为一谈。改为检查入口实际声明了什么：免凭据就不能有 `login_params`、也不能有 `login_url`。原测试 `only_a_free_lane_may_be_credential_free` 一并重写为 `a_credential_free_entry_offers_no_way_to_sign_in`——它守的旧假设正是要推翻的。

**为什么剩下 25 个仍要手动**（`CLIENT-RELAY-CREDENTIALS.md` 逐条列证据）：

| 类别 | 数量 | 代表 | 真实原因 |
|---|---|---|---|
| 平台强制 loopback 回调 | 9 | trae×2、accio×2、antigravity×2、lobster、raccoon | 授权页硬校验回调必须是 `127.0.0.1:<port>`。**Trae 已实测**：换 `localhost` 就报「登录失败」。服务器部署时用户浏览器回调不到服务器本机 |
| 参考项目里根本没有实现 | 11 | yuanbao、coze、nano、wps、joycode、qwenwork、deepseek-web、monkeycode×2、mimo、orcaterm | 逐条给了「零命中」的否定证据，没有依据就不能编 |
| 需真人扫码 | 2 | doubao、kuku | 端点**实测可用**（拿到 CSRF 和「请使用抖音 APP 扫码」文案），但扫码必须真人手机完成 |
| 平台端点已失效 | 1 | web-qwen | `POST chat.qwen.ai/api/v1/oauth2/device/code` → **405** |
| 不属于本组 | 1 | coze | 开放平台 PAT，不是客户端反代 |

证据：`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；API 实测 client 组 `manual` 27→25、`device` 7→8、`none` 0→1，157 条目录 `skipped: 0`。

剩余：
- 那 9 个 loopback 平台要可用，需要网关在**自托管单机**场景下临时绑本地端口收回调。技术上可行（`tokio::net::TcpListener` 已在用），但这是一个独立模块，本轮未做。
- `apk-coze` 应从 client 组移到 official 组，未做（会改变分组计数，需要一并调整测试）。
- 豆包 / 库库的扫码流程可做到「出码 + 轮询」，但没有账号无法验证到扫码成功，按规则须标「未完成真实验收」。

## 2026-11-22

### 登录窗口：七个平台三种骨架，统一成一套

用户说「这个还是有问题」。这次我没有靠猜——**把七个登录窗口逐个打开并测量了 DOM 结构**，问题立刻清楚了：

| 平台 | 子元素序列 | login-step 高度 |
|---|---|---|
| Cline / MiniMax / Kiro | head → hint → code块 → 按钮 → hint → hint → actions | 150px |
| WorkBuddy / Qoder | head → hint → **无 code 块** → 按钮 → hint → hint → actions | **141px** |
| Loomy | head → **无 hint** → 表单 → actions | 306px |

同一个登录功能，出现了三种元素集合和三档高度。这就是「框架元素不一样」的具体内容。

**三个具体成因**：

1. WorkBuddy / Qoder 的 `authorize_url` 是平台首页（不携带 code），所以没有码块——但界面对此**什么都没说**，只是少渲染一段，看起来像缺了一块。
2. `start.instruction` 是后端返回的 **英文**句子（`"Open authorize_url in a browser, finish signing in, then poll this login."`），直接显示在中文界面里。
3. Loomy 的密码流程不显示通用 hint（这是对的，那句话会说「密码不会经过网关」），但也没给替代说明，于是标题和内容贴在一起。

**改法：一套骨架，内容按形态变**

```
drawer-head → [hint] → login-step(标题 + body) → [login-status] → actions
```

- `login-step` 是统一的步骤块，标题说明「这一步是什么」（下一步 / 填写账号 / 已授权 / 登录未完成），body 内部按形态渲染（码块 / 无码说明 / 密码表单 / OAuth 粘贴框）。
- 无码平台也有码块那个位置，显示「这个平台不需要输入代码」——**保留位置比省略更能表达意图**。
- `login-status` 是状态行，**中文**，取代后端的英文 `instruction`。
- 成功时状态行隐藏、标题带 CheckCircle 图标、按钮从「取消」变成「完成」。

**顺带修掉一个真实的 UX 缺陷**：web-glm 的游客登录在**一次请求内**完成，所以点击后窗口瞬间消失——实测点了 `web-glm` 后 `drawers: []`，账号 `sub_ff5dc48d…` 已入库，但操作员什么都没看到。现在成功后停住，显示「已授权，账号已创建」+「完成」按钮，关闭时才刷新列表（`authorized.current()` 从轮询里移到 `cancel()`）。

证据：重新测量后七个窗口元素计数为 **7×drawer-head、7×login-step、7×actions**，`login-status` 出现 6 次（web-glm 成功态正确隐藏）。`verify` REAL_EXIT=0（前端 228 tests）；`ui-audit` 412×915 与 1440×900 PASS。

**一处我自己造成的断言错误**：改完后原有测试 `stops polling once authorized` 失败，因为它断言「授权后立即回调 `onAuthorized`」。测试的意图（停止轮询）是对的，但断言点跟着实现走错了方向——改成断言「成功标题可见 + 轮询停止 + 点完成才回调」。

## 2026-11-22

### 第一条真实的端到端链路：登录 → 入库 → 绑定源 → 上游真实调用 → 标准格式返回

需求台账 R17 是「每条登录链路必须走到真实发一次对话」。这篇是第一次做到。

**链路**：`web-glm` 游客登录 → 账号入库 → 建源 → 绑定账号 → 客户端 key 发 `/v1/chat/completions` → GLM 上游真实返回。

```
非流式: {"choices":[{"message":{"content":"OK"}}],"object":"chat.completion"}
流式:   data: {"choices":[{"delta":{"content":"1, 2, 3!"}}],"object":"chat.completion.chunk"}
        data: [DONE]
```

**走通的过程中修掉 5 个真实缺陷**，每个都是拦路的：

| # | 缺陷 | 症状 |
|---|---|---|
| 1 | **源必须有密钥才能创建**，但凭据来自订阅账号——先有鸡还是先有蛋 | `SECRET_REQUIRED`；登录拿到的账号无处可绑 |
| 2 | 对话路径用 `source.has_secret` 判断「有没有凭据」，不算订阅账号 | 绑定成功的源仍然拒绝服务 |
| 3 | `web-glm` 插件声明 `auth_placement = "cookie"`，但游客 token 是 JWT 需要 `Authorization: Bearer` | 上游 `40001 bad request`——和签名错同一个码 |
| 4 | adapter 缺少 `X-Device-Id`/`X-Request-Id`/`X-App-*` 头 | 同上，`40001`，无法区分是缺头还是签名错 |
| 5 | adapter 把 `content` 发成字符串，GLM 要**块数组** `[{type,text}]` | 上游 `400 invalid param` |

**还有一个最严重的架构缺陷**（不是 glm 特有，影响所有 adapter 平台）：

- `aggregate` 被 `eof_completes_stream()` 强制为真 → **`stream: true` 静默变成 `stream: false`**，客户端要流式却收到一整个 JSON。
- 流式分支用 `inspect_chat_json` 检查 OpenAI 形状，**从不调用 `adapter.read`** → adapter 平台的流式请求全部被判 `INVALID_SSE`。
- 更隐蔽：我加了 adapter 转换后，发送语句仍然用原始 `frame` 字符串，**转换结果被丢弃**。诊断打印 `adapter=Some("glm")` 但输出仍是 GLM 原始帧才暴露。

修法：`aggregate` 只看 `streaming_only`（`eof_completes_stream` 是「流结束即完成」的事实，不是「要聚合」的理由）；流式分支对 adapter 帧调用 `read` 并转成 `openai_chunk`；发送 `value` 而不是 `frame`。

**两个 manifest 层面的修正也只有在真实调用下才能发现**：GLM 的 `content` 块数组、`meta_data` 信封。我把 4 种 body 变体都实测了一遍（minimal / +model / +prompt / +model+prompt+stream 全部 200），确认**多余字段无害，唯一的硬要求是 `content` 必须是块数组**——所以 `model`/`prompt` 保留，只改 content 形状，并在 adapter 测试里固定住这个断言。

**保留了一个诊断**：`check_status` 在 debug 构建下打印上游 4xx 的响应体（截断 400 字符）。理由是：上游 4xx 对调用方只报稳定错误码、不带 body，这让「请求形状错」和「凭据被拒」看起来完全一样——这个歧义已经让我误诊两次（URL 带 query 的 400、content 是字符串的 400）。

证据：两种模式都实测通过（上面两段输出）；`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿含新增的 content 块断言）。测试数据（账号/源/key）已清理。

剩余：
- 只有 `web-glm` 一条链路走完。另外 6 个已验证登录的平台（cline/minimax/wb×2/qoder/kiro/loomy）**没有对应 adapter 的端到端验证**——它们的 adapter 是否也有同类「字段形状与上游不符」的问题，只有真实账号能发现。
- 游客身份能力受限（`is_guest: true`，只能调免费模型）。

## 2026-11-21

按 `CLIENT-RELAY-REFERENCES.md` §1 继续，这一条是这批里最省事的——**没有验证码，没有浏览器，没有扫码**。

**流程**（两跳，参考 `_refs/Patrick130306-loomy2api/docs/PROTOCOL.md` §4.1）：

1. `POST /login/account/getPuKey` → `{pukey: <base64 DER>, rcode: <服务端 nonce>}`。**`rcode` 是服务端 nonce，不是人机验证码**，这是整条链路可脚本化的关键。
2. `POST /login/account/byPwd`，密码用 RSA PKCS#1 v1.5 加密，随 `rcode` 提交 → `{session, userid}`。

两个接口都要 HMAC-SHA1 签名，签的是**九行**字符串（其中两行在没有自定义头时为空但必须保留）。少一行就是 `401 Unauthorized`，看起来像「密码错了」。

为此新增：`LoginKind::Password`、`LoginParams::password`（两跳端点与字段名）、`LoginParams::account_signature`（签名方案 + `base` 信封 + 随机字段）。

**三个只有实测才发现的坑**：

| 现象 | 真实原因 |
|---|---|
| `010003 请求参数错误` | `base` 信封缺 `traceid`（必须 32 位 hex 且每次不同）。错误文案既不说是哪个字段，也不说为什么 |
| `401 Unauthorized` | 九行签名里那两行空行必须保留 |
| `LOGIN_START_FAILED`（网关自己的 502） | 平台用 **HTTP 200 + `code`** 表达业务失败（`220202` 解密失败 / `220204` 密码错误），网关只看到「没有 token」就当成自己的故障了 |

最后一条改了两个错误码：`LOGIN_KEY_UNAVAILABLE`（取公钥那跳失败）与 `LOGIN_CREDENTIAL_REFUSED`（平台拒绝这组账号密码），不再把平台判定说成网关故障。

**这是第一条密码经过网关的流程**，所以界面文案必须诚实：原来的通用提示是「网关会打开平台自己的授权页；你的密码不会经过网关」——对这条流程是错的。现在 password 流程不显示通用提示，改为「密码会经过网关（加密后发给平台），但不会被保存」。密码只在那一次请求里存在：提交后立刻从组件状态清除。

实测：`getPuKey` 返回 200 + 公钥；用真实 RSA 加密提交后平台返回 `220204 密码错误`；网关把它转成 `LOGIN_CREDENTIAL_REFUSED` 并显示中文说明；提交后密码输入框已清空（`passwordValue: ""`）。`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；`ui-audit` 新增 `drawer-login-password` 步骤，412×915 与 1440×900 全 PASS。

剩余：
- 没有可用的真实 loomy 账号，**密码正确的那一步未验证**（只验证到「加密正确、平台判定凭据错误」）。
- `apk-antigravity` 未接：Google OAuth 在本机被墙（`accounts.google.com` 返回 HTTP 000），无法实测授权链路。
- 参考实现里还有 12 条可代跑链路未接。

### 客户端反代登录：上一轮我把「我们发错请求」写成了「平台拒绝」

用户贴了 WorkBuddy 截图：界面说 `LOGIN_REFUSED_BY_PLATFORM`。我去查 `_refs/` 里的参考实现，四个平台**全是我们请求错**，上游一个都没拒绝：

| 平台 | 我们发的 | 参考实现（路径:行） | 实测结果 |
|---|---|---|---|
| WorkBuddy | `POST /v2/plugin/auth/state`，无 query 无头 | `?platform=workbuddy` + 四个 `X-No-*: true`（`Agent2API login.rs:995`、`endpoints.rs:330-335`） | 修正前 400 `platform is empty`；修正后 **200 + authUrl** |
| Cline | `api.cline.bot` 收 JSON | `api.workos.com/user_management/authorize/device` 收 form（`luawei1-cline2api/auth.go:18-19,131`） | 修正前 401「请用最新版 Cline」；修正后 **200 + user_code** |
| MiniMax | 不存在的 `agent.minimax.cn/v1/device/*` | `account.minimax.cn/oauth2/device/code` form + PKCE（`Ebony…/minimax-oauth.ts:203-224`） | 修正前 HTML 错误页；修正后 **200 + user_code** |
| Qoder | 不存在的 `deviceToken/create` | **无 create 请求**，本地拼 PKCE 授权 URL，轮询 `openapi.qoder.sh`（`qoder2api-hub-main/qoder_accounts.py:3229-3310`） | 修正前 404；修正后 **200 + 授权 URL** |

**三层根因，逐层掩盖**：

1. 端点与参数错（上表）。
2. `device_login_request` 里硬编码 `header::CONTENT_TYPE, "application/json"`，把调用方传入的 `application/x-www-form-urlencoded` 覆盖掉了。表单参数以 JSON 发出 → 平台拒绝。这一条修之前，即使端点改对了也照样失败。
3. `security::base_url` 拒绝任何带 query 的 URL（它守的是聊天目的地，那里 query 可能改写凭据落点）。登录端点需要 `?platform=`，于是校验在**请求发出前**返回 400 `invalid_source_url`，又被 `login_start_error` 映射成「平台拒绝」——所以加了日志也一条上游响应都没有。

第 3 条最恶劣：**一个 URL 校验失败，被我写成了对四个平台行为的判断**，还固化进目录（`login_refused = true`）、界面（「登录已被上游拒绝」徽章）和测试。全部撤销。

**改了什么**：

- `LoginParams` 新增 `body_encoding`（query/form/json）、`auth_query`、`auth_headers`、`pkce`、`audience`；`DevicePending` 新增 `status200_or_400_pending`（MiniMax 两种「还在等」形态都认）。
- 授权请求与轮询都按 manifest 构造，PKCE verifier 留在进程内、只发 challenge。
- 支持**没有 create 请求**的授权 URL 形态（Qoder）：整条这一类的登录原本完全不可达。
- `device_login_request` 尊重调用方的 `Content-Type`；带 query 的登录 URL 只校验 origin。
- 网关侧校验失败改为 `LOGIN_REQUEST_MALFORMED`（500），不再冒充「平台拒绝」。
- 5 份 provider.toml 的 `[login_params]` 按证据重写，每条都写明参考实现的文件与行号。

**新增文档** `CLIENT-RELAY-REFERENCES.md`：35 个客户端反代源逐条对照参考实现，分「自动登录可行（15）/ 需人介入（13）/ 参考项目根本没有（6）」，并列出 14 个参考项目已支持但我们还没纳入的平台。

证据：五平台实测全部 `OK`（cline `user_code`、minimax `user_code`、两个 wb `authUrl`、qoder `authorize_url`）；`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；`ui-audit` 412×915 / 1440×900 PASS。

剩余：
- 参考实现里可代跑的另外 15 条登录链路尚未接入（`CLIENT-RELAY-REFERENCES.md` §1 有逐条参数）。
- 需人介入的 13 条（扫码/短信/读客户端存储）与参考项目也没有的 6 条，只在文档里定性，未做界面引导。
- 轮询拿到 token 后的凭据入库与 token→chat 头族的完整链路，本轮未做端到端验证（只到「拿到 device_code / authUrl」这一步）。

### 三处分类与登录缺陷：官方 Key 混入转售商、订阅混入客户端反代、客户端反代登录走不通

用户报的三条我都复现了，其中两条是真的，第三条比用户描述的更严重。

#### 一、官方 Key 里混进了第三方转售商（真）

参考项目自己的 notes 里有 12 个源被描述为「聚合网关」，例如 `api-302ai`：「按量付费的聚合网关：一个 Key 覆盖 Claude / GPT / Gemini」。它们的 Key 不是模型厂商签发的，但被 `api-` 前缀机械归进了 official。

判据用 `ProviderGroup::Charity` 自己的定义（「Key 不是厂商签发，服务不承诺可用性」）来分，而不是用「是否聚合」：

| 处置 | 条目 | 理由 |
|---|---|---|
| official → charity | 302.AI、AiHubMix、AiOnly、BurnCloud、CherryIN、DMXAPI、ocoolai、ph8、Tokendance（9 个） | 转售别家模型，与模型厂商无合同关系 |
| 保持 official | Vercel AI Gateway、腾讯云 TokenHub、PPIO（3 个） | 厂商自营的聚合服务，有合同主体 |

official 90 → 81，charity 17 → 26。

#### 二、订阅反代里混进了客户端反代（真）

按 `REQUIREMENTS.md` §1.1 的定义（客户端反代 = 复刻只服务自家客户端的私有协议）判：`sub-antigravity`（cloudcode）、`sub-devin`（devin）、`sub-kiro`（kiro，凭据从客户端导出）三个绑的是客户端协议插件，凭据来自客户端，不是订阅 OAuth 授权。

**只改 group，不改 id**：已有源用 `provider_id` 引用，重命名会静默解除关联。sub 14 → 11，client 32 → 35。

#### 三、客户端反代无法跳转授权（真，且根因不止一个）

逐个实测 5 个「设备登录」平台，**上游本身就在拒绝**：

| 平台 | 上游响应 |
|---|---|
| Cline | `401 Unauthorized: Please make sure you're using the latest version of Cline` |
| Qoder | `404` on `/api/v1/deviceToken/create` |
| MiniMax | 返回 HTML 错误页，不是 JSON |
| 腾讯 copilot（2 个） | `400 10001:platform is empty` |

网关原来把这些全部折叠成 `LOGIN_START_FAILED`（502、可重试），于是「平台拒绝」看起来像「网关故障」，操作员会一直点重试。

修了四层：

1. **错误区分**：`device_login_request` 把上游状态带出来，4xx → `LOGIN_REFUSED_BY_PLATFORM`（400，不可重试），5xx/无应答 → `LOGIN_START_FAILED`（502，可重试）。Cline 走的是编译内 connector，单独接上同一个分类函数。
2. **错误码文案**：11 个登录错误码（`LOGIN_START_FAILED`、`LOGIN_FLOW_UNSUPPORTED`、`LOGIN_EXPIRED`、`LOGIN_IN_REFUSED_BY_PLATFORM` 等）在 `i18n/errors.ts` 里**一条都没有**，全部只显示泛化提示。补齐。
3. **可操作出口**：失败时不再只给「重试」。平台 4xx 拒绝时显示「改用『手动填凭据』」，并真的打开该平台的凭据表单。目录里加 `login_refused` 字段，5 个平台标注后列表直接显示「登录已被上游拒绝」，点之前就知道。
4. **订阅 OAuth 完全没入口**（用户没提，我查出来的）：`sub-claude` / `sub-codex` 声明 `login = "oauth"`，但 `login::start` 只接受 `device`/`qr`，前端也只会调它，所以点登录必然 `LOGIN_FLOW_UNSUPPORTED`；真正能用的授权面板所在的页面已不在导航里。后端 `preset_start` 其实**已经支持**任意目录 oauth 平台（实测 `sub-claude`、`sub-codex` 都能生成真实授权 URL），缺的是前端调用。补了授权码流程（打开授权页 → 粘贴平台显示的码 → 完成），并把 `PresetPlatform` 从 `'claude_code'` 放开为 `string`。

#### 顺带修的两个真 bug

- **抽屉搜索跨分类**：搜索时列表被限制在「第一个有命中的分类」里，搜 `MiniMax` 只显示 official 的 2 条，`minimax`（客户端反代）被静默丢弃。改为搜索结果跨分类，并给每行标出所属分类。
- **两个搜索框同名**：页面搜索和抽屉搜索都用 `aria-label="搜索名称、地址或模型 ID"`，读屏无法区分，脚本也会驱动到被遮住的那个。抽屉改为「在平台目录里搜索」+ `data-testid="drawer-search"`。这一条是我自己测试时踩到的——`fill` 一直没反应，查出是命中了页面那个输入框。

证据：
- `verify` `REAL_EXIT=0`：前端 **229 tests / 32 files**（新增 2 项：跨分类搜索、拒绝登录徽章），Rust 全绿（新增 4 项不变量：客户端协议必属 client、转售商不得为 official、厂商自营聚合保留 official、拒绝标记不得改写 login 种类）。
- API 实测分组：official 81 / sub 11 / client 35 / charity 26 / free 4 / custom 0，合计 **157**，`skipped: []`。
- 登录状态实测：cline / apk-qoder / minimax / wb-gateway 均 `LOGIN_REFUSED_BY_PLATFORM retryable=false`。
- 浏览器实测（412×915）：Cline 抽屉显示完整中文解释 + 「改用『手动填凭据』」按钮，点击后 `form: true`；`sub-claude` 抽屉生成真实授权 URL 并出现授权码输入框。
- `ui-audit` 412×915 / 1440×900 / 761×900 三视口全 PASS（5 页 + 4 抽屉）。
- 截图：`.local/login/M1-client.png`、`M2-sub.png`、`M3-cline-refused.png`、`M4-manual-form.png`、`N1-oauth-claude.png`。

剩余（真实、未修）：
- **这 5 个平台的自动登录在修好之前无法使用**：上游已拒绝，不是网关能绕过的。目前给出的路径是「手动粘贴客户端里的令牌」，这需要用户自己有对应客户端账号。
- `sub-copilot`、`sub-grok`、`sub-kimi`、`sub-zcode` 等声明 `login = "manual"` 但 notes 里写了设备码/OAuth 流程 —— 它们的 `login` 比实际保守（手动可行，自动未接），未改动。
- 目录里 `free-*` 公益站与转售商同组，名称已改为「第三方中转」以覆盖两类。

### 「自定义」重做成三个字段，并为它补上 Anthropic 出站协议

用户的原话是判据：「我要的自定义，你看看我们的记录，我说的是只需要选择协议、端点和 APIKey」。记录（`.workbuddy/memory/2026-10-19.md:58`）写的是「名称/协议(OpenAI兼容|Anthropic协议)/URL/Key → 保存并同步模型」。

**我错在哪**：上一版把 `onCustom` 接到 `SourceForm` 并把 `preset` 置空，于是「自定义」得到的是完整上游表单——名称、适配插件、接口地址、API Key、模型 ID、模型验证、启用开关。这跟「手动录入上游」逐字重复，用户一眼就看出来：「跟我的其他地方的功能不是重复的吗？你为什么老偷懒呢」。

**新实现**：`web-src/src/pages/sources/CustomEndpointDrawer.tsx`，只有三项。

| 项 | 形式 |
|---|---|
| 协议 | 两张卡片：`OpenAI 兼容` / `Anthropic`，各带一行「实际会怎么发」 |
| 端点地址 | 一个 URL 输入框，切换协议时若为空则预填该协议的官方 origin |
| API Key | 一个密码框 |

其余全部派生：名称取主机名（非默认端口才带端口）、`plugin_id` 由协议决定、`enabled` 恒真、`allow_private` 恒假、模型不发送而是在保存后拉取（抽屉里也有手动拉取按钮）。

**协议选项不能只是文案**。原来网关只有 OpenAI 兼容出站，Anthropic 只有入站（`/v1/messages` 转 OpenAI）。要放这个选项就得真有实现，否则就是 `REQUIREMENTS.md` §4 禁止的能力谎报。因此新增：

- `crates/gateway-relay/src/adapters/anthropic.rs`：请求体（`system` 提顶层、`max_tokens` 必需、工具用 `input_schema`、工具结果转 `tool_result` 块）、SSE 具名事件读取、`end_turn/stop_sequence → stop`、`refusal → content_filter`、用量读取。17 个单元测试。
- `examples/plugins/anthropic/plugin.toml`：`chat_path = "v1/messages"`、`auth_placement = "header"` + `auth_header = "x-api-key"`、`api_version_header = "anthropic-version"`、`builtin_id = "anthropic"`。
- `adapters/mod.rs`：注册进 `builtin()` 与 `builtin_ids()`。

**端到端实测**（本地假上游，非真实厂商）：上游收到 `POST /v1/messages`、`x-api-key: sk-ant-test`、`authorization: null`、`anthropic-version: 2023-06-01`，请求体 `{"max_tokens":16,"messages":[{"content":[{"text":"hi","type":"text"}],"role":"user"}],"model":"…","stream":true,"system":"Be terse."}`；网关回给 OpenAI 客户端 `finish_reason: stop`、`content: "Hello."`。

**顺带修掉一个通用缺陷**：`aggregate.rs` 用 `self.usage = usage` 整体覆盖。Anthropic 的 `input_tokens` 在 `message_start`、`output_tokens` 在 `message_delta`，第二次把第一次冲掉，于是每条回复的 `prompt_tokens` 都是 `null`——看起来像「该平台不报用量」，实际是这里丢了。改为按字段合并并派生 `total_tokens`，实测从 `null` 变为 `9`（输入 9 + 输出 3 = 总 12）。补了 `usage_reported_across_two_frames_is_merged_not_replaced`。

**同时修了 `ui-audit` 三处自身缺陷**（都是这次新增抽屉步骤暴露的）：

1. 清理语句按 `aria-label` 找关闭按钮，而那个标签是翻译过的（`关闭`/`Close`），什么都没匹配到 → 抽屉一直开着 → 后续步骤全部失败。给 `Drawer` 加了 `data-testid="drawer-close"`（顺带修掉用 `:last-of-type` 却选中主题按钮的问题）。
2. 每个步骤都改为自己打开需要的抽屉：原来的步骤依赖上一步的抽屉还开着，清理一旦生效就报「did not open」——失败在步骤的前置条件，不在 UI。
3. 探针的扫描范围只认 `source-form-drawer`/`add-source-drawer`，新抽屉没列进去，于是扫到背后的页面，报了 13 条「被遮挡」。补上选择器后归零。

证据：
- `verify` `REAL_EXIT=0`：前端 **227 tests / 32 files**、Rust 416 项、40 API paths / 49 operations。
- `ui-audit` 412×915、1440×900、761×900 三视口全 PASS，含 5 页 + 4 抽屉（新增 `drawer-custom-endpoint`）。
- 浏览器实测：`fieldCount: 2`、`hasNameField: false`、协议切换预填 `https://api.anthropic.com`、拉取模型真实失败时如实显示 `upstream_forbidden`。
- 截图：`.local/custom/K-{phone,desktop}-{1-open,2-anthropic,3-probe}.png`。
- 需求固化：新增 `REQUIREMENTS-LEDGER.md`（R1–R11 + 走偏记录），内含本轮两条走偏条目。

剩余：
- **无真实 Anthropic 或第三方 Anthropic 兼容代理凭据，未做真实验收**（已在适配器注释、清单注释和台账 R5 三处写明）。
- 工具调用的 `input_json_delta` 分片参数未组装：`read` 是无状态单帧函数，拿不到跨帧累加；`content_block_start` 给出的工具名与 id 是可靠的，完整参数需非流式回复。已写在适配器注释里，不谎称支持。
- 测试用的源与客户端密钥已删除（204），假上游进程已停止。

### 自定义入口：被列表溢出压住，又被剩余空间甩到底部

操作员两次指出「自定义」不对：先是它作为分类条里的一个 chip，点开就离开列表、手机上还滚出屏幕；我把它移进列表，测得 `top: 928`、`inView: false`（要滚过 58 个平台才够得着）；再移到 `.drawer-body` 之外，截图里**「再显示 78 个（共 90 个）」的按钮压在它身上**。

**根因不是位置，是滚动。** `.drawer-items` 在手机上只有 `flex: 1 1 auto; min-height: 0`，**没有 `overflow-y`**，所以列表内容 727px 撑不进 652px 的盒子时并不滚动，而是向下溢出 75px 画在自定义行上（`.drawer-list` 底边 918，自定义行 862–903，重叠 15px）。Playwright 直接报 `elementHandle.click: ... <button class="drawer-custom-row"> intercepts pointer events`——这不是观感问题，是**「再显示」按钮点不动**。

三处一起修：

1. `.drawer-items` 变成真正的滚动容器（`min-height: 0` + `overflow-y: auto` + `overscroll-behavior: contain`）。证据：`overflowY: "auto"`、`scrollH 729 > clientH 660`、`scrollTop` 设 400 → 实际变 69（到底了），抽屉本身 `scrollTop` 设 200 → 0（不再整页滚）。
2. `.drawer-body` 从 `flex: 1 1 auto` 改为 `flex: 0 1 auto`。改前免费车道（4 项）下自定义行被钉在 `862`，中间空 400px；改后 `431`，紧贴第 4 项。长分类仍在 `862`（不把行顶出屏幕）。
3. 桌面端自定义行与平台列同宽：`width: calc(100% - var(--drawer-rail) - var(--drawer-rail-gap))`，两个值来自 `.drawer` 上新增的 `--drawer-rail: 220px` / `--drawer-rail-gap: 14px`，和 `.drawer-body` 的网格轨道共用同一组变量（先写过 `calc(100% - 234px)`，手算的 234 正是这两个数之和，漂移只是时间问题）。实测桌面 585px = 列表宽度；手机 388px = 全宽。

**顺带修了探针自己的假阳性**：改完后 `ui-audit` 报两条 `covered`（`show-all` 被 `drawer-custom-row` 遮挡）。查下来 `.catalogue-more` 的矩形有 15px 在裁剪区外，中心点落在自定义行上——**那个按钮根本没渲染出来**。探针改成只测「可视部分」的中心（与所有裁剪祖先求交集，交不出 4px 就跳过）。改完必须证明它还抓得住真事：注入一个 `position: absolute` 浮到「再显示」按钮上的自定义行，`clean: []` → `injected: [{tag:"button","by":"button.drawer-custom-row"}]`，说明裁剪逻辑没有把真实遮挡一起吞掉。

另修一个假 flake：`tests/auth.test.tsx` 里「注销后草稿被清空」那步在和 cargo 并行时偶发失败、单跑必过。该测试自己写明「断言的是草稿没了，不是表单怎么到达」，1s 默认轮询让它变成机器负载的测量。三处 `findByTestId` 显式放宽到 5000ms。

证据：
- `verify` 通过（`REAL_EXIT=0`）：前端 215 tests / 31 files、40 API paths / 49 operations。
- `ui-audit` 三个视口全 PASS（412×915、1440×900、761×900），每个都含 5 页 + 3 抽屉。
- 截图：`.local/custom/H-phone-*.png`、`H-desktop-*.png`（两视口各 open / list-bottom / expanded / form）、`J-{official,subscription,client,charity,free}.png`（五个分类逐个切换）、`I-injected-occlusion.png`（注入遮挡，证明探针有效）。
- 五个分类实测行位置：免费车道 `rowTop 431`，其余 `862`；`gap` 一律 12px；`rowW` 手机 388 / 桌面 585。

新增到 `UI-VERIFY.md` 的陷阱：设了 `flex: 1` 但没设 `overflow`（溢出压住下层并抢点击）、对裁剪区外元素做命中测试（假阳性）、内容区用 `flex: 1 1 auto`（短内容撑出空白）、`cd` 不跨调用保留（`REAL_EXIT=127`）、把 `findBy*` 的 1s 当结论、只看进程数不看父子关系、隧道 `host already connected` 其实是本机旧 supervisor 在占用。

剩余：隧道核对时发现本机有两支 supervisor（11/21 01:17 起的 45040/10480 一直在维持隧道，我 10:42 又起了一支 6720），已停掉多余的那支，只留原来一支 + 1 个 `devbridge`，隧道实测 200。这支旧 supervisor 的启动方式（key 从 stdin 传入）没有留下记录，下次重启前需要按 `scripts/tunnel-supervisor.sh` 头部说明重新注入 `DEVBRIDGE_KEY`。

### 抽屉空白：flex 把剩余空间分给了搜索框

操作员截图里，选中「免费车道」后搜索框和分类条之间有一大段空白。我一开始测不出来，因为**只在默认的「官方 Key」分类下测**——那个分类有 12 项，列表填满，没有剩余空间可分配。

复现条件：**选一个项目少的分类**（免费车道只有 4 个）。这时 `.drawer` 是 flex 列，`.drawer-body` 只需 226px，**剩余空间被分给了搜索框那个 flex 项**，它从 37px 被拉到 **522px**。

修法：只有滚动区参与拉伸，其余子项 `flex: none`：

```css
.drawer > .hint, .drawer > .search-field, .drawer > .drawer-head, .drawer > .actions { flex: none; }
.drawer > .drawer-body { flex: 1 1 auto; min-height: 0; }
```

修后五个分类实测完全一致：搜索框 **37**、分类条 **44**、列表 **712**、间距 12。

**顺带修掉选中项跑出视野**：横条在手机上横向滚动，从滚动后的位置点分类，选中的 chip 会留在视野外——列表显示一个分类、横条看起来选中另一个，读起来像选错了。加 `scrollIntoView({ inline: 'nearest' })`：五个分类实测选中项均在视野内，`scrollLeft` 从 0 递增到 231。

**我的测量失误**：第一次只测默认分类，得出"没有空白"的错误结论。教训——**测布局要用极值数据**（最少、最多），默认值往往是最"正常"的那个。

---

## 2026-11-21

### 接入源窗口不统一：根因是 React 复用了同一个表单实例

操作员说"几个接入源的窗口还是不统一"。逐个截图后，测出来**三个窗口的内容完全一样**——都显示上一次打开的那个平台（OVHcloud）。

**根因**：`SourceForm` 挂在 `{editing && <SourceForm .../>}` 上，**没有 `key`**。React 复用同一组件实例时，`useState(初始值)` 只在首次挂载执行，之后不再重置。所以：

- 先开 OVHcloud → 名称/地址/模型都是 OVH
- 再开 DeepSeek → 仍是 OVH 的名称和地址
- 再开「自定义」→ 还是 OVH

三个窗口看起来一样，不是因为样式不统一，而是**内容是残留的**。

**修法**：`key={editing === 'new' ? \`new-${preset?.id ?? 'custom'}\` : editing.id}`。按平台 id 生成 key，每次打开都是新实例。

**顺带修掉一处文案矛盾**：DeepSeek 窗口的密钥框存在且可填，上方却写"此协议不发送上游凭据，请选择无需认证"。原因是 `authKindFor` 在密钥为空时返回 `none`，提示按 `auth` 分支取值。新增 `pluginKeyOptionalUnset`：「当前未填写密钥，因此不会发送凭据；填写后将以 Bearer 令牌发送。」

同时删掉 `full` 分支里重复的 `authHint`——编辑窗口原本把同一句提示打印两次。

**验证**（每次先重新加载页面，避免残留抽屉被当成新窗口测）：

| 窗口 | 名称 | 密钥字段 | 提示条数 |
|---|---|---|---|
| 免 Key（OVH） | OVHcloud AI Endpoints | **无** | 0 |
| DeepSeek | DeepSeek 官方 API | 有 | 1 |
| 自定义 | **空** | 有 | 1 |

**教训**：我前一轮"验证三种表单"时，因为没在用例之间重新加载页面，测出来的全是同一个残留窗口，于是得出"三处都正常"的错误结论。**测多个窗口必须在每个用例前重置页面**，否则测的是上一次的状态。

---

## 2026-11-20

### 抽屉宽度：column flex 里的两个 CSS 陷阱；自定义表单归入同一套

操作员指出「免费车道」和「自定义」两处仍没对齐。实测（412×915）确认两个问题都存在，而且**第一个问题我修错了两次**。

**问题一：抽屉列表只有 59% 宽**

| 尝试 | 结果 |
|---|---|
| 原始 | 分类横条 469px（比抽屉 412 还宽），挤压列表 → 列表 **230px** |
| 第一次修：`width: 0; min-width: 100%` | 横条被推到抽屉**底部**，上方一整屏空白 |
| 第二次修：`min-width: 0; max-width: 100%` + 父容器 `align-items: stretch` | **388px 满宽，位置正确** |

两个陷阱都记进 `UI-VERIFY.md` 了：

- **column flex 里 `align-items: start` 控制的是水平方向**。桌面 grid 需要它，手机 flex 列需要 `stretch`；一个词之差让每个子元素按内容收缩。
- **column flex 里给滚动容器 `width: 0` 是 `flex-basis: 0`**，会把它推到容器末尾，不是"允许它比内容窄"。正确的是 `min-width: 0`。

**问题二：自定义表单是另一套**

选「自定义」时 `preset` 为 null → `shape = 'full'` → 渲染完整表单（含「所属平台」「适配插件」两个下拉）。虽然也是同一个抽屉组件，但字段构成不同，读起来像另一个窗口。

新增 `manual` 形态：与 `credential` 共用字段布局，只额外保留「适配插件」（手填没有平台可继承适配器），去掉「所属平台」。实测该表单现在只有：名称 / 适配插件 / 地址 / 密钥 / 模型 / 验证 / 高级选项——与其他平台一致。

顺带补回一处遗漏：窄形态原本不显示「凭据如何发送」的说明，而那是适配器决定的、每种形态都该有的信息。加回后既有测试 `通过 x-api-key 发送` 恢复通过。

**工具也补了**

`ui-audit` 之前只扫五个页面，**抽屉完全不在覆盖范围内**——这次的缺陷就只在抽屉里，工具会一路 PASS。现在加了三个抽屉步骤（选择抽屉、公益分类、免 Key 表单），并规定**抽屉打不开算失败而不是跳过**。实测 `card: 388`（满宽）。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 215 项；`ui-audit` 在 412×915 与 390×844 下五个页面 + 三个抽屉全部通过。

---

## 2026-11-20

### 手机端逐个入口、逐个展开态全量检查：修掉吸顶遮挡

操作员问"你有从第一个侧栏查到最后一个侧栏吗"。这次按清单全部走一遍，不跳。

**清单（5 页 / 7 处折叠 / 4 处弹层 / 2 处 details）与结果（全部 390×844）**

| # | 入口/状态 | 结果 |
|---|---|---|
| 1 | 概览，4 屏 | 无溢出无遮挡 |
| 2 | 上游源，折叠态 | 无 |
| 2 | 上游源 + 已配置展开 | 无 |
| 2 | 上游源 + 授权新账号展开 | 无 |
| 2 | 上游源 + 模型路由展开 | 无 |
| 2 | 上游源 + 三者全展开（5672px） | 无 |
| 3 | 模型与分组，折叠态 | 无 |
| 3 | 模型与分组 + 3 个源展开 + 订阅账号展开 | 无 |
| 4 | 访问密钥 | 无 |
| 4 | 一次性密钥弹窗 | 无 |
| 5 | 请求记录 | 无 |
| 5 | 请求详情弹窗 | 无 |
| 6 | 源卡片「模型验证」details 展开 | 无 |
| 7 | 表单抽屉 顶部 / 中部 / 底部 | 无 |
| 7 | 表单抽屉 +「高级选项」展开 | 无 |
| 8 | 选择抽屉（分类横条 + 列表） | 无（上一轮已修） |
| 9 | 登录抽屉 | 无（上一轮已修） |

**这一轮找到的真实缺陷：吸顶栏压住表单内容**

`P7-form-bottom` 截图里，手机端表单抽屉的**吸顶标题盖住了「API 密钥」输入框的一半**，吸底按钮区截断了最后一行。

第一次修（负边距 + `scroll-padding`）**没修好**，实测仍有 2 个字段压在标题栏下。原因是 **sticky 元素在文档流中仍占位**，滚动内容会从它下面穿过；`scroll-padding` 只影响 `scroll-into-view`，不影响自由滚动。

**最终方案：手机上取消吸顶。** 长表单照常滚动——标题随内容滚走，操作按钮在表单流末尾的自然位置。没有东西浮在输入框上方，符合"手机上用手指滚一屏表单"的实际用法。

**一个测量口径的自我纠正**：`controlsOutside: 8` 曾让我以为还有遮挡，但那是在统计"滚动容器内的控件超出视口"——那就是滚动本身。改按"控件是否被其它元素覆盖"判断后归零。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **215 项 / 31 文件**。演练用的密钥已删除，源 4 个、分组两个空组，恢复基线。截图在 `.local/full/`。

---

## 2026-11-20

### 登录面板是真的坏：它渲染在页面底部，不在屏幕上

操作员说"还是没改好"。上一轮我只统一了选择抽屉和表单抽屉，**漏了第三个外壳**：登录面板。

实测（390px）点开 Cline 登录后：`present: true`，但 **`top: 3037`、`inView: false`** —— 面板在页面最底部 3000px 处，用户点了"登录"屏幕上什么都没发生。得手动滚到底才能看到设备码。

这就是"没改好"的实质：`login-drawer` 是个内联 `panel`，不是浮层。

**修法**：改用同一个 `Drawer`。修后实测 `top: 0, bottom: 844`（正好一屏）、`onScreen: true`、`bodyOverflow: hidden`、`position: fixed`、`aria-modal: true`。

**三套外壳变一套**：选择抽屉、表单抽屉、登录面板现在都是 `Drawer`。

**为什么之前的测试没抓到**

所有相关测试只问"它在不在 DOM 里"。登录面板一直"在"，只是不在屏幕上。新增 `loginPanel.test.tsx` 4 项改问操作员会问的问题：

- `aria-modal="true"` 且父元素是 `drawer-backdrop`（浮层而非内联）
- 打开时 `body` 滚动锁定，卸载时释放
- Escape 可关闭（与其他面板一致）
- 设备码可见（流程唯一必需的信息）

**顺带一处**：`.drawer` 加 `overscroll-behavior: contain`，滚动到抽屉底部不会带动背景页面。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **215 项 / 31 文件**。

**我在这一轮里判断错过的**：第一遍看概览截图时以为"最后一次"和"正在运行"行重叠，放大到 2x 后确认**没有重叠**，是 JPEG 压缩造成的错觉。测量坐标也证实两行间有 20px 间隙。记在这里，免得后面有人按那条"缺陷"去改动好的布局。

---

## 2026-11-20

### 抽屉统一 + 手机端逐入口截图，找出 1 处真实重叠

操作员两条意见，都成立。

**一、添加上游的自定义为什么弹窗、别的却是侧栏 —— 统一性没做好**

核实：选平台用的是 `AddSourceDrawer`（右侧栏），但选完平台打开的表单用的是 `<Modal>`（居中 dialog）。**同一条流程走了两种外壳**。

修法：新增 `Drawer` 组件作为唯一外壳，两侧都改用它。原生 `<dialog>` 的便利（Escape、焦点陷阱）在侧栏里没了，所以在组件里**显式实现**：Escape 关闭（忙碌时禁用）、焦点移入并在关闭时恢复、Tab 循环、背景禁止滚动。

代价：原来的测试断言 `<dialog>` 的 `cancel` 事件，改写为断言 Escape —— 这是行为等价物，不是放宽。

**二、手机端重叠**

用 390×844 实测，写了自动重叠探测（元素越界 + 文本矩形相交），逐页、逐抽屉、逐展开态扫描。

**找到的真实缺陷**：选择抽屉里的**分类横条被平台列表压住**，只露出半截（"官方 Key 90"被第一张卡片遮住）。

根因：`.drawer-body` 在窄屏是单列 `grid` + `align-items: start`，横向滚动条没有自己的行高，被列表覆盖。改为 `flex` 列 + 分类条 `flex: none`、列表 `flex: 1`。实测修复后分类条底部 189、列表顶部 199，间隔 10px。

**验证矩阵（全部 390px，零溢出零重叠）**

| 入口/状态 | 溢出 | 文字重叠 |
|---|---|---|
| 概览（顶部/中部/底部） | 0 | 0 |
| 上游源 | 0 | 0 |
| 选择抽屉 | 0 | 0 |
| 表单抽屉 | 0 | 0 |
| 模型与分组（折叠） | 0 | 0 |
| 模型与分组（展开源 + 适配器事实） | 0 | 0 |
| 订阅账号展开 | 0 | 0 |
| 访问密钥 | 0 | 0 |
| 请求记录 | 0 | 0 |

**一个测量教训**：第一次探测把页面和半透明抽屉一起扫描，报出 11 处"重叠"——那全是抽屉遮住的背景文字。改成只扫描抽屉内部后归零。**测量范围错了会造出假缺陷**，这次我差点据此去改没有问题的布局。

**顺带解决了一个长期 flake**

`verify` 偶发一条前端测试超时、单独跑必过。原因是文件级并行共享 jsdom 全局与每文件安装的假 fetch。改为 `fileParallelism: false`：**消除整个失败类别**，而不是把超时调大到它不再出现。代价是前端测试从约 5 秒变 30 秒。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **211 项 / 30 文件**，串行连跑两次均全过。真机手机端全部入口截图存于 `.local/mobile/`。

---

## 2026-11-20

### 逐页点击截图自查：修掉 3 处 UI 缺陷，其中 1 处我改错两次

按操作员要求，把五个页面逐一点击、截图、逐张分析（不是断言元素存在）。

**无缺陷的三页**：上游源（三列对齐、折叠正常，高度 1776 ↔ 1004）、访问密钥（布局合理）、请求记录（表格字段完整）。

**缺陷 1：流水线图在数据少时像坏了 —— 我改错了两次**

4 条调用时，柱子挤在左边 100px 内，右侧 1000px 全空。三次尝试：

| 版本 | 结果 | 问题 |
|---|---|---|
| `flex: 0 0 20px` | 100px 宽 | 整块面板看着是空的 |
| `flex: 1` + `max-width: 64px` | 256px 宽 | 右侧仍有三分之二空 |
| `flex: 1` 无上限 | 4 × 273px | **矫枉过正**：巨大色块，不再像耗时柱状图 |

最终方案按数据量分档：**< 24 条用 10px 窄条，≥ 24 条铺满**。理由是诚实——4 个数据点本来就不该填满画布，把它撑满才是看起来坏掉的原因。修“太空”的正确方式是更多调用，不是更宽的柱子。

真机：4 条 → 10px、`data-count=few`；7 天 40 条 → 25px、`data-count=many`，铺满。

**缺陷 2：「0 个在跑」徽标飘到卡片最右侧**

与标题相隔约 900px，读起来像两个无关元素。改为紧跟标题（`h2` 内联）。

**缺陷 3：分组卡片留白过大**

`auto` / `free` 各占约 100px 高，内容只有一行标题 + 一行下拉。两个组合计 303px，信息密度极低。padding 12→10、gap 9→7 → **289px**。

**一处我自己的截图错误**：03/04 两张图的文件名写反了（`collapsed` 实为展开、`expanded` 实为收起）。数据本身正确（1776 → 1004），但文件名会误导后来的人。

**验证**：`verify` 全绿，前端 211 项。

**未解决**：`verify` 在重负载下偶发一条前端测试超时，仍未定位到具体测试名。

---

## 2026-11-20

### 概览自动刷新、公益站角标

两项遗留都做了，而且都是**真机验证**的，不只断言元素存在。

**一、概览页自动刷新（30 秒，仅前台）**

语义定清后才实现，因为自动刷新与既有的"请求记录不自动刷新"约定冲突，必须说明为什么这一处例外：

- 概览显示的是**在飞请求数**，一个一分钟前的数字不是"稍旧"而是**误导**——所以这里必须自动刷新，其他页面仍然手动。
- **只在前台**：复用 `usePageVisible`，隐藏时 `enabled: false`，定时器根本不启动。控制台在后台标签放一夜不会一直查本地服务。
- **数据时间显示在头部**，与窗口切换器并排：两个控件都关于"数据的时间"。没有时间戳的数字无法与过期数字区分。

真机实测：时间戳 `16:54:05 → 16:54:35`（正好 30 秒），网络请求 `+1`。

**二、公益站角标**

`SourceCard` 在平台分组为 `charity` 时显示橙色「公益站」角标。位置选在**源卡片**而不是添加抽屉的分类说明：分类说明读一次，几个月后源出问题时才想起来看的是卡片。

关键约束：`provider_id` 为空的来源（手填端点）**不猜分组**。按地址猜公益站，在真正要紧的场景（一个看起来正常的域名其实是公益中转）恰好会猜错。

真机实测：新建一个 `provider_id = free-berf` 的源，卡片徽标行为「**公益站** 自定义上游 未测试」；演练源已删除。

**测试上的一处自我纠正**

我第一版写了 `expect(INTERVAL).toBe(30_000)` 当作"验证了轮询"——那是假测试，只测了常量等于自己。改成用 `renderHook` 挂真实组件、以 40ms 间隔断言**至少触发 3 次**（一次性定时器只会有 2 次），并单独测 `enabled: false` 时**一次都不发**。

过程中还试错了两次：`QueryObserver` 不挂载消费者时 TanStack 根本不会 arm 定时器；`waitFor` 自己也跑在定时器上，所以假定时器会死锁。

**验证**：`verify` 全绿，前端 **211 项**（新增 `refreshAndCharity` 4 项 + `refreshInterval` 3 项）。

**已知遗留**：`verify` 在重负载下偶发一条前端测试超时，单独跑 211 项全过、重跑 `verify` 也过。失败那次的日志没截到测试名，**尚未定位**——已把 `findBy*` 超时提到 3000ms，但这个缺口不能当作已解决。

---

## 2026-11-20

### 阶段 D：「模型与分组」页完成，导航收为 5 项

上一轮留下的前端部分做完了。

**导航：6 → 5 项**

`概览 / 上游源 / 模型与分组 / 访问密钥 / 请求记录`。「协议实现」页移除。

移除的依据是操作员那句"这页就没啥用了"，而实测也支持：39 个适配器卡片全是 `category = "chat"`，页面上是一张 39 格的目录，回答的是"有哪些适配器"——运维网关时没人问这个。真正会问的是"这个来源用的哪个适配器、它的路径是什么"，所以这些事实移到了来源自己的展开区。

**「凭据与授权」→「模型与分组」**

旧页只有刷新与删除账号，空态时自己写着"此页只治理已有凭据"——一个页面把"我没有用途"写在脸上。现在页面按顺序是三块：

1. **路由分组**：`auto`、`free` 两个默认组，成员按顺序列出，序号就是路由顺序；空组显式写"调用会返回 GROUP_EMPTY"；加成员先选来源再选模型（同名模型可能存在于多个来源，只给模型名是歧义的）。
2. **接入源的模型**：按来源折叠，展开后看到该来源的模型、每个模型属于哪个组第几位，以及适配器的事实（id、对话/模型路径、凭据放置方式、能力）。这就是原「协议实现」页的信息，按来源重新组织。
3. **订阅账号**：刷新/删除/号池关联，默认折叠——维护动作，不是这个页面的主题。

**真机点击验证**（不只看元素存在）

- 导航实测 5 项
- 展开 WorkBuddy → 适配器信息完整（`client-relay-v2`、`v2/chat/completions`、`v2/user_info`、`bearer`、能力：对话·流式·工具调用）、3 个模型行
- 通过下拉选来源+模型 → 点「加入」→ `auto` 组出现 1 个成员，模型行显示"auto 组第 1 位"
- 分组添加行实测宽 720px（原先撑满 1100px，两个下拉像空框）

**顺带修的排版**：`.group-add` 加 `max-width: 720px` 与 `select` 单列最大 300px。之前两个下拉横向拉满，在两个组各占一行时显得松散空洞。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **204 项**（新增 `modelsAndGroups.test.tsx` 7 项）、后端 428 项。演练加入的分组成员已清空，`auto`/`free` 恢复为空组。

**剩余**：概览页仍不自动轮询；`charity` 与 `official` 的可用性差异只在分组提示里，未标到源卡片上。

---

## 2026-11-20

### 三处 UI 缺陷、新建源自动获取模型、路由分组（后端完成）

本轮改动量最大的一次，计划见 `PLAN-2026-11-20-GROUPS.md`。**已完成阶段 A–C（三处 UI 缺陷 + 自动获取模型 + 路由分组后端）；阶段 D（「模型与分组」页前端）尚未开始。**

**一、三处 UI 缺陷（已修）**

| 缺陷 | 根因 | 修法 |
|---|---|---|
| 三列尺寸不一致 | 「已配置的上游」是裸 `section.stack`，另两个是 `section.panel` | 改为 `panel`，标题移入；三个宽度实测均 **1161px** |
| 「已配置上游」没有符号 | 其 `h2` 里只有文字，另两个有图标 | 加 `Network` 图标 |
| 抽屉里两个「自定义」，一个点了没反应 | `GROUP_LABELS` 自动渲染一次（成员恒为空），我手写的入口又渲染一次 | `byGroup` 过滤掉 `custom`，只保留手写入口。实测仅剩 **1 个** |

**二、新建源自动获取模型（新增接口）**

原 `sync`/`probe` 都要求源已存在（`Path(id)`），所以"新建时拉模型"做不到。新增 `POST /api/v1/sources/probe-models`：

- **不落库**：按请求构造内存中的 `Source`，走 `validate_source` + `runnable_plugin`，与保存路径同一套校验 —— 探测通过但保存被拒的情况不会出现。
- 复用现有 SSRF 守卫；实测私有地址返回 `source_address_blocked`。
- 失败**不返回错误码**：`200 + status=failed`，因为表单要保留原列表而不是弹红条。

前端：选完平台自动尝试一次（`useRef` 守卫防循环），并提供「从端点获取模型」按钮；三种状态分别显示"已获取 N 个"/"未能自动获取（code）"。

实测：`anon-zen` **拉到 91 个模型**；`pollinations` 报 `upstream_invalid_response`（真实）；`api-deepseek` 无密钥报 401（正确）。

**三、路由分组（后端完成）**

与别名是**两种不同东西**：别名钉住一个目标、只在目标不可用时前进；分组是"这批候选里挑一个能用的"，这才是 `auto`/`free` 的含义。

- 迁移 `015_route_groups.sql`：`route_groups` + `route_group_members(position)`，植入 `auto`、`free` 两个**空组**。
- 解析顺序：显式 `model@source` → 别名 → **分组** → 直接匹配。真实模型名因此天然优先于同名组。
- 空组返回 `GROUP_EMPTY`（不是 404 也不是 502）：操作员建了这个组，就得让他知道里面没人。
- 全部成员不可用返回 `GROUP_UNAVAILABLE` 并记一行日志（含成员数），区别于"空组"。
- 组名不能与别名或真实模型同名（`GROUP_NAME_CONFLICT`）：否则会静默截走本该去那个模型的流量。
- 组内**不因限流切换**，与别名链的既定语义一致。

实测：建 `auto` 组 → 调用 `model: "auto"` → **真实返回**（status stop、61 tokens、model 显示 hy3）；组名与 `glm-5.3` 冲突被拒。演练数据已清理，两个组恢复为空。

**顺带修掉的两处门禁缺陷**

1. `contracts.mjs` 只把 `:id` 归一化成 `{id}`，新增的 `:name` 被当成字面量比较 → 门禁对正确挂载报错。改为归一化任意 `:param`。
2. 三个迁移测试把版本号 **14 硬编码**，加一版迁移就让三条断言失败 —— 它们测的是自己那份重复的数字。新增 `SCHEMA_VERSION`，三处改为从迁移表长度派生。

**验证**：`verify` 全绿（**40 路径 / 49 操作**），前端 196 项，后端含新增 `tests/route_groups.rs` 9 项。

**剩余**：阶段 D —— 「模型与分组」页（删「协议实现」导航项、按源展开显示模型与协议信息、组内成员编辑）。当前导航仍是 6 项。

---

## 2026-11-20

### 按真实点击走了一遍，找出 3 个上一轮验收没发现的缺陷

上一轮我"验收"的是元素存在与高度数字，没有像用户那样真的点一条完整路径。这次逐步点击后确认：**数字全对，但流程有三处是坏的**。

| # | 缺陷 | 怎么发现的 |
|---|---|---|
| 1 | **从目录选的平台不带模型**：`useState(source?.models ?? '')` 只读已存在的源，完全没读 `preset.models`。选 OVH 后模型框是空的、还显示占位符 `gpt-4o-mini`，而目录里明明记了它 9 个模型 | 点「选 OVH → 看表单」 |
| 2 | **验证列表跟着错**：模型为空 → `ModelSelection` 显示"暂无模型，请手动添加模型 ID 或同步"，可模型就在上面一行 | 同上 |
| 3 | **免 Key 形态把地址框也藏了**：用 `shape !== 'keyless'` 整块跳过 `PluginFields`，而地址输入框就在那个组件里 → 表单无法提交 | 真机保存失败 + 新写的测试报 `source-url` 不存在 |

第 1、2 条是同一个根因；第 3 条是我上一轮引入的新缺陷——为了"隐藏不需要的字段"把需要的字段一起隐藏了。

**修法**

1. `models` 初始化改为 `source?.models ?? preset?.models ?? ''`。
2. 随之自愈：模型有值时验证列表正常列出候选。
3. `PluginFields` 加 `hideCredential` 参数，**只跳过敏钥字段，保留地址与私有网络开关**。

**一个被测试挡住的错误改法**

我一度让新建源默认选中全部预填模型"以免看起来没生效"。既有测试 `defaults automatic verification off` 立刻失败，它锁的是**默认关闭自动验证**——这是对的：默认全选意味着每加一个源就对每个模型发一次真实上游请求，产生真实费用。改回不预选，并在代码注释里写明原因。

**验证**：`verify` 全绿；前端 **196 项**（新增 `presetModels` 3 项，锁住"目录模型必须带入表单"与"手填仍从空开始"）；真机逐步点击确认：9 个模型、地址已填、无密钥框、无"暂无模型"、验证候选 12 项、**实际保存成功且「已接入」0→1、「上游数量」4→5**（演练源已删除）。

**剩余**：`toHaveBeenCalled` 那类断言我曾写了一条与既有测试重复的用例，卡在 jsdom 的隐式提交行为上，已删除——重复覆盖不如把力气花在真机上。

---

## 2026-11-20

### 源页改为「已接入 + 添加抽屉」、拆出公益 Key、接入方式按平台分流

操作员三条意见：折叠不整齐、官方 Key 应拆出公益 Key、「添加上游」和完整目录重复且只有一个模板。计划见 `PLAN-2026-11-20-SOURCE-FORM.md`，执行结果如下。

**一、分组：拆出 `charity`**

先查了真实数据，结论与操作员的推测有一处不同，已在计划里写明：**公益站没有混进 official，而是混在 free 里**。official 90 个全是厂商直发 API（用「公益/免费/福利/试用」搜名字与备注，命中 0）；free 21 个里 17 个是 `free-*（公益）`，4 个是免凭据车道。

因此拆的是 free，不是 official：

| 组 | 前 | 后 |
|---|---|---|
| official | 90 | 90（一个不动） |
| charity | — | **17** |
| free | 21 | **4** |
| sub / client | 14 / 32 | 14 / 32 |

`official` 那 90 个用逐文件 sha256 基线比对，**改动 0 个**。这轮没有把 official 里「有免费额度」的厂商划走：那需要逐家核实额度政策，没有一手证据就判定会把要付费的 Key 标成公益。

**二、源页：只显示已接入**

页面高度 **5625 → 1100px**（正好一屏）。平台目录移进「添加上游」抽屉：左栏分类（6 项，含「自定义」路径）→ 右栏该分类平台（每类上限 12 + 展开）→ 选定后按平台决定表单形态。

**三、接入方式不再套一个模板**

`SourceForm` 现在按 `login` 决定形态，四种：

| 形态 | 显示什么 |
|---|---|
| `keyless` | 名称 / 地址 / 模型，**无密钥字段**，并说明「这个车道不需要凭据」 |
| `credential` | 上面 + 插件声明的那一个凭据字段 |
| `driven` | 上面 + 「需登录取得，不能手填」的提示；选平台时直接打开登录抽屉 |
| `full` | 全部字段（编辑已有源，或自定义端点） |

「插件」和「所属平台」两个下拉从窄形态里移除：选平台那一步已经决定了它们，再问一次就是操作员说的重复入口。收窄的表单把它们显示为只读摘要。

**四、折叠与栅格**

- 新增 `Collapse` 组件：`grid-template-rows: 0fr → 1fr` 过渡（这是唯一能过渡到「内容自适应高度」的纯 CSS 办法），尊重 `prefers-reduced-motion`。**收起后动画结束才卸载内容**——第一版让内容常驻，197 个来源全部挂载，等于把折叠变成视觉骗局。
- 「授权新账号」和「模型路由」改为**默认折叠**。它们才是页面被撑满的主因：展开时占了三分之二屏，把源列表挤到看不见。
- `.provider-grid` 从 `auto-fit` 改为固定 2 列 / 1 列：`auto-fit` 会在任意容器宽度突变列数，正是操作员说的「不整齐」。

**顺带修掉的真实缺陷**

1. **`apk-doubao` 被生成器写成 `login = "qr"` 但没有 `login_params`**，加载器直接拒收（`provider_invalid_descriptor`）。根因是当初修 `qr_scan → manual` 只改了自动映射表，漏了手写表那一行。豆包是「扫码后自己贴 Cookie」，正确值是 `manual`。
2. **`group_counts()` 里手写了一个 5 元素数组**，加 `charity` 后静默漏掉一整组。改为从 `ProviderGroup::ALL` 派生，测试也从 `ALL` 断言。
3. **测试环境缺 `showModal` polyfill**：`tests/setup.ts` 只补了 `matchMedia`，每个测试文件各自补 dialog，忘记补的那一个会在 `Modal.tsx` 里崩，报错指向组件而不是缺失的 stub。已统一进 setup。
4. **前端 flaky test 定位**：`findBy*` 默认等 1000ms，而测试运行时 Rust 在编译，重负载下偶尔超时。已在 setup 里提到 3000ms、`testTimeout` 10000ms。这是「只在 verify 里红、单独跑就绿」那类最难被认真对待的失败。

**验证**：`verify` 全绿（37 路径 / 45 操作），前端 **193 项**（26 文件，新增 collapse 4 项）、后端 419 项。真机：源页 1100px、抽屉 6 分类、公益 Key 17、抽屉 12 项 + 展开。

**剩余**：概览页仍不自动轮询；`charity` 与 `official` 的可用性差异只写在分组提示里，尚未在源卡片上标注。

---

## 2026-11-19

### 补齐三态矩阵：又找出 3 处问题，其中 1 处是我自己的实现缺陷

按上一轮遗留项，把协议实现、访问密钥、请求记录三页补上深/浅/窄三态。协议与密钥两页在三态下都正常（零横向溢出、主题确实切换、浅色可读）。请求记录页和两个新发现的问题需要修。

| # | 发现 | 性质 | 处理 |
|---|---|---|---|
| 1 | 窄屏请求记录页 **21677px**：200 条记录每行变一张卡片 | **真实缺陷** | 桌面 60 / 窄屏 20 条 + 展开按钮，降到 7973px |
| 2 | 改完才发现分页上限**不随窗口变化生效**：`isNarrow()` 在渲染时读一次，旋转手机后仍用桌面端上限 | **我自己的实现缺陷** | 新增 `useMediaQuery` / `useNarrowLayout` hook，监听 `change` 事件 |
| 3 | 协议实现页窄屏 6790px | **不是缺陷** | 12 张卡片在手机单列本就需要这个高度，且已有展开上限 |

**第 2 条值得记下来**：我第一版用 `matchMedia().matches` 在渲染函数里直接读，测试全过、截图也对，因为截图是重新加载页面后的状态。真机模拟“不刷新直接改窗口”时才暴露——行数仍是 57。这类缺陷截图和单测都抓不到，只有把“尺寸在会话中途变化”当成一个场景去验才会露出来。

**新增测试**：`useMediaQuery.test.tsx` 5 项（初始值、尺寸变化后跟随、卸载时移除监听、环境不支持时不崩、断点常量一致）、`activityPaging.test.tsx` 3 项（首页有界、条数少时无按钮、改筛选后重新收起）。

**验证**：`verify` 全绿，前端 **188 项**（25 个文件），后端 418 项。真机：桌面 57 行 → 不刷新直接切到 390px → 变成 20 行、高度 21677 → 7973，“再显示 37 个”出现在页脚。

**剩余**：概览页仍不自动轮询（与既有的“请求记录不自动刷新”约定一致，要改需先定语义）。

---

## 2026-11-19

### 逐块截图自查：修掉 6 处与需求不符的地方

操作员要求“每一块都截图，自己检查一遍，看看有没有和需求出入的地方”。逐页截图后确认 6 处问题，其中 4 处是真实缺陷、2 处是测量方法错误（不修产品，改测量）。

| # | 发现 | 性质 | 处理 |
|---|---|---|---|
| 1 | 成功/失败柱在浅色主题下的亮度对比只有 **1.02**（深色 1.23），等于靠颜色分不出结果；色盲用户两套主题都分不出 | **真实缺陷** | 失败柱加斜纹+方角，取消柱加圆顶。形状承担语义，颜色只是辅助 |
| 2 | 占用面板一次渲染 10 个模型，左栏 1590px vs 右栏 830px，旁边空出一屏 | **真实缺陷** | 按活跃度取前 6，其余一个按钮展开 |
| 3 | 窄屏下“0 个在跑”徽标被压成 22px 竖排（每行一个字） | **真实缺陷** | 头部改为可换行，徽标不参与压缩 |
| 4 | 窄屏上游源页 11271px：30 张全宽卡片 | **真实缺陷** | 窄屏上限 8 张，降到 7197px |
| 5 | 协议实现页 39 张卡片挤在一个分类里，9614px | **真实缺陷** | 每分类 12 张 + 展开按钮，降到 3208px |
| 6 | 我报的“窄屏横向溢出”和“浅色主题没生效” | **测量错误** | 是 CDP emulation 被 `captureBeyondViewport` 重置所致，`localStorage` 键名也用了错的（`gateway.theme` 而非 `gateway.console.theme`）。产品无此问题 |

**第 5 条查证过不是分类逻辑坏**：38 个 manifest 全部声明 `category = "chat"`，API 返回 39 个也全是 `chat`。分类器没错，是数据事实——今天的协议实现确实只有对话一类。缺点是这一类里塞了全部，所以加的是数量上限而不是假分类。

**第 6 条值得单独记**：两次“发现”最后都是我的测量工具错了。`captureBeyondViewport` 会临时把视口改成内容全宽，媒体查询随即切回桌面断点，于是量出来 `innerWidth=951`、`app-shell=1407`，看着像溢出。改用分段截图 + 每次操作前重设 emulation 后才拿到真值。**差点据此去“修”一个不存在的响应式缺陷。**

**验证**：`verify` 全绿，前端 180 项（新增占用上限 1 项）、后端 418 项。

**截图清单**（`.local/review/`）：概览深/浅/窄、上游源桌面/窄、协议实现、凭据与授权、访问密钥、请求记录。

**剩余**：概览页不自动轮询；深/浅/窄三态只覆盖了概览与上游源，协议/密钥/记录页只验了深色桌面。

---

## 2026-11-19

### 概览页改成流水线 + 占用，上游源页改成「分类 → 平台」两级

操作员两条要求：概览页不要铺请求明细、改成图文流水线与模型占用；上游源页要已接入可折叠、添加改成先选分类再选平台。计划见 `PLAN-2026-11-19-OVERVIEW-SOURCES.md`。

**两处裁决按“数据必须真实”执行**（操作员原话：按更符合项目要求的来，不考虑改动大小）：

| 问题 | 裁决 | 理由 |
|---|---|---|
| 「占用」要不要显示容量分母 | **不显示**，改用实测峰值 | 网关没有每模型并发上限（`REQUIREMENTS.md` §3 已撤销默认限流），任何 `2/10` 都是编的 |
| 历史分布用前端截断的 200 条还是服务端聚合 | **服务端按时间窗 SQL 聚合** | 库保留 2000 条但接口只返回 200 条，前端算会丢掉 90%，且窗口随流量伸缩、无法解释 |

**后端（新增，非改动）**

- `gateway-control/src/metrics.rs`：按模型在飞计数 + 峰值，用 RAII guard（`InFlightGuard`）挂在 `Journal` 上，和记录结算同一个点。流式请求可能从多个终点结束，手写加减必然泄漏。
- `gateway-control/src/insights.rs` + `GET /api/v1/insights?window=&calls=&until=`：按模型聚合调用数/成功失败/平均最慢耗时，附实时在飞与峰值。
- `gateway-storage`：`request_insights`、`request_coverage`、`request_window`、`real_successes`。
- `coverage.complete` 的语义改过两版才对：**只有当保留上限真的裁过数据、且窗口起点早于最老保留记录时**才算不完整。第一版会把一台空闲网关的空窗口报成“数据被截断”，那是误报。

**前端**

- `overview/InsightsPanels.tsx`：`PipelinePanel`（每根柱=一次调用，高度=耗时，颜色=结果）+ `OccupancyPanel`（每模型：正在运行/峰值/平均/最慢/成功率）。
- `Overview.tsx`：移除 `ActivityTable`（与请求记录页同一个组件，是重复的根源），改为 4 KPI → 流水线 → 占用 + 快速接入 → 网关状态 + 上游摘要。
- `Sources.tsx`：已接入区可折叠（>3 个默认收起，状态存 `localStorage`）；平台目录改成左栏分类、右栏该分类的平台；单分类超过 30 个给「再显示 N 个」。
- `SourceForm.tsx`：新增「所属平台」可选字段。原来 `provider_id` 只在从目录新建时发送，手填来源一律记成 `null`，导致「已接入」KPI 恒为 0。

**验证**

- 后端 `tests/insights.rs` 9 项、前端 179 项（新增 3 项折叠 + 6 项概览重写）、`verify` 全绿（37 路径 / 45 操作）。
- 真机：3 个并发调用 → 峰值 3、结束后归零且峰值保留；7 天窗口 40 根柱、54 条记录、成功失败数与时序 curl 完全吻合；给 OVHcloud 关联平台后「已接入」0 → 1。
- 页面高度：上游源 **7408 → 5625px**。第一次改完反而涨到 11124px，因为默认选中的 `official` 分类有 90 个平台全部渲染——这正是“平铺”问题换了个位置，加重试后降到 5625。

**过程中修掉的真实缺陷（都不是测试问题）**

1. 切换统计窗口时面板整体闪成“加载中”，已有结果被清空 → `placeholderData` 保留上一窗口。
2. 概览页的“是否发生过真实调用”原改为看 `models.succeeded > 0`，但聚合里没有 source_id，演示源的调用会被当成真实调用 → 后端新增 `real_successes`，SQL 里排除演示源。
3. Prometheus 标签转义只处理了 `
`，而解析器会把 `
` 还原成真换行，注入仍可行 → 控制字符一律替换而非转义。
4. `try_update`/`fetch_max` 高于项目 MSRV → 改为在锁内 load/store。
5. 折叠提示在 flex 行里被挤成每行一个字的窄条。

**操作失误记录**：真机验证时误把 WorkBuddy 关联到 `anon-ovh` 平台，已还原为 `provider_id: null`。

**剩余**：概览页不自动轮询（与“请求记录不自动刷新”的既有约定一致，要改需单独定语义）；未做深色/浅色/窄屏三态全矩阵截图，只验了深色桌面。

---

## 2026-11-19

### 规划文档：概览页流水线 + 上游源两级选择

操作员提出两项新要求，并要求“后续所有规划都按这个方式”：先梳理他的原话、再给总结、最后出详细计划。

**产出** `PLAN-2026-11-19-OVERVIEW-SOURCES.md`，做法上刻意先把原话逐句拆成可验收条目（R1–R10），再对照代码实测现状，避免把“我以为他要的”写进计划。

**梳理时实测出三件必须写进计划的事**：

| 实测 | 影响 |
|---|---|
| 概览页底部渲染的是**与请求记录页同一个** `ActivityTable` | 操作员说“不要显示请求具体信息”指的是这一块，不是整个页面重写 |
| **运行中的请求不落库**（`Journal::finish` 才写）、号池无并发计数、进程计数器无按模型分组 | “每个模型的占用”里“现在忙不忙”这档**后端拿不到**，必须新增计数器；历史耗时那档现有数据够用 |
| 已接入 4 个来源的 `provider_id` **全是 null**，导致 KPI「已接入」恒为 0 | 截图里“157 平台 / 0 已接入 / 4 上游数量”自相矛盾，根因是表单只在从目录新建时发 `provider_id` |

第三条不在新需求范围内，但两级选择器要显示“此平台已有 N 个来源”，不修就是假数据，所以并入阶段 B4。

**裁决**：操作员未回答“占用指哪一档”，按两者都做（实时并发 + 历史分布）——两个数字语义不同但共同回答“这个模型忙不忙”。折叠门槛设 3 个源。两处都写明了理由和可改口的位置，不是替他做决定。

**剩余**：计划未执行。`REMEDIATION-2026-11-18.md` 加了「本轮追加」说明两份文档的范围划分。

---
## 2026-11-19

### 阶段 5.3：降级链终于能在面板里编辑（后端早就能）

`PUT /api/v1/routes` 一直支持 `{"alias","targets":[…]}` 的有序链，`resolve_route_target` 也按它依次降级。缺的是两头：**契约里没有 `targets`**（`openapi.json` 仍写着 `additionalProperties: false` 的单目标形状），**面板只发单目标**，所以链这个能力存在、接口通、面板够不到——和 5.2 号池是同一类缺口。

**改法（四处）**

1. `openapi.json`：`PUT /routes` 加入 `targets`（1–8 项，每项 `source_id`+`model`），并把 `ModelRoute` 改成带 `targets` 的读侧形状。
2. `GET /routes` 原来只返回主目标，链的其余项在另一张表里读不到。新增 `RouteView`，`targets[0]` 恒等于 `source_id`/`model`，老读者不受影响。批量取链用一次 `model_route_extra_targets()` 查询，不是每别名一次。
3. `RoutePanel` 改成可编辑链：每行列出全部目标（主目标带标记），展开后能上移/下移/删除/添加，保存时发**整条链**。
4. 「添加备选目标」在重复项上直接禁用——后端本来就会 400，让按钮先说比点完再报错好。

**验证**：前端 **172 项**通过（新增 5 项覆盖显示全链、重排后发全链、拒绝重复、删到只剩主目标、取消不落盘）；后端新增 `tests/route_chain.rs` **5 项**（顺序往返、单目标返回单元素链、整链替换而非追加、禁用源拒绝、链内重复拒绝）；`verify` 全绿。真机复核：面板加一个备选 → 保存 → 链显示两行 → `GET` 回读 `targets` 两项，随后把演练用的别名还原成单目标。

**剩余**：降级只在目标「不可用」时前进（停用或不再提供该模型），**运行时限流/报错不切换** —— 这是有意的，池与重试路径已各自处理，混在一起会让链在瞬时故障时静默改道。若操作员要的是「限流也切」，那是另一个特性，得先定语义。

---
## 2026-11-19

### 反向代理下的同源判定：从「Host 必须相等」改成按代理能力分档

隧道访问时控制台自己登录被 **403 `INVALID_ORIGIN`** 挡住。诊断打印出来：

```
origin_rejected host="127.0.0.1:18815" forwarded=None
                 origin="https://apm67uku-18815.devbridge-s2.hwtunnel.com/"
```

**根因**：原来的判定是「Origin 的 host == Host 头」。隧道把 `Host` 改写成后端地址 `127.0.0.1:18815`，浏览器仍发公网名，这两个值在任何 TLS 终结代理后面都不可能相等 —— 不是配置问题，是规则本身错了。

**改法分两档**，因为请求里不一定知道浏览器用的名字：

| 情形 | 判定 |
|---|---|
| 可信代理给出了真实主机名（`Forwarded` / `X-Forwarded-Host`） | 严格比对 `Origin host == 该主机名`（真同源） |
| 代理改写了 `Host` 但没给主机名（DevBridge 就是这种） | 退回 `Origin host` 在白名单内 |

区别有实质意义：第一档能防住「两个都入名单的主机互相驱动」——用成员测试代替相等测试时会漏掉这类；第二档在代理不提供主机名时是唯一可行的判据，而 DNS rebinding 仍被上面的 `Host` 白名单检查拦住。

**新增 `--trust-proxy` / `GATEWAY_TRUST_PROXY`**，默认**关**。转发头默认不可信：没有代理覆盖时它就是调用方随手写的，无条件相信等于让任何调用者自称任意主机。`scripts/preview.ps1` 对应加了 `-TrustProxy`。

**验证**：`verify` 全绿（4 项 origin 测试，含「可信代理可还原公网主机名」「不可信时该头不能扩大白名单」）。真机复核：

| 请求 | 结果 |
|---|---|
| 隧道 `/app/` | 200 |
| 隧道 + 控制台自己的 Origin | 200 |
| 隧道 + `Origin: https://evil.example` | 403 |
| 本地直连 + 自己的 Origin | 200 |

**剩余**：`X-Forwarded-Host` 不能让公网名绕过白名单（`console.example` 未入名单时仍 403），这是有意的 —— 该头只用来还原「哪个名字被请求」，不扩大允许集合。所以 **DevBridge 隧道重建后仍必须把新域名加进 `--allow-host`**：它不发送任何转发头，网关无从得知公网名。通配 `*.hwtunnel.com` 不可取，那等于承认任意 DevBridge 用户的子域同源。

---

## 2026-11-18

### 阶段 5.2：号池终于能在面板里配（后端本来就能）

核实发现 **HTTP 接口早就支持账号池** —— `link_source` 接受 `{"account_ids": ["a","b"]}` 数组形式，还会校验重复与上限。缺的只有前端：界面一直只发 `{"account_id": "x"}`，于是「一源多账号」这个能力存在、接口通、面板够不到。

**改法**：把「一个账号选一个源」的下拉框换成**按源勾选**。

原来的控件方向是反的：它问「这个账号绑到哪个源」，而池的语义是「这个源用哪些账号、按什么顺序」。一个账号只能出现在一个下拉值里，天然表达不了池。

勾选时**必须带上池里其他成员**：后端是「用发送的列表替换整个池」，只发当前账号会把其他账号全踢掉。这条写在代码注释里了。

**验证**：前端 **167 项**通过，`verify` 全绿。

---

## 2026-11-18

### 复核进度表：四处虚报已更正，并补上真正的回调测试

操作员问「怎么老是遗漏」。逐条核对每个「完成」，确认**四处虚报**：

| 项 | 我写的 | 实际 |
|---|---|---|
| 3.3 | 登录路由 5 条完成 | 只做了 3 条复用；`import` 至今没做 |
| 3.4 | device 六变体完成 | 三种 pending 语义真有，`token_direct` 无来源声明 |
| **3.7** | 回调集成测试完成，7 项抽屉测试 | **那是前端状态机测试**，后端回调路径零覆盖 |
| 5.1 | 号池表结构完成 | 表在，但 5.2 UI 未开始 |

**根因**：把「写了代码」当「做完了」。3.7 最典型——用相近的名字把缺口糊过去。

**本轮补上的**：

1. **`login/callback` 路由**：浏览器被平台重定向回来，带 `code` 或直接带 token。无 admin header（浏览器带不了），靠单次 flow id 授权。用 `claim` 先占后兑换，重放不会建第二个账号。
2. **`catalogue-login-integration.mjs`（5 项）**：用临时 provider 目录，证明**manifest 单独就够**——三个平台分别用 `status200` / `status404` / `status400_pending` 表达"还没好"，全部正确读为等待然后完成。还验证了设备码真的到达了轮询、已消费的流程返回 410、manual 平台拒绝启动设备流。
3. **修了一处文档漂移**：`auth.rs` 早已豁免 `oauth/callback` 的 admin 要求，但 OpenAPI 仍写着要 admin。两者现在一致，且门禁里加了**显式白名单**（浏览器直达的端点必须点名列出，而不是悄悄省略 `security`）。

**测试自身踩的两个坑**（都记在测试注释里）：provider 目录只在启动时读一次，所以 fixture 必须在启动前写完；`127.0.0.1:1` 这样的死端口会让连接挂起，用活的 mock 地址代替——那是 fixture 的问题，不是被测代码的问题。

**仍未做**（写进计划 §13）：`one_click` 一键导入（需读桌面端凭据库，无一手来源不编造路径）、5.2/5.3/5.5 三个 UI、以及 `token_direct` 仍无 provider 声明它。

---

## 2026-11-18

### 侧边栏文案与页面标题对齐（我漏掉的一处）

操作员问「UI 的侧边分类栏，都按照我说的改了吗」。查下来：**页面内容改了，侧边栏没改**。

| 侧边栏（改前） | 页面标题（已改） | 现在统一为 |
|---|---|---|
| 适配插件 | 网关支持的协议实现… | **协议实现 / Protocols** |
| 订阅账号 | 凭据与授权 | **凭据与授权 / Credentials** |

两处说同一件事用两个名字，单看每处都没问题，所以一直没被发现。

**顺带清掉的重复**：页面标题原本用独立的 `accountsPageTitle` 键，文案与 `subscriptions` 完全相同。删掉重复键，页面直接用导航标签——**一个页面只有一个名字**。

**新增守卫**（`web-src/tests/navLabels.test.ts`，5 项）：每条导航在两种语言下都有文案、账号页标题就是导航标签、插件页的名字与描述都指向"协议"而不是"平台"、导航里不再出现 adapter/插件，以及**覆盖表必须为空**——加一条覆盖就等于把这条检查关掉，那才是这个测试最容易被绕过的地方。

**验证**：前端 **166 项**通过；浏览器实测侧边栏显示「概览 / 上游源 / 协议实现 / 凭据与授权 / 访问密钥 / 请求记录」。

---

## 2026-11-18

### 阶段 5.4：参数覆盖终于能从面板配置了（R6 的一半）

**问题**：后端支持按来源 `delete` / `set` / `rename` 一个请求字段很久了，但**没有任何界面**。而它对应的场景非常具体——上游对 `tools` 返回 400 时，这个来源对所有 agent 客户端都不可用。能力存在却够不到。

**做法**：
- 新增 `GET /api/v1/sources/:id/adjustments`（读回现有规则，编辑时能看到）
- 新增 `AdjustmentEditor`：一个字段名 + 一个操作 + 按需出现的值/新名
- 放在「高级选项」折叠区内——它是针对坏上游的修复手段，不是每人每天都用的字段

**三个有意为之的限制**：
1. **规则不合格就不让加**：`set` 无值、`rename` 无目标都会被存储后在每次请求时被拒，表现为"这个来源莫名其妙失败"。
2. **值按 JSON 解析**：`4096` 存成数字而不是字符串，否则上游会收到 `"4096"`。
3. **只有三种操作、每次一个字段**：通用重写语言能悄悄改变请求含义，而一个能悄悄改变调用方意图的改写功能，比没有更糟。

**顺带核实的一件事**：计划里 5.1 写的是「改造 `source_subscription` 表」，实际**迁移 011 早就做完了**——`source_account` 复合主键 + `position` + 冷却字段 + 级联删除一应俱全。我差点又新建一个重复的迁移（015），写到一半发现表名不一致才停手。**从待办移除。**

**验证**：前端 **161 项**通过（新增 5 项：建规则、拒绝无效规则、JSON 值类型、按位置删除、空列表不渲染）。`build.ps1 -Task verify` 全绿，`contracts.mjs` 35 路径 43 操作。

---

## 2026-11-18

### 端到端验证：从目录建源，关联计数回显

`provider_id` 现在从表单一路带到数据库并回到界面：

```
POST /api/v1/sources  {plugin_id: "pollinations", provider_id: "pollinations", …}
  -> 201，响应含 provider_id: "pollinations"
浏览器：157 平台总数 · 1 已接入 · 10 可代为登录 · 5 上游数量
Pollinations 卡片：免凭据 · 已接入 1
```

**只对新源记录来源**，编辑时省略该字段——否则改个名字就可能把来源悄悄重新关联到另一个插件。

测试数据已用 `DELETE` 清理（204），没有留在库里。

---

## 2026-11-18

### 阶段 2.3：Source 记住它来自哪个平台（迁移 014）

新增一列 `provider_id`（可空、无默认、**不按 base_url 回填**）。理由：

- 可空是**正当状态**——手填端点不是"不完整"，而是"不属于已知平台"
- 不回填是因为按地址匹配是启发式，匹配错会把来源归到操作员从未选过的平台

**过程中撞到并修掉了一个真 bug**：加列后 `SOURCE_COLUMNS` 变 14 列，而 `encrypted_secret` / `config_revision` 的下标常量仍是 13 / 14——与新的 `PROVIDER_ID_INDEX` 撞车，**每一次读取来源行都变成 `STORAGE_ERROR`**。整个 `account_pool` 套件 9 个测试同时失败才暴露出来。

这正是记忆里"加列必须用命名下标常量"那条规则的边界：常量本身没问题，**但加列时后续常量必须跟着位移**。已在注释里写明它们是"偏移量"而非独立计数器。

**验证**：schema 版本 13 → 14，四处断言同步更新；`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 6：把参考目录的 157 个平台全部迁入

之前只有 17 个手写代表。现在 **157 个**（17 代表 + 140 批量迁移），**0 跳过**。

**分类口径**（前缀 + 显式覆盖表，因为前缀是文件命名习惯不是契约）：

| 组 | 数量 |
|---|---|
| `official` | 93 |
| `client` | 31 |
| `free` | 21 |
| `sub` | 14 |

**登录方式**：`manual` 149、`none` 4、`device` 3、`qr` 3。

**两个平台被排除**（校验正确拒绝了它们）：`api-officeace` 与 `api-cloudflare` 的 `base_url` 是**占位符**（`@officeace_base_url`、`@cloudflare_ai_url`），参考项目期望操作员自己提供。写进目录会得到一条"地址是个变量名"的条目，所以生成时跳过——**这是校验在起作用，不是缺陷**。

**必填项收缩**：批量迁移的条目只带参考项目确实记录的字段。一个平台若参考项目自己都没写 `login_url`，我们也不编——`manual` 只在有真实登录页时才有意义。

**验证**：`scripts/providers-integration.mjs` 9 项通过，实测 **157 个平台、0 跳过**。目录测试断言每条都绑定存在的 plugin——`api-officeace` 那次失败正是这条断言的功劳。

---

## 2026-11-18

### 阶段 4：三个页面职责分开，并加断言防止再长回去

**4.1 插件页只说协议**

- 标题说明改为「网关支持的协议实现。接哪个平台不在这里，去「上游源」的平台目录。」
- **搜索只查协议字段**（id / 名称 / `adapter_kind`），不再能搜到厂商名。能搜到厂商名，这页就又是第二个来源列表。

**4.2 账号页改名「凭据与授权」**

- 说明改为「已授权的账号现在怎么样：续期、失效、关联了哪些上游。**新账号从「上游源」的平台目录授权产生。**」
- 页面顶部加一句职责边界：**此页只治理已有凭据；要接入新平台，去「上游源」点登录。**

保留现有的「添加账号」表单没有删除——`REQUIREMENTS.md` 的 P4 阶段要求通用 OAuth2 与静态凭据两条入口，删掉会让「订阅来源」这一类无法接入。改为**在页面上写清两种入口的区别**：目录里有的平台走登录，通用 OAuth2 在这里填。这是我在计划里写「移除创建表单」时没想到的一层——**删除会让需求缺口重新出现**。

**4.4 四条守卫断言**（`web-src/tests/pageDuties.test.tsx`）

| 断言 | 防的是什么 |
|---|---|
| 插件页文本不含任何平台名或平台域名 | 来源又混进插件页 |
| 插件页指向平台目录 | 职责说明被删 |
| 上游源页有创建入口 | 唯一创建点丢失 |
| 账号页无「添加上游」按钮、不出现平台地址 | 账号页又变成接入页 |

**验证**：前端 **156 项**通过（新增 4 项职责守卫）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.5 + 3.6：扫码登录与 OAuth 由 manifest 驱动

**3.5 QR 流程**：`begin_from_catalogue` 现在按 `login` 分支，`device` 与 `qr` 共用同一条启动端点，差异在**操作员要做什么**：

| 形态 | 返回 | 前端 |
|---|---|---|
| `qr` | `detail.qr_png`（base64） | 内联 `<img>`，**不显示授权链接** |
| `device` | `detail.user_code` + `authorize_url` | 显示短码 + 打开授权页 |
| `oauth` | 授权页链接 | 只显示链接 |

三者只渲染一个——同时给两种，操作员不知道该做什么。

QR 的轮询判定单独一套：**平台把状态放在 body 而不是状态码里**，所以 `"status": "expired"` 的 200 不是"继续等"，而是结束。`qr_is_pending` 先看声明的状态码语义，再看 body 里的字符串。

**3.6 OAuth 读 `login_params`**：`preset_start` 从硬编码 `claude_code` 改为**先查目录**。新增契约字段 `login_params.authorize_endpoint`（授权页地址，与 `login_url` 的营销页区分），并在校验里强制 OAuth 平台必须同时有授权端点与令牌端点——缺任一个，按钮会打开一个什么也启动不了的页面。

`token_direct_callback` 为真的平台会被拒绝走 code 交换（Trae 是 token 直传，用授权码交换永远不会完成）。

**验证**：前端 **152 项**通过（新增 QR 渲染测试：data URI 内联、不显示授权链接）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.3 + 3.4：登录抽屉与 manifest 驱动的设备流程

**后端**：新增 `device_flow.rs`，把设备授权拆成三件可声明的事——

| 问题 | 由谁回答 |
|---|---|
| grant 从哪来 | `login_params.device_authorization_endpoint` |
| “还没好”长什么样 | `login_params.pending`（`status200` / `status404` / `status400_pending`） |
| 轮询要带什么 | `login_params.poll_headers` |

`start` 现在**先查目录再回落到内置连接器**：任何 manifest 里 `login = "device"` 的平台都能走通用路径，不需要改代码。WorkBuddy 与 Cline 保留各自的编译实现，因为它们的特殊行为（只认 URL 里的 state、第二个交换主机）还没表达成参数。

新增 `device_login_poll`：把非 2xx 状态码**交给调用方判断**，而不是一律当错误。Qoder 用 404 表示"继续等"，MiniMax 用 400 + `authorization_pending`——把这两个折叠成一个错误，会让正在等待的登录看起来像失败。

**前端**：新增 `LoginDrawer`，生命周期显式化 `starting → waiting → authorized | failed`。

**过程中修的三个真问题**：

1. **`translate()` 遇到不存在的键会崩溃** —— `zh[key]` 是 `undefined` 然后调 `.replace`。后果是**渲染一条错误消息时把整个控制台打成白屏**。改为回落到键名本身：页面活着，缺口可见。这是本轮最有价值的意外发现。
2. **登录成功永远不被察觉** —— `onAuthorized` 是父组件内联函数，每次渲染都是新引用，导致轮询 effect 被拆掉重建，正在跑的那次 poll 被取消。用 ref 持有回调，effect 依赖降到 `[phase, start]`。
3. **轮询在抽屉卸载后继续** —— 只清 timer 不够：await 中的 fetch 仍会 resolve 并排下一次。加 generation 计数，卸载与取消都自增，所有回调先比对代次。

**验证**：前端 **151 项**通过（新增 6 项登录抽屉测试：设备码与授权链接、成功后停止轮询、瞬时失败继续等、410 停止、关闭即取消、启动失败如实报告）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.1 + 3.2：上游源页按类分组 + 每个平台带对应登录按钮

**页面结构**（配置的源在上，平台目录在下）：

```
17 平台总数 · 0 已接入 · 8 可代为登录 · 4 上游数量
[搜索]  [状态筛选]

已配置的上游  (4)
  ┌──────────────┬──────────────┐
  │ Local mock   │ WorkBuddy…   │
  └──────────────┴──────────────┘

平台目录          按凭据来源分组。选一个平台即可预填地址与模型。
▸ 官方 Key    3 个     平台签发的 API Key，直接调用。
▸ 订阅反代    3 个     订阅账号授权后由网关反代。
▾ 客户端反代  8 个     上游只服务自家客户端；网关用客户端登录态代理其协议。
   ┌────────────┬────────────┬────────────┐
   │ 豆包 网页版 │ Qoder      │ Cline      │
   │ [扫码登录]  │ [设备授权] │ [设备授权] │
   └────────────┴────────────┴────────────┘
▾ 免费车道    3 个     免凭据或不计费的公开网关。
```

**按钮由 `login` 决定，不由"看起来整齐"决定**：

| `login` | 按钮 | 理由 |
|---|---|---|
| `one_click`/`qr`/`device`/`oauth` | 对应动作按钮 + 「手动添加」 | 网关能驱动 |
| `manual` | 只有「填凭据」 | 网关**不能**驱动；显示登录按钮就是承诺做不到的事 |
| `none` | 无按钮，写明「免凭据，直接添加即可」 | 禁用按钮读起来像"漏了什么" |

**折叠规则**：只记录操作员**真正改过**的组（`localStorage`），没动过的跟默认走。存全部会把今天的默认值冻结进每个浏览器，以后改默认就没效果了。**搜索时强制全展开**——否则搜索框会藏起自己的结果。

**选中平台即预填**：名称、地址、插件、模型全部带进表单，只剩密钥要填。这是"接一个来源不再需要手打地址"的落点。

**过程中修的两个真问题**：

1. **搜索框只在有已配置来源时渲染** —— 全新安装时目录无法搜索。测试直接抓到（`Unable to find a label with the text of: 搜索名称、地址或模型 ID`）。改为两个列表任一有内容就显示。
2. **`Provider.name` 是 `LocalizedText` 而表单要 `string`** —— 加 `providerPreset(provider, language)` 适配器，在操作员阅读的语言里解析一次，表单不必知道本地化结构。

**截图里一个假象**：全页截图显示侧边栏只剩一个图标，但实测 6 个导航项都在 DOM 里（x=14, 179px 宽, `visibility: visible`）。是这个截图后端的拼接伪影，`clip` 参数还会把同一块内容拼成 2×2。**以局部截图与 DOM 测量为准**。

**验证**：前端 145 项通过（新增 10 项：分组、搜索展开、按钮分配、预填、源在目录之上、四个 helper）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 2 完成：Provider 目录契约（2.1 / 2.2 / 2.4）

**新增 `crates/gateway-plugin-registry/src/providers.rs`**

两个字段，回答两个不同的问题：

| 字段 | 回答 | 取值 |
|---|---|---|
| `group` | 凭据**从哪来** | `official` / `sub` / `client` / `free` / `custom` |
| `login` | **网关能不能替你登录** | `one_click` / `qr` / `device` / `oauth` / `manual` / `none` |

**校验规则**（加载时强制执行，失败即跳过该文件并记稳定错误码）：id 形状、名称长度、`base_url` 必须是 http(s)、`login_url` 同理、驱动型流程必须带 `login_params`、非驱动型（`one_click`/`qr`/`none`）**不得**带 `login_params`、只有 `free` 车道可以免凭据、`models` 非空且不超长、重复 id 记为跳过而非静默合并。

**17 个代表 manifest**（`examples/providers/`，`scripts/gen-providers.py` 生成）：`base_url`/名称/模型全部从 `../aigw2/providers/*.toml` 读取，**不是编的**。分布 `official` 3 / `sub` 3 / `client` 8 / `free` 3，登录方式 `manual` 6 / `device` 5 / `oauth` 2 / `qr` 1 / `none` 3 —— 五种实现路径各有代表。

**`device` 的三种轮询语义都在**（这是本轮最容易写错的地方）：
- `status200`：WorkBuddy ×2、Cline
- `status404`：Qoder（上游用 404 表示"继续等"）
- `status400_pending`：MiniMax（400 + `authorization_pending`，与 Cline 相反）
- WorkBuddy 的四个抑制头写成 `poll_headers`，不在客户端临时拼

**新端点**：`GET /api/v1/providers`（17 项，0 跳过）、`GET /api/v1/providers/groups`（按显示顺序，空组也保留）。`contracts.mjs` 立刻拦下了路径漂移——**这正是上一轮把门禁接进 verify 的价值**，否则这次会静默多出两条未文档化的路由。

**过程中修的三个真问题**：
1. **TOML 表作用域**：`models` 写在 `[login_params]` 之后会被吞进该表，顶层字段消失。改为先写 `models` 再写表头，并加测试断言 `login_params` 无泄漏键。
2. **`rename_all = "snake_case"` 把 `OAuth` 变成 `o_auth`**：manifest 里写的是 `oauth`，于是整个 `sub-codex`/`sub-claude` 加载失败。该变体改为显式 `#[serde(rename = "oauth")]`。
3. **测试断言写错**：我最初断言"provider id 不得与 plugin id 重叠"，但 `pollinations`、`wb-gateway` 两边同名是**正常**的（同一平台的两面）。改为断言两者**载荷形状**不混：provider 不带 `adapter_kind`，plugin 不带 `group`/`login`。

**验证**：`scripts/providers-integration.mjs` 9 项通过（目录完整、绑定有效、两轴取值封闭、驱动流程带参、三种轮询变体、WorkBuddy 四头、分组计数一致、载荷形状分离、跳过只给码不给内容）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 1 收尾：1.5 / 1.7 / 1.6 完成，1.8 / 1.9 / 1.10 核实为早已修好

**1.5 坏帧语义（修）**：Qoder 与 DeepSeek 都把**任何**解析失败的帧当噪音跳过，流仍能到达 DONE，于是调用方拿到**有洞的成功响应**而日志里什么都没有。现在区分：空载荷或 `:` 开头的 keep-alive 是心跳（跳过），非 JSON 的载荷帧是损坏（失败）。DeepSeek 的 patch 解码器改为返回 `Result` 承载该结论。

**1.7 登录单飞（修）**：两个并发 poll 都会读到 pending 条目、都去兑换同一个**一次性** grant。旧的 consume 只挡住了第二次**写**，没挡住第二次**网络兑换**——对 WorkBuddy/Cline 而言，后者要么浪费 grant，要么让赢家拿到的 token 失效。现在 `poll` 先 `claim` 再读；拿不到 claim 就回 `pending` 且不联系平台。claim 在所有路径都释放（含账号写入失败），所以瞬时故障可重试而不是卡到 TTL。删掉了未使用的 `get`，让不安全的路径**不可用**而不只是"不推荐"。

**1.6 验证用 adapter 解码（修）**：probe 的 SSE 分支用通用 `inspect_probe_frame`（只认 OpenAI 的 `choices`），非 SSE 分支硬编码 `choices` 校验，且 content-type 白名单不认适配器声明的额外格式。后果：**CommandCode（NDJSON）和 Kiro（二进制事件流）即使聊天已适配，验证仍报失败**。现在按 `profile.adapter` 走 `adapter.read()` 判定，content-type 也接受 `extra_content_types()`——与 chat 路径同一标准。

**四项核实为早已修好**（从待办移除，不再重复安排）：

| 项 | 证据 |
|---|---|
| 1.8 验证队列可恢复 | `reclaim_expired_leases`：180s 租约超时标 `failed`，且**不重放上游** |
| 1.9 OAuth 回跳策略 | `auth.rs:31-33` 已对 `oauth/callback` 豁免 Origin/Referer，Host 检查保留（`21c404b`） |
| 1.10 body 超时 | `body_read_error` 区分 `upstream_body_timeout` 与 `upstream_body_read_failed` |
| 1.10 retryable 标志 | `From<RelayError>` 明确携带 `retryable`，不再按状态码重算 |

**验证**：`build.ps1 -Task verify` 全绿，含新增 3 个回归测试（坏帧、单飞、adapter 判定）。

---

## 2026-11-18

### R1：四个入口统一到同一份凭据快照（最大的一项 P1）

`resolve_credential` 是旧路径：它**每次调用都重读当前绑定**。这造成两个具体问题：

1. **新凭据可能发往旧地址**——请求在等 401 时，来源被改址并换绑账号，重试会取到**新账号的令牌**却仍发往**旧目标**
2. **两个入口行为不一致**——OpenAI 入口已用 `bound_credential`，Anthropic 没有；号池、冷却、参数覆盖只在一边生效

修之前 `bound_credential` 只出现在 `chat.rs`。现在覆盖**四个入口**：

| 入口 | 改动 |
|---|---|
| `anthropic.rs` | 换 `bound_credential` + 补 `revision` 固定 + 接上 `adjust` 参数覆盖（原来完全没有） |
| `verification.rs` | 换 `bound_credential`（原来取第一个绑定，号池健康也会报失败） |
| `sources.rs::probe_endpoint` | 换 `bound_credential` |
| `sources.rs::sync_models` | 换 `bound_credential` |

改完后 `resolve_credential` **已无调用者，函数已删除**——留着它是留了一条"重读实时绑定"的捷径，下一个人会顺手用。

**验证**：`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### R4：不再替远端的 agent 批准动作（需求边界）

这条不是普通 bug，是**越界**。`REQUIREMENTS.md:67` 写的是「网关不执行工具」，而 MonkeyCode 适配器做了两件代劳的事：

1. 连上就无条件发 `auto-approve`，远端的工具调用随即**不再询问任何人**执行
2. 远端 agent 提问时回 `answers_json: ""` + `cancelled: false`——这不是"转发"，是**代替用户回答"继续，不给答案"**

改法：

- `ProtocolProfile` 新增 `auto_approve_remote_actions`（默认 **false**）。不发这个帧就拒绝，返回 `upstream_requires_user_input`，让操作员看到明确的"这需要批准"，而不是远端动作悄悄发生。
- 遇到 `acp_ask_user_question` **直接停止并报错**，不再代答。
- 删掉 `reply_question_payload()`。留着未使用的辅助函数等于邀请下一个人把它接回去，函数位置留了注释说明为什么删。

这是我这一轮唯一改动**契约**（`ProtocolProfile`）的地方，所以 `TransportProfile`、`RelayProfile` 与三处转换一并带上该字段；`monkeycode` manifest 未开启，保持默认拒绝。

**验证**：`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 1（部分）：R3 聚合计量、R2 WebSocket 守卫（2 项 P1）

**R3 — 适配器路径绕过了响应上限**

`push_frame` 里 `charge(text.len()).ok()` 把 8 MiB 超限错误丢掉，工具调用则是直接 `push`、**完全不计数量**。后果：同一条内容走 OpenAI 形状会被拒，走适配器形状却通过——两条路径本该是同一份契约，只有一条执行的上限不算上限。

改法：`push_frame` 返回 `Result`；新增 `absorb_adapter_calls` 把整块到达的工具调用计入调用数与序列化字节数，与 `push_value` 同标准。三个回归测试锁定：超限必须报错、调用数必须封顶、正常流仍能聚合。

**R2 — WebSocket 握手绕过 SSRF 守卫**

HTTP 那两跳走 reqwest 的 `GuardedResolver`，但 WS 阶段直接 `TcpStream::connect("host:port")`——**同一条 adapter 的两段传输，一段受检一段不受检**。攻击面很直接：把一个来源指向内网，HTTP 请求会被拒，而 WS 会连上去。

改法：`security::resolve_guarded(host, port, allow_private)` 复用同一个 `GuardedResolver`（名称校验、超时、**全部地址校验**所以公私混答 fail-closed、地址数上限），WS 用解析出的 IP 逐个尝试，不再按域名连接。测试覆盖：私网答案被拒、公私混答被拒、空答案视为失败而非空成功。

**验证**：`build.ps1 -Task verify` 全绿（含新纳入的 contracts 门禁）。

### 阶段 0 完成：门禁、换行、备份路径（3 项）

按 `REMEDIATION-2026-11-18.md` 阶段 0 执行。

**0.1 `contracts.mjs` 门禁——它一直在说谎**

补上 `openapi.json` 缺的两条 login 路由（`/api/v1/subscriptions/login`、`/{id}`，含 GET+DELETE），并**把 `contracts.mjs` 纳入 `build.ps1` 的 `verify` 与 `release`**。此前它游离在门禁之外，失败也不影响"全绿"——一个报告了自己没挣到的成功的门禁，比没有门禁更糟。现在 `PASS 32 API paths / 40 operations`。

**0.2 CRLF——根因不是行尾，是断言**

`git diff --check` 报的是 `opencode.rs`，但真正让 contracts 失败的是**另一件事**：`gateway-domain/src/lib.rs` 是 CRLF，而断言用 `\n` 匹配 `#[serde(deny_unknown_fields)]\npub struct`，于是**同一份提交在 Windows 失败、在 Linux 通过**。修法是读取后规范化 `\r\n` → `\n`，**不改源码行尾**（仓库 89 个文件都是 CRLF，改行尾会造成巨大无意义 diff）。

**0.3 备份默认路径**

`backup.ps1` 在源码检出场景默认读 `repo/data`，而 `preview.ps1` 用 `repo/.local/data`。所以默认备份要么什么也没找到，要么**静默归档了另一套数据**——备份工具选错源比拒绝执行更危险。已改为 `.local/`，实测 `integrity_check: ok`。

**额外发现：本机 DLP 让备份"假成功"**

写这段时实测发现更严重的问题：本机**透明加密代理**会在写盘后重写 `.zip`，文件头变成 `%TSD-Header-###%`，`Expand-Archive` 报「找不到中央目录结尾记录」。

而原代码的"刚写完可读性探测"用 `Expand-Archive` + `try/catch`——**它在文件损坏时不抛异常，只是静默解压出空目录**。所以备份报告成功，归档却不可读。

修法：改用 **PK magic byte**（`50 4B 03 04`）检查。失败时保留文件夹、告知用 `-NoArchive`。

**这里要诚实**：DLP 重写延迟不确定（实测有 t+0 就已重写的情况），短重试只能覆盖延迟情形，**不能保证**。所以输出里明写「秒级确认过，依赖前请再跑 `-Task verify`」，不假装能担保。已验证 `-NoArchive` 文件夹备份在本环境**完整可用**（`integrity_check: ok` + `Archive verified.`）。

**验证**：`build.ps1 -Task verify` 全绿（含新纳入的 contracts 门禁）。

### 完整整改文档 `REMEDIATION-2026-11-18.md`（取代此前所有计划）

操作员说「我不放心你了，你汇总一下全部需要改动的地方，然后给我一个完整的整改文档」。这次不再凭记忆，而是**遍历本地 28 份文档 + 代码实测**后汇总。

**做法**：派两个子代理分别通读（1）四份计划类文档（`PLAN-2026-11-15`、`ONBOARDING-PLAN`、`SOURCE-INVENTORY`、`SOURCE-STATUS`），（2）七份评审与需求文档（`DECISIONS`、`FULL-REVIEW`、`REQUIREMENTS-AUDIT`、`REVIEW`、`FRAMEWORK-REVIEW`、`SCOPE`、`REQUIREMENTS`），各自逐条提炼带出处的待办项，共约 **75 条**。然后我逐条实测核对。

**最大的产出是发现 8 处跨文档冲突**，其中两处会直接导致做错事：

1. **两套 A/B/C/D 分档含义不同**：`PLAN-2026-11-15`/`SOURCE-INVENTORY` 是 A=116/B=7/C=4/D=32（按**配置难度**）；`ONBOARDING-PLAN` 是 A=2/B=3/B2=6/C=4/D=18（按**工作类型**）。同字母不同义。裁决：采用前者，后者改称"批次类型"不再用字母。
2. **`apk-nano`/`apk-wps` 既说"不做（无对话接口）"又列进 Cookie 批次**。裁决：不做。
3. 其余六处：`apk-raccoon` 三种说法、签名类 6 个还是 2 个、`anon-zen` 四种状态、「39 个」与自己表格 36 不符、B 档状态矛盾、请求改写"5 个"还是"部分"。

**核实过程中纠正了自己可能犯的错**：最初把「凭据一致性快照」列为阶段 0 待办，核实提交后发现**早已修好**（`21c404b` 11-15），`bound_credential` 已在 `chat.rs:218/248/301` 生效。同理 `alias 覆盖显式 model@source` 也已修（`65b6d6c` 11-16，标题就是「stop an alias from hiding a real model」）。两项都已从待办移除，只保留真正未修的部分——Anthropic 与 verification 仍未走 `bound_credential`。

**同时实测确认仍然存在的**：`contracts.mjs` 退出 1（亲跑验证）、`aggregate.rs:100` 用 `.ok()` 丢弃超限错误、`lib.rs:1300` 裸 `TcpStream::connect`、`lib.rs:1332` 无条件 `auto-approve`、`api.ts:66` 只发 `account_id`、`login.rs:198-225` 无单飞。

**新增第 9 节「某项是否已修」的核实方法**：评审文档给的是"当时的状态"不是"现在的状态"，每份评审都标注了审查时的 sha，超过该版本的提交都可能已修掉其中某项。以后判断必须三步：查提交历史 → 搜关键符号 → 读当前代码，不能只读评审文档。

**文档结构**：§0 我此前的错 → §1 权威层级 → **§2 八处冲突与裁决** → §3 待改事项总表（A 独立审查 10 项 / B 门禁 2 项 / C REVIEW 13 项 / D 缺失能力 6 项 / E 来源 159 / F UI 6 项 / G 明确不做）→ §4 七阶段执行顺序 → §5 完成定义 → §6 进度表（36 行）→ §7 待你决定 5 项 → §8 依据 → §9 核实方法。

`PLAN-2026-11-18.md` 与 `REFACTOR-PLAN-2026-11-18.md` 已加作废横幅。

### 规划文档补两处缺口：三类来源的对应关系、三页职责边界

操作员问「关于三个分类的问题，以及三个侧边页的问题，你这边都归纳进去了吗」。核对后确认**确实是缺口**：

1. **`PLAN-2026-11-18.md` 全文一次都没出现「官方 Key / 订阅反代 / 客户端反代」这三个词**。我写的是五组（official/sub/client/free/custom），但没说明它与 `REQUIREMENTS.md` 定义的三类是什么关系——等于把用户的原话换成了自己的术语，还没交代换算关系。
2. **三个侧边页的职责边界散落在阶段 B/C/D 里**，没有独立成一章，也没有一条能防止"以后又长回去"的规则。

**补上的内容**：

- **§2.0**：三类与五组的**派生关系表**。三类是一对一映射，`free`（21 个免费车道）与 `custom`（用户自填）是**派生新增**——把 `kilo`（免凭据）放进「官方 Key 渠道」会让人去找 Key；把自填的放进「客户端反代」会让人以为要登录。并说明若希望界面按三类显示，改前端分组函数即可，不动契约。
- **§2.5 三页职责边界**（含五个子节）：
  - 硬规则：**一个对象只在一个页面里可创建**——来源只能在上游源页建，协议实现不创建，账号只能由登录动作产出
  - 三页各自**唯一**回答的问题 + 该有/不该有的内容对照表
  - 单向数据流图（账号页只读来源关系，不允许反向）
  - 现有 6 个页面的去留（4 保留 / 3 改，**不新增也不合并**）
  - **4 条自动化守卫**
- 阶段 B/C/D 各加一行「目标见 §2.5.2」，把阶段与职责边界显式挂钩。

**过程中修正的一处自己写的错**：守卫断言最初写落点 `console-gating-integration.mjs`，但那个脚本是 API 级（只调接口、不渲染 DOM），页面文本断言在那里**根本执行不了**，等于空话。改为落在 `web-src/tests/plugins.test.tsx` 与 `subscriptions.test.tsx`——那里已有 `getByTestId('plugin-…')` 和 `card.textContent` 的现成用法。

**新增 §12 待拍板**：五组 vs 三类（默认五组）、迁移节奏（已定先 15 个）、`qr` vs `oauth` 优先级（默认 `qr` 先）。

**进度表**：22 行 → **24 行**（C/D 各加一条守卫落地）。

### 规划文档定稿：`PLAN-2026-11-18.md`（后续改动以此为准）

操作员要求「再梳理一下，然后做一个规划文档，后续更改按照这个文档执行」。产出 `PLAN-2026-11-18.md`（第三稿），并把第二稿 `REFACTOR-PLAN-2026-11-18.md` 标注作废。

**定稿过程中又纠正了四处事实**（都是实测，不是推断）：

1. **13 个散落来源的归属逐个定死**。`aigw2/providers` 159 个来源按前缀只能归 146 个，剩下 13 个必须点名：`anon-ovh`/`anon-zen`/`kilo`/`pollinations` → `free`；`cline` → `client`；`codearts`/`codex`/`kimi-code`/`minimax`/`search1api` → `official`；`joycode`/`lobster`/`mimo` → `client`。
2. **精确分组数量**：`official` 93、`sub` 14、`client` 30、`free` 21 = 158（原稿写"约 85/23/14/11"，是估的，已改为实测值）。
3. **`minimax` 的 id 不是 `apk-minimax`**。我在代表清单里写错，实测该文件不存在，真名是 `minimax`。凭据文件名不能靠猜。
4. **`apk-qoder` 的 Credits 需在桌面端领取**，必须写进 UI 提示，否则用户会误以为是网关故障。

**文档结构**：现状实测（含后端已有能力的真实边界：`login.rs` 只支持 2 个平台）→ 两个字段的数据模型 → 契约 TOML 结构与校验规则 → **五个阶段**（A 契约 / B 上游源页与登录 / C 插件页去来源 / D 账号页治理 / E 迁移剩余）→ 每阶段验收命令 → 完成定义（DoD）→ 明确不做 → 风险回退 → **§11 执行进度表**（22 行，每次开工收工都要更新）。

**关键取舍**：阶段 A 只迁 **15 个代表**而非 159 个。理由是契约缺口在头几个来源就会暴露，改 15 个比改 159 个便宜。代表的选择标准是**覆盖所有 `login` 变体**，包括最容易写错的 Qoder 404-继续与 MiniMax 400-继续。

**当前状态**：全部 22 行为 `未开始`。第一件可开工的事是阶段 A 第 1 步（15 个 manifest + 加载器 + 枚举校验），纯新增、不碰 UI 与数据库。

### 适配插件页改为按能力分类折叠

操作员指出：**「适配插件页全显的是接入源，后期我还要接入其他能力，比如签到啥的，你这个不能做个分类折叠归纳吗？」**

问题不在排版，**在数据模型**：`PluginDescriptor` 里没有任何字段能表达「这是哪种能力」，所以 UI 只能把 39 个 manifest 平铺成一张卡片网格。只加前端折叠是治不了根的——将来接一个签到 adapter，它没有任何地方可去，还是会和 chat 中继挤在同一个列表里。

**契约层**：新增 `PluginCategory` 枚举（`chat` / `credential` / `embedding` / `retrieval` / `other`）。用枚举而不用自由字符串：manifest 拼错时必须在加载期以稳定错误码失败，而不是产生一个谁也认不出的分类；新增分类属于契约变更，这正是应有的成本。`#[serde(default)]` 默认 `chat`，所以旧 manifest 不改也能加载。

**过程中否决了自己的一版实现**：最初还加了「类别必须与 capabilities 一致」的校验（chat 类别必须能 chat）。跑测试时 `boundaries.rs` 的 `no_chat` 用例失败——它构造「声明能 chat 但关闭能力」的 manifest，期望在**运行期**得到 `PLUGIN_RUNTIME_UNSUPPORTED`，而我的校验在**注册期**就拒绝了它。这不只是测试适配问题：注册期拒绝会让这种组合**在控制台里根本看不到**，而其他所有不支持组合都是「注册成功 + 标记不可运行 + 可查看」。故删掉该校验，`capabilities` 仍是唯一权威。

**38 个 manifest** 全部显式写入 `category = "chat"`，而不是依赖 serde 默认值——读文件的人应该能直接看出它属于哪条车道，将来非 chat 的 manifest 才「看得出差异」而非「因为缺省才相同」。

**UI**：按 `CATEGORY_ORDER` 分组，每组是一个 disclosure（不是分页标签）：未选择时只有第一个有内容的分组展开，其余收起；搜索命中会强制展开所在组，否则搜索框会藏起自己的结果。每组标题右侧写明该组做什么（「转发 chat completions，本网关的基础能力」「产出或续期凭据：平台登录、设备授权、日常签到」），并带计数徽章。另加搜索框与「显示 N / M 个插件」。

**证据**：实测页面高度从 **9622px → 900px**（一屏）；点击折叠后 `.plugin-card` 归零、`aria-expanded=false`；搜 `kiro` 后自动展开且只剩 1 张卡片，状态行显示「显示 1 / 39 个插件」。前端 135 项通过（新增 3 项：分组默认展开策略、按需展开、搜索强制展开、旧 payload 无 category 时回退 chat）。`verify` 全绿。

**局限（要说清）**：当前 39 个插件**全部是 chat**，所以界面上只出现一个分组。分类机制已就位，但 `credential` / `embedding` / `retrieval` 三个分类**目前没有任何真实 adapter**——签到能力尚未实现，只有位置留好了。

### 来源表单：删掉重复的「认证方式」，接一个来源不再需要手打地址

操作员指出两点：**「认证方式」和「适配插件」功能重复**，**「找源来接入太麻烦」**。两条都属实，分开处理。

**一、「认证方式」下拉框已删除（前后端契约不变，`auth_kind` 改为推导）**

逐个数过 38 个 manifest，`auth_kind` 只有 `bearer`/`none` 两个值，而完整信息（凭据放哪里、以谁的名义发）全部在 `protocol_profile.auth_placement` 里：

| 插件声明 | 数量 | 结论 |
|---|---|---|
| `none` + 适配器自持必填凭据 | 13 | 需要凭据 |
| `none` + 完全没有凭据字段 | 5 | 不需要凭据 |
| `bearer`/`header`/`cookie`/`basic` | 20 | 需要凭据 |

下拉框只能表达「要不要凭据」，而这恰恰是 schema 已经说清楚的。它还有**双向矛盾**：

- `metaso`、`opencode` 声明可选凭据、支持匿名，表单强制 `auth = none`，**把操作员刚填的凭据静默丢弃**；
- 反过来，`openai-compatible` 声明可选密钥——这正是「无密钥本地端点（如 Ollama）」的录入口。若无条件推导成 `bearer`，后端会索要一个根本不需要的密钥。

所以推导规则必须看值：`placement=none` 且非适配器自持 → `none`；必填密钥 → `bearer`；可选密钥 → 填了才 `bearer`。

**过程中自己引入又修掉的 bug**：`credentialShape()` 读的是原始 `auth_schema`，而 `pluginFields()` 对空 schema 会补一个宿主密钥字段（这正是让旧适配器能带 key 的机制）。于是「判定为匿名」和「仍渲染密码框」同时发生，`source-secret` 找不到。改为按**实际渲染的字段**判断。

**二、35 个来源现在预填厂商地址**

原来 19 个 manifest 只把地址写在描述散文里，另外 19 个连散文都没有，等于让操作员自己查地址再手打。做法：

1. 契约加 `FieldSchema.default`（`Option<String>`），带三道校验：**敏感字段禁止携带默认值**（默认值会打进二进制、进版本库，等于源码里的可用凭据）、长度上限 2048、`base_url` 的默认值必须是合法 http(s) URL、`select` 的默认值必须在选项内。
2. `PluginSummary` 增补 `model_policy` 与字段默认值，控制台才拿得到。
3. 逐个补地址，**每个都有出处**：19 个来自 manifest 自身描述，14 个来自参考项目 `../aigw2/providers/*.toml` 的 `base_url`，2 个（WorkBuddy）两处都有。**剩下 3 个不填**：`client-relay-v2`、`client-reverse-proxy`、`officeace`——它们的地址本来就属于用户自建部署，预设等于编造。

**三、固定模型清单改勾选**

10 个 `allow_custom = false` 的来源（`cloudcode`、`deepseek`、`devin`、`doubao`、`kiro`、`kuku`、`lobster`、`metaso`、`raccoon`、`yuanbao`）只接受清单内模型名，手打一个不存在的名字会得到 `PLUGIN_MODEL_NOT_ALLOWED`，而该错误码前端未本地化。改为主文本改为勾选清单，清单在选中插件时自动预选。

**四、顺手修掉的两处噪音**

- 「允许内网地址」移到折叠的「高级选项」——它做的是**放宽 SSRF 保护**，不该与连接字段平铺。
- 删掉「已更换适配器并清空草稿密钥」提示行：`required` 属性与占位符已经表达同一件事。
- 地址提示在默认值已填入时不再重复同一串 URL。

**证据**：前端 132 项通过（新增 3 项锁定推导规则）；`scripts/build.ps1 -Task verify` 全绿。浏览器逐个验证六种形态：`kiro` 四行 JSON 框 + 模型仅 `claude-sonnet-4.5`；`doubao` 三行 Cookie 框 + 5 个模型勾选；`officeace` `key:secret`；`kilo-gateway` 无凭据控件；`deepseek` 预填 `https://chat.deepseek.com/api`。截图见本轮过程记录。

**未做**：`tier-a.json` 的 116 个 API 来源批量导入仍只有命令行脚本（`scripts/import-sources.mjs`），界面里没有入口。若要做批量勾选+填 Key 的面板，需要另开一项。

### `b656a25` 建立变更流水账

新建本文件。仓库原有 25 个带日期的分析文档，各自冻结在写下那天，之间**没有任何时间轴记录**，导致同一件事被反复论证、改动可能被后续推翻而无人察觉。README 首屏加了指向本文件的说明。

### 来源页布局修复（4 个实测缺陷）

操作员反馈「框架缩放 UI 设计都不太好」。用浏览器在各视口实测取值，不是靠观感：

1. **大屏反而变窄**：`auto-fit` 让 1536px 出 2 列 620px，而更宽的 1680px 出 **3 列 456px**——窗口变大卡片缩小 26%。改为单断点两列后：940px→330px、1280px→492px、1440px→572px、1680px→692px、1920px+→717px，宽度随窗口单调递增。
2. **嵌套滚动条**：模型列表有 140px 内滚动区，卡片本身又不随内容变高，形成滚动条套滚动条。改为每模型一行、卡片自适应高度，1280–1920px 下**零内部滚动**。
3. **行内 158–197px 空白**：模型名只有 4–6 字符，状态固定在右列。改为名称紧邻状态（间距 10px），详情行占满整行。
4. **重复文案**：`Local mock` 卡片「演示」出现两次（类型徽章+状态徽章）；「同步会联系上游获取模型列表…」在 4 张卡片各说一遍 → 整页一次；「最近一次请求结果」是无内容跟随的孤立标签 → 删除。

**两个反复踩到的坑**：`rust-embed` 编译期嵌入 `web-dist`，改前端必须停服务→删 exe→重建，否则跑旧包；前端重建后 CSS 哈希会变，但浏览器仍缓存旧文件，实测 `getComputedStyle` 才发现样式没生效，需带时间戳强制刷新。

---

## 2026-11-17

### 来源表单逐字段梳理：该删什么、该改什么

**背景**：操作员问「这些字段你觉得需要吗」。截图里是「添加/编辑上游」的 9 个字段。

**结论先行**：4 个该删/该改，4 个该留。**已于 2026-11-18 全部实施**，见上方条目。

**核对方式**：逐个读 38 个 `plugin.toml` 的 `auth_schema` / `source_schema` / `model_policy` / `protocol_profile`，再对着后端 `sources.rs`、`lib.rs`（relay）、`pluginFields.ts` 的实现确认每个字段真正的作用，不靠观感。

**四个确定问题**：

1. **「认证方式」下拉框应当删除。**
   - 38 个来源的 `auth_placement` 已完整描述凭据怎么送（none 17 / bearer 16 / header 2 / cookie 2 / basic 1），下拉框只有 `bearer`/`none` 两态，与 schema 重复表达同一件事。
   - 它对 5 个来源会**误拦**：`placement = none` 且非适配器自持凭据时，UI 强制 `auth` 必须为 `none`，否则提交报 `pluginNoAuth`。命中来源：`kilo-gateway`、`metaso`、`opencode`、`ovh-anon`、`pollinations`。其中 `metaso` 与 `opencode` 的 secret 是 `required = false`——填了确实更好用，但表单会逼你清空。
   - 后端 `auth_kind` 字段保留不动，改为由 schema 推导（有必填 secret → `bearer`，否则 → `none`）。

2. **「允许内网地址」应当移入折叠区。**
   - 38 个 manifest 的 `source_schema` **全部只有 2 个字段**（`base_url` + `allow_private`），对每个来源都一样。
   - 它做的是**放宽 SSRF 保护**（`security::base_url` 的 `allow_private` 开关），不该与日常字段平铺，容易被顺手勾选。

3. **`allow_custom = false` 的 10 个来源不该允许手输模型 ID。**
   - 命中：`cloudcode`、`deepseek`、`devin`、`doubao`、`kiro`、`kuku`、`lobster`、`metaso`、`raccoon`、`yuanbao`。
   - 这些来源的模型名由 `model_policy.models` 固定，手输错名字后端直接 400 `PLUGIN_MODEL_NOT_ALLOWED`（`sources.rs:73`），而该错误码**前端未本地化**，会显示裸英文码。
   - 需要把 `model_policy` 加进 `PluginSummary`（当前 `plugin_summary()` 未序列化该字段），前端据此把文本框换成只读勾选清单。**这是后端改动，未做。**

4. **「已更换适配器并清空草稿密钥」这行提示应当删除。**
   - 切插件后三处说同一件事：该提示行、密钥框占位符变成「需要重新填写」、以及 `required` 属性触发的浏览器校验。

**应保留**：上游名称（唯一人类可读标识）、适配插件（38 个来源的差异全在此）、上游根地址（必填，各来源语义不同：有的填到 `/v1`，有的填根地址）、启用此上游（先配好再启用的场景真实存在）。

**顺带发现**：截图里凭据提示是「这个来源是匿名车道，不需要凭据」，但源码中该位置文案是 `credentialNotNeeded: '此来源不需要凭据'`（`zh.ts:64`）。全仓库搜不到「匿名车道」，说明**浏览器加载的是旧构建包**。`rust-embed` 编译期嵌入 `web-dist`，cargo 不监听资产变化；已为此刻过断言（`console-gating-integration.mjs` 比对 served/disk 资产哈希），本次仍需重新构建确认。

**状态**：结论已于 2026-11-18 全部实施（删下拉框、折叠内网开关、固定模型改勾选、删重复提示），并额外补了 35 个来源的地址默认值。

### `1523d60` 凭据控件按来源形态显示

**改了什么**：
- `web-src/src/lib/pluginFields.ts` 新增 `credentialShape()`，返回 `none | optional | cookie | json | pair | token` 六态，由显式 id 集合决定。
- `web-src/src/components/PluginFields.tsx` 重写：Cookie 段用 3 行文本框、复合 JSON 用 4 行文本框、`key:secret` 单行、匿名来源不渲染输入框只给说明、复合凭据占位符给示例结构。
- `zh.ts` / `en.ts` 补齐各形态文案；`base.css` 加 `.field-note`。

**为什么**：一个单行密码框无法表达五种凭据形态。`kiro` 需要 `{"accessToken":…,"profileArn":…}` 整段 JSON，塞进「API 密钥」单行框既看不全也像填错；`kilo-gateway` 不需要任何凭据，却显示一个禁用密码框，让人以为漏填。

**为什么用显式映射而非推断**：manifest 契约 `FieldSchema` 是 `#[serde(deny_unknown_fields)]`，没有「复合凭据」这种 kind；从 `description` 散文推断会在有人改文案时静默失效。

**过程中修掉的自身错误**：
- 第一版凭据分类凭记忆写，6 处错（把 `trae`、`wb-gateway` 当 Cookie，`qwenwork`/`raccoon` 当 JSON），读 manifest 后逐个改正。
- 匿名分支最初把整个字段换成说明，连 `source-url` 一起吞了，前端测试立刻报找不到 `source-url`。地址对所有来源必填，只有凭据字段该变形态。
- `client-relay-v2` 一度被归为 Cookie，实际是设备授权 JWT，已移出。

**证据**：前端 129 项通过；25 套件 / 340 项全绿；fmt/clippy 干净。浏览器验过六种形态。

### `ec62fe7` 表单加宽、费用警告降级

表单从 600px 加宽到 720px（`.modal-wide`），「每个所选模型会发送真实补全请求」从 `notice-warning` 黄色告警框降为普通 `.hint`。

**背景**：操作员反馈「接入源上面的内容怎么这么多，感觉好混乱」。先试过三种结构重组（折叠模型+验证、折叠验证、精简提示文案），**全部被前端测试套件拒绝**——测试断言 `source-models` 可达、`verificationCost`/`pluginHint` 全文匹配。据此判定布局本身是有意设计，改为只调宽度与视觉重量，文案一字未动，并记录了这个「测试即契约」的约束。

### `95c84cc` 上游不给 total_tokens 时显示合计

`format.ts` 新增 `usageTotal()`：`total_tokens` 缺失时用 input+output 求和。此前显示「未知」，但拆分项其实是有的。

### `205fbd0` 内置适配器在来源表单里不可达（致命）

`pluginRunnable()` 原先要求 `adapter_kind === 'openai_compatible'`，导致下拉框只有 19/39 个插件——**20 个内置 adapter 全部消失**，操作员根本无法添加客户端反代来源。改为信任宿主自己的 `runnable` 结论。

同批还修了第二个致命问题：`pluginSchemaSupported()` 对 `auth_placement = none` 的内置 adapter 要求「必须没有必填 secret」，于是所有自己管凭据的 adapter（COSY 签名、Cookie 注入、复合 JSON）全部报「当前网关无法存储此字段结构」而禁止保存。加了 `adapterOwnsCredential` 例外：内置 adapter 的 `auth_placement = none` 意思是「宿主不要加 header」，不是「不需要凭据」。

### `0189ad9` 需求一致性审计

新建 `REQUIREMENTS-AUDIT-2026-11-17.md`，对着 `REQUIREMENTS.md` 逐条核对。结论：主体方向未偏离；发现真实缺口——客户端反代来源的授权在面板上无入口，已由 `de715b6` 补上。

### `de715b6` 面板内完成客户端反代授权

新增 `PlatformLoginPanel`：列出本构建真正实现的平台、展示授权链接、设备码场景渲染短码、轮询跨失败仍继续、支持取消。

**过程中修的接口猜错**：测试最初按 `id` 和顶层 `user_code` 写，实际后端返回 `login_id` 和 `detail.user_code`，测试与前端类型同步改正。

### `131c793` `8052bac` `3bb7c38` `49bb2b7` `b343522` `4fb2ed2` `31eb8aa` `61c6da9` `f783eff` 适配器线格式修正（9 个）

对照参考项目逐个核 wire format 与请求头，修掉 18+ 处偏差。典型案例：

- `f783eff`：Trae 补齐 15 个官方客户端请求头（`x-cloudide-token`、`x-app-id` 固定 UUID、`x-ide-version 0.1.52` 等）。
- `49bb2b7`：OrcaTerm 的 input id 必须是真 UUID v4；MiMo 的 msg id 长度。
- `b343522`：Accio 的签名 query 参数、Coze 的 JSON 凭据。
- `61c6da9`：CloudCode request id 形状；Kuku thinking-level 注释。
- `4fb2ed2`：Devin 客户端头与可选 org id。

**方法**：每条都对着参考实现的最小可复现差异改，不靠推测。

---

## 2026-11-17 之前（摘要，详见 git log）

适配器层从零到 20 个内置 adapter，逐个对齐参考项目。关键节点：

- `ecc29f1` 引入内置 adapter 层与第一个平台。
- `086d0ab` `f21967d` `8a979d5` 声明式签名，与 JoyCode 参考算法交叉验证。
- `2209f5e` Cookie 放置方式，浏览器会话类上游可录入。
- `3daf7fa` `ea14917` 可复用的 preparation 请求（会话类平台）。
- `1fdb303` Kiro AWS Event Stream 二进制分帧。
- `26bb7bd` DeepSeek web PoW 链与 object-patch 流。
- `618cbf5` Kuku 三跳协议、两个一次性 id。
- `b78d96a` Qoder COSY 签名与信封 SSE。
- `4c29f8d` MonkeyCode 任务 + WebSocket ACP 流（依赖 `tokio-rustls` 只开 ring，先前因缓存无 aws_lc_rs 失败过一次，见 `6486007`）。

---

## 已知未解决（截至 2026-11-17）

来自独立审查 `FULL-REVIEW-2026-11-17.md`，均**未处理**：

| # | 问题 | 位置 |
|---|---|---|
| 1 | Anthropic 入口仍用旧 `resolve_credential()`，不走共享执行内核（revision 绑定、账号池、冷却、请求调整） | `anthropic.rs:538-583` |
| 2 | MonkeyCode WebSocket 用裸 `TcpStream::connect`，绕过 `GuardedResolver` 与地址检查 | `monkeycode.rs` |
| 3 | 聚合路径 `self.charge(text.len()).ok()` 忽略容量错误，工具调用追加未走统一上限 | `aggregate.rs:97-117` |
| 4 | MonkeyCode 自动回复 `auto-approve` 与 `cancelled:false`，等于代远端批准动作 | `monkeycode.rs` |
| 5 | 模型验证只解析 OpenAI JSON/SSE，NDJSON / EventStream adapter 可能误报失败 | `verification.rs:404-500` |
| 6 | 面板缺账号池/冷却、有序故障转移目标、重写规则编辑器；账号页混装订阅登录与反代登录 | UI |
| 7 | 登录生命周期：网络交换前无单飞；被拒的轮询仍显示 pending；取消失败会清掉 UI 的 id | `oauth.rs` / UI |
| 8 | Qoder、DeepSeek 对坏帧静默丢弃 | adapters |
| 9 | `backup.ps1:37-41` 默认路径为 `repo/data`，与预览用的 `.local/` 不一致 | `backup.ps1` |
| 10 | `contracts.mjs` 报「Mounted API paths drifted」（登录路由未进 OpenAPI），且不在构建门禁里 | CI |

**环境性未验证**：所有来源都**没有真实验收**（无账号/授权）；无 Docker、WSL 已禁用，**Linux 部署未验证**。

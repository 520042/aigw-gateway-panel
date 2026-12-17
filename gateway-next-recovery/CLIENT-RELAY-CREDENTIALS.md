# 客户端反代：为什么 25 个源仍要手动填凭据

**2026-11-22 调查结论。** 用户的质疑是对的：客户端反代（35 个源）里 27 个要手动填凭据，与本组的初衷矛盾。这份文件逐条给出原因，并区分「网关没做」和「平台做不到」。

---

## 0. 先说已经改掉的

| 源 | 改动 | 依据（真实浏览器 + 参考实现） |
|---|---|---|
| `apk-metaso` | `manual` → **`none`** | 实测 `GET /api/my-info` 返回 `errCode:401` 但搜索照常出结果。凭据是页面里的 `meta-token` + 预热得到的 `JSESSIONID`，adapter 每次请求自取，不是账号 |
| `web-qoder` | `manual` → **`device`** | 实测 `openapi.qoder.sh/.../deviceToken/poll` 返回 404（会话未就绪）而非 401，端点仍有效；与 `apk-qoder` 同一条链路 |

同时修了两个**框架缺陷**，没有它们上面两条都表达不出来：

- `LoginKind::Qr` 在校验里同时被列入「不能带 login_params」和「必须带 login_params」，**任何 qr 条目都无法通过校验**。
- 「只有 `free` 组可以免凭据」把「无凭据」和「免费池」混为一谈，使 metaso 这种匿名客户端反代无法正确分类。

---

## 1. 真实浏览器验证（此前从未做过）

在 Chromium 里逐个打开授权页，记录状态码、最终 URL、能否看到登录控件：

| 平台 | 结果 | 说明 |
|---|---|---|
| accio | 200 | 打开正常，但**没有密码框**（需 JS 交互） |
| accio-cn | 200 + 密码框 | 国内站渲染了登录表单 |
| antigravity | **连接超时** | `accounts.google.com` 在本机不可达（HTTP 000） |
| raccoon | 200 | 渲染「商汤小浣熊客户端 希望使用你的账号登录 → 登录并继续」——**授权确认页真实存在** |
| trae | **「登录失败 网络错误」** | 见 §3 |
| lobster | 200 | 登录门户打开正常 |
| devin | 200 空白 | `auth/cli/continue` 需真实 PKCE challenge 才渲染 |
| qwen | 200 | 首页，需点「登录」 |
| qoder | 200 + 邮箱/密码 + 「发送验证码」 | **实际是账号登录页，不是纯设备码** |
| autoclaw | 200 | 首页 |
| doubao | 200 | 首页有「登录」按钮 |
| kuku | 200 + 账号/短信登录 | 短信与扫码都在页面上 |
| metaso | 200 | 匿名可用 |
| deepseek | 200 + 登录表单 | 需手抄 token |
| monkeycode | 200 | 首页 |

**这一步纠正了我三个错误判断**（只做 App 内模拟点击永远不会发现）：

1. `doubao` 的 `login_url` 写的 `/chat/login` 是**不存在的页面**（显示「未找到页面」）。正确入口是首页 → 登录按钮。
2. `trae` 的授权 URL **缺参数时直接报「登录失败 网络错误」**，而不是降级到普通登录页。
3. `qoder` 的授权页在真实浏览器里是**邮箱+密码+验证码**，和我按设备码实现的流程不是一回事。

---

## 2. 为什么 25 个仍要手动：三类原因

### 2.1 平台要求 loopback 回调（9 个）——已实现 7 个

这些平台的授权页会校验回调地址必须是**用户自己机器上的 `127.0.0.1:<port>`**。网关部署在服务器上时，用户的浏览器回调不到服务器的 127.0.0.1。

**2026-11-23 更新：已经开始实现，不是「做不到」。** 网关现在会为这类登录**临时绑定一个本地端口**（`crates/gateway-control/src/loopback.rs`），把 `http://127.0.0.1:<port><path>` 交给平台，浏览器授权后网关自己收回调。自托管在自己电脑上时这条路径真实可用；部署在服务器上时控制台会明确写出「必须与浏览器同机」，而不是给一个静默失败的按钮。

| 源 | 平台的硬约束 | 证据 | 状态 |
|---|---|---|---|
| `apk-trae` / `web-trae` | 正则硬校验 `^http://127.0.0.1:<port>/authorize$`，参数名 `auth_callback_url` | **实测**换 `localhost` → 「登录失败 网络错误」；参考实现 `JeffHu0912-trae2api/internal/server/login.go:56-65`、`Agent2API/.../trae/vectors/trae-login-vectors.json:262` | ✅ 已实现（回调直接带凭据） |
| `apk-accio` / `apk-accio-cn` | `/auth/callback-accio`，换码是 **JSON + camelCase + 无 grant_type** | `Agent2API/.../accio/oauth.rs:1-56`（协议头）、`accio/endpoints.rs:67,174-186` | ✅ 已实现 |
| `apk-antigravity` / `sub-antigravity` | Google desktop client，**逐字用 `localhost`** | `justlovemaki-AIClient2API/src/auth/gemini-oauth.js:25-33,335-345`；`Agent2API/.../antigravity/oauth.rs:100-137` | ✅ 已实现（`loopback_host = "localhost"`） |
| `lobster` | `/auth/callback`，换码要 4 个额外字段（含两个时间戳） | `xinxinshuhao-create-lobsterai2api/cmd/login/main.go:9,35-37,178-230,262-294` | ✅ 已实现（含 hash 路由 `/portal#/login`） |
| `apk-raccoon` | `office-raccoon://` **自定义协议**，需在系统注册 scheme | `Agent2API/.../raccoon/oauth.rs:64,138` | ❌ 无法用 loopback 解决：自定义 scheme 由操作系统分派给已注册的客户端，浏览器里的网关收不到。保持 manual。 |

**「必须同机」这个限制是可以绕过的——我上一版把它写成了死路，这是错的。**

参考项目早就解决了这件事，而且用的是同一个思路：**让操作员把回调地址整条粘回来**。

| 参考实现 | 做法 | 出处 |
|---|---|---|
| Agent2API | `POST /api/session/login/callback`，body `{state, callbackUrl}`；Trae 那支把**原始 query 注入同一个 listener**，避免复制第二套登录逻辑 | `web_shim.rs:250-283`、`core/login.rs:740-800`、`api/session.rs:467-503` |
| trae2api-cn | 生成一个本机小助手（`127.0.0.1:8765`）接住回调再转给服务器，脚本按部署实时生成 | `start_auth.sh:5`、`src/auth_helper.py:363,438` |
| CPA-Manager | 「粘贴回调 URL」模式，并明确要求**不要**手动截取 code/state | `CPA-Manager-Plus-docs.md:895-899` |
| trae2api | 双端口 18080 兼顾；端口被占用时降级 | 解析文档 §3492 |

本仓库已按同一思路实现：`POST /api/v1/subscriptions/login/{id}/callback`，body `{callback_url}`，接受浏览器地址栏里**整条** URL。它只取其中的 query，然后投递到**真实回调写的同一个槽位**，因此 state 校验、一次性换码、落账号全部走同一份代码——这是投递通道，不是绕过校验。

它在控制台的登录窗口里就是一个输入框（仅 loopback 流程显示），三视口实测可读可用（手机 390px 下输入框仍有 264px）。

**验证到什么程度**：7 条都通过了端到端模拟测试（`crates/gateway-control/tests/loopback_login.rs`，4 个用例：启动 → 真实 TCP 回调 → 换码 → 落账号；state 不匹配会被拒绝；平台拒绝会带原因上报；取消会释放端口）。**但这不等于真实平台验收**——按 `REQUIREMENTS.md` §4，这 7 条仍是「未完成真实验收」，因为我没有对应平台的账号。

### 2.2 参考项目里根本没有实现（11 个）

| 源 | 结论 | 证据 |
|---|---|---|
| `apk-yuanbao` | `yuanbao.tencent.com` 在 35 个参考目录里**零命中** | `hy_user`/`hy_token` 只存在于本仓库自己的代码里 |
| `apk-coze` | 参考目录里只有图标和小程序跳转预设 | **它确实是客户端反代**（见下方更正） |
| `apk-nano` / `apk-wps` | 只有 Cherry 的小程序跳转条目 | `aigw2` 自述 `chat_supported = false` |
| `joycode` | `joycode`/`api-ai.jd.com`/`ptKey` 零命中 | 签名常量只在本仓库 `aigw2` 里 |
| `apk-qwenwork` | 零命中 | 只能粘贴 JWT |
| `web-deepseek` | 参考实现只做 token 校验，不开登录流程 | `xiaoY233-Chat2API/.../deepseek.ts:56-67` |
| `web-monkeycode` / `-intl` | 密码登录有 go-cap 验证码，OAuth 有 SCaptcha + 短信 | `Agent2API/.../monkeycode/endpoints.rs:8-24` |
| `mimo` | 参考实现靠 **Electron 内嵌窗口**抓 Cookie | `xiaoY233-Chat2API/.../mimo.ts:34-41` |
| `apk-orcaterm` | 读桌面端 `data.bin`，无登录接口 | `Agent2API/.../orcaterm/credentials.rs:203-208` |
| `apk-autoclaw-intl` | 前置**阿里云验证码票据**必须浏览器端生成 | `Agent2API/.../autoclaw/oauth.rs:25-31` |

这 10 个里，有些（yuanbao、nano、wps、joycode、qwenwork）**连参考项目都没有**，我没有依据去实现登录——写出来就是编造。

### 2.2.1 关于 coze 的更正（我错过一次）

我一度把 `apk-coze` 移到 `official` 组，理由是它的 `login_url` 指向 `/open/oauth/pats`（PAT 申请页），于是断定「PAT = API Key，不是客户端反代」。**这是臆想，没有查证。**

查证后的事实（官方文档 + 实测，2026-11-22）：Coze 有**两条并行的对话链路，各一套凭据**。

| 链路 | 端点 | 凭据 | 实测 |
|---|---|---|---|
| 网页 / 桌面 / 移动端 App 自己 | `POST /api/conversation/chat` | 登录 Cookie | 无 Cookie → `{"code":700012006,"msg":"Login verification is invalid"}` |
| 开放平台 API | `POST api.coze.cn/v3/chat` | `Bearer` + PAT(`pat_`)/SAT/OAuth | 无令牌 → `4101 The token you entered is incorrect` |

Coze 客户端自己的对话就是第一条链路，**所以 `client` 组正确，已改回**。判据仍是 `REQUIREMENTS.md` §1.1：网关复刻的是谁的协议——某个通道要求平台自己客户端的登录态，它就是客户端反代，哪怕同一平台还开放了 API。

至于登录方式：Coze 官方文档确实列了设备码（Device Code Flow），但它签发的是**开放平台令牌**，与这条客户端会话链路用的 Cookie 不是一套凭据。所以这里保持 `manual` 是对的——放一个设备码按钮会签出一个聊天端点不认的令牌。

### 2.3 平台已停止或改变了登录方式（2 个）

| 源 | 实测结果 |
|---|---|
| `web-qwen` | `POST chat.qwen.ai/api/v1/oauth2/device/code` → **405**；`portal.qwen.ai` → 404。参考实现（2026 年）的端点已失效 |
| `apk-doubao` / `apk-kuku` | 扫码端点**可用**（实测拿到 CSRF 与「请使用抖音 APP 扫码」文案），但扫码必须由**真人用手机**完成，网关只能轮询。这类流程无法在无账号环境下验证到「扫码成功」 |

---

## 3. 需要你决定的一件事

`web-qwen` 和 `apk-doubao` / `apk-kuku` 这三条，技术上**可以**做成「网关出二维码 → 用户扫 → 网关轮询」，但：

- 我**没有可用账号**，无法验证到扫码成功，只能验证到「二维码生成成功」。
- 按项目规则（`REQUIREMENTS.md` §4「只有模拟测试、没有真实平台授权的来源，必须标注未完成真实验收」），这类实现必须标「未完成真实验收」。

如果你有这些平台的账号（豆包 / 库库 / Qwen），我可以做到真实扫码验证；没有账号时，我可以实现到「出码 + 轮询」，但会明确标注未验收。

---

## 4. 结论

35 个客户端反代源的凭据获取方式，最终分布应当是：

| 方式 | 数量 | 说明 |
|---|---|---|
| 自动（device / oauth / password / none） | **9** | 已实现并可验证的：cline、minimax、wb-gateway、wb-gateway-intl、apk-qoder、web-qoder、sub-kiro、apk-loomy、apk-metaso |
| loopback 回调（已实现，需网关与浏览器同机） | **7** | trae×2、accio×2、antigravity×2、lobster |
| 自定义协议 scheme（loopback 解决不了） | **1** | raccoon（`office-raccoon://`） |
| 需扫码（真人操作） | **2** | doubao、kuku |
| 平台无自动登录方式 / 参考项目也没有 | **11** | 见 §2.2 |
| 不属于本组 | **0** | —（coze 经查证属于本组，见 §2.2.1） |
| 平台端点已失效 | **1** | web-qwen |

**「一大半要手动」的真实原因**：9 个平台的回调地址被平台限定为 127.0.0.1，11 个平台参考项目里也没有实现。前者中的 7 个已于 2026-11-23 实现（网关临时绑本地端口，`loopback.rs`），剩余 1 个（raccoon）是自定义协议、loopback 无法解决，另 1 个不属于回调约束。

这份文件同时纠正了我此前的一个错误说法：我说过「7 个平台已验证」，实际是「7 个平台能开始登录」，其中只有 web-glm 一条走到过真实对话。

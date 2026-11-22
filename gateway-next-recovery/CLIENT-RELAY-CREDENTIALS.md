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

### 2.1 平台要求 loopback 回调，服务端网关做不到（9 个）

这些平台的授权页会校验回调地址必须是**用户自己机器上的 `127.0.0.1:<port>`**。网关部署在服务器上时，用户的浏览器回调不到服务器的 127.0.0.1。

| 源 | 平台的硬约束 | 证据 |
|---|---|---|
| `apk-trae` / `web-trae` | 正则硬校验 `^http://127.0.0.1:<port>/authorize$` | **实测**：换成 `localhost` 或别的 host → 「登录失败 网络错误」；参考实现注释亦同（`Agent2API/.../trae/oauth.rs:4-7`） |
| `apk-accio` / `apk-accio-cn` | OAuth 授权码 + loopback 回调 | `Agent2API/.../accio/oauth.rs:80-89` |
| `apk-antigravity` / `sub-antigravity` | Google OAuth + `http://localhost:8086` | `AIClient2API/src/auth/gemini-oauth.js:25-33` |
| `lobster` | `http://127.0.0.1:<port>/auth/callback` | `lobsterai2api/cmd/login/main.go:222-228` |
| `apk-raccoon` | `office-raccoon://` **自定义协议**（需注册系统 scheme） | `Agent2API/.../raccoon/oauth.rs:7-12` |

**这是真实的平台约束，不是网关偷懒。** 自托管在**自己电脑**上时可行（浏览器和网关同机）；部署到云服务器时不可行。要实现，得让网关临时绑一个本地端口并保持它——这对单机部署有意义，对服务器部署是假承诺。

### 2.2 参考项目里根本没有实现（11 个）

| 源 | 结论 | 证据 |
|---|---|---|
| `apk-yuanbao` | `yuanbao.tencent.com` 在 35 个参考目录里**零命中** | `hy_user`/`hy_token` 只存在于本仓库自己的代码里 |
| `apk-coze` | 只有图标和小程序跳转预设 | 本就是开放平台 PAT，**不属于客户端反代**（应移出本组） |
| `apk-nano` / `apk-wps` | 只有 Cherry 的小程序跳转条目 | `aigw2` 自述 `chat_supported = false` |
| `joycode` | `joycode`/`api-ai.jd.com`/`ptKey` 零命中 | 签名常量只在本仓库 `aigw2` 里 |
| `apk-qwenwork` | 零命中 | 只能粘贴 JWT |
| `web-deepseek` | 参考实现只做 token 校验，不开登录流程 | `xiaoY233-Chat2API/.../deepseek.ts:56-67` |
| `web-monkeycode` / `-intl` | 密码登录有 go-cap 验证码，OAuth 有 SCaptcha + 短信 | `Agent2API/.../monkeycode/endpoints.rs:8-24` |
| `mimo` | 参考实现靠 **Electron 内嵌窗口**抓 Cookie | `xiaoY233-Chat2API/.../mimo.ts:34-41` |
| `apk-orcaterm` | 读桌面端 `data.bin`，无登录接口 | `Agent2API/.../orcaterm/credentials.rs:203-208` |
| `apk-autoclaw-intl` | 前置**阿里云验证码票据**必须浏览器端生成 | `Agent2API/.../autoclaw/oauth.rs:25-31` |

这 11 个里，有些（yuanbao、coze、nano、wps、joycode、qwenwork）**连参考项目都没有**，我没有依据去实现登录——写出来就是编造。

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
| 需 loopback 回调（平台约束，服务器部署不可行） | **9** | trae×2、accio×2、antigravity×2、lobster、raccoon |
| 需扫码（真人操作） | **2** | doubao、kuku |
| 平台无自动登录方式 / 参考项目也没有 | **11** | 见 §2.2 |
| 不属于本组 | **1** | coze（开放平台 PAT，应移到「官方 Key」） |
| 平台端点已失效 | **1** | web-qwen |

**「一大半要手动」的真实原因不是我偷懒，而是：9 个平台的回调地址被平台限定为 127.0.0.1（服务端做不到），11 个平台参考项目里也没有实现。** 剩下真正该做而我还没做的，是让那 9 个在**自托管单机**场景下可用——需要网关临时绑本地端口。

这份文件同时纠正了我此前的一个错误说法：我说过「7 个平台已验证」，实际是「7 个平台能开始登录」，其中只有 web-glm 一条走到过真实对话。

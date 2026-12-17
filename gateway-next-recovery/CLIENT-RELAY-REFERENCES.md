# 客户端反代：每一源的参考实现对照

**这份文件回答一个问题：我们的 35 个客户端反代源，参考项目里是怎么做的。** 每一条都带文件路径和行号，可以复核。

> **范围说明**：这份文件只覆盖**本地** `../_refs/`（35 个顶层目录，其中 26 个是 git 仓库）与 `../legacy/cliproxy-src`。它**不是**对同类项目的完整调研——那些仓库是 2026-10 前后的快照，此后社区出现了规模大得多的项目（最大 59k 星）。完整调研见 **`NETWORK-RESEARCH-2026-11-22.md`**（50 组关键词、3,549 个仓库、139 个 2026 年在更新的相关项目、4 个深度阅读）。

---

## 0. 先说结论：上一轮我把「我们发错请求」当成了「平台拒绝」

用户装的是 WorkBuddy，界面报 `LOGIN_REFUSED_BY_PLATFORM`。我去查了参考实现，发现：

| 平台 | 我们发的 | 参考实现发的 | 结果 |
|---|---|---|---|
| WorkBuddy | `POST /v2/plugin/auth/state`（无 query、无 `X-No-*` 头） | `POST /v2/plugin/auth/state?platform=workbuddy` + 四个 `X-No-*: true` | 我们 400 `platform is empty`；参考 200 + `authUrl` |
| Cline | `POST api.cline.bot/api/v1/user_management/device_authorization`（JSON） | `POST api.workos.com/user_management/authorize/device`（form） | 我们 401「请用最新版 Cline」；参考 200 + `user_code` |
| MiniMax | `agent.minimax.cn/v1/device/authorize`（不存在） | `account.minimax.cn/oauth2/device/code`（form + PKCE） | 我们 400/HTML；参考 200 + `user_code` |
| Qoder | `api1.qoder.sh/api/v1/deviceToken/create`（不存在） | 无 create 请求，本地拼授权 URL，轮询 `openapi.qoder.sh/api/v1/deviceToken/poll` | 我们 404；参考 200 |

**上游没有拒绝任何一家。** 我据此写进目录和界面的「登录已被上游拒绝」是错的，已全部撤销。

### 真正的根因（三层，逐层掩盖）

1. **端点/参数错**（上表）。
2. **`device_login_request` 硬编码 `Content-Type: application/json`**，覆盖了调用方传入的 form 类型 → 表单参数以 JSON 发出 → 平台拒绝。
3. **`security::base_url` 拒绝带 query 的 URL**（它守的是聊天目的地，那里 query 可能改写凭据落点）。登录 URL 需要 `?platform=`，于是校验在**请求发出前**就返回 400，又被错误归因函数映射成「平台拒绝」——所以日志里一条上游响应都没有。

第 3 条是最隐蔽的：**一个 URL 校验失败，被我写成了对四个平台行为的判断。**

---

## 1. 自动登录可行的（参考实现已证）

| 源 | 参考实现 | 登录方式 | 我们现在的状态 |
|---|---|---|---|
| **cline** | `luawei1-cline2api/auth.go:18-19,131` | WorkOS 设备码，form post | ✅ 实测 200，返回 `user_code` |
| **minimax** | `Ebony-Vinyl-dsh-our-free-model/vendor/channel-pack/src/minimax-oauth.ts:203-224,242-301` | `account.minimax.cn/oauth2/device/code`，form + PKCE S256 | ✅ 实测 200 |
| **wb-gateway** | `Agent2API/.../core/login.rs:995`、`endpoints.rs:330-335` | `?platform=workbuddy` + 四个 `X-No-*` | ✅ 实测 200 + authUrl |
| **wb-gateway-intl** | 同上（`platform=workbuddy-ai`） | 同上 | ✅ 实测 200 |
| **apk-qoder** | `qoder2api-hub-main/qoder_accounts.py:3229-3310` | 本地 PKCE 授权 URL + 轮询 `openapi.qoder.sh` | ✅ 实测 200 + 授权 URL |
| **sub-kiro** | `justlovemaki-AIClient2API/src/auth/kiro-oauth.js:299-330` | AWS SSO OIDC：动态注册 client → 设备码（纯 HTTP，无浏览器） | ✅ 实测 200 + `user_code`，验证页 `view.awsapps.com` |
| **web-glm** | `Sark1tama-glm2api/src/glm2api/glm/auth.py:219-247` | 游客 token 全自动（`X-Sign` + 两个随机 hex 头） | ✅ **实测 authorized 并入库**（游客身份） |
| **web-qwen** | `justlovemaki-AIClient2API/src/auth/qwen-oauth.js:264-297` | `chat.qwen.ai/api/v1/oauth2/device/code`，form + PKCE | 未接（见 §4 说明：网页协议与设备码是两条链路） |
| **apk-antigravity / sub-antigravity** | `justlovemaki-AIClient2API/src/auth/gemini-oauth.js:25-33,343-368` | Google OAuth + loopback `:8086` | 未接 |
| **apk-accio / apk-accio-cn** | `Agent2API/.../providers/accio/oauth.rs:80-89,181-188` | OAuth 授权码 + PKCE | 未接 |
| **apk-raccoon** | `Agent2API/.../providers/raccoon/oauth.rs:96-113,202-205` | 授权码 + `office-raccoon://` 回调 | 未接 |
| **lobster** | `xinxinshuhao-create-lobsterai2api/cmd/login/main.go:222-272` | 授权码 + `127.0.0.1:<port>/auth/callback` | 未接 |
| **apk-loomy** | `Agent2API/.../providers/loomy/login.rs:4-14`；`Patrick130306-loomy2api/docs/PROTOCOL.md:105-119` | **密码登录（无验证码）**：取 RSA 公钥 + 服务端 nonce，加密后换会话 | ✅ 实测 200 + 公钥；假密码得 `220204 密码错误` → 网关报 `LOGIN_CREDENTIAL_REFUSED` |
| **apk-autoclaw** | `Agent2API/.../providers/autoclaw/login.rs:63-83` | 手机号 + 短信，`X-Auth-Sign` 签名 | 未接 |
| **sub-devin** | `legacy/cliproxy-src/internal/auth/devin/devin_auth.go:85-126` | PKCE + `/auth/cli/continue`，支持 headless（`cli_pkce_marker=1`） | 未接 |

## 2. 需要人介入但流程可代跑的

| 源 | 参考实现 | 卡在哪 |
|---|---|---|
| **apk-doubao** | `wangchuxiaoji-oss-doubao2api/doubao2api/qr_login.py:304-423` | 必须用豆包 App 扫码确认；纯 HTTP 四步可代跑 |
| **apk-kuku** | `kuku-cliproxy/passport.go:132-158,269-324`、`upstream.go:675-735` | 扫码或短信；`STOKEN` 是 httpOnly，抓不出来 |
| **apk-trae / web-trae** | `JeffHu0912-trae2api/internal/server/callback.go:28-51` | 回调强制 `127.0.0.1:<port>/authorize`；device-code 端点 404（作者已标注） |
| **apk-orcaterm** | `Agent2API/.../providers/orcaterm/credentials.rs:203-208` | 读桌面端 `data.bin`，无登录驱动 |
| **mimo** | `xiaoY233-Chat2API/src/main/oauth/adapters/mimo.ts:34-41` | 参考实现靠 Electron 内嵌窗口抓 Cookie |
| **web-monkeycode / -intl** | `Agent2API/.../providers/monkeycode/endpoints.rs:8-24` | 官方密码登录有 go-cap 验证码，OAuth 有 SCaptcha |
| **web-deepseek** | `xiaoY233-Chat2API/src/main/oauth/adapters/deepseek.ts:56-67` | 只做 token 校验，不开登录流程 |
| **apk-autoclaw-intl** | `Agent2API/.../providers/autoclaw/oauth.rs:25-31` | 前置阿里云验证码票据必须浏览器端生成 |
| **apk-qwenwork** | 参考仓库零命中 | 只能粘贴 JWT |

## 3. 参考项目里根本没有的（不能假装有）

| 源 | 说明 |
|---|---|
| **apk-yuanbao** | `yuanbao.tencent.com` 在 35 个参考目录里**零命中**；`hy_user`/`hy_token` 只存在于本仓库自己。`VincentZyu233-TecentHelp2Api` 打的是 `kf.qq.com` 且**完全免认证**，不是同一上游 |
| **apk-coze** | 参考项目里只有图标与「打开网页」的小程序预设，无协议实现 |
| **apk-nano** | 只有 Cherry 的小程序跳转条目；`aigw2` 自述 `chat_supported = false` |
| **apk-wps** | 同上 |
| **joycode** | `joycode` / `api-ai.jd.com` / `ptKey` 在 `_refs/` 零命中；签名常量只在本仓库的 `aigw2` 里 |
| **web-qoder** | 参考项目无「Qoder 网页版独立登录」实现；apk 那条设备码是唯一链路 |

## 4. 还没纳入的平台（参考项目已支持）

以下都在参考仓库源码里确实读到，而 `examples/providers/` 下没有对应目录：

| 平台 | 参考仓库 | 登录方式 | 上游 |
|---|---|---|---|
| CatPaw（美团） | `Agent2API/.../providers/catpaw/credentials.rs:4-16` | 读 `~/.meituan-catpaw/auth.json` | `ai.catpaw.meituan.com` |
| OfficeAce（华为云） | `Agent2API/.../providers/officeace/oauth.rs:1-21` | auth/state → PKCE + DPoP → 轮询 → STS | `agentarts.cn-southwest-2.myhuaweicloud.com` |
| iFlow（心流） | `AIClient2API/src/auth/iflow-oauth.js:17-34` | OAuth 授权码 | `apis.iflow.cn/v1` |
| Grok CLI | `AIClient2API/src/auth/grok-cli-oauth.js:18-25` | OIDC + PKCE，`127.0.0.1:56121` | `auth.x.ai` |
| Gemini CLI | `AIClient2API/src/auth/gemini-oauth.js:16-24` | Google OAuth，loopback `:8085` | `cloudcode-pa.googleapis.com` |
| CodeBuddy（国际） | `zhaoyuan020-codebuddy2api/src/codebuddy_api_client.py:182-207` | Bearer 轮换 | `www.codebuddy.ai` |
| K2Think | `xiaoyutx94-2api_python/app/providers/k2think_provider.py:25-45` | 免凭据 guest | `www.k2think.ai` |
| Qianwen 网页版 | `xiaoY233-Chat2API/.../adapters/qwen.ts:18-19` | Cookie `tongyi_sso_ticket` | `chat2-api.qianwen.com` |
| Kimi 网页版 | `xiaoY233-Chat2API/.../adapters/kimi.ts:18` | 手工 token/cookie | `www.kimi.com` |
| Z.ai 网页版 | `xiaoY233-Chat2API/.../adapters/zai.ts:17` | 手工 refresh_token | `chat.z.ai` |
| MiniMax 国际网页版 | `xiaoY233-Chat2API/.../adapters/minimax.ts:19` | 手工 JWT | `agent.minimaxi.com` |
| Perplexity 网页版 | `xiaoY233-Chat2API/.../adapters/perplexity.ts:19` | Cookie | `www.perplexity.ai` |
| TypeSafe / Jev | `Wei-Shaw-sub2api/.../pkg/typesafe/client.go:16-20` | API Key | `api.typesafe.ai` |
| Azure OpenAI / Vertex / ComfyUI / LM Studio / Ollama / oMLX / LiteLLM / New API / GPUStack | `CherryHQ-cherry-studio/packages/provider-registry/src/providers/*` | API Key 或免凭据 | 各自端点 |

**边界说明**（不要当成确认缺失）：
- `officeace` 的**插件**已存在（`examples/plugins/officeace/`），缺的是 provider 条目。
- `codebuddy.ai` 与现有的 `wb-gateway`（`copilot.tencent.com`）是不同域名。
- `minimax`/`zai`/`perplexity`/`kimi` 缺的是**网页/Cookie 反代**那条线，API 站版本已有。

---

## 5. 我们改了什么（本轮）

| 改动 | 文件 |
|---|---|
| `LoginParams` 增加 `body_encoding` / `auth_query` / `auth_headers` / `pkce` / `audience` | `crates/gateway-plugin-registry/src/providers.rs` |
| `LoginParams` 增加 `poll_method` / `poll_field` / `poll_nonce`（轮询的 GET 与字段名） | 同上 |
| `LoginParams` 增加 `register`（AWS 动态注册 client）、`signature`（GLM 签名） | 同上 |
| `LoginParams` 增加 `auth_body` / `camel_case_fields` / `authorize_hosts` / `token_from_start` | 同上 |
| `DevicePending` 增加 `status200_or_400_pending`、`status200_code_pending` | 同上、`crates/gateway-control/src/device_flow.rs` |
| 授权请求按 manifest 构造（query / form / JSON，PKCE challenge，签名头） | `crates/gateway-control/src/login.rs` |
| 轮询按 manifest 编码（form / JSON / GET+query，PKCE verifier，签名头） | 同上 |
| 支持**无 create 请求**的授权 URL 形态（Qoder） | 同上 |
| 支持**授权即凭据**（GLM 游客 token，`token_from_start`） | 同上 |
| `device_login_request` 不再硬编码 `Content-Type`，带 query 的 URL 只校验 origin | `crates/gateway-relay/src/lib.rs` |
| `device_login_poll` 支持 GET、尊重调用方 `Content-Type` | 同上 |
| 网关侧校验失败不再报「平台拒绝」，改用 `LOGIN_REQUEST_MALFORMED` | `crates/gateway-control/src/login.rs`、`web-src/src/i18n/errors.ts` |
| `random_hex()`：base64url 的随机串会含 `-`/`_`，GLM 拒收 | `crates/gateway-control/src/oauth.rs` |
| 撤销 `login_refused` 字段、徽章、测试与文案 | registry / AddSourceDrawer / types / i18n |
| cline / minimax / wb-gateway×2 / apk-qoder / sub-kiro / web-glm 的 `[login_params]` 按证据重写 | `examples/providers/*/provider.toml` |

## 6. 实测证据

```
cline            start=OK user_code=HRDX-HDDD      poll=pending clean
minimax          start=OK user_code=7CZ9-W62Q      poll=pending clean
wb-gateway       start=OK authUrl=…workbuddy…      poll=pending clean
wb-gateway-intl  start=OK authUrl=…workbuddy-ai…   poll=pending clean
apk-qoder        start=OK authorize_url=…          poll=pending clean
sub-kiro         start=OK user_code=KQJS-TTZM      poll=pending clean   验证页 view.awsapps.com
web-glm          start=OK                          poll=authorized     已入库 sub_6cc1f327…
apk-loomy        假密码 → LOGIN_CREDENTIAL_REFUSED（平台 220204 密码错误）
apk-antigravity  未验证：accounts.google.com 在本机返回 HTTP 000（被墙）
```

「五个平台各说各话」是这一部分最容易漏掉的东西——**「还在等」不是一种形状**：

| 平台 | 「还在等」的真实形状 | 传错时的样子 |
|---|---|---|
| cline | `400 {"error":"authorization_pending"}` | 折叠成 `Err` 后显示「login request failed」 |
| minimax | `400 {"error":"authorization_pending"}`，且**必须**带 `code_verifier` | 缺 verifier 是 `400 invalid_request`（另一种失败，不是等待） |
| wb-gateway(-intl) | `200 {"code":11217,"msg":"login ing..."}` | 状态码是 200，只看状态码会把「等待」当「成功」 |
| apk-qoder | `404 {"errorCode":"NotFound"}`，且必须是 `GET ?nonce=&verifier=` | POST 返回 401；裸 GET 返回 400 DeviceTokenNonceRequired |
| sub-kiro | `400 {"error":"authorization_pending"}` | 同 cline；但字段是 camelCase（`deviceCode`），且 client 必须动态注册 |
| web-glm | 不需要等待：授权响应就是凭据 | — |

对应实现：`DevicePending::Status200CodePending`、`LoginParams::{poll_method, poll_field, register, signature, token_from_start}`、`ProviderFlow::poll_nonce`。

`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；`ui-audit` 412×915 / 1440×900 PASS。

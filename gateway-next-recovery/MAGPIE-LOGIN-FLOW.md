# Magpie 登录流程整理与网关落点（Qoder 样板）

> 2026-12-01 · 依据 `magpie_docs/provider-plugins.md`、`magpie_docs/qoder_README.md`、
> `magpie_docs/qoder_index.mjs`（opencode-qoder-auth 0.2.84）与 `magpie_docs/plugin-runtime.md`。
> 本文先把参考项目的一整套流程消化清楚，再给出本网关的对应实现与缺口。不凭记忆写协议。

## 1. 参考项目的 ownership 模型

magpie 把「谁负责这个平台」分成两栏（provider-plugins.md §Ownership）：

| 操作 | 内置实现拥有 | 插件拥有 |
|---|---|---|
| 登录 / 续期 / 模型 | 内置 provider | 社区插件经 plugin host |
| 上游请求与翻译 | 内置 gateway adapter | 插件 `fetch` 经 host |
| 用量与上游错误 | 内置实现 | 插件，经 provider integration 暴露 |
| 迁移状态与最低版本 | magpie | magpie |

插件 owns 时，内置上游实现**不运行**；账号 `Account.Agent == "plugin"`，请求经
`Provider.Do → plugin.Fetch`，绕过内置 adapter。magpie 仍负责路由、协议转换、配额、
兼容调整、host、provider integration、迁移与 GUI。

**本网关的对应**：Provider 连接（`provider_connections`）拥有实现与凭据引用；
第一方实现走 `gateway-relay` 的原生 adapter（qoder 的 COSY 签名 + 信封 SSE），
包实现走隔离 host 的 `config`/`models`/`fetch`。路由/协议/配额/日志仍归核心。

## 2. 插件的 auth 契约（host.js 消费的形状）

`auth.methods[]`，每项：

```
{ type: "oauth" | "api", label, prompts?: [{type:"password"|"text", key, message, placeholder, validate}],
  authorize(inputs, {signal}) -> { url, instructions, method:"auto"|"code", opened?, callback(code?, {signal}) -> success|failed } }
```

- `authorize` 返回授权页 URL 与说明；`method:"auto"` 表示 host 自己轮询 `callback()`，
  不需要操作者粘贴 code；`"code"` 才粘贴。
- `callback` 返回 `{type:"success", access, refresh, expires, accountId, uid, email, name,
  machineId, deviceToken, deviceRefresh, ...}` 或 `{type:"failed", error}`。
- `auth.loader(getAuth)` 返回请求配置（baseURL、apiKey、自定义 fetch）。
- `auth.refresh(auth)` 在 `refreshLead` 内续期，返回新凭据字段；`signIn:"expired"` 标记账号需重登。
- `auth.single` / `keyless` / `import` / `cli` 为 magpie 扩展，OpenCode 忽略。

取消与超时：host 写 `abort`，`authorize/callback/apiKey` 可取消；插件自己的 fetch 带
sign-in signal，取消后写入的会话**不保存**。

## 3. Qoder 的完整登录链（qoder_index.mjs 实测形状）

### 3.1 设备登录（`deviceSignIn`）

1. 本地生成 PKCE：`verifier=b64url(randomBytes(64))`，`challenge=sha256(verifier)`，
   `nonce=randomUUID()`，`machineId=randomUUID()`。
2. 授权页（**无 redirect_uri**，CLI 也不带）：
   `{web}/device/selectAccounts?challenge&challenge_method=S256&nonce&machine_id&client_id`。
3. `callback()` 每 2s 轮询 `GET {openapi}/api/v1/deviceToken/poll?nonce&verifier&challenge_method=S256`，
   直到 200 且 `token` 非空；15 分钟超时。404 = 尚未授权。
4. **job token 交换**：`POST {openapi}/api/v1/me/jobToken`，Bearer=device token，body `{clientId}`。
   - 200 → `access=jr.token, refresh=jr.refresh_token, expires=expiresAt(jr)`。
   - deviceOnly（QwenWork）→ device token 即 chat token。
   - deviceChat 且 4xx（qoder.cn CLI）→ device token 即 chat token，按 device 续期。
5. `GET {openapi}/api/v1/userinfo`（Bearer device token）读 email/name/uid。
6. success 载荷带 `accountId=email||uid`、`machineId`、`deviceToken/deviceRefresh`、`uid`。

### 3.2 PAT 登录（`patSignIn`）

- prompts 一个 password 项，validate `pt-` 前缀。
- `POST {openapi}/api/v1/jobToken/exchange` body `{personal_token}` → job token 对。
- 400/401/403 → 「PAT 被拒绝」；userinfo 读 uid（必须非空）。
- success 与设备登录同形，`patAuth:true, pat` 保留以便 job refresh 失效后再交换。

### 3.3 续期（`refreshJob` / `auth.refresh`）

- `POST {openapi}/api/v1/jobToken/refresh` body `{refresh_token}`（**JSON，无 grant_type/client_id**）。
- 401/403 → `signIn:"expired"`，账号需重登；200 必须同时给 token+refresh_token（旧 refresh 一次性）。
- magpie 在 `refreshLead`(10min) 内主动续期；OpenCode 在请求前 5min 续期。
- 同一账号单飞；续期失败退避 30s→30min；`expires` 读取顺序 `expire_time/expires_at`→`expires_in`(ms)→1 天。

### 3.4 请求与模型

- chat：`POST {api}/algo/api/v2/service/pro/sse/agent_chat_generation`，COSY 头组签名
  （uid 来自 userinfo），body 为 baseprompt 模板 + 自定义 Base64；回复为信封 SSE。
- models：`GET {api}/algo/api/v2/model/list?Encode=1`，body `qoder_encode("{}")`，同样 COSY 签名；
  只列 free 的「free view」触发一次 job 续期再读。

## 4. 本网关已落地的对应实现

| 参考步骤 | 网关落点 | 状态 |
|---|---|---|
| 授权页 URL（PKCE+nonce+machine_id，无 redirect） | `login.rs begin_from_catalogue`（apk-qoder manifest） | ✅ 浏览器实测链接参数一致 |
| poll 404=等待 | `device_flow::Pending::Status404` | ✅ |
| job token 交换 | `LoginParams.job_token_endpoint` + `outcome_from` 交换 | ✅ 新增 |
| PAT 交换 | `LoginParams.pat_exchange_endpoint` + `begin_with_pat` + `methods[id=pat]` | ✅ 新增 |
| job refresh（JSON `{refresh_token}`） | `refresh_endpoint` 存入凭据 + `subscriptions` job_shape 分支 | ✅ 新增 |
| 账号绑定到连接 | `attach_account_to_connection`（login 成功后写 `credential_ref`） | ✅ 新增 |
| userinfo host 分离 | `run_qoder` 用 openapi host；catalog identity host | ✅ 修正 |
| COSY chat / 签名 catalogue | `gateway-relay adapters::qoder` + 连接 transport 用平台 plugin | ✅ |
| 登录 UI | Providers 页每条连接按 manifest methods 出「使用 Qoder 登录 / PAT 登录」，复用 LoginDrawer | ✅ 浏览器实测 |

## 5. 仍缺口（不假装完成）

- **真实验收**：设备登录需操作者在浏览器完成授权；PAT 需真实 `pt-` token。本轮只验证到
  「授权页链接正确、poll 等待、表单可达」，未拿到真实 job token，故不标「真实验收通过」。
- **包 B 型 fetch**：qoder 包的自定义 `fetch`（COSY in JS）未在隔离 host 执行；当前第一方
  adapter 承担请求。Node 依赖包仍需独立 Node sidecar 才能跑原包 fetch。
- **主动续期 keeper**：magpie 的 `KeepPluginsSignedIn` 空闲续期循环未移植；当前为请求前
  proactive refresh（60s 窗口）+ 401 重试续期。
- **usage/checkin**：插件用量与每日签到未接入（计划 G5）。

## 6. 验收命令

- `cargo test -p gateway-control --test provider_connections`（连接/选路）
- `cargo test -p gateway-plugin-registry --lib`（manifest 加载，含 apk-qoder methods）
- `cargo test -p gateway-control --test market`
- 前端 `npm --prefix web-src run test`
- 浏览器：Providers → Qoder 连接 → 「使用 Qoder 登录」见授权页链接；「PAT 登录」见单字段表单。
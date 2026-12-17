# opencode-qoder-auth 0.2.84 全量功能/接口矩阵 与网关落点

> 2026-12-01 · 逐行读完包源码（4649 行，`package/index.mjs`）后写成，不是凭 README 摘要。
> 宿主侧契约依据 `magpie_docs/magpie_providers.go`（Method 结构）与 `provider-plugins.md`。
> 本文回答用户的问题：「明明可以登录的有很多版本，为啥现在插件登录接口只有一个？」
> 答案：包导出 **5 个 provider × 共 9 个登录方法**，网关此前只接了 qoder 国际站的 2 个。
> 下表是全部事实；「网关落点」列写本次改动后的状态，未做的明确标 **未做**。

## 1. 包导出的 provider（= magpie 里 5 个可独立登录的供应商）

| export | provider id | 站点 | clientId（生产） | 备注 |
|---|---|---|---|---|
| `QoderAuthPlugin` | `qoder` | qoder.com / openapi.qoder.sh / api3.qoder.sh | `732aef47-9cf2-46a2-95fe-4cebb5d0d1fa` | 国际版；redirect 为空（CLI 1.1.75 实测） |
| `QoderCNAuthPlugin` | `qoder-cn` | qoder.cn / openapi.qoder.com.cn / gateway.qoder.com.cn | `e883ade2-e6e3-4d6d-adf7-f92ceff5fdcb` | 国内版；redirect 空；`deviceChat:true`（job 交换 4xx 时设备令牌直接当 chat 令牌）；带 VPC 规则 |
| `QoderTeamAuthPlugin` | `qoder-team` | qoder.com.cn（组织管理域）+ CN 同一组 openapi/gateway | 同 CN | 团队版；账号按 userinfo 的 organization 加 `(org)` 后缀，与同人的个人账号分开 |
| `QwenWorkAuthPlugin` | `qwenwork` | gateway.qwenwork.cn（web=openapi=api 同域） | `e883ade2-…`（同 CN） | `deviceOnly:true`（设备令牌即 chat 令牌，永不换 job）；`pat:false`；`checkin:false`；redirect `qwenwork-cn://`；refresh 带 `target:"c"`；Cosy 头族不同（见 §4） |
| `QwenWorkEnterpriseAuthPlugin` | `qwenwork-enterprise` | **用户输入的企业域名**（web=openapi=api 同域） | 同上 | 方法列表被 splice 替换成 1 个：输入企业域名 → 设备登录；`QWENWORK_ENT_DOMAIN` 可预置；无 redirect_uri（旗舰版拒绝） |

另有 `protocol = { makePlugin, deviceSignIn, openapi, siteOf }` 出口：同一协议可再造站点（网关不需要）。

## 2. 登录方法全矩阵（9 个）

| provider | method label（源码原文） | 类型 | prompts | 流程 |
|---|---|---|---|---|
| qoder | Sign in with Qoder | oauth | 无 | 设备码（PKCE，无 redirect） |
| qoder | Sign in with Qoder PAT | oauth | password `pat`（`pt-` 前缀校验） | `jobToken/exchange {personal_token}` |
| qoder-cn | Sign in with Qoder CN | oauth | 无 | 设备码；job 交换 4xx → 设备令牌直接 chat |
| qoder-cn | Sign in with Qoder CN PAT | oauth | password `pat` | 同上交换（CN 实测 200 + jt- 令牌） |
| qoder-cn | Sign in with Qoder CN Enterprise (VPC) | oauth | text `vpc`（实例名或 `<instance>.vpc.qoder.com.cn`） | `vpcSite`：web=`{n}.vpc.qoder.com.cn`，openapi=`{n}-openapi.vpc.…`，api=`{n}-gateway.vpc.…` → 设备码 |
| qoder-cn | Sign in with Qoder CN Enterprise dedicated domain (企业版专属域) | oauth | text `dedicated`（任意 https 域，如 `<corp>.rdc.aliyuncs.com`） | 先探 `GET {origin}/algo/api/v1/version`：404→Lingma 1.0（读 IDE 缓存，另一协议）；其他→openapi=`{首标签}-openapi.{余域}`，api=`-gateway`（探不通则用原域）；clientId 换 `f5a7f67c-11a8-491e-8b8e-a07f2d0df4b7` → 设备码 |
| qoder-team | Sign in with Qoder Teams | oauth | 无 | CN 设备码 + org 后缀 |
| qoder-team | Sign in with Qoder Teams PAT | oauth | password `pat` | CN 交换 |
| qoder-team | （VPC / dedicated 同 qoder-cn，`vpcDomain` 分支同样生效） | oauth | 同上 | 同上 |
| qwenwork | Sign in with QwenWork | oauth | 无 | 设备码，`redirect_uri=qwenwork-cn://`；**不换 job**；userinfo 走 account-context |
| qwenwork-enterprise | Sign in with QwenWork 企业版（输入企业域名） | oauth | text `domain`（企业域名校验：https、无路径/端口/IP/loopback） | 同域设备码，无 redirect |

宿主侧（magpie）对每个 provider 独立列出它的全部 methods（`Method{type,label,labels,placeholder,keyless,keyAsked}`），
GUI/CLI 按 provider × method 出登录入口；prompts 在发起前收集，答案作为 `authorize(inputs)` 的入参。
**网关必须同样按 provider × method 全量出入口，而不是每包挑一个。**

## 3. HTTP 接口全集（openapi 域，除注明外）

| 接口 | 方法/形状 | 用途 |
|---|---|---|
| `{web}/device/selectAccounts?challenge&challenge_method=S256&nonce&machine_id&client_id[&redirect_uri]` | 浏览器打开 | 授权页（非 RFC8628；无 user_code） |
| `/api/v1/deviceToken/poll?nonce&verifier&challenge_method=S256` | GET；404=等待；200 `{token,refresh_token,user_id,expires_at|expires_in}` | 轮询设备令牌（2s 间隔，15min 超时） |
| `/api/v1/me/jobToken` | POST JSON `{clientId}`，Bearer=设备令牌 | 换 job 令牌 `{token,refresh_token,expire_time|expires_in}`；deviceOnly 站点跳过；deviceChat 站点 4xx 回退设备令牌 |
| `/api/v1/jobToken/exchange` | POST JSON `{personal_token}` | PAT → job 令牌对；400/401/403=PAT 被拒 |
| `/api/v1/jobToken/refresh` | POST JSON `{refresh_token}`（无 grant_type） | job 续期；refresh 一次性，401/403=需重登 |
| `/api/v1/deviceToken/refresh` | POST JSON `{refresh_token[,target:"c"|"biz",team_id][,client_id,redirect_uri]}` | 设备令牌续期（QwenWork target:"c"；biz 身份带 team_id；仅当站点同时有 clientId+redirect 才附带） |
| `/api/v1/userinfo` | GET Bearer=设备令牌 | qoder/qoder-cn/team 身份（uid/email/name/organization） |
| `/api/v1/adapter/user/account-context?include=user,plan,quota[,page,data_sharing]` | GET Bearer | QwenWork 身份+用量（normalizeUser 取 `.data.user`） |
| `/api/v1/adapter/user/wallets` | GET Bearer | QwenWork 公有云钱包 |
| `{api}/algo/api/v2/model/list?Encode=1` | GET + COSY 签名 + qoder_encode("{}") body | 模型清单（freeView 时重登一次再读） |
| `{api}/algo/api/v2/service/pro/sse/agent_chat_generation` | POST COSY 签名 + 自定义 Base64 body；信封 SSE | 对话 |
| `{web}/me/campaigns` 等 | 桌面身份头 | 每日签到（QwenWork 无） |
| `{dedicated}/algo/api/v1/version` | GET UA:Qoder | 专属域探测：404=Lingma 1.0 |

## 4. QwenWork 的 Cosy 头族差异（相对 qoder）

`cosyVersion 1.1.59`（qoder 1.1.64）、`Cosy-ClientType "6"`（qoder "10"/网关现 "5"）、
`Cosy-Business-Product qoder_work`、`Cosy-Scene qwork`、`businessModelKey:false`（body 不带 model_key）、
RSA 公钥与 Qoder **同一把**（已比对逐字节相同）、userinfo 换 account-context、uid 必须非空否则登录失败。
chat body 的 business 段 `product:"qoder_work", version:"1.1.59"`，无 `model_key`。

## 5. 账号身份与路由（siteOf）

凭据上保存 `vpc`（实例名）/`enterpriseHost`（企业域名）/`dedicated`（专属域）；每次请求按它重建站点：
- `enterpriseHost` → web=openapi/api 全部 `https://{host}`，redirect 清空；
- `vpc` → `{n}.vpc.qoder.com.cn` / `{n}-openapi.…` / `{n}-gateway.…`；
- `dedicated` → 首标签加 `-openapi`/`-gateway` 后缀。
**网关对应**：登录时把解析出的 chat/openapi 主机与 uid 存进凭据（新增 `chat_host`/`identity_host`/`uid` 字段），
`run_qoder` 与模型同步按账号主机走，不再写死 `openapi.qoder.sh`。

## 6. 网关落点（本次改动）

| 能力 | 状态 |
|---|---|
| qoder 设备 + PAT | 已有（clientId 本次修正为 CLI 生产值 732aef47） |
| qoder-cn 设备 + PAT + job 4xx 回退设备令牌 | **本次接入**（clientId 修正 e883ade2；去掉旧 redirect qoder-work-cn://，插件实测 CLI 不带） |
| qoder-cn VPC 实例登录 | **本次接入**（prompt 收实例名，后端按规则建三主机） |
| qoder-cn 专属域登录 | **本次接入**（prompt 收域名；探测 404=Lingma 1.0 → 明确报错不假装支持；-openapi/-gateway 规则） |
| qoder-team 设备 + PAT（+VPC/专属域） | **本次接入**（新 spec，org 后缀账号名） |
| qwenwork 公有云设备登录 | **本次接入**（deviceOnly、target:"c" 续期、account-context 身份、Cosy 头族差异） |
| qwenwork-enterprise 域名登录 | **本次接入**（prompt 收企业域名，同域三主机） |
| 插件行/市场卡按 provider×method 全量出登录按钮 | **本次接入**（实测 8 按钮：注册表声明 4 provider；qoder-team 源码有导出但上游注册表未列为独立登录，作为目录平台仍可新建连接+登录） |
| 每账号主机路由（chat/identity 不写死） | **本次接入** |
| Lingma 1.0 专属域（读 IDE 缓存） | **未做**：需要读本机 Qoder IDE 凭据缓存，属另一协议；探测到 404 时明确报 `LOGIN_LINGMA_UNSUPPORTED` |
| 签到 / 用量卡 / freeView 重登 / 并发闸门 | **未做**（G5 计划；矩阵在此备案） |
| 真实平台验收 | **未完成**：以上全部为模拟测试 + 参考项目实测结论移植；无真实账号授权证据（用户无 Qoder 账号），按 REQUIREMENTS 第 10 条标注 |

## 7. 判据备忘

- 401/403 出现在 job/device refresh = 凭据失效需重登；出现在 poll = 参数错，不是平台拒绝。
- CN 的 job 交换 4xx 是**正常分支**（CLI 从不换 job），不是错误。
- QwenWork 登录成功但 uid 为空 = 失败（签名需要 uid）。
- 设备令牌过期读取顺序 `expires_at`(日期) → `expires_in`(秒) → 1 天；job 令牌 `expire_time/expires_at`(ms) → `expires_in`(ms) → 1 天。

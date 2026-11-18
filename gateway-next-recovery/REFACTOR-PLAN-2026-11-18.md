# 整改计划 · 2026-11-18（第二版，多项目实证后重写）

> ## ⚠️ 本文件已作废
>
> 由 **`REMEDIATION-2026-11-18.md`** 取代。该文件遍历了本地 **28 份文档 + 代码实测**，并解决了 8 处跨文档冲突；本文件只覆盖其中一部分，且缺少冲突裁决。
>
> **不要按本文件执行。**


> ## ⚠️ 本文件已作废，被 `PLAN-2026-11-18.md` 取代
>
> 第三稿（`PLAN-2026-11-18.md`）在本稿基础上补齐了：可执行的契约 TOML 结构、15 个代表来源的精确清单、五个阶段（新增"阶段 E 迁移剩余"）、每阶段的验收命令与完成定义、13 个散落来源的逐个归属、以及被实测纠正的 `minimax` id。
>
> **后续改动一律以 `PLAN-2026-11-18.md` 为准。** 本文件保留仅作决策留档（尤其是 §7 的推翻记录与 §1 的项目取用表），不要按它执行。

> **第一版的问题**：只参考了 `aigw2` 一个项目就下结论。操作员指出后，我读了 `_refs/` 下 **44 个参考项目**目录、其中 **26 个有代码级解析**（`_refs/_参考项目全量解析-2026-10-19` 3523 行 + `_refs/_功能与UI全量梳理-2026-11-14` 219 行），本版据此重写。
>
> 第一版有 **3 处结论被推翻**，见 §7。

---

## 一、从哪几个项目取哪一条（先给依据，再谈方案）

| 决策点 | 采纳自 | 它的原话/做法 | 为什么选它 |
|---|---|---|---|
| **来源分组的判定规则** | `Ebony-Vinyl-dsh-our-free-model`（registry.json，75 家） | 每家 provider 标注 `free \| free-tier \| apikey \| oauth \| local`，**分类写在数据里**；并明确「OAuth/ADC 提供商标注『不可驱动』」 | 唯一把"分类"和"能不能自动登录"分成两个字段的项目，本仓库现在缺的正是后者 |
| **登录方式的分栏** | `aigw2` Sources.tsx:141-146 | 四栏：`one_click`（读本机客户端）/ `qr`（扫码）/ `device`（设备码或跳转）/ `oauth`（跳转回调） | 已有 159 个来源跑通，且按"用户要做什么动作"分，不是按协议分 |
| **账号页只做治理** | `CPA-Manager-Plus` `/accounts` | `auth_index` 稳定索引；**三种账号状态**（手动禁用/冷却/巡检故障禁用）；**账号处理队列**（登录失效、上游封禁走人工队列，不走配额冷却）；**证据合并**（配额查询/巡检/响应头/失败摘要按时间合并，新证据淘汰旧证据） | 本仓库账号页现在又建源又授权，职责混了；这个项目的账号页是纯治理面 |
| **授权入口和账号管理分页** | `CPA-Manager-Plus` | 「OAuth 登录」是**独立一页**（各厂商授权入口 + Device Flow 输入），「凭证管理」另一页 | 正是操作员说的"上游源要登录按钮、订阅账号别重复" |
| **一键/扫码/设备码三种入口并列** | `CliRelay`（kittors，1k★） | 引导式添加账号：**浏览器 / 设备码 / 批量导入三入口**；批量凭据导入带单条重试 + 风险提示 | 批量导入是 159 个来源的实际需要 |
| **能力探测降级** | `CliRelay` | 面板/后端版本解耦：新版面板发到老后端**不报错只隐藏** | 分类字段是新增契约，老数据必须能平稳降级 |
| **分组折叠的持久化与搜索** | `aigw2` Sources.tsx:88-113 | `collapsed` 只记用户手动改过的组（localStorage）；没动过跟默认走；**搜索/筛选时强制全展开** | 已验证；注释原话「用户在找东西，折叠是障碍」 |
| **登录抽屉三分支** | `aigw2` | 详情栏三分支登录抽屉（QR / 设备码 / 跳转）+「登录一句话」+ notes 折叠 | 与本仓库现有 `PlatformLoginPanel` 的路子一致，可扩展 |
| **凭据测试结果随行持久** | `gpt-load`（tbphp，7.2k★） | 单条/批量测试**复用同一对话框**，结果回填行内、**重排不丢** | 本仓库"检测端点"是一次性的，刷新就没了 |
| **空状态即上手引导** | `gpt-load` | 三步上手写进空状态 | 本仓库空状态只有一句"没有上游" |
| **失败按渠道/模型拆解** | `CliRelay` monitor | 按渠道、按模型 breakdown，失败数红徽标 | 本仓库用量页只有平台榜 |
| **未初始化跳 setup** | `new-api`（51.9k★） | 未初始化自动跳 setup 向导（库→管理员→usage mode，onBlur 分步校验） | 本仓库已有管理员登录，但缺首次配置引导 |
| **不采纳** | — | 多租户/RBAC/计费/支付（`sub2api`/`new-api`/`CliRelay`）、C 端会话（`cherry-studio`）、traces span 树（`axonhub`）、chaos 故障注入（`OmniRoute`） | 单管理员自托管，无对应场景。`_功能与UI全量梳理` 已判过一轮"明确不做"，本版沿用 |

---

## 二、来源分类：字段设计（这是地基）

### 2.1 需要**两个**字段，不是一个

第一版计划只设计了 `group`（来源类型）。读 `dsh-our-free-model` 的 `registry.json` 才发现少了第二个维度：

| 字段 | 说明 | 取值 |
|---|---|---|
| `group` | 来源类型（凭据从哪来） | `custom` / `official` / `sub` / `client` / `free` |
| `login` | **能不能由网关代你登录** | `one_click` / `qr` / `device` / `oauth` / `manual` / `none` |

**为什么必须分开**：`CPA-Manager-Plus` 把做不到的登录明确标成「不可驱动」而不是隐藏；`dsh-our-free-model` 则是列出来但标注「不可驱动」。两者都在说同一件事——**"有这个来源"和"网关能替你登录"是两件事**。本仓库现在把两者混在 `plugin_id` 里，所以界面上既看不出分类，也看不出哪些能登录。

`manual` = 只能手工粘贴凭据（如 `apk-nano` 这类无 `login_url` 的 Cookie 源）；`none` = 免凭据。

### 2.2 分组口径：五组，不做三组

第一版我建议"三组 + free 并入 official"。**推翻**，理由：

- `free-*` 有 17 个（公益中转聚合），它们的特征是「有 Key 但白送」或「完全免 Key」，与官方付费 Key 的运维语义不同（前者随时可能关停，后者稳定）
- `aigw2` 实测用了 5 组且已跑通 159 个来源
- `dsh-our-free-model` 的 registry 也把 `free` 与 `free-tier` 单列

| 组 | 含义 | 判定（按优先级） | 实测数量 |
|---|---|---|---|
| `custom` | 用户自填 | 无匹配 | — |
| `official` | 官方 API Key 直连 | 自报 group > `api-*` 前缀 | 88 |
| `sub` | 订阅反代（OAuth 授权后反代） | 自报 group > `sub-*` 前缀 | 14 |
| `client` | 客户端/网页版凭据 | 自报 group > `apk-*`/`web-*`/`wb-*` 前缀 > 散落名单 | 27 |
| `free` | 公益站/免费车道 | 自报 group > `free-*` 前缀 > 点名（`anon-*`、`kilo`、`pollinations`） | 17 |

**判定必须放后端**（`ProviderSpec.group`），前端只展示。`aigw2` 注释已写明理由：「只看前缀会归错组（文件名习惯≠契约），也不能按 auth 判（api_key 同时被开放平台/客户端凭据源/60 多个公益站使用）」。

### 2.3 `login` 的判定依据（每个都要有一手来源）

从解析文档里逐项核对过：

| `login` | 依据 | 代表来源 |
|---|---|---|
| `one_click` | 本机客户端已登录，读本地凭据库 | ZCode 桌面端（`ops120-zcode2api` 直接复用 `~/.zcode` 凭据库） |
| `qr` | 上游提供二维码接口 | 豆包（`/passport/web/check_qrconnect` 返回裸 base64 PNG）、Loomy（微信 `qrconnect`）、库库（三登录含二维码） |
| `device` | RFC 8628 设备码或同构轮询 | Cline（WorkOS `/user_management/device_authorization`）、Qoder（`/api/v1/deviceToken/poll`，404=继续）、MiniMax（400+`authorization_pending`）、Copilot、WorkBuddy（`POST /v2/plugin/auth/state` → 轮询 `token?state=`） |
| `oauth` | 标准授权码回调 | Codex、Claude、Antigravity、Kimi、xAI、Devin（CPA 支持的 8 个） |
| `manual` | 有 `login_url` 但需用户自己 F12 取凭据 | `apk-metaso`、`apk-wps`、`mimo` 等 Cookie 型 |
| `none` | 免凭据 | `anon-ovh`、`anon-zen`、`kilo`、`pollinations` |

**关键实测结论**（来自解析文档，直接影响实现）：
- **Qoder**：`404` 表示继续等，不是错误
- **MiniMax**：`400 + error=authorization_pending` 表示继续等，**与 Cline 的 200 轮询语义相反**
- **Cline**：`authorization_pending` / `slow_down` 继续
- **WorkBuddy**：轮询期间必须带 `X-No-Authorization` / `X-No-User-Id` / `X-No-Enterprise-Id` / `X-No-Department-Info` 四个抑制头，否则被判未授权；且该轮询**不需要任何 cookie，只认 URL 里的 state**
- **Loomy**：微信扫码的 `redirect_uri` 必须是官方 `https://loomy.xunfei.cn/oauth/wechat/callback`，换成本地地址会得到 872 字节的 `redirect_uri` 参数错误页
- **Trae**：回调是**token 直传**（`?refreshToken=...&userInfo=...&userJwt=...`），不是 `?code=` 授权码交换
- **xAI**：device 流程的 consent 页内嵌一次性 `consent_token`（ES256 JWT，`dc` claim 必须等于 `device_code`），approve 必须回传，否则 403

→ 这说明**「设备码」不是一个统一流程**，至少 4 种变体。实现时不能写一个通用轮询器就以为覆盖了。

---

## 三、四个阶段（每阶段独立验收）

### 阶段 1：Provider 契约（地基）

**新增** `examples/providers/*.toml`，从 `aigw2/providers` 的 159 个迁移，逐条核对：
```toml
id = "sub-codex"
name = "OpenAI Codex"
group = "sub"          # 来源类型
login = "oauth"        # 网关能否代为登录
base_url = "https://api.openai.com/v1"
login_url = "https://chatgpt.com/auth/login"
models = [...]         # 静态兜底清单
models_policy = "live"
```

**`sources` 表只增列**：加 `provider_id`、`group`、`login`。旧行按 `plugin_id` 反查最匹配 provider，查不到归 `custom`（`REQUIREMENTS.md`：不改写已执行的迁移）。

**验收**：能列出 159 个来源并按组统计；每条的 `group`/`login` 可读；旧数据不丢。

### 阶段 2：上游源页重构

**结构**（对齐 `aigw2` + `CPA-Manager-Plus`）：

- **四个 KPI**：平台总数 / 已接入账号 / 可自动登录数 / 近 24h 有问题
- **分组折叠**：五组，每组标题写明含义 + 计数；折叠状态存 localStorage；**搜索强制全展开**
- **每组内来源卡片带登录按钮**，按 `login` 字段：

| `login` | 按钮文案 | 点击后 |
|---|---|---|
| `one_click` | 一键导入 | 读本机凭据库，成功即入池 |
| `qr` | 扫码登录 | 显示二维码（`<img>` base64），轮询扫码结果 |
| `device` | 设备授权 | 显示 `user_code` + 授权链接，按该平台的轮询语义取 token |
| `oauth` | 跳转授权 | 打开授权页，回调换 token |
| `manual` | 填凭据 | 展开表单，手贴 Cookie/Token |
| `none` | （无按钮） | 标注「免凭据」 |

**回调能力必须真测**：每类登录至少一个模拟上游集成测试。现有 `platform-login-integration.mjs` 只覆盖 WorkBuddy 与 Cline 两个 `device` 变体，需补 `qr`/`oauth`/`one_click`，以及 Qoder 的 404-继续、MiniMax 的 400-继续、WorkBuddy 的四个抑制头、Loomy 的 redirect_uri 固定值。

**空状态改成上手引导**（采纳 `gpt-load`）：没有来源时直接列出「最快的三条路」并给按钮。

### 阶段 3：插件页回归协议视角

**现在的问题**（操作员原话）：「你又放了接入源进去，不是和上游源重复了吗？」

**改法**：
- 插件页只回答「网关支持哪些协议实现」：路径、凭据放置、能力声明、契约版本、`adapter_kind`
- **不再按来源逐条列卡片**；条目数从 39 降到协议实现数（20 内置 + 少数声明式）
- 顶部说明与上游源页的区别
- 采纳 `CliRelay` 的**能力探测降级**：老 manifest 缺 `group`/`login` 时不报错，只隐藏对应标签

**验收**：两页的条目集合不重叠；插件页不出现任何具体平台名。

### 阶段 4：账号页只做治理

**现在的问题**：「订阅账号界面，又是和接入源相关的，又是很多的重复」

**改法**（对齐 `CPA-Manager-Plus` `/accounts`）：

- 改名「凭据与授权」，**移除"添加账号"表单**——授权入口在上游源页
- 只做四件事：**续期 / 失效告警 / 关联了哪几个源 / 删除（告知影响面）**
- **三种状态分开**（这是本仓库完全没有的）：`手动禁用`（用户可逆，自动流程不覆盖）、`冷却中`（配额恢复后自动启用）、`需重新授权`（走人工队列）
- **证据合并**：同一账号的巡检结果、成功响应头、失败摘要按时间合并展示，新证据淘汰旧的

**验收**：从上游源页授权 → 账号页出现该账号 → 该源可用；删账号时明确列出会影响哪几个源。

---

## 四、工作量与顺序

| 阶段 | 内容 | 依赖 | 规模 | 能否独立看到效果 |
|---|---|---|---|---|
| 1 | Provider 契约 + 159 条迁移 | 无 | 大 | 能（列表与分类立刻可见） |
| 3 | 插件页去来源化 | 1 | 中 | **能，且立刻消除"两页重复"的困惑** |
| 2 | 分组折叠 + 六种登录 + 回调测试 | 1 | 大 | 能（登录按钮） |
| 4 | 账号页职责拆分 | 2 | 中 | 能 |

**建议：1 → 3 → 2 → 4**。先做 1+3，两页职责立刻分清，且不依赖登录实现；登录（阶段 2）是最大工作量，其中 `qr` 与本仓库**零基础**。

---

## 五、明确不做（沿用 `_功能与UI全量梳理` 的适用性否决）

多租户 / RBAC / 计费 / 支付 · C 端会话与知识库 · traces span 树 · chaos 故障注入 · encrypt 式脱敏 · 受控浏览器收割 Cookie（解析文档也注明 v2 不做） · WebLogin 助手模式（依赖桌面端）

**另外不伪造**：没有一手来源的登录流程标注「待资料确认」，不猜协议。

---

## 六、需要你定的两件事

1. **159 个来源**：全部迁过来，还是先迁每组 3–5 个代表把流程跑通？（我倾向后者：契约缺口会在头几个来源就暴露，改起来比 159 条都迁完再改便宜）
2. **登录实现的优先级**：`device` 有基础（WorkBuddy/Cline 已通），`manual` 已有（粘贴框），**`qr` 与 `oauth` 是纯新增**。先做哪个？
   - 若你最常用的是豆包/库库/元宝这类 → `qr` 优先
   - 若你最常用的是 Codex/Claude 订阅 → `oauth` 优先

---

## 七、第一版计划被推翻的地方（留档，防我下次重犯）

| 第一版结论 | 推翻依据 | 修正 |
|---|---|---|
| 只设计了 `group` 一个字段 | `dsh-our-free-model` registry 与 `CPA-Manager-Plus` 都把"能不能代登录"单列 | 增加 `login` 字段（§2.1） |
| 三组（free 并入 official） | `aigw2` 实测 5 组跑通 159 源；`free-*` 运维语义与付费 Key 不同 | 五组（§2.2） |
| 「设备码」当作一种统一流程 | 解析文档实测：Qoder 404=继续、MiniMax 400=继续、WorkBuddy 需四抑制头、Loomy redirect_uri 固定、Trae 是 token 直传、xAI 需 consent_token | 至少 4 种变体，逐个实现并测试（§2.3） |
| 未考虑老数据降级 | `CliRelay` 的能力探测降级 | 阶段 3 增加降级要求 |

---

## 附：本计划的依据清单

**参考项目数据**（`C:/Users/liang.zhao/Downloads/网关项目/_refs/`，44 个目录 / 26 个代码级解析）：
- `_参考项目全量解析-2026-10-19.完整版含密钥.md` 3523 行 —— 逐项目认证/登录/号池/错误分类代码级细节
- `_功能与UI全量梳理-2026-11-14.md` 219 行 —— 功能与 UI 覆盖矩阵、采纳排序、明确不做清单

**本项目现状**（实测）：
- `aigw2/providers/*.toml`：159 个来源，`auth` 分布 `api_key` 138 / `cookie` 11 / `qr_scan` 3 / `o_auth_device` 3 / `anon` 4，**149 个带 `login_url`**
- 本仓库：39 个 manifest 全部 `category = "chat"`；`platform-login-integration.mjs` 只覆盖 2 个设备码平台

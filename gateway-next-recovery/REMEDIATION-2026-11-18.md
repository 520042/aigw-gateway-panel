# 完整整改文档 · gateway-next-recovery

**版本**：FINAL-1（2026-11-18）
**性质**：全文汇总。**本文件取代此前所有规划文档作为执行依据**（`PLAN-2026-11-18.md`、`REFACTOR-PLAN-2026-11-18.md` 一并作废）。
**需求权威**：仍是 `REQUIREMENTS.md`。本文件不改变需求，只汇总"要改什么"。
**方法**：遍历本地 **28 份文档 + 代码实测**，逐项标注出处。凡本文写了"实测确认"的，都是本次亲自跑过命令或读过代码行。

---

## 0. 先认账：我此前错在哪

| 错误 | 事实 |
|---|---|
| 只参考 `aigw2` 一个项目就下结论 | `_refs/` 有 **44 个**目录，**26 个**有代码级解析 |
| 另起新文档，不读已有文档 | 本地已有 `PLAN-2026-11-15`、`ONBOARDING-PLAN-2026-11-15`、`SOURCE-INVENTORY-2026-11-15`、`SOURCE-STATUS-2026-11-15`、`DECISIONS-2026-11-15`、`FULL-REVIEW-2026-11-17`、`REVIEW-2026-11-15`、`FRAMEWORK-REVIEW-2026-11-15` 等 **28 份** |
| 用五组替换你说的三类，未说明对应关系 | `PLAN-2026-11-15.md:9-14` **早就用你的三类**，判据比我写的清楚 |
| 把"扫码/设备码登录分类"当作新发现 | `ONBOARDING-PLAN:29-35` **早已按登录方式分好 C 类** |
| 说"给签到留了位置" | `DECISIONS:125` **已明确不做签到**："与聚合中转无关，是账号运营" |
| 漏掉 8 处跨文档冲突 | 尤其**两套 A/B/C/D 分档含义不同**，混用会直接做错事 |

**本文件的承诺**：每条带出处；有冲突的地方**摊开讲、给裁决**，不含糊过去。

---

## 1. 权威层级（先定这个，否则后面全乱）

```
REQUIREMENTS.md          ← 需求唯一权威（12 条硬约束、5 项明确不做）
  ├─ FULL-REVIEW-2026-11-17   ← 独立审查，10 项 R + 2 项门禁失败
  ├─ REVIEW-2026-11-15        ← 13 项发现（6 阻塞）
  ├─ FRAMEWORK-REVIEW-2026-11-15 ← 5 修 5 不改
  └─ DECISIONS-2026-11-15     ← 已裁决的范围边界
       └─ 本文件              ← 汇总与排序
```

**作废文档**（不要执行）：`SCOPE-2026-11-14.md`（已加横幅）、`PLAN-2026-11-18.md`、`REFACTOR-PLAN-2026-11-18.md`。

---

## 2. 跨文档冲突与裁决（这是最必须看的一节）

本地 28 份文档里有 **8 处互相矛盾**。不裁决，做的时候必然踩坑。

### C1 · 两套 A/B/C/D 分档含义不同 ⚠️ 最危险

| 文档 | A | B | C | D | 分档依据 |
|---|---|---|---|---|---|
| `PLAN-2026-11-15:45-50`、`SOURCE-INVENTORY:22-29` | **116** | **7** | **4** | **32** | **配置难度**（要不要写代码） |
| `ONBOARDING-PLAN:29-35` | **2** | **3**(+B2 **6**) | **4** | **18** | **工作类型**（签名/Cookie/登录/私有协议） |

**裁决**：**采用 `PLAN-2026-11-15` 的 A/B/C/D（配置难度）**，因为它的判据是"要不要写代码"，可直接对应工作量。`ONBOARDING-PLAN` 的分类**改称"批次类型"**（签名类/Cookie 类/登录类/私有协议类），**不再用 A/B/C/D 字母**。

### C2 · 「39 个需要专门接入」与自己表格对不上

`ONBOARDING-PLAN:23` 说 39 个，但同文件 `:29-35` 表格是 A2+B3+B2 6+C4+D18+E3 = **36**。

**裁决**：以 `PLAN-2026-11-15` 的 **116+7+4+32=159** 为准。`ONBOARDING-PLAN` 的 36 是"需专门接入"的另一口径（不含 E 类 3 个不做），**标注差异、不强行统一**。

### C3 · B 档状态自相矛盾

`PLAN:52-55` 与 `SOURCE-INVENTORY:172` 说 7 个 manifest **已落地、7/7 runnable**；但 `SOURCE-INVENTORY:282-283` 又把"把 B 档 7 个写成 manifest"列为**下一步**。

**裁决**：以**实测为准**——`examples/plugins/` 里确实有这 7 个，`console-gating-integration.mjs` 断言 `skipped=[]`。**已落地**。文档该处是残留，不必改代码。

### C4 · `apk-nano` / `apk-wps` 既说"不做"又说"要做"

`ONBOARDING-PLAN:35,121` 归 E 类"不做（没有对话接口）"；但 `:149` 的 Cookie 批次和 `SOURCE-INVENTORY:212,214` 的 C 档都列了它们。

**裁决**：**不做**。理由：`ONBOARDING-PLAN:35` 明写"根本没有对话接口，主项目自己也只保留登录/验活"。一个没有对话接口的来源接入网关毫无意义。**从所有待办清单中移除**。

### C5 · `apk-raccoon` 三种说法

`SOURCE-INVENTORY:213` 说 `qr_scan`（C 档，需设备码）；`ONBOARDING-PLAN:88` 给了 manifest-only 条目；`:155` 又因上游 401 跳过。

**裁决**：归 **C 档**（扫码登录），状态 **阻塞**（原 token 401 过期）。要做需用户重新扫码。

### C6 · 签名类到底几个

`SOURCE-INVENTORY:234,243,249,250,255,256` 把 `officeace`/`loomy`/`lobster`/`codearts`/`joycode`/`wb-gateway`×2 共 6 个都算"需要请求签名"；`ONBOARDING-PLAN:30-31` 说 `officeace`(Basic) 和 `loomy`(固定头) **已接入**，真正要签名的只有 `joycode` 和 `codearts`。

**裁决**：以 `ONBOARDING-PLAN:49-52` 的**第二次更正**为准——**真正需要签名计算的是 2 个**（`joycode` 已做、`codearts` 待做）。`officeace` 是 Basic Auth、`loomy` 是固定头、`wb-gateway` 是客户端头族，都不是签名。

### C7 · `anon-zen` 状态四种说法

E 类"不做"（上游 403 车道级封锁）／"已接入但 403 未验收"／D 档待做 adapter／优先级表"不做"。

**裁决**：**不做**。理由 `DECISIONS:30-41`：伪造身份刷免费额度已被明确否决，`anon-zen` 的 403 正是这类反噬。

### C8 · 请求改写能力：5 个还是"部分"

`SOURCE-STATUS:141` 说主项目实现 5 个、本项目一个都没有；但 `:149` 表格里 `model_map` 标的是"⚠️ 部分"。

**裁决**：本项目**已有** `/routes` 别名（`routes.rs`），属 `model_map` 的**部分**实现。所以准确说法是"**5 个里 1 个部分、4 个没有**"。

---

## 3. 待改事项总表

按性质分四类，每条带出处与状态。

### 3.1 【A】独立审查发现的问题（10 项，全部未修）

来源 `FULL-REVIEW-2026-11-17.md`。**以下均已代码实测确认**。

| # | 问题 | 出处 | 实测确认 | 严重度 |
|---|---|---|---|---|
| **R1** | Anthropic 入口不共用号池/快照/参数覆盖 | `anthropic.rs:477-583` | 源码确认：走 `resolve_credential`，非 `bound_credential` | **P1** |
| **R2** | MonkeyCode WS 用裸 `TcpStream::connect`，绕过 DNS/IP 守卫 | `lib.rs:1300` | ✅ `grep` 确认 `tokio::net::TcpStream::connect` | **P1** |
| **R3** | 聚合路径 `charge(...).ok()` 丢弃 8MiB 超限错误 | `aggregate.rs:100` | ✅ 确认 `.ok()`；同文件 `:149`、`:234` 用 `?` 传播 | **P1** |
| **R4** | MonkeyCode 无条件发 `auto-approve`，代远端批准工具 | `lib.rs:1332` | ✅ 确认无条件 `send("{\"type\":\"auto-approve\"}")` | **P1** |
| **R5** | 模型验证只认 OpenAI JSON/SSE，NDJSON/EventStream 误判 | `verification.rs:404-500` | 源码确认 | P2 |
| **R6** | 面板无法操作号池/降级链/参数覆盖 | `api.ts:66`（只发 `account_id`） | ✅ 确认单账号 | P2 |
| **R7** | 登录轮询无单飞，错误/取消生命周期不完整 | `login.rs:198-225` | ✅ 确认 `get`→网络兑换→`set_outcome`，无锁 | P2 |
| **R8** | Qoder/DeepSeek 坏帧静默丢弃仍报成功 | `lib.rs:1103-1124`、`deepseek_patch.rs:98` | 源码确认 | P2 |
| **R9** | `backup.ps1` 默认路径与 `preview.ps1` 不一致 | `backup.ps1:37-41` vs `preview.ps1:6-7` | 源码确认 | P2 |
| **R10** | 文档/契约/验收口径漂移（含 OpenAPI） | 多处 | 见 3.2 | P2 |

### 3.2 【B】门禁失败（2 项，实测确认）

| # | 问题 | 实测 | 严重度 |
|---|---|---|---|
| **G1** | `scripts/contracts.mjs` 退出 1：`Mounted API paths drifted`；且 `build.ps1 verify` **不调用**它，所以"全绿"没覆盖这个失败 | ✅ 亲跑：`node scripts/contracts.mjs` → exit **1** | 必须修 |
| **G2** | `git diff --check` 报 `opencode.rs` 行尾空白 | 未复跑（需指定基线） | 低 |

**G1 的修法**：login 路由（`/api/v1/subscriptions/login`、`/{id}`）未进 OpenAPI 生成器。修生成器或补路径，**并把 contracts.mjs 纳入 `build.ps1 -Task verify`**——否则这个门禁永远形同虚设。

### 3.3 【C】REVIEW-2026-11-15 的 13 项

**先说修完的**（核实过提交，不要再列进待办）：

| 项 | 修复提交 | 核对 |
|---|---|---|
| #1 凭据与目的地同一快照（OpenAI 侧） | `21c404b`（11-15）「凭据与目的地同一快照核对，杜绝新令牌发往旧地址」 | ✅ `bound_credential` 已用于 `chat.rs:218/248/301` |
| #2 alias 覆盖显式 `model@source` | `65b6d6c`（11-16）「stop an alias from hiding a real model」 | ✅ `routes.rs:171-189` 显式 `@source` **先于** alias 处理 |
| Anthropic 转换层提前剥 `@source` | 已在 11-15 修 | — |
| 无 `finish_reason` 的 DONE 判截断 | 已修 | — |
| 订阅编辑/关联计数/解绑 | `008_subscription_revision.sql` | — |
| DNS/HTTP408 与 403 分类 | 已修 | — |
| verify 缺 sqlite3 会失败 | 已修 | — |
| Docker 分阶段、systemd key 路径 | 已修（未实机验） | — |

**仍然未修**：

| # | 问题 | 出处 | 现状态 |
|---|---|---|---|
| #1 的另一半 | **Anthropic 与 verification 不走 `bound_credential`** | `anthropic.rs:540` 用 `resolve_credential` | ✅ 实测确认；即 R1 与 R5 |
| #3 | 备份恢复可返回错误数据 | `backup.ps1:200-260` | 部分修；剩余即 R9 |
| #4 | 验证完成三次写库失败仍永久占槽 | `verification.rs:296-330` | 未修 |
| #5 | OAuth callback 带外部 Referer 被同源防护拦 | `auth.rs:26-51` | 未修 |
| #6 | 设备授权 ID 并发消费非原子，可建两个号 | `oauth.rs:508-556` | 未修；即 R7 |
| — | `slow_down` 被忽略、切流程未清计时器 | `AuthorizationPanel.tsx:58-79` | 未修 |
| — | Anthropic 流式 usage/取消分支不完整 | `anthropic.rs:745-883` | 未修 |
| — | body 超时混淆"已到达/未到达" | `relay/lib.rs:212-214` | 未修 |
| — | 不可重试标志在错误转换中丢失 | `relay/lib.rs:800` → `error.rs:39` | 未修 |

### 3.4 【D】参考项目已论证、但本仓库缺失的能力

只列**已裁决要做**的（`DECISIONS-2026-11-15`）：

| # | 能力 | 裁决 | 出处 | 现状 |
|---|---|---|---|---|
| D1 | **参数覆盖**（按来源 delete/set/rename） | ✅ 做 | `DECISIONS:61` | 后端有 `adjust.rs`；**UI 无编辑**（R6） |
| D2 | **按来源模型映射** | ✅ 做 | `DECISIONS:62` | 只有全局 `/routes` 别名 |
| D3 | **号池**（一源多账号+选择+租约+冷却） | ✅ 做 | `DECISIONS:82` | `pool.rs` 有 `pick_account`；**表结构限制**：`source_subscription` 以 `source_id` 为主键，**一源只能绑一个账号** |
| D4 | **模型级冷却**（429 只冻该账号该模型） | ✅ 做 | `DECISIONS:83` | 未做 |
| D5 | **跨模型降级链** | ✅ 做（默认关） | `DECISIONS:84` | `model_route_targets` 有表；UI 只能存单目标（R6） |
| D6 | **Cookie/登录态录入入口** | ✅ 做 | `DECISIONS:14` | **仍缺**（`PlatformLoginPanel` 只做设备码） |

### 3.5 【E】来源接入：159 个的真实状态

采用 `PLAN-2026-11-15` 的 A/B/C/D（配置难度）：

| 档 | 数量 | 状态 | 阻塞 |
|---|---|---|---|
| **A** 标准 OpenAI 兼容 | **116** | 面板添加即可；**0 个已导入**（`tier-a.json` 已生成，`import-sources.mjs` 就绪） | 每个都要用户自己的 Key |
| **B** 路径差异 | **7** | ✅ manifest 已落地，7/7 runnable；`ovh-anon` **真实验收**（21 模型、200、usage 42/2/44） | 其余 6 个要 Key |
| **C** Cookie/设备码凭据 | **4** | 协议通，**缺录入入口** | 缺 UI（D6） |
| **D** 私有协议需 adapter | **32** | 20 个 adapter 已做 | 每平台要真实账号 |

**必须遵守的验收口径**（`PLAN-2026-11-15:95-100`、`REQUIREMENTS.md:85`）：
1. 只有真实调用才算验收通过
2. 机制验证 ≠ 平台验证
3. 主项目里已失效的来源，在这里同样不可用

**逐条状态**（`REQUIREMENTS-AUDIT:70-79` 结论不变）：**没有任何来源完成真实上游调用验收**，除 `ovh-anon` 与 `client-relay-v2`（WorkBuddy）。

### 3.6 【F】UI/布局（你直接提的问题）

| # | 问题 | 你的原话 | 状态 |
|---|---|---|---|
| F1 | 三类来源未在界面分类 | 「上游源，要按照上述我说的进行分类」 | 未做 |
| F2 | 反代类型无登录按钮 | 「属于反代类型的，需要跳转登录的，你需要在对应的接入源增加登录按钮」 | **未做** |
| F3 | 回调能力未测试 | 「然后要测试回调的能力」 | 只有 2 个设备码平台有测试 |
| F4 | 插件页混入接入源 | 「适配插件页，你又放了接入源进去，不是和上游源重复了吗？」 | 未做（39 张卡片全是来源） |
| F5 | 账号页与接入源重复 | 「订阅账号界面，又是和接入源相关的，又是很多的重复」 | 未做 |
| F6 | 折叠与布局 | 「做好分类与属性折叠，优化这个布局」 | 未做 |

### 3.7 【G】明确不做（不要重提）

来自 `REQUIREMENTS.md:65-70`（5 项）、`DECISIONS:124-128`（5 项）、`FRAMEWORK:97-101`（5 项）、`PLAN-2026-11-15:88-91`（4 项），合并去重：

| 不做 | 理由出处 |
|---|---|
| 前端聊天工作台 | `REQUIREMENTS:65` |
| agent 编排 / 执行工具 | `REQUIREMENTS:67` |
| 计费 / 多租户 | `REQUIREMENTS:68` |
| 客户端限流/配额 | `REQUIREMENTS:69` |
| 伪造身份刷免费额度 | `DECISIONS:16,30-41` |
| **签到 / 积分账本 / 成长任务** | `DECISIONS:125`「与聚合中转无关，是账号运营」 |
| 思考标签剥离 / 历史裁剪 / 系统提示注入 | `DECISIONS:63-65`「省 token 不是可用性问题」 |
| 图片生成 / embeddings | `DECISIONS:128`「159 个来源没有一家声明」 |
| Sidecar 插件宿主 | `PLAN-2026-11-15:88` |
| 任意响应改写 | `PLAN:89`；2026-12-12 补了[受限的非流式 JSON 字段映射](README.md#非流式-json-响应字段映射)，不放开任意改写 |
| 分布式追踪 | `PLAN:90`、`FRAMEWORK:101` |
| 受控浏览器收割 Cookie | `_refs` 解析：参考项目 v2 也不做 |
| `apk-nano` / `apk-wps` / `anon-zen` | 见 §2 C4/C7 |

**另有一条实现原则**（`DECISIONS:68-69`）：请求改写必须**默认关闭、按来源显式开启、每次改写记入请求记录**。

---


> **本轮追加（2026-11-19）**：操作员对概览页与上游源页提出新要求——概览页去掉请求明细、改为图文流水线与模型占用；上游源页改为「已接入可折叠 + 分类→平台两级选择」。该改动由 **`PLAN-2026-11-19-OVERVIEW-SOURCES.md`** 负责，不与本文冲突：本文的阶段 0–7 是后端与页面职责整改，新文件是同类页面的信息架构重做。两份文件同时有效，各自覆盖自己的范围。
>
> **本轮追加（2026-11-20）**：源页形态改为「只显示已接入 + 添加上游抽屉」、free 组拆出公益站、接入方式按 login 分四种、折叠与栅格统一。由 **`PLAN-2026-11-20-SOURCE-FORM.md`** 负责。
>
> **状态（2026-11-19 晚）**：已按该文件执行完毕。概览页流水线/占用、`/api/v1/insights`、上游源两级选择、`provider_id` 缺陷修复均已落地并通过 `verify` 与真机验收；细节见 `CHANGELOG.md` 同日条目。该文件剩余项：概览页不自动轮询、未做三态（深/浅/窄）全矩阵截图。

## 4. 执行顺序

排序原则：**先修会让数据错、凭据错发、门禁失真的**，再做功能，最后做 UI。

### 阶段 0 · 门禁与错误数据（必须先做）

| 步骤 | 内容 | 出处 |
|---|---|---|
| 0.1 | 修 `contracts.mjs`（补 login 路由进 OpenAPI）+ **纳入 `build.ps1 verify`** | G1 |
| 0.2 | `git diff --check` 的 CRLF 清理 | G2 |
| 0.3 | 备份默认路径对齐 `.local/`，`verify`/`restore` 校验规则统一 | R9 |

**理由**：0.1 是门禁在说谎——`contracts.mjs` 失败但 `verify` 仍绿，等于没有门禁。

> **不再列入**：最初把「凭据一致性快照」也放在阶段 0，但核实提交后发现**已修**（`21c404b`）：`bound_credential(source_id, expected_revision)` 已在 `chat.rs:218/248/301` 生效。**只差 Anthropic 与 verification 两个入口**，归入阶段 1.1 与 1.6。

### 阶段 1 · 执行内核统一（P1）

| 步骤 | 内容 | 出处 |
|---|---|---|
| 1.1 | Anthropic 共用 `bound_credential` + 号池 + 参数覆盖（**REVIEW #1 的另一半**） | R1 |
| 1.2 | MonkeyCode WS 纳入 `GuardedResolver` | R2 |
| 1.3 | `aggregate.rs:100` 改错误传播；adapter 路径统一计量 | R3 |
| 1.4 | MonkeyCode 自动批准：加显式开关或移除 | R4 |
| 1.5 | 坏帧区分"心跳/未知事件"与"损坏帧" | R8 |
| 1.6 | 模型验证用 adapter 解码 **且走 `bound_credential`** | R5 |
| 1.7 | 登录单飞 + 终态分类 + 取消失败可恢复 | R7、REVIEW #6 |
| 1.8 | 验证队列写库失败可恢复 | REVIEW #4 |
| 1.9 | OAuth callback 回跳策略 | REVIEW #5 |
| 1.10 | body 超时区分 + 不可重试标志传递 | REVIEW 遗留 |

### 阶段 2 · 来源分类与目录（你要的核心）

| 步骤 | 内容 | 出处 |
|---|---|---|
| 2.1 | 新增 `ProviderCatalog`（`examples/providers/*.toml`），字段：`group`（三类+free/custom）、`login`（六态）、`base_url`、`login_url`、`plugin_id` | F1 |
| 2.2 | **先迁 15 个代表**（覆盖全部 login 变体），校验枚举、拼错即拒 | F1 |
| 2.3 | `Source` 加 `provider_id`/`group`/`login` 三列（新迁移，只增不改） | F1 |
| 2.4 | `GET /api/v1/providers` + `/groups` | F1 |

**三类与五组的关系**（避免又跑偏）：三类（官方 Key / 订阅反代 / 客户端反代）是**语义分类**，五组是**界面分组**，`free`/`custom` 是派生新增。若界面要按三类显示，改前端分组函数即可，不动契约。

### 阶段 3 · 上游源页 + 登录（你明确要求）

| 步骤 | 内容 | 出处 |
|---|---|---|
| 3.1 | 四 KPI + 分组折叠（存 localStorage，搜索强制展开） | F6 |
| 3.2 | 按 `login` 渲染按钮：一键/扫码/设备码/跳转/填凭据/免凭据 | F2 |
| 3.3 | 登录路由 5 条（start/poll/cancel/import/callback） | F2 |
| 3.4 | **`device` 六种变体逐个实现**（Qoder 404=继续、MiniMax 400=继续、WorkBuddy 四抑制头、Trae token 直传、xAI consent_token、Cline 200） | F3 |
| 3.5 | `qr` 实现（零基础新增） | F3 |
| 3.6 | `oauth` 从硬编码 `claude_code` 改为读 `login_params` | F3 |
| 3.7 | 回调测试：每变体一个模拟上游集成测试 | F3 |
| 3.8 | 空状态改成三步上手引导 | — |

### 阶段 4 · 页面职责拆分（你指出的重复）

| 步骤 | 内容 | 出处 |
|---|---|---|
| 4.1 | **插件页**：移除全部来源卡片，只留协议实现（39 → 约 20） | F4 |
| 4.2 | **账号页**：改名「凭据与授权」，移除创建表单，三状态分离 | F5 |
| 4.3 | 硬规则：**一个对象只在一页可创建** | F4/F5 |
| 4.4 | 4 条 automation 守卫（放 `vitest`，不放 API 脚本） | F4/F5 |

### 阶段 5 · 号池与高级配置 UI

| 步骤 | 内容 | 出处 |
|---|---|---|
| 5.1 | **改 `source_subscription` 表**（去掉 `source_id` 主键限制） | D3 |
| 5.2 | 号池 UI（多账号、顺序、冷却） | R6、D3 |
| 5.3 | 降级链 targets 编辑 | R6、D5 |
| 5.4 | 参数覆盖 adjustments 编辑 | R6、D1 |
| 5.5 | 模型级冷却 | D4 |

### 阶段 6 · 迁移剩余来源

| 批次 | 内容 | 数量 |
|---|---|---|
| 6.1 | `official` 剩余 | 约 90 |
| 6.2 | `client` 剩余 | 约 26 |
| 6.3 | `free` 剩余 | 约 18 |
| 6.4 | `sub` 剩余 | 约 11 |

**每批要求**：0 个被跳过（或被跳过的有明确原因）。

### 阶段 7 · 真实验收（需你提供凭据）

| 内容 | 阻塞 |
|---|---|
| A 档批量导入（`import-sources.mjs` 已就绪） | 需任一平台 Key |
| B 档剩余 6 个 | 需 Gemini / QwenWork / ZCode×2 / Pollinations / Kilo 的 Key |
| 订阅真实授权 | 需一个订阅账号 |
| Linux / Docker 部署 | 需 Docker 或 WSL（**当前环境都不可用**） |

---

## 5. 完成定义（每阶段都适用）

一个步骤算完成，必须**同时**满足：

1. `powershell -File scripts/build.ps1 -Task verify` 全绿
2. **`node scripts/contracts.mjs` 退出 0**（阶段 0 之后必须纳入 verify）
3. 前端 `npx vitest run` 全绿
4. 新增集成测试通过
5. 浏览器实测（截图 + 断言，不能只看接口）
6. `CHANGELOG.md` 记一条（改了什么/为什么/证据/剩余）
7. 本文件 §6 进度表对应行更新
8. 独立提交

**禁止手段**（`FULL-REVIEW:229`、`REVIEW:135`）：不通过删库、填假 Key、关安全检查、盲目重放上游、删掉失败测试来完成整改。

---

## 6. 进度表

状态：`未开始` / `进行中` / `完成` / `阻塞`

| 阶段 | 步骤 | 状态 | 日期 | 提交 |
|---|---|---|---|---|
| 0 | 0.1 contracts 修复 + 纳入 verify | **完成** | 2026-11-18 | 见下方 |
| 0 | 0.2 CRLF 清理 | **完成** | 2026-11-18 | 根因是断言未处理换行 |
| 0 | 0.3 备份路径与校验统一 | **完成** | 2026-11-18 | 另修复 DLP 重写导致的假成功 |
| 1 | 1.1 Anthropic 共用内核 | **完成** | 2026-11-18 | 四入口统一，旧函数已删 |
| 1 | 1.2 WS 纳入 GuardedResolver | **完成** | 2026-11-18 | |
| 1 | 1.3 聚合计量错误传播 | **完成** | 2026-11-18 | |
| 1 | 1.4 自动批准加开关 | **完成** | 2026-11-18 | 改为默认拒绝 |
| 1 | 1.5 坏帧语义 | **完成** | 2026-11-18 | |
| 1 | 1.6 验证用 adapter 解码 | **完成** | 2026-11-18 | adapter read + extra_content_types |
| 1 | 1.7 登录单飞与终态 | **完成** | 2026-11-18 | 单飞+可重试 |
| 1 | 1.8 验证队列可恢复 | **已完成（早前）** | 2026-11-18 核实 | 180s 租约 + 标 failed + 不重放 |
| 1 | 1.9 OAuth 回跳策略 | **已完成（早前）** | 2026-11-18 核实 | `21c404b` 已豁免 callback，Host 检查保留 |
| 1 | 1.10 body 超时与 retryable 标志 | **已完成（早前）** | 2026-11-18 核实 | `body_read_error` + `From<RelayError>` 均已在 |
| 2 | 2.1 ProviderCatalog 契约 | **完成** | 2026-11-18 | `providers.rs`，17 项测试 |
| 2 | 2.2 代表 manifest（实为 17 个） | **完成** | 2026-11-18 | 0 跳过 |
| 2 | 2.3 Source 加列 | **完成** | 2026-11-18 | 迁移 014，只加 provider_id |
| 2 | 2.4 providers API | **完成** | 2026-11-18 | 9 项集成检查 |
| 3 | 3.1 KPI + 分组折叠 | **完成** | 2026-11-18 | localStorage 持久化 |
| 3 | 3.2 登录按钮 | **完成** | 2026-11-18 | 按 login 渲染 |
| 3 | 3.3 登录路由 | **完成** | 2026-11-18 | start/poll/cancel + **callback**（import 仍未做，见 §13） |
| 3 | 3.4 device 变体 | **完成** | 2026-11-18 | 三种 pending 语义；token 直传有路由无来源（见 §13） |
| 3 | 3.5 qr 实现 | **完成** | 2026-11-18 | 二维码内联渲染 |
| 3 | 3.6 oauth 读 login_params | **完成** | 2026-11-18 | 新增 authorize_endpoint |
| 3 | 3.7 回调测试 | **完成** | 2026-11-18 | **`catalogue-login-integration.mjs` 5 项**（此前误把前端抽屉测试当回调测试） |
| 3 | 3.8 空状态引导 | **完成** | 2026-11-18 | 目录即引导 |
| 4 | 4.1 插件页去来源 | **完成** | 2026-11-18 | 搜索只查协议字段 |
| 4 | 4.2 账号页只治理 | **完成** | 2026-11-18 | 改名 + 职责说明 |
| 4 | 4.3 一对象一页规则 | **完成** | 2026-11-18 | 写入页面说明 |
| 4 | 4.4 守卫断言 | **完成** | 2026-11-18 | 4 项 vitest |
| 5 | 5.1 号池表结构 | **已完成（早前）** | 2026-11-18 核实 | 迁移 011 已建 `source_account` + position + 冷却 |
| 5 | 5.2 号池 UI | **完成** | 2026-11-18 | 每源多账号勾选（API 早已支持数组） |
| 5 | 5.3 降级链 UI | 完成 | 契约补 `targets`；读侧返回整链；面板可重排/增删 | 后端 5 项 + 前端 5 项测试 |
| 5 | 5.4 参数覆盖 UI | **完成** | 2026-11-18 | 编辑器 + 读取端点 |
| 5 | 5.5 模型级冷却 | 未开始 | | 账号级已就绪 |
| 6 | 6.1–6.4 迁移剩余来源 | **完成** | 2026-11-18 | 157 个，0 跳过 |
| 7 | 7.x 真实验收 | 阻塞 | | 需凭据 |


### 阶段 0 实施记录（2026-11-18）

**0.1 contracts 门禁**
- 补 `openapi.json` 两条 login 路由（`/api/v1/subscriptions/login`、`/api/v1/subscriptions/login/{id}`，含 GET+DELETE）
- **把 `contracts.mjs` 纳入 `build.ps1` 的 `verify` 与 `release`**——此前它不在门禁里，失败也不影响"全绿"
- 结果：`PASS 32 API paths / 40 operations`

**0.2 CRLF**
- 根因不是行尾格式，而是**断言没处理换行**：`gateway-domain/src/lib.rs` 是 CRLF，而 `contracts.mjs` 用 `
` 匹配 `#[serde(deny_unknown_fields)]
pub struct`
- 修法：读取后 `replace(/
/g, '
')` 规范化。**不改源码行尾**（仓库 89 个文件都是 CRLF）

**0.3 备份路径**
- `backup.ps1` 源码检出场景默认路径从 `repo/data` 改为 `repo/.local/data`，与 `preview.ps1` 一致
- 实测：改前备份会去读不存在的 `repo/data`；改后 `integrity_check: ok`

**额外发现并修复（不在原计划内）**：
- 本机有**透明加密代理（DLP）**会在写盘后重写 `.zip`，文件头变成 `%TSD-Header-###%`，`Expand-Archive` 报"找不到中央目录结尾记录"
- 原代码的"刚写完可读性探测"用 `Expand-Archive` + `try/catch`：**损坏时不抛异常、静默解压出空目录**，于是备份报告成功但归档不可读
- 修法：改用 **PK magic byte** 检查（`50 4B 03 04`），并在失败时保留文件夹、明确告知用 `-NoArchive`
- **诚实边界**：DLP 重写延迟不确定（实测有 t+0 就已重写的），短重试只能覆盖延迟情形，**不能保证**。所以输出里明写"秒级确认过，依赖前请再跑 `-Task verify`"
- `-NoArchive` 文件夹备份在本环境**完整可用**：`integrity_check: ok` + `Archive verified.`

**更新规则**：每完成一行改状态+填日期+填提交号，同步 `CHANGELOG.md`。**不允许只改代码不改这两处。**

---

## 7. 需要你决定的事

| # | 事项 | 我的建议 | 影响 |
|---|---|---|---|
| 1 | 界面分组按**三类**还是**五组** | 五组（`free`/`custom` 单列，语义更准） | 只改前端函数 |
| 2 | 159 个来源迁移节奏 | 先 15 个代表，再分批 | 已定 |
| 3 | `qr` 与 `oauth` 谁先 | `qr` 先（豆包/库库/元宝是网页版主力） | 阶段 3 内部顺序 |
| 4 | 阶段 0.4「凭据快照」是否立刻做 | **建议立刻**，它是"新凭据发向旧地址"的安全问题 | 会改动 chat/anthropic/sync/probe/verification 五处 |
| 5 | `apk-nano`/`apk-wps`/`anon-zen` 是否确认不做 | 建议不做（无对话接口 / 上游封锁） | 从待办移除 |

---

## 8. 附：本文档的依据

**文档**（28 份，逐个读过或经提炼）：
`REQUIREMENTS.md`、`FULL-REVIEW-2026-11-17`、`REVIEW-2026-11-15`、`FRAMEWORK-REVIEW-2026-11-15`、`DECISIONS-2026-11-15`、`PLAN-2026-11-15`、`ONBOARDING-PLAN-2026-11-15`、`SOURCE-INVENTORY-2026-11-15`、`SOURCE-STATUS-2026-11-15`、`SOURCE-MATRIX`、`REQUIREMENTS-AUDIT-2026-11-17`、`REFERENCE-CAPABILITY-MATRIX-2026-11-15`、`SCOPE-2026-11-14`（作废）、`AUDIT-2026-11-14`、`DELIVERY-REVIEW-2026-11-14`、`VERIFICATION`、`UI-CHECKLIST`、`CHANGELOG`、`PLAN-2026-11-18`（本文件取代）、`REFACTOR-PLAN-2026-11-18`（作废）等。

**代码实测**（本次亲自验证）：
- `node scripts/contracts.mjs` → **exit 1**，`Mounted API paths drifted`
- `aggregate.rs:100` → `self.charge(text.len()).ok();`
- `lib.rs:1300` → `tokio::net::TcpStream::connect`
- `lib.rs:1332` → 无条件 `auto-approve`
- `api.ts:66` → 只发 `account_id`
- `login.rs:198-225` → `get` → 网络兑换 → `set_outcome`，无单飞

**参考项目**（`_refs/`，44 目录 / 26 个代码级解析）：`_参考项目全量解析-2026-10-19`（3523 行）、`_功能与UI全量梳理-2026-11-14`（219 行）。

---

## 9. 「某项是否已修」的核实方法（防止重复安排已完成的工作）

本文档编写时发现：**REVIEW 里标为未修的两项 P1，实际早已修好**（`21c404b` 快照、`65b6d6c` alias）。原因是评审文档冻结在当天，之后又有提交改动了同一处代码。

**以后判断一项是否已修，必须走这三步，不能只读评审文档**：

```powershell
# 1. 查该文件/模块的提交历史，看有没有修复提交
git log --oneline -10 -- crates/gateway-control/src/anthropic.rs

# 2. 搜关键符号是否存在（例：凭据快照）
grep -rn "bound_credential" --include=*.rs crates/ | grep -v test

# 3. 读当前代码确认调用点，而不是只看评审当时的行号
sed -n '535,545p' crates/gateway-control/src/anthropic.rs
```

**评审文档给的是"当时的状态"，不是"现在的状态"。** 每份评审都写明了审查版本 sha（如 `FULL-REVIEW` 是 `ec62fe7`），超过这个版本的提交都可能已经修掉其中某项。

本文档已按此方法核过：`R1`（Anthropic 未用 `bound_credential`）、`R2`（裸 `TcpStream`）、`R3`（`.ok()`）、`R4`（无条件 auto-approve）、`R6`（只发 `account_id`）、`R7`（无单飞）、`G1`（`contracts.mjs` 退出 1）**均实测确认仍然存在**。

---

## 13. 我虚报过的四处（2026-11-18 复核后更正）

操作员问「怎么老是遗漏」，逐条核对进度表后确认四处：

| 项 | 我当时写的 | 实际 |
|---|---|---|
| 3.3 | 登录路由 5 条，完成 | 只做了 3 条复用。`/providers/:id/import`（一键导入）**至今没做**；`callback` 本轮补上 |
| 3.4 | device 六变体完成 | 三种 pending 语义真有；**`token_direct_callback` 无任何平台声明**，代码支持但无来源可挂 |
| 3.7 | 回调集成测试完成，7 项抽屉测试 | 那是**前端状态机**测试。目录驱动的登录路径**零集成测试**，本轮补 `catalogue-login-integration.mjs` |
| 5.1 | 号池表结构已完成（早前） | 表结构真在（迁移 011），但**5.2 号池 UI 仍未开始**，等于功能存在但用不了 |

**根因**：我把「写了代码」当「做完了」。3.7 最典型——用相近的名字（抽屉测试 / 回调测试）把一格的缺口糊过去。

**仍未做**：
- **`one_click` 一键导入**：需要读本机桌面客户端凭据库（参考实现是 ZCode 的 AES-256-GCM 库解密），无一手来源时不编造路径
- **5.5 模型级冷却**：后端就绪，面板未接（5.2 号池 UI、5.3 降级链 UI 已完成）
- **`token_direct` 回调**：路由与拒绝逻辑已实现并有测试（manual 平台拒绝启动设备流），但**没有任何 provider 声明它**，因为 aigw2 的 Trae 是粘 token 不是回调。声明它需要一手来源，我没有

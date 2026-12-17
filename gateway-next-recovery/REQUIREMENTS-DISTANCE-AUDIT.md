# 需求重新梳理与距离审计（2026-12-02）

> 用户要求：「之前是别的 AI 做的，你帮我仔细重新梳理一下需求，看一下现在距离需求还有多远」。
> 本文件**不采信任何「已交付」自报**：每条都以本轮独立复核为准——运行测试、实测 API、
> 真实启动后浏览器走查。与 `REQUIREMENTS-LEDGER.md` 的旧状态冲突时，以本文件的证据为准，
> 但旧条目保留（台账规则：不删错法，只补记）。

## 0. 判据来源（按优先级）

| 来源 | 内容 | 性质 |
|---|---|---|
| `REQUIREMENTS.md` | 定位、P0–P9、明确不做、10 条硬约束、P9 三条主链路 | 冻结，永不作废 |
| `REQUIREMENTS-LEDGER.md` R1–R25 | 用户原话 + 状态 + 证据 | 原话是唯一验收基准 |
| `PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md` | R25-A/B/C/D、G0–G6 | 现行计划 |
| 本会话用户原话（16 条） | 见 §4 | 最新优先 |

证据分级（引用时标明）：**A 真实上游** / **B 未改原包本地实测** / **C 夹具或模拟** /
**D 仅代码静态** / **E 浏览器实测**（含截图）。

## 1. 总览：距离还有多远

一句话：**插件与 Provider 的「机制」已经对齐 magpie（登录枚举、B 型原包执行、流式、钩子、
目录、工具/搜索/中间件）；差距集中在「切换收尾」与「添加体验/真实账号」两块。**

| 需求块 | 状态 | 距离 |
|---|---|---|
| P0–P2 基线/边界 | 已交付 | 无 |
| P3 API 来源 + 一个客户端反代 | API 已交付；客户端反代仅模拟 | 缺真实上游调用证据 |
| P4 订阅来源 | 机制完整（9 方法/续期/绑定）；**无真实账号验收** | 需用户账号 |
| P5 双入口协议 | 已交付（OpenAI + Anthropic 入站；Anthropic 出站） | 无 |
| P6 目录/别名/路由/检测 | 已交付 | 无 |
| P7 控制台 | 已交付（六页 IA；添加体验已改为目录选择，§3-2 已关闭） | 见 §3-2 |
| P8 部署闭环 | 构建/备份/恢复已本机演练；**Linux/容器未实测** | 需 Linux 环境 |
| P9 最终审查 | 未开始 | 等真实链路 |
| R25-A 市场 | 已交付（128 条目录、精确版本、校验、回滚） | 无 |
| R25-B 业务应用 | **大体已交付**（连接、目录、双入口、B 型） | 见 §3-1 旧 API |
| R25-C 全分类处置 | 部分（Provider/tools/search/middleware 已接；routing/hooks/page 未做） | 见 §3-3 |
| R25-D 整套替换 | **已交付**（旧写入口 410、旧选路/目录/任务停用、旧前端删除；旧表只读） | G6 预演与重启/备份恢复证据见 §3-1 |
| G0–G5 | G0/G1/G2 主体、G3 双闭环、G4 部分、G5 部分 | 见 §2 |
| G6 切换退役 | **已交付**（旧库副本预演；数据零删除） | 见 §3-1 |

## 2. G0–G6 逐条（本轮复核）

| 工单 | 结论 | 证据 |
|---|---|---|
| G0 退役清单 | 已交付 | 旧导航退出、旧数据已备份；G6 后旧表保留只读（未清空）；`MAGPIE-G0-RETIREMENT-INVENTORY.md` |
| G1 契约与注册 | 已是 | 连接/能力/包身份；同 provider 多实现冲突 409；`provider_connections` 6 测试。**本轮补**：执行指纹改为派生+校验（此前可任意填且 UI 无法获得，见 §5-3） |
| G2 连接/目录/分派 | **已满足** | 四条路由改为只走 Provider 连接；旧管理 API 全部 410，不能绕过新契约；`retirement.rs` 6 项 |
| G3 双闭环 | 大体是 | B 型：登录→账号模型→路由→对话（含流式 0.28s/3.28s 计时、Anthropic 入口）已测（C）；A 型 River：本轮真实安装 0.1.2 → 连接 → 同步出 6+ 模型（B，目录）；**对话需 Key，未验**；第一方通用 API 入口未做成独立 Provider（§3-2） |
| G4 宿主负例 | 部分 | 卡死/崩溃/非法模块/回滚失败已测；并发切换、缺 host、撤销窗口未测 |
| G5 工作区与非 Provider | 部分 | Providers/插件两工作区已重做；middleware（package 对话前改写，上游实收证据）、tools MCP、search vendors/ask 已接；**routing 策略、Hooks/observer、Page/Panel 未做** |
| G6 切换退役 | **已交付**（2026-12-02） | 旧写接口 410（不再是 201）；`RouteTarget::Source` 删除；旧 Sources 前端删除；旧表/凭据/请求保留；预演计数切换前后与重启后一致；备份/verify/restore 旧行仍在 |

## 3. 真实缺口（按严重度）

### 3-1 【P0，已关闭 2026-12-02】旧接入体系仍可复活（违反 R25-D / G2 / G6）

**关闭前实测（历史证据）**：

```
POST /api/v1/sources  -> 201        # 当时旧来源仍可新增
GET  /api/v1/sources  -> 返回刚建的行
```

当时 `routes::select_source` 仍解析旧 `sources` 并执行（`RouteTarget::Source`），
旧 `/api/v1/sources*` 全部路由仍在注册。

**G6 关闭证据（旧库副本，不碰正式数据）**：

- 旧库副本 `original-gateway.sqlite` 迁移到 schema 28；`GET /api/v1/retirement/preview`
  返回 sources=11、source_models=661、source_accounts=13、aliases=3、alias_legacy_targets=3。
- `POST /api/v1/sources` → **410 `LEGACY_SOURCES_RETIRED`**；列表/同步/目录/探测/验证/账号池/从包建源等旧路由同样 410。
- `gpt-4o@src_old` → **410 `LEGACY_SOURCE_TARGET_RETIRED`**；仍指向旧源的别名/分组同样 410；裸旧模型名 → 404，不做翻译。
- `/v1/models` 为空（该副本 0 连接），不含任何 `@src_` 条目；`RouteTarget::Source` 已删除。
- Providers 页只读退役面板（中文/英文、桌面/390px、深/浅色）显示上述计数，无回旧页链接。
- 重启 gatewayd 后 preview 计数与 410 行为不变；`backup.ps1` → `verify` 通过，restore 到新目录后 sources=11/source_models=661/aliases=3 仍在。
- 自动收集 `free` 剪掉旧 `src_...` 成员；keepalive 不再续期未绑定连接的账号；登录不再自动创建旧 source。

剩余：旧号池/legacy verification 代码仍存在但无入口、无 worker、无选路；49 个引用 `/sources` 的旧脚本未更新；真实连接调用仍待真实账号。

### 3-2 【P1 体验，已关闭 2026-12-02】Provider 添加不是 magpie 式（违反用户「登录方便、简洁明了」）

**关闭前实测（历史证据）**：接入连接页「新建连接」是 **7 字段工程表单**
（Provider ID 自由文本、上游名称、实现、实现 ID 自由文本、站点、API 地址、认证方式），
外加能力勾选/内网/启用；**没有目录选择器、没有登录驱动的添加**。用户必须先知道
`apk-qoder` 这种内部 ID 并手填「实现 ID」。

这与两处既有裁决冲突：
- R4 的错误回归：用户当时要求「自定义只需协议/端点/API Key」，并删掉名称、认证方式等；
  新表单又把它们装回来了（门禁：`认证方式` 仍是误导性硬闸）。
- 「供应商页只需要选择是否启用以及查看模型信息、是否启用签到」——**签到开关没有做**，
  只有 package 连接用量面板里的「立即签到」按钮。

**关闭证据（2026-12-02）**：
- 默认入口改为 `AddConnectionDrawer`：分组 + 搜索 + 平台卡片；选中平台后只填登录方式或 Key，
  `provider_id`/名称/实现/地址/能力全部由目录派生（`lib/connectionDraft.ts`）。
- 驱动登录先建连接再开 `LoginDrawer`（登录只绑定已存在的同 provider 连接）。
- 「自定义端点」恢复为**协议 + 端点 + API Key** 三字段，组件测试断言表单恰好 2 个输入框。
- 原 7 字段表单降级为「高级：原包 / 自定义实现」入口，不再挡在默认路径上。
- 迁移 029 增加 `checkin_enabled`，卡片按连接显示「自动签到」开关（仅 `checkin` 能力出现），
  后台循环跳过关闭项；卡片同时显示绑定账号名称/状态。
- 证据：Rust 509 过、前端 169 过（`addConnection`/`connectionDraft` 新增 16 项）、契约 77/93 通过。

**仍未做**：真实平台登录的端到端验收（需账号授权）；独立账号台账页（只显示绑定账号）。

### 3-3 【P2 能力】G5 剩余三类

| 能力 | 现状 | 距离 |
|---|---|---|
| 路由策略插件（reserve 等） | **内置策略已做**（order/rotate/weighted/expiring/most_left，2026-12-03）；插件的 `strategies` 钩子**不执行**——宿主为每请求单进程，无法满足 magpie 的 20ms 预算，`Health.limitations` 已如实声明 | 钩子化需先解决每调用进程成本 |
| Gateway Hooks / observer | 无投递点 | 需事件出口（脱敏元数据）与异步投递 |
| Page / Panel / Action | **已实现**：沙箱 iframe + 窄权限桥 + 可选包本地服务（2026-12-03） | 聊天页/Agent 控制台明确不做 |

**内置策略补充（2026-12-03）**：额度数据经包的 `auth.usage` 钩子后台缓存（5 分钟），`expiring` 优先消耗快过期额度、`most_left` 剩余最多优先；「未知 ≠ 0 ≠ 满」为一等分档；冷却按（连接,模型）记，429/额度耗尽垫底但不剔除。**只用假读数与本地假上游验证过，未完成真实验收。**

Agent 类此前只识别与说明；2026-12-03 用户裁定改为「允许在逐次确认并备份后写其他应用配置」，见 `REQUIREMENTS.md` §3 与第 4 批计划。

### 3-4 【P1 证据】真实平台验收缺口

| 链路 | 证据等级 | 说明 |
|---|---|---|
| web-glm 游客 | A（历史） | 唯一真实对话；重构后账号已随旧数据清理，需重新登录复验 |
| Qoder 家族 9 方法 | C | 模拟端到端（job/device/企业域/redirect 均按包源码断言） |
| River A 型 | B（目录） | 本轮安装 0.1.2 → 同步 6+ 模型；**对话无 Key** |
| 客户端反代 9 个 loopback 平台 | C | 模拟通过；无真实账号 |
| 其余客户端反代 | — | 参考项目无实现/需人介入（见 R14） |

按 `REQUIREMENTS.md` §10，以上均须标注「未完成真实验收」。P9 三条主链路因此**未达门**。

### 3-5 【P2 部署】P8 剩余

- 本机 Windows：构建、备份、校验、恢复（**schema 27**）本轮全部演练通过。
- **Linux / 容器 / systemd / SIGTERM** 未实测（无环境）。
- `scripts/backup.ps1` 的 schema 常量本轮发现漂移（26 vs 27），已修并加契约门禁（§5-4）。

## 4. 本会话用户原话逐条

| # | 原话（摘） | 状态 | 证据 |
|---|---|---|---|
| 1 | 「全部模拟点击截图测试…持续测试直到完全无bug」 | 持续 | 本轮六页走查 + 截图；历史多轮 |
| 2 | 「为啥需要输入版本？」 | 已交付 | 自动填 latest；已装标「已安装」 |
| 3 | 「为啥现在还没有完善这些接入？？现在还有报错」 | 已交付 | 409 已改为可解释状态 |
| 4 | 「接入其他 agent，还需要 provider 的 chat hook…吗」 | 已交付 | 文档 + 内置适配器边界 |
| 5 | 「怎么又犯这个错误？？…这个是填 APIKEY 的吗」 | 已交付 | Qoder 按 oauth 设备/PAT，非 Key 表单 |
| 6 | 「按照这个新的计划执行更改」 | 持续推进 | G0–G5 主体 + **G6 已完成**；剩余真实账号与 Provider 添加体验 |
| 7 | 「继续吧，一直把剩下的做完，不要停」 | 持续推进 | 见本文件 |
| 8 | 「删除旧数据，删除前备份」 | **按后续计划修正** | 备份已完成；后续 G6 明确「切换不得删除数据」，故旧表/凭据/请求**只读保留**，未清空 |
| 9 | 「侧边栏为啥有个英文」 | 已交付 | 导航 zh/en 成对 |
| 10 | 「这里有插件，但是我怎么登录呢？…别做半成品」 | 已交付 | 宿主机厂枚举 12 按钮；登录抽屉 |
| 11 | 「参考项目有插件分类页…安装后直接在插件块点击登录」 | 已交付 | 市场分类 chips + 卡内登录 |
| 12 | 「这些提示没啥必要啊」 | 已交付 | 重复警告删除，事实只留一处 |
| 13 | 「插件页文字贴边；模仿 magpie 模型-供应商页与插件页」 | 已交付 | 插件页已仿（行+详情+右侧动作）；供应商页添加体验已改为目录选择+登录驱动（§3-2 已关闭） |
| 14 | 「其他的插件呢，怎么没有账号登录？？」 | 已交付 | 运行工厂枚举，每个 provider×method 全量 |
| 15 | 「有很多版本，为啥插件登录接口只有一个？全部梳理出来」 | 已交付 | `QODER-PLUGIN-MATRIX.md`；5 站点 9 方法 |
| 16 | 「为啥 magpie 导入后能直接显示所有登录按钮…完全兼容」 | 已交付 | `MAGPIE-FRAMEWORK-ANALYSIS.md`；运行时枚举 |
| 17 | 「全部都做，所有功能和框架要向参考项目对齐」 | 部分 | middleware/tools/search/checkin/options/import/keepalive/401/流式已做；routing/hooks/page 未做（§3-3） |
| 18 | 「重新梳理需求，看距离」 | 本文件 | — |

## 5. 本轮已修的四个真实缺陷

### 5-1 Anthropic 入口对 package 连接静默走第一方 adapter（违反「不得用内置适配器代替原包」）

`/v1/messages` 的 Connection 分支只构造 transport Source，随后进入 relay——对 package 连接
会按 provider_id 解析出第一方 adapter（如 qoder），**原包从不执行**。已改为与 OpenAI 入口
共用 `run_package_chat`，把原包应答包装成 `reqwest::Response` 交给既有 Anthropic 翻译。
证据：`plugin_hooks.rs::the_anthropic_entry_runs_the_package_not_a_first_party_fallback`
（mock 回显上游实收 Authorization，断言 Anthropic 应答内容是 `Bearer ANTH-TOKEN`）。

### 5-2 市场抽屉仍提供「从这个包创建来源」（旧体系生产入口）

`MarketDrawer` 有「创建来源」按钮与表单，调用 `createSourceFromPackage` 写旧 `sources` 表。
按 R25-D 删除该入口；测试改为断言其不存在。浏览器复核：128 张卡，`market-create-source-*`=0。

### 5-3 执行指纹无法获得且不校验（G1 契约形同虚设）

建 package 连接必须填 `execution_fingerprint`，但安装结果不暴露该值、创建时也不比对——
既可任意填，也从 UI 拿不到。改为：`execution_fingerprint_for(name, version, sha256)` 派生
（`fp1:` + sha256 十六进制），安装视图暴露，创建时严格比对（新增
`EXECUTION_FINGERPRINT_MISMATCH` 负例），前端选择包后**只读自动填充**。
证据：`provider_connections` 6 测试（含 mismatch）；浏览器实测自动填充只读。

### 5-4 备份脚本 schema 常量漂移（26 vs 实际 27）

`scripts/backup.ps1` 的 `Get-RequiredSchemaVersion` 停在 26，实际迁移 27——同一条注释警告过的
二次漂移。已修；并在 `scripts/contracts.mjs` 加门禁（从 `migrations.rs` 数 `include_str!`，
与脚本常量比对），临时改回 26 时门禁确实失败。演练：schema 27 备份 → verify → 恢复到新目录，
表数量与源库一致。

### 5-5 旧文案回归（文案必须跟证据）

- 市场：「对话调用尚未接入」→ 已接入，改为「描述、模型发现与对话请求都在隔离宿主中运行」。
- 模型页：「每个接入源…选择来源」→「每个连接…选择连接」。
- 密钥页客户端接入：「来源模型/来源页面」→「连接模型/接入连接」。
- 市场徽章「接入源插件候选」→「Provider 插件候选」。

## 6. 建议顺序（按需求优先级，不是按工作量）

1. ~~**G6 旧体系退场**~~（2026-12-02 已完成）：旧 `sources*` 410、退役摘要、旧选路/目录/任务停用、旧前端删除；旧表只读保留。
2. **Providers 添加体验**（用户原话）：目录选择 → 登录 → 建连接；自定义三字段；
   删「认证方式」硬闸；卡片加签到开关。
3. **真实账号验收**（P9 门）：web-glm 重新登录 + 一次真实对话；Qoder 家族至少一站点
   真实授权；一个 loopback 客户端反代真实账号。没有账号就继续保持「未完成真实验收」。
4. **G5 剩余**：~~路由策略~~（2026-12-03 已做内置五种；插件钩子不执行）→ Hooks/observer → Page sandbox（按计划逐类要原包业务证据）。
5. **P8 Linux**：Docker/systemd/SIGTERM 实跑。
6. ~~**旧代码物理清理**~~（2026-12-03 已完成）：clippy `-D warnings` 首次真正跑通后暴露约 1000 行无调用者的退役代码（`sources` 旧处理器、`adjust`、`send_with_rotation`、`pin_source`、`create_source`），已删除；同时 `CooldownCause::from_code` 改为 `Option` 并与 `rest_connection` 的分类合并。

## 7. 未验证清单（不得当作通过）

- Linux/容器部署、systemd 停止、SIGTERM drain。
- 全部真实平台授权与真实对话（除历史 web-glm 一条）。
- OOM/内存上限下的大目录、并发切换、撤销窗口（G4 剩余）。
- 浏览器：本轮 G6 面板已复验中文/英文、桌面/390px、深/浅色；其余页面未做同组合全量复验。
- `cargo test` 未覆盖的运行时组合：多中间件同时启用、工具调用超时、搜索包签名。

## 8. 本轮证据索引

| 证据 | 命令/位置 |
|---|---|
| 后端 Rust 工作区 | `powershell -File run-full-tests.ps1` → 全绿；`gateway-control` 16 个集成文件（含 `retirement` 6 项） |
| 前端 153 | `npx vitest run`（`web-src`，24 文件） |
| 契约 77/93 + 备份门禁 | `node scripts/contracts.mjs` |
| River A 型 | install 0.1.2 → create → sync 200，6+ 模型（历史预览实例） |
| 备份/恢复 | `scripts/backup.ps1 -Task {backup,verify,restore}`，schema 28；G6 旧库副本 restore 后 sources=11/source_models=661/aliases=3 |
| 浏览器走查 | G6 退役面板（zh/en、桌面/390px、深/浅色）；旧 `#sources` 落 Providers；旧 API 410 |
| Anthropic 入口 | `plugin_hooks.rs` 新增测试（11 项套件内） |

## 9. 2026-12-02 现场两问的补充（插件登录 / 同步反馈）

用户在预览里直接报了两个现象，复核后都不是渲染问题：

1. **插件登录按钮不可点**：根因是包自有 `auth.methods[].authorize` 从未执行，且按钮被错误地要求「必须匹配第一方 catalogue」。river/agnes/zcode 的 provider id 与 catalogue 不同，于是全部 `disabled`。已补 Node 宿主 `auth` op + 长驻登录任务 + 账号保存端点，插件页运行时方法现在可点；API Key 型走表单，OAuth 型走原包授权页轮询，`method:"code"` 支持粘贴授权码。登录成功后自动同步绑定连接的模型；包账号到期前/手动刷新走原包 `auth.refresh`；上游 401 时也会刷新并重放一次。Agnes 的本机浏览器登录在服务器端不可执行，会明确提示改用 API Key。
2. **同步模型无反应**：接口 0.17s 成功，结果渲染在页顶。已改为卡片就地反馈（同步中 / 已同步 N 个模型），并修正「一个 mutation 的错误渲染到所有卡片」。

证据：`plugin_hooks` 18 项、全量后端 43 套件、前端 246、契约 73/88；浏览器实测 River 同步就地显示「已同步 6 个模型。」，River/ZCode 登录按钮 `enabled=true`。

另修一个实现登录时发现的真实安全缺陷：宿主脚本里对 `node:child_process` 的赋值式禁用对 ESM 无效（实测包仍能 spawn）；已改为 Node 权限模型（只读包目录、禁写/禁子进程；枚举禁网；chat/hook/auth 显式放网），`spawn` 探针返回 `ERR_ACCESS_DENIED`，全量测试通过。

## 10. 2026-12-02 插件页/商店重做（对照参考项目）

用户指出插件页太简略、进入不取最新信息、没有更新，商店不好用。已按参考项目 `plugins.js` 重做，仍沿用本仓库 page/panel/button 框架：
- 已安装：一包一行、类型/社区/连接状态、自动检查更新、每行更新/全部更新、10 分钟内目录自动刷新；详情抽屉保留 README 与版本回滚。
- 发现：今日推荐、下载最多（npm 周下载）、替代内置、分类计数、来源/排序/搜索、分架卡片、一键安装并启用、已装未登录的「登录」回到已安装页。
- 后端新增 `/api/v1/market/stats`（npm search 批量查询，1 小时缓存），并修正 `replaces` 字符串/数组形状与「更新可用」应按活动版本比较。
- 边界：任意 npm/GitHub/本机目录安装未开放（只收目录内包并校验 sha512）；国内镜像仍由部署环境变量控制；GitHub tagged 目录未并入。
- 证据：后端 43 套件、前端 252、契约 74/89；浏览器实测 Qoder 0.2.84→0.2.85 更新成功且横幅消失。

## 11. 2026-12-02 插件商店三项落地

- **国内镜像开关**：迁移 028 持久化；npm registry / dist / npm search 按开关选主源或镜像，主源保留为回退；发现页开关切换即重取。
- **任意 npm 安装**：`allow_unlisted` 显式同意；精确版本 + sha512 + 包身份校验；类型由 `magpie.kind` 或隔离宿主枚举判定，未知不装；不自动启用，标「未审查」；安装脚本不运行。
- **GitHub tagged 目录**：`/market/tagged` 懒加载、去 data 图标、1h 缓存；发现页「GitHub 标签」来源只展示，GitHub-only 不可安装并说明原因。
- 边界：本机文件夹安装不做；GitHub 不构建；镜像不改 `registry.json` 地址。
- 证据：后端 45 套件、前端 257、契约 76/92；浏览器实测镜像开关与重启持久化、三项 UI；schema 28 备份/verify 通过。

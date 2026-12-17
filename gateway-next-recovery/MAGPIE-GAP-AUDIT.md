# 与 magpie 参考项目的差距审计（插件重点）

> 2026-12-02 更新三：B 型闭环最后一环补上——绑定账号的 package 连接此前 sync 仍走 api_key（QuickJS 跑不了
> node:* 包），**登录了也没有模型**、chat 路由 404。现走 Node 宿主的账号驱动 `provider.models` 钩子；
> 并支持 `x-gateway-account` pin 指定账号（跨 provider 拒绝）。表中「provider.models 活钩子 🟡」现已 ✅。
>
> 2026-12-02 更新二：B 型「流式」此前是 `resp.text()` **全量缓冲**（能回 SSE 但不是流）。已改为三层真流式
> 并用扣帧+计时证明（FIRST 0.28s / SECOND 3.28s）；补 checkin `until`/captcha 结算语义与 `auth.keepAlive:false`。
>
> 2026-12-02 更新：补齐上轮的实测欠账——search 端点（此前只有宿主 op）、钩子/tools/middleware 端到端测试
> （plugin_hooks.rs 6 过）、模型 free/rate 上 UI、同 provider 多实现冲突提示；并修掉两个真实缺陷
> （宿主临时目录 PID 冲突、package_chat 吞错误详情）。详见 CHANGELOG 2026-12-02 条目。
>
> 2026-12-01 晚更新：用户要求「全部都做」后，下表 ❌/🟡 大部分已落地（见 CHANGELOG 同日「全面对齐」条目）：
> 续期退避/保活/401 区分、free/rate、G4 负例、withdrawn/licence、B 型原包 fetch、usage/checkin/options/import
> 端点+UI、全 kind 安装、MCP tools、middleware、checkin 循环。**仍开放**：page/agent 的 UI 渲染/CLI 编排
> （中转网关范围外，已诚实标注）、prefer/同 id 冲突提示（连接锁实现部分替代）、真实平台验收。
> 下表保留为审计基线；✅/🟡/ 为审计时点状态。

> 2026-12-01 · 逐项以**本仓库代码 grep/读码**为准（不信文档自报），对照 `magpie_docs/`
> （provider-plugins.md / plugin-tools.md / plugin-runtime.md / repo_README.md）与包源码。
> 状态：✅ 已对齐 / 🟡 部分 / ❌ 未做 / ⛔ 产品范围外（明确不做）。
> 计划归属指 `PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md` 的 G0–G6。

## 0. 结论速览

插件「发现/安装/启停/回滚/登录枚举」这条管理链已基本对齐 magpie；**最大的洞在「运行」**：
原包的 `loader/fetch`（B 型请求执行）、`provider.models` 活钩子、以及 usage/checkin/options/import
等「插件拥有」的运行时能力都还没接。其次是宿主生命周期负例（G4）与版本治理（min/withdrawn/licence）。
非 Provider 能力（tools/page/middleware/agent/search）属 G5，目前只声明能力词、安装门仍只收 provider。

## 1. 插件管理与发现（已基本对齐）

| 能力 | magpie | 我们 | 状态 | 证据/缺口 |
|---|---|---|---|---|
| 市场发现/分类/搜索 | registry + Discover | MarketDrawer 分类 chips+搜索 | ✅ | market.test 13 |
| 精确版本+sha512 校验安装 | npm/dist+integrity | install 校验 sha512/身份 | ✅ | packages.test |
| 重复安装/版本不存在 | 409/404 | 409/404 | ✅ | duplicate_versions… |
| 启用/禁用/删除/回滚 | on/off/rm/rollback | enable/disable/remove/rollback | ✅ | packages.rs:466-701 |
| 更新检查 | hourly update | /market/packages/updates | ✅ | package_updates.rs |
| 登录按钮全量（运行工厂） | host init provides | Node sidecar methods 枚举 | ✅ | 12 按钮含 team；enumerate.mjs |
| README/详情 | README+facts | detail readme+providers_runtime | ✅ | detail 端点 |
| 安装脚本不执行 | 不跑 install | has_install_scripts 仅记录 | ✅ | 只解析数据 |
| **licence 展示/校验** | GitHub listing licence | 仅存 manifest.license，不展示/不 gate | 🟡 | provider-plugins.md「A GitHub listing's licence」 |
| **最低版本 min / withdrawn** | mover.min + withdrawn 拒装 | 无 min/withdrawn 概念 | ❌ | 我们无 built-in 迁移，但包治理缺 min/withdrawn |
| **prefer/同 id 冲突** | prefer map + Clash 两行 | 无 prefer/clash（连接显式锁实现，部分替代） | 🟡 | 我们靠连接锁实现，不需 prefer，但无冲突提示 |
| **非 provider 包安装** | tools/page/middleware/agent 可装 | 安装门只收 provider（packages.rs:394） | ❌(G5) | 能力词已声明但无落点 |

## 2. 插件运行时（最大的洞，G3/G4）

| 能力 | magpie | 我们 | 状态 | 证据/缺口 |
|---|---|---|---|---|
| describe/config（QuickJS） | host config | provider-host describe | ✅ | provider_host_api.rs |
| **provider.models 活钩子（A 型）** | models(provider,{auth}) | models 模式 QuickJS+宿主中介 fetch（白名单单源） | 🟡 | models_mode.rs；仅 api_key 驱动，Node 包跑不了、无订阅账号续期驱动/freeView 重登 |
| **loader/fetch 原包执行（B 型 chat）** | plugin.Fetch 拥有请求 | chat 仅第一方 adapter；无 chat exec 模式 | ❌(G3) | models 的中介 fetch 只服务模型钩子，不服务对话 |
| 模型元数据 free/rate/capabilities | free/rate/outputs/serviceTiers | 连接侧读 free/modalities/reasoning，但 host Model 结构体**丢弃 free/rate**（永远默认）；rate/outputs/serviceTiers 无 | 🟡 | models_mode.rs Model 无 free/rate 字段 |
| **usage 钩子** | auth.usage→Usage 卡 | 无 /usage 端点 | ❌(G5) | lib.rs 无 usage 路由 |
| **checkin 钩子** | auth.checkin 每日 | 无 checkin 执行 | ❌(G5) | 能力词有、无实现 |
| **options 开关** | auth.options | 包级 options 编辑（033） | ✅ | 包声明 `magpie.options` 可编辑并传给 middleware/策略/钩子；auth 级开关仍无 |
| **usage 卡按钮** | auth.action | 无 | ❌ | usage 卡的按钮动作（充值/重置链接）尚未实现 |
| **import/keyless/single/cli** | auth.import/keyless/single/cli | 无 | ❌ | 仅 device/pat/password |
| ~~calls（外部调用计数）~~ | 官方文档无 `auth.calls` | — | 误记 | 2026-12-04 核对 usemagpie.ai/docs/plugins：auth 的钩子是 methods/loader/usage/refresh/checkin/action，没有 calls；此行为早期误读，按「已对齐」处理 |
| **load 上报** | magpie.load | 无 | ❌ | |
| **decision API / searchesItself / tiers** | 插件决策/自搜/服务层 | 无 | ❌ | |

## 3. 宿主隔离与生命周期（G4，部分）

| 能力 | magpie | 我们 | 状态 | 证据/缺口 |
|---|---|---|---|---|
| 子进程隔离+超时+内存 | Bun host 20s/64MB | QuickJS 10s/64MB；Node 20s | ✅ | main.rs:198-201 |
| 禁网/禁 spawn/禁写（枚举） | host 约束 | enumerate.mjs fail-closed | ✅ | |
| **每插件并行加载/卡死不拖垮** | loadPlugins 并行 20s | 串行 describe；无「卡死不拖垮」负例 | 🟡(G4) | |
| **崩溃/取消/重启/回滚失败负例** | 大量 test | 仅 provider_host_api 正例 | ❌(G4) | 计划 G4 明确未做 |
| **进程树 reap（子进程不泄漏）** | proc.Tree/job | Node child kill+wait，无树杀 | 🟡 | 枚举 spawn 已禁，风险低 |
| **代理 per-fetch/LAN 绕过/重定向同源** | proxyFor/onLAN/sameOrigin | 客户端禁代理禁重定向（更严） | 🟡 | 我们更严但缺「同源跟随」语义 |
| **Bun 下载/不可运行诊断** | bunTarget/musl/wontLoad | 用系统 Node，无下载/诊断 | 🟡 | 无 Node 时回退静态（已诚实） |
| **路径插件编辑热重启** | checkList/seenStamp | 无（安装制，非路径制） | ⛔ | 产品不採用路径插件 |

## 4. 账号/续期/路由（部分对齐）

| 能力 | magpie | 我们 | 状态 | 证据/缺口 |
|---|---|---|---|---|
| 设备/PAT/企业登录+续期 | auth.methods/refresh | 9 方法+job/device 续期 | ✅ | qoder-family 集成 |
| 401 刷新重试一次 | staleAccess/renew | refresh_from_401 | ✅ | execution.rs:190 |
| **401 模型不服务≠登出** | modelOnly401 kept | 无此区分 | ❌ | 会把模型 401 当登出 |
| **空闲保活 KeepPluginsSignedIn** | 到期即续（idle） | 仅请求前 60s  proactive | 🟡 | 无独立保活循环 |
| **续期失败退避 30s→30min** | RENEW_RETRY | 无退避 | ❌ | 失败即标记 |
| **号池/冷却/降级链** | fallback/rest | 有号池+冷却+降级 | ✅ | 既有 |
| free 组 | free/rate | free_candidates | ✅ | groups.rs |
| **账号 pin/列出（X-Magpie-Account）** | accounts list+pin | 无 | ❌ | |

## 5. 非 Provider 能力（G5，范围待定）

tools(MCP)/page/middleware/routing-strategy/agent/search 均 ❌（能力词已声明、无执行落点）。
magpie 把这些开给社区插件；我们的网关定位是「中转」，**tools/page/agent 是否要做属产品决策**，
不应默认全抄。建议 G5 只挑与中转相关的（middleware/路由策略/search），其余明确 ⛔。

## 6. 建议优先级（插件侧）

1. **G3-B 原包 fetch 执行**（Node sidecar _exec_ 模式，带代理/超时/凭据隔离）——兼容的核心洞。
2. **G4 宿主负例**（卡死/崩溃/取消/回滚失败/并发切换）——G3 启用前的门槛。
3. **provider.models 活钩子 + freeView 重登**——模型列表真实化。
4. **续期退避 + 空闲保活 + 401 模型区分**——账号健康，小改大收益。
5. **版本治理 min/withdrawn/licence 展示**——安装安全。
6. G5 非 Provider 按产品决策挑选。

## 7. 诚实边界

- 以上 ✅ 多为**模拟/机制验证**；真实平台验收仍需操作者授权（REQUIREMENTS §10）。
- 「我们更严」（禁代理/禁重定向）是安全选择，不算缺陷，但与 magpie 语义不同，接 B 型 fetch 时需重新决策。

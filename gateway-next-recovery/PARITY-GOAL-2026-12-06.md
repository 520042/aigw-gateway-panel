# 目标：满足项目要求 + 参考项目的绝大多数功能（2026-12-06 设定）

## 目标定义

"符合项目要求" = `REQUIREMENTS.md` 的冻结条款与 `REQUIREMENTS-LEDGER.md` 的记录逐条成立，且不得用"已实现"掩盖未验收项。
"绝大多数功能" = 参考项目（magpie）插件与网关能力表中，**网关进程内可实现**的部分全部落地；桌面应用独有的部分（Library、托盘/TUI、pi 运行时等）明确列为范围外并写明理由。

量化口径沿用 `PLUGIN-GAP-2026-12-05.md` 的逐项表（约 66 项）。**全量功能/架构对比（20 个域、含参考本机配置与真实账号实测）见 `FULL-COMPARISON-2026-12-06.md`。**
- 已对齐 ✅：约 40 项
- 部分 🟡：约 16 项
- 缺失 ❌：约 8 项（其中 3 项是架构级/桌面专属）
- 不适用 —：约 2 项

目标：把 ❌ 中**网关内可做**的全部清零，把 🟡 提升为 ✅ 或给出不可做的证据；最终 ✅ ≥ 85% 且剩余全部为"范围外且已说明"。

## 工作流（按顺序推进，每项完成才算数）

| # | 工作项 | 现状 | 验收 |
|---|---|---|---|
| W1 | `provider.models` 播种 models.dev 目录 | ✅ 2026-12-06 | host 测试继承 limit/cost；存储按 provider 隔离 |
| W2 | `auth.action` + `usage.actions`（用量卡按钮） | ✅ 2026-12-06 | 读取声明的 `actions` + `/usage/action` 端点 + 宿主 `action` op + 抽屉按钮；`plugin_hooks` 与 `providerConnections` 测试 |
| W3 | agent 插件 `yaml`/`toml`/`env` 格式 | ✅ 2026-12-06 | `configdoc.rs`；5 项单测 + YAML apply/restore 集成测试 |
| W4 | page：`openPlugin`、面板、菜单项、`replaces` | ✅ 2026-12-06 | 控制台四槽位（agents 在插件页「Agent 应用」页签）+ provider/agent 行菜单 + usage/routing 接管；失败回退与 2400px 上限；`page_reads.rs` 3 项 + 前端 8 项（5 + 3）。`sessions`/`library` 范围外 |
| W5 | 中间件与 `strategies`/`onUsage` 共用一个加载器（P3） | 🟡 部分 2026-12-06 | 已统一**数据**：三者读同一份 `effective_options`，`onUsage` 也带包 id 读同一存储（顺带修掉 usage 行里被 null 覆盖的 `cost`）。**运行时状态不合并**：策略仍在 warm Node 子进程（500ms），中间件在进程内 QuickJS；同一模块的 `strategies` 与 hooks 不共享模块实例。理由：策略模块可用 Node API，QuickJS 不能；按请求共享还需把 request id 穿过选路层。参考的 20ms 进程内预算我们从策略落地起就写明为 500ms 跨进程。 |
| W6 | 项目要求回扫（冻结条款逐条核对） | ✅ 2026-12-06 | `REQUIREMENTS-LEDGER.md` 新增 W6 段：12 条硬约束逐条给代码/测试证据；P0–P9 状态与缺口；两处受控 `127.0.0.1` 例外写明 |
| W7 | 剩余评估：pi 包、单文件插件、TypeScript、决策 API、搜索上游 | ✅ 2026-12-06 | pi 包安装时 `PI_PACKAGE_UNSUPPORTED` 拒绝（测试）；其余四项的裁定与替代写进 `PLUGIN-GAP-2026-12-05.md` §12 |

## 收尾状态（2026-12-06）

- W1 / W2 / W3 / W4 / W6 / W7：完成（证据见各自行与 `CHANGELOG.md`）。
- W5：**数据面完成**（中间件、策略、页面、`onUsage` 读同一份选项存储；usage 行的 `cost` 不再被 null 覆盖）；**运行时合并明确不做**——策略模块允许 Node API，QuickJS 跑不了；按请求共享模块状态要把 request id 穿过选路层，收益只有「同一包同时导出钩子与策略」一种写法。这条差异在 `PLUGIN-GAP` §9.5 与 `PLUGIN-GAP` §12 写明。
- 参考功能里仍不支持的：`sessions`/`library`（桌面页面，范围外）、pi 运行时、TypeScript 直跑、单文件插件、决策 API。`agents` 槽位/`agent` 菜单与 `routing` 接管已落在控制台（Agent 页签 / 模型页的分组位置），见 `PLUGIN-PAGE-CONTRACT.md`。
- 插件作者文档：`PLUGIN-PAGE-CONTRACT.md`（桥、`await magpie.ready`、面板槽位、菜单、`replaces`、文件与选项规则、本网关差异）。
- 真实调用验收仍缺：API 源与订阅源没有真实账号；只有 web-glm 一条链路有真实调用证据。**P9 未达成**。

## 范围外（须在文档与界面上写明，不假装支持）

- **Library**（instructions/MCP 路由/技能分发）：桌面应用的资产库，网关没有"给 agent 发资产"的位置。
- **托盘 / TUI / 菜单栏**：桌面宿主 UI。
- **pi 包运行时**：需要 pi 的 loader 与 Bun 生态；网关的子进程宿主不提供，且不是插件协议的一部分。
- **TypeScript 直跑**：Node 宿主只执行已编译 JS；与参考的 Bun 差异，安装时明确说明。
- **单文件插件**（无 package.json 的 `*.middleware.js` 直接加载）：安装制与路径制的差异；以包为安装单位。

## 完成定义（每一项通用）

1. 代码 + 测试（正例 + 负例，协议类带未知字段/事件拒绝）。
2. 契约同步（生成器里改，不手改生成物）；前端类型与 zh/en 文案成对。
3. `verify` 通过（看 `build_exit=0`，不是"日志里没 FAILED"）。
4. 有界面变化时：浏览器实测 1280/390、zh/en，截图 + DOM 双证据。
5. `CHANGELOG.md` 四段：改了什么/为什么/证据/剩余；差距表相应行更新。

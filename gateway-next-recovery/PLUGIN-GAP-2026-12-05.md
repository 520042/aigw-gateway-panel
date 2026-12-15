# 插件与插件服务：与 magpie 的差距（2026-12-05 复核）

对照来源：`https://usemagpie.ai/docs/plugins`（当日抓取的整页，章节与原文一一对应）。
方法：逐节读原文，再在仓库里找实现；**只有代码或测试能证明的才记「已对齐」**，找不到实现的记「缺失」，实现不同但等价语义的记「不同（可用）」。
本文件只记录事实与差距，不含计划承诺；每项都给了证据位置。

## 0. 本次复核发现的两处「文档说做了、代码没做」

1. **`onRequest` 只接在 Chat 入口**：CHANGELOG 写过「接在 Chat 与 Messages 入口」，实际 `hooks::on_request` 只有 `chat.rs:67` 一处调用。本轮已修：`/v1/messages` 也会跑（Anthropic 形状的 body），并补了集成测试。
2. `ctx.key` 只有 `{id}`，`ctx.agent` 恒为空。本轮已改为 `{id, name}`（key 的标签）与 `ctx.agent = X-Magpie-Agent`。

## 1. 打包、安装、发现

| 能力（原文） | 我们 | 状态 | 证据 |
|---|---|---|---|
| npm 包、git 仓库、文件夹安装 | npm + `github:` spec 安装；无「从文件夹安装」 | 🟡 | `packages.rs install`；`market.rs` |
| 单文件插件（`*.hooks.js` / `*.middleware.js` / `*.agent.js`） | 必须以包为单位安装（要求 package.json）；裁定见 §12 | ❌ | `materialize::package_dir`；`entry.rs` |
| TypeScript 直接运行（Bun） | Node 宿主，只能跑已编译 JS；`.ts` 不执行、不转译；裁定见 §12 | ❌ | `entry.rs` 只解析 `.js/.mjs` |
| `magpie.hooks` / `gateway` / `agent` / `page` / `provider` / `tools` / `search` 各类包 | 均有落点 | ✅ | `hooks.rs`、`strategies.rs`、`agent.rs`、`pages.rs`、`plugin_tools.rs` |
| `magpie.middleware` 包 | ✅ 进程内 QuickJS 执行（`onRequest`/`onAccount`/`onProvider`/`onEvent`/`onResponse`，250/50ms 预算、fail-open）；别名 `magpie.gateway` 见 §9.5 | ✅ | `middleware.rs`、`tests/middleware.rs` |
| pi 包（`pi.registerProvider`） | 不支持：安装时 `PI_PACKAGE_UNSUPPORTED` 拒绝（网关没有 pi 运行时/Bun） | ❌ | `packages.rs pi_package`、`tests/packages.rs` |
| 社区 registry 列表、README、图标、许可证 | 有（含 withdrawn、license 展示缺失） | 🟡 | `market.rs`；`MAGPIE-GAP-AUDIT.md` |
| `magpie://plugin?name=` 深链 | 无（控制台内安装） | — | 桌面应用能力，非网关必需 |
| provider id 冲突规则（`-plugin` 后缀、`prefer`、`use`） | 无；连接显式锁实现，冲突无提示 | 🟡 | `provider_connections.rs` |
| 安装前展示它会读什么（页面 permissions、工具名） | 插件行展示 kind/providers 与菜单项；页面权限在打开时展示 | 🟡 | `pages.rs`、`Plugins.tsx` |

## 2. Provider 与模型

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| 声明 provider、`config` 钩子、`provider.models` 钩子 | 有（QuickJS + 中介 fetch） | ✅ | `models_mode.rs` |
| **models.dev 作为 `provider.models` 的起点**（`If models.dev lists that id, magpie starts from its entry`） | 导入价目时同份目录落库（迁移 038）；调用钩子时按 provider 播种，键为模型 id | ✅ | `models_mode.rs`、`prices.rs`、`provider_host.rs`；host 测试 |
| 账户各自的模型列表 | 有（按账号拉目录） | ✅ | `provider_connections.rs sync` |
| 模型元数据 free/rate/cost | free/rate 有；cost 本轮接入（目录声明 → 快照） | ✅ | `models_mode.rs`、`prices.rs` |
| provider 不可达时的处理 | 失败按成员不可用换下一个；无「vendor 自报」路径 | 🟡 | `routes.rs plan_targets` |
| `chat.headers` 钩子（按 agent/会话加头） | 有（B 型 package chat 宿主） | ✅ | `chathost.mjs`、`packages.rs` |
| 决策 API（System One）/ 插件自搜 / 服务层 | 无 | ❌ | 无 |
| 模型负载上报（`magpie.load`，含按账号） | 有（GW-LOAD + 5 分钟新鲜度） | ✅ | `provider_timer.rs`、`metrics.rs` |

## 3. 登录与账号

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| API key / 设备码 / 浏览器 PKCE / 密码 / PAT / Cookie | 有（按平台） | ✅ | `login.rs`、`device_flow.rs`、`oauth.rs` |
| 登录前提问（prompts）/ `validate` / `callback` | 有（登录抽屉的动态表单） | ✅ | `login.rs`、`LoginDrawer.tsx` |
| 账号列表、pin、`X-Magpie-Account` | 有 | ✅ | `chat.rs apply_account_pin` |
| `auth.refresh` 续期、退避、保活 | 有 | ✅ | `subscriptions.rs` |
| `auth.usage`（plan/windows/resets/balance…） | 有窗口/余额等；**`actions` 字段丢弃** | 🟡 | `provider_connections.rs` usage 解析 |
| `auth.checkin` 每日签到 | 有（claim/done/failed…）；无 `streak`、无 `captcha` 之外的细分 | 🟡 | `checkin_ledger`、`provider_host.rs` |
| `auth.action`（用量卡按钮，`{url}` 或 `{message}`） | 用量卡按钮：`auth.usage.actions` 进缓存与接口，`POST …/usage/action` 只接受最近一次读数声明过的 id（未声明的 422，绝不到 vendor），按钮只在点击时运行 | ✅ | `allowance.rs`、`provider_connections.rs`、`Providers.tsx`；`plugin_hooks.rs` |
| `auth.import` / `signOut` / `take` | import 有；signOut 有（删除连接/账号）；take 无 | 🟡 | `provider_connections.rs` |
| 登出状态事件（`onSignIn`，含 `ending`） | 有 `signed-out`；无「三天内到期」的 `ending` | 🟡 | `hooks.rs observe_sign_in` |

## 4. 请求路径

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| 失败换下一个、同组跨账号 | 有（首字节前） | ✅ | `execution.rs`、`chat.rs` |
| 模型级 401 ≠ 凭据失效（`X-Magpie-Sign-In`） | 有 | ✅ | `error.rs`、`anthropic.rs` |
| 调用方标签（agent / purpose） | 有（记录 + 展示 + 成本归集） | ✅ | `attribution.rs`、`insights.rs` |
| `ctx.caller`（`{agent,name,via}`）给插件 | 无；`caller: {}`，`agent` 用请求头标签（不是 magpie 的内部 agent 身份） | 🟡 | `hooks.rs request_context` |

## 5. Gateway middleware（最大的缺口）

原文：中间件在**网关进程内**（moejs）跑，逐事件钩子约 1µs；我们所有插件执行都在子进程，一次往返是毫秒级。这决定了下表里的 ❌ 不是「没写」，而是**当前架构跑不动逐事件钩子**。

| 钩子 / 能力 | 我们 | 状态 | 说明 |
|---|---|---|---|
| `onRequest(body, ctx)`，**允许改 model**（改了就换路由）、`ctx.reject(status,msg)` | 已实现：进程内 QuickJS，每包 2 个 worker 线程各持一个已编译模块；250ms 中断、fail-open、选项每次读 | ✅（本轮） | `middleware.rs`；`tests/middleware.rs` 6 项 |
| `onAccount(account, ctx)`，`{skip:true}` 跳过账号，`ctx.account` | Chat 入口已接：ref 为 HMAC（安装期密钥，跨重启稳定、每中间件不同）、`{skip:true}` 写入 skip 轨迹且不冷却；`ctx.account` 后续钩子暂未回填 | 🟡 | `chat.rs`、`middleware.rs` |
| `onProvider(body, ctx)`（`ctx.provider`：id/name/account/model/origin），每次尝试各调一次 | Chat 入口已接：每次候选从 onRequest 的 body 重新开始，只影响该次尝试 | ✅ | `chat.rs`、`middleware.rs` |
| `onEvent(event, ctx)`（逐 SSE 事件，可改/丢弃，`events` 过滤，50ms 预算） | Chat 与 Messages 两个入口都已接（逐事件、`events` 按名过滤、`null` 丢弃、50ms 中断） | ✅ | `chat.rs`、`anthropic.rs`、`middleware.rs` |
| `onResponse(body, ctx)`（非流式整包） | 两个入口都已接（整包可改，`ctx.status` 可见；Messages 侧含“上游流式、客户端非流式”的聚合路径） | ✅ | `chat.rs`、`anthropic.rs` |
| `ctx.state`（一次请求内共享）、`ctx.options`（本包选项） | 中间件 `state` 按请求共享（请求 id 键 + 同键同 worker + 请求结束清除 + 5 分钟 TTL）；`options` 每次读 | ✅ | `middleware.rs`、`tests/middleware.rs` |
| 钩子失败按「不存在」继续（250ms/请求、50ms/事件、1s 加载） | hooks：1s/钩子、2–10s 链；失败继续 | 🟡 | 预算数值不同 |
| 每个中间件的调用数、平均耗时、失败数、最后错误 | 有：`middleware`/`middleware_failures` 计入同一份按包统计，插件页显示「中间件 N 次（M 失败）· 平均 X ms」 | ✅ | `plugin_stats.rs`、`Plugins.tsx` |
| 同一模块导出 `strategies` + `onUsage`（`*.gateway.js`） | 有 | ✅ | `strategies.rs` |
| 现成中间件（param-override / model-map / system-prompt / word-guard / think-tags） | 装了也不会生效（无运行器） | ❌ | — |

## 6. 工具（MCP）

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| `/mcp/magpie/tools`（Streamable HTTP）、工具名 `<短名>_<tool>`、55 秒 | 有（本机 agent 可直接接） | ✅ | `mcp.rs`、`plugin_tools.rs` |
| 调用计入网关 key 限制 | 走同一鉴权；无按 key 配额（产品不做配额） | 🟡 | `mcp.rs` |
| 每个插件的独立 MCP server、Library 的 MCP 路由、按 agent 开关、`Hide from agents` | 无（无 Library 概念） | ❌ | 桌面应用能力 |

## 7. Agent 插件

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| `agent` 描述符 + `connect` 写配置（预览→确认→备份→写→还原） | 有；**仅 JSON** | 🟡 | `agent.rs` |
| `format`：yaml / toml / env | 三种都能编辑：TOML 经 `toml_edit` 保留注释与格式（对象写成表、TOML 解析失败则一字不动）；YAML 行级编辑（替换值保留行内注释、追加扁平键、新文件可建嵌套；已有文件里缺父级的嵌套路径明确拒绝）；ENV 保留注释、`export` 前缀、追加缺失键；都不支持的写回原因可见 | ✅ | `configdoc.rs`、`agent.rs`；`configdoc` 单测 + `agent_config` 集成测试 |
| `startup`（默认模型写另一个文件）、`library`、`launch`、`prefix`、`ua`、`icon`、`notice` | 识别 `library/launch/notice/prefix`，`startup` 解析存在；`ua/icon` 未用 | 🟡 | `agent.rs` |
| 拒绝覆盖 magpie 自己的 agent id | 无此概念（我们无内置 agent） | — | — |

## 8. 页面（page 插件）

| 能力 | 我们 | 状态 | 证据 |
|---|---|---|---|
| 沙箱 iframe、`sandbox="allow-scripts"`、CSP、`_magpie/bridge.js` 由网关提供 | 有 | ✅ | `pages.rs`、`PluginPage.tsx` |
| `magpie.ready`（**promise**，10 秒不答判为无响应） | 既是 promise 也是函数（thenable），两种写法都可用 | ✅ | `pages.rs BRIDGE_JS`（本轮修） |
| `magpie.theme` / `magpie.onTheme(fn)` | 有 `onTheme` 与 `theme.{dark,lang,tokens}`；保留 `theme.current`/`theme.onTheme` 旧形状 | ✅ | 同上 |
| `magpie.options.get/set`（1 秒一次） | 有；经页面会话的 `/options` 端点读写，和中间件/钩子读的是**同一份**服务端存储（不再是控制台 localStorage 的副本） | ✅ | `pages.rs page_options/save_page_options`、`tests/page_reads.rs` |
| `magpie.read("usage:summary" \| "providers:list", params)` | 接受参考名字（含 period 与 20 个模型），同时保留旧名字；权限可写顶层或 `magpie.permissions` | ✅ | `pages.rs read`（本轮修） |
| `magpie.openPlugin(name)` | 有：桥 → 控制台领域的安装 sheet（显示版本与说明，未按下 Install 前不装；1.5 秒限流；目录外的包显式标未审查） | ✅ | `pages.rs BRIDGE_JS`、`usePluginBridge.ts`、`PluginSheet.tsx`、`pluginPanelsAndSheet.test.tsx` |
| `magpie.panels`（≤8，`agents`/`usage`/`settings`/`provider`） | usage → 活动页末尾、settings → 插件页、provider → 连接卡（展开时挂载）、agents → 插件页「Agent 应用」页签末尾；失败/10 秒不应答显示「{name} 停止了工作」+ 重试；高度按页面自报、上限 2400px。面板要像参考一样 `await magpie.ready`（不调用会被判 10 秒超时） | ✅ | `pages.rs panels`、`PluginPanel.tsx`、`tests/page_reads.rs`、`tests/pluginAgentAndRouting.test.tsx`、`.local/w4/` 截图 |
| `magpie.page.replaces`（sessions/library/routing/usage） | `usage` 接管活动页；`routing` 接管模型页里的分组与别名（模型目录保留）；sessions/library 范围外 | ✅（两项范围外） | `pages.rs`、`App.tsx`、`ConnectionModelsAndGroups.tsx`、`tests/pluginAgentAndRouting.test.tsx` |
| 菜单项（`actions` + `magpie.onAction`） | provider 行与「Agent 应用」行都有右键菜单；页面未注册处理函数时在桥内排队等它 | ✅ | `pages.rs actions`、`Providers.tsx`、`Plugins.tsx`、`usePluginBridge.ts`、`tests/page_reads.rs` |

## 9. 其它

| 能力 | 我们 | 状态 |
|---|---|---|
| 宿主协议（`init/providers/prompt/authorize/load/fetch/usage/check/import/take/signOut/reload`） | 自有行协议（`run/list/usage/ping` 等），非同一协议 | 🟡 内部差异，不影响包 |
| 沙箱：禁网/禁写/禁 spawn、超时、内存上限 | 有 | ✅ |
| 插件崩溃/取消/重启/回滚失败负例 | 正例为主，负例少 | 🟡 |
| 插件 CLI（`magpie plugin --json` / `login` / `provider test` / `quota`） | 无 CLI；控制台有等价能力 | 🟡 |
| 搜索（复用登录态） | search 类包的工具经 MCP 暴露；无「搜索请求」入口 | 🟡 |

## 9.5 参考实现：中间件到底怎么跑的（`docs/subsystems/gateway-middleware.md`）

这是实现级文档（不是给插件作者的页面文档），要点逐条：

- **一个文件，三种能力**：`magpie.middleware` 或别名 `magpie.gateway`，或 `*.middleware.js`/`*.gateway.js`。同一个模块可以同时导出 `onRequest/onAccount/onProvider/onEvent/onResponse`、`strategies`、`onUsage`。`magpie.gateway` 不是「只放策略」，它就是中间件的别名——我们把两者拆成「hooks 宿主」和「策略宿主」是按文件猜的，语义上不对。
- **引擎与生命周期**：跑在网关进程内的 **moejs**（纯 Go 的 JS 引擎，通过 test262）。模块**每次加载只编译一次**（`internal/jsmod`），每个中间件一个 `sync.Pool` 的 runtime；一次请求借一个 runtime，**该请求的所有钩子共享 `ctx.state`**，结束归还。策略与 `onUsage` 也共用这个 runtime 与模块状态，一次只跑一个调用。
- **请求路径**（顺序固定）：`serveAgent` → 异步 hooks（Bun）→ 每个 `onRequest`（body 是 agent 自己的 API；返回对象替换，`undefined` 原样；`ctx.reject(status,msg)` 立刻停链并按 agent 协议报错）→ 选路 → 每个候选：先 `onAccount`（订阅账号、**在任何重置换额/构造 body/发送之前**）→ 再 `onProvider`（**每次尝试都从 onRequest 留下的 body 重新开始**，所以只影响这一次尝试；带 `ctx.provider.origin`，无 path/query/userinfo）→ 发送 → 回来时若有 `onEvent`/`onResponse` 则包一层 writer。
- **事件**：SSE 拆成事件；data 是 JSON 对象的才交给 `onEvent`（`export const events` 按事件名过滤）；返回对象替换、`null` 丢弃、`undefined` 原样；`[DONE]` 与非对象 data 直接过；`Content-Encoding` 存在（压缩）则整个回复原样传递，不解析。整包 JSON 回复缓冲后交给 `onResponse`。
- **账号 ref**：`onAccount` 的 `account.ref` 是 HMAC-SHA256(中间件名 + 账号的 agent/user/plan) 的前 16 字节十六进制，密钥是安装时生成一次的 `account-ref.key`——跨重启稳定、每个中间件不同、不可逆推邮箱；plan 变了 ref 就变。`{skip:true}` 跳过该账号（不冷却、不计失败），第一个 skip 生效，后面的中间件不再问；全部跳过就报「没有可用成员」，不 fail-open。
- **预算与失败**：`onRequest`/`onAccount`/`onProvider`/`onResponse` 各 250ms，每个事件 50ms，加载 1s；超时会被中断。抛错、返回非对象、被中断 → **当作不存在**（请求/事件原样）；`onAccount` 失败或返回 null → 用这个账号，只有 `{skip:true}` 跳过。失败计数 + 最后错误 + 每分钟最多 60 行日志。策略 20ms（含等 runtime），失败按列表顺序；`onUsage` 250ms、请求从不等待它。
- **重载**：plugins.json 或中间件文件变化，**最迟 1 秒后的下一个请求**生效。
- **不进中间件的请求**：magpie 自己的请求（标题、分类器、搜索、图片描述）直接走 `serve`；agent 请求处理过程中发起的搜索/图片描述挂在同一请求上但**会把中间件摘掉**——因为一个 runtime 不能被两个 goroutine 同时用，他们踩过 `concurrent map read and map write`。
- **用量行**：`onUsage` 收到白名单字段（时间、agent、provider/account/key、模型、tokens、ms、ttft、状态、错误类型、tries、cost），1024 队列 + 单 worker，满了丢弃并计数。
- **实测成本**：真实 Claude Code 下 **每事件 1–1.6µs**，改写 ~80KB 请求体的 `onRequest` **0.2–0.7ms**，`BenchmarkEvent` 0.9µs / 11 次分配。

### 对我们的含义

1. 我们「每请求借一个 runtime、ctx.state 存活到回复结束」这件事，用 rquickjs（workspace 已有，provider host 在用它）可以一比一做到：QuickJS 每 runtime 持有一个已编译模块，借还即请求生命周期；`set_interrupt_handler` 能实现 50/250ms 中断；没有 fetch/timer 恰好符合中间件的约束。
2. 子进程行 RPC 的往返在本机是 **~1ms 量级**，500 个事件就是 0.5–1s，与 50ms/事件 的预算完全不匹配——`onEvent` 只能进程内做。
3. 因此上一轮说「进程内引擎工作量和风险都大」需要更正：**引擎依赖已经在树里**，主要工作量在（a）QuickJS 的 ES module loader（只允许包内相对导入）、（b）runtime 池与请求生命周期、（c）onAccount/onProvider 接进候选循环、（d）事件 writer 包装与压缩旁路。风险点是 QuickJS 在网关进程内崩溃会影响主进程（moejs 用 Go 的内存安全规避，QuickJS 是 C；需要 panic/abort 隔离与内存上限），这是与子进程方案最大的取舍。
4. `magpie.gateway` 是中间件别名：正确做法是**一个模块加载器**同时暴露 hooks/strategies/onUsage；我们现在按 `magpie.hooks` 与 `magpie.gateway` 分两个宿主加载，同一个文件写两种能力时会被拆开跑、模块状态不共享。

## 10. 结论（按影响排序）

1. ~~**Gateway middleware 整体缺失**~~：全部钩子（`onRequest`/`onAccount`/`onProvider`/`onEvent`/`onResponse`）已在进程内 QuickJS 落地，两个入口都接通，真实包验收过。**剩余**：同一模块里的 `strategies`/`onUsage` 仍走子进程宿主，与中间件各加载一次、模块状态不共享（W5）。
2. ~~**page 契约不兼容**~~：本轮已对齐 `ready`（thenable）、`onTheme`/`theme`、read 名字与顶层 permissions、`openPlugin`、面板、菜单项与 `replaces`（usage/routing）（测试 `page_reads.rs`、`pluginPanelsAndSheet.test.tsx`、`pluginAgentAndRouting.test.tsx`）。`agents` 槽位与 `agent` 菜单落在插件页的「Agent 应用」页签（六个导航项是固定契约，不新开顶层页）；`sessions`/`library` 仍范围外。
3. ~~**`provider.models` 不播种 models.dev**~~：已播种（W1，迁移 038）。
4. ~~**`auth.action`** 缺（用量卡按钮）~~：已补（W2，读取声明的 `actions` + 按钮端点 + 宿主 `action` op）。
5. ~~**agent 插件只支持 JSON**~~：已支持 YAML/TOML/ENV，保留注释与备份（W3）。
6. **单文件插件、TypeScript、pi 包、决策 API**：见 §12 的逐项评估；pi 包现在**按名字拒绝**而不是装完后静默不工作。

## 12. W7 评估：pi 包 / 单文件 / TypeScript / 决策 API / 搜索上游

| 项 | 结论 | 依据 / 替代 |
|---|---|---|
| **pi 包** | 不支持，**安装时拒绝** | pi 包靠 pi 自己的 loader + Bun 运行（`pi` manifest / `pi-package` keyword / `@earendil-works/pi-coding-agent` 依赖）。本网关两者都没有，装上也不会服务任何请求。现在 `PI_PACKAGE_UNSUPPORTED`（422）并写明原因，测试 `a_pi_package_is_refused_by_name_not_installed_silently`。替代：把它当作普通 provider 包重写，或在有 pi 运行时的宿主上跑。 |
| **单文件插件**（无 `package.json` 的 `*.middleware.js`） | 不做 | 本项目的安装单位是**包**（sha512 + 版本 + 启用记录）；单文件没有完整性/版本/回滚语义，路径制也会把「安装」变成「读服务器任意路径」。`magpie.middleware`/`*.middleware.js` 在**包内**仍然被发现并运行。 |
| **TypeScript 直跑** | 不做转译 | 参考项目用 Bun，`.ts` 入口直接跑。我们的 JS 宿主是 Node，能否跑 `.ts` 取决于部署机的 Node 版本与类型擦除支持，构建期不做 transpile。安装时包内的 `.ts` 入口会在宿主里失败并计入 `last_error`；没有把 `.ts` 伪装成可用。替代：发布方提供编译后的 `.js`/`.mjs`。 |
| **决策 API（System One）** | 不做 | 参考的 `decide`/`decides` 让一个模型成为**路由组的分类器**（`POST {baseURL}/systemone`）。本项目的分组已经支持内置策略与插件 `strategies`，但没有「分类器模型」这一概念；要做得先有分组级的模型调用预算与判定契约。未实现，也不在界面上暗示支持。 |
| **搜索上游** | 部分 | `search` 类包的 `search` 钩子**会执行**（`chathost.mjs op === "search"`、`plugin_tools.rs` 暴露为 MCP 工具），调用方可显式使用。未做的是参考里的「让某个标记模型替其他模型做 web search」自动改写请求——那需要模型级标记与请求内二次调用，超出当前「透传优先」的范围。 |

## 11. 本轮已修（对应上面 §0）

- `/v1/messages` 跑 `onRequest`（含 `hook_failed` → 不发 `onResponse`），测试 `onrequest_runs_for_the_messages_entry_too`。
- `ctx.key = {id,name}`、`ctx.agent = X-Magpie-Agent`，测试 `the_hook_context_names_the_agent_and_the_key`。
- 钩子选项改为每次调用时读取（改选项不再需要重启宿主）。
- `hook_failed` 贯穿 Anthropic 入口的 record/record_failure/三个 translator。

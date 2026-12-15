# 当前网关需求、Magpie与参考项目全量归纳及整改计划

> **交接文档，不是完成报告。** 交给后续执行 AI 使用；当前只做归纳、裁决和计划，不替执行 AI 改产品源码。  
> 当前工程：`gateway-next-recovery`；冻结 HEAD：`8f7c7da18d8aa476b0d19a31b8929794e2c3bae4` + 当前未提交工作树。  
> 参考快照：Magpie 文档 SHA-256 `51237fac36d0b3791d42a50c15eb0e3f3379d52b736eee5758db6bcd28f57f8b`，快照 `yetone/magpie@5a62ff9`、社区插件 `bbd3a2e`。
>
> **2026-11-27 范围更新（R25）**：用户明确要兼容 Magpie 插件和插件市场。本文此前「不搬在线市场、插件只做本地声明式」的范围裁决不再适用；新增 [P3-M：Magpie 插件与市场兼容](#p3-mmagpie-插件与市场兼容)。已有工单和验收历史不重写。
>
> **2026-11-30 范围变更（R25）**：[Magpie Provider 与插件体系替换计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md) 是接入体系的现行执行依据。旧来源、静态目录及旧接入源页退出新版正式链路，不再按本文旧方案扩旧页或保留旧来源执行兜底。本文其他任务及历史验收记录不变；本次未实施切换。

## 1. 先给结论

当前项目不是从零，也没有回到“只做检查器”：三类来源、账号绑定、内置协议适配、号池/冷却/降级链、请求调整、模型与分组、平台登录和管理控制台都已有代码；但当前工作树有大量未提交改动，且“代码存在”“模拟测试通过”“真实平台/浏览器/部署完成”仍必须严格分开。

最重要的判断是：**Magpie 可借的是“来源—账号—目录—路由—尝试—插件治理”这条基础设施思路，不是它的 92 个 Agent 控制台、会话/Library/MCP/工具执行或网关密钥额度矩阵。** 你的网关仍应是本地/云端聚合中转：客户端反代是上游来源，订阅来源是另一类，聊天工作台不恢复。

当前台账与现行整改状态见：

- `REQUIREMENTS.md`：产品硬需求和 P0–P9 验收边界；
- `REQUIREMENTS-LEDGER.md`：用户原话与每条证据；
- `PLAN-2026-11-26-MAGPIE-REMEDIATION.md`：T0–T6 执行工单；
- `SOURCE-INVENTORY-2026-11-15.md`：主项目 159 个来源的 A/B/C/D 静态拆解；
- `SOURCE-ACCEPTANCE-2026-11-26.md`：逐源真实/模拟/未验收表；
- `CHANGELOG.md`：每批改动及证据。

### 当前最新工作树的已知状态

以 2026-11-27 当前工作树复跑为准（旧摘要数字作废）：

- 门禁：Rust **482 passed / 0 failed**，前端 **257 passed（35 文件）**，OpenAPI **51 路径 / 61 操作**，schema **22**；`verify`（含 clippy `-D warnings`）exit 0。
- T0–T3、T5、T6.1：代码、测试与浏览器证据已补；本轮又完成账号池编辑、市场 M1/M2、M4 安装台账 UI、`source_models` 元数据与 7 天弃用宽限、Windows release 解包与 schema 22 备份恢复。
- P3-M（2026-11-30 源码核对）：独立 host 已接入描述和原包目录预览，也可从描述建普通兼容来源；但来源尚无精确包执行绑定，原包请求钩子未进入转发。最新范围与状态见[专项计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md)。
- 后续仍需验证 Linux/container/systemd 实机及三类来源真实链路；账号级目录并集与单账号同步已有后续交付记录，见 [CHANGELOG](CHANGELOG.md)。本次仅调整文档，未重新测试或提交。
- 当前工作树有 170 个变更路径（59 个未跟踪），未 reset/clean；所有旧截图、旧测试总数、历史真实记录不能替代当前工作树证据。

任务重排与下一步顺序见 **§10 现行整改台账（2026-11-27 重排）**；详细证据见 §9。

## 2. 用户需求完整拆解

### 2.1 原始必须需求

1. 本地可部署，也可在云端服务器运行；不能写死开发者路径或依赖用户电脑。
2. 聚合三类上游：
   - API 来源：API Key、自建源、第三方 OpenAI/Anthropic 兼容源；
   - 订阅来源：实际授权/登录态/凭据续期；
   - 客户端反代来源：只能被官方客户端/网页使用的私有客户端协议，由网关服务端自己发 HTTPS、维持登录态并转换成标准 API，不要求服务器运行客户端。
3. 本地 Agent/IDE/脚本使用统一地址和独立客户端访问密钥调用网关。
4. 管理面板是接入与运维控制台：来源、授权、模型、路由、状态、排障、日志；不做前端聊天工作台。
5. 工具调用定义/结果透传，但网关不执行模型返回的工具、命令、代码或 URL。
6. 平台差异进入模块/adapter，核心统一提供 Vault、SSRF/DNS/TLS、取消、日志、存储和执行治理。
7. 凭据只通过授权/录入渠道进入 Vault；不进入源码、样例、截图、持久正文日志；不覆盖用户客户端配置。
8. 已开始输出的流不重放；不透明执行状态默认不自动重试。

### 2.2 后续明确新增

- 多账号池：一个来源多账号、有顺序、可标记状态；
- source/account 对冷却、失败分类、半开/恢复；
- 显式降级链，默认只在目标配置不可用时走，不静默替换用户要求的模型；
- 按来源顶层 `delete/set/rename` 参数覆盖，默认关闭、可审计、不得改受保护字段/工具历史；
- 多种平台登录、回调/设备码/粘贴回调、登录成功后来源绑定和模型同步；
- 模型与分组页：按来源展示模型/协议，`auto/free` 组，免费模型不能重复渲染第二个区块；
- 来源页显示其账号，模型页不放账号列表；
- 参考 Magpie 的目录韧性、账号池、尝试账本和插件生命周期，但按当前产品边界裁减。

### 2.3 明确不做

- 聊天工作台、Agent 编排、模型工具执行；
- 商业计费、多租户 SaaS、默认客户端限流/配额；
- 伪造多身份刷免费额度、绕过付费/验证码/访问控制；
- Magpie 的 Agent 配置手术、Sessions、Library、MCP router、Artifacts、浏览器和工具市场；
- 默认读写用户客户端凭据文件或替用户接管登录；
- 不在网关主进程或无隔离环境中执行第三方插件；
- Magpie 市场和指定原包兼容已纳入 §P3-M；自动安装、自动更新仍不在首批范围。

## 3. Magpie 完整功能与可借鉴边界

来源文档覆盖 Magpie §0–§20 + 附录 A/B/C；核心功能如下。

### 3.1 运行与控制面

Magpie 同时支持桌面 App、托盘、TUI、Web、纯 `serve`、daemon、Docker、Termux；CLI 和 GUI 共用管理 handler；有 status/healthcheck/log/版本/更新/备份/同步。

**借鉴：** 服务端 Web、无 UI 运行、健康/版本/运行锁、SIGTERM drain、可恢复备份、CLI/API 同源。  
**不搬：** 桌面/托盘/TUI、自动更新、远程控制另一网关、依赖桌面环境。

### 3.2 Agent 接入层

Magpie 有 92 个 Agent adapter：改 JSON/JSONC/TOML/YAML/SQLite/.env，保留格式，stash/applied 所有权记录，Disconnect 只回收自己的修改；支持 profiles、模型可见性、WSL、安装/更新。

**本项目不做。** 网关是下游 Agent 调用的服务器，不是管理 Agent 配置的产品；只提供标准 API 地址、模型、密钥和可复制接入示例。

### 3.3 Provider、账号与目录

Magpie 的 Provider 包括 API Key、订阅登录、本地模型、插件 Provider、远程 Magpie；账号按 Provider/账号保存；目录有厂商列表、静态表、last-good、离线回落、定时刷新、auto-include、弃用宽限和丰富模型元数据。

**本项目采纳：**

- source/plugin/account/route 四层分离；
- 账号级目录与来源级兼容视图；
- last-good、stale、同步原因和时间；
- `/v1/models` 与面板共用模型元数据；
- 模型能力不能从名字猜。

**暂不采纳：** models.dev 基础依赖、完整价格/账单、远程 Magpie、Agent 模型可见性。

### 3.4 网关协议与翻译

Magpie 支持 Chat、Responses、Anthropic、Gemini、Ollama、embeddings/rerank、图音视频、realtime、Decisions、原生透传和 MCP/搜索端点；翻译流、工具、推理、图片、错误和服务档位。

**本项目先按真实调用需求逐对打通已有 Chat/Messages、客户端协议和 adapter 输出。** 不因 Magpie 支持的端点多就全部引入；任何新协议必须有下游需求、真实/模拟上游边界和完整终态测试。

### 3.5 路由与调度

Magpie 有 routing group、自动同名组、12 种策略、规则、意图分类、会话粘性、冷却和 routing trace；账号选择按可回答、排序、限流后置、fallback、冷却、affinity 六步进行。

**本项目采纳：** 有序账号池、source/account 冷却、显式 alias、ordered route targets、配置不可用时降级、尝试级观测。  
**暂不采纳：** 12 种模式平铺、意图分类器、静默跨模型替换、复杂 session affinity、额度执行。

### 3.6 插件和社区生态

Magpie provider 是可执行 ESM/Bun 包；还有进程内 middleware、异步 hooks、iframe 页面、Tools、Agent、市场、版本冲突和迁移状态。Bun 插件以用户权限运行、不是沙箱；页面有权限桥。

**本项目采纳：** 能力声明、版本、provider/plugin 所有权、冲突、失败隔离、只读模块详情；按 R25 新增社区目录与指定原包兼容。  
**本项目不搬：** Magpie 的无隔离执行方式、Agent/工具执行和页面运行时；首批只验证 Provider 原包，详见 P3-M。

### 3.7 观测与隐私

Magpie 区分 request/attempt、记录实际账号/Key/模型/handed_on/served_model；有用量、额度、成本、OTLP、CSV、告警；Masking 稳定占位符、fail-closed、流和工具结果还原。

**本项目采纳：** request/attempt/skips、来源/账号透明标识、失败/冷却/最终模型、未知值和日志脱敏。  
**不搬：** 正文捕获、会话正文读取、商业账单、自动遥测和工具执行。

### 3.8 部署与数据

Magpie 有 Docker/K8s、非 root、卷、健康检查、SIGTERM drain、加密备份和配置同步。

**本项目采纳：** 版本包、schema/密钥/数据隔离、备份恢复、健康检查、服务器部署。Linux/容器必须实机后才标通过；Windows DPAPI 不承诺跨机解密。

## 4. 36 个 `_refs` 项目的能力归纳

当前 `_refs/` 有 36 个目录；已有矩阵把 27 个主要参考仓按能力覆盖统计：

| 能力 | 覆盖 | 借鉴用途 |
|---|---:|---|
| 号池/多账号 | 25/27 | 账号池、顺序、状态、并发刷新、故障域 |
| 冷却/半开 | 19/27 | source/account/model 失败分类和恢复 |
| 跨模型降级链 | 9/27 | 只做显式、可解释的配置链 |
| 请求签名 | 7/27 | HMAC/时间戳/设备 ID/请求 body；每个平台逐个捕获验证 |
| 请求改写 | 2/27 | 只借有限 delete/set/rename，默认关闭可审计 |
| 扫码/设备码登录 | 27/27 | 登录状态机与不同 pending/deny/expire 形状 |
| 协议转换 | 17/27 | OpenAI/Anthropic/Responses/私有 SSE 和工具语义 |

按项目作用分组：

- `workbuddy2api`、`codebuddy2api`、`trae2api`、`cline2api`、`qoder2api`、`loomy2api`、`zcode2api`：客户端协议、设备登录、头族和流；
- `sub2api`、`Chat2API`、`AIClient2API`、`CPA-Manager-Plus`：订阅账号、刷新、号池、冷却和账号治理；
- `codearts2api`、`glm2api`、`dsh-our-free-model`、`qoder2api-hub`：签名、挑战、多跳和免费/匿名边界；
- `Cherry Studio`、`Agent2API`、`CLIProxyAPI`、`magpie`：自定义端点、统一入口、目录、路由、尝试账本和部署；
- `metaso-free-api`、`kuku2api` 及免费车道项目：匿名/免费来源故障、限流和真实可用性说明。

**阅读规则：** 修改某能力必须读取相关项目的凭据、refresh、请求、响应和测试实现；不能拿关键词/README 或自洽 mock 推断真实平台。明文凭据不可入仓库、报告、截图或日志。

## 5. 当前项目进度与事实

### 已有代码/能力

- 五项运维导航：概览、上游源、模型与分组、访问密钥、请求记录；无聊天工作台；
- 来源分类→平台两级添加、自定义三字段、登录抽屉、账号治理从来源页可达；
- 39 个 plugin manifest、158 个 provider 定义、21 个左右内置 adapter；这不是 158 个真实可用来源；
- API Key/免密/订阅/客户端反代的来源模型；
- OpenAI/Anthropic 入口和多种特殊协议 adapter；
- 账号 pool、冷却、route targets、参数调整、`auto/free` 组；
- 登录后自动建/复用来源、绑定账号、模型同步、model_sync 结果；
- request/attempt/skip、insights、结构化日志、模型目录状态；
- 迁移到 **022**：`source_models`（丰富模型元数据/弃用保留）与 `installed_packages`（Magpie 原包安装/版本指针）；
- Magpie 社区目录浏览、精确版本安装/校验/启用/禁用/回滚，以及市场 UI 的已安装台账；
- OS 运行锁、备份、发布脚本、Windows release 解包启动与 schema 22 恢复验证。

### 最新台账状态（不是本文重新批准）

2026-11-27 当前工作树复跑：Rust **482** / 前端 **257** / 契约 **51 路径 61 操作** / schema **22**；工作树 **170 个变更路径（59 未跟踪）**。`PLAN-2026-11-25-SOURCE-PLUGINS.md` 只作历史线索，不替代当前门禁。

已收口（本轮有证据）：P0 基线、账号池编辑、市场 M1/M2、M4 安装/启用/回滚 UI、`source_models` 元数据与 7 天弃用宽限、Windows release 解包、schema 22 备份恢复、12/12 几何矩阵。

仍有明确未收口项：

1. P3-M **M3 受控运行**：没有满足隔离/撤销/资源预算的 JS 运行时；qoder/zen-free 需要 `node:fs`/`node:crypto`/`node:child_process` 等宿主能力，不能直接跑。
2. P3-M **M4 调用闭环**：配置来源→列模型→经网关调用→禁用/回滚；依赖 M3。
3. P3 **账号级目录并集/权限**：当前同步仍只使用当前路由账号；后台自动刷新不做，硬约束禁止「自动访问真实上游」。
4. **Linux/container/systemd 实机与 SIGTERM 演练**：本机无 Docker、WSL 未安装，只有静态文件。
5. **P5 三类来源真实调用**：本机有 active 账号，但需单独授权；未发出真实上游请求。
6. **Git 提交/推送**：工作树未提交，按约定需单独授权。

### 当前已知 UI/操作风险

以下风险本轮已按 §9 的浏览器矩阵逐项复验；保留为回归检查项，不再作为“未验证”结论：
- 账号查询失败不能显示成空账号；免密源不能因没有本地 `has_secret` 隐藏模型；
- Models 页面行操作不能默认写第一个组；自定义组删除/明确目标/重复成员要有可见操作；
- free 自动归集必须保留手动排除和排序；
- 号池、备用 route targets、adjustments 需要在来源/模型页实际可配置，不能只存在 API；
- 平台登录取消失败不能丢失 flow id；隐藏页 in-flight poll 返回不能重新排 timer；
- 长列表、登录抽屉、源卡片详情、模型分组、请求详情必须实测屏内可见、无覆盖、可滚动。

## 6. 可直接交给其他 AI 的执行计划

### P0：冻结与取证（先做、不扩功能）

1. 记录当前 HEAD、工作树 diff/未跟踪清单、构建产物路径/哈希、文档快照 SHA；不得 reset/clean/覆盖改动。
2. 读 `REQUIREMENTS.md`、`REQUIREMENTS-LEDGER.md`、本计划、`PLAN-2026-11-25-SOURCE-PLUGINS.md`、`UI-VERIFY.md`、当前 `CHANGELOG.md`；把 R 条目和当前 T 状态逐条标注，旧报告只作回归线索。
3. 用隔离数据创建：API Key 源、免密源、订阅池、客户端协议源、同名模型、auto/free、route chain、adjustments、历史请求；做备份→恢复→启动→调用。测试凭据运行时生成，不写日志/截图。
4. 运行：前端 typecheck/test/build；`scripts/build.ps1 -Task verify`；`node scripts/contracts.mjs`；相关本地 integration；记录原始 stdout/退出码和失败分类。
5. 浏览器按 `UI-VERIFY.md` 检查五页/抽屉/错误态，屏幕 390/844、761/900、1440/900，中文英文、深浅主题。截图不是可选项。

**P0 退出：** 基线可恢复；当前页面/契约/测试差距清单完成；任何真实平台/正式数据操作仍未触发。

### P1：面板职责和用户流程

1. `ModelsAndGroups`：明确选择目标 group；阻止重复成员；补自定义组删除、确认、失败重试；系统 auto/free 不可删除；free 自动成员与主动排除分开存。
2. `Sources/SourceCard`：账号查询 loading/error/empty 分离；显示绑定账号状态、刷新错误、过期；免密/静态/无绑定/插件缺失/目录 stale 分状态；Source 查询失败不清空已有数据。
3. 添加抽屉：分类→平台、客户端协议分类不混订阅、平台登录/手填/自定义分流；`CustomEndpointDrawer` 只保留协议/端点/API Key。
4. Grant/Login：登录成功、建账号、绑定、同步、模型可用分开显示；失败后提供继续绑定/重同步/重新登录；取消、过期、4xx、回跳错误不同状态；flow 代次与隐藏页不留后台 poll。
5. 来源/模型页补 pool account_ids 顺序、冷却、route targets、adjustments 的可见编辑，并确认省略字段不会清空已有设置。

**P1 退出：** 每条用户路径从浏览器可达，数据失败不会伪装空成功；每个新控件有测试和截图。

### P2：统一执行与安全边界

1. OpenAI/Anthropic/verification/probe/sync 共用 execution snapshot（目的地、revision、provider、账号、credential generation）；变化失败关闭；不把当前账号 token装配到旧目的地。
2. shared adapter decode：JSON/SSE/NDJSON/二进制；终止事件、坏帧、usage、工具分片、总大小、取消和超时同一规则；Adapter Frame 传播所有错误。
3. MonkeyCode WS 复用受控解析与实际 IP 校验；跨跳 DNS rebinding 失败关闭；远端 agent 自动 approval 默认禁止，若用户明确授权才开并写审计。
4. `streaming_only` 进入 execution identity；目录/验证走对应 adapter；非流式聚合不补假成功、不绕过容量限制。
5. 号池和降级：失败候选记 attempts/skips，只有安全未执行时换号；已输出流/未知状态不重放；跨目标降级必须显式配置和返回实际模型。

**P2 退出：** 两个入口和验证对同一来源具有一致凭据、转换、终止和日志语义；安全负测和失败反例通过。

### P3：接入插件契约与目录

1. 完善 provider/plugin ownership：多登录方法、refresh policy、来源目录、状态、模型元数据、failure policy；旧 manifest 向后兼容；未知能力明确不可用。
2. 建 `source_models` 或等价元数据存储：id/display_name/owned_by/reasoning/context/max_output/modalities/kind/free/来源/抓取时间/status；旧 `Source.models` 作为兼容视图。
3. 目录实现厂商列表→last-good→静态表的有限回落；刷新非阻塞；stale/原因/最后同步时间可见；新增/删除/弃用不静默破坏绑定。
4. 插件详情抽屉展示类型、版本、能力、provider 归属、权限和失效影响；当前没有包管理器就不显示假安装按钮。
5. Magpie 原包兼容和旧接入体系退役按 [R25 专项计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md) 执行。旧目录、旧接入页和旧来源不作为新版生产路径。已验证的公共协议代码可在新 Provider 契约下复用，不保留旧注册体系兜底；WASM 不作为 Magpie JavaScript 原包的兼容方案。

**P3 退出：** 一个真实样板平台完成登录→目录→调用；目录失败保留 last-good；插件禁用/冲突/版本不兼容可解释。P3-M 有独立验收口径，不能由现有平台样板替代。

### P3-M：Magpie 插件与市场兼容

**对应 R25。** [2026-11-30 替换计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md) 是接入体系的现行范围、源码基线、分类处置和执行顺序；下表仅保留 11-27 的 M1–M4 验收历史。旧接入源页和静态目录退场，取而代之的是并列的 Providers 与插件工作区；旧来源不参与新版选路。Provider 优先，但不是兼容范围的上限。账号仍归 Provider 连接，模型与分组不承担账号治理。

| 工单 | 实施动作 | 验收门槛 |
|---|---|---|
| M1 · 社区目录 | 读取 Magpie 社区 `registry.json`，保留原包名、Provider id、类别与双语摘要；配置可信目录来源，维护上次有效缓存、时间与离线提示。目录只当数据，不执行代码。显示兼容性由本项目按包/版本判定，不等于社区审核，也不等于本项目已验证。 | 相同目录样本的搜索/分类/同包去重正确；目录损坏、超时、离线时仍可浏览有效缓存，不能把错误变成空市场；未支持类型能看，不能启用。 |
| M2 · 原包管理 | 按明确选择的版本从受信任的 npm 或社区 `dist` 取得原包，先确认包身份、版本及发布元数据，校验 `integrity`/`sha512`，暂存并限量校验后发布；无可信版本证据就拒绝启用。禁止安装脚本、默认后台安装/更新、使用系统包管理器配置中的私人令牌；浏览/安装/启用分别确认。保留旧版本，绑定冲突显式处理，失败不动现有来源和密文。 | 安装不会运行插件代码；校验不符、包非法、平台不兼容或中断都不留下半安装；禁用/回滚不静默切换到另一插件；重启后版本、来源绑定一致。用受控本地包和目录夹具验证上述行为。 |
| M3 · 兼容运行 | 先用不带凭据的本地 fixture 对齐 Provider 导出、登录方法、目录、受控请求/流和续期契约，再选一个 Magpie 原包、固定版本做兼容样板。核对实际代码需要的 JS/ESM 语义、依赖及宿主接口；不预先承诺 Bun 或其他引擎足以兼容。若所需权限无法隔离，标未支持而不是放宽宿主。保持现有 `gateway-control` 执行链、路由和 Vault 负责授权与治理，不把主进程或服务器文件、环境变量、其他账号、原始网络和命令执行能力开放给插件。 | 进程隔离不等于沙箱；证明受限运行、资源预算、撤销和崩溃隔离后才启用第三方原包。只给该来源/账号所需能力，秘密优先由宿主保管并按目的地约束；不能满足的原包不启用。声明为兼容的版本须实际用**未改源码的原包**完成加载、启用、建源、目录与网关请求；刷新和流式按该包声明额外验证。纯模拟不改写为真实平台通过。 |
| M4 · 操作闭环 | 市场显示发现、未验证、不可用原因、已安装未启用、已启用、更新可用和回滚入口；不恢复独立账号页、不把插件内容当后台可信 HTML。真实源授权或对外部署另行授权。 | 当前构建逐步操作「搜索 → 查看版本和权限 → 安装 → 启用 → 配置来源 → 列模型/调用 → 禁用/回滚」，补失败、离线、冲突和重启用例；按现有 UI 验收规则截图。只对实际跑通的包和版本宣传兼容。 |

参考：`magpie_docs/repo_README.md` 市场及发布章节（社区索引与 npm/dist 是两件事），`magpie_docs/provider-plugins.md` 的 provider 归属及运行时说明。Magpie 的 Bun 宿主不是沙箱，不能照搬其信任模型。新版替换接入体系，但不放宽禁止执行模型指令、自动批准远端动作或绕过服务授权的既有边界。

### P4：观测与运维

1. request/attempt 账本：attempt 包含来源/账号/route/status/error/时长/cooldown/actual model/provider key；重试成功不计最终失败；旧记录缺字段显示未记录。
2. insights/UI 展示真实在飞、峰值、延迟和覆盖率；未知用量与零不同；目录/额度读取不阻塞聊天。
3. backup：源码 `.local` 和 release `data` 默认一致；verify/restore 对 DB、WAL/SHM、schema、key、坏库、写入中断共享 fail-closed；旧版本备份按明确迁移策略；恢复失败无半发布。
4. release：解包目录实际启动/调用；依赖版本和构建可重复程度清楚；Linux/Docker/systemd 实机后才标通过；补 SIGTERM drain。

**P4 退出：** 一次模拟 429/失败换号得到一请求多 attempt；恢复后数据和凭据可用；部署和备份证据可复核。

### P5：来源逐条真实验收

对每个来源建立表：平台/版本、来源分类、凭据所有者、授权方法、请求入口、模型目录、OpenAI/Anthropic/工具/流式/错误/刷新/重启、命令/退出码/截图、未测试项。先验收一个 API、一个客户端协议来源、一个订阅平台，再扩大；没有账号/权限就留未完成，不能由 manifest 数量替代。

## 7. 总验收门槛

只能在同时满足以下条件后宣布一阶段完成：

1. 三类来源都能从面板配置/授权/绑定/目录/调用，分类正确；
2. 账号→来源→模型→`/v1/models`→路由→调用闭合，失败有可操作状态；
3. OpenAI/Anthropic/verification/probe/sync 共用安全执行内核；pool/route/adjustment 在相关入口一致；
4. Vault、SSRF/WS DNS、日志脱敏、无正文持久化、远端工具边界和不重放约束通过；
5. 五页职责不交叉：账号归来源，模型页不重复账号/免费区块，新增 pool/targets/adjustments 真可操作；
6. Rust/前端/契约/本地集成退出 0，新增功能有失败/并发测试；真实平台逐来源登记，未测 Linux/真实订阅不冒称通过；
7. `CHANGELOG.md` 和台账同步，计划/模拟/历史证据不写成完成。

## 8. 本计划自检

- Magpie §0–§20、附录 A/B/C 已按功能域读取并裁决；没有把桌面 Agent 控制台、MCP、工具执行、限流配额混进本项目。
- 36 个本地参考项目已按号池/冷却/降级/签名/改写/登录/协议分组；现有矩阵明确其只读范围和参考方法，未声称逐个源码穷尽。
- 原始三类来源、云端/本地、面板、不做项、硬约束、后续号池/降级/参数覆盖均有任务和验收门槛。
- 当前工作树、UI/契约/目录/登录/执行/备份/部署和真实验收边界均写入；T0 必须重新取证，不复用旧截图和旧测试总数。
- 报告以“已实现、模拟、真实、未开始、阻塞”分层，不将本计划当作代码完成证据。

## 9. 执行状态（2026-11-27，滚动更新）

> 本节记录实际执行证据，不改变上文任务单的验收口径。记录按发生时间保留；当前“还剩什么、先做哪项”以 §10 为准。

### P0 已完成

- 基线（当时）：`HEAD=8f7c7da`，工作树含 87 个既有修改 + 18 个未跟踪条目；未 reset/clean。当前工作树规模见 §1/§5。
- 隔离数据：6 类来源 + 同名模型 + 断目录 + 别名 + 历史请求；schema 19 上「备份→恢复→启动→读取→调用」`ok:true`。
- 门禁：Rust **472 passed / 0 failed**；契约 **43 路径 / 53 操作**；前端 typecheck + **249 passed**；设备码模拟 **15 项**。
- P0.5 浏览器矩阵：
  - `ui-audit` 五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light，**12/12 组合 PASS**（无溢出、无覆盖、无兄弟重叠）；八抽屉含新增的模块详情、账号池、插件市场。复跑证据 `.local/ui-audit-2026-11-27b/audit-*.log`（每组合 5 页 + 8 抽屉）。
  - `ui-e2e-all.sh`：`console-flows`、`login-paste`、`remaining-flows`、`console-errors`、`model-test`、`free-group` 全部 PASS。
  - 40 张截图：`.local/ui-matrix-2026-11-27/`（五页 × 390/1440 × 中英 × 深浅）。
- 本轮修复的两个真实 UI 缺陷：
  1. 关闭的 `<details>` 内容仍被渲染：作者样式 `.model-list { display:flex }` 覆盖了 UA 的隐藏规则，折叠的模型行泄漏到卡片下方并被操作行压住。修复：`details:not([open]) > *:not(summary) { display: none; }`。
  2. 390px 下 `.group-members` 的 `minmax(480px,1fr)` 横向溢出。修复：`minmax(min(100%, 480px), 1fr)`。

### P3-M / M1 已交付（2026-11-27）

- 迁移 020 缓存社区目录原文；`GET /api/v1/market` 读取缓存，`POST /api/v1/market/refresh` 从 `GATEWAY_MARKET_URL`（默认社区 main 的 `registry.json`）抓取，超时 15 秒、上限 2 MiB、拒绝重定向；失败保留上次缓存。
- 条目保留 package/name/providers/summary/icon/kind/replaces；本项目判定 `category` 与 `supported`（Provider 型=可评审的接入源候选），`runnable` 恒为 false，原因 `MAGPIE_RUNTIME_NOT_IMPLEMENTED` 或 `PLUGIN_TYPE_UNSUPPORTED`。
- 前端「上游源 → 插件市场」抽屉：搜索、类别过滤、获取时间/陈旧/未配置状态、刷新；M1 时不提供安装/启用按钮（M2/M4 后新增精确版本安装与已安装台账，仍不执行代码）。
- 真实样本：社区 `registry.json` 128 条，分类 52 provider / 29 agent / 24 middleware / 15 page / 8 tools；浏览器显示 128/128，搜索 Qoder 2 条。
- 测试：Rust 474（新增 market、账号池视图），前端 255（market 3 项、账号池 3 项），契约 46 路径/56 操作。

### P3-M / M2 已交付（2026-11-27）

- 迁移 021 新增 `installed_packages`：包名、精确版本、SRI `sha512`、tarball `sha256`、字节数、安装时间、活动版本、允许清单 manifest 摘要与原始 tarball；`(package, version)` 唯一，活动版本每包唯一。
- 新增 `GET /api/v1/market/packages`、`POST /api/v1/market/packages/install`、`POST /api/v1/market/packages/{id}/enable|disable|rollback`。
- 安装来源：缓存社区目录中 `providers` 非空的包；从 `GATEWAY_NPM_REGISTRY`（默认 `https://registry.npmjs.org`）按精确 semver 取元数据，要求 sha512 `integrity`；tarball 主机必须与 registry 一致、拒绝重定向/userinfo/query/fragment，http 仅限 loopback。
- **社区 dist 回退**：npm 精确版本 404 时才查 `GATEWAY_PLUGIN_DIST_URL`（默认社区 `dist/`）；索引 16 MiB、拒绝重定向、sha512 + `file` 必填、manifest 身份匹配；npm 500 等非 404 失败不被 dist 掩盖。
- 限额与边界：tarball 8 MiB、解压 32 MiB、512 文件、manifest 256 KiB；tar 仅接受 `package/` 下普通文件/目录，拒绝链接、设备、绝对路径、`..`、反斜杠、重复路径、长度不符；`package.json` 与 registry 身份双向一致，`os/cpu` 不匹配拒绝。
- **不执行代码**：不解压到磁盘、不调用 npm/Bun、不读 `.npmrc`、不运行任何生命周期脚本；manifest 只记录 `has_install_scripts`。
- 启用/禁用/回滚只改活动版本指针；禁用不自动选其他版本；回滚显式指定或取同包最近的其他已安装版本；所有响应 `runnable:false`、`MAGPIE_RUNTIME_NOT_IMPLEMENTED`。
- 测试：Rust **485 passed / 0 failed**（`tests/packages.rs` 10 项：npm 完整性/身份/目录/类型/穿越/平台/重定向/重复/版本/重启/启用回滚 + dist 成功/完整性/缺版本/非 404 不掩盖）；前端 **257**；契约 **51 路径 / 61 操作**。
- 真实 npm 原包：`@magpie-community/opencode-qoder-auth@0.2.74` 与 `@0.2.73` 从真实 registry 下载并通过 sha512；启用→禁用→回滚→重启后活动版本保持 0.2.73，均 `runnable:false`。
- 真实 dist 原包：`@magpie-community/opencode-river-auth@0.1.1` 经 npm 404 → 社区 dist 安装成功，13,130 字节、6 文件、sha512 通过、`provider_ids=["river"]`；浏览器台账可见，截图 67。
- schema 21 备份/恢复：`backup` 完整性 `ok`、`verify` 通过；恢复到新目录并启动后，两个版本及活动指针一致。
- 未做：发布者签名信任、来源与包绑定；M3 运行时未实现，M4 的调用闭环依赖 M3（安装/启用/回滚 UI 已在下一节交付）。

### P1.5 账号池编辑已交付（2026-11-27）

- `GET /api/v1/sources/{id}/accounts` 按 `account_ids` 顺序返回账号，附 `status/expires_at/cooldown_until/cooldown_reason`；无凭据字节、无邮箱。
- 前端「账号池」抽屉：上移/下移/移除即保存顺序；冷却中账号显示徽标但保留在池内；重新打开顺序与保存一致。
- 证据：Rust `the_pool_view_reports_order_and_cooldown`；前端 `accountPool.test.tsx` 3 项（冷却展示、重排保存 `['acct_b','acct_a']`、移除保存剩余）；浏览器截图 `52-account-pool-1440-zh-light.png`（1 行，与接口一致）。

### P3-M / M3 运行时决策已交付，PoC 未开始（2026-11-27）

- 对社区 52 个 Provider 包做静态盘点（不执行代码）：22 个在 npm、29 个仅社区 `dist`、1 个两处都没有；成功扫描 51 个。51 个都出现 `node:fs` 读取，32 个出现 `spawn/exec/fork` 迹象，38 个使用 `process.env`，23 个有文件写入，45 个使用 `fetch`。
- 关键区分：大量 `node:fs` 只是包装层读取自己的 `package.json`，不等于读用户凭据。`@magpie-community/opencode-river-auth@0.1.1`（dist，MIT）的 `index.mjs` 无任何 `node:` import，只导出 API Key + OpenAI 兼容的 `RiverPlugin`，是干净的 PoC 候选。
- 决策：[M3-RUNTIME-DECISION.md](M3-RUNTIME-DECISION.md) 建议“独立 worker + 内嵌 QuickJS + 宿主中介 fetch/包内只读视图”，拒绝主进程、无隔离 Bun/Node、OS 子进程单边界和 TOML 改写。PoC 范围是 River 的加载/认证/目录/负例，暂不调用真实 River。
- **PoC 第一门已通过**（代码 `poc/m3-runtime/`，独立于产品 workspace）：未改源码的 River `index.mjs` 在 QuickJS 中加载，`config`/`auth.loader`/`provider.models` 返回 6 个 bootstrap 模型与 2 个账号模型；`process`/`require` 不存在、`import("node:fs")` 与非白名单 fetch 被拒绝；CPU 中断与 8 MiB 内存上限生效；父进程能 kill 死循环 worker 并重启新 worker。
- **PoC 第二门已通过**：输入改为 `river.tgz`，Rust 在内存中 gzip/tar 解包并只取 `package/index.mjs`，不写盘；单进程与 worker/parent 输出一致。仍是从外部文件读 tarball，尚未接网关 `installed_packages` BLOB。
- **worker host 已交付**：新增 `crates/gateway-provider-host`（独立二进制，QuickJS + JSON-lines `describe`/`shutdown`）；从 base64 tarball 内存解包、调用原包工厂与 `config`，返回 provider/base_url/models；64 MiB 堆、10 秒中断、无 process/require/fetch。Rust 新增 2 项协议测试。
- **gatewayd 已接入 host**：`POST /market/packages/{id}/describe` 从 `installed_packages` BLOB 调 host；`POST /market/packages/{id}/source` 在包为活动版本时用 provider 的 base_url/models 与用户密钥创建 `openai-compatible` 来源；host 缺失/超时/拒绝映射 503/504/422。真实 River 0.1.1 已创建来源（base_url、6 模型、密钥入 Vault）。release/Docker 已携带 host 二进制；总门禁 **488**、契约 **53/63**。
- **host fetch/provider.models 已交付**：host `models` 模式用异步 QuickJS + 宿主 `ureq` fetch，仅允许 provider origin、无重定向、15 秒/2 MiB；`POST /market/packages/{id}/models`（活动版本 + writeOnly key）返回原包目录。host 测试与 mock 全链通过；总门禁 **491**、契约 **54/64**。
- PoC 未接网关：`fetch` 白名单仍是 JS stub，模块来自文件路径而非 `installed_packages`，没有 Vault/路由/真实 River 调用；因此所有包仍 `runnable:false`。
- 依赖缺口：29 个 Provider 包只在社区 `dist`，M2 的 `dist` 回退未实现；PoC 若要使用 River，必须先接受受控 tarball 或补 dist 安装路径，不能把手工放入说成产品能力。

### P3-M / M4 部分交付（2026-11-27）

- 市场抽屉新增已安装版本台账：状态、活动版本、provider ids、sha512/字节/文件数/安装时间；每行固定显示运行时未实现。
- Provider 候选可展开「安装版本」表单，必须手填精确 semver；未支持类型仍无安装入口。已安装版本可显式启用、禁用、回滚到指定版本。
- 已启用行新增「创建来源」：先调 describe 显示原包 provider/base_url/模型数，再填名称与 API Key；提交 `POST /source`，成功刷新来源列表。仅活动版本显示入口。
- 已启用行新增「同步账号模型」：只输入 Key，调 `POST /models`，显示原包返回的模型列表；不改来源、不落密钥。
- 市场抽屉新增「检查更新」：npm latest / dist index 兜底，包分组显示「更新可用 {version}」；安装仍由用户显式选择版本。
- 全链模拟已过：合成原包 config 指向本地 mock，经 `/source` 创建来源（`allow_private` 显式开启）→ `/sync` → `/v1/chat/completions` 得到 `mock-ok`；不含真实平台调用。
- 浏览器真实流程：128 条目录、真实 npm 包 0.2.74/0.2.73 预装；安装 0.2.72 → 启用 → 回滚；最终 0.2.73 为唯一活动版本且三条均 `runnable:false`。截图 53–57 与 61–63（含 390 中英）；0.2.71 的静态能力清单（9 项，含 `node:fs`/`node:child_process`/`network:fetch`）在已安装行显示。
- 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27d/`），市场抽屉含 4 个已安装版本与能力清单。
- 测试：前端 **257 passed**（market 5 项）；Rust **482**；契约 **51 路径 / 61 操作**。
- M4 退出条件未全部满足：缺少「配置来源 → 列模型/调用」，该段依赖 M3。

### P3 部分交付：source_models 元数据（2026-11-27）

- 迁移 022 新增 `source_models`，从现有 `sources.models` 直接回填；字段含 display_name/owned_by/reasoning/context_window/max_output_tokens/modalities/kind/free/origin/status/首次与最后出现/弃用时间。
- relay 新增 `CatalogModel { id, raw }`，同步保留平台原始条目；控件层提取元数据，路由仍只用 id。
- 同步未出现的旧模型标 `deprecated` 并保留；再次出现恢复 `available`；只改名/改凭据不覆盖已同步元数据；删除来源级联清理。`/v1/models` 在 7 天宽限内继续公布并标 `deprecated:true`。
- `catalogue` 响应新增 `details[]`，模块详情抽屉显示归属/上下文/输出/模态/推理/免费/状态；超过 50 个截断。
- 测试：Rust **482**（`source_models` 集成 1 项覆盖提取/弃用/恢复/保留/级联）；前端 **257**；契约 **51 路径 / 61 操作**；浏览器截图 64–66；几何矩阵 12/12 PASS（`.local/ui-audit-2026-11-27e/`）。
- 账号级目录并集已做：迁移 023、`?all_accounts=true` 显式同步、`?account_id=` 单账号同步、失败账号保留 last-good、账号池显示每账号模型数与「同步全部账号/同步此账号」。未做：账号级权限/按账号可见性、后台自动刷新（硬约束）、真实多账号平台验收。

### P4 部分交付：release 解包与备份恢复（2026-11-27）

- `release` 门禁通过并产出 `gateway-next-0.2.0-win64.zip`；解包后启动，health/app/market packages/Key+`/v1/models` 均正常。
- schema 22 备份完整性 `ok`、verify 通过；恢复到新目录启动后 `source_models` details 与 4 个已安装包都在。
- Linux/容器/systemd 未实测：本机无 Docker、WSL 未安装；Dockerfile 与 unit 仅静态复核，不标通过；SIGTERM 实机演练随 Linux 环境一起留下。

### P5 部分：免费车道真实验收（2026-11-27）

- 用户授权使用免费账号/免费车道；本轮只用 Kilo Gateway 免费池与 Our Free Model，未碰付费订阅额度。
- Kilo：真实 `/v1/models` 660 条、`/sync` 465 模型；`kilo-auto/free` 非流式/流式均 HTTP 200，流式有 `finish_reason` 与 `[DONE]`，`cost=0`；重启后再调用仍 200、目录仍 465、来源 `verified`。Anthropic `/v1/messages` 非流式/流式也 200（`message_start→message_delta→message_stop`，stop_reason=max_tokens）。
- 真实错误：Our Free Model 的 `deepseek-v4.1-flash-free` 返回 429 `upstream_rate_limited`。
- 面板请求记录截图 72。
- 客户端/网页免费账号：web-glm **guest** 授权成功，`glm-4-flash` 非流式/流式 HTTP 200（stop + [DONE]）；自动目录同步一次 `upstream_request_rejected`，来源 stale，但聊天成功。DeepSeek Cookie 401、元宝 401/502、豆包 STREAM_TRUNCATED、小浣熊 404，按凭据过期/不可用记录。
- 未完成：官方客户端反代协议与付费订阅平台各一条真实链路；web-glm guest 只覆盖网页/订阅型免费车道；免费 Magpie 包 zen-free 需要 fs/crypto，当前宿主不支持。

### 仍未收口

以下为摘要，执行顺序与下一步动作以 §10.3 为准。

- P3：`source_models` 元数据/弃用已交付；账号级目录并集、权限与自动刷新（受「不自动访问真实上游」约束）未做；真实样板平台目录→调用归 P5。
- P3-M：M3 受控运行原包；M4 的配置来源/列模型/调用闭环（依赖 M3）；社区 dist 回退与包/来源绑定。
- P4：release 解包与 schema 22 备份恢复已通过；Linux/container/systemd 实机与 SIGTERM 演练因本机无 Docker/WSL 未做。
- P5：本机有 active 账号（web-glm/qoder/wb-gateway），但无本轮真实调用授权；三类来源验收未开始。

### 交接提醒

- 旧截图、旧测试总数、历史真实记录不能替代当前工作树证据。
- 浏览器测试若使用自定义隔离数据，必须先核对测试前置假设（例如 `free-group-e2e` 要求 free 组 >12 个成员才初始折叠），否则会把“数据不满足”误报成产品缺陷。

## 10. 现行整改台账（2026-11-27 重排）

> **2026-11-30 更新**：Magpie 相关的现行工单与依赖顺序已移至[专项计划 G0–G6](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md#5-执行工单与放行条件)。下文保留 11-27 排期快照；其中「worker 尚未接入」「未做 dist 回退」等阶段性描述不再作为开工依据。其他项目任务仍按总体计划和后续变更记录核对。

> 本节只重排“还剩什么、按什么顺序做”，不改变 §2/§6/§7 的需求与验收口径；历史证据保留在 §9。当前门禁：Rust **482** / 前端 **257** / 契约 **51 路径 61 操作** / schema **22**。

### 10.1 一句话结论

R25 的四层里，**「目录可发现」「原包可安装（npm + 社区 dist）」已完成；「指定版本可运行」是当前唯一关键路径；「真实来源已验收」在它之后。** 插件市场不是界面工程，M3 也不是“加一个启用按钮”：没有隔离运行时，安装和启用只能停留在版本指针，不能宣传兼容。

### 10.2 完成度（不把相邻层混在一起）

| 层 | 当前状态 | 已有证据 | 不能据此宣称 |
|---|---|---|---|
| 目录可发现 | 已完成 | 128 条社区目录、缓存/离线、搜索分类、未支持类型标记 | 能搜到 ≠ 兼容 |
| 原包可安装 | 已完成：npm + 社区 dist | 精确 semver、sha512、身份/tar/平台校验、无脚本执行、版本保留/回滚、真实 npm 与 dist 包 | 已安装 ≠ 可运行；签名/发布者信任仍未做 |
| 指定版本可运行 | **部分：describe/source 已接入** | QuickJS host 产出 provider/base_url/models 并创建来源；未见 fetch/provider.models/流式/真实调用 | 能建来源 ≠ 可调用；所有包仍 `runnable:false` |
| 真实来源已验收 | 未开始 | 本机有 active 账号，但未授权、未调用 | 有账号 ≠ 已验收 |

### 10.3 任务表（按建议执行顺序）

| 顺序 | 任务 | 当前状态 | 下一步动作 | 完成判据 |
|---|---|---|---|---|
| 1 | **M3 运行时选型与隔离 PoC** | 决策 + PoC + host + gatewayd describe/source/models 已交付；真实调用/流式/UI 同步未做 | 用真实 River Key 做 models/call/stream；把 models 同步接到市场 UI；补 worker 启动/撤销/崩溃记录 | 无凭据 fixture 只能通过宿主中介访问指定来源；无 fs/env/命令/任意网络；超时、内存上限、kill/重启、撤销可演示；不满足就标“未支持”，不改宿主放宽 |
| 2 | **M3 原包兼容样板** | 依赖 1 | 选一个固定版本、未改源码的 Provider 原包；按导出/登录/目录/请求/流/续期逐项对齐；只给该来源/账号所需能力 | 加载→启用→建源→目录→经网关请求真实跑通；流式/刷新按包声明验证；纯模拟不算通过 |
| 3 | **M4 调用闭环** | 部分：安装/启用/回滚 + 创建来源 + 同步账号模型 UI + 本地 mock 调用已过；真实调用未做 | P3-M 包接入来源模型；市场显示「已安装未启用/已启用/更新可用/回滚」；配置来源→列模型→调用→禁用/回滚全流程与失败/离线/冲突用例 | 当前构建逐步操作通过并截图；只对实际跑通的包和版本宣传兼容 |
| 4 | **P3 账号级目录并集** | 已交付：迁移 023 + 全账号/单账号同步 + 并集 + 账号池 UI；账号权限/可见性未做 | 如需权限模型，再定义「某账号只允许哪些模型」并由路由执行；仍不做后台自动刷新 | 两个账号目录不同→并集正确；单账号失败保留 last-good；`/v1/models` 与面板一致；全程仅显式同步 |
| 5 | **P4 Linux/容器/systemd** | Windows release/备份已过；Linux 阻塞 | 需要一台 Linux 主机或 Docker/WSL；跑 Dockerfile、systemd unit、SIGTERM drain、重启、备份恢复 | 真实 Linux 上启动/调用/停止/重启通过；未跑就保持“未验证” |
| 6 | **P5 三类来源真实验收** | 免费 API 车道（Kilo）已完成；客户端反代/订阅未做 | 只用免费账号；再补客户端协议与订阅各一条，做目录→调用→错误/刷新/重启 | 三条都有当前 HEAD 的真实证据；不用付费额度；未测项明确登记 |
| 7 | **M2 后续增强** | npm + dist + 更新检查已交付；签名/绑定未做 | 发布者签名/信任、来源与包绑定冲突、后台自动更新 | 不默认后台安装/更新；失败不留半安装；绑定冲突显式 |
| 8 | **Git 提交/推送** | 未做 | 按功能拆分 commit；先确认工作树、移走 `web-dist`、脱敏 URL/token；单独授权后 push | 提交历史可复核；仓库无明文凭据 |

### 10.4 现在就能做 / 必须等待

- **现在就能做（不需要外网授权）**：第 1 项 M3 worker/QuickJS PoC（本地 mock）；第 4 项账号级并集；第 8 项前的提交前整理。
- **需要环境**：第 5 项 Linux/容器/systemd。
- **需要用户明确授权**：第 6 项 P5 真实调用；第 8 项 commit/push。
- **必须等 M3 结果**：第 2、3 项；M3 若判定无法隔离，R25 只能停在“可发现/可安装”，不能把包标为兼容。

### 10.5 本阶段明确不做

- 不把 Magpie 原包逐个改写成 TOML，也不把“能安装”当“兼容”；
- 不恢复聊天工作台、Agent 控制台、MCP/工具执行、Artifacts、浏览器或独立账号页；
- 不在网关主进程、无隔离 Bun/Node 或仅有子进程边界的环境执行市场代码；
- 不默认后台安装/更新，不读取系统包管理器私人令牌，不运行安装脚本；
- 不用真实平台调用替代 M3 的隔离验收，也不在未授权时消耗账号额度。

### 10.6 下一步建议

决策与 PoC 第一门已过（[M3-RUNTIME-DECISION.md](M3-RUNTIME-DECISION.md)、`poc/m3-runtime/`）：下一步把 JS fetch stub 换成 Rust 宿主中介、从 `installed_packages` 解包、固定 worker stdio 协议并接入网关，再谈 River 的目录/调用；同时可并行做第 4 项账号级并集。Linux 与 P5 分别等环境和授权；29 个仅 `dist` 的包需要 M2 的 dist 安装路径，不能用手工 tarball 冒充产品能力。

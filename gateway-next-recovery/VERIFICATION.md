# 本轮验收记录 · 2026-11-13

> **本文件是历史验收快照，不描述当前版本。**
>
> 它记录的是工作台仍存在的时期。工作台已按 `REQUIREMENTS.md` 第 3 节删除，
> 因此文中「导航 6 项：…工作台…」「工作台 375/768/1280/1920px」等表述对当前
> 版本**不再成立**。当前导航与验收项见 `UI-CHECKLIST.md`，交付结论见
> `DELIVERY-REVIEW-2026-11-14.md`。保留原文是为了留下可追溯的历史证据。

## 2026-11-14：按实际用途收敛范围 + 端点主动检测

见 [SCOPE-2026-11-14.md](SCOPE-2026-11-14.md)。按用户更正的需求（只需端点与模型可用性）移除工作台与密钥限流配额，保留 `key_id` 归属；新增 `POST /api/v1/sources/:id/probe` 端点检测，走模型列表、不消耗对话额度、不评判模型。Rust 154 / 前端 105 测试，端点检测 6 + 观测 5 + 插件 13 + 聊天 32 + 验证 12 + 身份 6 + 映射 4 端到端通过；契约 17 路径 22 操作。浏览器实测导航 5 项、探测结果显示正确、375px 无溢出。

## 2026-11-14：M5/M6 可观测性与运维

见 [OBSERVABILITY-2026-11-14.md](OBSERVABILITY-2026-11-14.md) 与 [OPERATIONS.md](OPERATIONS.md)。Rust 154、前端 153 测试，可观测性 5 / 密钥限额 13 / 插件 13 / 聊天 32 / 验证 12 / 身份 6 / 映射 4 端到端通过；契约 17 路径 22 操作。新增管理员保护的 Prometheus 指标端点（无标签）、备份/校验/恢复脚本，并实际完成"从零部署→建源→建密钥→真实调用 200→指标计数"与"备份→integrity_check ok→恢复"两轮演练。

## 2026-11-14：M2 客户端密钥治理（归属 + 限流 + 配额）

见 [KEY-LIMITS-2026-11-14.md](KEY-LIMITS-2026-11-14.md)。Rust 153 测试、前端 153 测试、密钥限额 13 / 插件 13 / 聊天 32 / 模型验证 12 / 执行身份 6 / 请求映射 4 集成通过；fmt、Clippy、构建、契约（16 路径 21 操作）通过。浏览器实测创建密钥→设置限额→保存回显→真实调用触发 429，375px 无溢出；期间修复了用量文字粘连的间距缺陷，并修正了限流中间件误伤管理接口的缺陷。

## 2026-11-14：M3 请求侧字段映射

见 [REQUEST-MAP-2026-11-14.md](REQUEST-MAP-2026-11-14.md)。Rust 153 测试、前端 148 测试、请求映射 4 / 身份失效 6 / 插件 13 / 聊天 32 / 模型验证 12 集成通过；fmt、Clippy、构建、契约通过。清单可改名既有请求槽位并注入固定常量，响应校验不变。测试期间发现并修复了“非流式请求丢失 `stream:false`”的回归。本轮未做浏览器截图。

## 2026-11-14：插件执行身份与验证失效闭环

见 [PLUGIN-IDENTITY-2026-11-14.md](PLUGIN-IDENTITY-2026-11-14.md)。Rust 149 测试（新增 11 项）、前端 148 测试、插件13/聊天32/模型验证12/身份失效6 集成回归通过；fmt、Clippy、独立构建、契约检查通过。真实二进制验证了“改文案不失效、改执行语义失效、不隐式探测、重复重启幂等、同库第二实例被拒”。本轮未新增浏览器截图，界面视觉沿用上一轮验收。

## 2026-11-14：独立复核与有界动态表单

详细结果与逐步骤截图见 [PLUGIN-REVIEW-2026-11-14.md](PLUGIN-REVIEW-2026-11-14.md)。本轮新后端138测试、前端148测试、插件13/聊天32/模型验证12集成回归通过；fmt、Clippy、构建和增强契约检查通过。动态表单创建→保存→编辑无秘密回显→工作台SSE成功已实际操作截图。浏览器截图超时、缺失插件/密钥/记录等未完整操作的分支逐项列出，不宣称全矩阵验收完成。后文为历史记录。

## 最新增量：协议 profile 真正驱动转发（M3 第一刀）

上一轮插件只到"描述符"——能声明、能展示，但所有插件实际都走同一套硬编码的
`chat/completions` + `Authorization: Bearer`。这一轮让清单**真的改变线上行为**。

### 契约

`PluginDescriptor.protocol_profile`：`chat_path` / `models_path` / `auth_placement`
（`bearer` | `header` | `none`）/ `auth_header` / `api_version_header` + `api_version`。
缺省即为原有行为，旧清单与旧客户端零影响。

### 安全边界（逐条有测试）

| 边界 | 实现 | 测试 |
|---|---|---|
| 只能改路径，不能改主机 | `endpoint_with_path` 只把相对路径追加到源 `base_url`；拒绝绝对路径、`//host`、`..`、查询串、片段、反斜杠、空白 | `profile_rejects_paths_that_could_change_the_destination`、`a_manifest_cannot_declare_an_absolute_or_off_host_path`、`a_profile_cannot_redirect_an_authenticated_request_off_host` |
| 凭据是移动而非复制 | `auth_placement = header` 时不设 `Authorization` | `a_protocol_profile_changes_paths_and_credential_header_on_the_wire` |
| profile 不能凭空造凭据 | 源的 `auth_kind` 仍是否发凭据的唯一依据 | `a_profile_cannot_supply_a_credential_to_an_unauthenticated_source` |
| 头名/头值不能注入 | RFC 7230 token 字符集；头值拒绝控制字符 | `profile_header_names_and_values_cannot_inject_headers` |
| 版本头必须成对 | 只有名字没有值 → 校验失败 | `profile_version_header_requires_both_halves` |

### 端到端实测（真实二进制 + 独立 mock，非单测）

同一 mock、同一 `base_url`，两个源按各自插件 profile 发出**不同的请求**：

| 源绑定 | 上游实际收到 | 认证头 |
|---|---|---|
| `openai-compatible` | `POST /v1/chat/completions` | `Authorization: Bearer stock-key-123` |
| `vendor-probe`（本地清单） | `POST /v1/v3/completions` | `X-Api-Key: vendor-key-456` + `X-Api-Version: 2024-06-01`，**Authorization 为 null** |

模型清单同样生效：`GET /v1/models` vs `GET /v1/v3/models`。
恶意清单（`chat_path = "https://evil.example/collect"`）在加载期被拒
（`manifest_invalid_descriptor`），**两个正常插件不受影响**，界面上以"1 个清单被跳过"呈现。

### 自查发现并修正

- `endpoint_with_path` 最初先 `trim()` 再校验，导致 `" v1/chat"` 这种带空白的清单路径被**静默洗白接受**。已改为不 trim：带空白即拒绝，避免把清单作者的笔误藏起来。
- 旧的 `authenticate` / `security::endpoint` 包装在改造后成为死代码（clippy 警告），已删除而不是留作"兼容层"。
- 模型验活探针原本走 `relay.send`，会绕过 profile——已改为同一 profile，否则会出现"验活绿、实际红"。

### 验证结果

- Rust **125 tests passed**（上一轮 112），fmt + clippy `-D warnings` 干净。
- 前端 **129 tests passed**（本轮未改前端逻辑）。
- 集成 **32 + 12 checks passed**；契约 **15 条路径一致**。

### 未做

字段级 JSON 映射（请求/响应体改写）、错误字段映射、分页与区域参数。因此目前只能接
"路径与认证头不同、但请求/响应体仍是 OpenAI 形状"的上游；真正异构的协议转换仍需
在插件里写代码，不是靠清单。

## 上一轮：适配插件（描述符阶段）与接入源绑定

目标不是"再加一层配置"，而是把平台知识从核心里挪出去，并保证挪错时**响亮失败**。

### 做了什么

- 新增 `crates/gateway-plugin-api`（版本化、纯传输契约，无运行时/网络/存储）与 `crates/gateway-plugin-registry`（发现、校验、内置清单、单文件失败隔离）。两者此前不在 workspace 成员里，本轮一并接入。
- 内置 `openai-compatible` 插件改为**自带 TOML 清单**（`manifests/openai-compatible.toml`），与外部清单走同一个解析器和校验器；不再用代码构造描述符绕过 TOML。
- 迁移 `003_source_plugin.sql`：`sources.plugin_id` 默认 `openai-compatible`；`verification_source_revision` 触发器重建为把 `plugin_id` 计入变更集（换适配器即让旧验证结果失效）。
- `SourceInput.plugin_id` 可选；`/api/v1/plugins` 新端点；`health` 增 `plugins` / `skipped_plugins`，`limitations` 增 `plugins_descriptor_only`。
- 前端：新「适配插件」页；来源卡显示绑定插件并在插件缺失时给出提示；来源表单可按注册表选择插件。

### 修正的实质问题（本轮自查发现）

| 问题 | 后果 | 处理 |
|---|---|---|
| `SOURCE_COLUMNS` 追加 `plugin_id` 后，`encrypted_secret` 的读取下标仍是 12 | 密文槽位读到插件 id 字符串 → **每个带密钥的源都像凭据损坏**（表现为 `VAULT_UNAVAILABLE`） | 用命名常量 `PLUGIN_ID_INDEX` / `ENCRYPTED_SECRET_INDEX` / `CONFIG_REVISION_INDEX` 替代魔数；新增回归断言「密文 ≠ 插件 id 且插件 id 不能解密」 |
| 新源表单默认选「排序最靠前的插件」 | 装一个外部清单后，新建源会被默认绑到它 | 改为默认取内置插件；补测试用排在前面仍必须以 `openai-compatible` 为默认 |
| 绑定插件消失后来源卡无提示 | 界面显示正常，实际每次请求都 503 | 卡片显示「此上游绑定的适配插件当前不可用，网关不会改用其他适配器」，并补组件测试 |
| 插件查询异常时 `plugins.data!.plugins` 直接解引用 | 来源页整页崩溃（原有 auth 测试因此暴露） | 改为 `Array.isArray` 守卫：只有真正拿到清单才判定缺失 |
| 契约枚举 `AdapterKind::OpenAiCompatible` 经 `rename_all` 推出 `open_ai_compatible` | 手写清单写 `openai_compatible` 会被拒 | 显式 `#[serde(rename = "openai_compatible")]` |

### 验证结果

- Rust：**112 tests passed**（原 108 + registry/api 新增），`cargo fmt -- --check` 与 `clippy -D warnings` 通过。
- 前端：**129 tests passed**（原 120 + `tests/plugins.test.tsx` 9 项），TypeScript strict 与生产构建通过。
- 集成：`scripts/integration.mjs` **32 checks passed**；`scripts/verification-integration.mjs` **12 checks passed**。
  （后者此前未传 `--admin-token`，在强制认证后必然启动失败，属既存缺陷，本轮一并修正。）
- 契约：`scripts/contracts.mjs` 报告 **15 条路径与代码一致**，secrets 仍为 write-only，未知 Chat 字段仍被拒绝。

### 浏览器逐步骤（1500×960 headless Chrome，CDP 截图）

| 步骤 | 结果 | 截图 |
|---|---|---|
| 登录后侧栏出现「适配插件」 | 6 项导航：概览/上游源/适配插件/工作台/访问密钥/请求记录 | `p02_overview.png` |
| 插件页（暗色） | 2 个插件卡片 + 「2 个清单被跳过」，能力按实际声明显示"不支持" | `p03_plugins_dark.png` |
| 插件页（浅色） | 与暗色一致，无样式塌陷 | `p13_plugins_light.png` |
| 新源表单默认插件 | `openai-compatible`（外部清单排在前也不影响） | `p08_form_default_fresh.png` |
| 切到外部插件并保存 | 保存成功，卡片显示 `适配插件: local-test-adapter` | `p09_form_filled.png`、`p10_after_save.png` |
| 移除该清单后重启 | 卡片显示「此上游绑定的适配插件当前不可用…」，状态徽章转「异常」 | `p12_sources_plugin_gone.png` |
| 同一状态下的请求 | `503 PLUGIN_NOT_AVAILABLE`，**未**回退到内置适配器 | 接口实测 |
| 375px 窄屏插件页 | `scrollW=375`，卡片与跳过列表均无溢出，导航转网格 | `p14_plugins_375.png` |

- 跳过原因不回显清单内容、插件列表不含绝对路径：以 `curl` 断言输出中不含 `.local/plugins` 与清单里的假密钥字样。
- 验收用的 3 份临时清单（1 份有效 + 坏 TOML + 未来契约版本）与 1 个临时来源已定点删除，`.local/plugins/` 已清空。

### 未做 / 不宣称

- 插件只到**描述符**阶段：不加载动态库、不起子进程、不做 JSON-RPC、无热加载、无签名/校验和、无上传与插件市场。
- 能力标签（embeddings / vision）只是声明，本版本仍只转发文本 Chat；Reranking 同理。
- 提供方特定的协议转换（声明式 profile：字段映射、错误字段、模型路径）尚未实现——目前所有插件走的仍是同一套 OpenAI 兼容转发。
- 未测真实第三方上游；全部使用本地 mock 与临时密钥。

## 管理员认证门禁逐步骤截图

- 认证前只有登录卡，不挂载 Shell、来源、工作台、密钥、记录或受保护查询；截图：`call_79b012e0cb9f4148905c4f0e2c8c2d81-tool-result-34bd9f6d-f8cc-47ec-b920-53315af3a945.png`。
- 错误 token 显示双语可定位错误、错误码和 request ID；截图：`call_f7be85df09ab4fdc807909b2d0b0f85d-tool-result-d200a7c1-a8dc-49ca-b032-2f873554a28a.png`。
- 正确临时 token 通过受保护 health 验证后，深链接来源页恢复并挂载；截图：`call_a6528b7287fb45a5943c8289d7bfd181-tool-result-cfb9cb27-afcd-447c-adaf-2a180a503cdc.png`。
- 退出登录清空凭据并卸载受保护页面，返回登录卡；截图：`call_cd62e34f81f24ddfa46b21b74a4c8601-tool-result-88ee8b83-061a-4a25-9759-3c5b2ba0d7c0.png`。
- 前端认证门禁 **120 tests passed**；管理员强制 token 的 API 回归 **32 checks passed**；未认证管理接口返回401，客户端 Bearer key 与管理员 token 分离。
- 预览脚本没有环境 token 时只生成本次本地进程临时 token并打印一次，不写项目数据；用户真实 token 不进入截图/仓库。


- 后端现在无论 loopback 还是云端监听，都要求至少24字符 `GATEWAY_ADMIN_TOKEN`；没有 token 不启动管理网关。
- `/healthz`、`/readyz`、静态 `/app/` 可公开；所有 `/api/*` 管理读写要求 `X-Gateway-Admin`，`/v1/*` 仍只要求独立客户端 Bearer key。
- 前端未认证只挂载登录卡，不挂载来源、工作台、访问密钥、请求记录或任何受保护查询。token 通过保护 health 验证后才进入 Shell。
- 登出/401清理 sessionStorage、内存 token、Query/mutation cache，并卸载敏感页面和一次性密钥；不重放 mutation；深链接 hash 登录后恢复。
- 预览无环境 token 时仅生成本次本地启动临时 token并终端打印一次，不写项目数据；真实部署用环境变量，不把 token 写命令行/日志。
- 本轮新增前端认证门禁测试已并入全量前端测试；后端边界回归同步调整为强制管理员认证。


详见 `UI-CHECKLIST.md` 和 `UI-EVIDENCE-2026-11-13.md`。五个页面关键操作已取得33份步骤截图，未截图的分支、工具超时和未实测DPI均单列，不宣称完整矩阵通过。

- 修复隐藏页面的原生弹窗未释放问题；浏览器回退/前进截图确认遮罩释放且草稿保留。
- 隐藏页模型验证GET查询暂停，后台任务照常运行。
- 修复手动模型列表变化后过时选择占用20项名额；新增6项渲染测试。
- 手机请求记录取消绝对定位，恢复每列中文/英文标签，详情按钮正常流排列；新增7项渲染测试。
- 768宽英文表格发现辅助标题越过滚动容器造成861px整页宽度；补position:relative并加入样式回归，正式构建后753px=clientWidth，修复截图已取得。
- 前端84测试、类型检查、生产构建和Rust重新编译通过；25+12端到端、14接口路径契约重新通过。仅UI改动，未重跑全量Rust单测。
- 本轮仅本地mock和临时密钥；两项测试资源已定点清理，用户真实配置不变。未提交Git。

## 历史增量：工作台与事件触发模型验证

- 用户选择仅新增/同步后自动验证；不周期复测。来源逐个开启、选定最多20模型、每来源每日最多40自动入队、全局任务上限100、并发2/来源1、30秒超时，无自动重试。默认关闭。
- 导航与文案改为工作台 / Workbench，旧 #playground 链接兼容。
- 迁移002保留旧数据，加入配置版本、验证设置、逐模型结果、批次与持久化队列；启动仅中断旧任务，不重放。
- 模型结果绑定来源＋模型＋配置版本；独立显示 available/unavailable/inconclusive/stale；普通来源最近请求结果不代表所有模型可用。
- 修复来源与验证设置分开提交导致并发恢复已关闭开关的问题，使用单一事务保存；入队检查绑定保存事件快照，旧事件不能给新配置授权探测。鉴权/额度失败原子取消同批剩余排队任务。
- 前端69项测试、Rust77项测试、fmt/Clippy -D warnings、生产构建通过。验证功能12项端到端检查＋原有25项回归重新通过，14路径契约检查通过。
- 浏览器实际创建了指向本地mock的来源，选择3个模型，保存后出现排队任务；后台得到可用、无法确定和不可用三个独立结果。来源页与工作台已读取同一结果、时间、耗时、请求ID。
- UI验收发现内置浏览器焦点变化时任务GET轮询被暂停，修正为仅有活跃验证任务时允许后台读取；失焦测试确认只GET不POST且任务结束后停止。修正后浏览器刷新确认结果可读，但没有再次通过浏览器创建新批次完整验证失焦期间实时刷新；该路径由组件回归覆盖。
- 工作台375/768/1280/1920px尺寸检查无整页横向溢出，桌面侧栏208px、主区右侧。中文深色桌面截图已取得；英文浅色手机截图工具超时，最终手机视觉矩阵仍未完整验收。真实系统DPI/浏览器zoom未测试。
- 只使用本地mock，没有自动调用用户真实来源；临时来源src_c603597d3c9506c1baeb306ed4faa617已定点删除，保留模拟来源与脱敏请求历史。未提交/推送Git。
- 本轮浏览器未重新执行JSON/SSE正常发送及停止；原有端到端25项与前端测试重新覆盖，之前浏览器操作保留为历史验收，不冒充本轮新增执行。

## 历史增量：接入闭环易用性

以下为本次后续迭代的实际结果；后文保留最初验收历史，不把旧的截图限制误当作本轮结果。

- 上游源增加名称/URL/模型 ID 搜索与全部、启用、停用、演示、需关注筛选，显示结果数量和无结果清除入口。
- 调试台分别提示无来源、全部停用、未配置模型；响应记录本次提交的 JSON/SSE 模式，不随表单开关变化。
- 访问密钥页新增客户端接入指南：显式选择 model@source、当前实例 /v1 地址、curl/POSIX shell 与 Node.js fetch 示例。使用 GATEWAY_API_KEY 环境变量，不读取上游秘密或一次性 token。
- CopyValue 多行示例按内容调整高度；原有单行地址和秘密展示行为保留。
- 新增 React 渲染测试，包含来源筛选/清除、表单必填/取消、对话框 cancel 事件（不是原生浏览器 Esc 的替代）、表单切换语言/主题保持、调试请求参数与模式、客户端示例选择。
- 本轮前端 **59 项测试通过**，类型检查与生产构建通过；Rust 网关重新构建通过（本轮未改 Rust 逻辑，未重新运行全量 Rust 单元测试）。
- 本轮 25 项端到端回归与 12 路径契约检查重新通过。
- 浏览器实际验证：搜索无结果、清除、停用筛选、客户端显式模型选择与示例生成、JSON 正常回答、旧结果保持 JSON、SSE 发送/停止恢复。
- 中文浅色桌面、中文深色大屏、英文深色手机页面截图已取得；涉及页在 375/768/1280/1920 宽度无整页横向溢出，并确认桌面侧栏为 208px，主区在右侧，小屏上下排列。
- 本轮测试仅调用已有本地 mock，不创建/导出用户密钥、不调用真实第三方。部分浏览器 click 仍需页面已观察按钮事件回退，单独记录，不冒充物理点击。
- 截图并未覆盖所有页面×所有主题×所有语言的完整矩阵；真实系统 DPI/浏览器缩放仍未实测。


## 交付位置

独立源码目录 `gateway-next-recovery/`；原 `gateway-next/` 在本次检查时仅有构建缓存，无可读源码。没有修改 `aigw2`、恢复旧工作树、提交或推送 Git。源码消失原因仍未确认。

本地预览 `http://127.0.0.1:8830/app/`，只绑定回环。预览由 scripts/preview.ps1 启动，提供自动标明的本地 mock；未配置或访问用户真实第三方 API。

## 已实现

- 五个操作页：概览、上游源、调试台、访问密钥、请求记录。
- 中文/English、浅色/深色、偏好持久化；主题/语言切换不清空当前调试输入与回答。
- 接入源 CRUD、静态模型、模型同步、显式最小对话测试。同步清单不等同于验活。
- 上游凭据加密与下游访问密钥隔离；SQLite/WAL 持久化；不保存对话原文。
- 文本 OpenAI Chat 普通/流式转发、终止、脱敏错误、请求记录和未知 usage 的明确展示。
- 来源配置及凭据来自同一存储快照；模型同步/完成状态使用条件更新，防止并发修改导致旧结果覆盖新配置。

## 自动验证

本机 Windows MSVC，Rust stable 1.99.0，Node 26.13.0：
- Rust tests **51 passed**（凭据 6、存储 15、转发单元 16、转发本地集成 11、管理边界 3）。
- 前端 tests **28 passed**，TypeScript strict 和 Vite 生产构建通过。
- fmt check、Clippy workspace/all-targets `-D warnings` 通过。
- `scripts/integration.mjs` **25 checks passed**：配置与密钥保存、鉴权隔离、SSE/异常帧/取消、轮换撤销、重启恢复、明文不落数据库及元数据目标拒绝。
- `scripts/contracts.mjs`：12 条接口路径与 OpenAPI 一致。该检查不等于完整 schema 自动生成/全字段覆盖。

## 浏览器实际执行

使用官方内置浏览器，目标新版 8830：
- 加载桌面控制台、进入来源页、填写并保存本地测试来源；重启后来源仍在。
- 切换英文和深色，再切回中文浅色；页面文案/主题状态变化，调试输入和响应未清空。
- 通过调试台发送流式请求，获得正常回答、request ID、首字节/总耗时；未知 usage 保持未知。
- 发起并停止流式请求，页面显示“已停止”，发送控件恢复可用。
- 创建临时访问密钥、确认只显示一次、停用并看到状态改变。
- 临时来源和临时密钥均通过管理 API 定点删除；保留 mock 和本轮脱敏请求记录。

浏览器语义 click/press 在本机多次超时或仅聚焦；部分流程使用可见 DOM 点击，其余采用已观察到的页面按钮 `el.click()` 事件回退。没有用 Node HTTP 冒充浏览器点击。

## 视觉检查与修复

- 已截图检查旧版与新版 1280/1440 桌面布局。
- 已取得 375px 深色英文来源页截图，发现状态徽章挤压自定义来源标题/URL、英文导航横向滚动。
- 随后已修复：窄屏来源头用 grid，徽章单独一行；小屏导航三列换行。
- 修复后再次构建、前端 28 测试通过，375px 页面宽度检查通过。
- 来源页测过 1440、1280、1024、768、390、375 宽度，没有整页横向溢出。宽度检查不能替代视觉验收。

**未完成/限制**：修复后手机截图再次遭遇 `browser screenshot surface preparation timed out after 3000ms`，因此手机最终视觉复核尚未完成。未完整完成所有页面 × 两种主题 × 两种语言的截图矩阵；真实浏览器 zoom/Windows 125%/150% DPI 未实测。保留最新桌面预览让用户直接检查。

## 不宣称已支持

订阅/OAuth/客户端特殊反代、Anthropic Messages、Responses、工具/图片/音频、账号池/熔断/额度限流、多租户、备份迁移、容器和 Linux 实机部署均不在本轮完成范围。非 Windows AES 算法路径在 Windows 单测中验证，但 Unix 文件权限分支和 Linux 运行未实测。当前是单节点文本 API 可用底座，不是完整生产网关。

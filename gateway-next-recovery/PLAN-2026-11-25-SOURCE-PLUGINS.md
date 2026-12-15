# 接入源插件整改计划（2026-11-25，v2）

> 本文件是**规划契约**：分阶段、可验收、写清不做什么。动手前先读它，改完回来更新状态。
>
> v2 依据你提供的 `magpie-完整功能文档-2026-11-25.md` **全文**重写增量；v1 只读了上游源码快照，且把「文档不在工作区」写错了。

## 0. 依据与一处更正

你点名的文档在 **D: 盘的 git worktree** 里，不在 `C:\Users\liang.zhao\Downloads\网关项目\`：

| 项 | 值 |
|---|---|
| 路径 | `D:\Users\liang.zhao\AppData\Roaming\SPB_Data\.zcode\worktrees\68d7\网关项目\magpie-完整功能文档-2026-11-25.md` |
| 大小 / 行数 | 116,827 bytes / 1,432 行 |
| sha256 | `51237fac36d0b3791d42a50c15eb0e3f3379d52b736eee5758db6bcd28f57f8b` |
| 文档快照 | `yetone/magpie@5a62ff9`（2026-11-25 14:48 +0800）；`magpie-community/plugins@bbd3a2e`（14:28） |

**更正**：v1 §0 写「该文件已不在工作区」是错的。我只搜了 `C:\...\网关项目\`，没有搜同一项目的其他 worktree。文档已逐章读完（§0–§20 + 附录 A/B/C），v2 的事实以文档为准；v1 与文档冲突的数字、判断在下文逐条修正。这与台账 R16「只查本地快照就当调研过了」是同一类错误，已记入走偏记录。

| 来源 | 版本 | 用途 |
|---|---|---|
| 用户提供的中文文档 | `5a62ff9` 快照，2026-11-25 16:09 生成 | **主依据**：产品边界、目录语义、凭据所有权、观测口径、部署 |
| `github.com/yetone/magpie` | `83f061e`（v1 时读的源码快照） | 契约细节复核（`internal/plugin/`、`docs/subsystems/`） |
| `github.com/magpie-community/plugins` | `bbd3a2e` | provider 插件实现与发布流程 |
| 本项目 | `gateway-next-recovery` 工作区 | 现状证据（见 §3） |

本文引用的原文/源码副本在 `网关项目/magpie_docs/`（`provider-plugins.md` 471 行、`plugin-runtime.md`、`qoder_index.mjs` 4,303 行、`magpie_providers.go`、`magpie_registry.go`、`magpie_load.go`、`qoder_README.md`）。

### 0.1 v2 相对 v1 的实质增量

只列**会改计划**的；不重复 v1 已有结论。

| # | 文档事实 | 证据 | 对计划的修改 |
|---|---|---|---|
| Δ1 | 模型目录是**双源 + 离线回落**：厂商列表优先，models.dev 补显示名/推理档/上下文/价格；离线用上次缓存，首跑用内置副本，几分钟后重试；`refresh-every`（最短 10 分钟/可关）、`auto-include` 通配、展示清单 `+new -old`；弃用/410 的模型移除，成功一次或一周后恢复 | §4.3（244–256） | P0 的 `models` 从几个布尔扩成 catalogue 策略；P1 增 last-good、定时刷新、新增模型提示、弃用宽限；新增 **D11** |
| Δ2 | `/v1/models` 返回 `id/display_name/owned_by/reasoning/supported_reasoning_levels/context_window/max_output_tokens/modalities/kind`，支持 `?kind=`、`?format=text`；我们当前只有 `id/object/created/owned_by` | §5.2（364）；`gateway-control/src/sources.rs:769-806` | P1 增 `/v1/models` 契约与元数据存储；新增 **D12** |
| Δ3 | **导入即接管**：导入 ChatGPT 登录会让源工具登出；Claude 登录文件虽保留，但源工具第一次运行会轮换凭据使副本失效；`access-only` 可保留源登录 | §7.2（559）、§15.5（1150） | 新增 **D9**：默认只读导入；接管必须显式选择并提示后果；P0 增 `credentials.import`；P4 增确认界面 |
| Δ4 | 额度读数**永不阻塞请求**：路由用上次读数；启动首次读 ≤3 秒；1 分钟后后台重读；额度失败立即重读；上限是「读到即停」不是硬保证 | §7.3（564–570） | 新增 **D10**：目录/用量读取不得进聊天热路径；P5 窗口只展示「读数 + 时间 + stale」 |
| Δ5 | 插件契约还有 `chat.params`、`usage`、`search`、`tool`、`events`、`auth.import/importFrom`、`auth.cli`、`auth.keepAlive`、`magpie.options`；`auth.refreshLead/rotating` 是续期参数 | §8.6（646–661） | P0 键表补全；P2 只实现 `auth/models/chat/refresh/checkin/usage`，`search/tool/events` 明确不做 |
| Δ6 | 同一 provider id 可被两个插件服务，必须明确「谁在服务」、可切换（`prefer`/`plugin use`）；内置订阅迁移用 `movers`+`min`，状态 `moving/plugin/back/failed/removed` | §8.6、`provider-plugins.md` | P3 从「一张映射表」升级为**冲突裁决 + 迁移状态机** |
| Δ7 | 签到不是「每日 GET 一次」：状态有 `claimed/done/ineligible/inactive/captcha/failed`，带 `until`，北京时间日循环，中午前的临时态会重问 | `provider-plugins.md` 签到节 | Q4 细化：声明式签到只表达单请求 + 成功判定，状态机进 wasm；签到失败不影响对话 |
| Δ8 | 隔离数字：`load` 钩子 20 秒、`models` 钩子 20 秒（在 30 秒刷新截止内）；模型级 401 不应登出；OAuth access 过期 401 应先续期 | `provider-plugins.md` | P1 验收增两类 401 与 20/30 秒界限 |
| Δ9 | 观测区分 request 与 attempt；attempt 记录 `handed_on/tier_asked/sent/served/upstream_stop/sent_model/provider_key_id/name/provider_account`；被后续重试回答的算 `retried` 不算失败 | §6.7（522–529）、§11.2（916–921） | P5 attempt 字段按此定；**撤回** v1 的「网关密钥能力矩阵」 |
| Δ10 | 优雅退出：SIGTERM → 先 503 → 停止接收 → 等在飞（默认 7 秒，可调） | §16.2（1175） | P5 增运维项；现状只有 `ctrl_c`（`gatewayd/src/main.rs:207`），Unix SIGTERM 未处理 |
| Δ11 | 供应链：release SHA-256 + ed25519；dist tarball sha512；跨主机重定向丢 `Authorization`；带凭据的请求永不走镜像 | §9.5（839）、§15.4（1137）、`magpie_registry.go:329-337` | P3 校验与重定向规则具体化 |
| Δ12 | 规模是 **45 个本地 provider 包 / 52 条 registry Provider 条目 / 72 个 provider id**；v1 写成「52 个 provider 插件」 | 附录 B.1、§9.2 | 修正 §2.4 与附录 |
| Δ13 | 网关密钥矩阵、Sessions/Library/MCP/Artifacts、Masking、遥测、remote magpie 都是 magpie 的产品面 | §10–§15 | P5 撤回密钥矩阵；masking 只借「稳定占位符 + fail-closed」到日志脱敏，不立项 |

---

## 1. 你的原话拆成 R 条目

| 编号 | 原话 | 判据 |
|---|---|---|
| **R-P1** | 「看一下 magpie-完整功能文档-2026-11-25.md」 | 必须真的读文档/源码；缺文件要说明并重新取证，不能拿摘要糊弄 |
| **R-P2** | 「里面很多功能都是现在项目想要的」 | 要逐项比对，指出**哪些**想要、**为什么**、**优先级**，而不是笼统说"都想要" |
| **R-P3** | 「尤其是接入源插件」 | 主线必须是「接入源插件」，其他功能让路 |
| **R-P4** | 「你帮我梳理一下，给出一个完整的整改计划」 | 产出可执行的分阶段计划：现状证据、裁决、阶段、验收断言、不做什么、风险 |
| **R-P5** | 「依据这个文档，再分析一下」 | 先更正 v1 的事实错误；给出「文档 → 计划」的增量；范围外的功能不许塞进来 |

---

## 2. magpie 的「接入源插件」是什么（事实层）

### 2.1 它不是描述符，是可执行包

magpie 的 provider 插件就是 **npm 上的 ESM 包**，同一份代码同时跑在 OpenCode 和 magpie 里（`magpie-community/plugins` README 原文：「The packages work in OpenCode and in magpie, which runs OpenCode's provider plugins」）。

`packages/qoder/index.mjs` 末尾导出的对象就是完整契约：

```js
export const QoderAuthPlugin = makePlugin(SITES.qoder)   // 一个 async ({client}) => plugin
```

`makePlugin` 返回的对象键（`index.mjs:3999-4175`，文档 §8.6 为同一契约）：

| 键 | 作用 |
|---|---|
| `"chat.headers"(input, output)` | 请求头钩子；按 provider/model 过滤，可写会话头 |
| `"chat.params"(input, output)` | 请求参数钩子（温度、档位等）；不能改 `model`/`stream`/工具集 |
| `auth.provider` | 这个插件服务的 provider id |
| `auth.methods[]` | **多种登录方式**：`oauth` / `api`，含 `label`、`labels`（多语言）、`placeholder`、`keyless`（免填 key）、`keyAsked`（prompts 自己收 key） |
| `auth.refreshLead` | 到期前多久续期（毫秒） |
| `auth.rotating` | refresh token 是否一次性（Qoder 明确「spends a refresh token once」） |
| `auth.keepAlive` | 空闲时是否保活登录；`false` 表示不主动续期 |
| `auth.refresh(auth)` | 续期：单飞锁、并发读到旧/新令牌的处理、401 后再试一次但 5 分钟内不重复续期 |
| `auth.loader(getAuth)` | 返回 `{ baseURL, apiKey, headers, fetch(input, init) }`：**整个聊天请求由插件接管**（构造头、签名、解析流、错误映射） |
| `auth.import` / `importFrom` | 从客户端已有登录导入凭据（文档 §7.2 明确其**接管副作用**） |
| `auth.cli` | 用本机 CLI 的登录态 |
| `config(config)` | 插件自己的设置项与默认值 |
| `provider.id` + `provider.models(provider, {auth})` | **按账号**拉模型目录；失败回落 `provider.models`；支持「free view」二次续期后重读 |
| `checkin(getAuth)` | 可选的每日签到 |
| `usage` | 上报额度/用量读数（窗口、余额、credits） |
| `search` / `tool` / `events` | 搜索、工具、事件钩子（magpie 产品面，我们不做） |
| `magpie.name/summary/maxConcurrency/options` | 展示名、摘要、并发上限、插件选项（`options[]` 可 `confirm`、`filtersModels`） |

### 2.2 宿主替插件做的事

`internal/plugin/` 的职责划分（248 个文件）：

- **分发**：`registry.go`（npm registry 的 7 种来源判定）、`market.go`、`dist.go`/`distcopy.go`、`github.go`/`gitrev.go`、`installcache.go`、`updates.go`、`withdrawn.go`、`leftover.go`。
- **执行**：`bun.go`/`bunready.go`/`bunupdate.go`（内置 Bun 运行时）、`host.js`/`opens.js`/`pi.js`（宿主 JS 桥）。
- **所有权与迁移**：`providers.go`（`Method` 结构、模型 `Cost`、账号/模型归属）、`migrate*.go`（内置订阅 → 插件的 `movers` 映射 + `min` 版本下限）。
- **信任**：`systemca*.go`（系统 CA）、`withdrawn.go`（下架）、`pathstamp.go`。
- **安装体验**：`readme_cache.go`/`readme_lang.go`（插件页展示 README）、`search.go`。

### 2.3 它的扩展点分层（P0–P6）

`docs/subsystems/plugin-runtime.md` 写明：内置功能本身也是插件（`plugins/` 目录，可关），扩展点分 P0 运行时 → P6 行菜单。但这套是 **GUI/功能插件**，和「接入源插件」不是同一条线。本文只取「provider 插件」这一条，避免把两件事混成一个工程。

文档 §8.3 的三种 JS 运行时（进程内 moejs / Bun 宿主 / iframe 页面）也不采用：我们只做 wasm，理由见 D2/D7。

### 2.4 规模（说明不能照抄）

**45 个本地 provider 包**（附录 B.1）、**52 条 registry Provider 条目**、**72 个 provider id**（一个包可服务多个 id，如 qoder/qoder-cn、trae CN/国际、minimax 国内/国际）；全库 128 条 registry（Provider 52 / Middleware 24 / Agent 29 / Tools 8 / Page 15）。magpie 本体 92 个 Agent 适配器、69 个 provider 预设（41 vendor / 22 relay / 5 local / 1 remote）、105 个 internal 包、约 143 万行 Go。**照抄不现实，也没必要**——我们是网关，不是 Agent 控制台。

### 2.5 凭据所有权（文档里最容易被忽略、对我们最要命的一条）

文档 §7.1/§7.2 的口径是**接管**：magpie 读 Agent 自己的凭据、按 Agent 的方式续期，并**把轮换后的 token 写回** Agent 找到它的位置；导入登录后 magpie 成为唯一持有者，源工具会登出（ChatGPT 立即、Claude 在下一次运行轮换后）。`access-only` 是例外，可保留源登录。

我们的产品要求相反：`REQUIREMENTS.md` 明确「不覆盖用户配置」。客户端反代源的凭据本来就属于用户的客户端；我们如果把 refresh token 花掉、或把轮换结果写回客户端配置，就是在替用户做不可逆的决定。

**因此 D9 把默认值反过来**：只读导入、不回写；接管是显式选项，且必须把「源客户端会登出/凭据副本会失效」写在确认框里。详见 §5。

### 2.6 目录与读数的语义

- **目录**：厂商列表是主源；元数据可来自静态声明或目录响应；离线必须能回落（上次缓存 → 内置副本 → 定时重试）；弃用不是立即删除。
- **配额**：读数是「上一次观察」，不是实时真值；路由用它做排序，但**从不等待**；上限是「读到即停」，不是硬保证。缺 `used` 的窗口是 `null` 不是 0；`credits`、钱包余额、cache-unknown 都有各自口径（`provider-plugins.md`）。
- **这一条直接约束我们**：任何目录/用量读取都不能挡住聊天请求；面板只能展示「读数 + 读取时间 + 是否 stale」。

---

## 3. 我们现状实测（带证据）

| 维度 | 现状 | 证据 |
|---|---|---|
| 插件数 | **39** 个 `plugin.toml` | `examples/plugins/*/` |
| 来源数 | **158** 个 `provider.toml` | `examples/providers/*/` |
| 内置适配器 | **21** 个 `impl PlatformAdapter` | `crates/gateway-relay/src/adapters/*.rs` |
| 插件形态 | **纯描述符**（TOML），不加载第三方代码 | `ARCHITECTURE.md:9`：「声明式描述符 + 协议 profile，不含可执行第三方代码」 |
| 适配器执行 | 编译进二进制，`adapter_kind = "builtin"` | `gateway-plugin-api` 的 `AdapterKind` |
| 描述符字段 | `id/version/api_version/name/description/adapter_kind/category/capabilities/auth_schema/source_schema/model_policy/protocol_profile/log_fields` | `crates/gateway-plugin-api/src/lib.rs:848-871` |
| 登录 | `login` **单选**（one_click/qr/device/oauth/manual/password/none）+ `login_params` | `gateway-plugin-registry/src/providers.rs:109` |
| 模型目录 | `models_path` + `models_shape` + `models_tolerant` + `models_identity_host` | 本仓库 2026-11-24 加的 |
| 模型元数据 | **只有名字**（`Vec<String>`），无 context/推理档/模态/kind | `Source.models` |
| `/v1/models` 响应 | 只有 `id`（`model@source`）、`object`、`created`、`owned_by` | `gateway-control/src/sources.rs:769-806` |
| 目录离线/缓存 | **无**；失败即报错，下次手动再试 | `sync_models` |
| 目录刷新节律 | **无**；只在上线/登录/手动时同步 | `sync_models` 调用点 |
| 凭据导入 | **无**；客户端反代源靠手填 Cookie/token 或本机回调 | `CLIENT-RELAY-CREDENTIALS.md` |
| 安装/更新 | **无**，启动时扫描 `--plugin-dir` | `gateway-plugin-registry` 无 install/update |
| 版本约束 | `api_version: u32`（当前 1），只做相等/兼容检查 | `PluginDescriptor::validate` |
| 同 id 冲突 | **无**；绑定是 `source → plugin_id` 唯一 | `gateway-storage` |
| 请求记录 | **一请求一行**，无 attempt | `gateway-domain::RequestRecord` |
| 关机 | `ctrl_c` 优雅退出；**Unix SIGTERM 未处理** | `gatewayd/src/main.rs:207` |
| 压缩/归档依赖 | 只有 `sha2`；无 `tar`/`zip`/`zstd`/`flate2` | 根 `Cargo.toml` |
| 既有闸门 | 453 Rust tests / 233 前端 / 8 套浏览器 | 本会话 `verify` |

### 3.1 与既有架构决策的冲突（必须先裁决）

`ARCHITECTURE.md:95-100` 明确写着：

> - 不做 Sidecar/子进程插件宿主：进程隔离是一种执行方式，不是接入模块化的前提。只有确定需要额外运行时或隔离时，再单独立项。
> - 不把声明式描述符宣传成"可执行第三方插件"。

**结论：不能直接照搬 magpie 的 Bun 运行时。** 那会同时违反「单二进制、无外部运行时」的部署约束和这条架构决策。下面的裁决给出替代路线。

---

## 4. 差距矩阵

| 能力 | magpie | 我们 | 判断 |
|---|---|---|---|
| 一个平台多种登录方式 | `auth.methods[]` 任意组合 | `login` 单选 | **缺**（这是「登录不了」的一类根因） |
| 续期参数 | `refreshLead`、`rotating`、`keepAlive`、多形态过期 | 全局 `PROACTIVE_REFRESH_WINDOW_MS` + 平台白名单 | **部分**：Qoder「refresh 一次性」没表达 |
| 凭据导入 | `auth.import`/`importFrom`/`auth.cli`，默认接管 | 仅手填/本机回调 | **缺**；但我们要的是只读导入（D9） |
| 凭据写回 | 轮换后写回 Agent 配置 | 不写客户端配置 | **我们的默认是对的，必须保持** |
| 模型目录（取数） | 按账号、二次读数、失败回落 | 按来源、失败即报错 | **部分**：账号级隔离与回落缺 |
| 模型目录（韧性） | last-good、内置副本、定时刷新、新增提示、弃用宽限 | 无 | **缺**（D11） |
| 模型元数据 | context/max output/efforts/images/kind/free/service tiers | 只有名字 | **缺**；`/v1/models` 只有 4 字段（D12） |
| 请求构造 | 插件全权 `fetch` | adapter + `request_fields` + `signing` + 固定头 | **部分**：声明式覆盖不了的只能进二进制 |
| 流解析 | 插件全权 | adapter 编译 | **缺扩展性**：新平台=改 Rust+发版 |
| check-in | 6 态 + `until` + 时区日循环 | 无 | **缺**；不是「每日一次 GET」那么简单 |
| usage/quota | 插件上报 + 窗口口径 | 有 `Usage` 字段，无读取钩子 | **部分**；且读取不得阻塞聊天（D10） |
| 失败策略 | fail-open / fail-closed 显式 + 20/30 秒界限 | 冷却 + 降级链（隐式） | **部分** |
| 同 id 冲突/迁移 | `prefer`/`plugin use` + `movers`/`min` | 无 | **缺** |
| 安装/更新/回滚 | 完整（npm/dist/GitHub/本地） | 无 | **缺** |
| 版本与所有权 | `min` + `movers` + 四态迁移 | 无 | **缺** |
| 观测 | request/attempt 双账本 + 上游归属 | 单行 | **缺**（与 memory 里的观测缺口同一条） |
| 密钥能力矩阵 | 模型/账号/MCP 白名单 + 5 窗口限额 | 5 个字段 | **范围外**：我们不做限流配额（产品边界），v1 的判断撤回 |

---

## 5. 裁决（做了什么、不做什么）

| # | 裁决 | 理由 |
|---|---|---|
| **D1** | 只做「接入源插件」主线；**不做** Agent 控制台、92 个 Agent、Agent 配置手术（本轮） | 我们的产品是网关（REQUIREMENTS：聚合订阅源 + API Key + 客户端反代，不做聊天前端/限流配额）。配置手术是另一个产品面，单独立项 |
| **D2** | **不实现子进程 Sidecar**；新增 `adapter_kind = "wasm"`，用已在依赖里的 `wasmi` | 遵守 `ARCHITECTURE.md:95`。仓库已有 wasm 先例：`deepseek_sha3.wasm`（26KB，`deepseek_pow.rs` 用 wasmi 解释）。沙箱执行 ≠ 子进程 |
| **D3** | 三层插件：**声明式（TOML）→ 内置（Rust）→ WASM（长尾）**；新平台优先写 TOML | 158 个源里绝大多数是 HTTP+签名+JSON 形状，声明式能覆盖；只有流/签名/多步协商需要代码 |
| **D4** | 插件 API 版本化 + 能力位；宿主**拒绝**不兼容插件，不回退 | 与现有「绑定不回退」一致（`PLUGIN_NOT_AVAILABLE` 503） |
| **D5** | 分发先做**本地目录 + 离线包（`.tar` + `SHA256SUMS`）**；在线 registry 放 P3 后半、默认关；不引入 npm/Bun | `REQUIREMENTS` 要求可部署到服务器、不依赖开发者机器；当前无归档依赖，先用无压缩 tar（插件是文本 + 小 wasm），需要时再加压缩 |
| **D6** | 失败策略显式声明：凭据 **fail-closed**，增强类（目录/统计/签到）**fail-open**；目录/刷新钩子有硬超时（20s / 30s） | magpie 同款；避免"插件挂了把聊天也带走"或"插件挂了悄悄少一层保护" |
| **D7** | **不复制** magpie 的 Bun、moejs、iframe 页面、GUI 插件页、P0–P6 功能插件体系 | 单二进制约束；页面插件是桌面控制台的需求，我们只需要「插件管理页」 |
| **D8** | 插件可**只声明、不执行**：`wasm` 是可选项，不是迁移门槛 | 现有 39 个描述符插件继续有效 |
| **D9** | **凭据默认只读**：导入只进入 Vault，不回写客户端配置；轮换后的 token 不落回客户端文件；接管（写回/花掉 refresh token）必须逐源显式选择，并在确认框写明「源客户端会登出/副本会失效」；备份/导出默认不含登录，导出活凭据要 0600 + 显式警告 | 文档 §7.2/§15.5 证明了导入的不可逆副作用；`REQUIREMENTS` 要求「不覆盖用户配置」。服务器部署时客户端文件也不在服务器上，只读导入才是可部署的默认 |
| **D10** | **目录/配额读取永不阻塞聊天**：聊天只用缓存读数 + 时间戳；刷新异步；失败标 stale，不重试到超时；额度窗口是「读数」不是硬限额 | 文档 §7.3 的明确口径；也避免一个慢目录端点把整条链路拖死 |
| **D11** | **模型目录是一等能力**：厂商列表为主、last-good 缓存、内置静态表兜底、定时刷新（最短 10 分钟/可关）、新增模型提示、弃用宽限（默认 7 天）；**不引入 models.dev**，元数据只来自 provider.toml 声明 + 目录响应，拿不到就留空 | 用户的原始痛点就是「登录了却没模型」；离线可部署要求不能依赖外部元数据服务；留空好过猜 |
| **D12** | `/v1/models` 与面板共用一份模型元数据契约（`id/display_name/owned_by/reasoning/context_window/max_output_tokens/modalities/kind` + `?kind=`/`?format=text`）；旧客户端忽略未知字段 | 文档 §5.2；客户端发现模型时就能拿到能力信息，减少一次试探 |

### 5.1 明确范围外（v2 撤回或确认不做）

| 功能 | 处理 |
|---|---|
| 网关密钥能力矩阵（模型/账号/MCP 白名单、5 窗口限额、并发上限、`/me`） | **撤回** v1 的 P5 第 3 项。产品边界是不做限流配额 |
| Sessions / Library / MCP 路由器 / Artifacts / Browser / Fast tools | 不做；与接入源无关 |
| 隐私脱敏整套子系统 | 不立项；只把「稳定占位符 + 开启即 fail-closed」作为将来日志脱敏的原则 |
| 遥测（PostHog/install-id） | 不做 |
| Remote magpie、局域网共享、加入页 | 不做 |
| Bun / moejs / iframe 页面插件 | 不做（D7） |
| Agent 配置手术、`stash/applied` 所有权 | 本轮不做（D1） |

---

## 6. 分阶段整改计划

> 每个阶段独立可交付、可回滚；后一阶段依赖前一阶段的契约。验收一律要求**真实调用**，不接受"单测通过"代替。

### P0 · 契约补全（不改执行模型）

**目标**：让「一个新平台」在**不写 Rust** 的前提下能表达完整接入，先把描述符扩到 magpie provider 插件的信息量。

**交付物**

1. `PluginDescriptor` v2（保持 `api_version = 1` 向后兼容，新字段全部可选）：
   - `auth.methods[]`：`type`（`oauth|device|qr|api_key|password|import_file`）、`label`/`labels`、`placeholder`、`keyless`、`key_asked`、`prompts[]`（text/password/select）。
   - `token`：`refresh_lead_ms`、`rotating`、`keep_alive`、`expires_paths[]`（如 `expire_time`/`expires_at`/`expires_in`，含单位）、`refresh_field_map`、`backoff`（1 分钟 → 30 分钟）。
   - `credentials.import`：`mode = read_only|takeover`（默认 `read_only`）、`sources[]`（粘贴/上传/本机路径，服务器部署时只保留前两种）、`takeover_effects[]`（写给人看的后果，如「ChatGPT 会登出」）。
   - `models`：`accounts_scoped`、`fallback`（目录失败回落的静态表）、`last_good`（缓存策略）、`refresh`（`min_interval_ms`，最短 10 分钟；`off`）、`include[]`/`exclude[]`（通配）、`deprecation_grace_days`（默认 7）。
   - `model_meta`：`context_window`、`max_output`、`efforts[]`、`images`、`kind`（chat/image/video/embedding/rerank）、`free`、`service_tiers[]`、`temperature`。
   - `failure_policy`：`{catalog, usage, checkin} = open|closed` + `catalog_timeout_ms`（默认 20000）、`refresh_deadline_ms`（默认 30000）。
   - `options[]`：`key/label/labels/default/confirm/filters_models/placement`（插件选项，设置按 provider + 账号存）。
   - `capabilities` 追加：`checkin`、`usage_read`、`account_scoped_models`、`credential_import`。
   - `min_host_api`（插件要求的最低宿主版本）。
2. `Provider` 对应扩展：`auth_method` 选择、`token_policy` 覆盖、`catalogue` 覆盖（path/shape/identity host/tolerant 已有，补 refresh/deprecation）、`listed`（是否在目录展示）。
3. 存储：新增 `source_models` 表（`source_id/model_id/display_name/context_window/max_output/efforts/kind/free/fetched_at/status/missing_since`），**只加表不改旧迁移**；旧路径继续按 `Source.models` 工作。
4. 迁移：158 个 provider 全部可加载；旧字段行为不变。
5. 契约测试：JSON Schema 形状断言 + 每个新字段的"非法值被拒"。

**验收断言**

- `verify` 全绿，且**新增**至少 10 条结构测试（每个新段一条）。
- `GET /api/v1/plugins` 返回新字段；旧客户端忽略未知字段不崩（前端类型加可选）。
- 现有 39 个插件、158 个源加载零 skip（`the_shipped_catalogue_loads_without_skips` 扩展）。
- 用 1 个真实平台（建议 WorkBuddy：静态目录 + 设备登录）证明新字段不改变现有行为。
- **目录韧性**：把某源目录端点改成 500，聊天仍可用；面板显示「last-good + 读取时间 + 原因」，不是空白也不是假装成功。
- **只读导入**：导入一个客户端凭据后，源客户端仍保持登录（至少在一个平台人工确认）；`mode = takeover` 未选择时，网关代码路径里不存在写客户端文件的调用。

**风险**：字段爆炸。控制手段：每段只在**有真实平台需要**时加入，不做"以后可能有用"的字段。

---

### P1 · 声明式能力落地（让 TOML 覆盖更多平台）

**目标**：把 P0 的字段真正用起来，减少"必须写 adapter"的平台数量，并把「登录后有模型」做成默认结果。

**交付物**

1. **多登录方式**：一个 provider 可声明 `methods[]`，控制台按方法渲染（不再按 `login` 单选猜）；每种方法的启动/轮询/粘贴复用现有 `login.rs` 机制。
2. **令牌策略参数化**：`rotating`（一次性 refresh）、`refresh_lead_ms`、`keep_alive`、`expires_paths`、`backoff` 生效；Qoder 的"refresh 只花一次"由声明驱动，不再写死。
3. **目录韧性**：`accounts_scoped = true` 时目录按账号缓存/失效；`last_good` 持久化；目录失败回落静态表并**记录原因**；定时刷新按 `min_interval_ms` 跑，新增模型产生可展示的 diff；连续缺失超过宽限期才从 `/v1/models` 隐藏，重新出现立即恢复。
4. **模型元数据**：`source_models` 落库；`/v1/models` 输出 `display_name/owned_by/reasoning/context_window/max_output_tokens/modalities/kind`，支持 `?kind=` 与 `?format=text`；面板展示同一份数据。
5. **失败策略**：目录/用量/签到的 fail-open 与凭据 fail-closed 落地；两类 401 分开处理——「模型不在服务里」不登出账号，「access 过期」先续期再重试；目录钩子 20 秒、刷新总预算 30 秒。

**验收断言**

- 3 个真实平台端到端：WorkBuddy（设备登录 + `/v3/config`）、Qoder 国际版（签名 + 账号级目录）、web-glm（真实对话基线）；Raccoon 若拿到凭据再加。
- 每个平台：登录 → 目录 → 一次真实对话 → 面板显示 `model_sync` 三态。
- 失败注入：目录端点 500/超时，聊天仍可用且面板显示"目录回落静态表（原因 X）"；连续两次失败不产生重复告警。
- 断网冷启动：有 last-good 的源仍能列出模型并标 stale；没有缓存的源显示"待首次同步"，不是空列表。
- 弃用：从目录移除一个模型，宽限期内仍可列出但标 deprecated；重新出现后恢复，不误删绑定。
- 只读导入：源客户端保持登录；没有任何写回客户端配置的代码路径（测试断言文件写入白名单）。

**风险**：真实账号不足。缓解：Qoder 国际版、WorkBuddy、web-glm 已有真实链路；其余标"未完成真实验收"。

---

### P2 · WASM 插件宿主（长尾平台）

**目标**：给「声明式表达不了」的平台一条**不进二进制**的路，同时不破坏单二进制部署。

**交付物**

1. 新 `adapter_kind = "wasm"` + `[wasm]` 段：`module`（相对路径/包内）、`sha256`、`permissions`、`memory_limit_mb`、`instruction_budget`、`timeout_ms`。
2. 宿主 ABI（自定义，非 WASI 网络）：
   - `http.request(method, url, headers, body, timeout) -> {status, headers, body}`：**必须**经现有 SSRF 守卫；目标主机由 `source.base_url` + 插件声明的固定主机白名单决定，插件不能自选任意主机；跨主机重定向丢 `Authorization`。
   - `kv.get/set/delete`：按 `(plugin_id, account_id)` 隔离。
   - `crypto`：`md5/sha1/sha256/hmac_sha256/rsa_pkcs1v15/aes_cbc/aes_gcm`（Qoder/豆包需要的原语）。
   - `log`（脱敏）、`clock`。
   - **凭据不直接暴露**：插件拿到的是 `credential` 句柄，只能传给 `http.request` 的认证槽，不能读明文；**不能写回客户端配置**（写回只存在于宿主，且只在 D9 的 takeover 模式下）。
3. 契约（Rust 侧 trait 与导出一一对应）：`init`、`auth_start`、`auth_poll`、`refresh`、`models`、`chat`（流式回调）、`usage`（只返回读数，不做限额）、`checkin`。`search/tool/events` 不做。
4. 资源与隔离：内存上限、指令预算、超时（目录 20s、刷新 30s）、无文件系统、无原始 socket、无 timer；失败只影响该插件。
5. 迁移示范：把**一个**现有内置 adapter（建议 `doubao` 或 `qoder`）做成 wasm，A/B 对拍同一真实请求的请求头/体/流输出。

**验收断言**

- wasm 插件与内置 adapter 对同一请求产生**逐字节等价**的上游请求（除随机 id/时间戳），流输出等价。
- 越权测试：插件尝试请求未声明主机 → 被拒且记录；尝试读明文凭据 → 编译期/运行期都拿不到；尝试写客户端文件 → 无此导入。
- 资源测试：死循环插件被指令预算终止，其它插件与聊天不受影响。
- 部署测试：单个 `gatewayd.exe` + 插件目录，无 Node/Bun/浏览器。

**风险**：wasmi 的 HTTP/加密 ABI 设计是最重的一块。缓解：先只做"HTTP + crypto + kv"，流式用宿主回调，不做通用 socket。

---

### P3 · 分发与生命周期

**目标**：插件能装、能更新、能回滚、能禁用，且服务器可离线部署。

**交付物**

1. 包格式：`<id>-<version>.tar`（先不压缩），内含 `plugin.toml`（+ 可选 `module.wasm`）、`README.md`、`LICENSE`、`SHA256SUMS`。
2. 安装/卸载/启用/禁用/更新/回滚（保留上一版目录）；安装走「临时目录 → 校验 → 原子 rename」，带 `.lock` 与 `.bak`，中断不留下半个插件。
3. 完整性：sha256 必校验；可选 ed25519 签名（公钥内置，支持多把）；**校验和不能来自与包相同的镜像**；下载带凭据的包时不走镜像。
4. `registry.json`（离线索引）：`id/version/provider_ids/min_host_api/sha256/download`。
5. 版本约束：`min_host_api`、`api_version` 不匹配 → 拒绝并说明；更新失败自动回滚。
6. 所有权与冲突：
   - `provider_id → plugin_id` 显式映射（magpie `movers` 的等价物）+ `min` 版本下限；
   - 同一 provider id 被两个插件服务时，必须选一个「谁在服务」（`prefer` 等价物），面板可切换并显示原因；
   - 迁移状态机：`moving → plugin / back / failed / removed`，失败回到内置而不是留下半绑定；
   - 下架（withdrawn）插件：拒绝新装，已装的可继续用但明确提示，不静默删除。

**验收断言**

- 断网安装本地包成功；包被篡改 → 拒绝且不落盘。
- 更新到不兼容 `min_host_api` → 拒绝并保留旧版。
- 删除插件后，绑定它的来源报 `PLUGIN_NOT_AVAILABLE`（503），**不回退**到 `openai-compatible`。
- 回滚后指纹/配置不变。
- 两个插件声明同一 provider id：面板要求选一个；切换后新请求走新插件，旧插件不再被调用；选择可持久化。
- 迁移失败：状态为 `failed`/`back`，来源仍可用（走内置），错误可见。

**风险**：信任模型。先只支持本地包 + 显式用户操作，不自动更新。

---

### P4 · 面板（插件可见、可管）

**目标**：插件不再是"目录里的文件"，而是面板上一等公民。

**交付物**

1. 插件页：已安装 / 可用 / 禁用 / 更新 / 详情（版本、API 版本、provider id、权限、README）。
2. 权限展示：wasm 插件的网络主机、kv、crypto、日志；"它能读到什么"必须写在界面上。
3. 来源表单由 `auth.methods[]` 驱动：多方法切换、prompts、keyless；`options[]` 按 provider + 账号保存。
4. **凭据导入界面**：默认「只读导入」；切到「接管」时必须显示 `takeover_effects[]`（例如「会让 ChatGPT 客户端登出」）并要求二次确认；导入后显示「源客户端是否仍登录」的说明。
5. 目录状态：最后同步时间、来源（厂商/last-good/静态表）、stale 标记、弃用模型、新增模型提示；冲突插件显示「谁在服务」。
6. 插件不可用时的来源卡片提示（已有 `pluginUnavailableSource`，扩展到版本不兼容与冲突）。

**验收断言**

- 浏览器套件新增 1 套 `plugin-admin-e2e.mjs`：安装本地包 → 启用 → 添加来源 → 登录 → 目录 → 禁用 → 来源报 503 → 回滚。
- 导入流程两条路径都测：只读导入（源客户端仍登录）与接管（确认框出现、取消后不写任何东西）。
- 三视口无溢出/无覆盖（沿用 `ui-audit` 的四条法则）。
- 页面无 console.error / 未捕获异常 / 5xx。

---

### P5 · 观测与治理（与插件配套，不是附属）

**目标**：插件/多账号/降级链让"一次请求试了几个账号"成为必须可见的事实；并把运维边界补齐。

**交付物**

1. `RequestRecord` 拆 **request** 与 **attempt**：attempt 记录 `source_id/account_id/route/status/status_code/error_code/ttfb_ms/duration_ms/cooldown_until`，并补文档口径的 `handed_on`、`tier_asked/sent/served`、`upstream_stop`、`sent_model`、`provider_key_id/name`、`provider_account`（邮箱/登录名，不含 token）。
2. 计数语义：request 按最终结果计数；被后续重试回答的算 `retried`，不算失败。
3. 面板请求详情：一次请求的多条 attempt（谁失败、为什么、冷却多久、最后谁成功）；旧记录缺字段显示「未记录」，**绝不从当前配置推断**。
4. 用量窗口（只读展示）：账号级 5h/7d/月度读数 + 读取时间；缺 `used` 显示 `—` 而不是 0；`credits`/钱包余额只在同 provider + 同单位内比较；cache-unknown 不计入命中率分母；**任何读数都不阻塞聊天**（D10），也不做限额执行。
5. 运维：Unix SIGTERM 优雅退出（先 503 → 停止接收 → 等在飞，默认 7 秒、可配），健康检查与在飞/峰值已有则复用；补齐容器部署所需的 `/healthz` 语义。
6. **明确撤回** v1 的「网关密钥能力矩阵」——见 §5.1。

**验收断言**

- 真实制造 429 → 换号成功：详情里两条 attempt，第一条 429 + 冷却，第二条 200；request 计 1 次成功 + `retried = true`，不算失败。
- 上游归属：一条真实请求能对上具体账号与 key 指纹/名称；旧记录显示「未记录」。
- SIGTERM 测试：流式请求进行中发 SIGTERM，新请求收 503，在飞请求完成或到 drain 上限；进程退出码 0。
- 目录/配额端点慢 5 秒时，聊天首字节时间无显著回归（D10 的证据）。
- 窗口展示：至少 Qoder 一个账号的真实读数（若账号支持）；不支持的显示「该来源不上报」，不编造。

**风险**：表结构迁移。必须新增表/列，不改已有迁移（`REQUIREMENTS`）。

---

## 7. 迁移与共存

| 现有资产 | 处理 |
|---|---|
| 158 个 `provider.toml` | **不动**；P0 新字段全部可选 |
| 39 个 `plugin.toml` | **不动**；`adapter_kind = "openai_compatible" / "builtin"` 继续有效 |
| 21 个内置 adapter | 保留；`builtin` 是"核心协议"的默认位置 |
| `Source.models` | 保留为兼容视图；P1 起 `source_models` 为准，读不到元数据时回落到名字 |
| 新平台 | 优先 TOML（P1）；表达不了 → WASM（P2）；只有核心协议才进二进制 |
| 绑定关系 | `plugin_id` 不变；新增 `provider_id → plugin_id` 映射与冲突裁决用于所有权转移 |
| 客户端凭据 | 默认只读导入，不写回；接管是逐源显式选项（D9） |
| 前端插件页 | 现有只读列表扩展，不重写 |

**判定规则（写进文档，避免以后又"前缀猜分类"）**：一个平台进 TOML 还是 WASM，只看**它的协议能否用「声明式字段 + 现有解析器」完整表达**；不能因为"写 Rust 更快"就默认进二进制。

---

## 8. 不能破坏的既有断言

1. `REQUIREMENTS.md` 六条硬约束：不改写迁移/不删库/不覆盖用户配置/不自动访问真实上游；凭据只经授权渠道进 Vault；源码/样例/测试/截图无可用凭据；接入源可部署到服务器（禁写死 `127.0.0.1`）；未真实验收必须标注。
2. **不写客户端配置**：网关任何代码路径都不得改写用户客户端（Claude/Codex/ChatGPT/WorkBuddy 等）的凭据或配置文件。这是 D9 的硬边界，测试用文件写入白名单守住。
3. `ARCHITECTURE.md`：不做子进程 Sidecar；不把描述符宣传成可执行插件。**这两句已于 2026-11-25 更新**：明确「沙箱内 wasm（`wasmi`、无文件系统/无原始 socket）不属于子进程」，可执行插件必须显式标 `adapter_kind = "wasm"`。
4. 插件绑定不回退：`PLUGIN_NOT_AVAILABLE` 503。
5. 目录/配额读取不得阻塞聊天（D10）；额度读数不是限额执行（产品边界）。
6. `/v1/models` 向后兼容：旧字段 `id/object/created/owned_by` 不变，新字段只增不改。
7. 453 Rust tests / 233 前端 tests / 8 套浏览器套件全绿。
8. `UI-VERIFY.md` 四条法则（present ≠ visible；no overlap reported ≠ no overlap；测量窗口；各自合法 ≠ 整体自洽）。

---

## 9. 待裁决 / 待资料确认

| # | 问题 | 影响 | 我的建议 |
|---|---|---|---|
| Q1 | 是否要兼容 **OpenCode 插件格式**（写一次，两处用） | 决定 P2 的 ABI 是"自定义"还是"OpenCode 兼容层" | **不兼容**。我们是 Rust 单二进制，模拟 OpenCode 的 JS 契约会引入 Node 语义；先把自定义 wasm 契约做对 |
| Q2 | registry 是否要**在线**（自动发现/更新） | 决定 P3 范围与出网信任 | **先离线**。服务器部署场景优先，在线放 P3 后半并默认关闭 |
| Q3 | 包签名算法 | 决定 P3 实现 | **ed25519 + 内置公钥**；sha256 必做，签名可选 |
| Q4 | `checkin`（签到）是否属于"接入源" | 决定 P1/P2 是否含它 | **可选能力**：声明式只支持"单次 GET/POST + 成功判定"；6 态状态机、`until`、时区日循环放 wasm；签到失败不影响对话 |
| Q5 | Agent 配置手术（magpie 的 stash/applied 所有权）是否要做 | 独立产品面 | **本轮不做**；如果要做，单独立项，不要塞进插件整改 |
| Q6 | 是否从客户端本机文件**导入**凭据 | 决定 P0/P1 的 `credentials.import` 范围 | **做，但默认只读**；服务器部署时只保留「粘贴/上传」，本机路径仅在桌面模式可用；永不写回（D9） |
| Q7 | 是否引入 **models.dev** 补模型元数据 | 决定目录实现与离线能力 | **不引入**。元数据来自 provider.toml + 目录响应；拿不到留空，不猜（D11） |
| Q8 | 是否做 `/v1/models` 富字段 | 决定 P1 范围与存储 | **做**。这是客户端发现能力的最便宜方式，且向后兼容（D12） |

---

## 10. 工作量（粗估，按 1 人）

| 阶段 | 估时 | 可并行 |
|---|---|---|
| P0 契约补全（含 `source_models`） | 3–4 天 | — |
| P1 声明式落地（含目录韧性/元数据/`/v1/models`） | 6–8 天 | 与 P2 的 ABI 设计并行 |
| P2 WASM 宿主 | 10–15 天 | 依赖 P0 契约 |
| P3 分发与迁移 | 6–8 天 | 依赖 P2（无 wasm 时可先只发 TOML 包） |
| P4 面板 | 4–5 天 | 依赖 P3 |
| P5 观测/治理/运维 | 5–7 天 | 可与 P2/P3 并行 |
| **合计** | **约 7–9 周** | 不含真实账号验收的等待时间 |

---

## 11. 建议的第一批动作

1. **把文档到位与 v1 的检索错误记账**（本文件 §0、`REQUIREMENTS-LEDGER.md` R18/R22、`CHANGELOG.md`）——已完成。
2. **改 ARCHITECTURE.md 的两句话**：把「不做 Sidecar」限定为「不做子进程」，并说明 wasm 沙箱属于允许范围（否则 P2 一动就违约）。——已完成（2026-11-25）。
3. **P0 契约的失败测试先写**：为 `auth.methods[]`、`token.rotating`、`credentials.import(read_only)`、`models.refresh/deprecation`、`model_meta`、`failure_policy` 各写一条"非法/缺失"断言，再实现。
4. **选一个真实平台做 P1 的样板**：Qoder 国际版（已有可用账号、有签名、有账号级目录）——它同时能验证 `token.rotating` 和 `accounts_scoped`。
5. **WASM ABI 只设计不实现**：先出一页 `WASM-PLUGIN-ABI.md`，把 `http.request`/`crypto`/`kv`/`credentials` 四个能力与限额写死，再写代码。
6. **P5 的 attempt 表先设计**：它是插件、多账号、降级链共同的观测底座，越晚做越贵。
7. **`source_models` 表结构先定**：它同时服务 `/v1/models`、面板、目录韧性与弃用宽限，P0 就要定稿。

---

## 附录 A · magpie 事实的复核位置

| 主题 | 文档 | 源码/副本 |
|---|---|---|
| 模型目录双源/离线/刷新/弃用 | §4.3（244–256） | `provider-plugins.md` |
| 自定义 provider 字段 | §4.4（257–270） | `provider-plugins.md` |
| `/v1/models` 字段 | §5.2（364） | — |
| 路由与账号选择 | §6.1–§6.6 | — |
| request/attempt 字段 | §6.7（522–529）、§11.2（911–922） | — |
| 凭据导入副作用 | §7.2（539–560）、§15.5（1150） | `provider-plugins.md` |
| 额度读取节律 | §7.3（561–574） | `provider-plugins.md` |
| 扩展点与失败策略 | §8.2（596–614） | `plugin-runtime.md` |
| Provider 插件契约 | §8.6（646–662） | `qoder_index.mjs:3999-4175`、`magpie_providers.go` |
| 安装来源与 API 版本 | §8.8（673–683） | `provider-plugins.md` |
| 发布与校验 | §9.5（833–845） | `magpie_registry.go` |
| 仓库规模 | §9.2（695–708）、附录 B | — |
| 供应链安全 | §15.4（1131–1139） | `magpie_registry.go:329-337` |
| Docker/优雅退出 | §16.2（1168–1179） | — |
| 设计模式 | §20（1334–1345） | — |

## 附录 B · 本文引用的本项目位置

- 描述符：`crates/gateway-plugin-api/src/lib.rs:848-871`
- 适配器 trait：`crates/gateway-relay/src/adapters/mod.rs`（`PlatformAdapter`，21 个实现）
- 目录声明：`crates/gateway-plugin-registry/src/providers.rs`（`models_path/models_shape/models_tolerant/models_identity_host`）
- `/v1/models`：`crates/gateway-control/src/sources.rs:769-806`
- 关机：`crates/gatewayd/src/main.rs:207`（仅 `ctrl_c`）
- 架构约束：`ARCHITECTURE.md:9,95-100`
- 需求台账：`REQUIREMENTS-LEDGER.md`（R18/R22 已更新）

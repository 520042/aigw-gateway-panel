# G0 · 退役清单与版本基线

> 2026-11-30 · 对应 [PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md) §5 G0。
> 本文件只做盘点与冻结，不改运行路径、不搬数据、不调用真实上游。数据取自本机预览库副本
> `%TEMP%/gw-preview/data/gateway.sqlite` 与当前源码，不含任何凭据。

## 1. 版本与快照冻结

| 对象 | 冻结值 | 来源 |
|---|---|---|
| Magpie 参考实现 | `yetone/magpie@5a62ff9` | 计划 §2 基线 |
| 社区插件仓 | `magpie-community/plugins@bbd3a2e` | 计划 §2 基线 |
| 社区目录快照 | 128 条，抓取于 2026-11-30 10:12（本机静态镜像） | 预览库 `plugin_market_cache` / 本机 registry |
| 已安装原包 | `opencode-qoder-auth 0.2.84`、`opencode-zcode-auth 0.1.76` | 预览库 `installed_packages` |
| A 型候选 | `@magpie-community/opencode-river-auth 0.1.1` | 计划 §3.4 |
| B 型审计样本 | `@magpie-community/opencode-qoder-auth 0.2.84` | 计划 §4；不属于首个承诺通过项 |
| Middleware 候选 | `middleware-param-override 0.1.0`、`middleware-think-tags 0.1.2` | 社区 dist 索引，2026-11-30 |
| 路由策略候选 | `middleware-reserve 0.1.0` | 同上 |
| Hooks 候选 | `hooks-mail-watch 0.1.0` | 同上；正文/会话依赖未核，先按“不可用”处理 |
| Page 候选 | `page-usage 0.1.2`、`page-amp-usage 0.1.2` | 同上；只读用量类优先 |
| Agent 候选 | 不启用执行；只给连接说明 | 计划 §4 |

> 版本按 2026-11-30 的 dist 索引记录。进入 G1/G3 前必须再用发布物内容摘要核对；包版本会更新，冻结值不是“最新版永远可用”。

## 2. 旧实现盘点

| 对象 | 位置 | 现行为 | 结论 |
|---|---|---|---|
| 旧「上游源」页 | `web-src/src/pages/Sources.tsx`（308 行） | 158 个平台、11 条来源、账号池/验证/市场都塞在一页 | **替换**，不作为新 Providers 页骨架 |
| 添加来源抽屉 / 平台分类向导 | `web-src/src/pages/sources/AddSourceDrawer.tsx`（200 行）、`CustomEndpointDrawer.tsx`（259 行） | 先选分类再选平台，落成旧 `Source` | **替换**；新入口只选第一方实现或已批准原包 |
| 来源卡 / 编辑表单 | `SourceCard.tsx`（391 行）、`SourceForm.tsx`（401 行） | 旧来源的启停、同步、验证、账号绑定 | **替换**；能力由新连接对象承载 |
| 登录抽屉 / 授权面板 | `LoginDrawer.tsx`（582 行）、`GrantPanel.tsx`（149 行） | 7 个平台的登录/设备码/粘贴回调 | **归档**；按新 Provider 实现逐个重登记，不批量搬 |
| 账号池抽屉 | `AccountPoolDrawer.tsx`（105 行） | 绑定旧 `source_id` 的账号顺序/冷却 | **替换归属**；池/冷却语义复用，挂到新连接 |
| 旧平台静态目录 | `crates/gateway-plugin-registry/src/providers.rs`（13 处 ProviderGroup/Row 结构） | 158 个平台预设 | **归档**；不再作为默认或回退目录 |
| 旧适配器注册表 | `crates/gateway-relay/src/adapters/`（28 个文件，19,748 行合计含同目录其他源码） | qoder/workbuddy/glm/doubao/yuanbao… | **归档**；只有经新契约重新验收的实现可登记为第一方 |
| 旧来源后端 | `crates/gateway-control/src/sources.rs` | 建/改/删、同步目录、验证、账号视图 | **替换**；新连接 API 另立 |
| 订阅/登录/续期后端 | `subscriptions.rs`、`login.rs`、`oauth.rs` | 旧账号、设备码、PKCE、续期 | **能力复用、对象替换**；Vault 保留 |
| 模型验证 | `verification.rs` | 旧 `source_id + model` 验证与批次 | **替换归属**；队列/预算/过期语义复用 |
| 共用出站执行 | `execution.rs`、`chat.rs`、`anthropic.rs` | 选旧来源、内置适配器、重试/降级 | **核心复用**；G2 改为只认新连接 |
| 市场与包管理 | `market.rs`、`packages.rs`、`provider_host.rs`、`gateway-provider-host` | 发现/安装/校验/启停/回滚、describe/models | **复用**；G1 扩契约，G3 接执行 |
| 访问密钥 / 请求记录 / 概览 | `keys.rs`、`requests` 路由、`Metrics` | 客户端鉴权、历史、指标 | **复用**，不改归属 |
| 旧库数据 | `sources`、`source_models`、`source_account`、`source_account_models`、`route_group_members` | 预览库 11 源 / 669 条模型 / 13 条绑定 / 20 个账号 | **只读保留**；不自动导入新目录 |

## 3. 预览库影响面（只读统计）

| 项 | 数量 | 说明 |
|---|---:|---|
| 旧来源 | 11（启用 10） | 含 1 个已停用演示源；不是新版 Provider 连接 |
| 旧来源模型行 | 669 | 其中 Kilo 475、Our Free Model 108、WorkBuddy 45 |
| 来源-账号绑定 | 13 | 20 个订阅账号中只有部分绑定到来源 |
| 账号级目录行 | 464 | 仅 Kilo 有账号级并集 |
| `free` 分组成员 | 573 | 来自 3 个旧来源（Kilo 464 / OpenCode 108 / WorkBuddy 1） |
| `auto` 分组 | 0 成员 | 空组 |
| 模型别名 | 3 | `我的主力模型`、`main-model` 指向已删除来源 `src_dc2385…`；`free-llama` 指向已删除来源 `src_f120…` |
| 请求历史 | 115 | 请求记录保留；`request_attempts` 当前 0 行（旧记录未写尝试） |
| 客户端密钥 | 2 | 与来源无关，复用 |
| 已安装原包 | 2 | Qoder 0.2.84、ZCode 0.1.76，均 Node 依赖 |
| 字段级改写规则 | 0 | 无存量 |

**结论：** 切换后 11 条旧来源、669 条旧模型、573 条 free 成员和 3 个别名都不能直接进入新版生效目录。它们只作为只读退役摘要；需要沿用的模型必须在新 Provider 连接下重建并显式批准。

## 4. 旧对象消费者清单

| 消费者 | 位置 | 退役影响 |
|---|---|---|
| 面板导航「上游源」 | `web-src/src/components/Shell.tsx`、`Sources.tsx` | 换为「Providers」+「插件」两个一级工作区 |
| 市场抽屉挂在来源页 | `Sources.tsx` → `MarketDrawer.tsx` | 市场移到独立「插件」工作区，不再藏在旧页 |
| 模型与分组页 | `web-src/src/pages/models/ModelsAndGroups.tsx`、`useSources()` | 改为读新连接目录；旧目录不发布 |
| `/v1/models` | `crates/gateway-control/src/lib.rs`、`sources::models` | 只发布新版连接目录 |
| 两种入站协议 | `chat.rs`、`anthropic.rs`、`execution.rs` | 共用新分派；旧 `source_id` 不回退 |
| 授权回调 | `login.rs`、`oauth.rs` 回调路由 | 只服务新 Provider 连接或旧账号治理只读 |
| 目录同步 / 验证 | `sources::sync_models`、`verification.rs` | 只写新连接目录；旧接口不得绕过新契约 |
| 管理写入口 | `/api/v1/sources*`、`/api/v1/subscriptions*` | G2 起拒绝新建/启用旧源；旧数据只读 |
| 备份/恢复 | `scripts/backup.ps1`、schema 版本 | 继续保留旧表；新增迁移只增量 |

## 5. 风险与必须先定的决策

1. **free 组重建**：573 个成员全部来自旧目录；G2 后 `free` 只能由新连接目录归集。切换预演要给出“旧 free 573 → 新 free N”的差异，不用旧目录兜底。
2. **失效别名**：3 个别名指向已删除来源，切换时应报“目标已退役”，不得静默回退到同名模型。
3. **账号与 Vault**：20 个账号/13 条绑定保留密文与历史，但不自动恢复为可路由账号；重绑定必须显式批准。
4. **Qoder/ZCode 类包**：Node 依赖 + 账号登录型，不是 API Key；G0 只登记为审计样本，G3 不得用内置适配器或 Key 表单冒充。
5. **实现冲突**：同一 Provider 由原包和第一方同时实现时，必须显式选择，不做“最后安装的赢”。
6. **状态分层**：已安装、能力已批准、连接已可路由、真实上游已验收必须分别记录；`enabled`/`runnable` 不能混用。
7. **旧管理 API**：G2 后不得再创建可路由旧源；需要保留的读接口要标只读和弃用条件。

## 6. G0 退出条件

- [x] 旧 UI、后端、适配器、平台目录、数据消费者逐项列出处置。
- [x] 预览库影响面统计完成（来源/模型/绑定/分组/别名/历史/包）。
- [x] 候选包与参考快照冻结到精确版本/提交。
- [x] 风险与切换前必须决策项列明。
- [ ] G1 待执行：Provider 连接契约、连接 ID、实现身份（包名+版本+摘要+执行指纹）、能力权限、注册接口。
  - **2026-11-30 首片已落地**：`024_provider_connections.sql`、`ProviderConnection`、存储 CRUD、`/api/v1/provider-connections` 注册/列表/读取/PATCH 授权/删除、包身份与摘要校验、实现冲突 409、能力白名单与不透明凭据引用；4 项控制面测试通过、契约 58/71。仍缺第一方实现注册表和非 Provider 格式注册。

## 7. G1 建议的最小落地顺序

1. 迁移 `024_provider_connections.sql`：稳定 `connection_id`、`provider_id`、实现种类（first_party/package）、包身份（name/version/sha256/execution_fingerprint）、站点、enabled、状态、last_error、created/updated；凭据只存 Vault 引用。
2. 领域类型与存储层 CRUD；禁止旧 `sources` 写入新表，禁止同名 Provider 自动串绑。
3. 控制面 `GET/POST/PATCH/DELETE /api/v1/provider-connections`；能力批准单独字段，不与 enabled 合并。
4. 契约/OpenAPI/中英文案同步；负例：同 Provider 双实现冲突、未批准能力执行、离线目录、重启一致性。
5. G2 才接目录与两条入站分派；G1 不改变现有请求路径。
## 8. G6 执行结果（2026-12-02）

- 旧 `sources*` 管理路由与 `/market/packages/:id/source` 全部 410 `LEGACY_SOURCES_RETIRED`；旧表无 HTTP 写入口。
- 只读 `GET /api/v1/retirement/preview`：仅计数/引用数，不含凭据、密文或账号 ID；Providers 页折叠展示。
- 选路：删除 `RouteTarget::Source`；显式 `@src_`、旧别名、含旧成员的分组 410；裸模型名只匹配 Provider 连接；`/v1/models` 不再发布旧目录。
- 主动任务：legacy verification worker 不再启动；keepalive 只续期连接账号；启动时 `free` 只保留连接成员；demo 改为 `pc_demo_local` 连接。
- 前端：旧 Sources/Subscriptions/号池/验证/市场抽屉与相关 API/类型删除；旧 `#sources` 落 Providers。
- 预演（`.local/backups/refactor-20261130-214108/original-gateway.sqlite` 副本）：sources=11、source_models=661、source_accounts=13、aliases=3/alias_legacy_targets=3；切换与重启后计数不变；`POST /sources` 410；`gpt-4o@src_old` 410；`/v1/models` 为空（0 连接）；backup→verify→restore 后旧行仍在。
- 未做：旧号池/legacy verification/`adjust`/`pool` 代码物理删除（无入口、无 worker，42 条警告）；旧脚本 `/sources` 适配；真实连接上游验收。

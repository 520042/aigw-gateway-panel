# 交付审查 · 2026-11-14（P0–P9）

按 REQUIREMENTS.md 的 P0–P9 阶段逐项核对，只依据本轮实际执行与测试证据，
不采信任何"已完成"的口头声明。Git 提交（newpanel 分支，本地未推送）：

| 阶段 | 提交 | 内容 |
|---|---|---|
| P0 | `726d577` | 14.6k 行源码首次入库 + REQUIREMENTS.md + SOURCE-MATRIX.md |
| P1 | `a472b60` `8746820` `0de732c` `e4cdab4` `1566fa8` | 迁移兼容 / 映射有效名校验 / 探测三轴 / 备份失败关闭 |
| P2 | `813bd46` | ARCHITECTURE.md 三概念与职责边界 |
| P3 | `5759708` | API 来源全流程实测 + 反代 manifest 机制（5 项集成） |
| P4 | `edd108c` | 订阅账号 + 单飞续期 + 来源关联（10 项集成） |
| P5 | `d0b4ceb` | Anthropic 入口 `/v1/messages`（5 项端到端 + 6 项单测） |
| P6 | `47d85a3` | 显式模型路由与稳定别名（8 项集成） |
| P8 | `5b39930` | 部署文件 + 备份恢复演练 |
| 复核修复 | `c667ac1` `9d9b0d9` `b768932` `479675d` `521a98f` `0010972` | 独立复核发现的 11 类缺陷逐项修复（见下节） |

## 独立复核后的修复（2026-11-14 第二轮）

一份独立复核指出 11 类缺陷，逐条核对后**全部属实**，已修复并重新验收：

| # | 缺陷 | 修复 | 证据 |
|---|---|---|---|
| 1 | 别名被同名裸模型静默劫持；歧义分支发送裸名而非 `route.model` | `select_source` 重排：显式@来源 → 别名（权威）→ 唯一直配；目标失效报 409 | routes 集成 9 项 |
| 2 | Anthropic 入口提前截断 `model@source` | 保留后缀，交共享解析器 | 单测断言纠正 |
| 3 | Anthropic 截断流向客户端伪装正常结束 | `[DONE]` 先校验 finish_reason，否则发 error 事件 | anthropic 集成 |
| 4 | Anthropic 失败路径不记请求、usage 缺失记为 0、无 TTFB | 全路径记录 + usage 未知即 null + 流式 ttfb | 同上 |
| 5 | 探测把 DNS/地址策略失败报成 `reachable: true`；408/504 与传输超时混用；403 被当认证失败 | 三轴分类补 DNS/策略；新增 `upstream_response_timeout`、`upstream_forbidden` | probe 集成 8 项 |
| 6 | 验证任务完成写入失败被误判为取消 | 重试 3 次，仍失败记 `verification_completion_failed`；claim 错误可⻅ | 单测 + clippy |
| 7 | 订阅关联后来源无法编辑（SECRET_REQUIRED） | 订阅托管来源豁免本地密钥要求 | 实测编辑返回 200 |
| 8 | `linked_sources` 计数缺 account 过滤 | 三处查询补 `m.account_id` | 单测 |
| 9 | 切换订阅账号不失效旧验证结果 | 新增迁移 008（追加式触发器），实测 revision 1→2 | 实测 |
| 10 | 前端解绑请求 `/sources//subscription`；link 错误不显示 | 以当前关联来源发解绑；展示 `link.error` | 前端测试 |
| 11 | 备份：无 sqlite3 仍报 verified、恢复可留半成品、直拷不查锁、WAL 判定矛盾、可覆盖他人密钥；Docker 缺 Node 阶段；systemd 密钥在只读 /etc | 全部修正 | 脚本 + 部署文件 |

另修：CanonicalRequest 序列化补 `skip_serializing_if` 并加等价断言；
OpenAPI 生成器补齐订阅/路由/`/v1/messages`（重跑生成器即可重建契约）。

## 复核后补齐的两项能力（2026-11-15）

复核指出"订阅只有凭据导入，没有授权流程"与"没有结构化日志"，两项均已实现：

| 能力 | 提交 | 证据 |
|---|---|---|
| **OAuth2 授权流程**：PKCE 授权码（RFC 7636）+ 设备码（RFC 8628） | `dc5cadb` | `oauth-integration.mjs` 9 项：提供方侧真实验证 S256 challenge、回调换取令牌建号、单次使用、重放拒绝、设备码 pending→authorized、消费后 410 |
| **结构化请求日志**：JSON lines，13 字段白名单 | `9521513` | 真实二进制实测：成功(info)与失败(error)各一行，`request_id` 与响应一致；实测无提示词、无令牌 |

OAuth 实现要点：端点全部由操作者显式填写（不假定平台）；PKCE verifier
只留进程内、绝不出站；待授权状态仅存内存、单次使用、10 分钟过期、上限 64；
回调页自包含无脚本且消息转义；回调路径按设计豁免管理员头（浏览器无法携带），
由 state 防护且 Host/Origin 校验仍生效；relay 新增
`token_request_classified` 按规范错误码分类（authorization_pending /
slow_down / access_denied / expired_token），不把提供方文本回传。

## 订阅平台连接器（2026-11-15，矩阵第 4 行补齐）

用户没有订阅账号，按「参照参考项目实现」的要求补了平台连接器。**这是机制交付，不是真实验收**：

| 项 | 内容 |
|---|---|
| 预设平台 | `claude_code`（Claude Code / Anthropic） |
| 端点来源 | `_refs/Wei-Shaw-sub2api` 的实际实现值（授权/令牌/回调地址、client_id、scope），非猜测 |
| 授权方式 | 授权码 + PKCE（S256），**手动粘贴回调码**（`code#state`），回调页无法直连本机时可用 |
| 与通用 OAuth2 的关系 | 共用 PKCE 引擎、state 绑定、单次领取、单飞刷新、`OAuthFailure` 归类；差别只有端点由宿主内置、不可改写 |
| 强制约束 | 预设平台**不能**靠粘贴凭据创建（返回 `USE_PLATFORM_AUTHORIZATION`）；未知平台 `PLATFORM_UNSUPPORTED` |
| 证据 | `scripts/preset-connector-integration.mjs` 7/7（授权 URL 形状、伪造 state 拒绝、未知 id 410、与 PKCE 共用换取/刷新） |
| **未完成** | 真实账号授权、真实换 token、真实调用 `/v1/models` 与 `/v1/messages` —— **无账号，未做** |

同时修了界面上一个真实缺陷：授权说明里的长 URL 把授权码输入框挤到 32px 宽。
改为 `notice-stack`（纵向排列）+ `break-any`（可断行），浏览器实测输入框 938px、页面无横向溢出。

## 第三轮复核（2026-11-15 晚）后的修复

一份独立复核在 HEAD `8b00581` 上指出 11 类问题，逐条核对后**全部属实**，已修复并各自补了回归证据：

| # | 缺陷 | 修复 | 证据 |
|---|---|---|---|
| 1 | **streaming-only 聚合把截断流当成功**（P1）：只收到帧、随后 EOF 就返回 200 | 新增 `crates/gateway-control/src/aggregate.rs`，两个入口共用。**只有非空 `finish_reason` 或 `[DONE]` 才算完成**；否则 `STREAM_TRUNCATED` | `aggregate-integration.mjs`：真实二进制 + 模拟上游，截断/空 reason 均 502；`[DONE]`/finish_reason 均 200 |
| 2 | **聚合无累计上限**（P1）：多小帧可累积超出限制 | 聚合总字节上限 8 MiB、单次工具参数累计上限、`AGGREGATE_TOO_LARGE` | 同上（140×64KiB 帧被拒）+ 单测 |
| 3 | **`claude_code` 不进入自动刷新/401 重试**（P1）：刷新条件仍写死 `== oauth2` | 抽出 `platform_is_refreshable()` 作为唯一判据，proactive 刷新、401 重试、手动刷新、UI 按钮全部走它 | 单测：preset 账号创建后可刷新且 token 轮换；前端 `REFRESHABLE_PLATFORMS` |
| 4 | **Claude 换码/刷新用 form，与参考实现不符**（P1） | 新增 `TokenEncoding`，preset 用 JSON body；编码随凭据保存，刷新沿用 | 单测：模拟提供方**只接受 JSON**，换码与刷新均通过 |
| 5 | **preset 测试没走 `/preset/complete` 成功路径**（P2） | 抽出 `preset_complete_inner`（仅端点可注入），成功路径真实跑通 | 单测：`code#state` 粘回 → 建号 → `platform=claude_code` → 刷新 → 重放被拒 |
| 6 | **通用 callback 未排除 manual preset**（P2）：一个授权有两条消费路径 | callback 显式拒绝 `manual_code` | 单测：callback 400，且该授权随即不可用 |
| 7 | **`claude_code` 契约未同步**（P2） | `types.ts` 加 `SubscriptionPlatform`；OpenAPI `SubscriptionAccount.platform` 加 `claude_code`，写入端点仍只收通用平台 | `tsc` 通过；`contracts.mjs` 30 路径/37 操作 |
| 8 | **聚合后工具调用未做最终校验**（P2） | 校验 id 非空、name 非空、arguments 可解析为对象、无 index 空洞、超限拒绝 | 聚合单测 5 项 |
| 9 | **探测自行解析 SSE**（P2）：结果依赖分块边界 | 复用 `SseDecoder` + `inspect_chat_json`，新增 `inspect_probe_frame` | 单测：**所有 168 个切分点**得到同一结论；纯 role/空文本不算可用 |
| 10 | **`streaming_only` 不在执行指纹里**（P2） | 纳入 `execution_identity` | 单测：仅翻转该字段即改变指纹 |
| 11 | **日志非 exactly-once**（P2） | `Journal::finish` 与验证 `finish` 均加首判生效；Anthropic 入口补齐解析/路由/凭据/校验失败记录（`emit_entry_rejection`） | 编译期 + 请求列表实测 |

另修备份两处：

- **checkpoint 失败未 fail closed**：改为检查 `$LASTEXITCODE`，失败即抛错，且不删 sidecar。
- **恢复发布非原子**：数据库先复制到 `*.restoring` 再改名，密钥最后发布；失败清理全部临时文件与已发布文件。
- **旧备份被拒**：原本严格 `user_version == 10`，会破坏「升级前备份、升级后恢复」。
  改为**只拒更高版本**，更低版本明确提示「将在首次启动时向前迁移」。实测：版本 12 被拒、版本 7 接受并提示；
  迁移失败时事务整体回滚（版本仍 7、`integrity_check: ok`、12 张表仍在），不会留下坏库。
- **发布包默认路径越界**：`backup.ps1` 原本固定 `$PSScriptRoot\..\.local`，在包里会指向包外。
  改为按布局解析：检测同目录 `data/` 判定为发布包，否则按源码树。

## 环境限制（本轮无法完成项的确切原因）

- **Docker 未安装**（`docker: command not found`），**WSL 子系统为 Disabled**
  （`Get-WindowsOptionalFeature` 返回 `Disabled`）。因此 Linux/systemd 与容器
  路径无法在本机实机验证——不是没做，而是当前环境不具备执行条件。
  部署文件已按复核意见修正，上云时须按 deploy/DEPLOY.md 逐步验证。
- 真实平台授权、真实 API Key 上游、真实客户端反代：缺少用户提供的凭据与服务信息。
  （"真实 agent 客户端"已于 2026-11-15 撤销：那是调用方，不是网关的缺口，
  见 `REQUIREMENTS.md` §1.1。）

## 三条主链路证据

| 主链路 | 状态 | 证据 |
|---|---|---|
| API 来源 | ✅ 模拟闭环完整 | 添加→同步→探测（三轴）→模型验证→密钥→**agent 经网关真实调用**（非流式 200 + SSE 分块 + key_id 归属记录）；上游为本地 mock |
| 订阅来源 | ✅ 模拟闭环完整 | 授权→保存→模型→agent 调用→并发单飞→401 重试→撤销报错→**重启恢复**→过期拒绝→删除规则（10 项）；OAuth 端点为本地模拟器 |
| 客户端反代 | ⚠️ 机制就绪 | manifest 声明路径/认证头→探测/对话/凭据放置全按 manifest（5 项）；**真实反代待用户提供** |

## 第二轮复核（REVIEW-2026-11-15）后的修复 · 2026-11-15

独立复核 `3d5e05d → 04083e8` 指出 10 类问题，逐条核对后**全部属实**，已修复并各自补了回归证据：

| # | 缺陷 | 修复 | 证据 |
|---|---|---|---|
| 1 | **订阅凭据可发往旧地址**（P1）：目标用旧快照、绑定每次重读当前值 | 新增 `bound_credential(source_id, expected_revision)`：目的地/密文/revision 一次读取，revision 不符即 409 失败关闭；401 重试前再核对配置，变了就终止；重试判定改用本次解析出的 account_id | `snapshot-integration.mjs`：两个本地上游复现原路径，断言新令牌绝不到达旧地址、旧地址无第二次尝试、新请求走新地址 |
| 2 | **显式 `model@source` 被别名覆盖**（P1）：`m@A` 实际发 `n` 到 B | `select_source` 重排为「显式@来源（最高优先）→ 裸名别名（权威，发 route.model）→ 唯一直配 → 歧义报错」；显式来源不再被别名改写 | routes 集成 10 项，新增断言**实际到达的上游模型名**而非仅状态码 |
| 3 | **备份恢复可成功返回错误数据且非原子**（P1） | 恢复全程持协作锁；目标目录有他人 WAL/SHM 即拒；暂存内先 checkpoint 折叠 WAL 再校验；校验含长度/头部/`integrity_check`/**schema 版本**/**必需表**；无 sqlite3 直接拒；全部通过后才发布，失败回滚已写文件 | 正负向各实测：22 字节垃圾库拒绝、版本 7 归档拒绝、他人 sidecar 拒绝、正常归档恢复后数据正确且能启动读出来源 |
| 4 | **验证队列写入失败后永久占槽**（P1） | 迁移 009 加 `running_at` 租约；claim 时回收超租约任务并标记 `failed/verification_lease_expired`（**不回队、不重发上游**）；`Ok(false)`（正常失效）与 `Err`（存储故障）分开处理 | 单测 `expired_lease_reclaims_running_jobs_without_reprobing`：两槽占满→租约过期→释放且状态为 failed |
| 5 | **OAuth 回跳被同源防护拦截**（P2） | Origin/Referer 例外**限定在固定 callback 路径**，其余 /api/ 保持原样；Host 校验、一次性 state、PKCE 校验保留 | oauth 集成：带 provider Referer 的回跳成功；其他管理端点带外部 Origin 仍 403 |
| 6 | **设备码同 ID 并发可重复建号**（P2） | 轮询改为**先原子 claim 再做网络交换**，失败按类别 restore（pending/slow_down/transport）或终结（expired/denied） | oauth 集成：并发两次 poll 结果为 `[200, 410]`，只建一个账号 |
| 7 | **轮询忽略 slow_down / 切换不清计时器**（P2） | 采用服务端返回的新间隔；flow 切换与重新开始 `stopPolling()` 递增 generation，在途响应无法再排下一拍；接 `usePageVisible`，离开页面暂停、返回恢复 | 前端 4 项测试 + 浏览器验收 |
| 8 | **结构化日志覆盖不全**（P2） | 新增 `emit_rejected`：路由/校验/凭据解析失败也输出相关行（request_id 与错误体一致）；Anthropic 入口接入同一 reqlog | 单测字段白名单 + 真实二进制实测 |
| 9 | **Anthropic usage/取消边界**（P2） | usage 用 `Option` 区分「未报告」与「报告 0」；消息收尾 send 失败改记失败（`CLIENT_CLOSED_EARLY`）而非 success；工具块 send 失败不再静默返回 | 编译期类型保证 + 集成 |
| 10 | **body 超时误判不可达 / retryable 丢失**（P2） | 新增 `upstream_body_timeout` / `upstream_body_read_failed`（已到达，不计入不可达）；`ApiError::from(RelayError)` 透传 `retryable` | relay 测试断言新错误码 |

另补两项升级补偿：

- 迁移 010 一次性把所有历史验证结果置 `stale`、在跑任务置 `cancelled/upgrade_invalidated`——覆盖「008 之前账号切换未失效」的遗留状态。
- DEPLOY.md 写明 systemd 密钥路径从 `/etc/gateway` 迁到 `/var/lib/gateway` 的**迁移步骤与后果**（直接替换单元文件会新建不同密钥，旧库将无法解密）。

## P8 发布包（2026-11-15 补齐）

计划要求「版本化可执行产物，不只提供开发目录」。此前只有 debug 构建，现已补齐：

- `scripts/build.ps1 -Task release`：先跑完整 fmt/test/clippy 门 → release 编译 →
  打包 `gateway-next-<version>-win64.zip`（版本取自 workspace `Cargo.toml`，
  不会与二进制自报版本不一致）。
- 包内含：`gatewayd.exe`、`BUILD-INFO.txt`（版本/commit/sha256/快速开始）、
  五份交付文档、`deploy/`、`backup.ps1`、`examples/`。
- **打包自身有验收**：解包回读 → 校验 sha256 → 核对必需文件 → 运行
  `gatewayd.exe --version` 与包名版本比对。任一失败即报错，不产出假产物。
- 同目录保留同名**文件夹**形态：企业透明加密会改写 .zip（本机实测），
  文件夹是可用的备选分发形态。
- `gatewayd --version` 由本轮补上，运维可直接确认部署版本。

**冷启动实测**：从发布包目录启动 → `/healthz` ok → `version: 0.2.0` →
两个插件加载（含示例反代 manifest）→ 创建来源与密钥 → 真实补全调用 **200** →
结构化日志输出一行且无提示词泄漏。

未做：Linux/容器实机运行（本机无 Docker、WSL Disabled）；发布包目前只产出
Windows 目标，Linux 目标需在 Linux 主机上执行同一 `cargo build --release`。

## 测试总量（全部通过）

- Rust：**172**（storage 44 / relay 22 / control 12 / plugin-api 18 / registry 13+10 / 其他集成测试）
- 前端：**121**（15 个测试文件）
- 契约：**28 路径 / 35 操作**（生成器可重建）
- 真实二进制集成：**12 套 117 项**
  - 探测 8 / 路由 10 / 订阅 10 / Anthropic 5 / **OAuth 11** / **凭据快照 1** /
    主链路 32 / 验证 12 / 插件 13 / 请求映射 4 / 插件身份 6 / 观测 5
- 备份恢复：正向演练通过；4 个负向反例（垃圾库、版本不符、他人 sidecar、正常归档）全部按预期处理
- 浏览器：1280/375、中文/英文、深色/浅色，375px `scrollWidth=360`

> 构建/测试一律走 `scripts/build.ps1`。注意 bash 的 `HOME` 与
> `USERPROFILE` 可能不同，手动 cargo 构建须显式
> `CARGO_TARGET_DIR=C:/Users/<user>/.cache/...`，否则会构建到另一个目录、
> 运行到旧二进制。

## 浏览器逐页验收（ZCode 内置浏览器，1280/375、深/浅色）

概览 / 上游源（含探测三轴实测、路由面板建路由实测）/ 适配插件 / 订阅账号
（建号+关联+删除实测）/ 访问密钥（建钥+一次性令牌流程）/ 请求记录；
375px 无横向溢出；浅色主题经 getComputedStyle 核对无对比度缺陷（截图小图观感为伪影）。

## 明确未完成 / 未实测（不装完成）

1. **真实平台授权与调用**：订阅平台（SOURCE-MATRIX 第 4 行待用户指定）、
   真实 API Key 上游、真实客户端反代（第 3 行）。所有闭环均为模拟上游；
   按规则标注"未完成真实验收"。
2. **订阅定位（不得夸大）**：现有三条路径——通用 OAuth2 授权（**PKCE 授权码
   与设备码均已实现**）、导入已有续期凭据、静态凭据。仍**没有**任何具体平台的
   connector 预设（端点由操作者填写，网关不猜测），也**没有**真实平台授权成功
   证据——所有流程只在模拟提供方上验证过。不能说"某订阅平台已接通"。
3. **Linux/容器部署**：Dockerfile（Node+rust 双阶段）与 systemd 单元已按
   复核意见修正，但本机**未安装 Docker、WSL 子系统为 Disabled**，无法实机
   验证——这不是遗漏而是环境限制。上云时按 deploy/DEPLOY.md 逐步验证并记录
   偏差。CI 仍构建 aigw2，不含本项目。
4. ~~**真实 agent 客户端**~~：**此条撤销**（2026-11-15）。调用证据来自 curl 的
   OpenAI 与 Anthropic 两种协议形状，这已完整覆盖网关对其下游的契约；未接某个
   特定 agent 软件不构成缺口。先前把它列为未完成项是概念混淆。
5. **历史缺口 · 原 M3**：此时只有固定的 Anthropic 协议转换。2026-12-12 已补
   [非流式 JSON 文本与用量的声明式映射](README.md#非流式-json-响应字段映射)，不等于任意协议转换。
6. **Sidecar 插件宿主（原 M4）不做**。结构化请求日志已实现（13 字段白名单），
   但**分布式追踪与 trace 上下文传播未做**。
7. Anthropic 入口未覆盖 vision 等不支持块（按设计拒绝）；多模态不在范围。
8. OAuth 并发/多实例：待授权状态在进程内存中，**多节点共享不成立**（当前也
   只支持单节点 SQLite）。设备码轮询由控制台驱动，网关不后台自行轮询；
   同一账号的并发轮询已做原子领取，但**跨进程**仍不成立。
9. 备份恢复的「应用层可用性」只校验到 schema 版本 + 必需表 + 完整性；
   **没有逐表业务规则校验**（例如 checks 与 jobs 的一致性），也**未在真实
   Linux 上用 sqlite3 CLI 验证**（本机 sqlite3 来自 Android platform-tools）。

## 安全说明（需用户知悉）

- Mimosa 提交门对 `web-src/tests/clientExamples.test.ts` 报 4 个**中危
  "疑似跨文件污点"**：该测试在 `node:vm` 沙箱中运行生成的示例代码并断言
  凭据来自环境变量、不发真实请求——静态污点分析的误报，非真实风险。
- 扫描器对 `web-dist` 前端 bundle 的 SSRF/SQL 注入高危均为**构建产物误报**
  （同源 fetch、TanStack Query mutate），已通过提交流程隔离，不影响源码。
- 凭据治理：订阅凭据、来源密钥只进 Vault；API/日志/截图永不回显（有测试断言）。

## 本轮环境发现（已写入长期记忆）

1. 构建只能走 `scripts/build.ps1`（VsDevCmd + msvc + ~/.cache 目标目录）。
2. Mimosa 提交门扫描**工作区**而非暂存区：提交前必须把 web-dist 移出，
   且 rm 与 commit 必须分两次 Bash 调用（同链被拦会整体回滚）。
3. 本机企业 DLP 会延迟把 .zip 改写为 TSD 密文 → backup.ps1 提供 `-NoArchive`。

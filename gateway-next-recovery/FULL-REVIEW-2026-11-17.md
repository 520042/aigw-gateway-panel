# 全面独立审查 · 2026-11-17

## 0. 结论与证据等级

审查版本：`ec62fe74bd41814a7ab82d87c8642e0aaad6bb71`，分支 newpanel。上轮版本为8b00581；之后61个提交、176个路径，约2.8万行新增。产品目录审查前后没有未提交源码差异；本文为本轮唯一新增仓库交付物。不修改实现、不提交/推送、不调用真实平台、不读取用户真实凭据和数据库。所有运行测试使用临时数据、本地模拟提供方。

**结论：产品主体符合“本地/云端AI聚合中转”方向，新增功能大体有后续需求依据；但现阶段不能认定成品验收通过。主要问题不是功能数量不足，而是新能力未贯通所有入口、后端配置未贯通面板、适配器绕过了部分宿主安全/容量约束。**

证据等级：
- 【运行】本轮实际命令、测试或浏览器操作；
- 【静态】当前源码足以确定的分支/遗漏，未冒称动态复现；
- 【未验收】缺少真实平台、部署或全部UI状态证据，不等同代码必然错误。

本次按核心、适配器、授权、存储运维分块审查，不声称逐行穷尽20个适配器及全部参考仓库；适配器深查重点为共享边界、MonkeyCode/Qoder/DeepSeek及新Frame路径。

## 1. 原始需求与后续需求

### 必须保留的主体

1. 三类上游：API Key/API、订阅账号、客户端/网页私有协议来源。
2. 下游通过统一地址和独立客户端访问密钥调用，管理令牌与数据面凭据分离。
3. 可本地运行、可部署服务器；不能依赖开发者电脑或必须运行官方客户端。
4. 平台差异由模块承担；宿主统一提供安全出站、Vault、取消、日志和存储治理。
5. 管理面板用于建源、授权、模型/端点检查、路由与排障，不做聊天产品。
6. 工具定义/调用/结果透传，不替用户执行或批准模型工具。
7. 凭据不进入源码、示例、截图或持久正文日志；不持久化对话内容。
8. 不重放已经输出的流；未知执行状态不能当作可安全重试。

### 后续明确增加的需求

有序多账号池、按来源/账号对冷却、显式降级目标链、按来源顶层delete/set/rename参数覆盖、签名/客户端头族、服务端登录、更多内置协议适配器。它们不能仅因不在最初清单里就被判偏离。

运行期跨模型故障转移与“目标禁用/缺模型时的配置级降级”不是一回事。当前记录明确选择后者；本轮不把“不因429切到另一模型”直接定为bug。

## 2. 当前功能地图与需求符合度

| 模块 | 当前落点 | 审查判断 |
|---|---|---|
| 来源实例 | CRUD、插件绑定、手工模型、私网显式允许 | 基础链路可用；面板新增/检测/验证实际成功 |
| 模块机制 | 描述符/profile/指纹 + 编译内置adapter | 不是动态第三方执行；方向合理，但adapter安全和响应边界有漏洞 |
| API/客户端协议 | OpenAI、Anthropic入口，20个内置adapter及大量manifest | 有实现与mock回归；来源数量不等于真实接通数量 |
| 账号与授权 | 静态/OAuth2/Claude preset、WorkBuddy/Cline平台登录 | UI有入口；并发、错误终态、取消/隐藏生命周期仍有缺口 |
| 号池 | account_ids顺序、冷却、挑选、换号 | OpenAI主链有实现；Anthropic和面板未同等贯通 |
| 路由/降级 | 别名、显式model@source、有序备用目标 | 普通路由回归通过；UI只能编辑单目标 |
| 参数覆盖 | 按来源顶层规则与改写日志 | OpenAI主链接入；Anthropic未应用；UI不能编辑 |
| 模型验证 | 持久队列、revision、上限、租约、stale | 普通兼容源实测成功；部分adapter响应仍按OpenAI原格式校验 |
| 面板 | 概览/来源/插件/账号/密钥/记录，中英/明暗/窄屏 | 不是聊天工作台；基础流程可用，新后台能力操作缺口明显 |
| 记录/观测 | 元数据、key_id、JSON日志、指标 | 有基础设施；需按入口/失败路径做恰好一次与归属回归 |
| 数据/部署 | SQLite追加迁移、Vault、OS锁、备份、Windows发布包 | 比旧版本改善；默认备份路径有错误，Linux/容器实机未验收 |

## 3. 本轮运行结果

### 3.1 正式gate【运行，通过】

命令：
`powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1 -Task verify -TargetDir C:/Users/liang.zhao/.cache/gateway-next-review-20261117`

- Rust：340项通过（25个结果组，含零测试文档组）。
- 前端：129项通过，17个文件。
- fmt、Clippy -D warnings、typecheck、前端build、Rust build：退出0。
- 完整日志：`C:/Users/liang.zhao/AppData/Local/Temp/zcode-bash-h6r5d9/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_c5df181b9e9b4827af9d0f270f5b801a-stdout.log`。

### 3.2 本地二进制集成【运行，通过但有跳过】

发现47个精确存在的integration脚本；审读后运行46套，全部退出0，295个脚本检查项，无失败/超时。主套件为integration.mjs，没有重复拼接文件名。

跳过endpoint-probe-integration.mjs：含非本地DNS场景；本轮测试边界限定本地mock。未运行真实来源导入/真实平台授权。340个Rust测试与295个脚本检查项不是同一口径，不能混成“340套集成”。

完整脱敏日志目录：`C:/Users/liang.zhao/AppData/Local/Temp/gateway-next-integration-2026-11-17T142701965Z/`。

### 3.3 契约门禁【运行，失败】

`node gateway-next-recovery/scripts/contracts.mjs`：退出1，`Mounted API paths drifted`。

运行路由新增了`/api/v1/subscriptions/login`及`/api/v1/subscriptions/login/{id}`，提交的OpenAPI没有这些路径。build.ps1 verify不调用contracts，所以正式gate绿灯没有覆盖这个失败。

### 3.4 代码卫生【运行，失败，低优先级】

`git diff --check 8b00581 HEAD -- gateway-next-recovery`退出2，opencode.rs大量CRLF/行尾格式被报trailing whitespace。不与安全/逻辑问题混排。

## 4. 优先问题

### R1 [P1] Anthropic没有与OpenAI共用号池、快照及参数覆盖【静态】

位置：
- `crates/gateway-control/src/anthropic.rs:477-503,538-583`
- `crates/gateway-control/src/subscriptions.rs:399-410`
- 对照`crates/gateway-control/src/chat.rs:297-355`

Anthropic保留路由选出的旧SourceRecord/URL/profile，调用resolve_credential按当前source.id关联获取凭据；它不使用OpenAI的bound_credential/pool::pick_account，也不传参数覆盖hook。

后果：
1. 首账号限流、配额或认证失败不按号池冷却换号；两个入口对同一来源行为不一致。
2. 请求等待401期间来源改址/换绑账号后，重试仍持旧URL、却重新取当前账号，存在新凭据发往旧目标的条件。
3. 同一来源配置delete/set/rename时OpenAI应用，Anthropic不应用，可能上游拒绝或工具语义不一致。

本轮临时错发测试仅到首请求/失败，使用static token未触发刷新重试，**不列为完整动态错发复现**。核心分支差异由当前源码确定。

整改：统一不可变执行快照、账号选择、改写、出站和日志内核；入口只负责协议编码/解码。对两个入口分别测试改URL/换号并发、首号429、覆盖规则、已输出流不重放。

### R2 [P1] MonkeyCode WebSocket绕过宿主DNS/IP防护【静态】

`crates/gateway-relay/src/lib.rs:1256-1302`：HTTP两跳使用guarded reqwest，但WS阶段直接`TcpStream::connect(host:port)`，没有复用GuardedResolver或验证连接所用全部IP。Cookie被放入握手头（1282-1287）。

条件：配置域名在后续解析变为私网/环回/特殊地址或发生DNS rebinding，allow_private=false仍不能约束这次socket连接。wss仍校验证书，不能因此声称所有HTTPS私网目标都可成功握手；但DNS选择/连接策略已被绕开。**未动态执行SSRF**。

整改：统一解析/连接边界、连接实际地址与校验地址相同；覆盖HTTP→WS期间rebinding、混合公私地址、TLS主机校验、超时与取消。

### R3 [P1] adapter Frame聚合忽略容量错误，导致适配器路径绕过总量限制【静态】

`crates/gateway-control/src/aggregate.rs:97-117`：`charge(text.len()).ok()`丢弃超8MiB错误；Frame.tool_calls直接追加，不经过普通JSON路径的累计参数及调用数量计量。

普通push_value会传播错误，adapter路径却继续累计。大量小帧或大工具参数可能超出宿主设计上限。

**精确边界**：finish()仍调用complete_tool_call（240-258），会做最终id/name/arguments JSON检查，不能说“所有最终工具校验都完全不存在”。确认缺口是计量错误不传播、调用数量/参数大小及增量合并路径不统一。

整改：push_frame返回Result并传播；对文本/累计快照/工具参数/调用数统一限制。避免先构造巨大JSON再判断；补adapter路径超限反例，而不仅测试OpenAI兼容路径。

### R4 [P1/需求边界] MonkeyCode自动替远端coding agent批准操作【静态】

`crates/gateway-relay/src/lib.rs:1329-1344,1401-1408`无条件发送auto-approve，并自动回答acp_ask_user_question且cancelled=false。manifest第5-14行明确是远端VM coding agent。

这是远端执行审批自动化，不是网关本机执行，也不应将所有远端推理混为执行工具。但它超过普通“工具协议透传”，且没有独立管理员开关或显式风险说明。需要隔离能力与授权策略，不能仅凭添加来源就隐式同意远端工具审批。当前不能认定符合“网关不编排/不替用户执行工具”的边界。

### R5 [P2] 模型验证未共用adapter响应解码和账号执行内核【静态】

`verification.rs:197-215,404-500`仍用resolve_credential；send_with_profile后仅接受JSON/SSE并按OpenAI choices解析，没有chat的adapter transform/read。

例：CommandCode的NDJSON（adapters/commandcode.rs:48-73）和Kiro二进制EventStream（adapters/kiro.rs:177-185,302），即使聊天已能适配，验证可因content-type/原始帧被判inconclusive。

普通来源的成功验证与已有adapter聊天集成不覆盖这个组合。补充本地组合反例未取得成功结果，**本项仅源码证据**。

整改：固定probe prompt可以不同，但必须走同样凭据绑定/请求转换/响应解码；结果显示实际检查能力，不能将“原始OpenAI形状解析失败”当平台模型失败。

### R6 [P2/交付缺口] 号池、降级链、参数覆盖在面板不可完整操作【运行+静态】

- subscriptions.rs:227-245后端支持account_ids[]；前端api.ts:65-66只发account_id，Subscriptions.tsx:156-168只展示linked_source_ids[0]。
- RoutePanel.tsx:16-34,51-67及api.ts:77只能保存一个source/model，没有备用targets编辑。
- SourceForm.tsx:70-88没有adjustments编辑，api.ts没有对应管理交互。

无法通过面板配置/排序多账号池、查看冷却、管理降级顺序或改写规则。已有高级配置的用户再用单账号控件操作，还有不透明替换池配置的风险；应在后端定义保留/替换契约并增加UI警告/测试。

这是用户新增需求未交付到操作层，不是“号池不该做”。应做来源中心的账号池编辑、路由目标链、规则编辑与改写可见性，而不是恢复聊天工作台。

### R7 [P2] 平台登录poll没有领取级单飞，错误/取消生命周期不完整【静态】

- login.rs:198-221先get克隆pending、网络兑换，再set_outcome/consume；并发GET会对同一次性grant发多次兑换。消费CAS能限制重复建号，不等于网络兑换单飞。
- login.rs:232-245及367-377/518-525多种无token/拒绝错误变pending，已失效grant可能持续轮询到TTL。
- PlatformLoginPanel.tsx:103-106取消请求失败也清除start，用户失去重试取消/恢复的login_id。
- AuthorizationPanel.tsx:121-138隐藏仅清timer，未让在途generation失效；在途poll返回仍可重排。generic device没有DELETE取消路由，未完成flow占pending直到TTL。

PKCE code换取失败即消费state属于fail-closed选择，本轮不要求盲目恢复/重放一次性code。取消失败应保留可恢复状态，并明确pending/denied/expired/transport差异。

### R8 [P2] 协议坏帧被静默丢弃，仍可给出成功终态【静态】

- Qoder：relay/lib.rs:1103-1124，JSON parse失败continue，已有内容后DONE仍成功。
- DeepSeek：adapters/deepseek_patch.rs:98-102坏JSON变空delta，lib.rs:759-797看不到解析失败；内容直接累计且无共享8MiB上限。

协议允许的heartbeat/未知非关键事件与损坏数据帧必须区分；不能静默漏掉正文或工具片段后仍回成功。增加坏patch/坏envelope、累积超限、finish后尾帧错误、截断等反例。

### R9 [P2] 备份默认路径与实际预览布局冲突；verify与restore规则不同【静态+运行】

- backup.ps1:37-41在源码目录默认repo/data、repo/secrets/master.key、repo/backups；preview.ps1:6-7与OPERATIONS使用repo/.local/data、.local/secrets/master.key。
- 默认备份可能找不到预览数据库，或选到另一套数据。显式参数可规避，但不是默认流程正确。
- backup.ps1:425-430的verify只拒某种WAL情况，漏SHM-only/单边；restore:330-335会拒绝。
- 委派负测使用临时SQLite+32字节SHM，verify输出Archive verified、退出0；**证明校验规则不一致，不夸大成已发生恢复数据损坏**。

已有改进：恢复全程锁、暂存checkpoint、schema/header/integrity/表检查、失败清理和已有key拒绝均存在；迁移001-013追加、IMMEDIATE事务及旧绑定复制存在。本轮不沿用历史版本“恢复无锁”等过时结论。

### R10 [P2] 文档/契约和验收口径漂移【运行+静态】

- 当前contracts实际失败，login路由漏OpenAPI；新增号池/targets/adjustments也需要完整生成器/前端契约覆盖，不仅runtime能够解析。
- REQUIREMENTS把“curl验证两种入口”描述为等价任意兼容客户端。curl可证明网关侧协议案例，不证明所有客户端的认证、配置和工具流兼容；不强制用户必须用某款agent，但不能宣称一两个形状等价全部客户端。
- 159来源、20adapter、38manifest、340单元/集成项、295脚本检查项是不同分母，不可互换。
- 文档对历史真实验收/新adapter未真实验收存在口径冲突，应按来源+版本+能力给当前状态，不能把旧来源记录外推新适配器全部真实通过。
- Windows版本化包和SHA校验不是两次独立构建可复现的证据；浮动工具链、时间戳/zip元数据仍需锁定与定义。

## 5. UI/操作走查记录

使用新构建8845、全新临时data、examples/plugins完整目录。无真实授权点击。标准locator click出现工具超时；刷新快照后使用同一已确认元素DOM click，不把工具超时报应用bug。

【实际成功】
- 管理员认证后加载概览，六页导航无聊天工作台。
- 新增来源：名称/无认证/本地URL/显式允许内网/手工模型，自动验证默认关，保存成功。
- 端点检测显示可达/认证/模型目录，与模型验证分开。
- 单模型测试弹出费用确认，接受后available、耗时、request id正确出现。
- 创建客户端密钥，仅一次性弹窗展示；关闭后弹窗消失，不截图可用token。
- Activity列出验证请求，可打开详情；中英/主题切换保留弹窗，无prompt/response正文显示。
- 平台登录面板显示WorkBuddy/Cline，不点真实开始。
- 375px反代登录页无明显重叠，英文浅色Activity卡片正常。

【实际可见的设计不足】
- 所有账号入口集中在“订阅账号”，客户端反代账号容易与订阅平台混淆；建议统一账号中心按类型标记。
- 添加源表单需要手填base URL/模型，即使已选有默认模型/固定协议的manifest，也未形成引导；38项长下拉无类型/认证方式筛选。
- pool/targets/adjustments后台有能力但没有面板操作与运行状态；错误排查不够就近。
- 费用提示降为hint能减少视觉压迫，但不能失去真实发送前确认与明确自动触发规则。

【视觉边界】概览、部分账号/密钥/详情截图超时；已保存的图片才算视觉证据。未完成全部页面×中英×明暗×尺寸×错误态矩阵，不宣称完整UI验收通过。

截图绝对路径：
- 来源表单：C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_1cc3544a782342749d4d2a3dc863f9b5-tool-result-5ddd4935-397c-4b26-a3d6-8aa709a30051.png
- 来源检测/验证后：C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_7212be8af1a54502a8cb4261d8b8ef3f-tool-result-6f9a09a4-3d24-45f5-b8a5-3abf850ca9eb.png
- 375平台登录：C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_34d3981dee97428c8c0974c00ec9f39e-tool-result-38468499-9e56-49e1-8289-9653cf5d67a8.png
- 375英文浅色Activity：C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_ed9d054b57e34d01a796de56e579fcab-tool-result-86a54d42-3ba5-419b-8a82-5d2a88a4cc82.png

## 6. 当前验收判定

- P0/P1底座：有大批证据，但恢复默认流程/契约/安全边界仍有问题。
- P2模块化：平台差异进入adapter方向成立；宿主安全/容量边界尚未统一，relay/lib.rs集中了多跳流程，模块接口需要继续收敛。
- P3 API/客户端协议：基础兼容来源本地链路通过；大量新adapter只有机制/mock，不按数量宣称真实接通。
- P4授权续期：流程存在，操作/并发/取消/错误终态不完整；真实订阅授权→刷新→模型→重启调用未本轮验证。
- P5协议：OpenAI/Anthropic两个入口存在，但号池/调整/快照/适配器验证不对称，不能认定等价执行链。
- P6路由/号池/降级：后端新增有依据；只在配置目标不可用时降级是当前明确策略，不因未做运行时跨模型切换而定bug；UI管理未完成。
- P7面板：基础来源管理可用，不是聊天产品；新增后台能力未完整可达，视觉验收部分完成。
- P8本地/云端：Windows build通过；未本轮运行release打包、Linux/Docker/systemd或异机凭据恢复。云端验收不能由Windows mock替代。
- P9：整体未通过。要按来源逐条给真实、模拟、未支持、失败/阻塞状态。

## 7. 建议整改顺序（不在本轮实施）

1. 统一执行上下文：所有入口/probe共享目的地/账号/revision快照、号池选择、调整和响应adapter。
2. 把MonkeyCode WS纳入统一安全连接器；隔离远端agent自动批准能力并明确授权。
3. 修adapter Frame计量错误传播、多跳累计限制与坏帧失败语义。
4. 补模型验证与聊天路径一致性的跨adapter测试。
5. 补号池顺序/冷却、降级targets和adjustments的UI管理与保留语义。
6. 平台登录单飞、终态分类、取消失败恢复和隐藏页在途请求隔离。
7. 补OpenAPI生成器/结构门禁、备份默认路径与verify/restore共同校验。
8. 用失败场景重验，再做真实来源逐个验收和Linux部署。新增平台先读完整相关reference认证/刷新/请求/响应链，再写独立于实现假设的mock。

不通过删库、填假Key、关安全检查、盲目重放上游或把失败测试删掉来完成整改。源码审查不能保证不存在所有隐藏bug，本轮结论是当前证据能确认的风险与未完成边界。

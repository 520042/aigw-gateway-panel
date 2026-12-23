# gateway-next-recovery（主项目）功能全景 vs magpie 差距（2026-12-17）

> 只读调研，未改代码。
> 对比对象：`网关项目/gateway-next-recovery/`（Rust workspace 10 crates + `web-src` 控制台，newpanel/main 12-15 基线）↔ 参考项目 `yetone/magpie`。
> 依据：`gateway-next-recovery/FULL-COMPARISON-2026-12-06.md`（20 域 176 项逐项表，基准 12-06）+ `CHANGELOG.md` 12-07~12-12 条目 + `HANDOFF-2026-12-15.md` + 当前代码抽查。
> 说明：12-06 的计数（49 ✅ / 63 🟡 / 64 ❌）已过时，12-07~12-12 关掉了其中一批（见 §2 标注「12 月新增」）。

---

## 0. 一句话

参考 magpie 是「桌面聚合器 + 本地网关」（Go 单二进制，90+ agent 配置改写、Library/会话/记忆、桌面 shell 都是围绕桌面体验展开）；
主项目是「无头单节点网关 + 浏览器控制台」（Rust 10 crates，多协议入口、插件宿主、路由组、账号池、可观测）。
**网关进程内可对齐的部分**已覆盖大半（12 月补齐了路由组深度、会话保持、嵌套组、通配符成员、账号/Key 绑定、包生命周期、三入口一致性）；**差距集中在**：入口广度（Gemini/embeddings/图像生成）、路由策略余量（usage/pace/smart/fast/cheapest）、请求遮罩（masking）、可观测深度（tok/s、上下文占用、OTLP、CSV）、密钥治理（模式/限额/短期/OIDC）、账号池语义（账号级窗口/暂停/账号组）。桌面专属部分明确范围外。

---

## 1. 主项目全部可用功能（12-15 现状）

### 1.1 数据面 / 协议
| 能力 | 说明 |
|---|---|
| OpenAI Chat `/v1/chat/completions` | 流式/非流式、工具、图片输入；非流式对只支持流式的上游自动以 stream 重问并聚合（截断不记成功） |
| OpenAI Responses `/v1/responses` | 文本+工具，流式只发真实事件，截断发 `response.failed` |
| Anthropic Messages `/v1/messages` | 请求/响应/SSE/工具/图片 |
| `/v1/models` | 连接目录 + 组（`group/<name>`、`group/auto-<model>`） |
| MCP server | `/mcp`、`/mcp/magpie/tools`（Streamable HTTP），tools 包 → MCP，55s 预算，`isError` |
| 三入口一致 | 错误语义、`X-Magpie-Account`/`X-Gateway-Account` 账号 pin、`X-Gateway-Session` 等会话头、`X-Gateway-Request-Id` 关联日志、工具透传与用量记账（12-12 O3） |
| 声明式响应映射 | `protocol_profile.response_fields`（受限 JSON Pointer），三入口共用（12-12 M3） |
| 流终止语义 | 缺 `[DONE]`/`finish_reason` → `STREAM_TRUNCATED`/`response.failed`，不重放（12-12 M3） |

### 1.2 模型与目录
| 能力 | 说明 |
|---|---|
| Provider 连接 | 连接=账号；160 个第一方 provider 清单（`examples/providers`）+ 插件 provider 包；自定义 OpenAI/Anthropic 兼容端点 |
| 模型目录 | 同步/静态清单/建连接时显式声明 `models`；models.dev 播种（成本/上下文/最大输出/模态/推理） |
| 模型目录页 | `GET /api/v1/model-catalogue`（按来源折叠、搜索、只看已入组、免费标记） |
| 单模型可用性检测 | `POST /api/v1/provider-connections/:id/model-check`，三态（可用/失败/未确认），不改连接健康（12-12 M0） |
| 价格/成本 | models.dev 价 + `context_over_200k`；每请求金额、模型页价目（12-05） |

### 1.3 路由组（12-10~12-12 大幅补齐）
| 能力 | 说明 |
|---|---|
| 组结构 | 成员=连接/模型、权重 1–1000、成员启停/排序、组启停/排序 |
| 策略 | `order` / `rotate` / `weighted` / `expiring` / `most_left` / `manual` + 插件 strategies（warm Node，2s 预算） |
| 嵌套组 | 组里放组，8 层上限、防环、内层暂停/关闭生效（12-11） |
| 通配符模式成员 | `<provider>/<model glob>`，`free:` 前缀，请求期展开（12-11） |
| 自动组 | `free` 自动收集；同名模型 `auto-<model>`（默认关、可开关、按供应商跳过、可转我的组）（12-10） |
| 一轮规则 | ≤8 条，条件 AND：轮长/图片/推理强度/Agent（12-12） |
| 会话保持 | `off`/`session`/`strict`，会话键取 `X-Gateway-Session`/`X-Magpie-Session`/`X-Conversation-ID`/`X-Claude-Code-Session-Id` 或哈希，12h，SQLite（12-12） |
| 账号范围 / Key 绑定 | 组级账号名单、访问密钥名单（403 `GROUP_KEY_DENIED`，`/v1/models` 隐藏）（12-12） |
| 分享/导入/复制 | `gateway-next/route-group` JSON，按 provider id+model，不含账号/密钥（12-10） |
| 计划预览 | `POST /groups/:name/plan`、`strategy_fallback` 说明 |
| 降级 | 冷却（连接+模型）、失败退避、繁忙排后（GW-LOAD）、首字节前 failover、冷却成员不被规则提前 |

### 1.4 账号 / 凭据
| 能力 | 说明 |
|---|---|
| 凭据保管 | Vault：Windows DPAPI / AES-256-GCM，密文只进不出 |
| 登录 | OAuth2/静态凭据 + 平台专用登录（设备码/密码/回调/粘贴） |
| 刷新 | 单飞、401 重试一次、包 `auth.refresh`；原包轮换写回与重启验证（12-12 O2） |
| 失效语义 | `X-Magpie-Sign-In: expired/kept` 三入口一致 |
| 账号 pin | `X-Magpie-Account`/`X-Gateway-Account`，三入口统一解析、冲突拒绝、不隐式换号（12-12 O2） |
| 登录绑定 | 登录只绑定发起授权的连接（12-12 O2） |
| 签到 | 连接级自动签到 + 包 `auth.checkin` |
| 额度 | 包 `auth.usage` → 缓存 + 逐时趋势 + `expiring`/`most_left` 策略 + 到期提醒（`unused_before_expiry`/`expiring_soon`） |
| 停用版本 | 显式停用插件版本后停止选路与执行（12-12 O1） |

### 1.5 插件体系
| 能力 | 说明 |
|---|---|
| 类型 | provider、middleware、hooks、tools、search、agent、page、routing/strategy（无 budget/observer） |
| 运行时 | QuickJS 进程内中间件 + Node 隔离子进程（provider/hooks/tools/strategy）+ 静态描述符；pi 包安装时拒绝 |
| 中间件 | `magpie.middleware`（别名 `magpie.gateway`）：onRequest/onAccount/onProvider/onEvent/onResponse、ctx.state、reject、改 model 重路由、events 过滤 |
| hooks | onRequest/onResponse/onSignIn |
| strategies/onUsage | warm Node 子进程，数据面与中间件同源 |
| 插件工具 | tools 包 → MCP；`<short>_<tool>` 命名、冲突报 `TOOL_NAME_AMBIGUOUS` |
| agent 插件 | 写其他应用配置（JSON/JSONC/YAML/TOML/ENV），逐次确认+备份+restore |
| page 插件 | 沙箱 iframe、bridge、read/options/theme/ready/openPlugin、四槽位面板、两类菜单、usage/routing 接管、page host service（Node 子进程） |
| 选项 | 服务端存储，页面/钩子/中间件共享 |
| 包生命周期 | 安装/启用/禁用/回滚/原子切换/版本固定/跟随连接（12-12 M1）、依赖安装、停用版本停选路（12-12 O1） |
| 市场 | Discover（registry + GitHub tags 并集 809）、686 tagged 可装、国内镜像、未审查标记、更新检查 |
| 统计 | 每包中间件/事件/策略/钩子计数 |

### 1.6 可观测
| 能力 | 说明 |
|---|---|
| 请求记录 | 200 条 + attempts/skips + 详情；三入口 200/429/404 各恰一条同 ID 结构化日志（12-12 M5） |
| 指标 | Prometheus `/metrics`、insights、allowances 逐时趋势、成本、额度趋势 |
| 响应式 | 请求记录页按宽度/缩放分档（≥1101 八列、901–1100 六列、≤900 卡片、≤520 两列） |

### 1.7 控制台
| 能力 | 说明 |
|---|---|
| 页面 | Overview / Providers / Models（路由组+模型目录） / Plugins（已安装+发现） / Keys / Activity |
| 主题/语言 | 深浅色、zh/en；1440/390 真实浏览器验收 |
| 契约 | OpenAPI 110 路径 / 129 操作（生成器产出） |

### 1.8 安全 / 运维
| 能力 | 说明 |
|---|---|
| 边界防护 | Host/Origin guard、DNS/IP SSRF 防护（私网显式允许、禁重定向）、凭据不入日志、单实例数据锁 |
| 迁移 | 44 个只追加迁移 + tripwire |
| 备份/恢复 | `scripts/backup.ps1` schema 44 备份/校验/恢复（12-12 M6 验证恢复后原 key/路由/凭据可用） |
| 部署 | Dockerfile + gatewayd.service（未实机验收） |
| 测试基线 | Rust 58 目标 793 通过、前端 264/34 文件、严格 Clippy、4 个回环冒烟 |

---

## 2. 对照 magpie 的差距（12-06 基准 + 12-15 更新）

状态：✅ 对齐 / 🟡 部分 / ❌ 缺失 / — 范围外

### 2.1 入口与协议
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| OpenAI Chat / Responses / Anthropic Messages | ✅ | ✅ | ✅ |
| Gemini 入口（`/v1beta` 形状） | ✅ | 无 | ❌ |
| 多协议翻译 | Chat↔Responses↔Anthropic↔Gemini | 三协议互转 | 🟡 |
| Embeddings / rerank | ✅ | 无（仅插件能力清单里有枚举） | ❌ |
| 图片/视频生成 | ✅ | 仅图片输入透传 | ❌ |
| Vertex/Bedrock 专用签名 | ✅ | 无 | ❌ |
| Claude Code discovery | ✅ | 无 | ❌ |
| Codex 标题/摘要/预测辅助 | ✅ | 无 | ❌ |
| 推理 effort 映射 / service tier | ✅ | 记录 reasoning，无 effort 映射、无 tier | 🟡 |
| 未知字段拒绝 / 已完成流不重放 | ✅ | ✅ | ✅ |

### 2.2 模型目录与元数据
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 模型清单 / models.dev 播种 | ✅ | ✅（迁移 038） | ✅ |
| 推理档位统一模型 | ✅ | 无统一模型 | 🟡 |
| 同 id 合一 / wire name | ✅ | 无 | ❌ |
| 时段价（peak/off-peak） | ✅ | 无 | 🟡 |
| 模型下架检测（410/弃用移除） | ✅ | 无 | ❌ |
| 每 provider 请求头/UA 表 | ✅ | 连接级 `chat.headers` | 🟡 |
| 每 key/账号代理 | ✅ | 仅全局网络 | ❌ |
| Provider 导入（CC Switch 等） | ✅ | 无 | ❌ |
| 决策模型 / System One | ✅ | 无 | ❌ |
| 模型可用性检测 | ✅ | `model-check`（12-12 M0） | ✅ |

### 2.3 订阅 / 账号池
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 通用 OAuth + 平台专用登录 | ✅ | ✅（设备码/密码/回调/粘贴） | ✅/🟡 |
| Claude 订阅桥 / 每日暖机 | ✅ | 无 | ❌ |
| 每 provider 多账号 | ✅ | 一个连接=一个账号（同 provider 多连接） | 🟡 |
| 账号池选择（8 种 routing + stays + 阈值 + 账号窗口） | ✅ | 6 策略（含 manual）+ 会话保持 + 冷却 + 繁忙排后；无阈值/账号窗口 | 🟡 |
| 账号暂停/恢复 | ✅ | 冷却/退避/401 失效；无手动暂停 | 🟡 |
| 账号组 | ✅ | 无（路由组=连接/模型） | ❌ |
| 额度读数/趋势/提醒 | ✅ | 包 `auth.usage` + 逐时趋势 + 到期提醒 | 🟡 |
| 账号 pin / 登录绑定 | ✅ | ✅（12-12 O2） | ✅ |

### 2.4 路由与分组
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 路由组 / 嵌套组 / 通配符成员 | ✅ | ✅（12-11） | ✅ |
| 成员快速档（magpie `Group.Fast`/`Group.Ultra`：按成员发 `service_tier` priority/ultrafast） | ✅（`groups.go` memberJSON Fast/Ultra/CanFast；`gateway-routing.md` 服务档一节；`client.js` `d.fast`/`d.ultra`） | ✅ 12-23：组保存/列表/plan/导入导出带 `tiers`（迁移 047 `route_group_member_tiers`）；chat 与 /v1/messages 两个入口按成员写 `service_tier: priority/ultrafast`；组编辑器「快速模式」逐成员下拉（标准/快速/超快） | ✅ |
| 组策略 | smart/quota-first/order/rotate/usage/pace/weight/fast/cheap | order/rotate/weighted/expiring/most_left/cheap/fast(含每第 5 个未测探测 12-23)/usage/pace/smart + manual + 插件策略 | ✅ |
| 会话亲和 | auto/session/turn/off/strict，按缓存价值 | off/session/turn/auto/strict（turn 12-23；auto 12-23 暖窗 30 分钟，轮内必保持；auto 默认档未切） | ✅ 五档齐全 |
| 组绑 key / 账号范围 | ✅ | ✅（12-12） | ✅ |
| 一轮规则（轮长/图片/推理/Agent） | 分类器 + 规则 | 规则 ✅；分类器/意图路由 ❌ | 🟡 |
| 自动组（同名模型） | ✅ | ✅（12-10，默认关） | ✅ |
| 冷却/阈值/sink | ✅ | 冷却+退避；无 90%/98% 阈值 | 🟡 |
| 额度驱动排序 | expiring + most_left + pace + smart | expiring + most_left | 🟡 |
| 策略回退说明 / plan 预览 | ✅ | ✅ | ✅ |
| 路由实时视图（live trace） | ✅ | plan 预览 + attempts/skips | 🟡 |

### 2.5 用量 / 计费 / 可观测
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 请求记录 / attempts / skips | ✅ | ✅ | ✅ |
| Token/缓存/推理计数 | 含 reasoning token | ✅ 输入/输出/缓存读/写 + reasoning token（12-22 迁移 046；OpenAI 系两个形状都读，Anthropic 无此数记 None） | ✅ |
| 成本（列表价/自定义/时段价/按账号） | ✅ | 目录价 + context_over_200k；无时段价 | 🟡 |
| 额度窗口语义（5h/周/月/pace） | ✅ | 包读数 + 逐时趋势；无窗口语义 | 🟡 |
| 输出速度 tok/s / 上下文占用 | ✅ | ✅ 两者均已补（12-22：请求记录列+详情、insights `output_tps`；模型卡「上下文占用」= 最大单次 prompt ÷ 最宽 window） | ✅ |
| 请求流/进度 | ✅ | ✅（12-22 SSE `/api/v1/requests/stream` + 活动页实时面板） | ✅ |
| 插件统计 | ✅ | ✅ | ✅ |
| OTLP 导出 | ✅ | ✅（12-22 `GATEWAY_OTLP_ENDPOINT` 开启，OTLP/HTTP JSON，`/api/v1/otlp` + 探针） | ✅ |
| CSV 导出 | ✅ | ✅（12-22 `/api/v1/requests/export.csv` + 请求记录页按钮，全部保留行） | ✅ |
| 预算/限额 | budget 插件 | 明确不做 | — |
| 上游 key 归属 | ✅ | 连接 id/账号 ref（HMAC） | 🟡 |
| 每日匿名遥测 | 有（可关） | 无（更少外发） | ✅ |

### 2.6 隐私 / 遮罩
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 请求遮罩（规则+本地模型，占位符替换与流式还原，Mask/Warn/Block，审计页） | ✅ | 无 | ❌ **最大差距** |
| 遮罩失败关闭（503） | ✅ | 无 | ❌ |
| 日志脱敏 / 凭据不入日志 | ✅ | ✅ | ✅ |

### 2.7 插件体系
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 插件类型 | 含 budget/observer | 8 类，无 budget/observer | 🟡 |
| 运行时 | Bun 单 host + pi | QuickJS + Node 隔离 host；pi 拒绝 | 🟡 |
| 中间件/钩子/策略/工具/页面/agent | ✅ | ✅（12-05~12-06 补齐） | ✅/🟡 |
| strategies 与 middleware 模块状态共享 | ✅ | 数据同源、运行时不共享 | 🟡 |
| 插件策略 seat 字段（pace / tokens） | ✅（插件策略与内置策略读同一份 seat，含 `pace`、`tokens`） | `seat.pace` / `seat.tokens` 此前恒 `null`；**12-23 补齐**：`routes.rs` 对插件策略也加载 usage 权重与 pace，`strategies.rs::seat_json` 透出 `Seat::pace` / `Seat::used_weight` | ✅ |
| MCP 工具按需加载 | ✅ | 一次列全部 | ❌ |
| 厂商自带搜索 / 搜索编排 | ✅ | search 包可显式调用；无编排 | 🟡 |
| 插件签名/发布 | 社区流程 | sha512 + commit 锁定；无签名 | 🟡 |
| 市场（registry+tags、安装/更新/回滚） | ✅ | ✅（809 并集、686 可装） | ✅ |

### 2.8 管理 / 共享 / 密钥
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 网关密钥 | 名称/模型模式/组绑定/账号绑定/MCP 开关/级别/限额/短期/OIDC | 访问密钥：标签、创建/轮换/启停/删 | 🟡 |
| 管理级别密钥 | admin local/any | 全局管理员 token | 🟡 |
| 共享网关 / 每 key 限额 | ✅ | 明确不做限额 | ❌（产品选择） |
| Remote magpie 联邦 | ✅ | 无 | ❌ |
| 路由事件流 | ✅ | 无 | ❌ |
| CSRF/Origin/Host 防护 | ✅ | ✅ | ✅ |

### 2.9 同步 / 备份 / 设置 / 桌面
| 能力 | magpie | 主项目 | 状态 |
|---|---|---|---|
| 本地备份/恢复 | 自动备份+预览/撤销 | backup.ps1 verify/restore（12-12 M6 验证） | ✅/🟡 |
| 云同步（WebDAV/S3/Azure/GitHub） | ✅ | 无 | ❌ |
| 一次性迁移新机 | ✅ | 手动（DPAPI 限制） | 🟡 |
| 镜像 | ✅ | npm/dist/GitHub 镜像、国内开关 | ✅ |
| 自更新 | ✅ | 无 | — |
| Docker | ✅ | Dockerfile（未实机验收） | 🟡 |
| 设置页（几十项） | ✅ | 仅主题/语言 | 🟡 |
| CLI / TUI / 托盘 | ✅ | 无 | — 范围外 |
| 通知/告警 | ✅ | 页面提示 | 🟡 |
| Library / Skills / Subagents / Memory / Sessions / Artifacts | ✅ | 无 | — 范围外（桌面） |

### 2.10 12 月新关掉的差距（12-07~12-12）
- 嵌套组、通配符模式成员、manual 组、一轮规则、会话保持、组级账号/Key 绑定、组复制/分享/导入、组/成员启停与排序、自动组（默认关、可开关、按供应商跳过、转我的组）—— 12-10~12-12
- 模型与分组页重做（路由组/模型目录两页、可搜索选择器、模板、`group/<name>`、`model-catalogue`）—— 12-10
- P5 真实图文验收（同一张图三入口答出 X、流式 Responses 完整、流式 usage 补记）—— 12-08
- P9 订阅整链（包账号从参考凭据续期、重启后仍可真实调用）—— 12-08
- 32 条 package 连接真实冒烟 21/32 非流式成功（修掉 6 个拦截缺陷）—— 12-07
- 包对话按 `api.npm` 选 wire、package 请求记账不再记 `cancelled 499` —— 12-07
- M0 单模型可用性检测、M1 包版本原子切换+目录原子化、M3 响应映射+流终止、M5 三入口请求日志、O1 停用版本停选路、O2 登录只绑发起连接/三入口指定账号/轮换写回、O3 三入口工具与用量 —— 12-12

### 2.11 未完成 / 已知限制（HANDOFF §4 原文）
- Linux / 容器实机未验收（本机无 Docker，WSL 未列发行版）
- 真实平台授权：`atomcode / qwenwork / trae-cn` 等只有导入登录态后的续期/调用证据，非网关发起完成的真实授权
- **Anthropic 上游的流式工具参数分片未组装**（流式下 `content_block_start` 的 `input` 为空；需非流式）
- O1 剩余：回滚目标完整预检、显式跟随/固定策略、权限差异预览、全部在途撤销
- M4/M6 剩余：通用 `AdapterKind::Sidecar` 未实现；ZIP / 跨账户迁移、Linux 备份恢复未验收
- M5 剩余：各入口全部流式、取消、原包失败场景、分布式追踪未覆盖
- 响应映射只支持第一方 OpenAI 兼容描述符的非流式文本与用量

---

## 3. 可优化点（按优先级）

### P0（正确性/阻塞）
1. **Anthropic 上游流式工具参数分片组装**（`crates/gateway-relay/src/adapters/anthropic.rs` 注释 + 台账 R5）
2. **O1 收口**：回滚目标完整预检、显式跟随/固定策略（含固定到当前活动版本）、权限差异预览、全部在途撤销
3. **M4/M6 收口**：通用 `AdapterKind::Sidecar`、ZIP/跨账户迁移、Linux 备份恢复验收
4. **M5 收口**：各入口流式/取消/原包失败/分布式追踪
5. **Linux/容器实机验收**（Dockerfile / gatewayd.service 存在但未跑过）

### P1（magpie 差距里最值钱的）
6. **请求遮罩 masking**（规则+本地模型、占位符替换与流式还原、Mask/Warn/Block、审计页、失败关闭 503）——参考最有差异化的能力，主项目完全没有
7. **路由策略补全**：`cheap`、`fast`、`usage` 已于 12-22 完成，`pace`（按剩余额度/小时到最早到期）与 `smart`（Quota first：最早到期优先、90%+ 降档）已于 12-23 完成，`turn` 亲和（轮内保持 / 用户新消息重选路）与 `auto` 亲和（暖窗 30 分钟、轮内必保持）已于 12-23 完成，`fast` 每第 5 个未测成员探测已于 12-23 完成，插件策略 seat 的 `pace`/`tokens` 透传已于 12-23 补（`routes.rs` 对插件策略也加载 usage 权重与 pace，`strategies.rs::seat_json` 输出 `Seat::pace`/`Seat::used_weight`）；剩余仅"默认策略是否改 Quota first / 默认亲和是否改 auto"（产品决策，待确认）
8. **可观测深度**：✅ 全部完成（12-22：CSV 导出、tok/s、上下文占用、reasoning token、请求流 SSE、OTLP 导出）
9. **密钥治理**：key 模型模式、组/账号绑定之外的模型白名单、短期/OIDC、admin 级别
10. **账号池语义**：账号级手动暂停/恢复、90%/98% 阈值、账号窗口模型、账号组

### P2（补齐型）
11. Gemini 入口 / embeddings / rerank（若产品要）
12. Provider 导入（CC Switch 等）、模型下架检测、每 provider 头表、每 key 代理、时段价
13. 插件 `budget`/`observer` 扩展点、MCP 工具按需加载、搜索编排（厂商自带搜索）
14. 集中设置页、通知/告警、云同步（WebDAV/S3）

### 范围外（不做，文档已写明）
桌面 shell（托盘/TUI/CLI）、90+ agent 配置改写/Profile、Library/技能/会话/记忆/Artifacts、pi 运行时、默认限流/预算（REQUIREMENTS §3）。

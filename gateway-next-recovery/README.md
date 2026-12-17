# gateway-next · recovered single-node console

本目录是独立恢复与后续开发目录。原 `gateway-next/` 源文件缺失时创建；不修改 `aigw2/`、旧数据或旧实例。

**每次改动、每个已完成的部分都记在 [CHANGELOG.md](CHANGELOG.md)**——按时间倒序，含原因、证据、剩余项。改完不记等于没改完。

**每次 UI 整改之后按 [UI-VERIFY.md](UI-VERIFY.md) 现测一遍**——那份文件记录了三类反复出错的判据（"存在"不等于"可见"、"没报重叠"不等于"没有重叠"、测量口径错了会造出假缺陷）、必测清单、以及可执行的探测工具：

```bash
node scripts/ui-audit.mjs --port 18815 --token <admin token> --width 390
# 或
powershell -File scripts/build.ps1 -Task ui-audit -AdminToken <token>
```

它检查越界、被遮挡的控件、同容器子元素重叠。工具本身必须用"注入一个已知缺陷"验证过——否则 PASS 只说明它运行过。

## 使用范围

当前目标是**个人自托管的 OpenAI-compatible 网关**（文本与图片内容、function tools、Anthropic Messages 与 OpenAI Responses 入口），不是完整多协议平台，也不是公共商业 SaaS。网关只传输工具定义、调用与结果，不执行工具、不代替客户端完成工具循环。

管理员认证：正常网关实例必须配置至少 24 字符的 `GATEWAY_ADMIN_TOKEN`；loopback 不再免认证。打开 `/app/` 先进入管理员登录页，只有 `/api/v1/health` 用 `X-Gateway-Admin` 验证成功后才挂载接入连接、插件、模型、密钥和请求记录页面。`/v1` 客户端仍使用独立 Bearer 访问密钥。预览脚本在没有环境 token 时用 `RandomNumberGenerator` 生成 32 字节随机临时 token，仅在终端打印一次，不写入项目数据、不放入命令行参数；启动子进程时临时设置进程环境中的 `GATEWAY_ADMIN_TOKEN`，退出或异常时通过 `finally` 恢复原值。

- Provider 连接的新增/编辑/启停/删除、静态模型、连接级模型声明、模型同步、最小对话测试。
- 连接绑定**实现**（第一方适配器 id 或已安装包），默认 `openai-compatible`；网关不做隐式回退，绑定的实现不存在时直接返回 503，不会改用其他适配器。
- 适配插件只做**描述符**：清单声明字段、能力与模型策略，不携带凭据，也不在本进程加载或执行插件代码。
- 上游凭据由 Vault 加密保存。Windows DPAPI；其他平台独立主密钥 + AES-256-GCM。无法解密或保存时拒绝继续，不回退明文。
- 下游访问密钥独立生成，仅创建/轮换时显示明文；数据库存摘要。
- 请求记录带 `key_id` 归属（不透明 ID，绝不含令牌），管理端与验证探针为 `null`。本版本**不做**每密钥限流或配额：单用户自托管场景用不上，请求记录已足够回答"谁用了多少"。
- `GET /api/v1/metrics` 提供 Prometheus 文本指标（管理员认证、无标签）。**部署、监控、备份恢复、升级与故障排查见 [OPERATIONS.md](OPERATIONS.md)。**
- 接入连接：`/api/v1/provider-connections*` 管理实现、凭据引用、能力、目录与钩子；旧 `sources` API 已退役并统一 410。
- 添加连接的默认入口是平台目录：选平台 → 登录或填 Key → 自动建连接。Provider ID、实现、地址、能力由目录派生，不需要手填；驱动登录会先建连接（待配置）再开登录窗，登录成功后绑定账号并同步目录。自定义端点只要协议/端点/API Key 三项。原包或手工实现走「高级」入口。每条连接可单独关闭「自动签到」，关闭后后台循环跳过、手动签到仍可用。
- 模型目录：连接级目录是 `/v1/models` 与裸模型名的唯一来源；同一模型出现在多个连接时返回 `AMBIGUOUS_MODEL`，不会自动挑一个。
- SQLite/WAL 保存配置和最近请求摘要，不记录对话原文、Cookie 或 Authorization。
- 中文/English、浅色/深色，可本地记住偏好。
- mock 明确标为演示，没有真实 token 计费数据；未知 usage 显示未知。
- agent 插件的配置文件格式：`json/jsonc`、`yaml/yml`、`toml`、`env` 都能写。TOML 走 `toml_edit`（保留注释与原有排版，对象写成自己的表，文件解析失败就一字不动）；YAML 按行编辑（替换值保留行内注释，缺的扁平键追加，新文件可建嵌套结构，已有文件里缺父级的嵌套路径会明确拒绝而不是乱写）；ENV 保留注释与 `export` 前缀。每次写入仍先预览路径、再确认、逐文件备份，`restore` 原样放回。
- 插件的 `provider.models` 钩子从所在 provider 的 models.dev 目录条目起步（导入价目时同一份数据落库），所以 `{ ...provider.models[id] }` 这种写法能继承限制、能力与成本；目录按 provider 隔离，不拿别家的同 id 条目。
- 网关中间件：声明 `magpie.middleware`（别名 `magpie.gateway`）或一个 `*.middleware.js`/`*.gateway.js` 的包，会在**网关进程内**用 QuickJS 跑（不是子进程：流式回复的逐事件钩子必须微秒级）。`onRequest` 在 Chat 与 Messages 入口都跑，可以改模型（改了重新选路）、`ctx.reject(status,message)` 拒请求；`onEvent` 与 `onResponse` 接在 **Chat 入口**（逐事件可改/可丢、非流式整包可改，`events` 导出按事件名过滤）；`onAccount` 抛 `{skip:true}` 可把某个订阅账号让过（不计冷却），`onProvider` 在每个候选发出前跑（只影响该次尝试，带 `ctx.provider` 的 id/name/account/model/origin）。`ctx.state` 在同一请求的所有事件间共享（不同请求隔离，请求结束清除）。`onEvent`/`onResponse` 在 Chat 与 Messages 两个入口都生效（Messages 侧事件按 Anthropic 名字过滤）。抛错、超时（请求 250ms、事件 50ms）或返回非对象按「不存在」处理，请求照常，并计入插件统计。语义与 `magpie.hooks` 相反：hooks 的 model/stream/tools 改了会被回滚，中间件可以改。
- 长上下文计价：models.dev 给超过 200k token 的请求单独一组价格（`context_over_200k`）时，整次请求按这组价格计，而不是只对超出部分加价。
- 插件运行统计：插件页的每个包显示自本次启动以来的钩子/选路次数、失败数、平均耗时和最后错误；重启清零，因为持久化计数会让一次重启把正在失败的包「洗白」。
- 成本按请求记一次：模型价格先取连接目录声明的 `cost`（插件 `models` 条目，US$ / 百万 token），其次 models.dev 快照（`POST /api/v1/market/prices/refresh` 手动导入，`GATEWAY_PRICE_FEED` 可指向镜像；网关不会自己联网取价）。金额在请求结束时按当时价目算完写死，重新导入不改写历史；没有价目记 `null`，概览显示金额与「多少次调用有价目」。
- 用量卡上的包自定义按钮：包在 `auth.usage` 里声明 `actions`（`{id,label,confirm?}`），控制台显示在用量卡上，点击才通过 `auth.action` 执行（`{url}` 打开供货商页面、`{message}` 显示结果）；只接受最近一次读数声明过的 id，未声明的一律 422，不会拿任意 id 去问 vendor。
- 模型页每个模型显示有效价目（`$3/$15 每百万`）与来源（目录声明 / models.dev），悬停可看缓存价与超过 200k 的分段价；没有价目就不显示，不会伪装成免费。
- 概览页按调用方归集：`X-Magpie-Agent` 相同的请求合成一行（调用数、失败数、token、金额），未带标签的请求单独一行且排在最后，数据为空时整块不显示。它只用于观察，不参与选路。
- 提示缓存计数按上游原样记录：OpenAI 系的 `prompt_tokens_details.cached_tokens` 与 Anthropic 的 `cache_read_input_tokens` / `cache_creation_input_tokens`。两类来源对“输入”的定义不同（前者含缓存、后者不含），所以记录里另存一个约定标记；概览页的命中率按真实 prompt 大小算，没人上报缓存时显示“未知”而不是 0%。

## 适配插件（描述符 + 协议 profile）

插件目录用 `--plugin-dir`（或 `GATEWAY_PLUGIN_DIR`）指定，递归查找名为 `plugin.toml` 的清单：

```toml
id = "openai-compatible"          # 小写标识符，全局唯一
version = "1.0.0"
api_version = 1                   # 必须是本网关支持的契约版本
adapter_kind = "openai_compatible"
name = { default = "OpenAI compatible", translations = { "zh-CN" = "OpenAI 兼容" } }
log_fields = ["request_id"]       # 声称的日志字段名；像凭据的名字会被拒绝

[capabilities]
chat = true
streaming = true
tool_calling = true
embeddings = false                # 只声明真正实现的传输能力
vision = false

[[auth_schema.fields]]
id = "api_key"
label = { default = "API key", translations = { "zh-CN" = "API 密钥" } }
kind = "secret"
required = false
sensitive = true
```

- 单个清单失败只跳过它自己：坏 TOML、未知契约版本、重复 ID、敏感日志字段都记录为稳定代码（`manifest_invalid_toml` / `manifest_api_version_unsupported` / `manifest_duplicate_id` …），不影响其他插件与已有连接。
- 跳过原因**不回显清单内容**，插件列表只给出清单文件名，不暴露绝对路径。
- 插件目录存在但不可读时启动失败，而不是"看起来没有插件"。
- 增删清单需要重启网关；本版本提供社区目录浏览与按精确版本安装/校验（`/api/v1/market`、`/api/v1/market/packages`）。市场包按类型执行：provider/hooks/tools/middleware 经隔离宿主（QuickJS 或 Node），agent 只写配置、page 在沙箱帧里、pi 包安装时拒绝；没有热加载、签名校验、上传或自动更新，`runnable` 如实反映宿主是否能执行。包模型的 `api.npm` 若声明 `@ai-sdk/anthropic`（Kiro 等），网关按 Anthropic Messages 形状调用 `/messages`，并把非流式回复与 SSE 翻译回 OpenAI 形状；未声明时维持 OpenAI 兼容默认。
- 发现页显示**两套目录的并集**：人工整理的 `registry.json`（约 158 条，可安装）与 GitHub 标签派生的 `tagged.json`（约 686 条）。两套有约 35 条重叠，标签页与合计行都按包名去重。
- **GitHub 标签的仓库可以安装**：直接从仓库取源码，版本锁定到具体 commit（不是分支），`manifest` 里同时记 `spec` 与 `commit`，所以回滚和更新检查有确定含义。启用时把包解压到 `<data_dir>/plugins/<id>/` 并在那里装依赖（`npm install --omit=dev --ignore-scripts`）。**生命周期脚本从不执行**——这是参考项目的既有行为（Bun 只对 `trustedDependencies` 跑 postinstall），不是额外限制。依赖装不上不算安装失败：文件在、界面显示 npm 的原话。
- 包自己声明的入口可以是 `exports`、`main`、`magpie.<hook>` 指定的文件或根目录 `index.*`；provider id 可以写在 `provider.id` 或 `auth.provider`；钩子键可以是嵌套对象或 `'chat.headers'` 这样的扁平键。这几种写法在 npm 上都有真实包在用。
- **page 类插件有沙箱容器**：`POST /api/v1/market/packages/{id}/page/open` 为一次打开签发 30 分钟随机 token；frame 从 `/pkg-page/{id}/{token}/…` 加载包内文件，CSP 为 `default-src 'none'; script-src 'self'; connect-src 'none'; frame-ancestors 'self'`，iframe `sandbox="allow-scripts"`（无 same-origin）。`_magpie/bridge.js` 由网关提供（页面无法自备）。`magpie.read(name)` 只在包声明的权限内允许：除本网关原有的 `providers`/`groups`/`requests`/`usage` 外，也接受参考项目的 `usage:summary`（today/7d/30d，返回 calls/errors/tokens/cost 与最忙的 20 个模型）与 `providers:list`；权限既可写在 `magpie.permissions`（本网关旧位置），也可写在 package.json 顶层的 `permissions`（参考项目位置）。`magpie.ready` 既是 promise（`await magpie.ready`）也是函数（`magpie.ready()`），`magpie.onTheme(fn)` 与 `magpie.theme.{dark,lang,tokens}` 均已提供；`magpie.openPlugin` 打开安装 sheet（1.5 秒限流、按下才装）；`magpie.options` 经页面会话令牌读写服务端存储，和中间件/钩子读的是同一份。页面还支持 `magpie.panels`（四槽位）、`actions`/`onAction` 与 `page.replaces`；契约见 `PLUGIN-PAGE-CONTRACT.md`。读取结果都不含凭据。**page 的 host service 已实现**：包声明 `magpie.page.service{port,option}`（或模块导出 `{server}`）时，打开页面会起一个 Node 子进程、调 `server({directory}, {…options, port})`，等它真的在回环上监听后把 frame 指向 `http://127.0.0.1:<port>/`；起不来时保留静态页面并显示该服务自己的报错。服务进程读放开、写仅限包目录、允许联网（Node `--allow-net`，不区分目标），并在网关退出后自行退出。
- agent 类插件按「逐次确认 + 备份」写其他应用的配置：先预览将修改的确切路径，确认后才写，越界路径拒绝；见 `REQUIREMENTS.md` §3。
- 仓库归档上限 64MB（解压 256MB / 4096 文件），npm tarball 仍为 8MB；`GATEWAY_GITHUB_*` 地址可被测试指向本地假服务器。
- 能力标签是描述符声明，不代表所有上游都支持该能力。本版本实际传输 OpenAI 形状的**文本与图片**消息、SSE 与 function tools，并提供 `/v1/responses` 入口；不执行工具；平台协议不支持图片时**发请求前**拒绝，不静默丢掉图片；embeddings / rerank 等其它协议转换仍不做。

### 有界的宿主字段 schema

`auth_schema` / `source_schema` 描述表单元数据，不是任意配置或凭据存储接口。当前连接写入契约仍是 `ConnectionInput` 的固定字段：`base_url`、单个 `secret`、`allow_private`、`models`（无目录接口时的声明式模型清单）等；不接受 `credentials`、`credential_map` 或任意插件 settings/config map。字段描述符不能令网关发送未实现的参数或加载插件代码。

`/api/v1/plugins` 现已返回 `name_i18n`、`description_i18n`、有效 `auth_schema` / `source_schema`、`protocol_profile`、`runnable` 和 `unavailable_reason`。表单根据字段元数据渲染，并映射到既有的 `base_url` / 单个 `secret` / `allow_private` 槽位，不新建任意配置存储。`FieldSchema.binding` 可显式填写 `base_url` / `secret` / `allow_private`；旧清单中的 `base_url` / `api_key` / `allow_private` ID 保持兼容。空 schema 使用标准字段；非空 schema 中未实现的字段不被静默忽略，而是令插件不可运行。

本阶段支持的字段绑定类型为 URL → `base_url`、敏感 Secret → `secret`、Boolean → `allow_private`。未知 binding、敏感标记错误、字段冲突会被拒绝；未实现的 runtime（trusted/sidecar）不会误走 OpenAI 转发。来源选择器仅允许可运行插件，聊天/流式/工具能力在联网前校验。`runnable` 是宿主支持状态，不等于实时模型健康检查结果。

`LocalizedText` 使用 `{ "default": "…", "translations": { "zh-CN": "…" } }`。`FieldKind` 按实际 serde 外部标签表示：`"text"` / `"url"` / `"secret"` / `"number"` / `"boolean"`，或 `{ "select": { "options": ["a", "b"] } }`，不是 `{ "type": "select", "options": […] }`。字段元数据不包含秘密值。

### 协议 profile

`[protocol_profile]` 让清单改变**怎么寻址与怎么带凭据**：

```toml
[protocol_profile]
chat_path = "v3/completions"     # 追加到源 base_url 之后
models_path = "v3/models"
auth_placement = "header"        # bearer | header | none
auth_header = "X-Api-Key"        # auth_placement = header 时必填
api_version_header = "X-Api-Version"
api_version = "2024-06-01"
```

边界（由 Rust 加载期与传输校验约束；本次文档/schema 修改不代表重新运行了后端测试）：

- **只能改路径，不能改主机**。scheme/host/port 始终来自源自己的 `base_url`；声明绝对 URL、`//host`、`..` 段、查询串或片段的清单会在加载期被拒（`manifest_invalid_descriptor`），不会注册。
- **凭据是移动而不是复制**：`auth_placement = "header"` 时请求不再附带 `Authorization`。
- **profile 不能凭空造出凭据**：源声明 `auth_kind = "none"` 时，即使 profile 写了 header 位置也不会发送任何凭据。
- 一条连接锁定一个实现；同一 Provider/站点不允许第二个不同实现（`PROVIDER_IMPLEMENTATION_CONFLICT`），不做“最后安装的赢”。旧来源的模型验证结果已随 G6 退役，不再产生新结果。
- 一个数据目录同时只允许一个 `gatewayd` 实例：第二个实例会在启动时明确失败，系统在进程退出后自动释放锁，崩溃不会留下永久标记。`Store` 本身仍支持多连接并发（测试与管理请求不受限）。
- 模型清单与对话都走同一个 profile，避免"验活绿、实际红"。旧批量验活探针已退役。

错误字段映射、分页与区域参数不在声明式 profile 的支持范围。

### 请求体字段映射

除路径外，清单还可以把网关已经理解的请求槽位改名，并注入固定常量：

```toml
[protocol_profile.request_fields]
model = "model_id"
messages = "conversation"
max_tokens = "max_output_tokens"

[protocol_profile.request_fields.fixed]
schema_version = "2"
```

- 只能映射既有槽位：`model` / `messages` / `stream` / `max_tokens` / `temperature` / `tools` / `tool_choice`。不能新增任意字段结构，也不能表达嵌套路径（`.`、`[]` 会被拒绝）。
- 字段名必须是普通 JSON key，且不得重复；`fixed` 不能覆盖已映射的字段。
- 未映射的槽位保持 OpenAI 原名。`stream` 始终显式发送（与原行为一致），可选字段缺失时不会补 `null`。
- 请求映射只改出站请求；不会改变响应校验。声明 `response_fields` 是独立的、非流式 JSON 处理方式，见下节。
- 请求与响应映射都进入描述符执行指纹；旧来源的模型验证结果不参与新连接。原包连接仍绑定精确版本与摘要，不使用这两类描述符映射。
- 无效映射在加载期被拒绝，不会注册，也不会静默丢弃。

### 非流式 JSON 响应字段映射

将本机可信的描述符通过 `--plugin-dir` 加载，把它的 `id` 用作 Provider 连接的 `first_party` / `implementation_id`。以下示例说明字段约定，不代表真实平台协议。仅支持 `adapter_kind = "openai_compatible"`、`chat = true`、非 `streaming_only`、不声明 `tool_calling` 且无 `builtin_id` 的描述符：

```toml
[protocol_profile.response_fields]
choices = "/payload/results"        # 相对响应根对象，非空数组（最多 128 项）
content = "/blocks/0/text"          # 相对每个选项，必需字符串
finish_reason = "/halt"             # 相对每个选项，必需 stop、length 或 content_filter
prompt_tokens = "/billing/received" # 相对根对象，可省略
completion_tokens = "/billing/generated"
total_tokens = "/billing/total"
```

- 路径是受限 JSON Pointer：1–8 个 `/` 分隔的非空段，最长 256 字节，只允许 ASCII 字母、数字、下划线和连字符；数字段可以选择现有数组元素。不支持通配符、表达式、任意目标字段或替换结束原因的值。
- 只用成功 HTTP 响应中的 `application/json`。标准 `error` 封装先检查；缺失/错误类型的必需字段或不支持的结束原因返回 `502 upstream_invalid_response`，不把失败装成成功。未声明、缺失或为 `null` 的用量不补零、不推算；实报零保留，实报值必须为非负整数。
- 只输出标准完成字段，不带未映射的厂商封装。Chat 保留各选项；Messages 和 Responses 继续按各自的转换规则使用首个选项。记录读取映射后的用量。未声明映射的连接保持原行为；SSE、目录和 Magpie 原包不走此映射。

## Windows 构建与预览

需要 MSVC C++ Build Tools、Rust stable（本次实际测试版本见验收记录）以及 Node 22.13+。宿主用 Node 权限模型隔离原包（只读包目录、禁子进程/写；Node 25+ 还限制网络），启动时探测 `--permission` / `--experimental-permission`；两者都没有的 Node 会拒绝执行包，而不是退回不隔离。源码声明最低 Rust 1.88，但不把 stable 构建通过当作已验证最低版本。

```powershell
# 在任意工作目录执行，脚本按自身位置定位项目
powershell -ExecutionPolicy Bypass -File <项目路径>\scripts\build.ps1 -Task verify
powershell -ExecutionPolicy Bypass -File <项目路径>\scripts\preview.ps1 -Port 8830
```

`build.ps1` 使用 vswhere 定位工具链，执行前端 typecheck/test/build、Rust fmt/test/Clippy/build。可用 `-Offline` 限制 Cargo 离线构建；首次依赖未缓存时不要指定。输出目录默认为 `%USERPROFILE%\.cache\gateway-next-recovery\target`。

预览脚本只绑定 `127.0.0.1`，数据位于本目录 `.local/data`。`--demo` 会起一个动态端口的本地 mock 并登记 `demo-local`，不访问真实第三方。按 Ctrl+C 停止。

一般构建顺序：

```sh
npm --prefix web-src ci
npm --prefix web-src run typecheck
npm --prefix web-src test
npm --prefix web-src run build
cargo build --locked -p gatewayd
```

Web 产物由编译期内嵌，并通过 `build.rs` 跟踪变化。**必须先构建前端再编译 Rust**，不能把旧二进制当作新界面。

## 添加真实接口

1. 在「接入连接」新建一条 Provider 连接：选择第一方实现或已安装原包，填写 Base URL（API 前缀，例如 `https://your-provider.example/v1`）与站点。
2. 填写 API Key，或通过连接/插件上的登录方式授权；凭据只进 Vault，接口只返回不透明引用。
3. 批准 `chat`/`models` 等能力并启用连接，然后同步模型。模型列表可读取不等于凭据一定有对话权限。
4. 为客户端创建**网关访问密钥**，客户端地址使用 `http://127.0.0.1:8830/v1`；模型可用裸名（唯一连接）或 `模型名@pc_连接ID`。

请求的访问密钥不会作为上游凭据转发。本机或内网端点必须在连接中显式允许；云元数据、链路本地等危险地址仍被拒绝。

## 旧接入源（G6 已退役）

旧 `/api/v1/sources*` 与 `/market/packages/:id/source` 现在统一返回 `410 LEGACY_SOURCES_RETIRED`。旧表、旧凭据和请求历史**保留只读**，不迁移、不自动导入、不参与选路；Providers 页的「旧接入源已退役」面板只显示计数。旧 `model@src_...`、指向旧源的别名/分组成员返回 `410 LEGACY_SOURCE_TARGET_RETIRED`，不会静默改道。旧端点检测/批量模型验证/号池轮换不再是生产路径，也不再启动对应 worker。

## API

- `/api/v1/health`、`/provider-connections`、`/plugins`、`/keys`、`/requests`、`/retirement/preview`：管理接口。
- `/api/v1/provider-connections/:id/sync`、`/models`、`/usage`、`/checkin`：连接目录与钩子。
- `POST /api/v1/provider-connections/:id/model-check`：管理员按需检测，参数仅 `{"model":"模型 ID"}`。在「接入连接 → 查看模型」点该模型的「检测」，对这条连接发送短文本请求，可能消耗上游额度。仅在收到有效非空文本时判定本次可用；拒绝、空白或超时分别显示失败或无法确认。结果不会改写模型目录或连接健康状态，不是持续健康监视。
- `/api/v1/sources*`：已退役，统一 410，仅保留历史数据；不要再集成。
- `/api/v1/chat/completions`：管理调试入口，使用管理认证。
- `/v1/models`、`/v1/chat/completions`：客户端数据入口，必须带生成的 Bearer 访问密钥。
- `/healthz`、`/readyz`：仅提供简要存活/启动就绪信息。
- `/app/`：内嵌管理界面。六个导航项：概览、接入连接、插件、模型与分组、访问密钥、请求记录。
  账号由登录产生并绑定到接入连接；「模型与分组」只放连接模型、别名与路由分组，其中 `free`
  组从连接目录自动归集带 free 的模型（或 free/charity 车道），可折叠、可增删、可排序。
  旧「上游源」页及其 `#sources` 书签落到「接入连接」。
  接入连接卡片显示绑定的账号名称/状态（只读，来自 `/api/v1/subscriptions` 的元数据），并在能力含 `checkin` 时提供「自动签到」开关。

支持文本与**图片**消息、function tools 的 OpenAI-compatible 传输契约。入口协议：`/v1/chat/completions`（OpenAI 原生透传）、`/v1/messages`（Anthropic Messages 显式转换对）与 `/v1/responses`（Responses，文本 + 工具，流式只发真实事件）；未知字段/未知块类型拒绝而非丢弃。图片只做透传与等价转换，网关不解码、不存储、不落盘。上游能力不足时**发请求前**拒绝并说明，不发出后让上游 400。具体上游协议差异走适配插件 profile。**账号池**以「一个连接 = 一个账号」表达，跨连接轮转；**默认限流预算**仍不做（产品明确不做）。工具调用是否可用取决于上游；网关不会执行函数、补发结果或自动循环。

### 把插件工具交给本机 agent（MCP）

网关自带一个 **MCP server**（Streamable HTTP，JSON-RPC 2.0 over `POST /mcp`；magpie 自己的地址 `/mcp/magpie/tools` 同样可用，复制它的配置即可），把已安装并启用的 tools 包列成 MCP 工具，工具名为 **`<短名>_<工具名>`**（`@magpie-community/tools-calc` 的短名是 `calc`，所以是 `calc_eval`；完整包名也接受，短名撞车时返回 `TOOL_NAME_AMBIGUOUS`）：

```json
{"mcpServers":{"gateway-next":{"type":"http","url":"http://127.0.0.1:8830/mcp","headers":{"Authorization":"Bearer <客户端访问密钥>"}}}}
```

支持 `initialize`、`ping`、`tools/list`、`tools/call`；单个工具的执行预算是 55 秒（与 magpie 一致）。**只有你调用 `tools/call` 时网关才执行该工具**（在隔离 Node 宿主里），它不会替模型发起工具调用。工具自身失败以 `isError: true` 的结果返回而不是 JSON-RPC 错误，调用方 agent 能看到原因并自行决定。`GET /mcp` 返回 405：本服务端没有主动推送，`Mcp-Session-Id` 也不签发（无状态）。

### 从 agent 插件配置本机应用

装了带 `magpie.agent` 的包（社区仓库里的 Kilo、Aider、Bub 等）后，「插件 → 已安装」对应行会出现**配置本机应用**：

1. **预览**（`POST /api/v1/market/packages/{id}/agent/preview`）在隔离宿主里执行该包自己的 `connect({ gateway, models })`，列出**每个目标文件、每个键**的当前值与将写入值，以及本次不写的部分（Library/launch/base）。这一步**不写任何文件**。
2. **写入**（`.../agent/apply`）必须带 `confirm: true` 和预览返回的键集合哈希；哈希不符返回 `AGENT_PREVIEW_STALE`。每个文件先备份到 `<data_dir>/backups/agent-<包>-<时间>/`，然后**逐键改在原处**（用户的其它键、键序与注释保留），并给这个应用签发一把专用访问密钥（重复写入只轮换这一把）。
3. **恢复**（`.../agent/restore`）把备份放回、删掉那把密钥；备份里原来不存在的文件会被删掉——但如果它在写入后被改过，就保留并报告，不覆盖用户的新内容。

边界：JSON/JSONC/YAML/TOML/ENV 都能改（保留注释与原有排版，TOML 用 `toml_edit`，YAML/ENV 按行编辑）；路径必须解析在用户主目录内，否则 `path_outside_home`；越界、解析失败或格式不支持一律不写。网关从不代跑这个应用，也不执行模型返回的工具调用。

平台模型清单：一部分平台（WorkBuddy 国内/国际、Qoder、豆包、DeepSeek 网页版、腾讯元宝、OrcaTerm，以及共享 `openai-compatible` 的 raccoon / WPS）**没有模型列表接口**，其目录是 `provider.toml` 里的固定清单。这些源在控制台不提供「同步模型」按钮（后端同步会如实返回 409 `STATIC_MODEL_CATALOG`），而不是反复请求一个不存在的端点。

订阅账号：支持两类**通用连接器**——通用 OAuth2（用户显式提供令牌端点与续期凭据，可自动续期、单飞、轮换）与静态凭据（已知过期，不可续期）；`/v1/messages` 与 `/v1/chat/completions` 均可挂在订阅来源上，401 时自动续期并重试一次。

### 请求钩子（`magpie.hooks`）

声明 `magpie.hooks`（或带 `*.hooks.js|mjs|ts|mts`）的包会在**每个请求**上被调用，位置在路由之前：

- `onRequest(body, ctx)` 可以返回一个对象**替换请求体**（注入系统提示、按 model-map 改名都由它完成）。模型、`stream`、工具定义与 `tool_choice` 是调用方的：钩子改了它们就**整次结果作废**（按失败处理，这一请求也不会收到 `onResponse`）。
- `onResponse(reply, ctx)` 是请求结束后的尽力通知（不含正文，只带 status/model/usage/耗时/是否流式），它不能改回复。
- `onSignIn(event, ctx)` 在**凭据被拒**时收到一次 `{provider, account, state:"signed-out"}`，同一账号在恢复成功前只通知一次；事件不含 token。

每个包一个常驻宿主（模块只加载一次，一次钩子是一次跨进程往返）；单钩子默认 1 秒、可用 `magpie.options.gatewayTimeoutMs` 在 100 ms–30 s 内调整，整条链 2–10 秒。钩子抛错、超时或返回非对象都按失败处理，请求继续用原 body。

### 调用方标签与包选项

- `X-Magpie-Agent` 与 `X-Magpie-Purpose` 会被记进请求记录（最长 64 字节，控制字符与非标签值丢弃），活动页在模型旁显示，详情里也有。它们只是标签，不参与路由。
- 包在 `package.json` 里声明的 `magpie.options` 现在有编辑入口：`GET/PUT /api/v1/market/packages/{id}/options`，界面在已安装行的「选项」抽屉里（JSON 编辑器 + 包自带的默认值）。保存的是覆盖值，清除即回到包默认；中间件、路由策略与钩子运行时读到的就是它（例如 `reserve` 的 `ceiling`）。

### 账号发现与登录态判定（magpie 兼容）

- `GET /v1/magpie/accounts`（客户端密钥）：列出可被 `X-Magpie-Account` 指定的账号，字段与 magpie 一致——`id`、`pin`（`<provider>/<id>`）、`kind`（`account`/`key`/`none`）、`label`、`on`；`user`/`plan` 本网关没有这类事实，如实为 `null`。任何 `id` 都不是凭据。
- Chat、Messages、Responses 都接受 `X-Magpie-Account`，旧头 `X-Gateway-Account` 同义。可传清单返回的 `pin` 或裸 ID；两个头同时提供时值必须一致。指定账号后只允许一个符合现有路由约束的目标：不把凭据替换进另一条连接，也不因不可用、限流或上游失败切换到其他账号。没有唯一匹配时返回 `409 ACCOUNT_PIN_UNAVAILABLE`；格式错误、重复或冲突的请求头返回 `400`。
- 客户端错误响应带 `X-Magpie-Sign-In`：凭据被拒（刷新后仍 401）为 `expired`；账号本身没问题、只是这个模型不服务/无权限（model-level 401、403）为 `kept`；网关无法判断时不带这个头。三个入口（Chat/Messages/Responses）一致。

三条获取凭据的路径：

1. **授权流程**（推荐）：`POST /api/v1/subscriptions/oauth/pkce` 走 RFC 7636
   授权码 + PKCE（提供方跳回本网关回调），或 `POST /api/v1/subscriptions/oauth/device`
   走 RFC 8628 设备码。授权完成即自动加密建号，无需手工粘贴。
2. **导入已有续期凭据**：`POST /api/v1/subscriptions` 填 token 端点 + client id
   + 续期凭据。
3. **静态凭据**：已知过期时间，不可续期。

定位必须准确：端点**全部由操作者填写**，网关不预设任何平台 connector；
**尚未验证任何具体订阅平台**，真实接入需其官方资料与真实凭据核实。
待授权状态存于进程内存（单次使用、10 分钟过期），多节点部署不共享。

模型路由：同名模型出现在多个连接时必须显式配置路由（`PUT /api/v1/routes`），网关绝不自动挑选；别名是稳定模型名，agent 不随连接 ID 变化改配置。别名可带备选链（≤8），执行时跳过**刚被冷却**的目标（限流/额度耗尽），全员冷却时仍取最早恢复的那个应答；请求内不重试，已发出的调用不改道。面板路径为「模型与分组」。

路由分组：组名可当模型名调用，`PUT /api/v1/groups` 的 `strategy` 决定成员顺序——`order`（按列出顺序，默认）、`rotate`（最久未用优先）、`weighted`（平滑加权，权重 1–1000）、`expiring`（**优先消耗快到期额度**）、`most_left`（剩余最多优先）、`manual`（固定 `picked` 指向的成员，不切换）。组还可设置 `affinity`（`off`/`session`/`strict`：同一会话是否留在答过它的成员上）、`accounts`（只在这些连接上使用）、`keys`（只允许这些访问密钥调用，也只在它们的 `/v1/models` 里出现）和 `rules`（按一轮的估算长度、是否带图、推理强度或 Agent，把指定成员排到最前）。`GET /api/v1/groups/{name}/plan` 返回网关**实际会用的顺序**（与转发共用同一个函数），逐位带 `ready/unknown/spent/cooling` 状态、厂商上报的 `load` 与 `busy`；可带 `tokens/images/effort/agent/session` 预览一轮的规则与会话保持，读取不会写入持有记录。

**插件路由策略**：装了声明 `magpie.gateway`（或带 `*.gateway.js`）的包后，`GET /api/v1/strategies` 会列出它导出的策略，组里用 `<包短名>/<策略名>` 选择（例如 `reserve/accounts-first`，来自 `@magpie-community/middleware-reserve`）。策略只负责给已过滤的成员排序：返回的不是排列、抛错或超时，都**按列出顺序**执行，并在 `plan` 的 `strategy_fallback` 里说明原因；冷却与「繁忙排后」是事实，排在策略之后无条件生效。宿主**常驻**（每个包一个隔离子进程，模块只加载一次，一次决策是一次往返，预算 2 秒），超时会杀掉宿主、下一次调用重开——所以一次挂死只损失一次调用。同一个模块里导出的 `onUsage(row)` 会收到每个已完成请求的用量行（不含提示词、正文与错误文本；按序异步送达，队列满则该行丢弃）。与 magpie 的差别留在 `health` 的 limitations 里：它在进程内用 moejs（20 ms 预算），我们跨进程，代码不进网关进程。

**模型负载与「繁忙排后」**：插件在自己的 fetch/factory 里调 `input.magpie.load(provider, {model: percent}, {account})` 上报厂商侧的繁忙程度（百分比，超过 100 表示在排队；`null` 表示未知）。上报走宿主 stderr 的独立通道，**不进入回答**；网关保留 5 分钟，超过即视为未知。设 `GATEWAY_BUSY_LOAD_PERCENT`（默认 0=关）后，负载高于它的成员排在空闲成员之后、冷却成员之前，`plan` 里能看到 `load`/`busy`。

**provider 工厂的常驻侧车**：请求仍然每请求一个隔离进程，但 provider 包的工厂另外在一个**常驻侧车**里运行一次——这样工厂自己启动的 `setInterval`（定时查询厂商负载并 `magpie.load`）能一直工作，启用时启动、停用/删除/回滚时停止、启动时对已启用的包补起。诚实说明代价：工厂运行两次（侧车里一次、请求进程里一次），因此工厂为 fetch 准备的内部状态不会跨进程共享；一条负载上报、一次心跳没问题，一个工厂级缓存不行。

额度读数来自包自带的 `auth.usage` 钩子，由后台循环每 5 分钟刷新并缓存，请求路径只读内存（不每请求启子进程）。每次读数还写一个**逐时趋势点**（迁移 031，保留 14 天），概览页据此回答两个问题：「额度在降吗」（折线）和「会不会到期作废」（`GET /api/v1/allowances` 的 `unused_before_expiry` / `expiring_soon`）。趋势只用于展示与提醒，**从不参与选路**。估算的消耗速度在样本不足或额度回升（窗口重置）时不给——宁可说「历史不足」，也不给一个会误导操作者的数字。`aside` 窗口只展示不参与排序；`credits` 窗口用满不算耗尽；钱包余额只在同一单位内可比。**额度未知既不当作 0 也不当作满**，在 `expiring` 里排在中间、在 `most_left` 里排在最前（用一次就能学到）。第一方连接若没有同 provider 的已装包，额度如实标「未知」。额度驱动排序**尚未完成真实验收**（缺真实账号读数）。

部署：Linux（systemd）/容器（Dockerfile）/备份恢复与 DPAPI 迁移限制见 [deploy/DEPLOY.md](deploy/DEPLOY.md)。

### Chat / tools 请求契约

- 顶层只接受 `model`、`messages`、`stream`、`temperature`、`max_tokens`、`tools`、`tool_choice`。前两项必填；`stream` 默认 `false`，不可为 null；`temperature` / `max_tokens` 可省略或为 null，非空值范围分别为 0–2、1–4294967295。
- `tools` 可省略，但不能为 null 或空数组。每项是 `{ "type": "function", "function": { "name": "lookup", "description": "…", "parameters": {}, "strict": true } }`；`name` 必填，后三项可省略但不可为 null。`parameters` 必须是对象，内部 provider schema 关键字完整保留；网关不把该对象当作 transport 字段白名单，也不校验它是不是完整有效的 JSON Schema。
- `tool_choice` 可省略但不可为 null，值为 `"none"` / `"auto"` / `"required"`，或 `{ "type": "function", "function": { "name": "lookup" } }`。`auto` / `required` 需要非空 `tools`，指定名称必须存在于定义中；`none` 不要求提供工具。
- 消息只接受 `role`、`content`、`name`、`tool_calls`、`tool_call_id`。`system` / `developer` / `user`，以及不带 `tool_calls` 的 `assistant`，必须有字符串 `content`（允许空字符串）。只有带非空 `tool_calls` 的 `assistant` 才能省略 `content` 或使用 null；省略、null、字符串会保持区别，不互相改写。可选 `name` 是非 null 字符串。
- `assistant.tool_calls` 每项必须含 `id`、`type: "function"`、`function: { "name": "lookup", "arguments": "{\"city\":\"北京\"}" }`。`arguments` 是不透明字符串，不是对象；网关不解析、改写或执行它。工具结果消息必须为 `role: "tool"`、字符串 `content`、非 null `tool_call_id`，不能带 `name` 或 `tool_calls`。其他角色不能带 `tool_call_id`，非 assistant 不能带 `tool_calls`；这些可选 transport 字段显式 null 均被拒绝。
- 调用 ID 在请求内唯一；工具结果必须按 ID 回答待处理调用且只能回答一次，后续非 tool 消息前必须答完。最后一条可以是尚待客户端处理的 assistant 工具调用消息。函数/消息名称仅允许 1–64 个 ASCII 字母、数字、`_`、`-`；调用 ID 为同一字符集、1–128 字符。
- 上限：256 条消息、128 个工具定义（名称唯一）、全请求最多 128 次调用；单个 parameters 对象与 arguments 字符串各 64 KiB。Rust 还校验序列化请求 2 MiB 上限，HTTP JSON 提取另有 1 MiB body 上限；字节上限与跨消息关联不能只靠 OpenAPI 结构校验代替。
- 除不透明 `parameters` 内部以外，所有上述 transport 对象严格拒绝未知属性。旧 `functions` / `function_call`、`parallel_tool_calls`、`response_format` 和内容数组不在本阶段范围。

普通 JSON 响应保持上游原始字节（包括允许的 provider 扩展）。SSE 支持工具名称/参数增量；成功结束需要 finish_reason 和上游真实 `[DONE]`。流中失败发送网关 error 帧后关闭，**不合成 `[DONE]`**；客户端断开/取消可能直接关闭。开始流之前的失败使用 HTTP JSON 错误封套。

`/api/v1/plugins` 返回已注册的描述符与被跳过的清单（后者只有文件名 + 稳定代码）。连接绑定第一方 `implementation_id` 或包版本+指纹；指向未注册实现返回 400 `PLUGIN_NOT_AVAILABLE`，请求路由阶段返回 503 同码。

## 云端边界

相同二进制可在单节点 Linux 上构建运行。包括回环在内的正常实例都必须配置至少 24 字符的 `GATEWAY_ADMIN_TOKEN`；非回环监听还应由受信任的 TLS 反向代理保护。域名通过 `--allow-host` 配置，不信任任意 Host 或转发头。

环境变量：
- `GATEWAY_DATA_DIR`：SQLite 数据目录。
- `GATEWAY_KEY_FILE`：非 Windows 独立加密主密钥路径（不可与数据库一起外传）。
- `GATEWAY_ADMIN_TOKEN`：管理 API 凭据，与客户端访问密钥不同。
- `GATEWAY_MARKET_URL`：社区插件目录 `registry.json` 地址；未配置时使用社区默认地址。
- `GATEWAY_NPM_REGISTRY`：npm 包元数据/下载源，默认 `https://registry.npmjs.org`；http 只允许 loopback。
- `GATEWAY_NPM`：装插件依赖时用的 npm 可执行文件。默认按 PATH 找，找不到再探测 `ProgramFiles/nodejs` 等常见位置（网关作为服务启动时 PATH 常常不含 Node）。`GATEWAY_GITHUB_API` / `GATEWAY_GITHUB_CODELOAD`：从 GitHub 仓库安装时用的 API 与归档地址，默认官方域名，仅供测试指向本地假服务器。
- `GATEWAY_NPM_MIRROR`：发现页「国内镜像」开关选中的 npm 源，默认 `https://registry.npmmirror.com`；开关状态存数据库（迁移 028），重启后保留。
- `GATEWAY_NPM_SEARCH_URL` / `GATEWAY_NPM_SEARCH_MIRROR`：市场下载榜的 npm search 地址；镜像开启时用后者（缺省为镜像源 `/-/v1/search`）。
- `GATEWAY_PLUGIN_DIST_URL`：社区 `dist/` 分支基址，默认社区仓库；npm 精确版本 404 时用于安装只发布到 dist 的包。http 只允许 loopback。
- `GATEWAY_PLUGIN_DIST_MIRROR`：社区 dist 的 https 镜像基址（如 `https://ghfast.top/https://raw.githubusercontent.com/magpie-community/plugins/dist/`）。关闭镜像时仅当主 dist 主机传输失败才按同路径重试；开启镜像时它成为主源、原地址作为回退。下载字节仍按索引 sha512 校验，镜像不能替换不同产物。
- `GATEWAY_MARKET_TAGGED_URL` / `GATEWAY_MARKET_TAGGED_MIRROR`：GitHub tagged 目录地址（默认社区 `dist/tagged.json`）。与 dist 包同一套顺序：镜像开启时先试镜像、再试主源；关闭时先试主源、再试镜像。两者都失败时保留上一份（内存或迁移 032 的磁盘缓存）并在响应里带 `error`，界面标注「这是本地保存的上一份」。该目录只用于发现，不提供安装；首次下载约 8 MB，之后读缓存。

Windows DPAPI 密文绑定当前用户/机器，不能直接跨机复制即用。原始凭据导出、跨机迁移、生产恢复工具尚未实现。**没有验证的容器/多节点部署不宣称已通过。**

## 回归验证

只更新 API 文档/结构契约时可独立运行，无需安装依赖或执行前端/Rust 构建：

```powershell
node <项目路径>\scripts\openapi.mjs
node <项目路径>\scripts\contracts.mjs
```

`openapi.mjs` 生成 `openapi.json`；`contracts.mjs` 用 Node assertions 核对路由/方法、认证声明、Rust 字段形状，并对文本/tools、null/省略、未知属性、插件元数据与宿主绑定执行结构正反例。它仅实现脚本中列明的 schema 子集，遇到不支持的关键字会失败，不是完整 JSON Schema 验证器，不运行后端，也不代替跨消息顺序、UTF-8 字节上限或真实上游验收。执行结果需按本次实际运行报告，不能由文档存在推断测试通过。

完整本地集成验证（需要已构建二进制）：

```powershell
node <项目路径>\scripts\integration.mjs <构建目录>\x86_64-pc-windows-msvc\debug\gatewayd.exe
```

测试自行分配回环端口和临时数据库，覆盖来源、密钥、加密落盘、重启、错误帧、取消、鉴权与脱敏；结束后仅清理自己创建的临时目录和进程。

浏览器验收由官方浏览器工具在真实控制面执行，结果与自动测试分开报告。实际浏览器缩放/DPI 若未测试会明确注明。

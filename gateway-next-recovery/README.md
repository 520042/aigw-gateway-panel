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

当前目标是**个人自托管的 OpenAI-compatible 文本 Chat 与 function tools 传输网关**，不是完整多协议平台，也不是公共商业 SaaS。网关只传输工具定义、调用与结果，不执行工具、不代替客户端完成工具循环。

管理员认证：正常网关实例必须配置至少 24 字符的 `GATEWAY_ADMIN_TOKEN`；loopback 不再免认证。打开 `/app/` 先进入管理员登录页，只有 `/api/v1/health` 用 `X-Gateway-Admin` 验证成功后才挂载来源、插件、密钥和请求记录页面。`/v1` 客户端仍使用独立 Bearer 访问密钥。预览脚本在没有环境 token 时用 `RandomNumberGenerator` 生成 32 字节随机临时 token，仅在终端打印一次，不写入项目数据、不放入命令行参数；启动子进程时临时设置进程环境中的 `GATEWAY_ADMIN_TOKEN`，退出或异常时通过 `finally` 恢复原值。

- 接入源新增/编辑/启停/删除、静态模型、模型同步、最小对话测试。
- 接入源绑定**适配插件**（`plugin_id`），默认 `openai-compatible`；网关不做隐式回退，绑定的插件不在注册表时直接返回 503，不会改用其他适配器。
- 适配插件只做**描述符**：清单声明字段、能力与模型策略，不携带凭据，也不在本进程加载或执行插件代码。
- 上游凭据由 Vault 加密保存。Windows DPAPI；其他平台独立主密钥 + AES-256-GCM。无法解密或保存时拒绝继续，不回退明文。
- 下游访问密钥独立生成，仅创建/轮换时显示明文；数据库存摘要。
- 请求记录带 `key_id` 归属（不透明 ID，绝不含令牌），管理端与验证探针为 `null`。本版本**不做**每密钥限流或配额：单用户自托管场景用不上，请求记录已足够回答"谁用了多少"。
- `GET /api/v1/metrics` 提供 Prometheus 文本指标（管理员认证、无标签）。**部署、监控、备份恢复、升级与故障排查见 [OPERATIONS.md](OPERATIONS.md)。**
- 端点检测：`POST /api/v1/sources/:id/probe` 通过上游模型列表判断端点是否可达、凭据是否有效，**不消耗对话额度、不评判具体模型**；结果写入来源健康状态。
- 模型验证：按来源＋模型逐项探测，结果分为可用/不可用/无法确定/已过期，可选自动验证。
- SQLite/WAL 保存配置和最近请求摘要，不记录对话原文、Cookie 或 Authorization。
- 中文/English、浅色/深色，可本地记住偏好。
- mock 明确标为演示，没有真实 token 计费数据；未知 usage 显示未知。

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

- 单个清单失败只跳过它自己：坏 TOML、未知契约版本、重复 ID、敏感日志字段都记录为稳定代码（`manifest_invalid_toml` / `manifest_api_version_unsupported` / `manifest_duplicate_id` …），不影响其他插件与已有接入源。
- 跳过原因**不回显清单内容**，插件列表只给出清单文件名，不暴露绝对路径。
- 插件目录存在但不可读时启动失败，而不是"看起来没有插件"。
- 增删清单需要重启网关；目前**没有**热加载、签名校验、上传或插件市场。
- 能力标签是描述符声明，不代表所有上游都支持该能力。本版本实际传输 OpenAI 形状的文本 Chat、SSE 与 function tools；不执行工具，也不提供图片、embeddings 或其他协议转换。

### 有界的宿主字段 schema

`auth_schema` / `source_schema` 描述表单元数据，不是任意配置或凭据存储接口。当前来源写入契约仍是 `SourceInput` 的固定字段：`base_url`、单个 `secret`、`allow_private` 等；本阶段不接受 `credentials`、`credential_map` 或任意插件 settings/config map。字段描述符不能令网关发送未实现的参数或加载插件代码。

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
- 更换来源绑定的插件 ID 会递增配置版本并作废旧模型验证结果。
- 同一插件 ID 的清单在重启后改变**执行语义**（路径、认证位置与头、能力、模型策略、有效字段绑定/必填/敏感）同样会作废旧验证结果；只改名称、说明、翻译、日志字段名或 TOML 排版不会。首次升级到该版本时数据库还没有记录身份，因此会保守失效一次。作废不发起任何探测或扣减每日额度，旧结果保留并显示为“已过期”，需要手动复测。
- 一个数据目录同时只允许一个 `gatewayd` 实例：第二个实例会在启动时明确失败，系统在进程退出后自动释放锁，崩溃不会留下永久标记。`Store` 本身仍支持多连接并发（测试与管理请求不受限）。
- 模型清单与对话、以及**模型验活探针**都走同一个 profile，避免"验活绿、实际红"。

未实现：响应侧字段映射、错误字段映射、分页与区域参数。请求体可以改名，但响应仍必须是 OpenAI 形状。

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
- 这只是请求准备。**响应解码与校验完全不变**：`choices` / `message` / `content` / usage / 错误封装仍按 OpenAI 结构校验，工具调用与 SSE 的真实 DONE 要求也不变。
- 映射会进入执行指纹，改动它会让依赖该插件的旧模型验证结果变为过期。
- 不支持的映射在加载期被拒绝（`manifest_invalid_descriptor`），不会注册，也不会静默丢弃。

## Windows 构建与预览

需要 MSVC C++ Build Tools、Rust stable（本次实际测试版本见验收记录）以及 Node 22.12+。源码声明最低 Rust 1.88，但不把 stable 构建通过当作已验证最低版本。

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

1. 在“接入源”新增来源，Base URL 填 API 前缀，例如 `https://your-provider.example/v1`；不要填完整 `/chat/completions`。
2. 选择 Bearer 并录入你的上游 Key；自动验证默认关闭。开启后，保存新模型/主动同步可能产生对话费用。
3. 配置模型名或同步模型。模型列表可读取不等于凭据一定有对话权限。
4. 先点**检测端点**确认可达性与凭据（不消耗对话额度），再按需测试单个模型（会产生上游费用）。
5. 为客户端创建**网关访问密钥**，客户端地址使用 `http://127.0.0.1:8830/v1`，模型使用 `模型名@来源ID`。

请求的访问密钥不会作为上游凭据转发。修改来源地址需重新填写密钥，避免把旧密钥误发给新站点。

本机或内网端点必须在来源配置中显式允许；云元数据、链路本地等危险地址仍被拒绝。自动测试只访问本地 mock。

## 端点可用性检测

与模型验证分开，解决两个不同问题：

| | 端点检测 | 模型验证 |
|---|---|---|
| 问题 | 这个地址和凭据还能用吗 | 这个模型现在能不能正常回答 |
| 请求 | 上游模型列表 | 固定短提示 + 8 tokens |
| 费用 | **不消耗对话额度** | 每个模型产生一次真实补全 |
| 结果 | 可达 / 不可达 + 错误码 + 耗时 | 可用 / 不可用 / 无法确定 / 已过期 |

端点检测覆盖 DNS、TLS、连通性、配置路径与凭据，但**不评判任何模型**。凭据无效返回 `upstream_authentication_failed`，路径错误返回 `upstream_request_rejected`，两种情况可区分。

## 模型可用性验证

- 逐来源手动开启，默认关闭；只在新建/新增模型、明确开启和主动同步后的事件中入队，不定时复测。
- 明确选择 1–20 个模型；自动每日每来源最多 40 次入队、全局最多 100 个未结束任务、并发最多 2、同来源最多 1。已停止/中断的自动任务也占本日配额，防止反复取消规避。
- 固定短提示与 8 输出 Token、30 秒超时；限制只减少消耗，不能保证免费或确定的金额。无自动重试。
- 同配置相同清单同步、重复保存、GET、页面刷新和重启不重放；修改地址/密钥后旧结果失效，单独修改不自动再测，需主动同步或手动验证。
- 可用只表示该来源＋模型在该配置下最近一次文本对话取得有效非空回答，不代表 SSE/工具/图片均支持或永远可用。网络、超时、限流、探测参数不兼容归“无法确定”。
- 批次可停止，来源停用/删除/配置变更及关闭开关会取消不再有效的任务；重启将未完成任务标为中断，不自动补跑。取消不等于不可用。
- 新旧配置、秘密和验证设置在数据库事务中一致保存；旧配置结果不会标绿新配置。一个模型可用不代表整个来源的所有模型可用。
- 客户端 `/v1/models` 仍展示已配置且启用的模型，不自动隐藏未验证模型，也不静默选择其他来源。
- `/api/v1/sources/:id/verification` GET 读取状态、POST 手动验证所选模型；`/verification/stop` POST 停止批次。手动 `/test` 返回实际 outcome 和 applied，不再无条件返回 verified。

## API

- `/api/v1/health`、`/sources`、`/plugins`、`/keys`、`/requests`：管理接口。
- `/api/v1/sources/:id/sync`、`/test`：模型发现/手动最小调用。
- `/api/v1/chat/completions`：管理调试入口，使用管理认证。
- `/v1/models`、`/v1/chat/completions`：客户端数据入口，必须带生成的 Bearer 访问密钥。
- `/healthz`、`/readyz`：仅提供简要存活/启动就绪信息。
- `/app/`：内嵌管理界面。

支持文本消息与 function tools 的有限 OpenAI-compatible 传输契约；图片/多模态、Responses、账号池、限流预算仍未实现。入口协议：`/v1/chat/completions`（OpenAI 原生透传）与 `/v1/messages`（Anthropic Messages 显式转换对，未知字段拒绝而非丢弃）；具体上游协议差异走适配插件 profile。工具调用是否可用取决于上游；网关不会执行函数、补发结果或自动循环。未知 transport 字段报错而不是悄悄丢掉，不能用能力标签宣称额外协议支持。

订阅账号：支持两类**通用连接器**——通用 OAuth2（用户显式提供令牌端点与续期凭据，可自动续期、单飞、轮换）与静态凭据（已知过期，不可续期）；`/v1/messages` 与 `/v1/chat/completions` 均可挂在订阅来源上，401 时自动续期并重试一次。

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

模型路由：同名模型出现在多个来源时必须显式配置路由（`PUT /api/v1/routes`），网关绝不自动挑选；别名是稳定模型名，agent 不随来源 ID 变化改配置。详见面板"上游源 → 模型路由"。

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

`/api/v1/plugins` 返回已注册的描述符与被跳过的清单（后者只有文件名 + 稳定代码）。`SourceInput.plugin_id` 可省略：省略时新源用内置插件、已有源保留原绑定；指向未注册插件返回 400 `PLUGIN_NOT_AVAILABLE`，请求路由阶段返回 503 同码。

## 云端边界

相同二进制可在单节点 Linux 上构建运行。包括回环在内的正常实例都必须配置至少 24 字符的 `GATEWAY_ADMIN_TOKEN`；非回环监听还应由受信任的 TLS 反向代理保护。域名通过 `--allow-host` 配置，不信任任意 Host 或转发头。

环境变量：
- `GATEWAY_DATA_DIR`：SQLite 数据目录。
- `GATEWAY_KEY_FILE`：非 Windows 独立加密主密钥路径（不可与数据库一起外传）。
- `GATEWAY_ADMIN_TOKEN`：管理 API 凭据，与客户端访问密钥不同。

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

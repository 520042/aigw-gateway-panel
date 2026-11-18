# 变更流水账

按时间**倒序**记录每一次改动。目的只有一个：后面忘了当时为什么这么改、改到哪一步、还差什么，看这里。

规则：

- 每次改动落一个条目，写清**改了什么 / 为什么 / 证据 / 剩余**。只有结论、没有依据的条目没有价值。
- 提交号、测试数量、截图路径都要能对上；对不上就写「未验证」，不写「应该没问题」。
- 只记事实与判断依据。不把「写了 manifest」写成「已接入」，不把「模拟测试通过」写成「真实验收通过」。

相关文档：`REQUIREMENTS.md`（需求权威）、`REQUIREMENTS-AUDIT-2026-11-17.md`（需求一致性）、`SOURCE-MATRIX.md`（来源矩阵）、`SOURCE-STATUS-2026-11-15.md`（接入现状）、`UI-CHECKLIST.md`（UI 验收）、`FULL-REVIEW-2026-11-17.md`（独立审查）。

---

## 2026-11-17

### 来源表单逐字段梳理：该删什么、该改什么（结论已给出，尚未实施）

**背景**：操作员问「这些字段你觉得需要吗」。截图里是「添加/编辑上游」的 9 个字段。

**核对方式**：逐个读 38 个 `plugin.toml` 的 `auth_schema` / `source_schema` / `model_policy` / `protocol_profile`，再对着后端 `sources.rs`、`lib.rs`（relay）、`pluginFields.ts` 的实现确认每个字段真正的作用，不靠观感。

**四个确定问题**：

1. **「认证方式」下拉框应当删除。**
   - 38 个来源的 `auth_placement` 已完整描述凭据怎么送（none 17 / bearer 16 / header 2 / cookie 2 / basic 1），下拉框只有 `bearer`/`none` 两态，与 schema 重复表达同一件事。
   - 它对 5 个来源会**误拦**：`placement = none` 且非适配器自持凭据时，UI 强制 `auth` 必须为 `none`，否则提交报 `pluginNoAuth`。命中来源：`kilo-gateway`、`metaso`、`opencode`、`ovh-anon`、`pollinations`。其中 `metaso` 与 `opencode` 的 secret 是 `required = false`——填了确实更好用，但表单会逼你清空。
   - 后端 `auth_kind` 字段保留不动，改为由 schema 推导（有必填 secret → `bearer`，否则 → `none`）。

2. **「允许内网地址」应当移入折叠区。**
   - 38 个 manifest 的 `source_schema` **全部只有 2 个字段**（`base_url` + `allow_private`），对每个来源都一样。
   - 它做的是**放宽 SSRF 保护**（`security::base_url` 的 `allow_private` 开关），不该与日常字段平铺，容易被顺手勾选。

3. **`allow_custom = false` 的 10 个来源不该允许手输模型 ID。**
   - 命中：`cloudcode`、`deepseek`、`devin`、`doubao`、`kiro`、`kuku`、`lobster`、`metaso`、`raccoon`、`yuanbao`。
   - 这些来源的模型名由 `model_policy.models` 固定，手输错名字后端直接 400 `PLUGIN_MODEL_NOT_ALLOWED`（`sources.rs:73`），而该错误码**前端未本地化**，会显示裸英文码。
   - 需要把 `model_policy` 加进 `PluginSummary`（当前 `plugin_summary()` 未序列化该字段），前端据此把文本框换成只读勾选清单。**这是后端改动，未做。**

4. **「已更换适配器并清空草稿密钥」这行提示应当删除。**
   - 切插件后三处说同一件事：该提示行、密钥框占位符变成「需要重新填写」、以及 `required` 属性触发的浏览器校验。

**应保留**：上游名称（唯一人类可读标识）、适配插件（38 个来源的差异全在此）、上游根地址（必填，各来源语义不同：有的填到 `/v1`，有的填根地址）、启用此上游（先配好再启用的场景真实存在）。

**顺带发现**：截图里凭据提示是「这个来源是匿名车道，不需要凭据」，但源码中该位置文案是 `credentialNotNeeded: '此来源不需要凭据'`（`zh.ts:64`）。全仓库搜不到「匿名车道」，说明**浏览器加载的是旧构建包**。`rust-embed` 编译期嵌入 `web-dist`，cargo 不监听资产变化；已为此刻过断言（`console-gating-integration.mjs` 比对 served/disk 资产哈希），本次仍需重新构建确认。

**状态**：仅结论，**一条都还没实施**。等确认后按 1→4 顺序改。

### `1523d60` 凭据控件按来源形态显示

**改了什么**：
- `web-src/src/lib/pluginFields.ts` 新增 `credentialShape()`，返回 `none | optional | cookie | json | pair | token` 六态，由显式 id 集合决定。
- `web-src/src/components/PluginFields.tsx` 重写：Cookie 段用 3 行文本框、复合 JSON 用 4 行文本框、`key:secret` 单行、匿名来源不渲染输入框只给说明、复合凭据占位符给示例结构。
- `zh.ts` / `en.ts` 补齐各形态文案；`base.css` 加 `.field-note`。

**为什么**：一个单行密码框无法表达五种凭据形态。`kiro` 需要 `{"accessToken":…,"profileArn":…}` 整段 JSON，塞进「API 密钥」单行框既看不全也像填错；`kilo-gateway` 不需要任何凭据，却显示一个禁用密码框，让人以为漏填。

**为什么用显式映射而非推断**：manifest 契约 `FieldSchema` 是 `#[serde(deny_unknown_fields)]`，没有「复合凭据」这种 kind；从 `description` 散文推断会在有人改文案时静默失效。

**过程中修掉的自身错误**：
- 第一版凭据分类凭记忆写，6 处错（把 `trae`、`wb-gateway` 当 Cookie，`qwenwork`/`raccoon` 当 JSON），读 manifest 后逐个改正。
- 匿名分支最初把整个字段换成说明，连 `source-url` 一起吞了，前端测试立刻报找不到 `source-url`。地址对所有来源必填，只有凭据字段该变形态。
- `client-relay-v2` 一度被归为 Cookie，实际是设备授权 JWT，已移出。

**证据**：前端 129 项通过；25 套件 / 340 项全绿；fmt/clippy 干净。浏览器验过六种形态。

### `ec62fe7` 表单加宽、费用警告降级

表单从 600px 加宽到 720px（`.modal-wide`），「每个所选模型会发送真实补全请求」从 `notice-warning` 黄色告警框降为普通 `.hint`。

**背景**：操作员反馈「接入源上面的内容怎么这么多，感觉好混乱」。先试过三种结构重组（折叠模型+验证、折叠验证、精简提示文案），**全部被前端测试套件拒绝**——测试断言 `source-models` 可达、`verificationCost`/`pluginHint` 全文匹配。据此判定布局本身是有意设计，改为只调宽度与视觉重量，文案一字未动，并记录了这个「测试即契约」的约束。

### `95c84cc` 上游不给 total_tokens 时显示合计

`format.ts` 新增 `usageTotal()`：`total_tokens` 缺失时用 input+output 求和。此前显示「未知」，但拆分项其实是有的。

### `205fbd0` 内置适配器在来源表单里不可达（致命）

`pluginRunnable()` 原先要求 `adapter_kind === 'openai_compatible'`，导致下拉框只有 19/39 个插件——**20 个内置 adapter 全部消失**，操作员根本无法添加客户端反代来源。改为信任宿主自己的 `runnable` 结论。

同批还修了第二个致命问题：`pluginSchemaSupported()` 对 `auth_placement = none` 的内置 adapter 要求「必须没有必填 secret」，于是所有自己管凭据的 adapter（COSY 签名、Cookie 注入、复合 JSON）全部报「当前网关无法存储此字段结构」而禁止保存。加了 `adapterOwnsCredential` 例外：内置 adapter 的 `auth_placement = none` 意思是「宿主不要加 header」，不是「不需要凭据」。

### `0189ad9` 需求一致性审计

新建 `REQUIREMENTS-AUDIT-2026-11-17.md`，对着 `REQUIREMENTS.md` 逐条核对。结论：主体方向未偏离；发现真实缺口——客户端反代来源的授权在面板上无入口，已由 `de715b6` 补上。

### `de715b6` 面板内完成客户端反代授权

新增 `PlatformLoginPanel`：列出本构建真正实现的平台、展示授权链接、设备码场景渲染短码、轮询跨失败仍继续、支持取消。

**过程中修的接口猜错**：测试最初按 `id` 和顶层 `user_code` 写，实际后端返回 `login_id` 和 `detail.user_code`，测试与前端类型同步改正。

### `131c793` `8052bac` `3bb7c38` `49bb2b7` `b343522` `4fb2ed2` `31eb8aa` `61c6da9` `f783eff` 适配器线格式修正（9 个）

对照参考项目逐个核 wire format 与请求头，修掉 18+ 处偏差。典型案例：

- `f783eff`：Trae 补齐 15 个官方客户端请求头（`x-cloudide-token`、`x-app-id` 固定 UUID、`x-ide-version 0.1.52` 等）。
- `49bb2b7`：OrcaTerm 的 input id 必须是真 UUID v4；MiMo 的 msg id 长度。
- `b343522`：Accio 的签名 query 参数、Coze 的 JSON 凭据。
- `61c6da9`：CloudCode request id 形状；Kuku thinking-level 注释。
- `4fb2ed2`：Devin 客户端头与可选 org id。

**方法**：每条都对着参考实现的最小可复现差异改，不靠推测。

---

## 2026-11-17 之前（摘要，详见 git log）

适配器层从零到 20 个内置 adapter，逐个对齐参考项目。关键节点：

- `ecc29f1` 引入内置 adapter 层与第一个平台。
- `086d0ab` `f21967d` `8a979d5` 声明式签名，与 JoyCode 参考算法交叉验证。
- `2209f5e` Cookie 放置方式，浏览器会话类上游可录入。
- `3daf7fa` `ea14917` 可复用的 preparation 请求（会话类平台）。
- `1fdb303` Kiro AWS Event Stream 二进制分帧。
- `26bb7bd` DeepSeek web PoW 链与 object-patch 流。
- `618cbf5` Kuku 三跳协议、两个一次性 id。
- `b78d96a` Qoder COSY 签名与信封 SSE。
- `4c29f8d` MonkeyCode 任务 + WebSocket ACP 流（依赖 `tokio-rustls` 只开 ring，先前因缓存无 aws_lc_rs 失败过一次，见 `6486007`）。

---

## 已知未解决（截至 2026-11-17）

来自独立审查 `FULL-REVIEW-2026-11-17.md`，均**未处理**：

| # | 问题 | 位置 |
|---|---|---|
| 1 | Anthropic 入口仍用旧 `resolve_credential()`，不走共享执行内核（revision 绑定、账号池、冷却、请求调整） | `anthropic.rs:538-583` |
| 2 | MonkeyCode WebSocket 用裸 `TcpStream::connect`，绕过 `GuardedResolver` 与地址检查 | `monkeycode.rs` |
| 3 | 聚合路径 `self.charge(text.len()).ok()` 忽略容量错误，工具调用追加未走统一上限 | `aggregate.rs:97-117` |
| 4 | MonkeyCode 自动回复 `auto-approve` 与 `cancelled:false`，等于代远端批准动作 | `monkeycode.rs` |
| 5 | 模型验证只解析 OpenAI JSON/SSE，NDJSON / EventStream adapter 可能误报失败 | `verification.rs:404-500` |
| 6 | 面板缺账号池/冷却、有序故障转移目标、重写规则编辑器；账号页混装订阅登录与反代登录 | UI |
| 7 | 登录生命周期：网络交换前无单飞；被拒的轮询仍显示 pending；取消失败会清掉 UI 的 id | `oauth.rs` / UI |
| 8 | Qoder、DeepSeek 对坏帧静默丢弃 | adapters |
| 9 | `backup.ps1:37-41` 默认路径为 `repo/data`，与预览用的 `.local/` 不一致 | `backup.ps1` |
| 10 | `contracts.mjs` 报「Mounted API paths drifted」（登录路由未进 OpenAPI），且不在构建门禁里 | CI |

**环境性未验证**：所有来源都**没有真实验收**（无账号/授权）；无 Docker、WSL 已禁用，**Linux 部署未验证**。

# magpie 插件框架与约束规则分析 —— 为什么它导入后能显示全部登录按钮

> 2026-12-01 · 依据 `magpie_docs/`（provider-plugins.md、plugin-runtime.md、magpie_providers.go、
> magpie_load.go、magpie_registry.go）与包源码逐行核对。回答用户：「为啥 magpie 导入插件后登录能直接
> 显示所有可以登录的按钮，我们的项目就不行？不是说要完全兼容吗？」

## 0. 一句话结论

**magpie 的登录按钮来自「运行插件工厂后读活的 `auth.methods`」，不是来自注册表、也不是来自文本扫描。**
注册表（registry.json）只负责**发现/安装**；一个包有几个 provider、每个 provider 有几个登录方法，是宿主
把包的**每个导出工厂**都调用一遍、从返回对象的 `auth.methods` 里读出来的。我们之前用「静态文本扫描 +
目录别名映射」近似这件事，所以漏（模板字符串标签扫不到、注册表没列的 provider 看不到）。要对齐，就必须
**真正执行工厂枚举**——这正是 magpie 的插件宿主（Bun 子进程）做的事。

## 1. magpie 的两层：发现 vs 运行

| 层 | 职责 | 数据来源 | 登录按钮？ |
|---|---|---|---|
| 注册表 registry.go | 发现/搜索/安装/更新/README；npm 镜像与 sha512 校验 | registry.json 的 `providers` 列表 | **否**（只是目录元数据） |
| 插件宿主 internal/plugin + host.js | 加载并**执行**包代码；枚举 provider 与 methods；驱动登录/续期/模型/请求 | 运行工厂返回的活对象 | **是** |

证据：`provider-plugins.md`「Plugin host: Load plugins and execute their code」。`init` 返回每个插件的
`provides`（**它的 auth hooks 命名的 id**）与 `servedBy`。`provides` 是运行出来的，不是注册表抄的。
所以 opencode-qoder-auth 导出 5 个工厂（含 QoderTeamAuthPlugin），宿主全调用 → 5 个 provider 全列出，
即使注册表 `providers` 只写 4 个。**注册表漏列不影响登录按钮**——这就是我们 8 vs magpie 全量的差距根源。

## 2. 宿主对插件的约束规则（host.js / provider-plugins.md 逐条）

### 2.1 结构与枚举
- 包导出若干**工厂函数** `(ctx) => plugin`，ctx 含 `client`。宿主对每个导出工厂调用一次。
- `plugin.auth.methods[]`：`{type:"oauth"|"api", label, labels?, placeholder?, keyless?, keyAsked?, prompts?, authorize}`。
  宿主把每个 method 变成一个登录入口（GUI/CLI）。**一个 provider 多个 method = 多个按钮**。
- `plugin.provider.id` 命名 provider；`plugin.config(config)` 填 `config.provider[id]`（name/api/models）。
- 一个 provider id 只由一个插件服务：`auths()` 按 `plugins.json` 的 `prefer` 选，未选则取列表最后一个；
  冲突两行都显示，输的那行给「Use for {name}」按钮（`POST /api/plugins/prefer`）。
- `auth.single:true` 单账号槽；`auth.import/importFrom` 文件导入；`auth.cli` 安装厂商 CLI；`auth.options` 开关。
  这些是 magpie 扩展，OpenCode 忽略。**没有 provider id 被特殊对待**。

### 2.2 登录驱动
- `authorize(inputs,{signal})` 返回 `{url, instructions, method:"auto"|"code", opened?, callback}`。
  `method:"auto"` 宿主自己轮询 `callback()`；`"code"` 才粘贴。`opened:true` 表示插件自己已开页，宿主不再开。
- `callback(code?,{signal})` 返回 `{type:"success",access,refresh,expires,accountId,uid,...}` 或 `{type:"failed",error}`。
- 取消/超时：宿主写 `abort`，`authorize/callback/apiKey` 可取消；插件 sign-in 的每个 fetch 带 signal；
  取消后写入的会话**不保存**。`authorize` 不能启动时返回 `{type:"failed",error}`，宿主报原因而非调用不存在的 callback。
- `auth.refresh(auth)` 在 lead 内续期；`signIn:"expired"` 标记账号需重登。

### 2.3 运行时隔离（Bun 子进程）
- 宿主是独立 Bun 进程（`magpie-bun`），插件代码不在 magpie 主进程跑。
- 代理：`MAGPIE_*_PROXY` 由宿主自己应用于每个 fetch 与 HTTP/2 会话；LAN 绕过；spawn 的程序拿 `HTTPS_PROXY`。
- spawn 包装：程序在 `plugin-work` 自己的文件夹跑（PWD 匹配），不在宿主目录；`opens.js` 预加载拒绝空目标打开。
- 路径插件编辑 → `checkList`/`seenStamp` 触发宿主重启；终端 on/off/add/rm/update 也被 `KeepNoticing` 感知。
- 测试需 PATH 上有 Bun，用本地 fixture；无 Bun 跳过。

## 3. 我们之前的近似与缺口

| 能力 | magpie | 我们（之前） | 缺口 |
|---|---|---|---|
| provider 列表 | 运行全部工厂 | 注册表 providers + 目录别名 | 注册表漏列的 provider 看不到 |
| methods 列表 | 读活 auth.methods | 静态扫 `type:"…"`+`label:"…"` | 模板字符串标签扫不到；prompts 结构靠手写 spec |
| 登录执行 | Bun 跑 authorize/callback | 第一方 adapter 重写协议 | Node 包无法跑原包逻辑 |

静态扫描 + 手写 spec 能覆盖「我们已接的」，但**不等于兼容**：换一个包、换一个版本，方法集变了我们就漏。

## 4. 对齐方案：运行时枚举（本次实现）

加一个 **Node sidecar 枚举模式**（`gateway-provider-host` 的 `methods` 子命令，或独立脚本），与 magpie 宿主同构：
1. 解包 `package/index.mjs`（数据解析，不执行安装脚本）。
2. 在**隔离子进程**里 import 模块，对**每个导出工厂**调用 `(stubClient)`，读 `plugin.provider.id` 与
   `plugin.auth.methods`（type/label/labels/prompts 的 key+kind+message+placeholder）。
3. 约束（对齐 §2.3，失败关闭）：
   - `fetch`/`http`/`https`/`net`/`tls`/`dgram` 全部 throw（枚举不需要网络）；
   - `child_process.spawn/exec*` throw；`fs` 读限制在包目录内、写 throw；
   - 不传任何凭据/环境变量秘密；超时 kill（默认 10s）；内存/输出上限。
4. detail 端点优先用运行时枚举结果；枚举不可用（无 Node/失败）回退静态提取，并诚实标注。
5. 前端按**包自身**的 provider×method 出按钮（运行时给全 5 个 provider，含 qoder-team），不再依赖注册表列表。

这样「导入后显示所有登录按钮」与 magpie 同构：按钮来自运行工厂，而非目录元数据。
登录**执行**仍走第一方 adapter（已接 9 方法）；Node 包的原包 fetch 执行属 G3 后续，不在本次。

## 5. 边界（诚实）

- 枚举只读结构，不发起登录、不碰网络、不存凭据；与 magpie「init 只枚举」一致。
- 无 Node 的环境回退静态提取（标注 needs_node），不假装全量。
- 真实验收仍需操作者授权；本次为机制对齐 + 模拟/真实包枚举验证。

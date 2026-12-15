# M3 运行时决策（Magpie Provider 原包）

> 2026-11-27。对应 R25 / 计划 P3-M 的第 1 项。本文是**决策与 PoC 范围**，不是兼容声明；在 PoC 与真实来源验收完成前，所有包仍 `runnable:false`。

## 1. 结论

1. **不能**把 Magpie Provider 原包放进网关主进程、无隔离 Bun/Node 或仅有“子进程边界”的环境运行。
2. 真实 Provider 包并非都“处处要文件/进程”：静态盘点后，`@magpie-community/opencode-river-auth@0.1.1` 是干净的 API Key + OpenAI 兼容样例，适合作为 M3 PoC 的第一个原包。
3. 建议运行时：**独立 worker 进程 + 内嵌 QuickJS（rquickjs）+ 宿主中介能力**。worker 只拿到包目录只读视图、一个按目的地约束的 `fetch`、以及宿主提供的 OpenCode Provider 钩子调用；没有 `process`、`env`、原始网络、外部文件或命令执行。
4. 先做**无凭据本地 fixture PoC**；PoC 通过后才谈真实 River 调用。River 的真实调用仍需 P5 的单独授权。
5. 读取本机客户端凭据、启动本机 CLI、浏览器会话类的 Provider **不在**首批能力内；不是“隔离没做好”，而是与产品硬边界冲突。

## 2. 盘点方法与范围

- 来源：社区 `registry.json` 中 `providers` 非空的 **52 个包**。
- 版本：npm `latest` 或社区 `dist/index.json` 的最新版本；实际成功扫描 **51 个**（`magpie-muse-auth` 在两处都不存在）。
- 方法：把 tarball 读入内存，只对 `.js/.mjs/.cjs/.ts` 做字符串扫描；**不执行、不解压到磁盘、不运行 npm/Bun**。
- 统计的是源码里出现的宿主能力，不是代码路径可达性；因此是“需要审计”的上界，不是“必然调用”。

### 2.1 分布

| 项目 | 数量 | 说明 |
|---|---:|---|
| 社区 Provider 包 | 52 | 目录声明 |
| npm 可取得 | 22 | M2 当前只能安装这一批 |
| 仅社区 `dist` 可取得 | 29 | M2 的 `dist` 回退未实现，当前不可安装 |
| 两处都没有 | 1 | `magpie-muse-auth` |
| 成功静态扫描 | 51 | 22 npm + 29 dist |

### 2.2 能力出现次数（51 个包）

| 能力 | 包数 |
|---|---:|
| `node:fs` / 文件读取 | 51 |
| `process.env` | 38 |
| `spawn/exec/fork` 迹象 | 32 |
| 文件写入 | 23 |
| `fetch(` | 45 |
| `WebSocket(` | 4 |
| 读取 `.npmrc` | 1 |

**初看结论**：没有任何一个包是“纯 fetch、零宿主模块”。但这不等于全部不可运行——很多包引用 `node:fs` 只是为了读自己的 `package.json`（`opencode2.mjs` 包装层统一这样做）。必须按“读的是谁的路径”区分，不能按 import 名单一票否决。

### 2.3 关键反例

`@magpie-community/opencode-river-auth@0.1.1`（dist，MIT，13,130 字节，6 个文件）：

- `package/index.mjs` 没有任何 `node:` import；只用 `fetch`、`AbortSignal.timeout`、`Date`、`Object/Set`。
- 导出唯一插件函数 `RiverPlugin`；`auth` 是 API Key，`loader` 返回 `https://api.river.ai/v1`，`provider.models` 调 River 的 `/models` 与公开定价接口。
- `opencode2.mjs` 仅 `readFileSync(new URL("./package.json", import.meta.url))`；这是包内文件，不是用户凭据。
- 该包是 OpenAI 兼容 API：真正聊天可由现有 `openai-compatible` 适配器完成，插件负责“认证 + 目录 + 元数据”，不需要把 JS 放进请求路径。

同类候选（同样只读自己的 package.json、无进程执行）：`opencode-cloudflare-workers-ai-auth`、`opencode-openai-decisions-auth`、`opencode-copilot-auth`。它们可作为 PoC 之后的第二批。

## 3. 运行时方案比较

| 方案 | 结论 | 原因 |
|---|---|---|
| A. 独立 worker + QuickJS + 宿主中介 | **推荐 PoC** | 可做 CPU/内存/墙钟上限、kill/重启、stdin/stdout 白名单；QuickJS 体积小、ESM/async 足够 River；不把代码放主进程 |
| B. 独立 worker + Node/Bun + OS 沙箱 | 备选，不作为首批 | Linux namespace/Windows job object 行为不一致；Node 权限模型对网络/密钥的约束不足；Bun 不是沙箱 |
| C. 主进程内嵌 QuickJS | 不采用 | 崩溃/内存泄漏会带走网关；无法证明崩溃隔离 |
| D. 把原包改写成 TOML/声明式 | 明确拒绝 | 违背 R25“未改源码的原包”；只能算另一种适配器，不是兼容 |
| E. 直接在主进程 `require`/`import` | 明确拒绝 | 无隔离、可读环境/文件/网络/进程 |

方案 A 的边界：

- worker 进程按“包 + 版本”启动，一个包一个进程；不共享 JS 堆。
- 只暴露：
  - `fetch(url, init)`：URL 必须匹配该包声明的目的地（例如 River 的 `api.river.ai`、`console.river.ai`），方法/重定向/大小/超时由宿主限制；
  - 只读的包目录视图（`package.json` 与包内文件），不映射用户 home、客户端配置、Vault 或环境变量；
  - 宿主回调：`getAuth()`、`provider.models(provider, {auth})` 的输入由宿主构造。
- 不暴露：`process`、`env`、`child_process`、`fs` 外部路径、`net/tls` 原始套接字、`WebSocket`、动态 `eval` 之外的宿主对象（按引擎能力再收窄）。
- 资源：CPU 中断、堆上限、请求墙钟、输出大小、启动/调用超时；超限 kill 并记录稳定错误码。
- 撤销：禁用/回滚/删除时终止 worker；不让旧 worker 继续持有密钥。

## 4. PoC 范围（第一个原包）

目标包：`@magpie-community/opencode-river-auth@0.1.1`，**未改源码**。

1. 从已安装的 `installed_packages` tarball 解出 `package/index.mjs`（只在 worker 内存/临时沙箱目录，不写入用户目录）。
2. worker 内用 QuickJS 加载 ESM，调用 `RiverPlugin()`，得到插件对象。
3. 宿主调用 `config` 钩子，确认 `cfg.provider.river` 的 `name/api/models` 与包声明一致。
4. 宿主用假 API Key 调 `auth.loader(getAuth)`，确认返回 `baseURL`/`apiKey`；密钥只存在于 worker 调用参数，不写入日志。
5. 宿主调 `provider.models(provider, {auth})`；`fetch` 被宿主重写到本地 mock（River `/models` 与定价接口），返回模型行，验证 id/limit/reasoning/modalities。
6. 负例：worker 尝试 `import "node:fs"` / `process.env` / 非白名单 `fetch` / 死循环 / 超大输出，全部拒绝或 kill，且网关主进程不受影响。
7. 不在 PoC 里调用真实 River；真实调用等 P5 授权。

PoC 通过判据：

- 原包字节未改，加载/调用成功；
- 除宿主提供的包内只读视图与白名单 `fetch` 外，无法触达文件/环境/进程/任意网络；
- 超时、内存、崩溃、撤销都有可复现证据；
- 现有网关的 source/catalogue/route 数据结构能接住插件返回的模型与 baseURL。

## 5. 明确不进入首批的包

- 引用 `node:child_process` 或尝试启动本机 CLI 的包（qoder、kiro、cursor、devin、grok 等）；
- 读取 `homedir()`、客户端 `auth.json`、IDE/桌面配置、`.npmrc` 的包；
- 需要浏览器会话、扫码、设备授权回调由插件自己接管的包；
- 需要在请求路径执行插件 JS 的包（River 这类 OpenAI 兼容车道不需要）。

这不是永久排除；如果以后要支持，必须先由用户明确授权“允许该包读取哪些本机路径/启动哪些命令”，再把这些能力做成宿主中介的可审计授权，而不是把整个 fs/process 交给插件。

## 6. 与 M2/M4 的衔接

- M2 已能安装 npm 包；但 **29 个 Provider 包只在社区 `dist`**，所以“安装”层还不完整。M3 PoC 用 River（dist）时，需要同时补 `dist/index.json` + sha512 的安装路径，或先手工放入受控 tarball 做 PoC（不得把手工路径说成产品能力）。
- M4 的 UI 已有安装/启用/回滚；PoC 通过后，新增“从已启用包创建来源 → 列模型 → 调用”，仍不恢复独立账号页。
- River 的聊天走现有 OpenAI 兼容适配器；若 PoC 只证明目录/认证，不证明“经网关调用”，M4 不能标完成。

## 7. PoC 结果（2026-11-27，临时工程，代码在 `poc/m3-runtime/`）

环境：Windows/MSVC、rquickjs 0.14、QuickJS 内嵌；River `0.1.1` 的 `package/index.mjs` 原样加载，未修改源码。

已通过：

- **tarball 输入**：从 `river.tgz` 内存解包 `package/index.mjs`（不写盘），加载与钩子成功；
- **加载与钩子**：ESM 加载成功，导出 `RiverPlugin` 可调用；`config` 返回 River 的 `name`/`api`/6 个 bootstrap 模型；`auth.loader` 返回 `baseURL=https://api.river.ai/v1` 与假 Key；`provider.models` 经宿主 mock 返回 2 个模型行（含 reasoning/limit/modalities/cost）。
- **能力缺失**：QuickJS 内 `typeof process === "undefined"`、`typeof require === "undefined"`；动态 `import("node:fs")` 被拒绝；非 `api.river.ai`/`console.river.ai` 的 fetch 被拒绝。
- **资源限制**：CPU 中断在 10,002 次检查后终止 `while(true)`；8 MiB 内存上限让 64 MiB 字符串分配失败。
- **进程隔离**：`worker` 子进程执行死循环后，父进程在 400 ms 内 kill，退出码非 0；随后启动新 worker 能重新加载并列出模型。
- **独立 host 二进制**：`crates/gateway-provider-host` 已用 JSON-lines `describe` 从 base64 tarball 返回 provider/base_url/models；恶意包 `process.exit(1)` 不能终止 host 之外的任何东西。
- **gatewayd 已接入**：`/market/packages/{id}/describe` 从 `installed_packages` BLOB 调 host；`/source` 在活动版本上创建 `openai-compatible` 来源（base_url/models 来自原包，密钥只入 Vault）；`/models` 在活动版本上运行原包 `provider.models`，只允许 provider origin 的宿主 fetch。真实 River 0.1.1 已创建来源；release/Docker 打包 host。

**没有证明**：

- `fetch` 白名单目前是 JS stub，不是 Rust 宿主的真实中介；
- tarball 仍是外部文件，尚未从网关 `installed_packages` BLOB 读取；
- 没有 Vault、来源创建、路由与真实 River 调用；
- 没有验证真实网络/TLS/重定向/大小上限；
- 还没有真实 River 调用/流式/续期，也没有市场 UI 的“同步账号模型”入口；所有包仍 `runnable:false`。

因此这是 **M3 PoC 第一门通过**，不是 M3 完成，更不是兼容声明。

## 8. 下一步

1. 把 JS `fetch` stub 换成 Rust 宿主中介：目的地白名单、方法/头/大小/超时、无重定向、DNS/私网策略；
2. 从 `installed_packages` 的 BLOB 取 tarball（PoC 已能内存解包，但入口仍是外部文件）；
3. 固定 worker stdio JSON 协议（load/models/call/stop），接入网关的启动、撤销、崩溃记录；
4. 接 River 的本地 mock 做 `目录→调用`，再接真实 River（需 P5 授权）；
5. 全部通过后才更新 M4 的“可运行/兼容”状态；任何一步失败保持 `runnable:false`。

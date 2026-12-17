# workbuddy2api-panel → magpie 插件 重构方案

- 日期：2026-12-16
- 状态：**方案待确认，尚未改任何代码**
- 源仓库：`linguo2625469/workbuddy2api-panel`（浅克隆 main @ `73a7560`，202 个文件；已停止维护）
- 目标宿主：本机 magpie `0.1.6157`（`%LOCALAPPDATA%\Programs\magpie`）
- 参考：`magpie_docs/{provider-plugins,plugin-runtime,plugin-tools,repo_README}.md`、`_refs_magpie/gateway-routing.md`、本机已装插件源码

---

## 0. 结论（先看这一页）

把「一个独立的 Go 网关 + 内嵌 Web 面板」拆解成 **1 个 magpie 插件包**（暂名 `workbuddy-panel`，Bun 宿主运行，ESM JavaScript，零 npm 依赖），由三块组成：

| 块 | magpie 落点 | 承担原项目里的什么 |
|---|---|---|
| **Provider** | `auth` / `config` / `provider.models` / `loader.fetch` / `auth.usage` / `auth.checkin` / `auth.options` / `search` 钩子 | 登录与 token 刷新、出站请求管线（提示词/脱敏/DSML/思维链/tool 配对/SSE）、模型清单、积分余额、每日签到、联网搜索 |
| **Tasks** | `tool` 钩子 + 后台服务定时器（独立进程，参考 `magpie-workbuddy-plus`） | 成长任务 17 项、连登兑换+抽奖、猫猫旅行、活跃上报、保活、夜猫子、限时补偿、任务扫描/补领队列 |
| **Panel** | `package.json` 的 `magpie.page`（沙箱静态页）+ `page/data.js` 快照 + `magpie.options` 请求通道 | 原 7 个视图：账号池 / 用量 / 积分构成 / 任务中心 / 模型 / 配置 / 日志 |

**不搬**（交给 magpie 网关原生能力）：HTTP 服务与 `/v1/*` 路由、Bearer 鉴权、`config.json`、账号池调度（`internal/pool` 大部分）、本地用量与请求日志（`internal/usage`、`reqlog`）、Redis 镜像、独立 CLI 二进制、`/status`、`/healthz`。

**推荐路线**：方案 A（单包：Provider + Tasks + Panel）。备选方案 B（双包，面板独立成本地服务）与方案 C（伴侣插件，不接管 provider）见 §3.2。

**分 6 个阶段 M0–M5，粗估 9–18 人日**（不含发布审核）；每阶段独立可验收、可回滚。

**需要你拍板的 5 件事**见 §10。

---

## 1. 源项目盘点（要重构什么）

### 1.1 代码规模（非测试）

| 包 | 行数 | 职责 |
|---|---:|---|
| `internal/upstream` | 10,291 | 上游 HTTP/SSE/改写管线/模型/积分/签到/任务/桌面指纹事件链 |
| `internal/panel`（Go） | 4,016 | 面板 API 40+ 端点；其中任务引擎 `autotask/taskcenter/tasks/tasksweep` 2,212 行 |
| `internal/pool` | 3,705 | 账号池：选号/冷却/熔断/降级/租约/策略/粘性/持久化 |
| `internal/server` | 3,029 | `/v1/chat/completions`、`/v1/models`、`/v1/search/messages`、`/status`、`/healthz`、日志 |
| `cmd`（server/login/signin/credit/trial） | 2,266 | 启动装配、配置、CLI 工具 |
| `internal/scheduler` | 1,458 | 定时任务（签到/旅行/活跃/保活/夜猫子/成长/补偿/余额刷新/任务扫描） |
| `internal/session` | 750 | conversation_id / request_id 生成、会话粘性路由 |
| `internal/usage` `reqlog` `credithist` `livecfg` `redisstore` `prompt` `logfmt` `httpauth` `auth` | 2,795 | 用量/请求日志/积分历史/热配置/Redis/提示词/日志格式/鉴权/凭据 |
| `internal/panel` 前端（`app.js` 3,437 + `index.html` 1,381 + `mobile.js` 229） | 5,047 | 7 视图单页（明暗主题 + 手机端） |
| 测试（`*_test.go`） | 26,489 | 26k 行行为约束，是重构的 golden 来源 |
| **合计（非测试 Go）** | **28,310** | |

### 1.2 对外端点与重构归属

| 原端点 | 说明 | 重构后归属 |
|---|---|---|
| `POST /v1/chat/completions` | OpenAI 兼容补全（流式/非流式） | magpie 网关 + 插件 `loader.fetch` |
| `GET /v1/models` | 模型列表（含 efforts/倍率/上限） | 插件 `provider.models` 钩子 → magpie 模型目录 |
| `POST /v1/search/messages` | 联网搜索（Anthropic Messages 兼容） | 插件 `search` 钩子（可加 `tool`） |
| `GET /status`、`GET /healthz` | 账号状态 / 探活 | **丢弃**（magpie 自带账号与健康状态） |
| `/panel/*`、`/panel/api/*`（40+） | 面板与运维 API | 插件 `magpie.page` + 快照 + 动作通道 |

### 1.3 能力清单（按主题）

| 主题 | 原项目能力 |
|---|---|
| 登录/凭据 | 设备授权 OAuth（`auth/state?platform=CLI` → 轮询 `auth/token` → `login/account`）、CN/国际两域、企业账号（`X-Enterprise-Id`/`X-Tenant-Id`）、token 提前刷新、`X-Device-Token` 设备头 |
| 请求管线 | 强制 `stream:true`、`max_completion_tokens→max_tokens`、`stream_options`、`tool_choice/role/image_url` 归一、tool 配对修复（合并/重排/清孤儿）、DeepSeek 思维链注入、`reasoning_effort` 档位降级、`reasoning_content` 回填、指纹脱敏（含裸 `11128` 改写）、系统提示词三模式（custom/append/passthrough）+ 拦截降级重试、DSML 原生工具调用标记还原（流式+非流式）、SSE 白名单重建、非流式本地聚合 |
| 错误语义 | `Classify`：402 余额→硬冷却到次日 04:00；429 软冷却指数退避；`code=6004` 模型级限流冷却到上游重置时间；12153 连续 3 次才禁用；404 固定 60s；5xx 熔断；11101 与内容拦截不罚号 |
| 账号池 | 积分/闲置加权随机、快过期 ×3、成本分层、防惊群、在途租约（单号 3 / 全局 2）、熔断、降级、credit_floor、暂停/禁用/复活、三种策略、会话粘性（TTL 30m）、CN/国际分池、状态落盘 + Upstash 镜像 |
| 模型 | 动态清单（`/v3/config`、企业、国际）、efforts/默认档、上下文/输出上限、倍率、隐藏名单、`cn:`/`global:` 前缀路由、模型探测脚本 |
| 积分/签到/任务 | 余额与积分包/到期桶、签到（9/21 点）、活跃上报（10 点）、猫猫旅行（9/21 点）、token 保活（22 点）、夜猫子（23 点）、成长任务 17/18、连登兑换+抽奖、限时补偿查询→领取、开学季（已结束，存档）、任务中心扫描/队列/补领、积分历史 |
| 面板 | 7 视图：账号池 / 用量 / 积分构成 / 任务中心 / 模型 / 配置（热生效）/ 日志（含来源 IP·UA、时间区间、频道） |
| 可观测/运维 | 每请求一行日志（TTFB/速率/uid）、`X-Request-Id`、请求指标与脱敏 JSONL 归档、积分历史、配置热更新、首启自动生成配置 |

---

## 2. magpie 插件模型（可用的落点）

| 扩展点 | 契约要点（来自 `magpie_docs`） | 本项目怎么用 |
|---|---|---|
| Provider 插件 `auth` | `methods`（oauth/api）、`loader(getAuth, provider)` 返回 `{baseURL, apiKey, headers, fetch}`、`usage`、`checkin`、`refresh`、`options`（布尔开关）、`calls` | 登录、请求转发与改写、积分卡、签到、插件开关 |
| `config` 钩子 | 声明 `config.provider[id] = { name, npm, api, models }`；`npm` 指定 AI SDK 协议包 | 声明 `workbuddy`（CN）/ `workbuddy-ai`（国际）两个 provider |
| `provider.models` 钩子 | `(provider, { auth })` 返回动态模型清单 | 模型清单 + efforts/上限/倍率/free |
| `tool` 钩子 | OpenCode `tool`：`{description, args, execute}`，55s 超时，MCP 暴露为 `<插件短名>_<tool>` | 给 agent 的任务/状态/运维工具 |
| `search` 钩子 | `search: {<id>: {name, execute({query,count,key,url}, ctx)}}`，vendor id `<短名>:<id>` | 联网搜索 `/agenttool/v1/search` |
| `magpie.page` | 沙箱 iframe（`connect-src 'none'`、禁内联脚本），只经 `_magpie/bridge.js`：`magpie.ready`、`magpie.read(name, params)`（受 `permissions` 白名单）、`magpie.options.get/set`（≤1 次/秒）、`magpie.theme` | 面板页 |
| `magpie.options`（包选项） | `plugins.json` 的 options，`POST /api/plugins/options` 写入并**重启宿主**；`input.directory` 是 magpie 设置目录；`MAGPIE_ADDR` 是网关地址 | 配置项 + 页面动作通道（`options.request`） |
| `input.magpie.*` | `option/options`（读 `auth.options`）、`usage(provider, {...})`（上报自发自用请求）、`load(provider, {...})`（模型负载）、`account(provider)` | 读开关、上报定时任务用量、负载 |
| magpie 网关原生 | 多账号、失败切换（`fallback.go`）、账号 rest/冷却、会话亲和（`affinity.json`，模式 auto/session/turn/off/strict）、并发/账号并发设置、smart/weight/usage/pace 路由策略、用量账本 `usage.jsonl`、请求日志、签到循环（`auth.checkin`，北京时间每天一次、首次启动后 2 分钟起每 30 分钟查）、积分卡（`auth.usage`） | 替代原项目的 `internal/pool`、`internal/usage`、`internal/reqlog`、`internal/scheduler` 的签到/余额部分 |

**硬约束（决定架构的几条）**：

1. **同一 provider id 只由一个插件服务**：两个插件都声明 `workbuddy` 的 `auth` 钩子时，取 `plugins.json` 的 `prefer`（Plugins 页 "Use for workbuddy"）；不选则取列表最后一个。账号存在 `plugin-auth.json`，**按 provider id 键**（本机实测：`workbuddy`、`workbuddy#bxd32s` 等 4 个后缀账号、`workbuddy-ai`），换插件不丢账号，但 auth 记录字段必须兼容（`type: oauth`、`access/refresh/expires/accountId/uid/domain/...`）。
2. **一个包的 `main` 不能同时是插件函数和 page host part**：插件函数形态（`export const Plugin = async (input, options) => ({...})`）与 `export default {id, server}`（page 本地服务）二选一。伴侣插件的既有做法是：`main` 导出插件函数 + `magpie.page` 静态页读 `page/data.js` 快照 + 按钮经 `magpie.options.set({request})` 触发（每次动作宿主重启一次）。
3. **改 options 会重启插件宿主**：宿主内的定时器/长任务会被打断。社区 `magpie-workbuddy-plus`/`magpie-workbuddy-tasks` 的解法是另起一个 detached 守护进程（`server.mjs`/`daemon.mjs`，127.0.0.1 端口 + 单例锁），插件函数只做转发；Windows 上还要绕开 magpie 的 Job Object（用 `Win32_Process.Create` 启动）。
4. **页面沙箱无网络**：原面板 `fetch('/panel/api/*')` 全部不可用，必须改成「快照读 + options 动作 + 回执」。

---

## 3. 目标架构

### 3.1 总览

```
                       ┌──────────────────── magpie 主进程 ────────────────────┐
  agent (Codex/Claude  │  /v1/* 网关：key 鉴权、协议转换、模型解析、路由/亲和/    │
  Code/OpenCode ...) ──▶│  失败切换、并发、用量账本、请求日志                     │
                       └───────────────┬──────────────────────────────────────┘
                                       │ 选定账号后调用 provider 插件
                       ┌───────────────▼──────────────────────────────────────┐
                       │ workbuddy-panel 插件（Bun 宿主，index.mjs）           │
                       │  auth: methods / refresh / loader.fetch / usage /     │
                       │        checkin / options                              │
                       │  config + provider.models  → workbuddy / workbuddy-ai │
                       │  search  → /agenttool/v1/search                       │
                       │  tool    → 转发到后台服务                              │
                       └───────┬───────────────────────────┬──────────────────┘
                               │ fetch 管线                 │ HTTP 127.0.0.1
                 ┌─────────────▼─────────────┐   ┌─────────▼─────────────────────────┐
                 │ lib/upstream/*（同进程）    │   │ 后台服务 daemon（detached 单例）     │
                 │ 头族/改写/脱敏/DSML/思维链/  │   │  定时器：签到补位/旅行/活跃/保活/     │
                 │ SSE/聚合/模型/积分/错误分类  │   │          夜猫子/成长/补偿/余额采样    │
                 └─────────────┬─────────────┘   │  任务引擎：17 动作 + 队列 + 补领      │
                               │                 │  面板快照：写 page/data.js           │
                               ▼                 │  本地 API：/api/*（工具与插件函数调用）│
                    WorkBuddy 上游（cn / global） └─────────┬─────────────────────────┘
                                                           │ 写 page/data.js
                       ┌───────────────────────────────────▼──────────────────┐
                       │ magpie.page（沙箱页 page/index.html + app.js）         │
                       │  7 视图；读 data.js 快照 + magpie.read(usage:*)        │
                       │  动作：magpie.options.set({request}) → 宿主重启→插件→daemon│
                       └──────────────────────────────────────────────────────┘
```

### 3.2 方案对比

| 维度 | **A 单包（推荐）** | B 双包（provider 包 + page 包） | C 伴侣插件（不接管 provider） |
|---|---|---|---|
| 包 | `workbuddy-panel` 一个 | `opencode-workbuddy2api-auth` + `page-workbuddy-panel` | `workbuddy-panel`（无 auth 钩子） |
| provider id | 接管 `workbuddy` / `workbuddy-ai`（与社区插件二选一，用户点 "Use for workbuddy"） | 同 A | 沿用社区 `opencode-workbuddy-auth` |
| 请求管线（DSML/prompt/脱敏/思维链/tool 配对） | ✅ 全在插件 fetch | ✅ 同 A | ❌ 无处落点，只能丢或提 PR 给社区插件 |
| 面板交互 | 快照 + options 动作（每次动作宿主重启一次，约 1 秒级；进度靠 daemon 定时重写 data.js） | ✅ 页面直连本地 HTTP 服务（原 `/panel/api/*` 几乎原样保留） | 同 A |
| 登录/刷新/模型/积分/签到 | 需自己复刻（可对照社区插件行为） | 同 A | 社区插件负责，零重复 |
| 维护成本 | 中（一个包，与社区插件同渠道竞争） | 高（两包两套生命周期 + 发布） | 低 |
| 保真度（对原项目） | 高 | 最高 | 低（只剩运维面板/任务） |
| 与已装插件重叠 | 与 `opencode-workbuddy-auth`、`wbkit`、`magpie-workbuddy-plus`、`magpie-workbuddy-tasks` 功能重叠 | 同 A | 与 `wbkit`/`plus`/`tasks` 高度重叠 |

**推荐 A**：唯一能完整承载「项目 = 网关 + 面板」的形态；B 的面板体验优势可以用 daemon 快照弥补；C 无法承载请求管线，等于只搬了面板。

### 3.3 目标包结构

```
workbuddy-panel/                     # 新目录（独立 npm 包，MIT）
├── package.json                     # name: magpie-workbuddy-panel（暂定）; main: ./index.mjs; type: module
│                                    # magpie: { icon, compactInstalledRow, page:{title,titles,file,icon},
│                                    #           permissions:["usage:summary","providers:list"], options:{...} }
├── index.mjs                        # 插件函数：auth / config / provider.models / search / tool
├── lib/
│   ├── state.mjs                    # 状态文件原子读写（目录：input.directory 或 %LOCALAPPDATA%/magpie/workbuddy-panel）
│   ├── accounts.mjs                 # 只读 plugin-auth.json（workbuddy / workbuddy#xxx / workbuddy-ai）
│   ├── upstream/
│   │   ├── client.mjs               # 上游 HTTP、CN/global base、错误分类 Classify、刷新、ChatStream
│   │   ├── headers.mjs              # UA 三段式、X-IDE-* 归因、X-Device-Token、企业头、Origin/Referer
│   │   ├── payload.mjs              # 出站改写（§5.2 的 10 步）
│   │   ├── sanitize.mjs             # 指纹脱敏（模板句改写 + x-anthropic-billing-header 剥离 + 11128）
│   │   ├── dsml.mjs                 # DSML 标记还原状态机（流式/非流式，两级判定）
│   │   ├── thinking.mjs             # DeepSeek 思维链注入、reasoning_content 回填、effort 降级
│   │   ├── toolpair.mjs             # tool 配对修复（合并相邻 tool_calls / repack / 清孤儿）
│   │   ├── sse.mjs                  # SSE 帧白名单重建、非流式聚合
│   │   ├── models.mjs               # v3 config / 企业 / 国际模型清单、efforts、上下文、倍率
│   │   ├── credits.mjs              # 积分包/到期桶/企业 meter（UserResource*）
│   │   ├── search.mjs               # /agenttool/v1/search
│   │   └── errors.mjs               # 错误分类表 + 状态码映射
│   ├── tasks/
│   │   ├── engine.mjs               # 成长任务 17 动作（autotask.go 移植）
│   │   ├── desktop.mjs              # 桌面指纹事件链（desktop.go）
│   │   ├── streak.mjs               # 连登兑换/抽奖/补签
│   │   ├── travel.mjs               # 猫猫旅行（领养/派出/领奖）
│   │   ├── blackcat.mjs             # 夜猫子
│   │   ├── activity.mjs             # 活跃上报（chat_request_send）
│   │   ├── compensation.mjs         # 限时补偿：先查 compensation-status 再领
│   │   ├── school.mjs               # 开学季（已结束，存档不调度）
│   │   ├── queue.mjs                # 任务中心：扫描/排队/并发/状态
│   │   └── sweep.mjs                # 任务扫描与补领
│   ├── schedule.mjs                 # 北京时间小时表 + 定时器（在 daemon 内跑）
│   ├── daemon.mjs                   # 后台服务入口（detached、单例锁、端口 127.0.0.1）
│   ├── server.mjs                   # daemon 的本地 HTTP API（工具/插件函数/面板动作用）
│   ├── tools.mjs                    # MCP 工具定义（转发 daemon）
│   └── page/
│       ├── snapshot.mjs             # 生成 page/data.js（账号/积分/队列/模型/日志环/配置）
│       └── actions.mjs              # options.request 动作路由（对应原 /panel/api/*）
├── page/                            # magpie.page 沙箱页
│   ├── index.html                   # 7 视图骨架（原 index.html 拆 CSS 后）
│   ├── app.js                       # 视图逻辑（原 app.js 3,437 行改造）
│   ├── app.css / mobile.css / mobile.js
│   ├── bootstrap.js                 # 读 data.js 快照（?t= 防缓存）
│   ├── icon.svg
│   └── data.js                      # 运行时生成，不入库
└── test/
    ├── fixtures/                    # 从 Go 测试导出的 golden 向量
    └── *.test.mjs                   # node --test
```

**行数粗估**：`lib/` 约 7–9k 行 JS；`page/` 约 5k 行（原前端改造）；`test/` 约 2–3k 行。

### 3.4 运行形态与状态文件

| 项 | 位置 / 说明 |
|---|---|
| 账号凭据 | magpie 的 `plugin-auth.json`（按 provider id 键，多账号 `#后缀`）；插件只经 `client.auth` 写，任务/面板侧只读 |
| 插件状态 | `input.directory/workbuddy-panel/`（或 `%LOCALAPPDATA%/magpie/workbuddy-panel/`）：`state.json`（任务/队列/冷却/积分历史）、`logs.jsonl`（日志环）、`daemon.json`（端口/pid/锁） |
| 面板快照 | `page/data.js`，由 daemon 在启动、定时（如 30s）、每次动作完成后重写 |
| 宿主重启 | 改 options（含页面动作）会重启插件宿主；daemon 独立进程不受影响（参考 `magpie-workbuddy-plus` 的 `handoff`/回执机制） |

---

## 4. 模块级映射

| 源码 | 行数 | 职责 | magpie 落点 | 处置 |
|---|---:|---|---|---|
| `cmd/server/{main,config,wiring}.go` | ~1,300 | 启动、`config.json`、环境变量、装配 | 无（magpie 进程）；配置→包选项 `magpie.options` + `auth.options` | **丢弃** |
| `internal/httpauth` | 43 | Bearer 常量时间比较 | magpie 网关 key 鉴权 | **丢弃** |
| `internal/server/handler.go` | 1,655 | `/v1/chat/completions`、`/v1/models`、轮转重试、降级、非流式聚合 | magpie 网关 + 插件 `loader.fetch` | **拆解移植**：路由/鉴权丢；fetch 保留改写/降级/聚合 |
| `internal/server/{messages,search}.go` | ~500 | `/v1/search/messages` | 插件 `search` 钩子 | **改写移植** |
| `internal/server/{resolve_model,degrade,backoff,wafip,logging}.go` | ~1,000 | 模型前缀、降级状态、退避、WAF IP 门、日志 | fetch 内 / magpie 网关 / 丢弃 | **部分移植** |
| `internal/upstream/client.go` | 2,497 | 上游 HTTP、`Classify`、刷新、`ChatStream`、模型抓取、积分、签到 | `auth` 钩子（loader/usage/checkin/refresh）+ fetch | **移植** |
| `internal/upstream/sse.go` | 892 | SSE 白名单重建 | fetch 响应层 | **移植** |
| `internal/upstream/{payload,sanitize,dsml,thinking,tool_pairing,truncation}.go` | ~1,700 | 出站改写/脱敏/DSML/思维链/tool 配对 | fetch 请求/响应转换 | **全量移植** |
| `internal/upstream/{headers,desktop,device_token,profile,global_register}.go` | ~1,700 | 头族/UA/设备 token/桌面事件链/资料/国际站注册 | fetch 头构造 + 任务引擎 + 面板动作 | **移植** |
| `internal/upstream/{model_catalog,global_models,modelsdev,effort_catalog,context_catalog}.go` | ~1,500 | 模型清单、efforts、上下文/输出上限 | `provider.models` + `config` 钩子 | **移植** |
| `internal/upstream/{tasks,streak,travel,blackcat,report,school,compensation,trial,usage,search}.go` | ~2,000 | 任务/连登/旅行/夜猫子/上报/开学季/补偿/试用/积分/搜索 | 任务引擎（daemon）+ `auth.checkin`/`auth.usage` + `tool` | **移植** |
| `internal/pool/*` | 3,705 | 选号/冷却/熔断/降级/租约/策略/粘性/持久化 | magpie 网关原生（路由/亲和/失败切换/rest/并发） | **大部分丢弃**（见 §5.3） |
| `internal/session/*` | 750 | conversation_id/request_id 生成、粘性路由 | fetch 生成会话 ID；粘性→magpie Affinity | **部分移植** |
| `internal/scheduler/*` | 1,458 | 签到/旅行/活跃/保活/夜猫子/成长/补偿/余额刷新/任务扫描 | daemon 定时器 | **移植** |
| `internal/panel/{autotask,taskcenter,tasks,tasksweep}.go` | 2,212 | 成长任务动作、任务中心队列、补领 | 任务引擎（daemon） | **移植** |
| `internal/panel/{panel,config,login,import,index,ring}.go` | 1,804 | 面板 API、登录流程、导入、日志环 | 面板动作层（actions.mjs）+ 登录→`auth.methods` | **重写移植** |
| `internal/panel/{index.html,app.js,mobile.js}` | 5,047 | 7 视图前端 | `page/` 沙箱页 | **移植改造** |
| `internal/usage`、`internal/reqlog` | 1,445 | 用量统计、请求指标与 JSONL 归档 | magpie 用量账本 + 请求日志；面板读 `usage:summary`/`usage:day` | **丢弃**（可选保留日志环） |
| `internal/credithist` | 196 | 积分历史 | daemon 采样快照（`state.json`） | **保留（简化）** |
| `internal/livecfg`、`internal/redisstore` | 347 | 热配置、Upstash 镜像 | 包选项 / 丢弃 | **丢弃** |
| `internal/prompt` + `defaultprompt.md` | 153 | 提示词体系 | fetch 管线 + 插件选项 | **移植** |
| `internal/auth` | 445 | 凭据解析/原子写回 | 由 magpie `plugin-auth.json` + `client.auth` 替代 | **丢弃**（格式兼容见 §5.1） |
| `cmd/{login,signin,credit,trial}` | ~1,000 | CLI 工具 | `auth.methods` + `tool` + magpie CLI | **丢弃** |
| `scripts/*.py` | — | probe_active / probe_max_tokens / task_* | 面板「模型探测」动作（可选） | **可选** |

---

## 5. 关键机制重构细节

### 5.1 登录与凭据

| 原实现 | 重构 |
|---|---|
| 面板 `login/start` → `authUrl+state`；`login/poll` 每 3s；完成后落盘 `auths/workbuddy-<uid>.json` | `auth.methods` 的 `oauth`：`authorize` 调 `POST {base}/v2/plugin/auth/state?platform=CLI` 取 URL，返回 `{url, instructions, method:"code"/"auto", callback}`；callback 内轮询 `GET {base}/v2/plugin/auth/token?state=`（1s，上限 5 分钟），成功后 `GET /v2/plugin/login/account?state=` 取 uid/nickname/enterprise，`client.auth.set(provider, {...})` 保存 |
| 两域：CN `https://copilot.tencent.com`、global `https://www.workbuddy.ai` | 两个 provider id：`workbuddy` / `workbuddy-ai`，各自对应一套登录端点 |
| 刷新：`/v2/plugin/auth/token/refresh`，提前 10 分钟 | `auth.refresh`（`refreshLead` 5 分钟）+ 请求前检查，写回同一 auth 记录；刷新失败不标记账号 |
| 账号记录字段 | 必须兼容现有 `plugin-auth.json` 记录（`type:"oauth"`, `access`, `refresh`, `expires`, `accountId`, `uid`, `domain`, `refreshExpiresAt`, `tokenType`…），保证已登录的 `workbuddy`/`workbuddy#xxx`/`workbuddy-ai` 账号换插件后仍可用 |
| 导入（`import/cockpit`）与 API Key | 保留为第二个/第三个 method（`type:"api"`，`X-API-Key` + `Authorization: Bearer` + `X-User-Id: anonymous_<后8位>`） |

### 5.2 请求管线（`loader.fetch` 内）

```
AI SDK 已构造好请求体（chat/completions 或 messages）
  ├─ 1. 提示词模式：custom（替换 system/developer 为自有提示词）/ append（追加一条）/ passthrough
  ├─ 2. 出站改写 payload.mjs：
  │     stream:true → max_completion_tokens→max_tokens → 补 stream_options.include_usage
  │     → tool_choice/role/image_url 归一 → dropReasoningContentParts
  │     → tool 配对三步（合并相邻 tool_calls → repack → 清孤儿）
  │     → injectThinking + effort 档位降级 → backfillReasoningContent
  │     → sanitizeMessages（指纹脱敏，含裸 11128→11-128）
  ├─ 3. 头族：UA 三段式、X-IDE-* 归因、X-Device-Token、企业头、Origin/Referer
  ├─ 4. POST 上游（cn/global base 由 provider 决定；企业域按 auth.domain）
  └─ 5. 响应：
        SSE 白名单重建 → DSML 还原状态机（流式逐帧 / 非流式先聚合）
        → 非流式：聚合为单个 JSON 响应；流式：重发 SSE
        → 错误：Classify → 402/429/404/5xx/内容拦截/11101 按 §5.3 语义处理
```

- 内容拦截降级：`passthrough` 模式撞审核文案 → 换 `Degraded` 中性提示词同请求重试一次；降级态持续到次日 00:00（Asia/Shanghai），内存态。
- 模型级 6004：插件在 fetch 内维护 `(account, model) → resetAt` 冷却表；命中时直接回 429 + `Retry-After`，让 magpie 网关失败切换到别的账号；收到 6004 时登记并按重置时间返回（不把账号整体拖进冷却）。
- 会话 ID：原 `internal/session/ids.go` 的 conversation_id / turn id 生成逻辑保留在 fetch 内（上游对多轮一致性有要求）；会话粘性交给 magpie Affinity（`affinity.json`，模式 auto/session/turn/off/strict）。

### 5.3 账号池 → magpie 原生机制

| 原 `internal/pool` 机制 | magpie 对应 | 处置 |
|---|---|---|
| 多账号池 | provider 账号（`plugin-auth.json` 按 provider id 多账号） | 原生 |
| 失败换号 | 网关 failover（401/429/5xx 等可重试错误） | 原生 |
| 软/硬冷却、熔断、降级 | 账号 rest / 失败退避（`fallback.go`） | 原生（时长语义不同，见「待确认」） |
| 402 硬冷却到次日 04:00 | 由插件返回 402，magpie 按自身策略 rest；插件侧不设表 | 语义近似即可 |
| `code=6004` 模型级冷却（豁免切模型） | 无直接对应 | **插件内 (account, model) 冷却表** + 返回 429 触发换号 |
| 加权随机（积分比例 + 闲置时长）、快过期 ×3 | 路由策略 `smart` / `weight` / `usage` / `pace`；`auth.usage` 提供 `runsOutAt`/到期信息供 smart 路由 | 原生（在 magpie 侧配置） |
| 成本分层 / `credit_floor` / 防惊群 100ms | 无对应 | **丢弃**（成本探测数据不再维护） |
| 在途租约（单号 3 / 全局 2） | provider 编辑器 Advanced：Accounts at once / Concurrency | 原生 |
| 会话粘性（TTL 30m、失败解绑） | magpie Affinity | 原生 |
| CN / global 分池 | 两个 provider id | 原生 |
| 暂停 / 禁用 / 复活 | 账号 on/off、登出/重登、rest 状态 | 原生 |
| WAF IP 门（401/403 → 账号级 30min） | magpie rest / failover | 近似原生 |
| 策略 weighted_random / round_robin / sequential_exhaust | magpie 路由策略（order/rotate/weight/usage/pace/smart） | 原生 |
| 池状态持久化、Upstash 镜像 | 不需要（magpie 自己存账号与路由状态） | **丢弃** |

### 5.4 模型清单与能力

- `config` 钩子声明 `workbuddy`（CN）与 `workbuddy-ai`（global），`npm` 用 `@ai-sdk/openai-compatible`；CN 的 Claude 模型走 Messages 路由的部分对齐社区插件现有做法（`@ai-sdk/anthropic` / 转发到 `/v1/messages`），不重新逆向。
- `provider.models` 钩子返回：id、name、`reasoning`（efforts + 默认档）、`contextWindow`、`maxOutputTokens`、倍率/rate、`free`、`tiers`（若上游给出）；隐藏名单（`models.hidden`）→ 插件开关或包选项。
- `cn:` / `global:` 前缀：原项目用前缀区分两域；magpie 用两个 provider id 天然区分，前缀可丢弃或作为别名兼容。

### 5.5 余额 / 积分 / 用量

- `auth.usage` 钩子：移植 `UserResourceDetailed` / `UserResourceSnapshot`（积分包列表、`CapacityUnit==credits` 求和、到期桶、企业 meter）→ 返回 magpie 的 credits 窗口（计划积分 / 额外积分 / 总计 + `runsOutAt`），与社区插件保持同口径，smart 路由可直接用。
- 积分历史（`credithist`）：daemon 定时采样写 `state.json`，面板「积分构成」视图读快照。
- 原 `internal/usage` / `reqlog` 的统计与归档：丢弃，面板「用量」「日志」视图改读 magpie 的 `usage:summary` / `usage:day`（bridge 读取）+ 插件自己的日志环。

### 5.6 签到与定时任务

| 任务 | 原时刻 | magpie 落点 | 说明 |
|---|---|---|---|
| 每日签到 | 9/21 点 | **`auth.checkin` 钩子** | magpie 每天每账号调用一次（北京时间；开关 `pluginCheckins.workbuddy` 已在本机为 true）；插件返回 `{outcome, credit, streak, until, message}`；`10001/14001` 已签 → `done` |
| 余额刷新 | 每 5 分钟 | `auth.usage`（magpie 按需调用）+ daemon 采样 | 积分卡与面板共用快照 |
| 活跃上报 | 10 点 | daemon 定时器 | `chat_request_send`（含 userId）；每号每天 1 次 |
| 猫猫旅行 | 9/21 点 | daemon 定时器 | 无猫领养 / idle 派出 / arrived 领奖 |
| token 保活 | 22 点 | daemon 定时器（或 magpie `KeepPluginsSignedIn` 自动续期） | 刷新 token |
| 夜猫子 | 23 点 | daemon 定时器 | 夜窗内完成任务 + 领礼 |
| 成长任务 | 1 点（可配） | daemon 定时器 + 手动触发 | 17 动作表；账号内串行、账号间 1–3 并发 |
| 连登兑换+抽奖 | 签到末尾 | `auth.checkin` 之后或 daemon 紧随签到 | 兑换已解锁档位 + 抽完次数 + 补签 |
| 限时补偿 | 签到同步 | `auth.checkin` 内（先查 `compensation-status` 再领）+ 面板/工具手动 | 查询失败显式告警，不与「没有补偿」混同 |
| 任务扫描/补领 | 定时 | daemon 定时器（task sweep） | 扫描达标未领的任务并补领 |

**避免重复签到**：国内/国际每日签到统一交给 `auth.checkin`（magpie 负责调度与记录），daemon 不再自己签；任务类（活跃/旅行/夜猫子/成长/补偿）归 daemon。

### 5.7 成长任务引擎与任务中心

- 移植 `autotask.go` 的 `autoActions`（17 项）：`chat_5`、`first_buddy`、`Model_chat_GLM5.2`、`RichMeow_Chat`、`Buddy_App`、`Buddy_App_QQ`、`automation_1`、`Library_read`、`template_5`、`playbook_prompt`、`create_canvas`、`expert_5`、`Expert_team_use_3`、`Expert_lighthouse`、`Hp_Appearance`、`skill_1`（`Expert_Philanthropy` 不可自动，保留指引文案）。
- 桌面指纹事件链（`desktop.go`）与 web/mp 事件链（`school.go`）原样移植；开学季（已结束）只保留代码不调度。
- 幂等：已 claimed/已达标跳过；账号级互斥锁（`tryLockAccount`）保留（daemon 内单账号串行）；队列状态写 `state.json`，页面快照展示进度。
- 触发入口：面板动作（任务中心视图）、MCP 工具、daemon 定时器。

### 5.8 面板页（7 视图 → 数据来源 → 动作）

| 视图 | 原数据来源 | 新数据来源 | 主要动作 |
|---|---|---|---|
| 账号池 | `/panel/api/overview`、`/status` | daemon 快照（只读 `plugin-auth.json` + 积分/冷却表）+ magpie `providers:list` | 复活/暂停/禁用/删除、单号签到/余额、全量签到/旅行/活跃/保活/补偿 |
| 用量 | `/panel/api/usage`、`request_metrics`、`request_logs` | magpie `usage:summary` / `usage:day` + 插件日志环 | 时间范围切换、频道筛选 |
| 积分构成 | `/panel/api/packages`、`credit_history` | daemon 快照（积分包、到期桶、历史采样） | 刷新 |
| 任务中心 | `/panel/api/tasks/*`、`school/vouchers` | daemon 快照（队列/条目状态） | 扫描全部、运行队列、单任务执行、补领 |
| 模型 | `/panel/api/models`、`model_probes` | `provider.models` 缓存 + 探测结果快照 | 探测（可选） |
| 配置 | `GET/POST /panel/api/config` | 包选项（`magpie.options`）+ `auth.options` 开关 | 保存（写 options → 宿主重启生效） |
| 日志 | `/panel/api/logs` | 插件日志环（`logs.jsonl` 尾部） | 刷新、频道/时间过滤 |

- 页面约束：无内联脚本、无网络、`connect-src 'none'`；只引 `_magpie/bridge.js` 与本地 `bootstrap.js`/`app.js`/`data.js`。
- 动作通道：按钮 → `magpie.options.set({...options, request:{id, action, params}})` → magpie 重启宿主 → `index.mjs` 收到 `options.request` → 转发 daemon `/api/action` → 结果与回执写入 `page/data.js` → 页面轮询快照看到结果（参考 `magpie-workbuddy-plus` 的 `requests.js`/回执模型）。
- 进度：daemon 每 1–2 秒重写 `data.js`（或在队列变化时写），页面用 `data.js?t=` 轮询。

---

## 6. 分阶段实施计划

| 阶段 | 范围 | 主要产出 | 验收标准 | 回滚 |
|---|---|---|---|---|
| **M0 脚手架**（0.5–1 天） | 新包骨架、加载验证、测试框架 | `package.json`（magpie.page/options）、`index.mjs` 空钩子、`test/`、`page/index.html` 占位 | 沙箱 HOME `magpie plugin add ./workbuddy-panel` 后 Plugins 页可见、页面可打开、无报错 | 删除目录即可 |
| **M1 Provider 基础**（2–3 天） | 登录、刷新、头族、模型、积分、签到 | `lib/upstream/{client,headers,models,credits,errors}.mjs`、`auth` 钩子（methods/refresh/loader 直通/usage/checkin）、`config`+`provider.models` | 真实账号 `magpie provider test workbuddy` 通过；`/v1/models` 清单与 Go 版一致（含 efforts/上限/倍率）；流式/非流式 chat 能通；积分卡显示；签到返回 `claimed/done`；已有 `plugin-auth.json` 账号无需重登 | 切回社区插件（Use for workbuddy） |
| **M2 请求管线**（2–4 天） | 改写/脱敏/DSML/思维链/tool 配对/SSE/聚合/搜索 | `lib/upstream/{payload,sanitize,dsml,thinking,toolpair,sse,search}.mjs`、fetch 接入、`search` 钩子、`auth.options` 开关 | Go 测试向量（dsml/sanitize/payload/toolpair/classify/SSE）在 JS 全绿；Codex/Claude Code 经 magpie 端到端（含 tools 丢失场景 DSML 还原、拦截降级重试、6004 冷却表） | 插件开关关闭，或切回社区插件 |
| **M3 任务引擎**（2–4 天） | 任务 17 动作、连登、旅行、活跃、保活、夜猫子、补偿、队列、定时器 | `lib/tasks/*`、`lib/schedule.mjs`、`lib/daemon.mjs`+`server.mjs`、`tools.mjs` | 单账号真实跑通 17 项成长任务 + 连登兑换/抽奖 + 旅行 + 补偿；daemon 跨宿主重启存活；MCP 工具可被 agent 调用；与 magpie 签到不重复 | 停 daemon（control.json）、删状态文件 |
| **M4 面板页**（2–4 天） | 7 视图移植、快照、动作、回执 | `page/*`（原前端改造）、`lib/page/{snapshot,actions}.mjs` | 7 视图可开、数据与 Go 版一致、动作生效并回执、移动端不破版、沙箱无网络/无内联脚本检查通过 | 移除 `magpie.page` 声明 |
| **M5 集成验收/发布**（1–2 天） | 对比测试、文档、打包 | README（登录/模型/选项/工具/页面/边界）、对比测试记录、发布包 | 与社区插件同账号对比：模型清单/积分/签到/错误码一致；沙箱全流程试装通过；`bun scripts/check.mjs` 类检查通过 | 不发布即可 |

依赖关系：M0 → M1 → M2；M3、M4 依赖 M1（可并行）；M5 最后。

---

## 7. 测试与验收策略

1. **Golden 向量移植**：从 Go 测试（26,489 行）抽取输入/输出对，放 `test/fixtures/`：
   - `dsml`（流式逐帧/非流式/两级判定/拒绝回吐）、`sanitize`（各模板句/裸 11128/header 键值）、`payload`（max_completion_tokens/stream_options/tool_choice/role/image_url）、`toolpair`（合并/repack/孤儿）、`thinking`（注入/回填/降级）、`classify`（402/429/6004/12153/404/5xx/11101/内容拦截）、`models`（v3/global/enterprise 清单）、`credits`（积分包/到期桶）。
2. **上游 Mock**：本地 HTTP stub 模拟 WorkBuddy（SSE 分帧、错误码、6004 reset、企业 meter），单测不碰真实账号。
3. **真号 Smoke**：`magpie provider test workbuddy`、模型列表、一次流式 + 一次非流式、签到、成长任务单动作（幂等）、补偿查询。
4. **对比测试**：同一账号分别走社区插件与本插件，比对模型清单、积分窗口、签到结果、错误码与头族（抓包）。
5. **沙箱试装**：独立 `HOME`（参考 `magpie-community` 的 `try.sh` 思路）下 `magpie plugin add ./workbuddy-panel`，确认页面/工具/定时器/daemon 生命周期正常。
6. **页面检查**：静态页无网络请求、无内联脚本、只读 `permissions` 声明的 read；`data.js` 大小上限。

---

## 8. 风险与待确认

| # | 事项 | 影响 | 现状/建议 |
|---|---|---|---|
| 1 | **与社区插件同 provider id 竞争** | 两个插件都声明 `workbuddy`/`workbuddy-ai`；magpie 只让一个服务，用户需点 "Use for workbuddy"；账号共享但 auth 记录字段必须兼容 | 方案 A 默认接管；不兼容则需重登。建议 M1 先验证既有账号可直接用 |
| 2 | **社区插件已覆盖大量能力**（0.2.75：登录/刷新/头族/模型/积分窗口/签到/Claude Messages 路由/推理签名） | 全量接管=双份维护、行为漂移；且社区插件在活跃更新，原仓库已停止维护 | 建议以社区插件为行为基线，只把面板独有管线（prompt/sanitize/DSML/thinking/toolpair/SSE/非流式聚合）与任务引擎作为增量；或先提 PR 给社区插件再决定是否独立 |
| 3 | **已装三个伴侣插件重叠**（`wbkit`、`magpie-workbuddy-plus`、`magpie-workbuddy-tasks` 已做账号页/签到/旅行/成长任务/看板/工具） | 新插件与它们功能重叠，可能重复调度（例如两次签到/两次旅行） | 二选一：要么本插件作为它们的替代（装本插件前停用它们），要么只做它们没做的（任务中心 17 项完整版、补偿、连登抽奖、7 视图面板）。**待你定** |
| 4 | **插件函数与 page host part 不能同包共存** | 面板只能走「快照 + options 动作」，每次动作重启宿主（约 1 秒级） | 用 daemon 承载任务与快照，动作经 daemon 执行，重启不影响运行中任务；若要实时 HTTP API 则需拆 page 包（方案 B） |
| 5 | **账号池语义落差** | 6004 模型级冷却、成本分层、`credit_floor`、防惊群、租约在 magpie 无直接对应 | 6004 用插件内 (account, model) 冷却表 + 429 换号；其余丢弃或降级为 magpie 路由设置。**待确认可接受** |
| 6 | **定时器生命周期 / Windows Job Object** | 宿主重启或插件更新会杀宿主内定时器；`magpie-workbuddy-plus` 注释指出 magpie 会终止 Windows 插件 Job Object（含子进程） | daemon 走 `Win32_Process.Create` detached 启动（照抄 `magpie-workbuddy-plus` 的 `windowsLaunch` 方案）或接受「重启后恢复」 |
| 7 | **AI SDK 构造的请求体 ≠ 客户端原始 body** | 部分字段（`metadata.conversation_id`、客户端 UA/IP）可能已被网关/AI SDK 规范化或丢失；原 `session/ids.go` 的会话派生、来源 IP 日志可能拿不到 | M1/M2 实测确认；会话粘性交给 magpie Affinity；来源信息改用 magpie 请求日志 |
| 8 | **DSML 还原与 magpie 协议转换的交互** | Codex 走 Responses↔Chat 翻译，DSML 文本可能在翻译后才回到客户端 | M2 实测流式/非流式与 tools 丢失场景；必要时同时提供 gateway hook 兜底 |
| 9 | **页面沙箱限制** | `connect-src 'none'`、无内联脚本、`permissions` 白名单（已知 `usage:summary`、`usage:day`、`providers:list`） | M4 前确认可用 read 清单；原 `/panel/api/*` 40+ 端点逐一映射到快照或动作 |
| 10 | **前端移植量** | 5,047 行（含 CSS）且直连 `/panel/api/*`，需改成 bridge/快照/动作模型 | 估 2–4 天；可先做核心 4 视图（账号/任务中心/积分/配置）再补其余 |
| 11 | **测试迁移** | 26,489 行 Go 测试不能直接跑 | 抽取 golden 向量；不追求行覆盖，只覆盖改写/修复/分类/模型/积分等关键纯函数 |
| 12 | **上游接口漂移** | 原仓库 2026-10-21 已停止维护；WorkBuddy 上游随时可能收紧 | 风险自担；社区插件在跟进，可对照其更新 |
| 13 | **许可证** | 源项目 MIT | 兼容；移植代码保留版权与许可声明 |

---

## 9. 工作量粗估（单人，不含发布审核等待）

| 阶段 | 人日 | 说明 |
|---|---:|---|
| M0 脚手架 | 0.5–1 | |
| M1 Provider 基础 | 2–3 | 登录/刷新/头族/模型/积分/签到 |
| M2 请求管线 | 2–4 | 含 golden 向量移植与真号验证 |
| M3 任务引擎 | 2–4 | 17 动作 + 定时器 + daemon + 工具 |
| M4 面板页 | 2–4 | 7 视图改造 + 快照 + 动作 |
| M5 验收/发布 | 1–2 | 对比测试 + 文档 |
| **合计** | **9–18** | 粗估，按文件行数与既有改造速度推算 |

---

## 10. 需要你拍板的 5 件事

1. **形态**：A 单包接管 provider（推荐）/ B 双包（provider 包 + 独立 page 包，面板实时 API）/ C 伴侣插件（不接管 provider，只搬面板与任务）。
2. **provider id**：是否接管 `workbuddy` / `workbuddy-ai`（与 `@magpie-community/opencode-workbuddy-auth` 二选一，Plugins 页可切）；还是先用不同 id 并行。
3. **与已装伴侣插件的关系**：本插件替代 `wbkit`/`magpie-workbuddy-plus`/`magpie-workbuddy-tasks`，还是只补它们没做的（避免重复签到/旅行/任务）。
4. **面板交互**：接受「快照 + options 动作（每次动作重启宿主一次，进度靠 daemon 重写快照）」，还是拆独立 page 包换实时本地 API。
5. **范围**：7 视图全保留，还是先做核心 4 视图（账号池 / 任务中心 / 积分构成 / 配置）再迭代；是否发布（自用 GitHub / npm / 提 PR 到 magpie-community）。

---

**当前状态**：本轮只做只读调研与本方案，未修改任何代码/配置。等你确认上述决策后，从 M0 开始按阶段落地。

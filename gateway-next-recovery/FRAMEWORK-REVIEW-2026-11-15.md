# 框架梳理 · 2026-11-15（第四轮）

按 `REQUIREMENTS.md` 与 `ARCHITECTURE.md` 的边界，对当前 HEAD `21d6768` 做一次全量框架审计。
只记录**能复现或能在代码里定位**的问题；每条给出复现方式或代码位置。已修复的也列出，
避免下一轮重复发现。

## 结论

功能主线（P0–P9）完整，架构边界没有被侵蚀。本轮发现的都是**局部正确性缺陷**，
没有需要推翻设计的结构性问题。三条 P1 全部已复现并修复；其余为 P2/P3。

---

## P1 · 已修复

### 1. 插件消失后别名仍被 `/v1/models` 列出

**复现**（真实二进制）：来源绑定 manifest 提供的插件 → 建别名 `stable-name` →
删掉该 manifest → 重启 → `/v1/models` **仍返回 `stable-name`**，但调用它必得 503
`PLUGIN_NOT_AVAILABLE`。

```text
models after manifest removed: [ 'stable-name' ]
ALIAS call after plugin gone: 503 PLUGIN_NOT_AVAILABLE
```

**性质**：`ARCHITECTURE.md`「前端约束」明确禁止"声明的能力与实际宿主能力不符"。
`/v1/models` 是 agent 发现可用模型的唯一入口，列出调用必失败的别名会让 agent
把 503 当成上游故障。

**根因**：`sources::models` 的直连模型分支检查了 `runnable_plugin`，别名分支没有。

**修复**：`models()` 改为一个 `advertises()` 判据，两个分支共用（启用 + 插件可运行 +
字段绑定有效 + `model_policy.allows`）。回归：`routes-integration.mjs` 第 9 项现在
断言别名失效时**同时**从目录消失、恢复后重新出现。

### 2. 编辑来源名称会抹掉真实健康状态

**复现**（真实二进制）：来源经真实 `/v1/chat/completions` 成功后 `status = verified`；
仅把 `name` 改一个字符串，`status` 变回 `untested`。

```text
status after real success: verified
status after rename-only: untested (was verified)
```

**性质**：健康状态是运维判断依据。改一个纯展示字段就丢失它，等于"编辑即遗忘"。
同时 `config_revision` 不变（名称不在触发器的变更集里），所以旧的验证结论仍然有效——
出现"状态 untested、验证结结论有效"这种自相矛盾的组合。

**根因**：`sources::save` 无条件把 `status` 置为 `untested`、`last_error` 置空。

**修复**：只有可能影响连通性的字段变化才重置状态——正是 DB revision 触发器盯的那几列
（`base_url`、`auth_kind`、`enabled`、`allow_private`、`models`、`plugin_id`、是否持有凭据）。
纯展示字段（名称）编辑时保留 `status` 与 `last_error`。新建来源仍从 `untested` 开始。
回归：`crates/gateway-control/tests/source_editing.rs` 四项。

### 3. 请求记录表只增不删

**性质**：`requests` 表每次调用插入一行，`DELETE FROM requests` 全仓不存在。
`Store::requests()` 虽然只取最近 200 条，但库里会无限累积。

**影响**：单用户日常使用下增长缓慢（每行约 200 字节，10 万次调用约 20 MB），
但这是无界增长，且 `OPERATIONS.md` 没有任何清理说明。备份体积也会随之增长。

**修复**：写入时在同一事务内裁剪到最近 2000 条（`RETAINED_REQUESTS`），按 rowid 保留，
升序保留最新。回归：插入 2025 行后断言总数受限、最新一条仍在、控制台仍看到 200 条。

---

## P2 · 已修复

### 4. 刷新锁表对已删除账号永不回收

`RefreshSingleFlight::locks` 以账号 id 为键，`HashMap` 只增不减。删除账号后条目残留。
进程生命周期内影响极小（每个条目几十字节），但这是无界增长，且注释里
"account ids are never reused" 是正确的——正因如此，残留条目永远不会被复用。

**修复**：`delete` 成功后调用 `forget(&id)` 移除条目。即使有刷新正在进行也安全，
因为运行中的任务持有自己的 `Arc`。

### 5. 后台 worker 无 panic 保护

`VerificationRunner` 起 2 个 tokio 任务，任务体没有任何 panic 隔离。
若 `run_job` 内部某处 panic，该 worker 永久退出且不再被重建，验证队列会**静默降级**
（只剩 1 个或 0 个 worker），日志里也不会出现"worker 已死"。

**修复**：用 `FutureExt::catch_unwind` 包住单次任务，panic 时打印
`verification_worker_panic job=<id>` 并继续下一轮；该任务的租约到期后会被回收。

---

## P3 · 记录，暂不改

| # | 问题 | 为什么不改 |
|---|---|---|
| 6 | 整个进程共用一个 `Mutex<Connection>`，且 SQLite 调用全部同步跑在 async handler 里（无 `spawn_blocking`） | 单用户本地部署下本地查询在微秒级；改成连接池是结构性改动，收益要到多用户才显现。已在 `OPERATIONS.md` 记录假设 |
| 7 | 头字段 `.parse().unwrap()` 共 15 处 | 解析的都是编译期常量与十六进制 id，实际不可能失败；改成 `expect` 只是换个 panic 文案 |
| 8 | `allowed_hosts` 默认含 `127.0.0.1`/`localhost`/`::1` + bind 地址 | 这是本地部署的合理默认；服务器部署需显式 `--allow-host`，`DEPLOY.md` 已说明 |
| 9 | 无 CSP 头 | 页面无内联脚本、无第三方资源，`x-frame-options`/`nosniff` 已有。CSP 需要在打包产物上验证，避免误伤 Vite 产物 |
| 10 | 分布式追踪 / trace 传播未做 | `REQUIREMENTS.md` 明确不做多租户，13 字段结构化日志已覆盖单节点排障 |

---

## 已确认没有问题的部分（避免下一轮重复怀疑）

| 检查项 | 结论 |
|---|---|
| SSRF 防护 | `security.rs` 覆盖域名黑名单、IPv4/IPv6 全部特殊段、DNS 全量校验、重绑定、连接器使用已校验地址；有 6 组测试 |
| 双鉴权 | 管理员 `X-Gateway-Admin` 常量时间比较；客户端 Bearer 走 SHA-256 索引查询，不比原文 |
| 请求体上限 | HTTP 提取 1 MiB、序列化请求 2 MiB、响应 8 MiB、SSE 单帧 256 KiB，均有测试 |
| 验证队列并发 | `claim_verification_job` 用 `IMMEDIATE` 事务，由 SQLite 串行化；租约回收集中在同一事务 |
| 外键与级联 | `PRAGMA foreign_keys = ON`，删除来源级联清理验证数据 |
| 迁移原子性 | 单个 `IMMEDIATE` 事务，失败整体回滚（实测：版本 7 库迁移失败后表结构与完整性完好） |
| SSE 解码 | 所有字节切分点结果一致（168 个切分点测试） |
| 聚合截断 | 无终止信号即失败；`[DONE]` 与 `finish_reason` 均接受；总量与工具参数有上限 |
| 凭据泄漏 | Vault 加密、错误响应不含凭据、日志白名单、测试断言覆盖 |
| 前端轮询 | 接入 `usePageVisible`，离开页面暂停；query key 无串味 |
| 前后端契约 | 平台枚举、限制码、状态标签三方一致（含本轮修正的 `claude_code`） |

---

## 环境限制（无法在本机验证）

- **Linux/systemd/容器**：无 Docker，WSL 为 Disabled。部署文件已按复核意见修正，但从未实机运行。
- **真实订阅平台授权**：无订阅账号。`claude_code` 连接器只做到机制验证。
- **真实 agent 客户端**：**不是缺口**（2026-11-15 更正）。网关对外就是标准
  OpenAI / Anthropic 接口，两种形状都用 curl 验证过；调用方是 curl 还是某个
  agent 软件，不改变网关这一侧的正确性。先前把它列成环境限制是概念混淆，
  定义见 `REQUIREMENTS.md` §1.1。

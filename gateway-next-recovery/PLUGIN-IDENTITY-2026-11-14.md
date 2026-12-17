# 插件执行身份与验证失效闭环 · 2026-11-14

## 解决的缺口

同一插件 ID 的清单在两次启动之间被修改（例如把 `chat_path` 或 `auth_placement` 改掉），此前只比较来源配置版本，历史“可用”结果会继续显示为当前。现在改为按**执行语义指纹**失效。

## 指纹设计

`gateway-plugin-registry::PluginCatalog::execution_identities()` 返回 `plugin id → identity`，identity 为 `exec-v1:<sha256>`，规范化内容包含：

- 宿主执行语义修订、契约版本、插件版本、适配器类型与不可用原因；
- 实际生效的能力（chat / streaming / tools / embeddings / vision）；
- 模型策略（允许自定义、模型集合排序后、默认模型）；
- 协议 profile：对话路径、模型路径、认证位置、认证头名（大小写规范化）、版本头与值；
- 生效字段的 id / 绑定 / 类型 / 必填 / 敏感，集合排序。

**刻意排除**：名称、描述、翻译、`log_fields`、清单路径、TOML 排版、字段声明顺序。因此改文案不会让已验证模型失效。

缺失的插件使用固定标记 `exec-v1:missing-plugin`，与任何可运行身份都不同，来源不会“继承”另一个插件的结果。

## 持久化与失效

新增迁移 `004_plugin_execution.sql`：`plugin_execution_identities(plugin_id PRIMARY KEY, identity, updated_at)`。表按插件 ID 一行，因此两次重启之间新建的来源在下次启动时不会再次被作废。

启动顺序（`gatewayd/src/main.rs`）：加载清单 → `Store::reconcile_plugin_execution()` → 启动验证 worker 与 HTTP 监听。

协调在一个 `BEGIN IMMEDIATE` 事务内读取数据库当前绑定（不使用启动前的内存快照），只对身份真正变化的来源：

- `config_revision + 1`
- 取消 `queued` / `running` 的验证任务
- 非演示来源的临时状态回到 `untested`

**不**入队、**不**探测上游、**不**扣减每日额度；历史检查保留，经既有 revision 比较显示为“已过期”。晚到的旧任务结果仍被既有的 `permitted()` / revision 校验拒绝。

## 同库单实例

`gatewayd/src/run_lock.rs` 在迁移与协调之前取得数据目录锁：

- Windows：`share_mode(0)` 独占打开 `gatewayd.lock`；
- Unix：`flock(LOCK_EX | LOCK_NB)`。

第二个实例启动即失败；进程退出或崩溃由操作系统释放，重启正常。零新增依赖（Unix 使用已在锁文件中的 `libc`）。`mock-only` 不接触数据目录。未对 `Store` 加限制，跨连接测试与管理并发保持原状。

## 实际验证

- Rust：**149 项通过**（含注册表指纹 4 项、协调 6 项、运行锁 2 项），fmt 与 Clippy `-D warnings` 通过，独立目录构建成功。
- 前端：**148 项通过**、typecheck、Vite build 通过；契约 15 路径 / 20 操作、27 正例 / 84 反例通过。
- 真实二进制 `scripts/plugin-identity-integration.mjs`：**6 项通过**
  - 基线检查变为可用；
  - 只改翻译文案 → 结果保持可用且重启不探测；
  - 改对话路径 → 结果变为过期且不隐式探测；
  - 同一清单重复重启 → 幂等；
  - 手动复测恢复可用；
  - 同数据目录第二个实例被拒绝。
- 既有回归：插件 13、聊天 32、模型验证 12 全部通过。

## 明确未做

- 没有热加载：修改清单仍需重启。
- 没有插件签名、上传、市场或第三方代码执行。
- 极端情况下（同一秒内两次手工协调并发），以 SQLite 事务串行为准；不支持多节点共享同一 SQLite。
- 本轮未新增浏览器截图；界面沿用上一轮已验收的“已过期”文案，未验证视觉变化。

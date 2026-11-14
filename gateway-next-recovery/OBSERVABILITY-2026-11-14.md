# M5/M6：可观测性与运维能力 · 2026-11-14

## 为什么做这一轮

限流、配额、插件、验证都已落地，但没有指标、没有备份、没有运维文档。出问题时无法定位，数据也无法安全迁移——这两点不解决就不算"能正常使用"。

## 可观测性

### 指标端点

`GET /api/v1/metrics`，Prometheus 文本格式，**要求管理员认证**。

故意不是公开端点：来源数与密钥数属于业务数据。也故意不加任何标签，因此不可能通过标签泄露密钥、提示词或上游正文（有测试断言输出中不含 `{`）。

指标族：

```
gateway_uptime_seconds          进程运行秒数
gateway_requests_total          已处理对话请求
gateway_requests_failed         失败请求
gateway_requests_cancelled      客户端取消
gateway_plugin_unavailable      插件不可用拒绝
gateway_sources                 上游来源总数
gateway_sources_enabled         已启用来源数
```

> 修订（2026-11-14）：本文件初版还列了 `gateway_key_rate_limited`、`gateway_key_quota_exceeded`、`gateway_key_windows`。密钥限流与配额随后按需求移除，这三个指标已不存在于代码中，此处已同步删除，避免文档继续声称不存在的指标。

实现为进程内原子计数，零新增依赖。重启归零；持久历史仍在 SQLite。

### 认证细节（实测确认）

`X-Gateway-Admin` 有效，`Authorization: Bearer <管理员令牌>` 返回 401——客户端密钥与管理员令牌不通用。由于 Prometheus 原生不支持自定义头，`OPERATIONS.md` 给出的是"反向代理注入头"的方案，而不是给出一个跑不通的配置。

## 运维能力

### 备份 `scripts/backup.ps1 -Task backup`

- 用 `VACUUM INTO` 生成一致快照；无 sqlite3 时退化为文件复制并提示先停网关。
- 归档含 `manifest.json` 记录创建时间与凭据保护方式。
- 文件夹名带随机后缀，避免同秒两次运行互相覆盖（实测踩到过）。

### 恢复与校验

- `-Task verify`：解包检查必需文件，跑 `PRAGMA integrity_check`，报告密钥文件状态。
- `-Task restore`：拒绝覆盖已存在数据库，要求先移走旧目录。

### 凭据可恢复性的如实处理

- 非 Windows：归档必须含 `master.key`，缺失即报错——没有它已存储的上游凭据无法解密。
- Windows：使用 DPAPI，**没有**密钥文件，密文绑定机器与账户。脚本识别这种情况，不误报失败，但明确警告"只能在原机器原账户恢复"。

这是产品的真实约束，不是脚本缺陷；写进文档而不是隐藏。

## 部署演练（实际执行）

新数据目录从零启动：

1. `/api/v1/health` → 版本 0.2.0、1 个来源、1 个插件、管理员认证必填
2. 演示源自动登记为 `demo-local:demo`
3. 创建带 `per_minute=60`、`per_day=1000` 的密钥
4. 客户端用该令牌真实调用 `/v1/chat/completions` → **200**，返回演示响应
5. `/api/v1/metrics` → `gateway_requests_total 1`

备份闭环也实测：备份 → `integrity_check: ok` → 恢复到新目录成功。

## 验证结果

| 验证 | 结果 |
|---|---:|
| Rust 测试 | **154 项通过** |
| 前端测试 | **153 项通过** |
| 可观测性端到端 | **5 项通过** |
| 密钥限额 / 插件 / 聊天 / 验证 / 身份 / 映射 | **13 / 13 / 32 / 12 / 6 / 4 通过** |
| fmt、Clippy、构建、契约 | 通过（17 路径 22 操作） |
| 备份 / 校验 / 恢复 | 实测通过（DPAPI 模式） |

## 交付文档

- `OPERATIONS.md`：部署、启动参数、首次使用、监控、备份恢复、升级、常见问题、安全基线、当前不支持项。
- README、VERIFICATION 已同步。

## 明确未做

- 没有分布式追踪，没有结构化 JSON 日志（现有 `eprintln!` 仅在启动与持久化失败时输出）。
- 指标为单进程内存态，重启归零；没有历史趋势存储。
- 未提供 systemd/Docker 单元文件——文档给出参数与路径，但未在 Linux 容器实测。
- 没有自动备份调度与保留策略。

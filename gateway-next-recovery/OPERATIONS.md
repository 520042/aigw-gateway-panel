# 部署与运维

适用于单节点、自托管的 `gatewayd`。不支持多节点共享同一 SQLite 数据库。

## 1. 前置条件

- Windows：MSVC C++ Build Tools + Rust stable（源码构建）；或直接使用已构建的 `gatewayd.exe`
- Linux/macOS：Rust stable
- 无需外部数据库、Redis 或消息队列

## 2. 构建

```powershell
# 完整校验（前端 typecheck/test/build + Rust fmt/test/clippy/build）
powershell -ExecutionPolicy Bypass -File scripts\build.ps1 -Task verify

# 仅构建
powershell -ExecutionPolicy Bypass -File scripts\build.ps1 -Task build
```

产物：`%USERPROFILE%\.cache\gateway-next-recovery\target\x86_64-pc-windows-msvc\debug\gatewayd.exe`

前端资源编译期内嵌。**必须先构建前端再编译 Rust**，否则二进制里是旧界面。

## 3. 启动

```powershell
$env:GATEWAY_ADMIN_TOKEN = '<至少 24 字符的随机令牌>'
gatewayd.exe --host 127.0.0.1 --port 8830 `
             --data-dir .\data --key-file .\secrets\master.key
```

| 参数 | 环境变量 | 说明 |
|---|---|---|
| `--host` | — | 默认 `127.0.0.1`。对外暴露前请置于 TLS 反向代理之后 |
| `--port` | — | 默认 `8830` |
| `--data-dir` | `GATEWAY_DATA_DIR` | SQLite 数据库所在目录 |
| `--key-file` | `GATEWAY_KEY_FILE` | AES-256-GCM 主密钥（非 Windows）。Windows 使用 DPAPI，不需要密钥文件 |
| `--admin-token` | `GATEWAY_ADMIN_TOKEN` | 必填，≥24 字符。**优先用环境变量**，避免出现在进程列表 |
| `--allow-host` | — | 反向代理透传的额外 Host 名，逗号分隔 |
| `--plugin-dir` | `GATEWAY_PLUGIN_DIR` | 扫描 `<name>/plugin.toml` 的插件目录 |
| — | `GATEWAY_PRICE_FEED` | 价目快照的来源 URL，默认 `https://models.dev/api.json`；可指向镜像。只在管理员手动导入时访问 |
| `--demo` | — | 起一个本地 mock 并登记演示源，仅用于试跑 |

启动时若数据目录已被占用会立即失败（单实例运行锁）。进程退出或崩溃后系统自动释放。

## 4. 首次使用

1. 打开 `http://127.0.0.1:8830/app/`，输入管理员令牌登录
2. **上游源** → 添加上游：填 API 前缀（到 `/v1`）、凭据、模型 ID
3. 可选：开启自动验证（会产生上游费用，默认关闭）
4. **访问密钥** → 创建密钥；令牌只显示一次
5. 客户端用 `Authorization: Bearer gwk_…` 调用 `/v1/chat/completions`，模型名用 `模型@来源ID`

## 5. 健康检查与监控

| 端点 | 认证 | 用途 |
|---|---|---|
| `/healthz` | 无 | 存活探针，仅返回 `{"status":"ok"}` |
| `/readyz` | 无 | 就绪探针 |
| `/api/v1/health` | 管理员 | 版本、来源数、插件数、能力限制 |
| `/api/v1/metrics` | 管理员 | Prometheus 文本格式 |

`/api/v1/metrics` 故意要求管理员认证：来源与密钥数量属于业务数据。指标不带任何标签，因此不可能通过标签泄露密钥、提示词或上游正文。

指标族：

```
gateway_uptime_seconds          进程运行秒数
gateway_requests_total          已处理对话请求
gateway_requests_failed         失败请求
gateway_requests_cancelled      客户端取消
gateway_plugin_unavailable      插件不可用拒绝
gateway_connections             已配置 Provider 连接数
gateway_connections_enabled     已启用连接数
```

抓取方式说明：该端点只接受 `X-Gateway-Admin` 头（`Authorization: Bearer` 会被拒绝，客户端密钥不能代替）。Prometheus 原生不支持自定义请求头，因此需要一个转发层把请求头改写：

```yaml
# 方案 A：反向代理（如 nginx）在内部路径上注入管理员头
location = /internal/metrics {
    proxy_pass http://127.0.0.1:8830/api/v1/metrics;
    proxy_set_header X-Gateway-Admin "<token>";
    allow 10.0.0.0/8;
    deny all;
}
```

```yaml
# 方案 B：Prometheus 直接抓代理路径，代理负责鉴权
scrape_configs:
  - job_name: gateway
    static_configs:
      - targets: ['gateway.internal:80']
    metrics_path: /internal/metrics
```

不要把管理员令牌写进会进入版本库的文件。若只想做存活监控，用无需认证的 `/healthz` 即可。

## 6. 备份

```powershell
# 建议先停止网关，再备份（WAL 只有干净关闭后才可安全直拷）
powershell -ExecutionPolicy Bypass -File scripts\backup.ps1 -Task backup
```

产物：`.local\backups\<时间戳>-<随机>.zip`，含数据库快照与 `manifest.json`。

- 非 Windows：归档同时包含 `master.key`。**没有它，已存储的上游凭据无法解密。**
- Windows（DPAPI）：没有密钥文件，密文绑定当前机器与账户。**备份只能在原机器原账户恢复。**
- 归档含密文凭据，请加密离线保存，不要提交、邮件或上传。

## 7. 恢复

```powershell
powershell -ExecutionPolicy Bypass -File scripts\backup.ps1 -Task verify -Archive <归档.zip>
powershell -ExecutionPolicy Bypass -File scripts\backup.ps1 -Task restore -Archive <归档.zip>
```

`restore` 拒绝覆盖已存在的数据库；请先把旧目录移走。

## 8. 升级

1. 备份（见上）
2. 停止旧进程
3. 替换 `gatewayd.exe`
4. 启动。数据库迁移在启动时自动执行；**不支持降级**，旧版本二进制无法读取更高版本的模式
5. 打开控制台确认来源、密钥、请求记录仍在

## 9. 常见问题

| 现象 | 原因与处理 |
|---|---|
| 启动失败 `data directory is already in use` | 另一个实例占用同一数据目录，停止它 |
| 启动失败 `GATEWAY_ADMIN_TOKEN is required` | 未设置或少于 24 字符 |
| 登录提示 `ADMIN_AUTH_REQUIRED` | 令牌错误；重启后临时令牌会变 |
| 调用返回 `ACCESS_KEY_REQUIRED` | 未带客户端密钥，或密钥已停用/删除 |
| 端点检测返回 `upstream_authentication_failed` | 凭据无效或缺失；检查密钥与认证方式 |
| 端点检测返回 `upstream_request_rejected` | 模型列表路径可能不对；检查插件 profile 的 `models_path` |
| 返回 `PLUGIN_NOT_AVAILABLE` | 来源绑定的插件不在注册表；检查 `--plugin-dir` |
| 模型验证出现"已过期" | 来源配置或插件执行语义变了，需重新验证 |
| 返回 `INVALID_HOST` | 反向代理未透传正确 Host；用 `--allow-host` |
| 备份报 `unable to open database file` | 网关仍在运行，先停止 |

## 10. 安全基线

- 管理员令牌与客户端密钥完全分离，互不替代
- 上游凭据加密存储，接口永不回显；日志与请求记录不含提示词、正文或凭据
- 服务默认只绑 `127.0.0.1`；对公网暴露必须放在 TLS 反向代理之后
- 出站请求禁用代理、重定向与重试，默认拒绝私网与元数据地址（可按来源开启私网）
- 插件只提供描述符与协议配置，不在本进程执行第三方代码

## 11. 当前不支持

- 多节点 / 水平扩展（同一 SQLite 只能单实例）
- 热加载插件或来源配置（改清单需重启）
- 音频、向量、rerank（图片已支持：只透传，不解码、不落盘；平台协议不支持时发请求前拒绝）
- 插件包自己的 options 编辑（`magpie.options`）：路由策略目前以默认 options 运行

# 部署 · DEPLOY

> 状态如实声明：**本地 Windows 全链路已实测**（构建→运行→备份→恢复→调用）；
> Linux/容器路径提供可重复的构建定义与运维文件，**未在真实 Linux 主机上执行过**，
> 首次上云时按本页步骤走并记录偏差。

## 1. 本地（Windows，已实测）

```powershell
# 开发构建（前端 typecheck+test+build → Rust fmt+test+clippy+build）
powershell -File scripts/build.ps1 -Task build          # 产物: %USERPROFILE%\.cache\gateway-next-recovery\target\x86_64-pc-windows-msvc\debug\gatewayd.exe
# 预览（生成一次性临时管理令牌，只打印一次）
powershell -File scripts/preview.ps1                    # http://127.0.0.1:8830/app/
```

### 发布包（版本化产物，已实测）

```powershell
powershell -File scripts/build.ps1 -Task release
# → %USERPROFILE%\.cache\gateway-next-recovery\dist\gateway-next-<version>-win64.zip
#   同目录保留同名文件夹（zip 被企业加密策略改写时的备选分发形态）
```

发布包内容：`gatewayd.exe`（release）、`BUILD-INFO.txt`（版本/commit/sha256）、
`README.md`/`OPERATIONS.md`/`REQUIREMENTS.md`/`SOURCE-MATRIX.md`/`ARCHITECTURE.md`、
`deploy/`（Dockerfile、systemd 单元、本文件）、`backup.ps1`、`examples/`（反代接入示例）。

打包任务本身会先跑完整的 fmt/test/clippy 门，再解包回读校验 sha256、确认必需文件齐全、
并执行 `gatewayd.exe --version` 与包名版本比对——**打包失败或版本不符都会直接报错**，
不会产出一个"看起来有、实际不可用"的产物。

数据目录 `.local/data`（SQLite WAL），密钥 `.local/secrets/master.key`。
Windows 上凭据加密用 **DPAPI（绑定当前用户）**，因此备份只能还原到同一台机器同一账户。

## 2. Linux 服务器（systemd，文件已提供、未实测）

1. 构建二进制：安装 Rust 1.88+ 与 Node（前端工具链要求 `^20.19.0 || >=22.12.0`），克隆仓库后
   `cd web-src && npm ci && npm run build && cd .. && cargo build --release --locked --workspace`
   → `target/release/gatewayd`。
2. `sudo useradd -r -s /usr/sbin/nologin gateway && sudo mkdir -p /var/lib/gateway /etc/gateway && sudo chown gateway /var/lib/gateway`
3. 生成密钥文件与令牌：`sudo sh -c 'umask 077 && mkdir -p /etc/gateway && openssl rand -hex 32 > /etc/gateway/gatewayd.env'` 后编辑加入
   `GATEWAY_ADMIN_TOKEN=<≥24 字符>`；首次启动会在**数据目录**内自动生成
   `/var/lib/gateway/master.key`（单元文件的 ProtectSystem 只允许写 /var/lib/gateway）。

   > **从旧版本升级**：早期单元文件把密钥放在 `/etc/gateway/master.key`。新的
   > 单元文件指向数据目录；直接替换单元文件会让网关在数据目录里**新建一把不同的
   > 密钥**，旧库的凭据将无法解密。升级必须先迁移密钥：
   > `sudo install -m 600 -o gateway -g gateway /etc/gateway/master.key /var/lib/gateway/master.key`
   > 确认 `/var/lib/gateway/master.key` 存在且字节数与旧文件一致后，再重启。
   > 若数据目录已存在 master.key 而它与旧文件不同，网关会以无法解密报错——此时
   > 不要删库，把旧密钥放回原位即可。
4. 安装 `deploy/gatewayd.service`（单元文件已内置 ProtectSystem/NoNewPrivileges）。
5. TLS 反代（nginx/Caddy 终止 TLS），反代需传 `Host` 头；网关侧用
   `--allow-host <对外域名>` 把该域名加入白名单。**服务只监听 127.0.0.1**，
   对外暴露仅经 TLS 反代。
6. 云端注意：服务器上的 `127.0.0.1` 是服务器自己。任何"本机客户端反代"必须
   与网关同机部署，或经你控制的私网到达——绝不把本地反代直接暴露公网。

### 2.1 装完后的验收（在服务器上逐条跑，每条都有明确判据）

```bash
# ① 服务在跑，且启动参数里的数据目录正确
systemctl status gatewayd --no-pager | head -5          # 期望 active (running)
systemctl show gatewayd -p KillMode -p TimeoutStopUSec  # 期望 kill-mode=mixed, timeout=15s

# ② 本机健康检查（令牌来自 /etc/gateway/gatewayd.env）
set -a; . /etc/gateway/gatewayd.env; set +a
curl -s -H "X-Gateway-Admin: $GATEWAY_ADMIN_TOKEN" http://127.0.0.1:8830/api/v1/health | head -c 200
# 期望 {"status":"ok"...}

# ③ 准入层已编进这个二进制（M3 之后才有的指标）
curl -s -H "X-Gateway-Admin: $GATEWAY_ADMIN_TOKEN" http://127.0.0.1:8830/api/v1/metrics \
  | grep -E '^gateway_lane_|^gateway_queue_'
# 期望三行：gateway_lane_in_flight / gateway_lane_queued / gateway_queue_rejected_total

# ④ 停止时子进程真的被回收（KillMode=mixed 的作用）
sudo systemctl stop gatewayd
pgrep -a gateway-provider-host || echo "no host left"   # 期望 "no host left"
pgrep -a node || echo "no node left"                     # 期望 "no node left"

# ⑤ 崩溃恢复：硬杀之后同一数据目录能直接再起来
sudo systemctl start gatewayd
sudo pkill -9 -f '/usr/local/bin/gatewayd'               # 模拟崩溃，不走 shutdown
ls -l /var/lib/gateway/gatewayd.lock                     # 期望存在（陈旧锁不该阻止重启）
sudo systemctl start gatewayd && sleep 3
curl -s -H "X-Gateway-Admin: $GATEWAY_ADMIN_TOKEN" http://127.0.0.1:8830/api/v1/health | head -c 80
# 期望重新拿到 ok；若启动失败，把 journalctl -u gatewayd -n 50 的输出发我
```

> 本机（Windows）已实测等价路径：硬杀进程后 `gateway-provider-host` 残留为 0、陈旧 `gatewayd.lock` 不阻止重启、重启后旧密钥仍可认证、新请求能够落库。Linux 上第 ④⑤ 步属**待你实机确认**。


## 3. 容器（Dockerfile 已提供、未实测）

```bash
docker build -f deploy/Dockerfile -t gateway-next .
docker run -d --name gateway -p 127.0.0.1:8830:8830 \
  -e GATEWAY_ADMIN_TOKEN="$(openssl rand -hex 32)" \
  -v gateway-data:/data gateway-next
```

## 4. 备份与恢复（backup.ps1，Windows 实测）

```powershell
powershell -File scripts/backup.ps1 -Task backup            # VACUUM INTO 快照 + 密钥 + manifest
powershell -File scripts/backup.ps1 -Task verify -Archive <zip|目录>
powershell -File scripts/backup.ps1 -Task restore -Archive <zip|目录> -DataDir <目标目录>
```

- 无 sqlite3.exe 时默认**拒绝**直拷（防撕裂归档）；确认停机可加 `-AllowDirectCopy`。
- 企业透明加密环境（本机实测存在）会延迟改写 .zip → 用 `-NoArchive` 目录模式。
- **DPAPI 密文不能搬到 Linux**：迁移 = 新主机重新录入来源凭据/订阅账号，
  或在 Linux 上用 AES-GCM 密钥文件模式（`--key-file`）重新初始化。
  把数据库直接复制过去只会得到无法解密的密文，这不是迁移。

## 5. 停止 → 备份 → 恢复 → 恢复后可调用（验收演练）

实测记录（2026-11-14，Windows 本地）：

1. 备份 `backup.ps1 -Task backup -NoArchive` → 目录含 gateway.sqlite + manifest.json；
2. `verify` 通过（integrity_check: ok）；
3. `restore` 到全新数据目录（运行锁持有拒绝、已有库拒绝覆盖均实测）；
4. 用恢复目录启动 `gatewayd` → `GET /v1/models` 返回来源与模型 → 补全调用成功。

## 6. 低配机器的并发上限（可选，默认不限）

网关默认**不限制**每个 `(连接, 模型)` 的上游并发，与旧版本行为一致。低配机（1C2G）可以用环境变量加一道闸门：

| 变量 | 默认 | 含义 |
|---|---|---|
| `GATEWAY_MAX_IN_FLIGHT` | `0` | 每个 `(connection, model)` 允许同时在飞的上游调用数；`0` = 不限 |
| `GATEWAY_QUEUE_LIMIT` | `32` | 仅当上限 > 0 时生效：允许排队等待的请求数 |
| `GATEWAY_QUEUE_WAIT_MS` | `10000` | 排队最长等待；超时返回 429 |

- 超过并发且队列已满 → 立刻 `429 UPSTREAM_CONCURRENCY_EXHAUSTED`；排队超时 → `429 UPSTREAM_QUEUE_TIMEOUT`，两者都带 `Retry-After: 1`。
- 1C2G 建议：`GATEWAY_MAX_IN_FLIGHT=4`、`GATEWAY_QUEUE_LIMIT=32`、`GATEWAY_QUEUE_WAIT_MS=5000`。
- 观测：`GET /api/v1/metrics` 里的 `gateway_lane_in_flight`、`gateway_lane_queued`、`gateway_queue_rejected_total`。
- 环境变量只在进程启动时读取一次，改完要重启。
- 已实测（本机）：`MAX_IN_FLIGHT=1` + `QUEUE_LIMIT=0` 下 6 个并发请求 → 3 个 200、3 个 429（码与 `Retry-After` 均正确），结束后 gauge 归零；不设变量时同样 6 个并发全部 200。



## 7. 上线核对清单

- [ ] 管理令牌 ≥24 字符，来自环境变量，不入库不入日志
- [ ] 客户端密钥与管理令牌分开使用
- [ ] TLS 反代 + `--allow-host`；管理接口不暴露公网（面板有独立鉴权仍建议内网）
- [ ] 数据目录持久化 + 定期 `backup.ps1`（含 master.key）
- [ ] `--plugin-dir` 目录随部署更新（适配器 manifest 与来源依赖）
- [ ] 升级前备份；升级后核对 `GET /api/v1/health` 的 limitations 是否变化

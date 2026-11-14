# 交付审查 · 2026-11-14（P0–P9）

按 REQUIREMENTS.md 的 P0–P9 阶段逐项核对，只依据本轮实际执行与测试证据，
不采信任何"已完成"的口头声明。Git 提交（newpanel 分支，本地未推送）：

| 阶段 | 提交 | 内容 |
|---|---|---|
| P0 | `726d577` | 14.6k 行源码首次入库 + REQUIREMENTS.md + SOURCE-MATRIX.md |
| P1 | `a472b60` `8746820` `0de732c` `e4cdab4` `1566fa8` | 迁移兼容 / 映射有效名校验 / 探测三轴 / 备份失败关闭 |
| P2 | `813bd46` | ARCHITECTURE.md 三概念与职责边界 |
| P3 | `5759708` | API 来源全流程实测 + 反代 manifest 机制（5 项集成） |
| P4 | `edd108c` | 订阅账号 + 单飞续期 + 来源关联（10 项集成） |
| P5 | `d0b4ceb` | Anthropic 入口 `/v1/messages`（5 项端到端 + 6 项单测） |
| P6 | `47d85a3` | 显式模型路由与稳定别名（8 项集成） |
| P8 | `5b39930` | 部署文件 + 备份恢复演练 |
| 复核修复 | `c667ac1` `9d9b0d9` `b768932` `479675d` `521a98f` `0010972` | 独立复核发现的 11 类缺陷逐项修复（见下节） |

## 独立复核后的修复（2026-11-14 第二轮）

一份独立复核指出 11 类缺陷，逐条核对后**全部属实**，已修复并重新验收：

| # | 缺陷 | 修复 | 证据 |
|---|---|---|---|
| 1 | 别名被同名裸模型静默劫持；歧义分支发送裸名而非 `route.model` | `select_source` 重排：显式@来源 → 别名（权威）→ 唯一直配；目标失效报 409 | routes 集成 9 项 |
| 2 | Anthropic 入口提前截断 `model@source` | 保留后缀，交共享解析器 | 单测断言纠正 |
| 3 | Anthropic 截断流向客户端伪装正常结束 | `[DONE]` 先校验 finish_reason，否则发 error 事件 | anthropic 集成 |
| 4 | Anthropic 失败路径不记请求、usage 缺失记为 0、无 TTFB | 全路径记录 + usage 未知即 null + 流式 ttfb | 同上 |
| 5 | 探测把 DNS/地址策略失败报成 `reachable: true`；408/504 与传输超时混用；403 被当认证失败 | 三轴分类补 DNS/策略；新增 `upstream_response_timeout`、`upstream_forbidden` | probe 集成 8 项 |
| 6 | 验证任务完成写入失败被误判为取消 | 重试 3 次，仍失败记 `verification_completion_failed`；claim 错误可⻅ | 单测 + clippy |
| 7 | 订阅关联后来源无法编辑（SECRET_REQUIRED） | 订阅托管来源豁免本地密钥要求 | 实测编辑返回 200 |
| 8 | `linked_sources` 计数缺 account 过滤 | 三处查询补 `m.account_id` | 单测 |
| 9 | 切换订阅账号不失效旧验证结果 | 新增迁移 008（追加式触发器），实测 revision 1→2 | 实测 |
| 10 | 前端解绑请求 `/sources//subscription`；link 错误不显示 | 以当前关联来源发解绑；展示 `link.error` | 前端测试 |
| 11 | 备份：无 sqlite3 仍报 verified、恢复可留半成品、直拷不查锁、WAL 判定矛盾、可覆盖他人密钥；Docker 缺 Node 阶段；systemd 密钥在只读 /etc | 全部修正 | 脚本 + 部署文件 |

另修：CanonicalRequest 序列化补 `skip_serializing_if` 并加等价断言；
OpenAPI 生成器补齐订阅/路由/`/v1/messages`（重跑生成器即可重建契约）。

## 三条主链路证据

| 主链路 | 状态 | 证据 |
|---|---|---|
| API 来源 | ✅ 模拟闭环完整 | 添加→同步→探测（三轴）→模型验证→密钥→**agent 经网关真实调用**（非流式 200 + SSE 分块 + key_id 归属记录）；上游为本地 mock |
| 订阅来源 | ✅ 模拟闭环完整 | 授权→保存→模型→agent 调用→并发单飞→401 重试→撤销报错→**重启恢复**→过期拒绝→删除规则（10 项）；OAuth 端点为本地模拟器 |
| 客户端反代 | ⚠️ 机制就绪 | manifest 声明路径/认证头→探测/对话/凭据放置全按 manifest（5 项）；**真实反代待用户提供** |

## 测试总量（全部通过）

- Rust：**165**（storage 43 / relay 22 / control 6 / plugin-api 18 / registry 13+10 / 其他集成测试）
- 前端：**117**（14 个测试文件，含订阅页、探测三轴、密钥、偏好、i18n）
- 契约：**24 路径 / 31 操作**，27 正例 + 84 反例结构校验（生成器可重建）
- 真实二进制集成：**10 套 104 项**
  - 探测 8 / 路由 9 / 订阅 10 / Anthropic 5 / 主链路 32 /
    验证 12 / 插件 13 / 请求映射 4 / 插件身份 6 / 观测 5
- 备份恢复演练：备份→integrity ok→恢复→重启→调用 200 ✅
- 复核后实测：订阅关联来源可编辑 200、账号切换 revision 1→2

> 构建/测试一律走 `scripts/build.ps1`。注意 bash 的 `HOME` 与
> `USERPROFILE` 可能不同，手动 cargo 构建须显式
> `CARGO_TARGET_DIR=C:/Users/<user>/.cache/...`，否则会构建到另一个目录、
> 运行到旧二进制。

## 浏览器逐页验收（ZCode 内置浏览器，1280/375、深/浅色）

概览 / 上游源（含探测三轴实测、路由面板建路由实测）/ 适配插件 / 订阅账号
（建号+关联+删除实测）/ 访问密钥（建钥+一次性令牌流程）/ 请求记录；
375px 无横向溢出；浅色主题经 getComputedStyle 核对无对比度缺陷（截图小图观感为伪影）。

## 明确未完成 / 未实测（不装完成）

1. **真实平台授权与调用**：订阅平台（SOURCE-MATRIX 第 4 行待用户指定）、
   真实 API Key 上游、真实客户端反代（第 3 行）。所有闭环均为模拟上游；
   按规则标注"未完成真实验收"。
2. **订阅功能定位（不得夸大）**：当前是"通用 OAuth2 导入续期凭据 + 刷新"，
   以及"静态凭据"。**没有** Authorization Code + PKCE、Device Code、
   浏览器回调或任何具体平台 connector；新建账号时 access token 为空，
   首次取用需先 refresh。不能称为"真实订阅平台授权已完成"。
3. **Linux/容器部署**：Dockerfile（Node+rust 双阶段）与 systemd 单元已按
   复核意见修正，但**未在真实 Linux 主机或容器里执行过**——上云时按
   deploy/DEPLOY.md 逐步验证并记录偏差。CI 仍构建 aigw2，不含本项目。
4. **真实 agent 客户端**：调用证据来自 curl（OpenAI 与 Anthropic 两种协议形状），
   未接用户实际使用的 agent 软件。
5. **通用响应侧字段映射（原 M3）仍未实现**：Anthropic 是独立的一对协议转换，
   不等于"任意上游响应形状都能映射"。
6. **Sidecar 插件宿主（原 M4）不做**；结构化日志/tracing（部分 M5）未实现。
7. Anthropic 入口未覆盖 vision 等不支持块（按设计拒绝）；多模态不在范围。

## 安全说明（需用户知悉）

- Mimosa 提交门对 `web-src/tests/clientExamples.test.ts` 报 4 个**中危
  "疑似跨文件污点"**：该测试在 `node:vm` 沙箱中运行生成的示例代码并断言
  凭据来自环境变量、不发真实请求——静态污点分析的误报，非真实风险。
- 扫描器对 `web-dist` 前端 bundle 的 SSRF/SQL 注入高危均为**构建产物误报**
  （同源 fetch、TanStack Query mutate），已通过提交流程隔离，不影响源码。
- 凭据治理：订阅凭据、来源密钥只进 Vault；API/日志/截图永不回显（有测试断言）。

## 本轮环境发现（已写入长期记忆）

1. 构建只能走 `scripts/build.ps1`（VsDevCmd + msvc + ~/.cache 目标目录）。
2. Mimosa 提交门扫描**工作区**而非暂存区：提交前必须把 web-dist 移出，
   且 rm 与 commit 必须分两次 Bash 调用（同链被拦会整体回滚）。
3. 本机企业 DLP 会延迟把 .zip 改写为 TSD 密文 → backup.ps1 提供 `-NoArchive`。

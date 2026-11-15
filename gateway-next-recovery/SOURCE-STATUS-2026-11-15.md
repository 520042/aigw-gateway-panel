# 接入源现状梳理 · 2026-11-15

回答三个问题：**现在真正接入了什么**、**按分类分好了没有**、**和参考项目差在哪**。

## 一、真正接入了的来源

「接入」分两种程度，必须分开说，否则会把「写了 manifest」当成「能用」。

### 已通过真实验收（经本网关发出过真实调用）

| # | 来源 | 类型 | 端点 | 认证 | 证据 |
|---|---|---|---|---|---|
| 1 | **OVHcloud AI Endpoints**（匿名车道）`ovh-anon` | API 来源 | `oai.endpoints.kepler.ai.cloud.ovh.net/v1` | 无凭据 | 探测 21 模型；真实对话 200，usage 42/2/44；SSE、工具透传、429 归类 |
| 2 | **WorkBuddy / CodeBuddy 中继** `client-relay-v2` | 客户端反代 | `copilot.tencent.com/v2` | 设备授权 JWT | 流式透传、非流式聚合（usage 22/4/26）、Anthropic 入口、工具透传 |

### 已写好 manifest、加载通过，但没有真实凭据

| # | 来源 | 类型 | 端点特征 | 缺什么 |
|---|---|---|---|---|
| 3 | `gemini-aistudio` | API | `/v1beta/openai/*` | AI Studio Key |
| 4 | `qwenwork` | API | `/api/v1/*` | 千问办公账号 |
| 5 | `zcode-china` | 订阅 | `open.bigmodel.cn/api/coding/paas/v4` | ZCode 订阅 |
| 6 | `zcode-intl` | 订阅 | `api.z.ai/api/coding/paas/v4` | ZCode 订阅 |
| 7 | `pollinations` | API（免凭据） | `text.pollinations.ai/openai` | 无（可直接试） |
| 8 | `kilo-gateway` | API（免凭据） | `api.kilo.ai/api/gateway` | 无（可直接试） |

### 只有机制、没有真实平台

| # | 能力 | 状态 |
|---|---|---|
| 9 | 通用 OAuth2（PKCE / 设备码） | 模拟提供方验证 |
| 10 | `claude_code` 平台连接器 | 仅机制验证，**无订阅账号** |

### 没有接入的

- **A 档 116 个**：配置清单已生成（`examples/sources/tier-a.json`），导入工具已就绪，
  但**没有一个真实 Key**，所以一个都没导入。
- **C 档 4 个**：Cookie / 设备码凭据，缺录入入口。
- **D 档 32 个**：私有协议或需签名，需 adapter。

## 二、分类分好了没有

**分好了，但用的是两套并存的口径**——这是个需要你知道的真实状况。

### 口径一：本项目按「凭据从哪来」分三类（`REQUIREMENTS.md` 定义）

| 类型 | 已接入 | 说明 |
|---|---|---|
| API 来源 | OVHcloud（真实）+ 6 个 manifest | 平台签发的 Key 或免凭据 |
| 订阅来源 | ZCode ×2（manifest）、claude_code（机制） | 按订阅计费、需续期 |
| 客户端反代 | WorkBuddy（真实） | 已被客户端授权的中继 |

### 口径二：主项目按「来源性质」分前缀

`api-*`（88）、`apk-*`（18）、`free-*`（17）、`sub-*`（14）、`web-*`（7）、
`wb-*`（2）、`anon-*`（2）、其他（11）——共 159。

`SOURCE-INVENTORY-2026-11-15.md` 用的是**接入难度**分档（A/B/C/D），
因为那个决定「要不要写代码」，比性质分类更有行动价值。

### 两套口径的对应关系

| 主项目前缀 | 典型 auth | 本项目类型 | 档位 |
|---|---|---|---|
| `api-*` | api_key | API 来源 | A |
| `free-*` / `anon-*` | api_key / anon | API 来源 | A / B |
| `sub-*` | api_key / cookie | 订阅来源 | B / C / D |
| `wb-*` | o_auth_device | 客户端反代 | 已接入 |
| `web-*` | cookie / api_key | 客户端反代 | C / D |
| `apk-*` | api_key / cookie / qr_scan | 客户端反代 | C / D |

> **潜在混淆点**：`sub-zcode` 在本项目被当作订阅来源，但它的凭据其实是一个
> API Key（ZCode 控制台签发），不需要 OAuth 续期。严格说它更接近「API 来源」。
> 这不是错误，但分类时要看凭据是否需要续期，而不是看名字里有没有 `sub`。


## 三、参考项目对齐核查

用户的所有参考项目共 **27 个仓库 + 1 个发布包 + 1 个文档站**（见
`参考项目全量解析-2026-10-19.md`）。逐条提取它们覆盖的平台，与主项目交叉比对。

### 结论先说

> **参考项目覆盖的平台，主项目基本都有对应条目，但有一处例外**，见下表。
> 总体结论：主项目已经充分吸收了参考项目；真正的差距不在「有没有这个来源」，
> 而在「**新项目能接其中几个**」和「**请求处理能力缺多少**」。

**已发现的一处覆盖缺口（修正了本文档初稿中「100% 覆盖」的说法）**：

`VincentZyu233/TecentHelp2Api`（#13）走的是**腾讯元宝的免登录客服通道**
（`kf.qq.com/portal_index/chat.html`），身份只靠自报的 `userid`，不需要 Cookie。
主项目的 `apk-yuanbao` 是**另一条通道**——`yuanbao.tencent.com` 网页版，
需要含 `hy_user`/`hy_token` 的 Cookie。

也就是说同一个平台有两条性质完全不同的入口：一条免认证、一条需登录态。
主项目只收了后者。这不是遗漏，而是选择：免登录通道靠「一人一号蹭额度」，
属于绕过平台限制，与 `REQUIREMENTS.md` 第 4 节「不绕过付费权限或平台访问控制」
冲突，**本项目也不应接入这条**。

### 逐平台对照

| 参考项目覆盖的平台 | 参考项目节号 | 主项目对应来源 | 本项目档位 |
|---|---|---|---|
| WorkBuddy / CodeBuddy | #2, #6, #28 | `wb-gateway, wb-gateway-intl` | **已接入**（client-relay-v2） |
| GLM / 智谱清言 | #5, #14, #15 | `web-glm, api-zhipu, api-zai, sub-zcode*` | D（web-glm）/ B（api-zhipu） |
| 豆包 Doubao | #11 | `apk-doubao` | D |
| 腾讯元宝 Yuanbao | #13 | `apk-yuanbao` | D |
| Grok | #12 | `sub-grok` | A（sub-grok 是 api_key） |
| Qoder（阿里） | #16 | `apk-qoder, web-qoder` | D |
| CodeArts（华为云） | #17 | `codearts` | D（需 HMAC 签名） |
| LobsterAI（有道） | #18 | `lobster` | D（需签名） |
| Trae（字节） | #19, #20, #21 | `apk-trae, web-trae` | D |
| Cline | #22 | `cline` | C（设备码） |
| Loomy（讯飞星火） | #23, #24 | `apk-loomy, api-xfyun` | D（需签名） |
| ZCode | #25, #26 | `sub-zcode, sub-zcode-intl` | B |
| OrcaTerm（腾讯遨驰） | —（主项目独有） | `apk-orcaterm` | D |
| MonkeyCode | —（主项目独有） | `web-monkeycode, web-monkeycode-intl` | D |
| Coze 扣子 | —（主项目独有） | `apk-coze` | D |
| Accio（阿里 Phoenix） | —（主项目独有） | `apk-accio, apk-accio-cn` | D |
| AutoClaw（智谱） | —（主项目独有） | `apk-autoclaw, apk-autoclaw-intl` | D |
| MetaSo 秘塔 | —（主项目独有） | `apk-metaso` | D |
| Kuku 库库（百度） | —（主项目独有） | `apk-kuku` | D |
| MiMo（小米） | —（主项目独有） | `mimo, api-xiaomi-tokenplan` | D |
| Nano 纳米（360） | —（主项目独有） | `apk-nano` | C |
| Raccoon 小浣熊 | —（主项目独有） | `apk-raccoon` | C |
| WPS AI（金山） | —（主项目独有） | `apk-wps` | C |
| JoyCode（京东云） | —（主项目独有） | `joycode` | D |
| CommandCode | —（主项目独有） | `api-commandcode` | D |
| OpenCode Zen | #1 | `anon-zen` | D（且上游已 403） |
| Antigravity / Cloud Code | #9 | `apk-antigravity, sub-antigravity` | D |
| Devin（Cognition） | #27 | `sub-devin` | D |
| Kiro（AWS） | #9 | `sub-kiro` | D |
| Qwen 网页/办公 | #9 | `web-qwen, apk-qwenwork` | D（web-qwen）/ B（qwenwork） |
| DeepSeek 网页 | #8 | `web-deepseek` | D（web）/ A（api-deepseek） |
| Kimi / Moonshot | #8 | `kimi-code, sub-kimi-ai, api-moonshot*` | A |
| MiniMax | #8 | `api-minimax*, sub-*` | A |

### 参考项目里「我们完全没有」的能力

这是本次核对最重要的发现。参考项目除了「平台来源」，还提供了若干**请求处理**能力，
主项目实现了 5 个，而**本项目一个都没有**：

| 能力 | 主项目实现 | 作用 | 本项目 |
|---|---|---|---|
| 参数覆盖 | `param_override.rs`（668 行） | 删掉上游不认的参数（如某平台不认 `tools` 返回 400） | ❌ 无 |
| 思考标签剥离 | `think_tags.rs`（337 行） | 剥掉正文里的 `<think>` 块，历史里只留真答案，省 token | ❌ 无 |
| 历史裁剪 | `history_trim.rs`（566 行） | 折叠空白、删重复 system、压缩早期轮次 | ❌ 无 |
| 系统提示注入 | `sysprompt.rs`（424 行） | 按各协议位置注入用户自己的约束 | ❌ 无 |
| 模型名映射 | `model_map.rs`（327 行） | 客户端模型名 → 上游模型名的别名表 | ⚠️ 部分（只有 `/routes` 别名，无 per-source 映射） |
| 号池治理 | `aigw-pool`（2380 行） | 并发租约、冷却、WAF 拉黑、半开探测 | ❌ 无（本项目按单账号设计） |
| 降级链 | 参考项目 #1 combo | 某模型失败自动切下一个 | ❌ 无（本项目显式失败，不静默改道） |

> 这几项里，前 5 个属于**单用户也用得上**的省 token / 修兼容问题；
> 后 2 个属于多账号运营，本项目按 `REQUIREMENTS.md` 不做配额与多租户，可以不跟。

> **但前 5 项要不要做，是个需要你决策的问题**——它们不是「加功能」，
> 而是主项目已经在用的、解决真实上游兼容问题的机制。
> 尤其 `param_override`：某些来源不认 `tools` 就直接 400，没有它那些来源在智能体场景下不可用。

## 四、项目接入计划

按「能不能马上做」分四批，每批都写明完成判据。**不按平台名气排，按投入产出排。**

### 第 1 批 · 立刻可做，不需要你任何凭据

| # | 事项 | 具体做什么 | 完成判据 |
|---|---|---|---|
| 1.1 | **C 档 Cookie/设备码录入入口** | `auth_schema` 增加「整段 Cookie 头」字段类型；凭据进 Vault 加密；`auth_placement=header` 发出去 | 4 个 C 档来源（nano/wps/raccoon/cline）能创建；有测试证明 Cookie 不进日志、不回显 |
| 1.2 | **免凭据来源实测** | `pollinations`、`kilo-gateway` 各做一次真实调用 | 两家都有探测 + 真实对话 200 的记录 |
| 1.3 | **`param_override` 最小子集** | 按来源配置「删除/覆盖某请求字段」，解决「上游不认 tools 就 400」 | 有一个真实来源因缺它而失败、加上后成功 |
| 1.4 | 请求记录搜索/筛选测试 | 补 UI 回归 | 有测试覆盖 |

> 1.1 和 1.3 是**唯二**「协议已通、只差一层」的缺口。1.3 做了之后，
> 一批 D 档来源会降级成 B 档（因为它们的私有点常常只是「参数不同」）。

### 第 2 批 · 需要你提供凭据

| # | 事项 | 需要什么 | 完成判据 |
|---|---|---|---|
| 2.1 | A 档批量导入 | 任意几个平台的 API Key | 导入 N 个来源，每个都有真实探测 + 对话记录 |
| 2.2 | B 档剩余 6 个验收 | Gemini / QwenWork / ZCode ×2 的凭据 | 各自真实的 probe + chat |
| 2.3 | 订阅平台真实授权 | 一个订阅账号 | `claude_code` 走完授权→刷新→调用→重启恢复 |
| 2.4 | 真实 agent 客户端 | 你指明用哪个（Claude Code / Codex / Cursor…） | 该客户端经网关完成一次真实对话 |

### 第 3 批 · 需要逐个实现 adapter（建议按需）

D 档 32 个。**不建议一次铺开**，理由：
- 单个 700–1500 行，且各平台协议互不相同；
- 每个都要真实账号才能验收；
- 主项目自己记录的失效来源就有 6 个（`anon-zen` 403、`apk-raccoon` 401、
  `apk-qoder` 拒绝、`apk-officeace` 等），照搬过来照样不可用。

**建议顺序**（按用户实际使用频率 + 协议复杂度）：

| 优先 | 平台 | 理由 |
|---|---|---|
| 高 | `web-glm` / 智谱 | 参考项目有 3 个实现可对照，协议相对清晰 |
| 高 | `apk-doubao` | 有 2 个参考实现（含扫码登录） |
| 中 | `sub-devin` / `sub-kiro` | 都是订阅制，价值明确 |
| 低 | `trae` / `qoder` / `orcaterm` | 各有 2-3 个参考实现但需签名 |
| 不做 | `anon-zen` | 上游已 403 车道级封锁 |

### 第 4 批 · 环境类

| # | 事项 | 卡在哪 |
|---|---|---|
| 4.1 | Linux / 容器实机验收 | 无 Docker、WSL Disabled |
| 4.2 | 真实 Linux 上验证备份恢复 | 同上 |

## 五、合规判断（接入前必须先过这一关）

`REQUIREMENTS.md` 第 4 节写着「不绕过付费权限、验证码或平台访问控制」。
拆解 159 个来源时，按这一条筛了一遍：

| 类别 | 判定 | 例子 |
|---|---|---|
| 官方/第三方 API Key | ✅ 可接 | `api-*` 全部 |
| 平台公开的匿名/免费额度 | ✅ 可接（上游主动提供） | `anon-ovh`、`kilo`、`pollinations`、`apk-metaso` 匿名档 |
| 用户自己账号的登录态 | ✅ 可接（用户自己的权益） | `wb-gateway`、`sub-*`、`apk-*`（需 Cookie/设备码） |
| 靠自报身份反复领取免费额度 | ❌ **不接** | `TecentHelp2Api` 那条 `kf.qq.com` 免登录通道 |

判断标准是**上游是否主动提供这个入口**，而不是「技术上能不能通」。
元宝那条免登录客服通道靠为每台设备伪造 `userid` 来「一人一号」领取额度，
这是绕过限制，即使技术上可行也不做。

> 这条判断会持续影响 C/D 档的取舍：某些平台「能用」的方式可能正好是被禁止的方式。
> 每接一个来源前，先确认凭据是**用户自己的权益**或**上游公开提供的额度**。

## 六、需要你决策的三件事

这三件不是我能替你定的，都会显著改变后续工作量：

1. **请求改写能力（param_override / think_tags / history_trim / sysprompt）要不要做？**
   - 做：能解决一批 D 档来源的兼容问题，也省 token；但这是主项目 2000 行的量。
   - 不做：那批来源在智能体场景下可能直接 400 不可用。
   - 我的建议：**只做 `param_override`**，其余三个是省 token 的优化，可后置。

2. **D 档 32 个要做几个？**
   - 我的建议：先做 `web-glm` 和 `apk-doubao` 各一个，验证 adapter 机制后再决定是否铺开。

3. **号池 / 降级链要不要？**
   - `REQUIREMENTS.md` 明确不做配额与多租户，我的建议是**不做**。
   - 但如果你有多个同平台账号想轮换，这个结论要改。

## 七、这份梳理的依据与边界

- **依据**：主项目 `aigw2/providers/*.toml`（159 个）、`参考项目全量解析-2026-10-19.md`（28 节）、
  本项目实际代码与测试。
- **不是联网探测**：「A 档零配置可接入」指本网关不需要改代码，不代表平台现在可用。
- **参考项目核对是静态的**：我按每节标题与正文描述提取平台，没有逐个读完 28 节的
  每一行实现细节。若某个参考项目覆盖的平台我没列到，请指出，我补。
- **凡未经本网关真实调用的来源，一律不能标「真实验收通过」**（`REQUIREMENTS.md` 第 10 条）。

# 主项目来源全量拆解 · 2026-11-15

把主项目 `aigw2/providers/` 里的**全部 159 个来源**逐条拆开，判定每个在
`gateway-next-recovery` 里落到哪一档，并说明差什么。

## 判定依据

主项目的 provider 是 `providers/*.toml`，字段包括 `id`、`base_url`、`auth`、
`format`、`upstream_kind`、`chat_path`、`models_path`、`signer`、`models_policy`。

两个决定性事实：

1. **`format` 全部是 `"openai"`**（159/159）。没有一家是别的请求/响应形状。
2. **132 个没有 `upstream_kind`**，即默认走 OpenAI 兼容字节透传；
   其余 27 个声明了私有协议。

也就是说，本项目的适配面比想象中窄得多——绝大多数来源只是「地址 + 凭据 + 模型清单」，
这正好是声明式 manifest 的适用范围。

## 分档结论

| 档次 | 数量 | 含义 | 落地方式 |
|---|---|---|---|
| **A** | 116 | 标准 OpenAI 兼容 API + `api_key`，无路径差异 | 面板添加来源即可，**零代码** |
| **B** | 7 | 仍走 OpenAI 透传，但路径/免凭据与默认不同 | 一个 `plugin.toml`，**零核心代码** |
| **C** | 4 | 凭据形态是 Cookie / 设备码，不是可粘贴的单一密钥 | 需要新的凭据录入方式 |
| **D** | 32 | 私有协议或需要请求签名 | 需要平台特化 adapter |

合计 116 + 7 + 4 + 32 = 159。

---

## A 档 · 116 个零代码可接入

判据：`upstream_kind` 缺省（OpenAI 透传）+ `auth = "api_key"` + 无自定义
`chat_path`/`models_path` + 有 `base_url` + 无 `signer`。

这些来源在面板里「添加来源」→ 填 `base_url` → 粘贴 API Key → 同步模型，即可工作。
新项目现有的 `openai-compatible` 内置 manifest 正好覆盖它们。

> **未做真实验收**：本表是**静态拆解**结论，不是逐条联网验证。每一行是否真的可用，
> 取决于用户手里有没有该平台的 Key、以及该平台当时是否还活着。按
> `REQUIREMENTS.md` 第 10 条，未实际调用的来源一律不能算「验收通过」。

| # | 来源 ID | 名称 | 认证 | 模型策略 | 静态模型数 |
|---|---|---|---|---|---|
| 1 | `api-302ai` | 302.AI 聚合 API | api_key | live | 7 |
| 2 | `api-agnes` | Agnes AI | api_key | live | 1 |
| 3 | `api-aihubmix` | AiHubMix | api_key | live | 0 |
| 4 | `api-aionly` | AIOnly | api_key | live | 0 |
| 5 | `api-alayanew` | AlayaNew | api_key | live | 0 |
| 6 | `api-alibaba-cloud` | Alibaba Cloud | api_key | live | 7 |
| 7 | `api-baichuan` | 百川智能 API | api_key | live | 0 |
| 8 | `api-bazaarlink` | BazaarLink | api_key | live | 14 |
| 9 | `api-bedrock` | Amazon Bedrock | api_key | live | 1 |
| 10 | `api-burncloud` | BurnCloud | api_key | live | 0 |
| 11 | `api-byteplus` | BytePlus Ark | api_key | live | 7 |
| 12 | `api-cerebras` | Cerebras | api_key | live | 6 |
| 13 | `api-cheaperinference` | Cheaper Inference | api_key | live | 1 |
| 14 | `api-cherryin` | CherryIN API | api_key | live | 5 |
| 15 | `api-chutes` | Chutes | api_key | live | 8 |
| 16 | `api-cloudflare` | Cloudflare Workers AI | api_key | live | 8 |
| 17 | `api-cohere` | Cohere | api_key | live | 4 |
| 18 | `api-dashscope` | 阿里云百炼 API | api_key | live | 15 |
| 19 | `api-deepinfra` | DeepInfra | api_key | live | 1 |
| 20 | `api-deepseek` | DeepSeek 官方 API | api_key | live | 6 |
| 21 | `api-dmxapi` | DMXAPI | api_key | live | 0 |
| 22 | `api-experiential` | Experiential Labs | api_key | live | 1 |
| 23 | `api-featherless` | Featherless AI | api_key | live | 8 |
| 24 | `api-fireworks` | Fireworks AI | api_key | live | 6 |
| 25 | `api-gateway` | Vercel AI Gateway | api_key | live | 0 |
| 26 | `api-groq` | Groq API | api_key | live | 4 |
| 27 | `api-huggingface` | HuggingFace Inference | api_key | live | 8 |
| 28 | `api-hyperbolic` | Hyperbolic AI | api_key | live | 8 |
| 29 | `api-jina` | Jina AI | api_key | live | 0 |
| 30 | `api-kimchi` | Kimchi | api_key | live | 8 |
| 31 | `api-lanyun` | 蓝耘（LANYUN）MaaS | api_key | live | 8 |
| 32 | `api-lightning` | Lightning AI | api_key | live | 1 |
| 33 | `api-llm7` | LLM7.io | api_key | live | 8 |
| 34 | `api-longcat` | 美团 LongCat | api_key | live | 1 |
| 35 | `api-minimax-global` | MiniMax 国际站 | api_key | live | 3 |
| 36 | `api-minimax` | MiniMax API | api_key | live | 4 |
| 37 | `api-mistral-codestral` | Mistral Codestral | api_key | none | 1 |
| 38 | `api-mistral` | Mistral AI | api_key | live | 0 |
| 39 | `api-modelscope` | 魔搭 ModelScope API | api_key | live | 8 |
| 40 | `api-moonshot-global` | Kimi 国际站（Moonshot AI） | api_key | live | 4 |
| 41 | `api-moonshot` | Kimi 月之暗面 API | api_key | live | 7 |
| 42 | `api-morph` | Morph LLM | api_key | live | 6 |
| 43 | `api-nararoute` | NaraRoute | api_key | live | 1 |
| 44 | `api-nebius` | Nebius Token Factory | api_key | live | 2 |
| 45 | `api-nous` | Nous Portal | api_key | live | 0 |
| 46 | `api-novita` | Novita AI | api_key | live | 1 |
| 47 | `api-nvidia` | NVIDIA NIM | api_key | live | 8 |
| 48 | `api-ocoolai` | ocoolAI | api_key | live | 0 |
| 49 | `api-ollama-cloud` | Ollama Cloud | api_key | live | 8 |
| 50 | `api-openrouter` | OpenRouter API | api_key | live | 9 |
| 51 | `api-opper` | Opper | api_key | live | 1 |
| 52 | `api-orcarouter` | OrcaRouter | api_key | live | 1 |
| 53 | `api-perplexity` | Perplexity 官方 API | api_key | static | 5 |
| 54 | `api-ph8` | PH8 | api_key | live | 0 |
| 55 | `api-poe` | Poe API | api_key | live | 10 |
| 56 | `api-poolside` | Poolside AI | api_key | live | 2 |
| 57 | `api-ppio` | PPIO 派欧云 API | api_key | live | 7 |
| 58 | `api-qianfan` | 百度千帆 API | api_key | live | 7 |
| 59 | `api-qiniu` | 七牛云 AI 推理 | api_key | live | 8 |
| 60 | `api-qwencloud-coding` | QwenCloud Coding Plan | api_key | live | 7 |
| 61 | `api-qwencloud` | QwenCloud Token Plan | api_key | live | 6 |
| 62 | `api-radeon-cloud` | AMD Radeon Cloud | api_key | live | 6 |
| 63 | `api-river` | River | api_key | live | 0 |
| 64 | `api-sambanova` | SambaNova | api_key | live | 1 |
| 65 | `api-scaleway` | Scaleway | api_key | live | 1 |
| 66 | `api-siliconflow` | SiliconFlow | api_key | live | 17 |
| 67 | `api-sophnet` | SophNet 算力科技 | api_key | live | 2 |
| 68 | `api-stepfun` | 阶跃星辰 API | api_key | live | 4 |
| 69 | `api-tencent` | Tencent Hunyuan | api_key | live | 2 |
| 70 | `api-together` | Together AI | api_key | live | 7 |
| 71 | `api-tokendance` | TokenDance | api_key | live | 0 |
| 72 | `api-tokenhub` | 腾讯 TokenHub（MaaS） | api_key | live | 7 |
| 73 | `api-tokenrouter` | TokenRouter | api_key | live | 22 |
| 74 | `api-venice` | Venice AI | api_key | live | 9 |
| 75 | `api-volcengine` | 火山方舟 API | api_key | live | 9 |
| 76 | `api-voyageai` | Voyage AI | api_key | none | 0 |
| 77 | `api-wafer` | Wafer | api_key | live | 1 |
| 78 | `api-wandb` | W&B Inference | api_key | live | 1 |
| 79 | `api-xfyun` | 讯飞星辰 MaaS API | api_key | live | 0 |
| 80 | `api-xiaomi-tokenplan` | Xiaomi MiMo Token Plan | api_key | live | 5 |
| 81 | `api-xirang` | 天翼云 息壤 | api_key | live | 0 |
| 82 | `api-xkiro` | xKiro | api_key | live | 1 |
| 83 | `api-zai` | Z.AI 国际站 API（GLM） | api_key | static | 9 |
| 84 | `api-zenmux` | ZenMux | api_key | live | 8 |
| 85 | `api-zhipu` | 智谱 BigModel API | api_key | live | 8 |
| 86 | `codex` | Codex（自有 Key） | api_key | static | 2 |
| 87 | `free-agentrouter` | AgentRouter（公益） | api_key | live | 0 |
| 88 | `free-anyrouter` | AnyRouter（公益） | api_key | live | 0 |
| 89 | `free-berf` | BER分公益站（公益） | api_key | live | 8 |
| 90 | `free-cmapi` | CM-API 公益站（公益） | api_key | live | 7 |
| 91 | `free-hkai` | hkai（公益） | api_key | live | 1 |
| 92 | `free-huan` | Huan API（公益） | api_key | live | 0 |
| 93 | `free-kemeng` | 可萌中转站（公益） | api_key | live | 12 |
| 94 | `free-kuaipao` | 快跑 API（公益） | api_key | live | 12 |
| 95 | `free-naixi` | 奶昔 New API（公益） | api_key | live | 0 |
| 96 | `free-newapi` | New API 福利站（公益） | api_key | live | 0 |
| 97 | `free-nuomiaomiao` | 糯喵喵 AI 驿站（公益） | api_key | live | 0 |
| 98 | `free-onomeo` | onomeo（公益） | api_key | live | 0 |
| 99 | `free-pmapi` | PM-API（公益） | api_key | live | 0 |
| 100 | `free-pomelo` | Pomelo（公益） | api_key | live | 5 |
| 101 | `free-token` | Token 能量站（公益） | api_key | live | 12 |
| 102 | `free-vsllm` | 维云模型（公益） | api_key | live | 12 |
| 103 | `free-zerocat` | ZeroCat（公益） | api_key | live | 12 |
| 104 | `kimi-code` | Kimi Coding（直连端点） | api_key | static | 1 |
| 105 | `lobster` | 网易 Lobster AI（有道龙虾） | api_key | static | 5 |
| 106 | `minimax` | MiniMax Code（网页版·设备码） | api_key | live | 4 |
| 107 | `search1api` | Search1API（联网搜索） | api_key | static | 6 |
| 108 | `sub-claude` | Anthropic Claude Code | api_key | live | 3 |
| 109 | `sub-codex` | OpenAI Codex | api_key | live | 11 |
| 110 | `sub-copilot` | GitHub Copilot | api_key | live | 0 |
| 111 | `sub-factory` | Factory（Droid） | api_key | live | 0 |
| 112 | `sub-grok` | xAI Grok | api_key | live | 6 |
| 113 | `sub-kimi-ai` | Kimi Code 国际站 | api_key | live | 7 |
| 114 | `sub-kimi` | Kimi Code 国内站 | api_key | live | 8 |
| 115 | `sub-meta` | Meta Muse | api_key | static | 1 |
| 116 | `sub-zed` | Zed（Zed 托管模型） | api_key | live | 0 |
---

## B 档 · 7 个需要一个 manifest

判据：仍走 OpenAI 兼容透传，但至少有一项与默认不同——自定义路径、或免凭据。

这些**不需要改核心代码**，写一个 `plugin.toml` 声明 `protocol_profile` 即可。
新项目已经具备全部所需能力（`chat_path`、`models_path`、`auth_placement`）。

**已落地**：7 个 manifest 全部写入 `examples/plugins/`（`gemini-aistudio`、
`qwenwork`、`zcode-china`、`zcode-intl`、`ovh-anon`、`pollinations`、`kilo-gateway`），
真实二进制加载结果：7/7 `runnable=true`，`skipped` 为空。

其中 **`ovh-anon` 已做真实验收**（2026-11-15，经本网关）：

```text
probe: 200 reachable=true auth=ok models_endpoint=ok model_count=21
chat : 200 content="OK" finish_reason=stop usage=42/2/44
```

这条证明 manifest 的路径拼接正确，也顺带证明 `auth_placement = "none"` 的
免凭据来源可以工作。其余 6 个仍需各自的真实凭据才能验收。

| # | 来源 ID | 名称 | 认证 | 与默认的差异 |
|---|---|---|---|---|
| 1 | `anon-ovh` | OVHcloud AI Endpoints（免 Key 匿名） | anon | chat_path=`/chat/completions`; models_path=`/models`; 免凭据 |
| 2 | `api-gemini` | Google Gemini（AI Studio） | api_key | chat_path=`/v1beta/openai/chat/completions`; models_path=`/v1beta/models` |
| 3 | `apk-qwenwork` | 千问办公 QwenWork（阿里） | api_key | chat_path=`/api/v1/chat/completions`; models_path=`/api/v1/models` |
| 4 | `kilo` | Kilo Gateway（免凭据免费池） | anon | models_path=`/models`; 免凭据 |
| 5 | `pollinations` | Pollinations（免密车道） | anon | chat_path=`/openai`; 免凭据 |
| 6 | `sub-zcode-intl` | ZCode 国际站（订阅） | api_key | models_path=`/models` |
| 7 | `sub-zcode` | ZCode 国内站（订阅） | api_key | models_path=`/models` |
---

## C 档 · 4 个缺凭据录入方式

判据：`auth` 是 `cookie` 或 `o_auth_device`，即凭据不是一个可粘贴的字符串，
而是一整段 Cookie 头或需要设备码流程。

**这是新项目当前真正的缺口**，但缺口很窄：它缺的不是协议适配，而是
「把一段 Cookie 安全地录进来并作为请求头发出」这一件事。新项目的
`AuthPlacement::Header` 已经能发自定义头，缺的是**录入与保管的入口**。

> 主项目对这 4 个的实现（`auth_login.rs` 5311 行 + 各平台模块）包含扫码、
> Cookie 交换、平台私有的登录态语义。这些属于**平台差异**，按
> `ARCHITECTURE.md`「平台差异进接入模块」的原则不应搬进核心。

| # | 来源 ID | 名称 | 认证 | 缺的能力 |
|---|---|---|---|---|
| 1 | `apk-nano` | 纳米 AI（360） | cookie | Cookie 头的录入与保管 |
| 2 | `apk-raccoon` | 小浣熊（网页版） | qr_scan | 设备码授权流程 |
| 3 | `apk-wps` | WPS AI（金山办公） | cookie | Cookie 头的录入与保管 |
| 4 | `cline` | Cline（WorkOS 设备码） | o_auth_device | 设备码授权流程 |
---

## D 档 · 32 个需要平台特化 adapter

判据：声明了私有 `upstream_kind`、或需要请求签名（`signer`）、或没有固定端点。

**这 32 个不应该用 manifest 硬凑。** 新项目对这类来源的现有立场是：声明式
描述符表达不了「私有协议」和「请求签名」，硬塞进去只会得到一个看起来能接入、
实际调用就失败的假能力——正是 `ARCHITECTURE.md` 明令禁止的。

它们的正确落地方式是**逐平台实现 adapter**，一次一个，各自配端到端测试。
按主项目的代码量估计，单个平台在 700–1500 行之间（`qoder.rs` 1470、
`orcaterm.rs` 1386、`trae.rs` 1227），且需要真实的账号才能验收。

| # | 来源 ID | 名称 | 协议 | 认证 | 为什么不能只靠 manifest |
|---|---|---|---|---|---|
| 1 | `anon-zen` | Our Free Model（OpenCode Zen 免 Key 车道） | `opencode` | anon | 私有协议 `opencode` |
| 2 | `api-commandcode` | Command Code | `commandcode` | api_key | 私有协议 `commandcode` |
| 3 | `api-officeace` | OfficeAce（华为云果办） | `openai` | api_key | 需要请求签名 |
| 4 | `apk-accio-cn` | Accio 大陆站（阿里 Phoenix） | `accio` | api_key | 私有协议 `accio` |
| 5 | `apk-accio` | Accio（阿里 Phoenix） | `accio` | api_key | 私有协议 `accio` |
| 6 | `apk-antigravity` | Antigravity / Google Cloud Code | `cloudcode` | cookie | 私有协议 `cloudcode` |
| 7 | `apk-autoclaw-intl` | AutoClaw（国际版） | `autoclaw` | api_key | 私有协议 `autoclaw` |
| 8 | `apk-autoclaw` | AutoClaw（智谱国内版） | `autoclaw` | api_key | 私有协议 `autoclaw` |
| 9 | `apk-coze` | 扣子 Coze（开放平台 bot） | `coze` | api_key | 私有协议 `coze` |
| 10 | `apk-doubao` | 豆包 网页版 | `doubao` | qr_scan | 私有协议 `doubao` |
| 11 | `apk-kuku` | 库库 AI（百度文库） | `kuku` | qr_scan | 私有协议 `kuku` |
| 12 | `apk-loomy` | Loomy 讯飞（模型网关） | `openai` | api_key | 需要请求签名 |
| 13 | `apk-metaso` | 秘塔 AI 搜索 | `metaso` | cookie | 私有协议 `metaso` |
| 14 | `apk-orcaterm` | OrcaTerm（腾讯遨驰） | `orcaterm` | api_key | 私有协议 `orcaterm` |
| 15 | `apk-qoder` | Qoder（阿里桌面端，原通义灵码国际版） | `qoder` | api_key | 私有协议 `qoder` |
| 16 | `apk-trae` | Trae SOLO（跳转登录） | `trae` | api_key | 私有协议 `trae` |
| 17 | `apk-yuanbao` | 腾讯元宝（网页版） | `yuanbao` | cookie | 私有协议 `yuanbao` |
| 18 | `codearts` | 华为云 CodeArts | `openai` | api_key | 需要请求签名 |
| 19 | `joycode` | 京东云 JoyCode | `joycode` | api_key | 私有协议 `joycode` |
| 20 | `mimo` | 小米 MiMo（AISTUDIO 网页） | `mimo` | cookie | 私有协议 `mimo` |
| 21 | `sub-antigravity` | Google Antigravity | `cloudcode` | api_key | 私有协议 `cloudcode` |
| 22 | `sub-devin` | Devin（Cognition 会话型 Agent） | `devin` | api_key | 私有协议 `devin` |
| 23 | `sub-kiro` | Kiro（AWS CodeWhisperer / Amazon Q） | `kiro` | cookie | 私有协议 `kiro` |
| 24 | `wb-gateway-intl` | WorkBuddy 国际站 | `openai` | o_auth_device | 需要请求签名 |
| 25 | `wb-gateway` | WorkBuddy 国内站 | `openai` | o_auth_device | 需要请求签名 |
| 26 | `web-deepseek` | DeepSeek 网页版（chat.deepseek.com） | `deepseek-web` | api_key | 私有协议 `deepseek-web` |
| 27 | `web-glm` | 智谱清言（glm2api 逆向） | `chatglm` | cookie | 私有协议 `chatglm` |
| 28 | `web-monkeycode-intl` | MonkeyCode（国际站） | `monkeycode` | cookie | 私有协议 `monkeycode` |
| 29 | `web-monkeycode` | MonkeyCode（国内站） | `monkeycode` | cookie | 私有协议 `monkeycode` |
| 30 | `web-qoder` | Qoder（直连模型端点） | `qoder` | api_key | 私有协议 `qoder` |
| 31 | `web-qwen` | Qwen AI 国际版（网页） | `qwen-web` | cookie | 私有协议 `qwen-web` |
| 32 | `web-trae` | Trae SOLO（粘贴 Token） | `trae` | api_key | 私有协议 `trae` |
---

## 与三种来源类型的关系

`REQUIREMENTS.md` 把来源分成三类。主项目的 159 个来源按这个口径归位：

| 来源类型 | 主项目里的代表 | 数量 | 本项目状态 |
|---|---|---|---|
| **API 来源** | `api-*`、`free-*` 里的官方/第三方 OpenAI 兼容 | 123 | A/B 档，已具备能力 |
| **订阅来源** | `sub-*`（zcode、antigravity、kiro、devin 等） | 14 | 通用 OAuth2 + `claude_code` 预设已就绪；真实账号未验 |
| **客户端反代来源** | `wb-gateway*`、`apk-*`、`web-*`（网页版逆向） | 22 | `client-relay-v2` 已真实验收（WorkBuddy） |

> 注意归类口径差异：主项目按「官方/公益/网页版/APP」分目录，本项目按
> 「凭据从哪里来」分三类。比如 `web-deepseek` 在主项目是「网页版」，
> 在本项目属于**客户端反代**——它是一条已被浏览器授权的中继接口。

## 下一步建议（按性价比排序）

1. **把 B 档 7 个写成 manifest**，放进 `examples/plugins/`。成本极低，
   立刻把可接入来源从 1 个变成 8 个。但每个仍需真实凭据才能验收。
2. **补 C 档的 Cookie 录入入口**。这是唯一「协议已通、只差录入」的缺口，
   动一处 `auth_schema` + 前端一个输入框即可，不应引入平台特化代码。
3. **D 档按需逐个做**。不建议一次铺开 32 个：每个都要真实账号验证，
   而且主项目里已有 6 个平台（`anon-zen` 403、`apk-raccoon` 401 等）
   实测是失效的。

## 必须说清的限制

- 本文件是**静态拆解**，数据来自 `aigw2/providers/*.toml` 的字段，不是联网探测结果。
- 「A 档零代码可接入」的意思是**本项目不需要改代码**，不等于该平台现在可用。
- 主项目自己的 `notes` 里就记录了若干来源已失效（域名不可达、403、401），
  那些在我方同样不会可用，除非上游恢复。
- 任何一个来源要标「真实验收通过」，都必须有一次经本网关发出的真实调用。

# Provider / D 档接入状态复核（2026-11-24）

> 由只读调研生成；判定口径与逐条证据保留在下文。不把「有 manifest」写成「已真实可用」。

---

只读调研完成，未修改任何文件。

## 口径与证据路径

绝对路径根：

- `OLD = C:/Users/liang.zhao/Downloads/网关项目/aigw2/providers`
- `REC = C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery`

A 表证据缩写：

- `t=a,b,c,d`：`OLD/<id>.toml` 的 `id/name/base_url/auth` 行号。
- `m=N`：`REC/examples/providers/<id>/provider.toml:N` 的 `plugin_id`。
- `plugin.toml:N`：`REC/examples/plugins/<该 manifest 的 plugin_id>/plugin.toml:N`。
- `xxx.rs:N`：`REC/crates/gateway-relay/src/adapters/xxx.rs:N`。
- 其他文档路径均相对 `REC`。

判定口径：

- 已接入：有 provider manifest，且绑定可用 adapter：builtin adapter 或 OpenAI-compatible 默认实现。
- 明确不做：有仓库文档明确裁决“不做”，即使代码/manifest 存在也按裁决归类。
- 待接入：缺 manifest，或 manifest/文档表明仍缺所需 adapter。

---

## A) 159 个 provider 分类统计

| 分类 | 数量 |
|---|---:|
| 已接入 | 153 |
| 明确不做 | 3 |
| 待接入 | 3 |
| 合计 | 159 |

例外项汇总：

| id | 分类 | 理由 | 证据 |
|---|---|---|---|
| `anon-zen` | 明确不做 | 403 车道级封锁，且 remediation 最终裁决不做；虽已有 `opencode` adapter/manifest，但按裁决归类 | `SOURCE-MATRIX.md:28,104`；`REMEDIATION-2026-11-18.md:83-87` |
| `apk-nano` | 明确不做 | 无对话接口，最终裁决不做 | `ONBOARDING-PLAN-2026-11-15.md:35`；`REMEDIATION-2026-11-18.md:65-69` |
| `apk-wps` | 明确不做 | 无对话接口，最终裁决不做 | `ONBOARDING-PLAN-2026-11-15.md:35`；`REMEDIATION-2026-11-18.md:65-69` |
| `api-cloudflare` | 待接入 | 无 recovery manifest；`base_url=@cloudflare_ai_url` 是占位符，需操作员填 account id | `CHANGELOG.md:1336`；OLD `api-cloudflare.toml:9-19` |
| `api-officeace` | 待接入 | 无 recovery manifest；`base_url=@officeace_base_url` 是占位符，需操作员自建地址 | `CHANGELOG.md:1336,1732`；OLD `api-officeace.toml:8-16` |
| `codearts` | 待接入 | 有 manifest 但仍绑 `openai-compatible`；文档明确需要专用 HMAC adapter，注册表无 codearts | `examples/providers/codearts/provider.toml:8`；`ONBOARDING-PLAN-2026-11-15.md:30,134,142`；`adapters/mod.rs:391-421` |

### A) 全量 CSV

```csv
id,name,base_url,auth_kind,classification,reason,evidence
anon-ovh,OVHcloud AI Endpoints（免 Key 匿名）,https://oai.endpoints.kepler.ai.cloud.ovh.net/v1,anon,已接入,plugin ovh-anon: OpenAI-compatible,"t=13,14,19,18;m=8;plugin.toml:12;README.md:24"
anon-zen,Our Free Model（OpenCode Zen 免 Key 车道）,https://opencode.ai,anon,明确不做,403 车道级封锁，裁决不做,"t=8,9,14,13;SOURCE-MATRIX.md:28,104;REMEDIATION-2026-11-18.md:83-87"
api-302ai,302.AI 聚合 API,https://api.302.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-agnes,Agnes AI,https://apihub.agnes-ai.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-aihubmix,AiHubMix,https://aihubmix.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-aionly,AIOnly,https://api.aiionly.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-alayanew,AlayaNew,https://deepseek.alayanew.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-alibaba-cloud,Alibaba Cloud,https://dashscope-intl.aliyuncs.com/compatible-mode/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-baichuan,百川智能 API,https://api.baichuan-ai.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-bazaarlink,BazaarLink,https://bazaarlink.ai/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-bedrock,Amazon Bedrock,https://bedrock-mantle.us-east-1.api.aws/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-burncloud,BurnCloud,https://ai.burncloud.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-byteplus,BytePlus Ark,https://ark.ap-southeast.bytepluses.com/api/coding/v3,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-cerebras,Cerebras,https://api.cerebras.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-cheaperinference,Cheaper Inference,https://api.cheaperinference.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-cherryin,CherryIN API,https://open.cherryin.net/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-chutes,Chutes,https://llm.chutes.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-cloudflare,Cloudflare Workers AI,@cloudflare_ai_url,api_key,待接入,无 provider manifest；@cloudflare_ai_url 需操作员填,"t=3,4,19,8;CHANGELOG.md:1336;api-cloudflare.toml:9-19"
api-cohere,Cohere,https://api.cohere.ai/compatibility/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-commandcode,Command Code,https://api.commandcode.ai,api_key,已接入,专用 builtin adapter commandcode,"t=4,5,10,9;m=9;plugin.toml:16,64;commandcode.rs:45"
api-dashscope,阿里云百炼 API,https://dashscope.aliyuncs.com/compatible-mode/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-deepinfra,DeepInfra,https://api.deepinfra.com/v1/openai,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-deepseek,DeepSeek 官方 API,https://api.deepseek.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-dmxapi,DMXAPI,https://www.dmxapi.cn/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-experiential,Experiential Labs,https://api.experientiallabs.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-featherless,Featherless AI,https://api.featherless.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-fireworks,Fireworks AI,https://api.fireworks.ai/inference/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-gateway,Vercel AI Gateway,https://ai-gateway.vercel.sh/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-gemini,Google Gemini（AI Studio）,https://generativelanguage.googleapis.com,api_key,已接入,plugin gemini-aistudio: OpenAI-compatible,"t=3,4,14,8;m=9;plugin.toml:12;README.md:24"
api-groq,Groq API,https://api.groq.com/openai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-huggingface,HuggingFace Inference,https://router.huggingface.co/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-hyperbolic,Hyperbolic AI,https://api.hyperbolic.xyz/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-jina,Jina AI,https://api.jina.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-kimchi,Kimchi,https://llm.kimchi.dev/openai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-lanyun,蓝耘（LANYUN）MaaS,https://maas-api.lanyun.net/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-lightning,Lightning AI,https://lightning.ai/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-llm7,LLM7.io,https://api.llm7.io/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-longcat,美团 LongCat,https://api.longcat.chat/openai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,15,8;m=9;README.md:24"
api-minimax-global,MiniMax 国际站,https://api.minimax.io/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-minimax,MiniMax API,https://api.minimax.chat/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-mistral-codestral,Mistral Codestral,https://codestral.mistral.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-mistral,Mistral AI,https://api.mistral.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-modelscope,魔搭 ModelScope API,https://api-inference.modelscope.cn/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-moonshot-global,Kimi 国际站（Moonshot AI）,https://api.moonshot.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-moonshot,Kimi 月之暗面 API,https://api.moonshot.cn/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-morph,Morph LLM,https://api.morphllm.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-nararoute,NaraRoute,https://router.bynara.id/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-nebius,Nebius Token Factory,https://api.tokenfactory.nebius.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-nous,Nous Portal,https://inference-api.nousresearch.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=10,11,16,15;m=9;README.md:24"
api-novita,Novita AI,https://api.novita.ai/openai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-nvidia,NVIDIA NIM,https://integrate.api.nvidia.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-ocoolai,ocoolAI,https://api.ocoolai.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-officeace,OfficeAce（华为云果办）,@officeace_base_url,api_key,待接入,无 provider manifest；@officeace_base_url 需操作员填,"t=3,4,16,10;CHANGELOG.md:1336,1732;api-officeace.toml:8-16"
api-ollama-cloud,Ollama Cloud,https://ollama.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-openrouter,OpenRouter API,https://openrouter.ai/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-opper,Opper,https://api.opper.ai/v3/compat,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-orcarouter,OrcaRouter,https://api.orcarouter.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-perplexity,Perplexity 官方 API,https://api.perplexity.ai,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-ph8,PH8,https://ph8.co/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-poe,Poe API,https://api.poe.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-poolside,Poolside AI,https://inference.poolside.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-ppio,PPIO 派欧云 API,https://api.ppinfra.com/v3/openai,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-qianfan,百度千帆 API,https://qianfan.baidubce.com/v2,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-qiniu,七牛云 AI 推理,https://api.qnaigc.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-qwencloud-coding,QwenCloud Coding Plan,https://coding-intl.dashscope.aliyuncs.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-qwencloud,QwenCloud Token Plan,https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-radeon-cloud,AMD Radeon Cloud,https://developer.amd.com.cn/radeon/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-river,River,https://api.river.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=7,8,13,12;m=9;README.md:24"
api-sambanova,SambaNova,https://api.sambanova.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-scaleway,Scaleway,https://api.scaleway.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-siliconflow,SiliconFlow,https://api.siliconflow.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-sophnet,SophNet 算力科技,https://www.sophnet.com/api/open-apis/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-stepfun,阶跃星辰 API,https://api.stepfun.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-tencent,Tencent Hunyuan,https://api.hunyuan.cloud.tencent.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-together,Together AI,https://api.together.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-tokendance,TokenDance,https://tokendance.space/gateway/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-tokenhub,腾讯 TokenHub（MaaS）,https://tokenhub.tencentmaas.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-tokenrouter,TokenRouter,https://api.tokenrouter.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-venice,Venice AI,https://api.venice.ai/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-volcengine,火山方舟 API,https://ark.cn-beijing.volces.com/api/v3,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-voyageai,Voyage AI,https://api.voyageai.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-wafer,Wafer,https://pass.wafer.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-wandb,W&B Inference,https://api.inference.wandb.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-xfyun,讯飞星辰 MaaS API,https://spark-api-open.xf-yun.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-xiaomi-tokenplan,Xiaomi MiMo Token Plan,https://token-plan-sgp.xiaomimimo.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-xirang,天翼云 息壤,https://wishub-x1.ctyun.cn/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-xkiro,xKiro,https://api.xkiro.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-zai,Z.AI 国际站 API（GLM）,https://api.z.ai/api/paas/v4,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-zenmux,ZenMux,https://zenmux.ai/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
api-zhipu,智谱 BigModel API,https://open.bigmodel.cn/api/paas/v4,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,14,8;m=9;README.md:24"
apk-accio-cn,Accio 大陆站（阿里 Phoenix）,https://phoenix-gw.alibaba.com/api/adk/llm,api_key,已接入,专用 builtin adapter accio,"t=7,8,14,13;m=9;plugin.toml:17,66;accio.rs:100"
apk-accio,Accio（阿里 Phoenix）,https://phoenix-gw.alibaba.com/api/adk/llm,api_key,已接入,专用 builtin adapter accio,"t=3,4,10,9;m=9;plugin.toml:17,66;accio.rs:100"
apk-antigravity,Antigravity / Google Cloud Code,https://daily-cloudcode-pa.googleapis.com,cookie,已接入,专用 builtin adapter cloudcode,"t=3,4,9,8;m=9;plugin.toml:14,62;cloudcode.rs:128"
apk-autoclaw-intl,AutoClaw（国际版）,https://autoglm-api.autoglm.ai/autoclaw-proxy/proxy/autoclaw,api_key,已接入,专用 builtin adapter autoclaw,"t=3,4,10,9;m=9;plugin.toml:18,65;autoclaw.rs:138"
apk-autoclaw,AutoClaw（智谱国内版）,https://autoglm-acceleration-api.zhipuai.cn/autoclaw-proxy/proxy/autoclaw,api_key,已接入,专用 builtin adapter autoclaw,"t=3,4,10,9;m=9;plugin.toml:18,65;autoclaw.rs:138"
apk-coze,扣子 Coze（开放平台 bot）,https://api.coze.cn,api_key,已接入,专用 builtin adapter coze,"t=6,7,12,11;m=31;plugin.toml:18,67;coze.rs:92"
apk-doubao,豆包 网页版,https://www.doubao.com,qr_scan,已接入,专用 builtin adapter doubao,"t=5,6,12,10;m=9;plugin.toml:16,63;doubao.rs:125"
apk-kuku,库库 AI（百度文库）,https://kuku.baidu.com,qr_scan,已接入,专用 builtin adapter kuku,"t=5,6,12,10;m=9;plugin.toml:19,66;kuku.rs:421"
apk-loomy,Loomy 讯飞（模型网关）,https://loomyad.xunfei.cn/api/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=7,8,23,17;m=17;README.md:24"
apk-metaso,秘塔 AI 搜索,https://metaso.cn,cookie,已接入,专用 builtin adapter metaso,"t=5,6,15,11;m=29;plugin.toml:13,60;metaso.rs:136"
apk-nano,纳米 AI（360）,https://www.n.cn,cookie,明确不做,无对话接口，裁决不做,"t=4,5,10,9;ONBOARDING-PLAN-2026-11-15.md:35;REMEDIATION-2026-11-18.md:65-69"
apk-orcaterm,OrcaTerm（腾讯遨驰）,https://lightai.cloud.tencent.com,api_key,已接入,专用 builtin adapter orcaterm,"t=3,4,18,17;m=9;plugin.toml:17,65;orcaterm.rs:46"
apk-qoder,Qoder（阿里桌面端，原通义灵码国际版）,https://api1.qoder.sh,api_key,已接入,专用 builtin adapter qoder,"t=3,4,10,8;m=9;plugin.toml:19,66;qoder.rs:223"
apk-qwenwork,千问办公 QwenWork（阿里）,https://qwenwork.cn,api_key,已接入,OpenAI-compatible 默认实现,"t=4,5,10,9;m=9;README.md:24"
apk-raccoon,小浣熊（网页版）,https://xiaohuanxiong.com,qr_scan,已接入,OpenAI-compatible 默认实现,"t=4,5,11,9;m=9;README.md:24"
apk-trae,Trae SOLO（跳转登录）,https://trae-api-cn.mchost.guru,api_key,已接入,专用 builtin adapter trae,"t=5,6,11,10;m=9;plugin.toml:19,67;trae.rs:97"
apk-wps,WPS AI（金山办公）,https://www.wps.cn,cookie,明确不做,无对话接口，裁决不做,"t=4,5,10,9;ONBOARDING-PLAN-2026-11-15.md:35;REMEDIATION-2026-11-18.md:65-69"
apk-yuanbao,腾讯元宝（网页版）,https://yuanbao.tencent.com,cookie,已接入,专用 builtin adapter yuanbao,"t=5,6,11,10;m=9;plugin.toml:13,60;yuanbao.rs:69"
cline,Cline（WorkOS 设备码）,https://api.cline.bot/api/v1,o_auth_device,已接入,plugin cline: OpenAI-compatible,"t=2,4,5,8;m=8;plugin.toml:18;README.md:24"
codearts,华为云 CodeArts,https://snap-access.cn-north-4.myhuaweicloud.com,api_key,待接入,有 manifest 但仍 openai-compatible；文档要求专用 HMAC adapter,"t=4,5,9,8;provider.toml:8;ONBOARDING-PLAN-2026-11-15.md:30,134,142;adapters/mod.rs:391-421"
codex,Codex（自有 Key）,https://api.openai.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=8;README.md:24"
free-agentrouter,AgentRouter（公益）,https://agentrouter.org/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-anyrouter,AnyRouter（公益）,https://anyrouter.top/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-berf,BER分公益站（公益）,https://ai.berf1.cn/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-cmapi,CM-API 公益站（公益）,https://api.chengmo.cc.cd/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-hkai,hkai（公益）,https://share.hkai25.top/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-huan,Huan API（公益）,https://ai.huan666.de/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-kemeng,可萌中转站（公益）,https://api456.me/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-kuaipao,快跑 API（公益）,https://kuaipao.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-naixi,奶昔 New API（公益）,https://newapi.naixi.net/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-newapi,New API 福利站（公益）,https://new-api.abrdns.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-nuomiaomiao,糯喵喵 AI 驿站（公益）,https://ai.yangwj.me/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-onomeo,onomeo（公益）,https://onomeo.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-pmapi,PM-API（公益）,https://xn--wnup5g6so4wn.de5.net/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-pomelo,Pomelo（公益）,https://api.67.si/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-token,Token 能量站（公益）,https://factory.pub/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-vsllm,维云模型（公益）,https://vsllm.cc/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
free-zerocat,ZeroCat（公益）,https://zero.cat/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=9;README.md:24"
joycode,京东云 JoyCode,https://api-ai.jd.com/v1,api_key,已接入,plugin joycode: OpenAI-compatible,"t=8,9,14,13;m=9;plugin.toml:17;README.md:24"
kilo,Kilo Gateway（免凭据免费池）,https://api.kilo.ai/api/gateway,anon,已接入,plugin kilo-gateway: OpenAI-compatible,"t=4,5,10,9;m=8;plugin.toml:12;README.md:24"
kimi-code,Kimi Coding（直连端点）,https://api.kimi.com/coding/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=3,4,9,8;m=8;README.md:24"
lobster,网易 Lobster AI（有道龙虾）,https://lobsterai-server.youdao.com/api/proxy/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=6,7,12,11;m=9;README.md:24"
mimo,小米 MiMo（AISTUDIO 网页）,https://aistudio.xiaomimimo.com,cookie,已接入,专用 builtin adapter mimo,"t=4,5,10,9;m=9;plugin.toml:20,68;mimo.rs:31"
minimax,MiniMax Code（网页版·设备码）,https://agent.minimax.cn/v1,api_key,已接入,专用 builtin adapter monkeycode,"t=3,4,9,8;m=9;plugin.toml:21,68;monkeycode.rs:282"
pollinations,Pollinations（免密车道）,https://text.pollinations.ai,anon,已接入,plugin pollinations: OpenAI-compatible,"t=4,5,10,9;m=8;plugin.toml:12;README.md:24"
search1api,Search1API（联网搜索）,https://api.search1api.com,api_key,已接入,OpenAI-compatible 默认实现,"t=11,12,17,16;m=9;README.md:24"
sub-antigravity,Google Antigravity,https://daily-cloudcode-pa.googleapis.com,api_key,已接入,专用 builtin adapter cloudcode,"t=4,5,11,10;m=9;plugin.toml:14,62;cloudcode.rs:128"
sub-claude,Anthropic Claude Code,https://api.anthropic.com/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=4,5,11,10;m=9;README.md:24"
sub-codex,OpenAI Codex,https://api.openai.com/v1,api_key,已接入,plugin codex: OpenAI-compatible,"t=4,5,11,10;m=9;plugin.toml:11;README.md:24"
sub-copilot,GitHub Copilot,https://api.githubcopilot.com,api_key,已接入,OpenAI-compatible 默认实现,"t=5,6,11,10;m=9;README.md:24"
sub-devin,Devin（Cognition 会话型 Agent）,https://api.devin.ai/v1,api_key,已接入,专用 builtin adapter devin,"t=5,6,12,11;m=9;plugin.toml:12,60;devin.rs:79"
sub-factory,Factory（Droid）,https://api.factory.ai,api_key,已接入,OpenAI-compatible 默认实现,"t=7,8,13,12;m=9;README.md:24"
sub-grok,xAI Grok,https://api.x.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=4,5,11,10;m=9;README.md:24"
sub-kimi-ai,Kimi Code 国际站,https://api.kimi.ai/coding/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=4,5,11,10;m=9;README.md:24"
sub-kimi,Kimi Code 国内站,https://api.kimi.com/coding/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=4,5,11,10;m=9;README.md:24"
sub-kiro,Kiro（AWS CodeWhisperer / Amazon Q）,https://q.us-east-1.amazonaws.com,cookie,已接入,专用 builtin adapter kiro,"t=1,2,6,5;m=13;plugin.toml:13,61;kiro.rs:174"
sub-meta,Meta Muse,https://api.meta.ai/v1,api_key,已接入,OpenAI-compatible 默认实现,"t=5,6,12,11;m=9;README.md:24"
sub-zcode-intl,ZCode 国际站（订阅）,https://api.z.ai/api/coding/paas/v4,api_key,已接入,OpenAI-compatible 默认实现,"t=17,18,24,23;m=9;README.md:24"
sub-zcode,ZCode 国内站（订阅）,https://open.bigmodel.cn/api/coding/paas/v4,api_key,已接入,OpenAI-compatible 默认实现,"t=23,24,30,29;m=9;README.md:24"
sub-zed,Zed（Zed 托管模型）,https://cloud.zed.dev,api_key,已接入,OpenAI-compatible 默认实现,"t=7,8,13,12;m=9;README.md:24"
wb-gateway-intl,WorkBuddy 国际站,https://copilot.tencent.com,o_auth_device,已接入,plugin wb-gateway-intl: OpenAI-compatible,"t=3,4,12,11;m=8;plugin.toml:34;README.md:24"
wb-gateway,WorkBuddy 国内站,https://copilot.tencent.com,o_auth_device,已接入,plugin wb-gateway: OpenAI-compatible,"t=19,20,27,26;m=8;plugin.toml:31;README.md:24"
web-deepseek,DeepSeek 网页版（chat.deepseek.com）,https://chat.deepseek.com/api,api_key,已接入,专用 builtin adapter deepseek,"t=4,5,10,9;m=9;plugin.toml:16,63;deepseek.rs:186"
web-glm,智谱清言（glm2api 逆向）,https://chatglm.cn/chatglm,cookie,已接入,专用 builtin adapter glm,"t=6,7,15,11;m=17;plugin.toml:20,70;glm.rs:133"
web-monkeycode-intl,MonkeyCode（国际站）,https://monkeycode-ai.net,cookie,已接入,专用 builtin adapter monkeycode,"t=3,4,10,9;m=9;plugin.toml:21,68;monkeycode.rs:282"
web-monkeycode,MonkeyCode（国内站）,https://monkeycode-ai.com,cookie,已接入,专用 builtin adapter monkeycode,"t=3,4,10,9;m=9;plugin.toml:21,68;monkeycode.rs:282"
web-qoder,Qoder（直连模型端点）,https://api1.qoder.sh,api_key,已接入,专用 builtin adapter qoder,"t=3,4,9,8;m=34;plugin.toml:19,66;qoder.rs:223"
web-qwen,Qwen AI 国际版（网页）,https://chat.qwen.ai,cookie,已接入,专用 builtin adapter qwen,"t=7,8,13,12;m=9;plugin.toml:17,65;qwen.rs:80"
web-trae,Trae SOLO（粘贴 Token）,https://trae-api-cn.mchost.guru,api_key,已接入,专用 builtin adapter trae,"t=5,6,11,10;m=14;plugin.toml:19,67;trae.rs:97"
```

---

## B) D 档 32 个来源复核

说明：`SOURCE-MATRIX.md` 本身没有 D 档 32 项表格；其章节只有已确定可接入、客户端反代、订阅来源、账号清单核查、登记流程，见 `REC/SOURCE-MATRIX.md:7,30,63,91,111`。仓库内实际 D 档 32 项清单在 `REC/SOURCE-INVENTORY-2026-11-15.md:218-263`；我按该清单逐项复核，并用 `SOURCE-MATRIX.md` 及其他文档做状态互证。

统计：

| 状态 | 数量 |
|---|---:|
| 有 provider manifest + 有专用 builtin adapter | 26 |
| 有 provider manifest + 通用 OpenAI-compatible 可用 | 4 |
| 有 provider manifest，但文档明确仍缺专用 adapter | 1（`codearts`） |
| manifest 与所需 adapter 均缺 | 1（`api-officeace`） |
| 合计 | 32 |

逐项表：

| # | 来源 id | manifest | adapter | 是否仍无 adapter/manifest | 证据 |
|---:|---|---|---|---|---|
| 1 | `anon-zen` | 有：`provider.toml:8` | 专用 builtin `opencode` | 否；但明确不做 | `SOURCE-INVENTORY-2026-11-15.md:232`; `provider.toml:8`; `plugin.toml:20,69`; `opencode.rs:268`; `SOURCE-MATRIX.md:28,104` |
| 2 | `api-commandcode` | 有：`provider.toml:9` | 专用 builtin `commandcode` | 否 | `SOURCE-INVENTORY-2026-11-15.md:233`; `provider.toml:9`; `plugin.toml:16,64`; `commandcode.rs:45` |
| 3 | `api-officeace` | 无 | 无 | **是：两者都缺** | `SOURCE-INVENTORY-2026-11-15.md:234`; `CHANGELOG.md:1336`; OLD `api-officeace.toml:9-19` |
| 4 | `apk-accio-cn` | 有：`provider.toml:9` | 专用 builtin `accio` | 否 | `SOURCE-INVENTORY-2026-11-15.md:235`; `provider.toml:9`; `plugin.toml:17,66`; `accio.rs:100` |
| 5 | `apk-accio` | 有：`provider.toml:9` | 专用 builtin `accio` | 否 | `SOURCE-INVENTORY-2026-11-15.md:236`; `provider.toml:9`; `plugin.toml:17,66`; `accio.rs:100` |
| 6 | `apk-antigravity` | 有：`provider.toml:9` | 专用 builtin `cloudcode` | 否 | `SOURCE-INVENTORY-2026-11-15.md:237`; `provider.toml:9`; `plugin.toml:14,62`; `cloudcode.rs:128` |
| 7 | `apk-autoclaw-intl` | 有：`provider.toml:9` | 专用 builtin `autoclaw` | 否 | `SOURCE-INVENTORY-2026-11-15.md:238`; `provider.toml:9`; `plugin.toml:18,65`; `autoclaw.rs:138` |
| 8 | `apk-autoclaw` | 有：`provider.toml:9` | 专用 builtin `autoclaw` | 否 | `SOURCE-INVENTORY-2026-11-15.md:239`; `provider.toml:9`; `plugin.toml:18,65`; `autoclaw.rs:138` |
| 9 | `apk-coze` | 有：`provider.toml:31` | 专用 builtin `coze` | 否 | `SOURCE-INVENTORY-2026-11-15.md:240`; `provider.toml:31`; `plugin.toml:18,67`; `coze.rs:92` |
| 10 | `apk-doubao` | 有：`provider.toml:9` | 专用 builtin `doubao` | 否 | `SOURCE-INVENTORY-2026-11-15.md:241`; `provider.toml:9`; `plugin.toml:16,63`; `doubao.rs:125` |
| 11 | `apk-kuku` | 有：`provider.toml:9` | 专用 builtin `kuku` | 否 | `SOURCE-INVENTORY-2026-11-15.md:242`; `provider.toml:9`; `plugin.toml:19,66`; `kuku.rs:421` |
| 12 | `apk-loomy` | 有：`provider.toml:17` | 通用 `openai-compatible` | 否；无专用 adapter，但通用实现可用 | `SOURCE-INVENTORY-2026-11-15.md:243`; `provider.toml:17`; `README.md:24`; `ONBOARDING-PLAN-2026-11-15.md:49-52` |
| 13 | `apk-metaso` | 有：`provider.toml:29` | 专用 builtin `metaso` | 否 | `SOURCE-INVENTORY-2026-11-15.md:244`; `provider.toml:29`; `plugin.toml:13,60`; `metaso.rs:136` |
| 14 | `apk-orcaterm` | 有：`provider.toml:9` | 专用 builtin `orcaterm` | 否 | `SOURCE-INVENTORY-2026-11-15.md:245`; `provider.toml:9`; `plugin.toml:17,65`; `orcaterm.rs:46` |
| 15 | `apk-qoder` | 有：`provider.toml:9` | 专用 builtin `qoder` | 否 | `SOURCE-INVENTORY-2026-11-15.md:246`; `provider.toml:9`; `plugin.toml:19,66`; `qoder.rs:223` |
| 16 | `apk-trae` | 有：`provider.toml:9` | 专用 builtin `trae` | 否 | `SOURCE-INVENTORY-2026-11-15.md:247`; `provider.toml:9`; `plugin.toml:19,67`; `trae.rs:97` |
| 17 | `apk-yuanbao` | 有：`provider.toml:9` | 专用 builtin `yuanbao` | 否 | `SOURCE-INVENTORY-2026-11-15.md:248`; `provider.toml:9`; `plugin.toml:13,60`; `yuanbao.rs:69` |
| 18 | `codearts` | 有：`provider.toml:8` | 仍只是通用 `openai-compatible` | **是：文档明确仍缺专用 HMAC adapter** | `SOURCE-INVENTORY-2026-11-15.md:249`; `provider.toml:8`; `README.md:24`; `ONBOARDING-PLAN-2026-11-15.md:30,134,142`; `adapters/mod.rs:391-421` |
| 19 | `joycode` | 有：`provider.toml:9` | 通用 `openai-compatible` + 通用签名框架 | 否；无专用 adapter，但实现可用 | `SOURCE-INVENTORY-2026-11-15.md:250`; `provider.toml:9`; `plugin.toml:17`; `README.md:24`; `signing.rs:562-615`; `ONBOARDING-PLAN-2026-11-15.md:30,134` |
| 20 | `mimo` | 有：`provider.toml:9` | 专用 builtin `mimo` | 否 | `SOURCE-INVENTORY-2026-11-15.md:251`; `provider.toml:9`; `plugin.toml:20,68`; `mimo.rs:31` |
| 21 | `sub-antigravity` | 有：`provider.toml:9` | 专用 builtin `cloudcode` | 否 | `SOURCE-INVENTORY-2026-11-15.md:252`; `provider.toml:9`; `plugin.toml:14,62`; `cloudcode.rs:128` |
| 22 | `sub-devin` | 有：`provider.toml:9` | 专用 builtin `devin` | 否 | `SOURCE-INVENTORY-2026-11-15.md:253`; `provider.toml:9`; `plugin.toml:12,60`; `devin.rs:79` |
| 23 | `sub-kiro` | 有：`provider.toml:13` | 专用 builtin `kiro` | 否 | `SOURCE-INVENTORY-2026-11-15.md:254`; `provider.toml:13`; `plugin.toml:13,61`; `kiro.rs:174` |
| 24 | `wb-gateway-intl` | 有：`provider.toml:8` | 通用 `openai-compatible` | 否；无专用 adapter，但实现可用 | `SOURCE-INVENTORY-2026-11-15.md:255`; `provider.toml:8`; `plugin.toml:34`; `README.md:24`; `SOURCE-MATRIX.md:48` |
| 25 | `wb-gateway` | 有：`provider.toml:8` | 通用 `openai-compatible` | 否；无专用 adapter，但实现可用 | `SOURCE-INVENTORY-2026-11-15.md:256`; `provider.toml:8`; `plugin.toml:31`; `README.md:24`; `SOURCE-MATRIX.md:48,98` |
| 26 | `web-deepseek` | 有：`provider.toml:9` | 专用 builtin `deepseek` | 否 | `SOURCE-INVENTORY-2026-11-15.md:257`; `provider.toml:9`; `plugin.toml:16,63`; `deepseek.rs:186`; `SOURCE-MATRIX.md:106` |
| 27 | `web-glm` | 有：`provider.toml:17` | 专用 builtin `glm` | 否 | `SOURCE-INVENTORY-2026-11-15.md:258`; `provider.toml:17`; `plugin.toml:20,70`; `glm.rs:133`; `CHANGELOG.md:19` |
| 28 | `web-monkeycode-intl` | 有：`provider.toml:9` | 专用 builtin `monkeycode` | 否 | `SOURCE-INVENTORY-2026-11-15.md:259`; `provider.toml:9`; `plugin.toml:21,68`; `monkeycode.rs:282` |
| 29 | `web-monkeycode` | 有：`provider.toml:9` | 专用 builtin `monkeycode` | 否 | `SOURCE-INVENTORY-2026-11-15.md:260`; `provider.toml:9`; `plugin.toml:21,68`; `monkeycode.rs:282` |
| 30 | `web-qoder` | 有：`provider.toml:34` | 专用 builtin `qoder` | 否 | `SOURCE-INVENTORY-2026-11-15.md:261`; `provider.toml:34`; `plugin.toml:19,66`; `qoder.rs:223` |
| 31 | `web-qwen` | 有：`provider.toml:9` | 专用 builtin `qwen` | 否 | `SOURCE-INVENTORY-2026-11-15.md:262`; `provider.toml:9`; `plugin.toml:17,65`; `qwen.rs:80`; `CHANGELOG.md:279` |
| 32 | `web-trae` | 有：`provider.toml:14` | 专用 builtin `trae` | 否 | `SOURCE-INVENTORY-2026-11-15.md:263`; `provider.toml:14`; `plugin.toml:19,67`; `trae.rs:97` |

关键结论：D 档中真正仍缺的只有 `api-officeace`（manifest/所需 adapter 均缺）与 `codearts`（有 manifest 但仍缺文档要求的专用 HMAC adapter）。`anon-zen` 代码层已接入，但按文档裁决为“不做”。
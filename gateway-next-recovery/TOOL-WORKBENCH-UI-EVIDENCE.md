# 工具调用与多轮工作台验收记录 · 2026-11-13

> **本文件已失效，仅作历史留存。**
>
> 它记录的「工具调用工作台」界面已按 `REQUIREMENTS.md` 第 3 节（「明确不做：
> 前端聊天工作台」）删除，文件里的截图与页面步骤在当前版本不复存在，不要拿它
> 当作现有功能的证据。当前验收清单见 `UI-CHECKLIST.md`。
>
> 仍然有效的部分：**工具协议透传**（网关转发工具的请求与响应，从不执行工具）。
> 该行为由 `scripts/integration.mjs`、`crates/gateway-relay/tests/` 与
> `crates/gateway-control/tests/tool_transport.rs` 持续覆盖，不依赖已删除的界面。

## 本轮自动验证

- 前端 **106 tests passed**，typecheck/build passed。
- 后端工具传输相关：domain 2、relay 19 unit + 12 local integration、control tool transport 5；workspace 全量测试与 Clippy `-D warnings` 通过。
- 本地 integration 脚本 **32 checks passed**：
  - `/tool-json` tool-only JSON 保留 `content:null`、tool call，无自动 follow-up；
  - `/tool-mixed` 文本+tool call；
  - `/tool-stream` 分片 name/arguments、tool finish、真实 `[DONE]`；
  - 手动 assistant call + matching tool result 请求体；
  - 工具错误、截断和无完成标记不生成伪 `[DONE]`；
  - malformed tool 定义在路由前拒绝；
  - unknown fields、legacy functions/function_call、response_format、parallel_tool_calls 和多模态仍拒绝。
- 工具不会执行函数、Shell、代码或 URL；后台只转发/检查，工作台人工填写结果后显式继续。

## 浏览器逐步骤截图证据

截图均在官方内置浏览器实际页面取得，位置位于：

`C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/`

| 步骤 | 实际状态 | 证据 |
|---|---|---|
| 01 | 工作台空态与内存会话说明 | 读取DOM完成；首次截图通道超时，未记截图通过 |
| 02 | tool-only 工具调用卡片、调用ID、参数、手动填写区域 | `call_664da18390094cf2b1ae03e9ff7442e1-tool-result-184437ea-54a1-4599-aac7-2b37f8f22d72.png` |
| 03 | 填写手动工具结果、提交按钮从禁用变可用 | `call_dffa539c8f6f4cb38ceb3268e5b92b25-tool-result-c750c9ce-cfd9-40e4-af3c-64b7ad3a90d9.png` |
| 04 | 显式提交后第二轮 assistant 回复、会话四段结构 | `call_dffa539c8f6f4cb38ceb3268e5b92b25-tool-result-fe537d4b-7c1b-4294-9f3d-d751086edbb2.png` |
| 05 | 清空会话原生 confirm | 原生确认框导致工具等待超时；随后读取并主动 dismiss，未计通过 |

已完成的视觉/结构观察：
- tool 卡片没有字段重叠，arguments 使用代码区，ID 独立显示。
- 手动结果 textarea 与继续按钮在同一响应区域，继续按钮未填结果时禁用。
- 二次请求后 user/tool/assistant 顺序完整，未执行任何工具。
- 终止/错误/部分响应仍按工作台状态展示，不提交失败半成品到可重放历史。
- 会话只在页面内存，刷新说明可见；没有写 localStorage/请求记录正文。

## 后续严格截图清单

本轮还有以下步骤未得到可确认截图：

- 工作台首轮普通文本回答全流程截图；
- SSE 工具分片流的逐段接收/完成；
- 停止中的工具流、工具错误、截断流；
- 清空会话确认接受后的空态；
- New conversation 后空会话与路由切换确认；
- 来源表单、密钥、请求详情在工具调用后再次截图；
- 375/768/1280/1920 × 中英/明暗完整截图矩阵。

这些不是“未发现问题”，而是尚未获得截图证据。后续测试必须逐状态截取，不得用前端单测或 HTTP 回归代替。

## 交付边界

当前支持：OpenAI-compatible Chat 的严格 function-tool transport、JSON/SSE、多轮内存工作台、手动 tool result continuation。当前不支持：工具执行器、自动 follow-up、Anthropic Messages、Responses、订阅 OAuth、多租户、持久化会话。

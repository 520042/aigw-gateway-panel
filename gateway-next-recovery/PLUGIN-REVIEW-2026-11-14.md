# 独立复核与有界动态表单验收 · 2026-11-14

## 范围与结论

独立复核保留现有 profile 转发、SQLite 003 和来源绑定实现，修正未实现 runtime 误走 OpenAI、能力未执行、schema 未送到 UI、Secret 类型敏感约束、profile 保留头、工具契约和预览 token argv 暴露问题。新增有界动态表单仅支持真实宿主槽位：URL/base_url、Secret/secret、Boolean/allow_private。没有任意配置 map、多凭据迁移或 Sidecar 执行。

## 本轮实际自动验证

- 修改前基线：前端 129、Rust 125、fmt/Clippy 通过；最终 build 因原预览 EXE 锁失败。旧 EXE 的 32+12 集成作为基线单列。
- 新代码：Rust **138 tests passed**，fmt 和 Clippy `-D warnings` 通过，独立目录构建成功。
- 最终前端：**148 tests passed**、typecheck、Vite build 通过（包括随后补充的概览限制文案断言）。
- 新 EXE：`plugin-integration.mjs` **13**、`integration.mjs` **32**、`verification-integration.mjs` **12** 全部通过。
- 契约：15 paths / 20 operations，27 正例、84 反例通过；这是有限结构校验，不是完整 JSON Schema 验证器。
- 最终前端已再次嵌入 `C:/aigw-gnext-check/x86_64-pc-windows-msvc/debug/gatewayd.exe`。未提交/推送 Git，原 8810、8830 实例未替换。

## 浏览器事实与截图

使用官方内置浏览器，独立 8840 实例、临时数据和凭据，仅本地 mock，不调用用户真实服务。语义 click/check 多次超时或无效果，部分操作使用已观察控件的 DOM 事件；不将其冒充物理鼠标点击。

截图目录：`C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/`。

| 步骤 | 证据文件/事实 |
|---|---|
| 登录门禁 | `call_9fb3a20e494d4561a9f0b0b717d1d775-tool-result-abf974c2-f43b-47e9-bb3f-50a616272159.png` |
| 概览首屏 | `call_623d4ef1f3a948bdb277e5bc59e751af-tool-result-8a9cfce8-7fda-419d-a128-fc662dd541b7.png`；发现旧工具限制文案后已修正并补自动断言，修正文案尚无新截图 |
| 来源初始态 | `call_4731bd07e3f5424781979b17ef9b7448-tool-result-042ba3d4-a04f-4320-861c-7c1fce879c33.png` |
| 标准 schema 表单 | `call_344157f311eb4de9b7f0d7c263715c91-tool-result-cd5a9c5e-ef8c-4ed4-b43b-c724fe090bfa.png` |
| 切供应商插件后字段变更 | `call_a7d6ef78931148f9b1fa1bf2556a0ee0-tool-result-e4bb0992-cb53-4dd4-81e9-f3c1de048403.png`；标签按清单改为供应商接口地址/演示供应商凭据 |
| 必填与秘密输入 | 原生 validity.valueMissing=true 阻止空秘密提交；该状态截图超时。填入 mock 凭据后 password 遮罩截图 `call_3a5e038e21d643a1a791b75c3dfad332-tool-result-0d4f0d45-857e-42da-8cf3-6442db964344.png` |
| 保存回显 | `call_2a409fdc573a46d4a5e9043bcb2e66cc-tool-result-3a680b83-ed03-4190-b5bf-79f8d1d413b9.png`；显示 schema-vendor-demo 与已配置密钥，无秘密回显 |
| 编辑不回显秘密 | `call_70e69626b6d848b1a54181d756da3002-tool-result-7cfdae09-be2b-4fb1-a95a-b4affd931802.png`；value为空、type=password；同插件可保留已有凭据 |
| 375px 插件切换提醒 | `call_ac4a1b194515415aa2a8a5c5a4c8ec24-tool-result-a40f832e-9b3f-4bdb-bdaf-1112175bb318.png`；名称/地址/模型保留，秘密草稿清空；scrollWidth=clientWidth=360（滚动条占15px） |
| 375px 英文表单顶部 | `call_0c58733cf0cc42059598507ae0285a1e-tool-result-c5cf7b08-9fdd-4f7f-9135-9986f75afeaa.png` |
| 375px 英文表单底部 | `call_0f581520ea5848c5a1db37a6c9344676-tool-result-1f7c5f8a-a9f6-4c62-a79a-59bc8fc3e32f.png`；验证区/保存取消按钮可见，无重叠；取消草稿未改变已存储插件 |
| 768px 英文浅色插件页 | `call_23fad0126397452280c9ae2eba37cf4c-tool-result-52ceda3c-199a-4688-9bfe-c0cbc3af9213.png`；runtime/schema 不支持提示清楚，753=753无溢出 |
| 工作台初始态 | `call_5fe45ce9946f4af2bb814ae211e199ff-tool-result-0587fa24-cfda-4ff2-9bcf-bde876f62ba8.png` |
| 动态插件来源真实 SSE 完成 | `call_ef5643d716f546f29f6b6f5ef2b45573-tool-result-eaa6e908-d6bc-479c-b1e3-287dd0ff7970.png`；使用页面创建的来源与存储凭据、finish=stop、请求ID可见、未知usage保持Unknown |

## 不冒充完成的部分

- 全页截图出现重复拼接，`call_0b048c239aed4a9da383a8787859bbfc...` 不可作为视觉证据。
- 375px 浅色插件页、1920px 插件页、访问密钥页截图超时；记录页未完成本轮浏览器验收。
- 浏览器同步/模型验证点击未完成可确认闭环；真实二进制集成分别覆盖并通过，但不冒充 UI 点击。
- 插件缺失后编辑的 disabled current 选项、API失败禁存、tool流程/取消等由渲染/集成测试覆盖，本轮尚无全部浏览器步骤截图。
- 未覆盖所有页面×语言×主题×尺寸；真实 DPI/浏览器 zoom 未实测。
- 同插件 ID 重启改清单尚无持久化 fingerprint 使旧验证失效；需要手动重测。
- 没有真实第三方服务测试，没有 Sidecar/WASM、OAuth、任意映射或多凭据支持。

浏览器工具连续超时只说明自动化/渲染通道存在限制；服务 health 和管理读请求当时正常返回200，不据此声称完整视觉验收通过。

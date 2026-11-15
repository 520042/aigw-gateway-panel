# 逐步骤浏览器截图记录 · 2026-11-13

> **本文件是历史截图快照，不描述当前版本。**
>
> 其中第 13/14 项等「工作台」截图对应已删除的界面（`REQUIREMENTS.md` 第 3 节
> 明确不做前端聊天工作台）。当前版本的验收项见 `UI-CHECKLIST.md`。

## 适配插件阶段（M1 本轮新增）

`PluginRegistry` 接入后逐步骤实测，全部为真实浏览器截图：

| 步骤 | 实测结果 | 截图 |
|---|---|---|
| 插件目录页 | 内置 `openai-compatible`，契约 v1，能力逐项标注“不支持”而非虚报 | `call_00_kkO4I8UumuVcnPetFd1v3935-tool-result-f4ac1b7c-5ede-4f01-858a-40a5307cab77.png` |
| 来源页插件标签 | 演示源显示 `适配插件: openai-compatible` | `call_00_ET_r7A6ZUQCluAOzi66Iw7R0137-tool-result-f6c86fa5-6ffd-4c41-862b-c2caabdfaf09.png` |
| 新增表单 | 插件选择器位于地址与密钥之间，字段无重叠 | `call_00_ET_nP8vhMK3Zz7r2PwHNxsm8035-tool-result-3c8d56e7-6d98-4e65-b4a2-ee80d430d7f0.png` |
| 表单填满 | 模型验证区、启用、私网开关可读可操作 | `call_00_WKoU1osHd63awTtJsGjg3775-tool-result-0fea75ec-2bde-48bc-9f4f-b0e714ab1a0e.png` |
| 保存成功 | 新来源回显 `openai-compatible`，2/2 个上游 | `call_00_ET_rYdEYt3TO74RvrW56M1s7735-tool-result-f1e66402-3f37-4fb4-a2ff-9e56cb002f66.png` |
| 英文深色 | 全部标签英文，无截断 | `call_00_OMi8bNjhd25hPoVGHtzq9480-tool-result-c16d5435-4ce0-4040-bea1-8d98e2e0a5f4.png` |
| 英文浅色 | 浅色对比度正常，能力徽章可读 | `call_00_ET_7HCG6R5BNe34bjvk80DK7505-tool-result-eec60813-2b58-41b5-a84e-614326ea5a86.png` |
| 375px 插件页 | `scrollWidth == clientWidth == 375`，无横向溢出 | `call_00_ET_GNnD0MHGEtHPuwyGTICb4874-tool-result-c3ef2c45-1374-44ce-a620-f206b01dd849.png` |
| 375px 来源页 | `360 == 360`，插件标签正常换行 | `call_00_ET_QptxblUi5yN23ziwQ8SB0058-tool-result-30fd0704-0180-46e2-b83b-3dd5470a3d9c.png` |

接口层实测：未知插件保存返回 400 `PLUGIN_NOT_AVAILABLE`，运行期缺失返回 503，均无隐式回退；`/api/v1/plugins` 只返回描述符，不含凭据。验收用的“插件回归上游”已删除，预览恢复为仅演示源。

## 管理员认证步骤（本轮新增）

| 步骤 | 截图 |
|---|---|
| 未认证登录卡、深链接仍保留 | `call_79b012e0cb9f4148905c4f0e2c8c2d81-tool-result-34bd9f6d-f8cc-47ec-b920-53315af3a945.png` |
| 错误管理员令牌、错误码和请求ID | `call_f7be85df09ab4fdc807909b2d0b0f85d-tool-result-d200a7c1-a8dc-49ca-b032-2f873554a28a.png` |
| 正确令牌登录后的来源页 | `call_a6528b7287fb45a5943c8289d7bfd181-tool-result-cfb9cb27-afcd-447c-adaf-2a180a503cdc.png` |
| 退出后回到登录卡、受保护区卸载 | `call_cd62e34f81f24ddfa46b21b74a4c8601-tool-result-88ee8b83-061a-4a25-9759-3c5b2ba0d7c0.png` |


`C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/`

| 步骤 | 实际状态 | 截图文件 |
|---|---|---|
| 01 | 概览首屏 | call_2edee2da985d4159b54198d33444f43b-tool-result-9c688912-c149-40a3-96cf-325196f9ac61.png |
| 02 | 来源列表与模型区域 | call_ee94429f37cf47f38ec14408dfd6a20e-tool-result-57572952-e681-4a04-bf58-073719d5e3a2.png |
| 03 | 来源搜索无结果 | call_ff203e0359b044ffbdf611791a62dbbd-tool-result-785ffc23-8e5f-477c-a632-236c0e29c8f4.png |
| 04 | 清除筛选后列表 | call_e06dfbc58023436db27d4b9bc670e247-tool-result-2876614a-bf15-4017-9d72-ba44102eff7b.png |
| 05 | 新增来源空表单 | call_e06dfbc58023436db27d4b9bc670e247-tool-result-a081b194-b028-4a2f-96a7-eb64260aea8f.png |
| 06 | URL禁止查询参数的校验错误 | call_2d9d5eabd60e4d35a2f1cea094c5bddc-tool-result-f4972270-1f4c-4a7b-bb59-6b2f53a7dc57.png |
| 07 | 自动验证选中3模型、表单底部 | call_1e449eeb543c4f828e3cdd8bd36074d9-tool-result-0a34b4b4-9b7a-4fdf-991d-8074a363fad5.png |
| 08 | 移除模型后剩2个选择，不留旧名额 | call_e4097a1e7e8e4ff69a5b4aa39e0590da-tool-result-293d673f-0556-493a-8f9e-42e169a51bdf.png |
| 09 | 浏览器回退后概览，无来源弹窗 | call_e4097a1e7e8e4ff69a5b4aa39e0590da-tool-result-94b9a521-76ff-4a84-b989-25963ff500b0.png |
| 10 | 浏览器前进恢复表单与草稿 | call_a9597dc481364a60ac52da426ea3d126-tool-result-49912694-d29c-40fe-8dd2-6988c0847119.png |
| 11 | 保存回显与模型任务排队 | call_a9597dc481364a60ac52da426ea3d126-tool-result-ae68d6d0-63cd-497c-a895-43a78ea78aa4.png |
| 12 | 逐模型验证完成 | call_52187d5623104f809154e3779df106be-tool-result-92b54536-1921-4a0b-9dee-a187234b60a1.png |
| 13 | 工作台初始空态 | call_52187d5623104f809154e3779df106be-tool-result-c765b50d-12dd-4baa-b072-0773a99965b7.png |
| 14 | 工作台选择模型、输入参数 | call_081c4b3d8b9a4fdeacdbe7e756a4774c-tool-result-8624365f-5b90-4fb9-b52d-e55244d41156.png |
| 15 | JSON回答完成 | call_081c4b3d8b9a4fdeacdbe7e756a4774c-tool-result-0b17bb30-df3a-4dbe-ab9a-8bb86907609b.png |
| 16 | SSE进行中 | call_6b75297cc0da4d928bfc9c83d753a9a1-tool-result-184a962b-2fbc-454a-a9e3-2e3c0c3ee1e0.png |
| 17 | SSE停止后控件恢复 | call_6b75297cc0da4d928bfc9c83d753a9a1-tool-result-d9ec97d0-149c-4003-88ee-4257f09a5494.png |
| 18 | 上游429限流错误 | call_c2237d3db3404ad1898ba77153319789-tool-result-34a44c91-e032-48bb-b85f-a86d7c995dbe.png |
| 19 | 密钥页初始 | call_c2237d3db3404ad1898ba77153319789-tool-result-b8767cfd-7c85-42fc-88ec-b88608f0aa0a.png |
| 20 | 临时密钥名称输入 | call_1c76e00f314b42909451a17aa1d04a94-tool-result-b6ca1b06-f56d-4a98-bf7f-3feb2a82d6a6.png |
| 21 | 一次性密钥展示，仅已撤销的测试值 | call_1c76e00f314b42909451a17aa1d04a94-tool-result-9cf9d086-91cc-427f-b49f-2af28a149ea0.png |
| 22 | 关闭展示后密钥卡片 | call_a69581a8ec7045768abcd0d6a316bd37-tool-result-6a4a5fe7-3b7f-41a6-856e-4bcd8536b9e9.png |
| 23 | 停用后状态 | call_a69581a8ec7045768abcd0d6a316bd37-tool-result-272a9faa-0493-4a8f-9c1e-903cffb469ad.png |
| 24 | 客户端示例代码区 | call_a69581a8ec7045768abcd0d6a316bd37-tool-result-1599980b-ca09-4d91-a1bc-7c1d56c4d7e1.png |
| 25 | 请求记录初始 | call_a6ea728ba565402e8db47bcb638525b1-tool-result-332ba324-db13-4647-9808-063114da0296.png |
| 28 | 请求详情顶部字段 | call_c8aaa2131a88474f93f048d71efadfca-tool-result-a1f08397-a6b7-400a-ad7d-1ec0c782bfea.png |
| 29 | 请求详情底部字段 | call_4e2412fb947d4e26803ef0cc87ff6a46-tool-result-f06f4783-d2d5-476c-afac-2c3672a2eb1e.png |
| 30 | 中文375宽带标签记录卡 | call_4e2412fb947d4e26803ef0cc87ff6a46-tool-result-5d0f98c0-b9ee-4219-a248-36a5834d457e.png |
| 31 | 手机管理员认证弹窗 | call_0b49bd8a64ac4f709c3c15ce22b3eae9-tool-result-68fd60c6-d9ad-48a5-a661-d79ef8b3dacb.png |
| 32 | 同弹窗英文深色 | call_0b49bd8a64ac4f709c3c15ce22b3eae9-tool-result-c17b1569-9977-4939-bcac-8d407ab14c2c.png |
| 33 | 英文深色手机记录卡 | call_a5e8f0e44b0544a28bf47dc24a84fa69-tool-result-e68b07df-fb0e-443d-8dcf-e385ad1b64f9.png |
| 34 | 768宽英文记录页溢出复现 | call_c8cc1200b31b476a8084d54b79af97ec-tool-result-0a0ad436-285f-4376-afb4-75c79edcaea2.png |
| 35 | 修复后768宽重新截图，753px=clientWidth | call_a055618a371444329fb9a4403ee503bc-tool-result-7d688f7a-f944-4f77-9a10-7ab62531d22c.png |

## 实际修复与验证

1. 访问过的页面仍挂载，但Modal按所属页面活跃状态close/show，释放native top layer并保留草稿；浏览器回退/前进实际验证。
2. 已隐藏页面的模型状态查询禁用；后台任务继续由服务端运行，不依赖UI。
3. 验证选择与当前模型列表求交集，去除过时/重复项；输入修改、异步加载、20项替换等组件测试通过。
4. 手机Activity用正常流网格而非绝对定位，数值列补翻译标签；中文手机和英文深色截图已取得。
5. 中间尺寸表格辅助标题造成整页溢出，滚动容器加入position:relative；浏览器临时验证861→753px，正式构建后再次测量和截图确认。

前端84测试、TypeScript和生产构建通过；Rust重新构建通过。本轮Rust业务未修改，未重跑全套Rust单测。25网关+12模型验证端到端检查、14路径契约检查重新通过；最后一次CSS定位改动后未重复运行HTTP回归（无业务改动）。

## 未完成与限制

- 26/27记录搜索无结果/清除动作已执行，但组合调用截图超时，没有可确认截图文件，故不计为视觉通过。
- 未完成所有操作分支：密钥轮换/删除原生确认、正常SSE完整结束后原始帧展开、长批次手动停止、编辑/删除确认等仍待后续按步骤补拍。
- 本轮不宣称完整页面×步骤×4尺寸×2主题×2语言矩阵通过，也没有测真实系统DPI/浏览器zoom。
- 部分语义点击仍采用已观察页面按钮el.click()回退；截图失败独立记录，没有把HTTP当浏览器动作。
- 临时来源src_13b40eb7382af4ff2de51665fc74fe78和临时密钥key_guKGj3ePpepQkXHd7gEqxg已定点删除；一次性密钥截图只含已撤销测试值，无用户真实凭据。

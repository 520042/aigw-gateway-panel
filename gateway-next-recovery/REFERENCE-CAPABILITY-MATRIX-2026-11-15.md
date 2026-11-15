# 参考项目能力矩阵 · 2026-11-15

28 个参考项目（27 个仓库 + 1 个发布包）的能力分布。**用途**：以后改哪个模块，
就查这张表看有哪几个项目实现过、看对应节号，而不是每次通读 28 节。

## 统计

| 能力 | 覆盖 | 说明 |
|---|---|---|
| 号池 / 多账号 | 25/27 | 这类网关的基本设施，几乎都有 |
| 冷却 / 半开 | 19/27 | 故障域隔离：模型级 vs 账号级 |
| 跨模型降级链 | 9/27 | 比号池少见，实现复杂度高 |
| 请求签名 | 7/27 | 少数平台需要（HMAC 等） |
| 请求改写 | 2/27 | **极少**——只有 2 个 |
| 扫码/设备码登录 | 27/27 | 全是靠登录态的项目 |
| 协议转换 | 17/27 | OpenAI/Anthropic/Responses |

## 逐项目矩阵

| # | 参考项目 | 号池 | 冷却 | 降级链 | 签名 | 改写 | 登录 | 协议 |
|---|---|---|---|---|---|---|---|---|
| 01 | Ebony-Vinyl/dsh-our-free-model | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| 02 | xiaofan6ya/workbuddy2api | ✓ | ✓ | · | · | · | ✓ | ✓ |
| 03 | CherryHQ/cherry-studio | · | · | · | · | · | ✓ | ✓ |
| 04 | seakee/CPA-Manager-Plus | ✓ | ✓ | · | · | · | ✓ | · |
| 05 | lzA6/GLM-2api | ✓ | ✓ | · | · | · | ✓ | · |
| 06 | zhaoyuan020/codebuddy2api | ✓ | ✓ | · | · | · | ✓ | ✓ |
| 07 | Wei-Shaw/sub2api | ✓ | ✓ | · | ✓ | · | ✓ | · |
| 08 | xiaoY233/Chat2API | ✓ | ✓ | ✓ | · | · | ✓ | ✓ |
| 09 | justlovemaki/AIClient2API | ✓ | ✓ | ✓ | · | · | ✓ | ✓ |
| 10 | xiaoyutx94/2api_python | ✓ | · | · | · | · | ✓ | · |
| 11 | wangchuxiaoji-oss/doubao2api | · | · | · | · | · | ✓ | · |
| 12 | chenyme/grok2api | ✓ | · | · | · | · | ✓ | · |
| 13 | VincentZyu233/TecentHelp2Api | ✓ | ✓ | · | · | · | ✓ | · |
| 14 | Sark1tama/glm2api | ✓ | ✓ | ✓ | ✓ | · | ✓ | ✓ |
| 15 | WR-Class/glm2api | ✓ | ✓ | ✓ | · | · | ✓ | ✓ |
| 16 | shuishuipingan/qoder2api-hub | ✓ | · | · | · | · | ✓ | ✓ |
| 17 | Johnsheng1/codearts2api | ✓ | · | ✓ | ✓ | · | ✓ | · |
| 18 | xinxinshuhao-create/lobsterai2api | ✓ | ✓ | · | · | · | ✓ | · |
| 19 | JeffHu0912/trae2api | ✓ | ✓ | · | · | · | ✓ | · |
| 20 | wangqi233/trae2api | ✓ | ✓ | ✓ | · | · | ✓ | ✓ |
| 21 | autumnsentiment/Trae2api-cn | ✓ | ✓ | · | · | · | ✓ | ✓ |
| 22 | luawei1/cline2api | ✓ | ✓ | ✓ | · | ✓ | ✓ | ✓ |
| 23 | Patrick130306/loomy2api | ✓ | ✓ | · | ✓ | · | ✓ | ✓ |
| 24 | xingluoyuankong/loomy2api | ✓ | · | · | ✓ | · | ✓ | ✓ |
| 25 | ops120/zcode2api | ✓ | · | · | · | · | ✓ | ✓ |
| 26 | dengyie/zcode2api | ✓ | ✓ | · | · | · | ✓ | ✓ |
| 27 | router-for-me/CLIProxyAPI | ✓ | ✓ | ✓ | ✓ | · | ✓ | ✓ |

## 判据与偏差（必须说清）

1. **这张表是自动提取 + 人工核对**。先用每节正文的关键词定位，再逐个核对
   否定表述——例如 02/06/16/22/25 都写了「无 HMAC 签名」，第一版自动判定把它们
   全算成「有」，已修正。
2. **只读标题与正文前 8000 字符**，没有逐行读完每个项目的实现细节。
   若某项目的某项能力被我漏判，指出来我补。
3. **`请求改写` 只有 2 个**（#01 dsh 的提示词注入与工具输出压缩、#22 cline2api）。
   这解释了为什么主项目那 5 个改写模块没人用：**这个生态里几乎没人需要它**。
4. **`签名` 只有 7 个**：01、07、14、17、23、24、27。主项目需要签名的 6 个来源
   （officeace/loomy/codearts/wb ×2）与之吻合。

## 怎么用这张表

- 要改**号池/冷却**：看 #22 cline2api（三层故障域最完整）、#02 workbuddy2api（错误码细分）。
- 要改**降级链**：看 #22、#01 combo（「思考不算正文」语义）、#08/#09。
- 要改**请求签名**：看 #17 codearts2api（SDK-HMAC-SHA256，与主项目 codearts 同源）。
- 要改**协议转换**：看 #14/#15 glm2api（三协议）、#22 cline2api（三协议 + 号池）。
- 要改**扫码/设备码登录**：看 #11 doubao2api、#12 grok2api、#16 qoder2api-hub。

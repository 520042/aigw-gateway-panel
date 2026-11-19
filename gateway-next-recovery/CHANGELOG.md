# 变更流水账

按时间**倒序**记录每一次改动。目的只有一个：后面忘了当时为什么这么改、改到哪一步、还差什么，看这里。

规则：

- 每次改动落一个条目，写清**改了什么 / 为什么 / 证据 / 剩余**。只有结论、没有依据的条目没有价值。
- 提交号、测试数量、截图路径都要能对上；对不上就写「未验证」，不写「应该没问题」。
- 只记事实与判断依据。不把「写了 manifest」写成「已接入」，不把「模拟测试通过」写成「真实验收通过」。

相关文档：`REQUIREMENTS.md`（需求权威）、`REQUIREMENTS-AUDIT-2026-11-17.md`（需求一致性）、`SOURCE-MATRIX.md`（来源矩阵）、`SOURCE-STATUS-2026-11-15.md`（接入现状）、`UI-CHECKLIST.md`（UI 验收）、`FULL-REVIEW-2026-11-17.md`（独立审查）。

---

## 2026-11-19

### 逐块截图自查：修掉 6 处与需求不符的地方

操作员要求“每一块都截图，自己检查一遍，看看有没有和需求出入的地方”。逐页截图后确认 6 处问题，其中 4 处是真实缺陷、2 处是测量方法错误（不修产品，改测量）。

| # | 发现 | 性质 | 处理 |
|---|---|---|---|
| 1 | 成功/失败柱在浅色主题下的亮度对比只有 **1.02**（深色 1.23），等于靠颜色分不出结果；色盲用户两套主题都分不出 | **真实缺陷** | 失败柱加斜纹+方角，取消柱加圆顶。形状承担语义，颜色只是辅助 |
| 2 | 占用面板一次渲染 10 个模型，左栏 1590px vs 右栏 830px，旁边空出一屏 | **真实缺陷** | 按活跃度取前 6，其余一个按钮展开 |
| 3 | 窄屏下“0 个在跑”徽标被压成 22px 竖排（每行一个字） | **真实缺陷** | 头部改为可换行，徽标不参与压缩 |
| 4 | 窄屏上游源页 11271px：30 张全宽卡片 | **真实缺陷** | 窄屏上限 8 张，降到 7197px |
| 5 | 协议实现页 39 张卡片挤在一个分类里，9614px | **真实缺陷** | 每分类 12 张 + 展开按钮，降到 3208px |
| 6 | 我报的“窄屏横向溢出”和“浅色主题没生效” | **测量错误** | 是 CDP emulation 被 `captureBeyondViewport` 重置所致，`localStorage` 键名也用了错的（`gateway.theme` 而非 `gateway.console.theme`）。产品无此问题 |

**第 5 条查证过不是分类逻辑坏**：38 个 manifest 全部声明 `category = "chat"`，API 返回 39 个也全是 `chat`。分类器没错，是数据事实——今天的协议实现确实只有对话一类。缺点是这一类里塞了全部，所以加的是数量上限而不是假分类。

**第 6 条值得单独记**：两次“发现”最后都是我的测量工具错了。`captureBeyondViewport` 会临时把视口改成内容全宽，媒体查询随即切回桌面断点，于是量出来 `innerWidth=951`、`app-shell=1407`，看着像溢出。改用分段截图 + 每次操作前重设 emulation 后才拿到真值。**差点据此去“修”一个不存在的响应式缺陷。**

**验证**：`verify` 全绿，前端 180 项（新增占用上限 1 项）、后端 418 项。

**截图清单**（`.local/review/`）：概览深/浅/窄、上游源桌面/窄、协议实现、凭据与授权、访问密钥、请求记录。

**剩余**：概览页不自动轮询；深/浅/窄三态只覆盖了概览与上游源，协议/密钥/记录页只验了深色桌面。

---

## 2026-11-19

### 概览页改成流水线 + 占用，上游源页改成「分类 → 平台」两级

操作员两条要求：概览页不要铺请求明细、改成图文流水线与模型占用；上游源页要已接入可折叠、添加改成先选分类再选平台。计划见 `PLAN-2026-11-19-OVERVIEW-SOURCES.md`。

**两处裁决按“数据必须真实”执行**（操作员原话：按更符合项目要求的来，不考虑改动大小）：

| 问题 | 裁决 | 理由 |
|---|---|---|
| 「占用」要不要显示容量分母 | **不显示**，改用实测峰值 | 网关没有每模型并发上限（`REQUIREMENTS.md` §3 已撤销默认限流），任何 `2/10` 都是编的 |
| 历史分布用前端截断的 200 条还是服务端聚合 | **服务端按时间窗 SQL 聚合** | 库保留 2000 条但接口只返回 200 条，前端算会丢掉 90%，且窗口随流量伸缩、无法解释 |

**后端（新增，非改动）**

- `gateway-control/src/metrics.rs`：按模型在飞计数 + 峰值，用 RAII guard（`InFlightGuard`）挂在 `Journal` 上，和记录结算同一个点。流式请求可能从多个终点结束，手写加减必然泄漏。
- `gateway-control/src/insights.rs` + `GET /api/v1/insights?window=&calls=&until=`：按模型聚合调用数/成功失败/平均最慢耗时，附实时在飞与峰值。
- `gateway-storage`：`request_insights`、`request_coverage`、`request_window`、`real_successes`。
- `coverage.complete` 的语义改过两版才对：**只有当保留上限真的裁过数据、且窗口起点早于最老保留记录时**才算不完整。第一版会把一台空闲网关的空窗口报成“数据被截断”，那是误报。

**前端**

- `overview/InsightsPanels.tsx`：`PipelinePanel`（每根柱=一次调用，高度=耗时，颜色=结果）+ `OccupancyPanel`（每模型：正在运行/峰值/平均/最慢/成功率）。
- `Overview.tsx`：移除 `ActivityTable`（与请求记录页同一个组件，是重复的根源），改为 4 KPI → 流水线 → 占用 + 快速接入 → 网关状态 + 上游摘要。
- `Sources.tsx`：已接入区可折叠（>3 个默认收起，状态存 `localStorage`）；平台目录改成左栏分类、右栏该分类的平台；单分类超过 30 个给「再显示 N 个」。
- `SourceForm.tsx`：新增「所属平台」可选字段。原来 `provider_id` 只在从目录新建时发送，手填来源一律记成 `null`，导致「已接入」KPI 恒为 0。

**验证**

- 后端 `tests/insights.rs` 9 项、前端 179 项（新增 3 项折叠 + 6 项概览重写）、`verify` 全绿（37 路径 / 45 操作）。
- 真机：3 个并发调用 → 峰值 3、结束后归零且峰值保留；7 天窗口 40 根柱、54 条记录、成功失败数与时序 curl 完全吻合；给 OVHcloud 关联平台后「已接入」0 → 1。
- 页面高度：上游源 **7408 → 5625px**。第一次改完反而涨到 11124px，因为默认选中的 `official` 分类有 90 个平台全部渲染——这正是“平铺”问题换了个位置，加重试后降到 5625。

**过程中修掉的真实缺陷（都不是测试问题）**

1. 切换统计窗口时面板整体闪成“加载中”，已有结果被清空 → `placeholderData` 保留上一窗口。
2. 概览页的“是否发生过真实调用”原改为看 `models.succeeded > 0`，但聚合里没有 source_id，演示源的调用会被当成真实调用 → 后端新增 `real_successes`，SQL 里排除演示源。
3. Prometheus 标签转义只处理了 `
`，而解析器会把 `
` 还原成真换行，注入仍可行 → 控制字符一律替换而非转义。
4. `try_update`/`fetch_max` 高于项目 MSRV → 改为在锁内 load/store。
5. 折叠提示在 flex 行里被挤成每行一个字的窄条。

**操作失误记录**：真机验证时误把 WorkBuddy 关联到 `anon-ovh` 平台，已还原为 `provider_id: null`。

**剩余**：概览页不自动轮询（与“请求记录不自动刷新”的既有约定一致，要改需单独定语义）；未做深色/浅色/窄屏三态全矩阵截图，只验了深色桌面。

---

## 2026-11-19

### 规划文档：概览页流水线 + 上游源两级选择

操作员提出两项新要求，并要求“后续所有规划都按这个方式”：先梳理他的原话、再给总结、最后出详细计划。

**产出** `PLAN-2026-11-19-OVERVIEW-SOURCES.md`，做法上刻意先把原话逐句拆成可验收条目（R1–R10），再对照代码实测现状，避免把“我以为他要的”写进计划。

**梳理时实测出三件必须写进计划的事**：

| 实测 | 影响 |
|---|---|
| 概览页底部渲染的是**与请求记录页同一个** `ActivityTable` | 操作员说“不要显示请求具体信息”指的是这一块，不是整个页面重写 |
| **运行中的请求不落库**（`Journal::finish` 才写）、号池无并发计数、进程计数器无按模型分组 | “每个模型的占用”里“现在忙不忙”这档**后端拿不到**，必须新增计数器；历史耗时那档现有数据够用 |
| 已接入 4 个来源的 `provider_id` **全是 null**，导致 KPI「已接入」恒为 0 | 截图里“157 平台 / 0 已接入 / 4 上游数量”自相矛盾，根因是表单只在从目录新建时发 `provider_id` |

第三条不在新需求范围内，但两级选择器要显示“此平台已有 N 个来源”，不修就是假数据，所以并入阶段 B4。

**裁决**：操作员未回答“占用指哪一档”，按两者都做（实时并发 + 历史分布）——两个数字语义不同但共同回答“这个模型忙不忙”。折叠门槛设 3 个源。两处都写明了理由和可改口的位置，不是替他做决定。

**剩余**：计划未执行。`REMEDIATION-2026-11-18.md` 加了「本轮追加」说明两份文档的范围划分。

---
## 2026-11-19

### 阶段 5.3：降级链终于能在面板里编辑（后端早就能）

`PUT /api/v1/routes` 一直支持 `{"alias","targets":[…]}` 的有序链，`resolve_route_target` 也按它依次降级。缺的是两头：**契约里没有 `targets`**（`openapi.json` 仍写着 `additionalProperties: false` 的单目标形状），**面板只发单目标**，所以链这个能力存在、接口通、面板够不到——和 5.2 号池是同一类缺口。

**改法（四处）**

1. `openapi.json`：`PUT /routes` 加入 `targets`（1–8 项，每项 `source_id`+`model`），并把 `ModelRoute` 改成带 `targets` 的读侧形状。
2. `GET /routes` 原来只返回主目标，链的其余项在另一张表里读不到。新增 `RouteView`，`targets[0]` 恒等于 `source_id`/`model`，老读者不受影响。批量取链用一次 `model_route_extra_targets()` 查询，不是每别名一次。
3. `RoutePanel` 改成可编辑链：每行列出全部目标（主目标带标记），展开后能上移/下移/删除/添加，保存时发**整条链**。
4. 「添加备选目标」在重复项上直接禁用——后端本来就会 400，让按钮先说比点完再报错好。

**验证**：前端 **172 项**通过（新增 5 项覆盖显示全链、重排后发全链、拒绝重复、删到只剩主目标、取消不落盘）；后端新增 `tests/route_chain.rs` **5 项**（顺序往返、单目标返回单元素链、整链替换而非追加、禁用源拒绝、链内重复拒绝）；`verify` 全绿。真机复核：面板加一个备选 → 保存 → 链显示两行 → `GET` 回读 `targets` 两项，随后把演练用的别名还原成单目标。

**剩余**：降级只在目标「不可用」时前进（停用或不再提供该模型），**运行时限流/报错不切换** —— 这是有意的，池与重试路径已各自处理，混在一起会让链在瞬时故障时静默改道。若操作员要的是「限流也切」，那是另一个特性，得先定语义。

---
## 2026-11-19

### 反向代理下的同源判定：从「Host 必须相等」改成按代理能力分档

隧道访问时控制台自己登录被 **403 `INVALID_ORIGIN`** 挡住。诊断打印出来：

```
origin_rejected host="127.0.0.1:18815" forwarded=None
                 origin="https://apm67uku-18815.devbridge-s2.hwtunnel.com/"
```

**根因**：原来的判定是「Origin 的 host == Host 头」。隧道把 `Host` 改写成后端地址 `127.0.0.1:18815`，浏览器仍发公网名，这两个值在任何 TLS 终结代理后面都不可能相等 —— 不是配置问题，是规则本身错了。

**改法分两档**，因为请求里不一定知道浏览器用的名字：

| 情形 | 判定 |
|---|---|
| 可信代理给出了真实主机名（`Forwarded` / `X-Forwarded-Host`） | 严格比对 `Origin host == 该主机名`（真同源） |
| 代理改写了 `Host` 但没给主机名（DevBridge 就是这种） | 退回 `Origin host` 在白名单内 |

区别有实质意义：第一档能防住「两个都入名单的主机互相驱动」——用成员测试代替相等测试时会漏掉这类；第二档在代理不提供主机名时是唯一可行的判据，而 DNS rebinding 仍被上面的 `Host` 白名单检查拦住。

**新增 `--trust-proxy` / `GATEWAY_TRUST_PROXY`**，默认**关**。转发头默认不可信：没有代理覆盖时它就是调用方随手写的，无条件相信等于让任何调用者自称任意主机。`scripts/preview.ps1` 对应加了 `-TrustProxy`。

**验证**：`verify` 全绿（4 项 origin 测试，含「可信代理可还原公网主机名」「不可信时该头不能扩大白名单」）。真机复核：

| 请求 | 结果 |
|---|---|
| 隧道 `/app/` | 200 |
| 隧道 + 控制台自己的 Origin | 200 |
| 隧道 + `Origin: https://evil.example` | 403 |
| 本地直连 + 自己的 Origin | 200 |

**剩余**：`X-Forwarded-Host` 不能让公网名绕过白名单（`console.example` 未入名单时仍 403），这是有意的 —— 该头只用来还原「哪个名字被请求」，不扩大允许集合。所以 **DevBridge 隧道重建后仍必须把新域名加进 `--allow-host`**：它不发送任何转发头，网关无从得知公网名。通配 `*.hwtunnel.com` 不可取，那等于承认任意 DevBridge 用户的子域同源。

---

## 2026-11-18

### 阶段 5.2：号池终于能在面板里配（后端本来就能）

核实发现 **HTTP 接口早就支持账号池** —— `link_source` 接受 `{"account_ids": ["a","b"]}` 数组形式，还会校验重复与上限。缺的只有前端：界面一直只发 `{"account_id": "x"}`，于是「一源多账号」这个能力存在、接口通、面板够不到。

**改法**：把「一个账号选一个源」的下拉框换成**按源勾选**。

原来的控件方向是反的：它问「这个账号绑到哪个源」，而池的语义是「这个源用哪些账号、按什么顺序」。一个账号只能出现在一个下拉值里，天然表达不了池。

勾选时**必须带上池里其他成员**：后端是「用发送的列表替换整个池」，只发当前账号会把其他账号全踢掉。这条写在代码注释里了。

**验证**：前端 **167 项**通过，`verify` 全绿。

---

## 2026-11-18

### 复核进度表：四处虚报已更正，并补上真正的回调测试

操作员问「怎么老是遗漏」。逐条核对每个「完成」，确认**四处虚报**：

| 项 | 我写的 | 实际 |
|---|---|---|
| 3.3 | 登录路由 5 条完成 | 只做了 3 条复用；`import` 至今没做 |
| 3.4 | device 六变体完成 | 三种 pending 语义真有，`token_direct` 无来源声明 |
| **3.7** | 回调集成测试完成，7 项抽屉测试 | **那是前端状态机测试**，后端回调路径零覆盖 |
| 5.1 | 号池表结构完成 | 表在，但 5.2 UI 未开始 |

**根因**：把「写了代码」当「做完了」。3.7 最典型——用相近的名字把缺口糊过去。

**本轮补上的**：

1. **`login/callback` 路由**：浏览器被平台重定向回来，带 `code` 或直接带 token。无 admin header（浏览器带不了），靠单次 flow id 授权。用 `claim` 先占后兑换，重放不会建第二个账号。
2. **`catalogue-login-integration.mjs`（5 项）**：用临时 provider 目录，证明**manifest 单独就够**——三个平台分别用 `status200` / `status404` / `status400_pending` 表达"还没好"，全部正确读为等待然后完成。还验证了设备码真的到达了轮询、已消费的流程返回 410、manual 平台拒绝启动设备流。
3. **修了一处文档漂移**：`auth.rs` 早已豁免 `oauth/callback` 的 admin 要求，但 OpenAPI 仍写着要 admin。两者现在一致，且门禁里加了**显式白名单**（浏览器直达的端点必须点名列出，而不是悄悄省略 `security`）。

**测试自身踩的两个坑**（都记在测试注释里）：provider 目录只在启动时读一次，所以 fixture 必须在启动前写完；`127.0.0.1:1` 这样的死端口会让连接挂起，用活的 mock 地址代替——那是 fixture 的问题，不是被测代码的问题。

**仍未做**（写进计划 §13）：`one_click` 一键导入（需读桌面端凭据库，无一手来源不编造路径）、5.2/5.3/5.5 三个 UI、以及 `token_direct` 仍无 provider 声明它。

---

## 2026-11-18

### 侧边栏文案与页面标题对齐（我漏掉的一处）

操作员问「UI 的侧边分类栏，都按照我说的改了吗」。查下来：**页面内容改了，侧边栏没改**。

| 侧边栏（改前） | 页面标题（已改） | 现在统一为 |
|---|---|---|
| 适配插件 | 网关支持的协议实现… | **协议实现 / Protocols** |
| 订阅账号 | 凭据与授权 | **凭据与授权 / Credentials** |

两处说同一件事用两个名字，单看每处都没问题，所以一直没被发现。

**顺带清掉的重复**：页面标题原本用独立的 `accountsPageTitle` 键，文案与 `subscriptions` 完全相同。删掉重复键，页面直接用导航标签——**一个页面只有一个名字**。

**新增守卫**（`web-src/tests/navLabels.test.ts`，5 项）：每条导航在两种语言下都有文案、账号页标题就是导航标签、插件页的名字与描述都指向"协议"而不是"平台"、导航里不再出现 adapter/插件，以及**覆盖表必须为空**——加一条覆盖就等于把这条检查关掉，那才是这个测试最容易被绕过的地方。

**验证**：前端 **166 项**通过；浏览器实测侧边栏显示「概览 / 上游源 / 协议实现 / 凭据与授权 / 访问密钥 / 请求记录」。

---

## 2026-11-18

### 阶段 5.4：参数覆盖终于能从面板配置了（R6 的一半）

**问题**：后端支持按来源 `delete` / `set` / `rename` 一个请求字段很久了，但**没有任何界面**。而它对应的场景非常具体——上游对 `tools` 返回 400 时，这个来源对所有 agent 客户端都不可用。能力存在却够不到。

**做法**：
- 新增 `GET /api/v1/sources/:id/adjustments`（读回现有规则，编辑时能看到）
- 新增 `AdjustmentEditor`：一个字段名 + 一个操作 + 按需出现的值/新名
- 放在「高级选项」折叠区内——它是针对坏上游的修复手段，不是每人每天都用的字段

**三个有意为之的限制**：
1. **规则不合格就不让加**：`set` 无值、`rename` 无目标都会被存储后在每次请求时被拒，表现为"这个来源莫名其妙失败"。
2. **值按 JSON 解析**：`4096` 存成数字而不是字符串，否则上游会收到 `"4096"`。
3. **只有三种操作、每次一个字段**：通用重写语言能悄悄改变请求含义，而一个能悄悄改变调用方意图的改写功能，比没有更糟。

**顺带核实的一件事**：计划里 5.1 写的是「改造 `source_subscription` 表」，实际**迁移 011 早就做完了**——`source_account` 复合主键 + `position` + 冷却字段 + 级联删除一应俱全。我差点又新建一个重复的迁移（015），写到一半发现表名不一致才停手。**从待办移除。**

**验证**：前端 **161 项**通过（新增 5 项：建规则、拒绝无效规则、JSON 值类型、按位置删除、空列表不渲染）。`build.ps1 -Task verify` 全绿，`contracts.mjs` 35 路径 43 操作。

---

## 2026-11-18

### 端到端验证：从目录建源，关联计数回显

`provider_id` 现在从表单一路带到数据库并回到界面：

```
POST /api/v1/sources  {plugin_id: "pollinations", provider_id: "pollinations", …}
  -> 201，响应含 provider_id: "pollinations"
浏览器：157 平台总数 · 1 已接入 · 10 可代为登录 · 5 上游数量
Pollinations 卡片：免凭据 · 已接入 1
```

**只对新源记录来源**，编辑时省略该字段——否则改个名字就可能把来源悄悄重新关联到另一个插件。

测试数据已用 `DELETE` 清理（204），没有留在库里。

---

## 2026-11-18

### 阶段 2.3：Source 记住它来自哪个平台（迁移 014）

新增一列 `provider_id`（可空、无默认、**不按 base_url 回填**）。理由：

- 可空是**正当状态**——手填端点不是"不完整"，而是"不属于已知平台"
- 不回填是因为按地址匹配是启发式，匹配错会把来源归到操作员从未选过的平台

**过程中撞到并修掉了一个真 bug**：加列后 `SOURCE_COLUMNS` 变 14 列，而 `encrypted_secret` / `config_revision` 的下标常量仍是 13 / 14——与新的 `PROVIDER_ID_INDEX` 撞车，**每一次读取来源行都变成 `STORAGE_ERROR`**。整个 `account_pool` 套件 9 个测试同时失败才暴露出来。

这正是记忆里"加列必须用命名下标常量"那条规则的边界：常量本身没问题，**但加列时后续常量必须跟着位移**。已在注释里写明它们是"偏移量"而非独立计数器。

**验证**：schema 版本 13 → 14，四处断言同步更新；`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 6：把参考目录的 157 个平台全部迁入

之前只有 17 个手写代表。现在 **157 个**（17 代表 + 140 批量迁移），**0 跳过**。

**分类口径**（前缀 + 显式覆盖表，因为前缀是文件命名习惯不是契约）：

| 组 | 数量 |
|---|---|
| `official` | 93 |
| `client` | 31 |
| `free` | 21 |
| `sub` | 14 |

**登录方式**：`manual` 149、`none` 4、`device` 3、`qr` 3。

**两个平台被排除**（校验正确拒绝了它们）：`api-officeace` 与 `api-cloudflare` 的 `base_url` 是**占位符**（`@officeace_base_url`、`@cloudflare_ai_url`），参考项目期望操作员自己提供。写进目录会得到一条"地址是个变量名"的条目，所以生成时跳过——**这是校验在起作用，不是缺陷**。

**必填项收缩**：批量迁移的条目只带参考项目确实记录的字段。一个平台若参考项目自己都没写 `login_url`，我们也不编——`manual` 只在有真实登录页时才有意义。

**验证**：`scripts/providers-integration.mjs` 9 项通过，实测 **157 个平台、0 跳过**。目录测试断言每条都绑定存在的 plugin——`api-officeace` 那次失败正是这条断言的功劳。

---

## 2026-11-18

### 阶段 4：三个页面职责分开，并加断言防止再长回去

**4.1 插件页只说协议**

- 标题说明改为「网关支持的协议实现。接哪个平台不在这里，去「上游源」的平台目录。」
- **搜索只查协议字段**（id / 名称 / `adapter_kind`），不再能搜到厂商名。能搜到厂商名，这页就又是第二个来源列表。

**4.2 账号页改名「凭据与授权」**

- 说明改为「已授权的账号现在怎么样：续期、失效、关联了哪些上游。**新账号从「上游源」的平台目录授权产生。**」
- 页面顶部加一句职责边界：**此页只治理已有凭据；要接入新平台，去「上游源」点登录。**

保留现有的「添加账号」表单没有删除——`REQUIREMENTS.md` 的 P4 阶段要求通用 OAuth2 与静态凭据两条入口，删掉会让「订阅来源」这一类无法接入。改为**在页面上写清两种入口的区别**：目录里有的平台走登录，通用 OAuth2 在这里填。这是我在计划里写「移除创建表单」时没想到的一层——**删除会让需求缺口重新出现**。

**4.4 四条守卫断言**（`web-src/tests/pageDuties.test.tsx`）

| 断言 | 防的是什么 |
|---|---|
| 插件页文本不含任何平台名或平台域名 | 来源又混进插件页 |
| 插件页指向平台目录 | 职责说明被删 |
| 上游源页有创建入口 | 唯一创建点丢失 |
| 账号页无「添加上游」按钮、不出现平台地址 | 账号页又变成接入页 |

**验证**：前端 **156 项**通过（新增 4 项职责守卫）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.5 + 3.6：扫码登录与 OAuth 由 manifest 驱动

**3.5 QR 流程**：`begin_from_catalogue` 现在按 `login` 分支，`device` 与 `qr` 共用同一条启动端点，差异在**操作员要做什么**：

| 形态 | 返回 | 前端 |
|---|---|---|
| `qr` | `detail.qr_png`（base64） | 内联 `<img>`，**不显示授权链接** |
| `device` | `detail.user_code` + `authorize_url` | 显示短码 + 打开授权页 |
| `oauth` | 授权页链接 | 只显示链接 |

三者只渲染一个——同时给两种，操作员不知道该做什么。

QR 的轮询判定单独一套：**平台把状态放在 body 而不是状态码里**，所以 `"status": "expired"` 的 200 不是"继续等"，而是结束。`qr_is_pending` 先看声明的状态码语义，再看 body 里的字符串。

**3.6 OAuth 读 `login_params`**：`preset_start` 从硬编码 `claude_code` 改为**先查目录**。新增契约字段 `login_params.authorize_endpoint`（授权页地址，与 `login_url` 的营销页区分），并在校验里强制 OAuth 平台必须同时有授权端点与令牌端点——缺任一个，按钮会打开一个什么也启动不了的页面。

`token_direct_callback` 为真的平台会被拒绝走 code 交换（Trae 是 token 直传，用授权码交换永远不会完成）。

**验证**：前端 **152 项**通过（新增 QR 渲染测试：data URI 内联、不显示授权链接）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.3 + 3.4：登录抽屉与 manifest 驱动的设备流程

**后端**：新增 `device_flow.rs`，把设备授权拆成三件可声明的事——

| 问题 | 由谁回答 |
|---|---|
| grant 从哪来 | `login_params.device_authorization_endpoint` |
| “还没好”长什么样 | `login_params.pending`（`status200` / `status404` / `status400_pending`） |
| 轮询要带什么 | `login_params.poll_headers` |

`start` 现在**先查目录再回落到内置连接器**：任何 manifest 里 `login = "device"` 的平台都能走通用路径，不需要改代码。WorkBuddy 与 Cline 保留各自的编译实现，因为它们的特殊行为（只认 URL 里的 state、第二个交换主机）还没表达成参数。

新增 `device_login_poll`：把非 2xx 状态码**交给调用方判断**，而不是一律当错误。Qoder 用 404 表示"继续等"，MiniMax 用 400 + `authorization_pending`——把这两个折叠成一个错误，会让正在等待的登录看起来像失败。

**前端**：新增 `LoginDrawer`，生命周期显式化 `starting → waiting → authorized | failed`。

**过程中修的三个真问题**：

1. **`translate()` 遇到不存在的键会崩溃** —— `zh[key]` 是 `undefined` 然后调 `.replace`。后果是**渲染一条错误消息时把整个控制台打成白屏**。改为回落到键名本身：页面活着，缺口可见。这是本轮最有价值的意外发现。
2. **登录成功永远不被察觉** —— `onAuthorized` 是父组件内联函数，每次渲染都是新引用，导致轮询 effect 被拆掉重建，正在跑的那次 poll 被取消。用 ref 持有回调，effect 依赖降到 `[phase, start]`。
3. **轮询在抽屉卸载后继续** —— 只清 timer 不够：await 中的 fetch 仍会 resolve 并排下一次。加 generation 计数，卸载与取消都自增，所有回调先比对代次。

**验证**：前端 **151 项**通过（新增 6 项登录抽屉测试：设备码与授权链接、成功后停止轮询、瞬时失败继续等、410 停止、关闭即取消、启动失败如实报告）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 3.1 + 3.2：上游源页按类分组 + 每个平台带对应登录按钮

**页面结构**（配置的源在上，平台目录在下）：

```
17 平台总数 · 0 已接入 · 8 可代为登录 · 4 上游数量
[搜索]  [状态筛选]

已配置的上游  (4)
  ┌──────────────┬──────────────┐
  │ Local mock   │ WorkBuddy…   │
  └──────────────┴──────────────┘

平台目录          按凭据来源分组。选一个平台即可预填地址与模型。
▸ 官方 Key    3 个     平台签发的 API Key，直接调用。
▸ 订阅反代    3 个     订阅账号授权后由网关反代。
▾ 客户端反代  8 个     上游只服务自家客户端；网关用客户端登录态代理其协议。
   ┌────────────┬────────────┬────────────┐
   │ 豆包 网页版 │ Qoder      │ Cline      │
   │ [扫码登录]  │ [设备授权] │ [设备授权] │
   └────────────┴────────────┴────────────┘
▾ 免费车道    3 个     免凭据或不计费的公开网关。
```

**按钮由 `login` 决定，不由"看起来整齐"决定**：

| `login` | 按钮 | 理由 |
|---|---|---|
| `one_click`/`qr`/`device`/`oauth` | 对应动作按钮 + 「手动添加」 | 网关能驱动 |
| `manual` | 只有「填凭据」 | 网关**不能**驱动；显示登录按钮就是承诺做不到的事 |
| `none` | 无按钮，写明「免凭据，直接添加即可」 | 禁用按钮读起来像"漏了什么" |

**折叠规则**：只记录操作员**真正改过**的组（`localStorage`），没动过的跟默认走。存全部会把今天的默认值冻结进每个浏览器，以后改默认就没效果了。**搜索时强制全展开**——否则搜索框会藏起自己的结果。

**选中平台即预填**：名称、地址、插件、模型全部带进表单，只剩密钥要填。这是"接一个来源不再需要手打地址"的落点。

**过程中修的两个真问题**：

1. **搜索框只在有已配置来源时渲染** —— 全新安装时目录无法搜索。测试直接抓到（`Unable to find a label with the text of: 搜索名称、地址或模型 ID`）。改为两个列表任一有内容就显示。
2. **`Provider.name` 是 `LocalizedText` 而表单要 `string`** —— 加 `providerPreset(provider, language)` 适配器，在操作员阅读的语言里解析一次，表单不必知道本地化结构。

**截图里一个假象**：全页截图显示侧边栏只剩一个图标，但实测 6 个导航项都在 DOM 里（x=14, 179px 宽, `visibility: visible`）。是这个截图后端的拼接伪影，`clip` 参数还会把同一块内容拼成 2×2。**以局部截图与 DOM 测量为准**。

**验证**：前端 145 项通过（新增 10 项：分组、搜索展开、按钮分配、预填、源在目录之上、四个 helper）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 2 完成：Provider 目录契约（2.1 / 2.2 / 2.4）

**新增 `crates/gateway-plugin-registry/src/providers.rs`**

两个字段，回答两个不同的问题：

| 字段 | 回答 | 取值 |
|---|---|---|
| `group` | 凭据**从哪来** | `official` / `sub` / `client` / `free` / `custom` |
| `login` | **网关能不能替你登录** | `one_click` / `qr` / `device` / `oauth` / `manual` / `none` |

**校验规则**（加载时强制执行，失败即跳过该文件并记稳定错误码）：id 形状、名称长度、`base_url` 必须是 http(s)、`login_url` 同理、驱动型流程必须带 `login_params`、非驱动型（`one_click`/`qr`/`none`）**不得**带 `login_params`、只有 `free` 车道可以免凭据、`models` 非空且不超长、重复 id 记为跳过而非静默合并。

**17 个代表 manifest**（`examples/providers/`，`scripts/gen-providers.py` 生成）：`base_url`/名称/模型全部从 `../aigw2/providers/*.toml` 读取，**不是编的**。分布 `official` 3 / `sub` 3 / `client` 8 / `free` 3，登录方式 `manual` 6 / `device` 5 / `oauth` 2 / `qr` 1 / `none` 3 —— 五种实现路径各有代表。

**`device` 的三种轮询语义都在**（这是本轮最容易写错的地方）：
- `status200`：WorkBuddy ×2、Cline
- `status404`：Qoder（上游用 404 表示"继续等"）
- `status400_pending`：MiniMax（400 + `authorization_pending`，与 Cline 相反）
- WorkBuddy 的四个抑制头写成 `poll_headers`，不在客户端临时拼

**新端点**：`GET /api/v1/providers`（17 项，0 跳过）、`GET /api/v1/providers/groups`（按显示顺序，空组也保留）。`contracts.mjs` 立刻拦下了路径漂移——**这正是上一轮把门禁接进 verify 的价值**，否则这次会静默多出两条未文档化的路由。

**过程中修的三个真问题**：
1. **TOML 表作用域**：`models` 写在 `[login_params]` 之后会被吞进该表，顶层字段消失。改为先写 `models` 再写表头，并加测试断言 `login_params` 无泄漏键。
2. **`rename_all = "snake_case"` 把 `OAuth` 变成 `o_auth`**：manifest 里写的是 `oauth`，于是整个 `sub-codex`/`sub-claude` 加载失败。该变体改为显式 `#[serde(rename = "oauth")]`。
3. **测试断言写错**：我最初断言"provider id 不得与 plugin id 重叠"，但 `pollinations`、`wb-gateway` 两边同名是**正常**的（同一平台的两面）。改为断言两者**载荷形状**不混：provider 不带 `adapter_kind`，plugin 不带 `group`/`login`。

**验证**：`scripts/providers-integration.mjs` 9 项通过（目录完整、绑定有效、两轴取值封闭、驱动流程带参、三种轮询变体、WorkBuddy 四头、分组计数一致、载荷形状分离、跳过只给码不给内容）。`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 1 收尾：1.5 / 1.7 / 1.6 完成，1.8 / 1.9 / 1.10 核实为早已修好

**1.5 坏帧语义（修）**：Qoder 与 DeepSeek 都把**任何**解析失败的帧当噪音跳过，流仍能到达 DONE，于是调用方拿到**有洞的成功响应**而日志里什么都没有。现在区分：空载荷或 `:` 开头的 keep-alive 是心跳（跳过），非 JSON 的载荷帧是损坏（失败）。DeepSeek 的 patch 解码器改为返回 `Result` 承载该结论。

**1.7 登录单飞（修）**：两个并发 poll 都会读到 pending 条目、都去兑换同一个**一次性** grant。旧的 consume 只挡住了第二次**写**，没挡住第二次**网络兑换**——对 WorkBuddy/Cline 而言，后者要么浪费 grant，要么让赢家拿到的 token 失效。现在 `poll` 先 `claim` 再读；拿不到 claim 就回 `pending` 且不联系平台。claim 在所有路径都释放（含账号写入失败），所以瞬时故障可重试而不是卡到 TTL。删掉了未使用的 `get`，让不安全的路径**不可用**而不只是"不推荐"。

**1.6 验证用 adapter 解码（修）**：probe 的 SSE 分支用通用 `inspect_probe_frame`（只认 OpenAI 的 `choices`），非 SSE 分支硬编码 `choices` 校验，且 content-type 白名单不认适配器声明的额外格式。后果：**CommandCode（NDJSON）和 Kiro（二进制事件流）即使聊天已适配，验证仍报失败**。现在按 `profile.adapter` 走 `adapter.read()` 判定，content-type 也接受 `extra_content_types()`——与 chat 路径同一标准。

**四项核实为早已修好**（从待办移除，不再重复安排）：

| 项 | 证据 |
|---|---|
| 1.8 验证队列可恢复 | `reclaim_expired_leases`：180s 租约超时标 `failed`，且**不重放上游** |
| 1.9 OAuth 回跳策略 | `auth.rs:31-33` 已对 `oauth/callback` 豁免 Origin/Referer，Host 检查保留（`21c404b`） |
| 1.10 body 超时 | `body_read_error` 区分 `upstream_body_timeout` 与 `upstream_body_read_failed` |
| 1.10 retryable 标志 | `From<RelayError>` 明确携带 `retryable`，不再按状态码重算 |

**验证**：`build.ps1 -Task verify` 全绿，含新增 3 个回归测试（坏帧、单飞、adapter 判定）。

---

## 2026-11-18

### R1：四个入口统一到同一份凭据快照（最大的一项 P1）

`resolve_credential` 是旧路径：它**每次调用都重读当前绑定**。这造成两个具体问题：

1. **新凭据可能发往旧地址**——请求在等 401 时，来源被改址并换绑账号，重试会取到**新账号的令牌**却仍发往**旧目标**
2. **两个入口行为不一致**——OpenAI 入口已用 `bound_credential`，Anthropic 没有；号池、冷却、参数覆盖只在一边生效

修之前 `bound_credential` 只出现在 `chat.rs`。现在覆盖**四个入口**：

| 入口 | 改动 |
|---|---|
| `anthropic.rs` | 换 `bound_credential` + 补 `revision` 固定 + 接上 `adjust` 参数覆盖（原来完全没有） |
| `verification.rs` | 换 `bound_credential`（原来取第一个绑定，号池健康也会报失败） |
| `sources.rs::probe_endpoint` | 换 `bound_credential` |
| `sources.rs::sync_models` | 换 `bound_credential` |

改完后 `resolve_credential` **已无调用者，函数已删除**——留着它是留了一条"重读实时绑定"的捷径，下一个人会顺手用。

**验证**：`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### R4：不再替远端的 agent 批准动作（需求边界）

这条不是普通 bug，是**越界**。`REQUIREMENTS.md:67` 写的是「网关不执行工具」，而 MonkeyCode 适配器做了两件代劳的事：

1. 连上就无条件发 `auto-approve`，远端的工具调用随即**不再询问任何人**执行
2. 远端 agent 提问时回 `answers_json: ""` + `cancelled: false`——这不是"转发"，是**代替用户回答"继续，不给答案"**

改法：

- `ProtocolProfile` 新增 `auto_approve_remote_actions`（默认 **false**）。不发这个帧就拒绝，返回 `upstream_requires_user_input`，让操作员看到明确的"这需要批准"，而不是远端动作悄悄发生。
- 遇到 `acp_ask_user_question` **直接停止并报错**，不再代答。
- 删掉 `reply_question_payload()`。留着未使用的辅助函数等于邀请下一个人把它接回去，函数位置留了注释说明为什么删。

这是我这一轮唯一改动**契约**（`ProtocolProfile`）的地方，所以 `TransportProfile`、`RelayProfile` 与三处转换一并带上该字段；`monkeycode` manifest 未开启，保持默认拒绝。

**验证**：`build.ps1 -Task verify` 全绿。

---

## 2026-11-18

### 阶段 1（部分）：R3 聚合计量、R2 WebSocket 守卫（2 项 P1）

**R3 — 适配器路径绕过了响应上限**

`push_frame` 里 `charge(text.len()).ok()` 把 8 MiB 超限错误丢掉，工具调用则是直接 `push`、**完全不计数量**。后果：同一条内容走 OpenAI 形状会被拒，走适配器形状却通过——两条路径本该是同一份契约，只有一条执行的上限不算上限。

改法：`push_frame` 返回 `Result`；新增 `absorb_adapter_calls` 把整块到达的工具调用计入调用数与序列化字节数，与 `push_value` 同标准。三个回归测试锁定：超限必须报错、调用数必须封顶、正常流仍能聚合。

**R2 — WebSocket 握手绕过 SSRF 守卫**

HTTP 那两跳走 reqwest 的 `GuardedResolver`，但 WS 阶段直接 `TcpStream::connect("host:port")`——**同一条 adapter 的两段传输，一段受检一段不受检**。攻击面很直接：把一个来源指向内网，HTTP 请求会被拒，而 WS 会连上去。

改法：`security::resolve_guarded(host, port, allow_private)` 复用同一个 `GuardedResolver`（名称校验、超时、**全部地址校验**所以公私混答 fail-closed、地址数上限），WS 用解析出的 IP 逐个尝试，不再按域名连接。测试覆盖：私网答案被拒、公私混答被拒、空答案视为失败而非空成功。

**验证**：`build.ps1 -Task verify` 全绿（含新纳入的 contracts 门禁）。

### 阶段 0 完成：门禁、换行、备份路径（3 项）

按 `REMEDIATION-2026-11-18.md` 阶段 0 执行。

**0.1 `contracts.mjs` 门禁——它一直在说谎**

补上 `openapi.json` 缺的两条 login 路由（`/api/v1/subscriptions/login`、`/{id}`，含 GET+DELETE），并**把 `contracts.mjs` 纳入 `build.ps1` 的 `verify` 与 `release`**。此前它游离在门禁之外，失败也不影响"全绿"——一个报告了自己没挣到的成功的门禁，比没有门禁更糟。现在 `PASS 32 API paths / 40 operations`。

**0.2 CRLF——根因不是行尾，是断言**

`git diff --check` 报的是 `opencode.rs`，但真正让 contracts 失败的是**另一件事**：`gateway-domain/src/lib.rs` 是 CRLF，而断言用 `\n` 匹配 `#[serde(deny_unknown_fields)]\npub struct`，于是**同一份提交在 Windows 失败、在 Linux 通过**。修法是读取后规范化 `\r\n` → `\n`，**不改源码行尾**（仓库 89 个文件都是 CRLF，改行尾会造成巨大无意义 diff）。

**0.3 备份默认路径**

`backup.ps1` 在源码检出场景默认读 `repo/data`，而 `preview.ps1` 用 `repo/.local/data`。所以默认备份要么什么也没找到，要么**静默归档了另一套数据**——备份工具选错源比拒绝执行更危险。已改为 `.local/`，实测 `integrity_check: ok`。

**额外发现：本机 DLP 让备份"假成功"**

写这段时实测发现更严重的问题：本机**透明加密代理**会在写盘后重写 `.zip`，文件头变成 `%TSD-Header-###%`，`Expand-Archive` 报「找不到中央目录结尾记录」。

而原代码的"刚写完可读性探测"用 `Expand-Archive` + `try/catch`——**它在文件损坏时不抛异常，只是静默解压出空目录**。所以备份报告成功，归档却不可读。

修法：改用 **PK magic byte**（`50 4B 03 04`）检查。失败时保留文件夹、告知用 `-NoArchive`。

**这里要诚实**：DLP 重写延迟不确定（实测有 t+0 就已重写的情况），短重试只能覆盖延迟情形，**不能保证**。所以输出里明写「秒级确认过，依赖前请再跑 `-Task verify`」，不假装能担保。已验证 `-NoArchive` 文件夹备份在本环境**完整可用**（`integrity_check: ok` + `Archive verified.`）。

**验证**：`build.ps1 -Task verify` 全绿（含新纳入的 contracts 门禁）。

### 完整整改文档 `REMEDIATION-2026-11-18.md`（取代此前所有计划）

操作员说「我不放心你了，你汇总一下全部需要改动的地方，然后给我一个完整的整改文档」。这次不再凭记忆，而是**遍历本地 28 份文档 + 代码实测**后汇总。

**做法**：派两个子代理分别通读（1）四份计划类文档（`PLAN-2026-11-15`、`ONBOARDING-PLAN`、`SOURCE-INVENTORY`、`SOURCE-STATUS`），（2）七份评审与需求文档（`DECISIONS`、`FULL-REVIEW`、`REQUIREMENTS-AUDIT`、`REVIEW`、`FRAMEWORK-REVIEW`、`SCOPE`、`REQUIREMENTS`），各自逐条提炼带出处的待办项，共约 **75 条**。然后我逐条实测核对。

**最大的产出是发现 8 处跨文档冲突**，其中两处会直接导致做错事：

1. **两套 A/B/C/D 分档含义不同**：`PLAN-2026-11-15`/`SOURCE-INVENTORY` 是 A=116/B=7/C=4/D=32（按**配置难度**）；`ONBOARDING-PLAN` 是 A=2/B=3/B2=6/C=4/D=18（按**工作类型**）。同字母不同义。裁决：采用前者，后者改称"批次类型"不再用字母。
2. **`apk-nano`/`apk-wps` 既说"不做（无对话接口）"又列进 Cookie 批次**。裁决：不做。
3. 其余六处：`apk-raccoon` 三种说法、签名类 6 个还是 2 个、`anon-zen` 四种状态、「39 个」与自己表格 36 不符、B 档状态矛盾、请求改写"5 个"还是"部分"。

**核实过程中纠正了自己可能犯的错**：最初把「凭据一致性快照」列为阶段 0 待办，核实提交后发现**早已修好**（`21c404b` 11-15），`bound_credential` 已在 `chat.rs:218/248/301` 生效。同理 `alias 覆盖显式 model@source` 也已修（`65b6d6c` 11-16，标题就是「stop an alias from hiding a real model」）。两项都已从待办移除，只保留真正未修的部分——Anthropic 与 verification 仍未走 `bound_credential`。

**同时实测确认仍然存在的**：`contracts.mjs` 退出 1（亲跑验证）、`aggregate.rs:100` 用 `.ok()` 丢弃超限错误、`lib.rs:1300` 裸 `TcpStream::connect`、`lib.rs:1332` 无条件 `auto-approve`、`api.ts:66` 只发 `account_id`、`login.rs:198-225` 无单飞。

**新增第 9 节「某项是否已修」的核实方法**：评审文档给的是"当时的状态"不是"现在的状态"，每份评审都标注了审查时的 sha，超过该版本的提交都可能已修掉其中某项。以后判断必须三步：查提交历史 → 搜关键符号 → 读当前代码，不能只读评审文档。

**文档结构**：§0 我此前的错 → §1 权威层级 → **§2 八处冲突与裁决** → §3 待改事项总表（A 独立审查 10 项 / B 门禁 2 项 / C REVIEW 13 项 / D 缺失能力 6 项 / E 来源 159 / F UI 6 项 / G 明确不做）→ §4 七阶段执行顺序 → §5 完成定义 → §6 进度表（36 行）→ §7 待你决定 5 项 → §8 依据 → §9 核实方法。

`PLAN-2026-11-18.md` 与 `REFACTOR-PLAN-2026-11-18.md` 已加作废横幅。

### 规划文档补两处缺口：三类来源的对应关系、三页职责边界

操作员问「关于三个分类的问题，以及三个侧边页的问题，你这边都归纳进去了吗」。核对后确认**确实是缺口**：

1. **`PLAN-2026-11-18.md` 全文一次都没出现「官方 Key / 订阅反代 / 客户端反代」这三个词**。我写的是五组（official/sub/client/free/custom），但没说明它与 `REQUIREMENTS.md` 定义的三类是什么关系——等于把用户的原话换成了自己的术语，还没交代换算关系。
2. **三个侧边页的职责边界散落在阶段 B/C/D 里**，没有独立成一章，也没有一条能防止"以后又长回去"的规则。

**补上的内容**：

- **§2.0**：三类与五组的**派生关系表**。三类是一对一映射，`free`（21 个免费车道）与 `custom`（用户自填）是**派生新增**——把 `kilo`（免凭据）放进「官方 Key 渠道」会让人去找 Key；把自填的放进「客户端反代」会让人以为要登录。并说明若希望界面按三类显示，改前端分组函数即可，不动契约。
- **§2.5 三页职责边界**（含五个子节）：
  - 硬规则：**一个对象只在一个页面里可创建**——来源只能在上游源页建，协议实现不创建，账号只能由登录动作产出
  - 三页各自**唯一**回答的问题 + 该有/不该有的内容对照表
  - 单向数据流图（账号页只读来源关系，不允许反向）
  - 现有 6 个页面的去留（4 保留 / 3 改，**不新增也不合并**）
  - **4 条自动化守卫**
- 阶段 B/C/D 各加一行「目标见 §2.5.2」，把阶段与职责边界显式挂钩。

**过程中修正的一处自己写的错**：守卫断言最初写落点 `console-gating-integration.mjs`，但那个脚本是 API 级（只调接口、不渲染 DOM），页面文本断言在那里**根本执行不了**，等于空话。改为落在 `web-src/tests/plugins.test.tsx` 与 `subscriptions.test.tsx`——那里已有 `getByTestId('plugin-…')` 和 `card.textContent` 的现成用法。

**新增 §12 待拍板**：五组 vs 三类（默认五组）、迁移节奏（已定先 15 个）、`qr` vs `oauth` 优先级（默认 `qr` 先）。

**进度表**：22 行 → **24 行**（C/D 各加一条守卫落地）。

### 规划文档定稿：`PLAN-2026-11-18.md`（后续改动以此为准）

操作员要求「再梳理一下，然后做一个规划文档，后续更改按照这个文档执行」。产出 `PLAN-2026-11-18.md`（第三稿），并把第二稿 `REFACTOR-PLAN-2026-11-18.md` 标注作废。

**定稿过程中又纠正了四处事实**（都是实测，不是推断）：

1. **13 个散落来源的归属逐个定死**。`aigw2/providers` 159 个来源按前缀只能归 146 个，剩下 13 个必须点名：`anon-ovh`/`anon-zen`/`kilo`/`pollinations` → `free`；`cline` → `client`；`codearts`/`codex`/`kimi-code`/`minimax`/`search1api` → `official`；`joycode`/`lobster`/`mimo` → `client`。
2. **精确分组数量**：`official` 93、`sub` 14、`client` 30、`free` 21 = 158（原稿写"约 85/23/14/11"，是估的，已改为实测值）。
3. **`minimax` 的 id 不是 `apk-minimax`**。我在代表清单里写错，实测该文件不存在，真名是 `minimax`。凭据文件名不能靠猜。
4. **`apk-qoder` 的 Credits 需在桌面端领取**，必须写进 UI 提示，否则用户会误以为是网关故障。

**文档结构**：现状实测（含后端已有能力的真实边界：`login.rs` 只支持 2 个平台）→ 两个字段的数据模型 → 契约 TOML 结构与校验规则 → **五个阶段**（A 契约 / B 上游源页与登录 / C 插件页去来源 / D 账号页治理 / E 迁移剩余）→ 每阶段验收命令 → 完成定义（DoD）→ 明确不做 → 风险回退 → **§11 执行进度表**（22 行，每次开工收工都要更新）。

**关键取舍**：阶段 A 只迁 **15 个代表**而非 159 个。理由是契约缺口在头几个来源就会暴露，改 15 个比改 159 个便宜。代表的选择标准是**覆盖所有 `login` 变体**，包括最容易写错的 Qoder 404-继续与 MiniMax 400-继续。

**当前状态**：全部 22 行为 `未开始`。第一件可开工的事是阶段 A 第 1 步（15 个 manifest + 加载器 + 枚举校验），纯新增、不碰 UI 与数据库。

### 适配插件页改为按能力分类折叠

操作员指出：**「适配插件页全显的是接入源，后期我还要接入其他能力，比如签到啥的，你这个不能做个分类折叠归纳吗？」**

问题不在排版，**在数据模型**：`PluginDescriptor` 里没有任何字段能表达「这是哪种能力」，所以 UI 只能把 39 个 manifest 平铺成一张卡片网格。只加前端折叠是治不了根的——将来接一个签到 adapter，它没有任何地方可去，还是会和 chat 中继挤在同一个列表里。

**契约层**：新增 `PluginCategory` 枚举（`chat` / `credential` / `embedding` / `retrieval` / `other`）。用枚举而不用自由字符串：manifest 拼错时必须在加载期以稳定错误码失败，而不是产生一个谁也认不出的分类；新增分类属于契约变更，这正是应有的成本。`#[serde(default)]` 默认 `chat`，所以旧 manifest 不改也能加载。

**过程中否决了自己的一版实现**：最初还加了「类别必须与 capabilities 一致」的校验（chat 类别必须能 chat）。跑测试时 `boundaries.rs` 的 `no_chat` 用例失败——它构造「声明能 chat 但关闭能力」的 manifest，期望在**运行期**得到 `PLUGIN_RUNTIME_UNSUPPORTED`，而我的校验在**注册期**就拒绝了它。这不只是测试适配问题：注册期拒绝会让这种组合**在控制台里根本看不到**，而其他所有不支持组合都是「注册成功 + 标记不可运行 + 可查看」。故删掉该校验，`capabilities` 仍是唯一权威。

**38 个 manifest** 全部显式写入 `category = "chat"`，而不是依赖 serde 默认值——读文件的人应该能直接看出它属于哪条车道，将来非 chat 的 manifest 才「看得出差异」而非「因为缺省才相同」。

**UI**：按 `CATEGORY_ORDER` 分组，每组是一个 disclosure（不是分页标签）：未选择时只有第一个有内容的分组展开，其余收起；搜索命中会强制展开所在组，否则搜索框会藏起自己的结果。每组标题右侧写明该组做什么（「转发 chat completions，本网关的基础能力」「产出或续期凭据：平台登录、设备授权、日常签到」），并带计数徽章。另加搜索框与「显示 N / M 个插件」。

**证据**：实测页面高度从 **9622px → 900px**（一屏）；点击折叠后 `.plugin-card` 归零、`aria-expanded=false`；搜 `kiro` 后自动展开且只剩 1 张卡片，状态行显示「显示 1 / 39 个插件」。前端 135 项通过（新增 3 项：分组默认展开策略、按需展开、搜索强制展开、旧 payload 无 category 时回退 chat）。`verify` 全绿。

**局限（要说清）**：当前 39 个插件**全部是 chat**，所以界面上只出现一个分组。分类机制已就位，但 `credential` / `embedding` / `retrieval` 三个分类**目前没有任何真实 adapter**——签到能力尚未实现，只有位置留好了。

### 来源表单：删掉重复的「认证方式」，接一个来源不再需要手打地址

操作员指出两点：**「认证方式」和「适配插件」功能重复**，**「找源来接入太麻烦」**。两条都属实，分开处理。

**一、「认证方式」下拉框已删除（前后端契约不变，`auth_kind` 改为推导）**

逐个数过 38 个 manifest，`auth_kind` 只有 `bearer`/`none` 两个值，而完整信息（凭据放哪里、以谁的名义发）全部在 `protocol_profile.auth_placement` 里：

| 插件声明 | 数量 | 结论 |
|---|---|---|
| `none` + 适配器自持必填凭据 | 13 | 需要凭据 |
| `none` + 完全没有凭据字段 | 5 | 不需要凭据 |
| `bearer`/`header`/`cookie`/`basic` | 20 | 需要凭据 |

下拉框只能表达「要不要凭据」，而这恰恰是 schema 已经说清楚的。它还有**双向矛盾**：

- `metaso`、`opencode` 声明可选凭据、支持匿名，表单强制 `auth = none`，**把操作员刚填的凭据静默丢弃**；
- 反过来，`openai-compatible` 声明可选密钥——这正是「无密钥本地端点（如 Ollama）」的录入口。若无条件推导成 `bearer`，后端会索要一个根本不需要的密钥。

所以推导规则必须看值：`placement=none` 且非适配器自持 → `none`；必填密钥 → `bearer`；可选密钥 → 填了才 `bearer`。

**过程中自己引入又修掉的 bug**：`credentialShape()` 读的是原始 `auth_schema`，而 `pluginFields()` 对空 schema 会补一个宿主密钥字段（这正是让旧适配器能带 key 的机制）。于是「判定为匿名」和「仍渲染密码框」同时发生，`source-secret` 找不到。改为按**实际渲染的字段**判断。

**二、35 个来源现在预填厂商地址**

原来 19 个 manifest 只把地址写在描述散文里，另外 19 个连散文都没有，等于让操作员自己查地址再手打。做法：

1. 契约加 `FieldSchema.default`（`Option<String>`），带三道校验：**敏感字段禁止携带默认值**（默认值会打进二进制、进版本库，等于源码里的可用凭据）、长度上限 2048、`base_url` 的默认值必须是合法 http(s) URL、`select` 的默认值必须在选项内。
2. `PluginSummary` 增补 `model_policy` 与字段默认值，控制台才拿得到。
3. 逐个补地址，**每个都有出处**：19 个来自 manifest 自身描述，14 个来自参考项目 `../aigw2/providers/*.toml` 的 `base_url`，2 个（WorkBuddy）两处都有。**剩下 3 个不填**：`client-relay-v2`、`client-reverse-proxy`、`officeace`——它们的地址本来就属于用户自建部署，预设等于编造。

**三、固定模型清单改勾选**

10 个 `allow_custom = false` 的来源（`cloudcode`、`deepseek`、`devin`、`doubao`、`kiro`、`kuku`、`lobster`、`metaso`、`raccoon`、`yuanbao`）只接受清单内模型名，手打一个不存在的名字会得到 `PLUGIN_MODEL_NOT_ALLOWED`，而该错误码前端未本地化。改为主文本改为勾选清单，清单在选中插件时自动预选。

**四、顺手修掉的两处噪音**

- 「允许内网地址」移到折叠的「高级选项」——它做的是**放宽 SSRF 保护**，不该与连接字段平铺。
- 删掉「已更换适配器并清空草稿密钥」提示行：`required` 属性与占位符已经表达同一件事。
- 地址提示在默认值已填入时不再重复同一串 URL。

**证据**：前端 132 项通过（新增 3 项锁定推导规则）；`scripts/build.ps1 -Task verify` 全绿。浏览器逐个验证六种形态：`kiro` 四行 JSON 框 + 模型仅 `claude-sonnet-4.5`；`doubao` 三行 Cookie 框 + 5 个模型勾选；`officeace` `key:secret`；`kilo-gateway` 无凭据控件；`deepseek` 预填 `https://chat.deepseek.com/api`。截图见本轮过程记录。

**未做**：`tier-a.json` 的 116 个 API 来源批量导入仍只有命令行脚本（`scripts/import-sources.mjs`），界面里没有入口。若要做批量勾选+填 Key 的面板，需要另开一项。

### `b656a25` 建立变更流水账

新建本文件。仓库原有 25 个带日期的分析文档，各自冻结在写下那天，之间**没有任何时间轴记录**，导致同一件事被反复论证、改动可能被后续推翻而无人察觉。README 首屏加了指向本文件的说明。

### 来源页布局修复（4 个实测缺陷）

操作员反馈「框架缩放 UI 设计都不太好」。用浏览器在各视口实测取值，不是靠观感：

1. **大屏反而变窄**：`auto-fit` 让 1536px 出 2 列 620px，而更宽的 1680px 出 **3 列 456px**——窗口变大卡片缩小 26%。改为单断点两列后：940px→330px、1280px→492px、1440px→572px、1680px→692px、1920px+→717px，宽度随窗口单调递增。
2. **嵌套滚动条**：模型列表有 140px 内滚动区，卡片本身又不随内容变高，形成滚动条套滚动条。改为每模型一行、卡片自适应高度，1280–1920px 下**零内部滚动**。
3. **行内 158–197px 空白**：模型名只有 4–6 字符，状态固定在右列。改为名称紧邻状态（间距 10px），详情行占满整行。
4. **重复文案**：`Local mock` 卡片「演示」出现两次（类型徽章+状态徽章）；「同步会联系上游获取模型列表…」在 4 张卡片各说一遍 → 整页一次；「最近一次请求结果」是无内容跟随的孤立标签 → 删除。

**两个反复踩到的坑**：`rust-embed` 编译期嵌入 `web-dist`，改前端必须停服务→删 exe→重建，否则跑旧包；前端重建后 CSS 哈希会变，但浏览器仍缓存旧文件，实测 `getComputedStyle` 才发现样式没生效，需带时间戳强制刷新。

---

## 2026-11-17

### 来源表单逐字段梳理：该删什么、该改什么

**背景**：操作员问「这些字段你觉得需要吗」。截图里是「添加/编辑上游」的 9 个字段。

**结论先行**：4 个该删/该改，4 个该留。**已于 2026-11-18 全部实施**，见上方条目。

**核对方式**：逐个读 38 个 `plugin.toml` 的 `auth_schema` / `source_schema` / `model_policy` / `protocol_profile`，再对着后端 `sources.rs`、`lib.rs`（relay）、`pluginFields.ts` 的实现确认每个字段真正的作用，不靠观感。

**四个确定问题**：

1. **「认证方式」下拉框应当删除。**
   - 38 个来源的 `auth_placement` 已完整描述凭据怎么送（none 17 / bearer 16 / header 2 / cookie 2 / basic 1），下拉框只有 `bearer`/`none` 两态，与 schema 重复表达同一件事。
   - 它对 5 个来源会**误拦**：`placement = none` 且非适配器自持凭据时，UI 强制 `auth` 必须为 `none`，否则提交报 `pluginNoAuth`。命中来源：`kilo-gateway`、`metaso`、`opencode`、`ovh-anon`、`pollinations`。其中 `metaso` 与 `opencode` 的 secret 是 `required = false`——填了确实更好用，但表单会逼你清空。
   - 后端 `auth_kind` 字段保留不动，改为由 schema 推导（有必填 secret → `bearer`，否则 → `none`）。

2. **「允许内网地址」应当移入折叠区。**
   - 38 个 manifest 的 `source_schema` **全部只有 2 个字段**（`base_url` + `allow_private`），对每个来源都一样。
   - 它做的是**放宽 SSRF 保护**（`security::base_url` 的 `allow_private` 开关），不该与日常字段平铺，容易被顺手勾选。

3. **`allow_custom = false` 的 10 个来源不该允许手输模型 ID。**
   - 命中：`cloudcode`、`deepseek`、`devin`、`doubao`、`kiro`、`kuku`、`lobster`、`metaso`、`raccoon`、`yuanbao`。
   - 这些来源的模型名由 `model_policy.models` 固定，手输错名字后端直接 400 `PLUGIN_MODEL_NOT_ALLOWED`（`sources.rs:73`），而该错误码**前端未本地化**，会显示裸英文码。
   - 需要把 `model_policy` 加进 `PluginSummary`（当前 `plugin_summary()` 未序列化该字段），前端据此把文本框换成只读勾选清单。**这是后端改动，未做。**

4. **「已更换适配器并清空草稿密钥」这行提示应当删除。**
   - 切插件后三处说同一件事：该提示行、密钥框占位符变成「需要重新填写」、以及 `required` 属性触发的浏览器校验。

**应保留**：上游名称（唯一人类可读标识）、适配插件（38 个来源的差异全在此）、上游根地址（必填，各来源语义不同：有的填到 `/v1`，有的填根地址）、启用此上游（先配好再启用的场景真实存在）。

**顺带发现**：截图里凭据提示是「这个来源是匿名车道，不需要凭据」，但源码中该位置文案是 `credentialNotNeeded: '此来源不需要凭据'`（`zh.ts:64`）。全仓库搜不到「匿名车道」，说明**浏览器加载的是旧构建包**。`rust-embed` 编译期嵌入 `web-dist`，cargo 不监听资产变化；已为此刻过断言（`console-gating-integration.mjs` 比对 served/disk 资产哈希），本次仍需重新构建确认。

**状态**：结论已于 2026-11-18 全部实施（删下拉框、折叠内网开关、固定模型改勾选、删重复提示），并额外补了 35 个来源的地址默认值。

### `1523d60` 凭据控件按来源形态显示

**改了什么**：
- `web-src/src/lib/pluginFields.ts` 新增 `credentialShape()`，返回 `none | optional | cookie | json | pair | token` 六态，由显式 id 集合决定。
- `web-src/src/components/PluginFields.tsx` 重写：Cookie 段用 3 行文本框、复合 JSON 用 4 行文本框、`key:secret` 单行、匿名来源不渲染输入框只给说明、复合凭据占位符给示例结构。
- `zh.ts` / `en.ts` 补齐各形态文案；`base.css` 加 `.field-note`。

**为什么**：一个单行密码框无法表达五种凭据形态。`kiro` 需要 `{"accessToken":…,"profileArn":…}` 整段 JSON，塞进「API 密钥」单行框既看不全也像填错；`kilo-gateway` 不需要任何凭据，却显示一个禁用密码框，让人以为漏填。

**为什么用显式映射而非推断**：manifest 契约 `FieldSchema` 是 `#[serde(deny_unknown_fields)]`，没有「复合凭据」这种 kind；从 `description` 散文推断会在有人改文案时静默失效。

**过程中修掉的自身错误**：
- 第一版凭据分类凭记忆写，6 处错（把 `trae`、`wb-gateway` 当 Cookie，`qwenwork`/`raccoon` 当 JSON），读 manifest 后逐个改正。
- 匿名分支最初把整个字段换成说明，连 `source-url` 一起吞了，前端测试立刻报找不到 `source-url`。地址对所有来源必填，只有凭据字段该变形态。
- `client-relay-v2` 一度被归为 Cookie，实际是设备授权 JWT，已移出。

**证据**：前端 129 项通过；25 套件 / 340 项全绿；fmt/clippy 干净。浏览器验过六种形态。

### `ec62fe7` 表单加宽、费用警告降级

表单从 600px 加宽到 720px（`.modal-wide`），「每个所选模型会发送真实补全请求」从 `notice-warning` 黄色告警框降为普通 `.hint`。

**背景**：操作员反馈「接入源上面的内容怎么这么多，感觉好混乱」。先试过三种结构重组（折叠模型+验证、折叠验证、精简提示文案），**全部被前端测试套件拒绝**——测试断言 `source-models` 可达、`verificationCost`/`pluginHint` 全文匹配。据此判定布局本身是有意设计，改为只调宽度与视觉重量，文案一字未动，并记录了这个「测试即契约」的约束。

### `95c84cc` 上游不给 total_tokens 时显示合计

`format.ts` 新增 `usageTotal()`：`total_tokens` 缺失时用 input+output 求和。此前显示「未知」，但拆分项其实是有的。

### `205fbd0` 内置适配器在来源表单里不可达（致命）

`pluginRunnable()` 原先要求 `adapter_kind === 'openai_compatible'`，导致下拉框只有 19/39 个插件——**20 个内置 adapter 全部消失**，操作员根本无法添加客户端反代来源。改为信任宿主自己的 `runnable` 结论。

同批还修了第二个致命问题：`pluginSchemaSupported()` 对 `auth_placement = none` 的内置 adapter 要求「必须没有必填 secret」，于是所有自己管凭据的 adapter（COSY 签名、Cookie 注入、复合 JSON）全部报「当前网关无法存储此字段结构」而禁止保存。加了 `adapterOwnsCredential` 例外：内置 adapter 的 `auth_placement = none` 意思是「宿主不要加 header」，不是「不需要凭据」。

### `0189ad9` 需求一致性审计

新建 `REQUIREMENTS-AUDIT-2026-11-17.md`，对着 `REQUIREMENTS.md` 逐条核对。结论：主体方向未偏离；发现真实缺口——客户端反代来源的授权在面板上无入口，已由 `de715b6` 补上。

### `de715b6` 面板内完成客户端反代授权

新增 `PlatformLoginPanel`：列出本构建真正实现的平台、展示授权链接、设备码场景渲染短码、轮询跨失败仍继续、支持取消。

**过程中修的接口猜错**：测试最初按 `id` 和顶层 `user_code` 写，实际后端返回 `login_id` 和 `detail.user_code`，测试与前端类型同步改正。

### `131c793` `8052bac` `3bb7c38` `49bb2b7` `b343522` `4fb2ed2` `31eb8aa` `61c6da9` `f783eff` 适配器线格式修正（9 个）

对照参考项目逐个核 wire format 与请求头，修掉 18+ 处偏差。典型案例：

- `f783eff`：Trae 补齐 15 个官方客户端请求头（`x-cloudide-token`、`x-app-id` 固定 UUID、`x-ide-version 0.1.52` 等）。
- `49bb2b7`：OrcaTerm 的 input id 必须是真 UUID v4；MiMo 的 msg id 长度。
- `b343522`：Accio 的签名 query 参数、Coze 的 JSON 凭据。
- `61c6da9`：CloudCode request id 形状；Kuku thinking-level 注释。
- `4fb2ed2`：Devin 客户端头与可选 org id。

**方法**：每条都对着参考实现的最小可复现差异改，不靠推测。

---

## 2026-11-17 之前（摘要，详见 git log）

适配器层从零到 20 个内置 adapter，逐个对齐参考项目。关键节点：

- `ecc29f1` 引入内置 adapter 层与第一个平台。
- `086d0ab` `f21967d` `8a979d5` 声明式签名，与 JoyCode 参考算法交叉验证。
- `2209f5e` Cookie 放置方式，浏览器会话类上游可录入。
- `3daf7fa` `ea14917` 可复用的 preparation 请求（会话类平台）。
- `1fdb303` Kiro AWS Event Stream 二进制分帧。
- `26bb7bd` DeepSeek web PoW 链与 object-patch 流。
- `618cbf5` Kuku 三跳协议、两个一次性 id。
- `b78d96a` Qoder COSY 签名与信封 SSE。
- `4c29f8d` MonkeyCode 任务 + WebSocket ACP 流（依赖 `tokio-rustls` 只开 ring，先前因缓存无 aws_lc_rs 失败过一次，见 `6486007`）。

---

## 已知未解决（截至 2026-11-17）

来自独立审查 `FULL-REVIEW-2026-11-17.md`，均**未处理**：

| # | 问题 | 位置 |
|---|---|---|
| 1 | Anthropic 入口仍用旧 `resolve_credential()`，不走共享执行内核（revision 绑定、账号池、冷却、请求调整） | `anthropic.rs:538-583` |
| 2 | MonkeyCode WebSocket 用裸 `TcpStream::connect`，绕过 `GuardedResolver` 与地址检查 | `monkeycode.rs` |
| 3 | 聚合路径 `self.charge(text.len()).ok()` 忽略容量错误，工具调用追加未走统一上限 | `aggregate.rs:97-117` |
| 4 | MonkeyCode 自动回复 `auto-approve` 与 `cancelled:false`，等于代远端批准动作 | `monkeycode.rs` |
| 5 | 模型验证只解析 OpenAI JSON/SSE，NDJSON / EventStream adapter 可能误报失败 | `verification.rs:404-500` |
| 6 | 面板缺账号池/冷却、有序故障转移目标、重写规则编辑器；账号页混装订阅登录与反代登录 | UI |
| 7 | 登录生命周期：网络交换前无单飞；被拒的轮询仍显示 pending；取消失败会清掉 UI 的 id | `oauth.rs` / UI |
| 8 | Qoder、DeepSeek 对坏帧静默丢弃 | adapters |
| 9 | `backup.ps1:37-41` 默认路径为 `repo/data`，与预览用的 `.local/` 不一致 | `backup.ps1` |
| 10 | `contracts.mjs` 报「Mounted API paths drifted」（登录路由未进 OpenAPI），且不在构建门禁里 | CI |

**环境性未验证**：所有来源都**没有真实验收**（无账号/授权）；无 Docker、WSL 已禁用，**Linux 部署未验证**。

# 变更流水账

按时间**倒序**记录每一次改动。目的只有一个：后面忘了当时为什么这么改、改到哪一步、还差什么，看这里。

规则：

- 每次改动落一个条目，写清**改了什么 / 为什么 / 证据 / 剩余**。只有结论、没有依据的条目没有价值。
- 提交号、测试数量、截图路径都要能对上；对不上就写「未验证」，不写「应该没问题」。
- 只记事实与判断依据。不把「写了 manifest」写成「已接入」，不把「模拟测试通过」写成「真实验收通过」。

相关文档：`REQUIREMENTS.md`（需求权威）、`REQUIREMENTS-AUDIT-2026-11-17.md`（需求一致性）、`SOURCE-MATRIX.md`（来源矩阵）、`SOURCE-STATUS-2026-11-15.md`（接入现状）、`UI-CHECKLIST.md`（UI 验收）、`FULL-REVIEW-2026-11-17.md`（独立审查）。

---

## 2026-12-23（组成员快速档 `fast` / `ultrafast`：按成员发 `service_tier`，闭 magpie Group.Fast / Group.Ultra 差距）

- **为什么做**：magpie 差距巡检——`_refs_magpie/groups.go` 的成员带 `Fast` / `Ultra` / `CanFast`，`gateway-routing.md`「服务档」一节：组可以把某个成员以供应商快速档发出（Chat/Responses 的 `service_tier` 为 `priority` 或 `ultrafast`，账号不支持时退 `priority`）；`client.js` 成员行有 `d.fast` / `d.ultra` 列表并可切「Standard / Fast / Ultrafast」。本项目此前完全没有成员的快速档概念，组里只能按模型选，不能按速度档发。
- **改了什么**：
  - `crates/gateway-domain/src/lib.rs`：新增 `ServiceTier { Standard, Fast, Ultrafast }`（`parse` 接受 `standard/fast/priority/ultrafast`，`wire_tier` → `None / priority / ultrafast`），带 `service_tier_tests`。
  - `crates/gateway-relay/src/lib.rs`：`TransportProfile.service_tier: Option<&'static str>`（默认 `None`）；`send_with_profile_and_body` 在 adapter 产出 body 之后、`adjust` 之前把 `service_tier` 写进 JSON body；`Standard` 不写字段（不是写 `default`）。
  - 存储：迁移 `047_group_member_tiers.sql`（`route_group_member_tiers(group_name, source_id, model, tier)` + 组删除触发器），`migrations.rs` 注册；`Store::route_group_member_tiers` / `replace_route_group_member_tiers`。
  - 控制面 `crates/gateway-control/src/groups.rs`：`PUT /api/v1/groups` 接受 `tiers: [{source_id, model, tier}]`（白名单；非法值或非本组成员 400 `INVALID_GROUP_TIER`；`standard` 即清除该条；省略 `tiers` 保留已存）；`GET /groups`、`PUT` 回显、`GET /groups/{name}/plan` 都带 `tiers`；`share`/`copy`/`import` 按 provider/model 随组文档传递 `tier`。
  - 路由 `routes.rs`：`plan_targets` 记下解析到的组名（thread-local `GROUP_FOR_TARGET`，每次调用先清），新增 `planned_group()` / `plan_target_tiers()`。
  - 请求路径：`chat.rs`（覆盖 `/v1/chat/completions` 与 `/v1/responses`）与 `anthropic.rs`（`/v1/messages`）在 `plan_targets` 后读 `tiers`，给每个候选的 `TransportProfile.service_tier` 赋 `tier.wire_tier()`。
  - 前端：`types.ts`（`GroupMemberTier` / `RouteGroupTier` / `RouteGroup.tiers`）；`GroupRow.tsx` 新增 `TierScope` 区块（成员逐行下拉：标准 / 快速 / 超快，`data-testid=group-tier-N`；`GroupDraft.tiers`、`draftOf`、`sameDraft`、`normalizeDraft` 路径）；`ConnectionModelsAndGroups.tsx` 保存带上 `tiers`；`api.ts` 参数类型；i18n zh/en 文案（`groupTiersTitle` 等 7 键）；`features.css` `.group-tier-list`。
  - 契约：`scripts/openapi.mjs` 增 `RouteGroupTier` schema、`RouteGroup.tiers`、保存体 `tiers`、`GroupPlan.tiers`、共享文档 member `tier`；`openapi.json` 重新生成；`scripts/backup.ps1` schema 46→47。
  - 测试：`crates/gateway-relay/tests/local_upstream.rs` 新增 `a_member_tier_reaches_the_wire_as_service_tier`；`crates/gateway-control/tests/group_tiers.rs` 新增 2 条（fast/ultrafast/standard 落线 + 保存/列表/plan 回显；非法档、非成员 400、省略保留）；`web-src/tests/modelsAndGroups.test.tsx` 新增 2 条（逐成员下拉保存、存量档位显示与归零）并给既有 4 条全量断言补 `tiers: []`。
- **证据**：全 workspace `cargo test --workspace --offline` 62 个测试目标 **860 过 / 0 败**；`gateway-control --lib` 204；`--test group_tiers` 2；`gateway-storage --lib` 52；`gateway-domain` 4；`vitest run` 40 文件 **311**（+2）；`tsc --noEmit` 干净；`vite build` OK；`node scripts/contracts.mjs` PASS（114 路径 / 133 操作）。真机 18815（新二进制 `D:/gw-target/debug/gatewayd.exe` 拷到 `x86_64-pc-windows-msvc/debug/` 后重启）：`PUT /api/v1/groups` 新建 `probe-tiers4` 带 `tiers:[fast]` → 201 回显；改 `ultrafast` → 201；非法 `turbo` → 400 `INVALID_GROUP_TIER`；`plan` 与 `share` 回显 `tier`；用临时访问密钥 `POST /v1/chat/completions`（demo 上游）→ 200 且请求记录/attempts 正常；DELETE 组 204、DELETE 临时密钥 204；`ui-audit 1440` 与 `390` 双端 PASS。
- **环境坑**：18815 的 `steady` 组与若干连接 `available_connection` 不通过（demo 数据里 package 连接或凭据状态），用 `pc_demo_local` / `demo-chat` 新建探针组才能 201；`/v1/chat/completions` 要访问密钥（`ACCESS_KEY_REQUIRED`），临时 `POST /api/v1/keys` 取 token（不明文落盘日志）。
- **剩余（待确认）**：`Ultra` 的「账号不支持时退 priority」需账号能力表（参考 `UltraOn`），当前一律按组声明发 `ultrafast`；模型级快速档（非组成员）与账号级默认档（`CodexServiceTier` 等价物）未做；成员级 `effort` 固定、masking 等大件照旧。

## 2026-12-23（插件策略 seat 补 `pace` / `tokens`：与内置策略同源，闭 magpie 差距）

- **为什么做**：magpie 差距巡检——`_refs_magpie/client.js` 里 `pace`/`usage` 这两路策略按 seat 的 `pace`（剩余额度每小时到最近到期）和 `tokens`（近期发出的 token）来排；本项目 `seat_json` 此前把 `pace`/`tokens` 恒写 `null`（注释「not tracked here」），插件策略拿不到与内置策略同一份数据，属于「数据同源」的残留缺口。`Seat` 上已有 `pace` 与 `used_weight`，只差给插件策略也加载。
- **改了什么**：
  - `crates/gateway-control/src/routes.rs::plan_group`：`plugin_strategy = is_plugin_strategy(strategy)`；`usage_map`（`usage_weights` 衰减窗口）在 `Strategy::Usage` 或插件策略时都加载；`pace` 在 `Strategy::Pace` 或插件策略时都读 `Allowance::pace_per_hour`。`speed_map` 仍只对 `fast` 加载（参考无 `speed` seat 字段）。
  - `crates/gateway-control/src/strategies.rs::seat_json`：`"pace": seat.pace`、`"tokens": seat.used_weight`（原为 `Value::Null`）；头部注释同步（不再说 `pace`/`tokens` 缺席）。`null` 只在无读数/无流量时出现，语义仍是「未知而非 0」。
  - 测试 `crates/gateway-control/tests/gateway_strategy.rs`：模块加 `byTokens`（按 `seats[i].tokens` 排序）、`byPace`（按 `seats[i].pace` 降序、未知最后）两个策略；新增 `a_plugin_strategy_reads_the_same_token_total_as_the_builtins`、`a_plugin_strategy_reads_the_same_pace_figure_as_the_builtin` 两条集成测试；插件列表断言 6→8。
  - 差距文档 `gateway-next-vs-magpie-差距-2026-12-17.md` 2.7 增行「插件策略 seat 字段（pace / tokens）」并 P1 #7 备注补「已补」。
- **证据**：`cargo test --workspace --offline`（`+stable-x86_64-pc-windows-msvc`，`CARGO_TARGET_DIR=D:/gw-target`，`NODE_OPTIONS=''`）全 workspace 0 失败；`gateway-control --lib` 204、`--test gateway_strategy` 9（+2 新增）、其余各 tests 全绿；`tsc --noEmit` 干净；`vitest run` 40 文件 309 全绿；`node scripts/contracts.mjs` PASS（114 路径 / 133 操作）；`vite`/cargo build OK。真机 18815（`%TEMP%/gw-ui-audit`）：换新构建后 `/api/v1/health` 200、`/api/v1/strategies` 200、`/api/v1/groups/free/plan` 200；`ui-audit 1440` 与 `390` 双端 PASS。
- **环境坑**：本机 `CARGO_TARGET_DIR=D:/gw-target` 时，`gateway-provider-host.exe` 需在 `D:/gw-target/debug/`（`cargo build -p gateway-provider-host`）；测试进程查找的是 `target/debug/debug` 或 `target/debug` 的 host，缺失导致 `agent_config` 8 项 / `host_negatives` 2 项「host binary unavailable」——构建 host 到 `D:/gw-target/debug/` 后全绿。
- **剩余（待确认）**：默认策略是否改 Quota first / 默认亲和是否改 auto（产品决策）；masking、Gemini 入口、账号组、分类器等大件；`speed` 是否也透给插件策略（参考无此 seat 字段，暂未加）。

## 2026-12-23（`turn` 会话亲和：轮内保持、用户再开口重新选路）

- **为什么做**：magpie 亲和模式有 `auto/session/turn/off/strict`；本项目此前只有 `off/session/strict`。`turn` 与 `session` 同表（`group_affinity`），差别只在：请求是不是同一轮里的工具回传。
- **改了什么**：
  - `plan_context.rs`：`PlanContext.within_turn`（最后一条是 `tool`，或助手带 `tool_calls` 的续写 → true；普通用户消息 → false）。2 条单测。
  - `routes.rs::affinity_hold(…, within_turn)`：`turn` 且非轮内 → 返回 None（不读 hold → 下一轮重新选路）；轮内照常读 hold。
  - `groups.rs`：保存/导入校验允许 `"turn"`；`GET /groups/{name}/plan` 新增查询参数 `within_turn`（默认 false，只读不写）。
  - 存储层 `allowances.rs::last_used_by_connection`：`created_at` 同毫秒时用 `rowid` 破平（否则 `rotate` 的「最近最少用」会退回列表顺序）。
  - 前端：`GroupAffinity` 加 `'turn'`；组编辑器「会话保持」下拉加「单轮内」；zh/en 文案 + `INVALID_GROUP_AFFINITY` 错误文案；`openapi.json` 枚举 `off/session/turn/strict` + plan 的 `within_turn` 参数。
  - 顺手修契约漂移：`openapi.mjs` 补注册 4 个已挂载路径（`/api/v1/otlp`、`/api/v1/otlp/test`、`/api/v1/requests/export.csv`、`/api/v1/requests/stream`）；`backup.ps1` schema 45→46（迁移 046 已存在）。
- **证据**：`cargo test -p gateway-control --lib` 204；`--test group_controls` 6（新增 `turn_affinity_holds_within_a_turn_and_routes_afresh_on_the_next`）；`route_strategy` 19、`route_groups` 9、`gateway_strategy` 8、`failover` 7、`magpie_accounts` 6；`gateway-storage --lib` 52（新增 `last_used_order_breaks_millisecond_ties_by_insertion`）；`vitest run` 309；`tsc --noEmit` 干净；`vite build` OK；`node scripts/contracts.mjs` PASS（114 路径 / 133 操作）。
  - 真机 18815（`%TEMP%/gw-ui-audit/data`）：`PUT /api/v1/groups` 存 `affinity:"turn"` 201；`plan?within_turn=true/false` 200；`affinity:"forever"` 400 `INVALID_GROUP_AFFINITY`；DELETE 204；`ui-audit 390/1440` 双端 PASS。
- **剩余（待确认）**：`auto` 亲和档位（依赖缓存命中数据，接口形态未定）；`fast` 每第 5 个未测成员主动探测；默认策略是否从 `order` 改 Quota first（magpie 默认，属行为变更）。

## 2026-12-23（路由策略补 `pace` / `smart`；magpie 差距巡检收口）

- **为什么做**：magpie 差距巡检（对比 `_refs_magpie/gateway-routing.md` + `client.js` 的 MODES）——上轮已完成 `cheap/fast/usage`，剩 `pace`（按剩余额度/小时到重置）与 `smart`（Quota first：最早到期优先、90%+ 降档）可落地；`Allowance.windows` 已有 `resets_at/runs_out_at/used_percent/aside/credits`，不需要新数据模型。
- **改了什么**：
  - `crates/gateway-control/src/routing.rs`：`Strategy` 加 `Pace`/`Smart`（parse/as_str/uses_allowance）；`Seat` 加 `pace: Option<f64>`、`tier()`（used≥98→2、≥90→1）；`Pace`：band（0 有额度 / 1 tier>0 / 2 spent）→ pace 降序 → 原序；`Smart`：rank（0 有额度未到 90% / 1 未知 / 2 90%+ 或 spent）→ expiry 升序 → 原序。单测 +4（pace 排序与 90% 降档、smart 排序与 tier、parse/uses_allowance）。
  - `allowance.rs`：`Allowance::pace_per_hour(now)` = 最早到期（`runs_out_at.or(resets_at)`）且仍有余额、非 credits 窗口的 left ÷ 距到期小时；`None` 语义（无 deadline / 已过期 / 无 share）；单测 +3。
  - `routes.rs::plan_group`：`Pace` 时每成员计算 `pace`（从 `state.allowances`，无额外查询）；`Smart` 走既有 `allowance` 填充（`uses_allowance()` 已含）。
  - `gateway-storage/src/groups.rs::STRATEGIES` 加 `"pace","smart"`；`strategies.rs /api/v1/strategies` 内置列表加两项；前端 `types.ts`（BuiltinStrategy）、`GroupRow.tsx`（STRATEGIES 选择器）、`zh.ts/en.ts`（2 组文案）。
  - 集成测试 `tests/route_strategy.rs` +2（pace 按 >0/h 排、90% 排后、未测在中间；smart 按最早重置 + unknown 在中 + 90% 后）；旧测试 `an_unknown_strategy_is_refused...` 的未知样例由 `smart` 改 `"nope"`；`strategyPicker.test.tsx` +1（下拉含 到期前用完/额度优先 并可选中）。
- **证据**：`cargo test -p gateway-control --lib` **202**、`--test route_strategy` **19**、`--test group_controls/route_groups/busy_routing/gateway_strategy/route_chain/failover/magpie_accounts/allowance_outlook` 全绿（`agent_config` 8 项失败因本机 Node 无 permission model，非本次）；`gateway-storage --lib` **51**；`tsc --noEmit` 干净；`vitest run` **40 文件 307→308**（strategyPicker 4 项）；`vite build` 通过；`build.ps1 -Task build` 产 `D:\gw-target\...\gatewayd.exe`（02:38）。
  - 真机 18815（数据 `%TEMP%/gw-ui-audit/data`，重启后）：`GET /api/v1/strategies` → `[...,"usage","pace","smart"]`；`PUT /api/v1/groups` 存 `strategy:"pace"` 返回 201，DELETE 204；`ui-audit --width 390` 与 `1440` PASS。
- **剩余（待确认，未动手）**：`turn` 亲和档位（需「轮次」定义，当前无入口）；`fast` 每第 5 个未测成员探测；默认策略仍是 `order`（magpie 默认 Quota first —— 改默认属行为决策）。


## 2026-12-22（路由策略补 3 个：`cheap` / `fast` / `usage`；`pace`/`smart` 待数据模型与分类器）

- 存储层（`gateway-storage/src/requests.rs`）：
  - `usage_weights(now, window_ms, half_life_ms)` — 按 `(source_id, model)` 输出指数衰减 token 总量（`input+output+cache_read`，缺字段不计；半衰期 0 退化为普通累加）。
  - `speed_samples(now, window_ms, half_life_ms)` — 仅流式成功请求（`stream=1 AND status='success'`）；`ttft_ms` 加权均值 + `decode_tps` 加权均值（解码时间 = `duration_ms - ttfb_ms`，缺 `ttfb` 用整段）；失败行与无计数行不产出数字但计入样本数。
  - `groups.rs` 的 `STRATEGIES` 白名单加 `cheap`, `fast`, `usage`。
- 路由层（`routing.rs`）：`Strategy` 加 `Cheap`/`Fast`/`Usage`；`Seat` 加 `price: Option<f64>`（input+output 每百万 US$）、`speed: Option<Speed>`、`used_weight: Option<f64>`；
  - `Cheap`：有价按价升序、无价排后（不当作免费）、同价保原序；
  - `Fast`：`ttft + 200/tps` 比较；某个半测缺失用全体实测席位的中位数补；最快 ±10% 内保持列出顺序（简单版，无每第 5 个未测探测）；
  - `Usage`：`used_weight` 升序，未用过=0 排最前；等值保原序。
- `routes.rs::plan_group`：只有命中对应策略时才各加载一次（`speed_samples` / `usage_weights` / `priced_for`），不按成员循环查库；`strategies.rs` 内置列表、前端 `BuiltinStrategy`、`STRATEGIES` 选择器与 zh/en 各 3 组文案同步。
- 测试：`routing.rs` 单测 +3（cheap 未知价排最后且同价保序 / fast 中位数补缺+±10% 保序 / usage 未用过最前）；`gateway-storage` 单测 +2（衰减权重、速度样本只算流式成功且 decode 时间扣 ttft）；`tests/route_strategy.rs` 集成 +4（cheap 按价格、usage 按用量、fast 按速度、三策略可保存且列在 /strategies）；`gateway-storage --lib` 51、`gateway-control --lib` 196、`route_strategy` 17 全绿；`vitest` 40 文件 307 全绿（未受影响）。
- 真机：18815 重启后 `GET /api/v1/strategies` 返回 `[..., "most_left", "cheap", "fast", "usage"]`；`/app/` 200。
- 结论：差距文档「路由策略余量」6 项中 `cheap`/`fast`/`usage` 已补，`pace`（缺额度窗口时长/重置时刻）、`smart`（需分类器 + 文本进 plan）、亲和 `auto`（一行默认值但语义待拍板）留待下轮。

## 2026-12-22（OTLP 导出：P1 可观测深度最后一项，`GET /api/v1/otlp` + 后台 exporter）

- 新模块 `crates/gateway-control/src/otlp.rs`：
  - `OtlpConfig`（`GATEWAY_OTLP_ENDPOINT` / `GATEWAY_OTLP_HEADERS` / `GATEWAY_OTLP_SAMPLE`，仅 `http(s)://`，采样按请求 id 的哈希切分——FNV-1a + **splitmix64 末混**，否则顺序 id 在 0.5 采样下 200 个里出 190 个）。
  - `OtlpExporter`：有界队列 1024（满时丢最旧并计数），batch 64，10s 超时，3 次重试（250ms/1s），成功/失败/最近错误计数；`enqueue()` 只入队，不 await。
  - OTLP/HTTP JSON 编码：一请求一 span（`gateway.request`，`kind=3`，`traceId`=SHA-256(请求 id) 前 16 字节 / `spanId` 前 8 字节，`startTime`=created_at、`end`=+duration_ms）；属性只含允许列表元数据（id/model/source/status/status_code/stream/duration/ttfb/error_code/各 token 数/reasoning_tokens/cost/agent/purpose），不含 prompt/响应正文/凭据；`error`/`cancelled` → `STATUS_CODE_ERROR` + message=error_code。
  - 两个端点：`GET /api/v1/otlp`（状态：enabled/endpoint/header **名**（值永不回显）/计数/最近错误；未配置返回 enabled:false）+ `POST /api/v1/otlp/test`（发一条合成探针 span，回采集器结论；唯一会等待采集器的路径）。
- `Journal::finish` 里 `if let Some(exporter) = &state.otlp { exporter.enqueue(&self.record) }`；`GatewayContext.otlp: Option<OtlpExporter>`（37 处构造点补 `otlp: None`，gatewayd 读 env 后 `Some`）。
- gatewayd：配置错误只打日志并保持关闭，**不阻止启动**（可观测性不能成为启动失败的理由）。
- 前端：`OtlpStatus` 类型、`api.otlp/otlpTest`、`useOtlp`（5s 轮询）、`pages/activity/OtlpPanel.tsx`（只在 enabled 时渲染：端点/请求头名/采样/入队/已送达/丢弃/失败 + 「发送测试 span」按钮与结论）；i18n zh+en 各 14 个 key。
- 测试：`otlp` 模块单测 8（span 结构/失败状态/trace 稳定/批/采样分布/配置校验/头部解析/队列不阻塞且满时丢弃）；`tests/otlp_export.rs` 4（真实 mock 采集器收到 span 与鉴权头；死采集器等 `settle_watch` 计数 failed 且 enqueue <50ms；状态端点未配置/已配置且不回显凭据；探针端点）；前端 `tests/otlpPanel.test.tsx` 4。
- 真机：gatewayd 带 `GATEWAY_OTLP_ENDPOINT=http://127.0.0.1:4318/v1/traces` + `GATEWAY_OTLP_HEADERS=authorization=Bearer collector-token` 启动，本地 mock 采集器（node http，4318）收包：探针 span + 一次真实 chat（502）的 span，均带 `authorization: Bearer collector-token`、`content-type: application/json`；`/api/v1/otlp` 显示 `queued 1 / delivered 1 / dropped 0 / failed 0`；面板截图（1440 与 390）正常，ui-audit 双端 PASS。验证后预览已恢复为不带 OTLP 配置启动（面板默认不可见）。

## 2026-12-22（实时流的四处修正：计数盖章、耗时滴答、完成即刷新表、重连文案）

用户问「还有可以优化的地方吗」逐项列出后确认「可以一起修吧」，四项同一个小提交：

- **广播帧计数为 0（自引入缺陷）**：`publish()` 调 `snapshot((0,0,0))`，计数器在 `Metrics` 上 → 第二帧起面板「累计 / 失败」会掉成 0。改在 SSE 边缘统一盖章：handler 内 `fn stamp(state, snapshot)` 每帧读三个原子计数；`Lagged` 重读分支同样走 `stamp`。`subscribe` 改为传 `(0,0,0)` 后立刻 `stamp(&state, first)`。
- **耗时冻结**：`elapsed_ms` 只在发布时算一次，长请求期间不动。`useRequestStream` 增加 `receivedAt`（本地时钟收到快照的时刻），面板加 1s ticker 用 `elapsed_ms + (now - receivedAt)`（单调量 + 本地增量，互不依赖时钟同步）；`liveAgo` 也随 ticker 走。测试可用 `now` prop 固定时钟。
- **表格不刷新**：实时开着时流只更新面板，下方请求记录表仍是旧列表。`Activity` 里 `useEffect` 监听 `snapshot.recent[0].id`，变化即 `invalidateQueries(queryKeys.requests)`（仅 `live` 时）。
- **重连无提示**：`state === 'reconnecting'` 时面板头显示「连接断开，重连中…」（`live-conn` 橙色），`connecting` 显示「连接中…」；开关 `title` 同步。新增 i18n `liveReconnecting` / `liveConnecting`。

验证：`--test progress_stream` 新断言第二帧 `requests_total=1 / requests_failed=1`，**临时去掉 `stamp` 确认断言会红（left 0 right 1）再恢复**；control lib 185、progress_stream 2、vitest 39 文件 303（新增 3：耗时滴答 7,000 ms、重连文案显隐、完成触发 refetch）。真机 18815：一次 chat（502）三帧 `live 0→1→0`，计数 `0→0→1 / failed 0→0→1`（不再掉 0）；截图 1440 面板 82px / 390 108px，`errors: []`；ui-audit 双端 PASS。

## 2026-12-22（请求流 SSE：`GET /api/v1/requests/stream` + 活动页实时进度面板）

- 新增 `gateway-control/src/progress.rs`：`ProgressHub`（运行中 ≤100 / 刚结束 ≤50，broadcast 16 帧，快照非增量——重连或慢消费者一帧对齐；无订阅者时 publish 只读一个原子）。
- `Journal::start`/`retarget`/`finish` 三个点上报 `started` / `repoint` / `finished`（与 in-flight gauge、请求记录同一时刻）。
- `GET /api/v1/requests/stream`：首帧即完整快照，之后每次变化一帧 `event: update`；15s 心跳注释；`BroadcastStream` 的 Lagged 重读当前状态而非断开。**必须注册在 `/api/v1/requests/:id/*` 之前**（axum matchit 静态优先）。SSE 由 `/api/` 既有中间件鉴权（`X-Gateway-Admin`），无令牌 401。
- `tokio-stream` 工作区依赖开启 `sync` 特性（`BroadcastStream`）。
- 前端 `lib/progressStream.ts`：`fetch` + ReadableStream 读 SSE（EventSource 带不了头），断线 1s→10s 退避重连；`pages/activity/LiveRequests.tsx` 面板（运行中列表 + 刚结束 + 累计失败，空态）；活动页页头「实时」开关（`aria-pressed`，默认关）。
- 测试：progress 单测 4、`tests/progress_stream.rs` 2（首帧快照 / 连接后推送下一帧）、前端 `liveProgress.test.tsx` 3（头带令牌、面板渲染、后续快照替换、空态）。gateway-control lib 185、insights 13、requests_export 4、vitest 39 文件 300 全绿。
- 真机：18815 新实例无令牌 401 / 带令牌 200 + `text/event-stream`；发一次 chat（demo 上游 502）→ SSE 收到三帧 `live 0→1→0`、`recent req_…:error:2038ms`，下一连接首帧 `requests_total:1 failed:1`；`scripts/ui-live-panel-shot.mjs` 1440/390 截图（开关绿色「实时中」、面板 82px/108px 无溢出）。
- 已知：broadcast 帧里 `requests_total/failed/cancelled` 为 0（计数在 Metrics 上，连接首帧为真值）；前端仅在首帧/重连时读。

## 2026-12-22（reasoning token 列：上游拆出的思考 token 落库、进 CSV、进详情）

- **为什么做**：P1 #8 剩余项之一。`Usage` 里从来没有 reasoning 字段，OpenAI 系（o 系列、DeepSeek-R1、GPT-5 系）在 `usage.completion_tokens_details.reasoning_tokens` 里报了也丢掉。
- **语义（关键）**：reasoning 是 `output_tokens` 的**一部分**，不是额外计数。所以只存「其中多少是思考」，绝不加到 total 上。Responses API 那一族把同一个数字放在 `output_tokens_details`，两个形状都读。
- **改了什么**：
  - `gateway-storage/migrations/046_request_reasoning_tokens.sql`（新）+ `migrations.rs` 登记：`ALTER TABLE requests ADD COLUMN reasoning_tokens INTEGER`，追加在 `cost_usd` 之后，因此 `read_request` 里 0-19 的既有下标一个都不用动，新列读下标 20。
  - `gateway-domain::Usage` 加 `reasoning_tokens: Option<u64>`（`#[serde(default)]`）；`gateway-relay::usage_from_openai` 读 `completion_tokens_details.reasoning_tokens`，回退 `output_tokens_details.reasoning_tokens`；Anthropic 适配器与 Messages 入口写 `None`（该族把思考折进 output，没有单独数字，**不猜**）。
  - `gateway-storage/requests.rs`：`record()` INSERT 加列与 `?21`；`requests()` / `requests_all()` / `request_window()` 三个 SELECT 加 `reasoning_tokens`；`read_request` 读下标 20。
  - `gateway-control/src/request_csv.rs`：`COLUMNS` 19 → 20（`reasoning_tokens` 在 `cost_usd` 后），行值用 `map(...).unwrap_or_default()`，未上报是空单元格不是 0。
  - 前端：`Usage` 类型加可选字段；请求详情在 `outputTokens` 之后**仅当上游报了才插一行「推理」**（沿用 cache 行的做法：没报就整行不出现，出现 `0` 或 `未知` 都会被读成「上游说了没有思考」）。
- **证据**：
  - `cargo test -p gateway-storage` **49 passed**（新增 `reasoning_tokens_round_trip_and_stay_null_when_the_upstream_stays_silent`；`request_history_is_metadata_only...` 的列白名单断言加进 `reasoning_tokens`，这是「只存元数据」的守门测试）；`-p gateway-relay --lib` **173 passed**（新增 `reasoning_tokens_are_read_as_a_part_of_output_not_an_extra_count`，含 `Some(0)` 与 `None` 的区分）；`-p gateway-control --lib` **181**、`--test requests_export` **4 passed**（新增 `the_reasoning_split_reaches_the_csv_column`：报了的行末列是 `9`，没报的行末列是空）。
  - `vitest run` 38 文件 **297 项全绿**（新增「shows the reasoning split only when the upstream reported one」：报了 12 出现「推理 12」，没报整行不存在）。
  - 真机（18815，**旧库升级**）：`GET /api/v1/requests/export.csv` 表头第 20 列 `reasoning_tokens`，323 行数据末列全空（迁移前的行保持 NULL，不回填）；请求详情弹窗有「速度 未知」而**没有**「推理」行（demo-chat 不报 usage）—— 正是「没报就不显示」的设计；`errors: []`。
- **边界**：Anthropic 系（含 Messages 入口与 `cache_*` 那一族）永远为 `None`，因为上游没有这个数；`insights` 的模型聚合没有加 reasoning 汇总（只有请求记录与 CSV 有）。

---

## 2026-12-22（上下文占用：单次最大 prompt ÷ 模型 context_window）

- **为什么做**：P1 #8「可观测深度」里「上下文占用」与 tok/s 同一行标 ❌，上轮补了 tok/s，这轮补它。另外把上轮欠的 390 截图补了：占用面板 7 格在 390 折成 4+3 两行，无溢出。
- **口径**：占用 = 该模型窗口内**单次最大 prompt** ÷ **该模型在任一连接上广告的最宽 context_window**。按 model 聚合（跨连接），同一模型在多个连接上窗口不同 → 取最宽，所以比例是**下限**；目录里没有窗口（或为 0）→ null，显示 `—`（不是 0%）。
- **改了什么**：
  - `gateway-storage/src/requests.rs`：insights SQL 增 `largest_prompt = MAX(CASE WHEN prompt_includes_cache = 1 THEN input ELSE input+cache_read+cache_write END)`（与 `prompt_tokens` 同一口径）；`ModelInsight` 加字段。
  - `gateway-storage/src/provider_connections.rs`：新增 `model_context_windows()`（`model → MAX(context_window)`，忽略 NULL/0）。
  - `gateway-control/src/insights.rs`：`ModelLoad` 加 `largest_prompt`、`context_window`、`context_used_pct`（`context_used_pct()` 一位小数；live-only 模型有 window、pct 为 null 因为无记录）。
  - 前端：`types.ts` 三字段；occupancy 模型卡加「上下文占用」stat（显示 `25.0%`，`title` 给「单次最大 prompt 250 / 上下文窗口 1,000」）；i18n 2 个 key。
  - 测试：Rust 集成 `context_usage_is_the_largest_prompt_over_the_widest_advertised_window`（同模型两连接 1000/4000 → 取 4000；最大 prompt 300 → 7.5%；无窗口模型 null）；前端 `overview.test.tsx` 新增 `shows how full the context window got…`（25.0% + tooltip）；3 处 fixture 补字段。
- **证据**（18815 预览实例，最新构建）：
  - `cargo test -p gateway-control --test insights` **13 passed**（+1）；`--lib` **181**；`-p gateway-storage` **48**；`vitest run` 38 文件 **296 项全绿**（+1）。
  - 真机 `/api/v1/insights?window=7d`：`demo-chat | largest_prompt 0 | window null | pct null` —— 目录里 demo-chat 本身没有 `context_window`，显示 `—` 是正确行为；有值情况由集成测试（7.5%）与前端单测（25.0%）覆盖。
  - 逐段截图：1440 一行 7 格 `正在运行 0 │ 峰值并发 0 │ 平均耗时 1,326 ms │ 最慢 2,040 ms │ 输出速度 — │ 上下文占用 — │ 成功率 43%`；390 折两行（4 + 3）无溢出；`errors: []`。
  - `ui-audit --width 390` 与 `--width 1440` 全页面 PASS。
- **剩余**：P1 #8 还剩「请求流/进度 SSE、OTLP 导出、reasoning token 列」；上下文占用目前只在总览的模型卡显示「窗口内最大单次」，请求详情里逐条显示需 Activity 页拉 model-catalogue，未做。

---

## 2026-12-22（输出速度 tok/s：每请求一列 + 详情 + insights 每模型/整体汇总）

- **为什么做**：差距文档 P1 #8「可观测深度」里的「输出速度 tok/s」是 ❌（`Output speed tok/s / context occupancy` 原来只有 `ttfb_ms` 字段，无汇总无页面）。
- **口径**（写在 `format.ts` / `insights.rs` 注释里）：**decode 速度 = output_tokens ÷ (duration_ms − ttfb_ms)**。首 token 之前的等待不算生成时间；没报 ttfb 的用整段 duration；输出计数缺失或 decode 时间 ≤ 0 → null（**不是 0 tok/s**）。整体汇总是「token 总和 ÷ 时间总和」（加权），不是各模型速率的平均。
- **改了什么**：
  - `gateway-storage/src/requests.rs`：insights SQL 增 `timed_tokens` / `timed_ms` 两列，只对 `COALESCE(output_tokens,0) > 0 AND duration_ms > COALESCE(ttfb_ms,0)` 的行求和；`ModelInsight` 加字段。
  - `gateway-control/src/insights.rs`：`ModelLoad` 与 `Totals` 各加 `output_tps: Option<f64>`（`tokens_per_second(tokens, ms)`，`ms==0 → None`）；live-only 模型（无记录）为 null；`totals.output_tps` 用全窗口的 token/ms 和。
  - 前端：`types.ts` 两处加 `output_tps: number | null`；`format.ts` 加 `outputSpeed()` + `speedText()`（1 位小数 + `tok/s`，null → 未知占位）；`ActivityTable` 加「速度」列（compact 隐藏）+ 详情抽屉一行；`InsightsPanels` 的模型卡加「输出速度」stat + 面板页脚 `整体输出速度 {tps}（按实际解码时间加权）`；i18n 4 个 key。
  - 测试：`tests/insights.rs` 新增 `decode_speed_is_over_the_rows_that_measured_it`（50/500ms + 100/1000ms → 100.0；无 usage 模型 null；totals 100.0）；前端新 `tests/outputSpeed.test.ts` 3 项（口径/空值/格式）+ `activityLayout.test.tsx` 列清单与未知占位断言；`overview.test.tsx` / `refreshAndCharity.test.tsx` fixture 补 `output_tps: null`。
- **证据**（18815 预览实例，最新构建）：
  - `cargo test -p gateway-control --lib` **181 passed**；`--test insights` **12 passed**。
  - `vitest run` 38 文件 **295 项全绿**（292 + 3）。
  - 真机 `/api/v1/insights?window=7d`：`demo-chat` 14 calls、`output_tps: null`（demo-chat 记录没有 output_tokens，正确为 null）；`totals.output_tps: null`。
  - 逐段截图：Activity 首行 `… 27 ms | 首字节 3 ms | 未知 | Token 未知 | …`（速度列在首字节与 Token 用量之间）；Overview 7d `demo-chat` 卡 `平均耗时 1,326 ms | 最慢 2,040 ms | 输出速度 — | 成功率 43%`；`errors: []`。
  - `ui-audit` 390 / 1440 全页面 PASS（多一列没撑破 1440 表格）。
- **注意**：预览数据里的记录没有 usage（demo-chat），所以真机页面显示的是 `—`；「有值」的情况由集成测试断言（100.0 tok/s）。`window=24h` 在该副本为空（记录在 12-18），要用 `7d` 看。
- **剩余**：P1 #8 还剩「上下文占用 / 请求流 SSE / OTLP 导出 / reasoning token 列」；`ModelLoad` 现已有多项 stat，`occupancy-stats` 一行 7 格在 390 下需要下次截图确认换行（本轮只截 1440）。

---

## 2026-12-22（请求记录 CSV 导出：`GET /api/v1/requests/export.csv` + 页头按钮）

- **为什么做**：差距文档 P1「可观测深度」里 CSV 导出是明确的 ❌（magpie 有，主项目没有）。
- **改了什么**：
  - `crates/gateway-storage/src/requests.rs`：新增 `requests_all()`。原来只有 `requests()`，SQL 写死 `LIMIT 200`（控制台页大小），而表按 `RETAINED_REQUESTS = 2000` 保留。导出如果复用 `requests()` 就会**悄悄截断**，而导出唯一用途就是审计完整窗口。
  - `crates/gateway-control/src/request_csv.rs`（新）：19 列固定表头 + `render()` / `row()` / `cell()`。三个约定：
    - **未知值输出空单元格，不输出 0**：`Option<u64>` 的「上游没说」和「说了 0」是两件事，CSV 也要保住这个区别。
    - **公式注入防护**：以 `= + - @` 开头的单元格加 `'` 前缀。这不是防攻击——目录里的模型 id 本来就有 `@preset/...`，Excel/WPS 会当公式算。
    - 行尾用 `\n` 而不是 RFC 4180 的 `\r\n`：电子表格都吃，而按行读的工具会把 `\r` 留在最后一个单元格里。
  - `crates/gateway-control/src/lib.rs`：`pub mod request_csv;`、路由 `GET /api/v1/requests/export.csv`、handler 返回 `text/csv; charset=utf-8` + `Content-Disposition: attachment; filename="requests.csv"`（走浏览器下载，不在 JS 里拼字符串）。
  - 前端：`api.ts` 加 `requestsCsv()`（返回 Blob）；Activity 页头加「导出 CSV」按钮（与「刷新」同为 `.button`、图标 15px，空日志禁用，失败走 `ErrorNotice`）；i18n 两个 key。
  - 测试：`request_csv` 3 个单测（表头/转义/空值）、`tests/requests_export.rs` 3 个集成测试（下载头 + 转义 + `@` 防护、空日志仍有表头、**205 条记录导出 206 行而 JSON 页仍 200**）、`tests/activityExport.test.tsx` 2 个（Blob→anchor→download→revoke、无记录时禁用）。
  - `scripts/activity-export-check.mjs`（新）：真 Chrome 点按钮，`Browser.setDownloadBehavior` 接住下载，回读文件字节与行数。
- **证据**（18815 预览实例，最新构建）：
  - `cargo test -p gateway-control --lib` **181 passed**；`--test requests_export` **3 passed**。
  - `vitest run` **37 文件 292 项全绿**。
  - 接口：`content-type: text/csv; charset=utf-8`、`content-disposition: attachment; filename="requests.csv"`、**323 行 / 55021 字节**（表里真实保留数，证明 `requests_all` 生效）。
  - 端到端：按钮 `97×34`（与刷新同高）、enabled，点击后浏览器落盘 `requests.csv` **55021 字节 / 323 行**，表头一致，`errors: []`。
  - `ui-audit --width 390` 与 `--width 1440`：全页面 PASS。
- **踩到的坑**：第一次跑端到端脚本时想 `rm` 掉旧下载文件，被 safe-delete 拦下（`embedded drive prefix is not allowed`），于是脚本读到了**上一次的旧文件**（200 行）却看不出来。验证下载类功能必须换输出目录，或先确认文件 mtime；不能靠「删掉再跑」。
- **边界**：导出是「表里保留的全部」（上限 `RETAINED_REQUESTS = 2000`），不是历史全量——请求表本身只留这么多，页脚 `activityRetention` 说的就是这个。

---

## 2026-12-22（收尾三件事：补齐 plugins 开关截图、group crawl 点完、free 顺序契约定死）

- **背景**：上一轮留了三个尾巴 —— plugins 页首个开关没截到（只按共用 CSS 推断）、`ui-crawl` 两次都没点完（`remainingUnseen` 172 / 181）、`free` 自动组拖动顺序会不会被自动收集重写「未验证」。
- **做了什么**：
  1. **`scripts/ui-switch-pages.mjs`（新）**：给 providers / plugins 两页找首个**可见**的 `.entity-switch`（`offsetParent !== null`），截它所在卡片 + 开关特写，并打印实测尺寸与状态。结果：`providers` 34×20 checked=true（`agnes`），`plugins` 34×20 checked=false（`豆包工作`，与「已禁用」徽章一致）。两个坑写进了脚本注释：`querySelector` 会命中折叠区里的 0×0 元素；plugins 的开关在首屏外，必须 `scrollIntoView` 后才测得到矩形。
  2. **crawl 点完**：`PAGES=modelGroups BUDGET_MS=900000` → `clicked: 177 / remainingUnseen: 0 / overlays: 3 / reloads: 4 / errors: [] / secs: 92`。上次 240s 停在 172 未点是因为中途点了刷新和展开打断了列表，本轮从头一次过。
  3. **`free` 顺序契约定死**：`sync_free_group` 的注释写着「append new candidates and preserve the existing order」，但**没有任何测试约束**。在 `crates/gateway-control/tests/retirement.rs` 补 `syncing_free_keeps_an_operator_reordered_member_list`：把 free 存成 `[free-b, free-a]`（逆目录序），再 seed 一个带 `free-c` 的连接，`sync_free_group` 后断言 `[free-b, free-a, free-c]` —— 重排前缀保留、新候选只追加。`cargo test -p gateway-control --test retirement syncing_free_keeps` **1 passed**。
- **副作用与恢复（必须记住）**：
  - 本轮 crawl **真的改写了预览数据**：`steady` 从 off 变 on、`free` 从 65 个成员掉到 2 个、模型目录被走查里点的「刷新」换成了带 `:free` 后缀的新 id（`ui-crawl` 会点删除、保存、刷新、开关，README 早写了要 throwaway 副本，但没写恢复步骤 —— 这次补上）。
  - 恢复动作（全部走 API，没有手改库）：`POST /groups/steady/switch {on:false}` 复原；`POST /groups/found {on:true}` 复原自动发现开关（crawl 每轮都会关它）；`PUT /groups` 带旧 65 成员清掉排除记录（`excluded = previous - requested` 归零）；**重启 gatewayd** 触发启动时的 `sync_free_group`（`gatewayd/src/main.rs:231`）把 free 按新目录补回 65。
  - 不可逆的部分：模型目录的 `:free` 后缀漂移（19 个旧 id 消失 / 21 个新 id 出现，数量 65 不变，是「刷新」按新目录重算的正常结果）。`groups-snapshot` diff 只剩这一处。
  - 流程要求：以后跑 crawl 前先 `node groups-snapshot.mjs save`，跑完 `diff`，按上面的顺序恢复；预览数据是 throwaway，但看的人会以为它是正常的。
- **证据**：
  - `providers-switch.png` / `plugins-switch.png` / `plugins-card.png` 三张实拍：尺寸 34×20，状态与徽章一致，卡片没被撑坏（与 `ui-audit` 双端 PASS 互相印证）。
  - `crawl` summary: `remainingUnseen: 0`。
  - `cargo test ... syncing_free_keeps`：`1 passed`。
  - 恢复后：`groups: auto[order](0) free[order](65) steady[order](3)`，`found on=true count=14`。

---

## 2026-12-22（收掉三个既有组件问题：组头头像叠层、假开关、重复密钥 label）

- **需求**：上一轮逐段截图后列了三个「看到了但没动」的既有问题，用户「好，那 3 个既有组件问题也一起收掉」。
- **改了什么**：
  1. **组头头像叠层移除**（`GroupRow.tsx` 的 `.group-avatars` + `avatars` 变量 + `.group-avatars` CSS）：组名行已经承载 `group/<name>`、自动/已关闭徽章、成员数、账号/密钥/规则计数，第二行还有完整成员链，三个头像纯重复；它还靠 `margin-left: auto` 把策略下拉和开关挤成一堆。
  2. **`.entity-switch` 从原生 checkbox 改成真开关**：原来只有 `input { accent-color }`，在四个调用点（组行、自动组行、接入连接页、插件页）都渲染成紫色方块勾选。改成 `:has(input:checked)` 驱动的圆角轨道 + 圆点，纯 CSS，四处一起变。轨道未选中态用 `color-mix(--muted 40%)` 而不是 `--border-strong`——后者在本主题里本身就是紫的，导致开关的开/关只能靠圆点位置分辨。
  3. **访问密钥列表去掉永远 `[REDACTED]` 的 prefix，重复 label 补 id 短码**：`sanitize` 会把 `gwk_...` 形态的 prefix 全部打码，所以那一列永远是 `[REDACTED]`，既没信息又占位；现在只有同名 label 出现两次以上才显示 `#key_xxxx`（id 不是秘密，是唯一能区分它们的字段）。
  4. 顺带：策略下拉与开关之间加竖线分隔（一个是改行内容、一个是开关，不同类操作）；`groupsMineHint` 补一句「拖动行首手柄调整组顺序」，因为组的 ↑↓ 撤掉后拖拽是这个区块唯一的排序入口。
- **本轮自己引入又当轮修掉的 bug**：scope 列表原来用 `span:first-of-type` / `span:last-of-type` 分左右，改成「meta 缺失时不渲染」之后，唯一 label 的条目让同一个 span 既是 first 又是 last，吃到了右对齐规则，label 被推到右边。改成显式类名 `.group-scope-name` / `.group-scope-meta`，不再依赖位置。
- **证据**（18815 预览实例，最新构建）：
  - 逐段截图（`scripts/ui-group-editor-sections.mjs`，新增 `row-closed` 整行与 `row-switch` 特写两张）：组头从 `… [OZ ZF MA] [按列表顺序▾] [☐]` 变成 `… [按列表顺序▾] | (开关)`；开关是灰轨道+白点（关）/ 紫轨道+白点（开）；密钥列表唯一 label 左对齐无后缀、重复 label 带 `#key_xxxx`，`[REDACTED]` 全部消失。
  - `providers` 页首个开关单独截图核对：与组行同款（`agnes` + 紫轨道开关），证实四个调用点共用一份 CSS。
  - `vitest run` **36 文件 290 项全绿**；`ui-audit` 390 与 1440 **全页面** PASS（含 providers / plugins，34px 宽的开关没有撑破任何一行）；`ui-member-drag-check`：`arrowButtons: 0`、`groupRowArrows: 0`、`groupGrip: true`、两次拖拽均生效、`errors: []`。
- **剩余**：plugins 页的首个 `.entity-switch` 在首屏之外（该页开关在插件卡片里），本轮只按 CSS 共用推断它同样正确，未单独截图——如果下次改动这一块，`ui-group-editor-sections.mjs` 需要支持 `PAGE` 参数才能覆盖到。

---

## 2026-12-22（逐段截图复查：修掉 5 处只有放大才看得见的排版问题）

- **怎么发现的**：用户问「你是不是又忘了每一段截图检查了」。确实漏了——前面几轮只截了整页折叠/展开三态，没有按**区块**逐个看。补了一轮逐段截图（`scripts/ui-group-editor-sections.mjs`，14 张，每张按元素边界裁剪），问题立刻暴出来：
  1. **「+ 加一条规则」被拉成 1086px 的整行按钮**：`.group-sub` 是 column flex，按钮默认 `align-self: stretch`，看起来像个表单提交条。
  2. **成员行模型名与来源之间一大片空档**：`.mono { flex: 1 1 auto }` 吃满剩余宽度，把来源推到最右，一行读成两列。
  3. **折叠箭头看不见**：`▸` 用 10px muted 字符渲染成一个点，整行读成静态标题而不是可点控件。
  4. **账号/访问密钥列表高低不齐**：`cloudflare-workers-ai`、`doubao-work-direct`、`opencode-zen-free` 这类长 provider id 换行，一行 1 行、一行 2 行。
  5. **列表容器没有边界**：`--surface-subtle` 与块底色太接近，34 个复选框漂在块里。
- **改了什么**（纯 CSS，四个文件里只有 `features.css` 动了）：
  - `.group-block-body > .button, .group-sub > .button { align-self: flex-start; }` —— 按钮不再被拉伸。
  - `.group-members li .mono` 从 `flex: 1 1 auto` 改 `flex: 0 1 auto; min-width: 6ch`，删除按钮用既有的 `margin-left: auto` 吃掉空档。
  - 折叠指示器改成 **CSS 三角**（`border-left` 5px）而不是字符：`▸` 在两个网络字体里都渲染成虚点；summary 同时加 `padding/margin + border-radius`，hover 有底色，整行都是可点区。
  - `.group-scope-item { white-space: nowrap; overflow: hidden }`，名称 `flex: 1 1 auto` + ellipsis、provider 列 `flex: 0 1 42%` 右对齐；列宽 250 → 280px（1440 下 4 列变 3 列，换行消失）。
  - `.group-scope-list` 加 `box-shadow: inset 0 0 0 1px var(--border)`，把 34 个复选框圈成一个区域。
- **证据**：
  - 逐段截图前后对比：`advanced-rules` 从整行按钮变左对齐小按钮；`member-row` 的空档消失（名称与来源相邻）；`advanced-accounts` 从 4 列参差变 3 列整齐；`advanced-summary` 从一行灰字变带三角的浅底条。
  - `vitest run` **290 项全绿**；`ui-audit --width 390` 与 `--width 1440` 均 PASS；`ui-member-drag-check` 仍通过（`arrowButtons: 0`、`groupRowArrows: 0`、两次拖拽均生效、`errors: []`）。
  - 新增 `scripts/ui-group-editor-sections.mjs`（14 张分区截图）并写进 `scripts/README.md`，以后再改这块直接跑它，不再靠一张整页图。
- **剩余（看到了但本轮没动，属于既有组件）**：
  - 组头右侧 `InlineStrategy` 的下拉、成员头像叠层、选择模式复选框挤在同一行末尾，层级偏乱——那是闭合行控件，不属于本次编辑区分层。
  - 自动发现组行右侧的 `entity-switch` 渲染成一个紫色方块勾选，与页面其它开关样式不一致。
  - 访问密钥列表里 label 本身有重复项（`port-smoke` / `dbg` 各出现两次），属于数据而非样式。

---

## 2026-12-22（组行 ↑↓ 同样撤掉：拖拽手柄成为列表唯一排序入口）

- **需求**：成员行的箭头撤掉后，用户接着说「不止成员行，我的组↑↓ 也需要撤掉」。组头一行已经承载组名、`group/<name>`、自动/已关闭徽章、成员数、成员摘要行，右侧还有头像叠层和选择框，再放两个竖排小箭头纯属占位。
- **改了什么**：
  - `GroupRow.tsx`：删掉 `onMove?: (direction: -1 | 1) => void` 属性与 `.group-order` 里的两个按钮（`group-up-*` / `group-down-*`）；`ArrowUp`/`ArrowDown` 从 `lucide-react` 的 import 里移除（两处都不再用）；拖拽手柄 `.group-grip` 原样保留。
  - `ConnectionModelsAndGroups.tsx`：删掉传进去的 `onMove` 实现（原本是 `orderGroups` 的重排逻辑），组排序只经由 `dropOn`。
  - `features.css`：删掉 `.group-order` / `.group-order .icon-button` 两条规则；顺带修好 477 行一处被写成 `fit:/n` 的注释（`\n` 曾被误当作字面量写入）。
  - `i18n/{zh,en}.ts`：删掉已无引用的 `groupMoveUp` / `groupMoveDown`。
  - 测试：原来的「点 ↑ 保存新顺序」改成「组行没有 ↑↓，拖拽保存新顺序」——先断言两个 testid 为 null，再 `dragstart → dragover → drop` 断言 `orderGroups(['second','first'])`。
- **证据**（18815 预览实例，最新构建）：
  - `tsc` 干净；`vitest run tests/modelsAndGroups.test.tsx` **29 项全绿**。
  - `ui-member-drag-check`：`arrowButtons: 0`（成员）、`groupRowArrows: 0`（组行）、`groupGrip: true`、成员拖拽与二次拖拽仍生效、`errors: []`。
  - `ui-audit --width 390` 与 `--width 1440`：PASS，无溢出、无遮挡控件。
  - `ui-group-editor-shot`：1440 折叠态 412px、390 下 675px（与撤成员箭头后一致，组头没有明显变矮是因为它不是行高瓶颈）。
- **代价 / 边界**：
  - 组排序**只剩拖拽**：没有键盘路径，也没有「上移一格」的精确操作（组数量少，拖拽足够；`list.slice` 折叠只影响成员，不影响组）。
  - 组拖拽是**即时保存**（drop 即 `orderGroups`），没有撤销；这条测试里也因此不去真拖预览实例的组，只断言按钮不存在、手柄还在。

---

## 2026-12-22（成员行撤掉 ↑↓：拖拽手柄成为唯一排序入口）

- **需求**：用户圈着成员行右侧的 ↑↓ 说「这里就不需要增加上下排序按键了」。上一轮加拖拽时特意保留箭头（当键盘/逐格路径），这轮按用户判断撤掉——每行原本只有一条 480px 的宽度，模型名、来源、权重、三个按钮挤在同一行，箭头正是把模型名推成省略号的那部分。
- **改了什么**：
  - `GroupRow.tsx` 的 `MemberList`：删掉 `group-member-up-*` / `group-member-down-*` 两个按钮；删除按钮补 `data-testid="group-member-remove-<i>"`（原先三种按钮都靠 `aria-label` 定位，删掉两个后剩下的反而没有 id）。`move()` 继续被拖拽的 drop 使用。
  - 组行自己的 ↑↓（`group-up-*` / `group-down-*`）**保留**：那是组与组的顺序，用户圈的是成员行。
  - i18n 三处去掉「箭头」表述：`groupMemberDragHint`、`groupBlockMembersHint`、`foundGroupDragOn`（英文版对应改）。
  - `scripts/ui-member-drag-check.mjs` 不再点箭头，改成验证**两次拖拽**都作用在正确的行上，并断言 `arrowButtons: 0`、一行只剩 1 个按钮。
- **证据**（18815 预览实例，最新构建）：
  - `tsc` 干净；`vitest run tests/modelsAndGroups.test.tsx` **29 项全绿**。
  - `ui-member-drag-check`：`arrowButtons: 0`、`rowButtons: 1`、第一次拖拽 `reordered: true`、`saveAfterFirstDrag: true`、第二次拖拽 `secondReordered: true` 且顺序回到原样后 `saveEnabledAfterSecondDrag: false`（脏检查仍然成立）、`errors: []`。
  - `ui-audit --width 390`：PASS；390 下编辑区 705 → **675px**（少一行按钮的高度）。
  - `ui-group-editor-shot` 1440 折叠态仍 412px。
- **代价 / 边界**：
  - 折叠态（>12 成员的组，如 `free` 的 65 个）**不能逐格移动**了：要先点「显示全部」再拖，或直接在搜索框里定位。这是撤掉箭头的直接后果，记在这里免得以后当成 bug。
  - 键盘用户现在只能靠拖拽手柄（`span[role=button]`），没有 ↑↓ 的键盘路径。

---

## 2026-12-22（分组编辑面板分层：常用区 + 高级折叠，说明字段移除）

- **需求**：用户贴截图「排版很难看，分层不够清晰，还有一般用不到的设置」。只读盘点后确认问题不在配色，而在**所有控件权重相同且平铺**。
- **诊断**（代码级，非观感）：
  - `.group-editor` 只是个 `flex-direction: column; gap: 8px` 的平铺容器，7 个设置项全部同级；
  - 同一屏里混了 **3 种边框语言**：模型模式 `.group-patterns`（实线框）、账号/密钥 `.group-scope`（虚线框）、轮转规则 `.group-rules`（第三种框）；
  - 字段对齐混用：说明是竖排 `.field`，「排序方式」「会话保持」是 `.field-inline` 同行；
  - 模型模式、组中组、轮转规则**默认展开**，空的账号/密钥也各占一个框；
  - 「说明」常驻第二个位置但多数组空着。
- **用户拍板**：「会话保持」进高级、「说明」直接不要（`description` 字段保留，只是面板不再提供输入）。
- **改了什么**（纯前端 + 脚本 + 文档）：
  - `GroupRow.tsx`：编辑区分成 **「成员」块**（`<section class="group-block">`：排序方式 + 手动固定成员 + 成员列表 + 添加模型）和 **「高级设置」块**（`<details data-testid="group-advanced">`：会话保持、模型模式、组中组、账号范围、访问密钥、轮转规则）。用 `<details>` 而非条件渲染：所有控件仍在 DOM 里，历史测试与 `ui-crawl` 照旧能点到。
  - 高级块 summary 显示**已配置清单**（`已配置：账号范围 ×3 · 轮转规则 ×1`），折叠不能把仍在生效的范围藏起来。
  - 删除「说明」输入框（`group-description-input` 不再渲染）；`draft.description` 原样保留、照旧随保存提交。
  - `StrategySelect`/`AffinitySelect`/`ManualPick` 从 `field.field-inline`（label+select+hint 混排）改为统一的 `.group-field-row`（muted 标签 + select + 说明）。
  - `AccountScope`/`KeyScope` 从 `<details>` 披露改成块内 `<section class="group-sub">`：标题 + 计数 Badge + 一行状态（空选择时显示「当前：任意账号」，长说明挪进 `title`）；列表加底色容器、列宽 220→250px。
  - `NestedGroups`/patterns/`RulesEditor` 统一 `.group-sub` 段头（`h5` + 计数），子块之间改用**一条细线**分隔而不是各自描边。
  - `features.css`：新增 `.group-block*` / `.group-sub*` / `.group-field-row`；删除 `.group-patterns`、`.group-rules`、`.group-scope` 的虚线框；段头说明前加 `·` 分隔点（否则「成员 3 排序方式决定…」读成一串）；成员行三个按钮默认 `opacity:.38`，`hover`/`focus-within` 恢复（`@media (hover:none)` 保持全亮）；390px 下成员行换行、隐藏头像、来源标签落到第二行。
  - 新增 `scripts/ui-group-editor-shot.mjs`：截折叠/展开/390 三态并测量编辑区高度与可见控件数，作为本条验收证据。
  - i18n 新增 8 个 key（`groupBlockMembers`、`groupBlockMembersHint`、`groupBlockAdvanced`、`groupAdvancedConfigured`、`groupAdvancedNone`、`groupAccountsTitle`、`groupKeysTitle`、`groupRulesTitle`）。
- **证据**（18815 预览实例，最新构建）：
  - `tsc` 干净；`vitest run tests/modelsAndGroups.test.tsx` **29 项全绿**。原「说明字段制造 dirty」的测试改成切策略（并断言 `group-description-input` 已不存在）。
  - `ui-group-editor-shot`（`steady`，3 成员）：编辑区高度 **1237px → 412px**（折叠态），可见控件 **61 → 5**，`descriptionInput: false`，组行 1375 → 550px；390 下 705px。
  - `ui-audit --width 390` 与 `--width 1440`：`modelGroups` 均 `ok`，整体 `PASS no overflow, no covered controls, no sibling overlap`（1440 下该页 document 900px，改造前 3363px）。
  - `ui-member-drag-check` 回归：found 组拖成员仍开草稿（顺序正确、5 个 grip）、`steady` 拖拽仍重排、箭头仍可用、`errors: []`。
  - `ui-crawl PAGES=modelGroups BUDGET_MS=180000`：点击 **407** 次、`overlays: 0`、`errors: []`；走查前后 `groups-snapshot` diff `{orderChanged:false, changed:[]}`。
- **剩余 / 边界**：
  - 底部操作条**没做 sticky**：编辑区在 `Collapse` 内，`.collapse-inner` 带 `overflow: hidden`，`position: sticky` 在里面不会粘视口（计划里那条按技术事实撤回，改为靠折叠压缩高度解决）。
  - 390 下成员行因来源换行，每行高约 +14px（换来模型名不再截断）。
  - 走查会把「自动发现同名模型」开关关掉（`ui-crawl` 的既有副作用），跑完需 `POST /groups/found {on:true}` 恢复；本轮已恢复。

---

## 2026-12-22（分组成员可直接拖拽；只读自动组拖一下就变成自己的草稿）

- **怎么发现的**：用户对着 `auto-deepseek-v4.1-flash` 的截图问「这个为啥不能直接调节顺序」。前面几轮只把**组**做成了可拖（`group-grip`），**成员**仍然只能点 ↑↓ 一格一格挪；自动发现组（`/groups/found` 实时算出来的）则完全只读，连按钮都没有。
- **两条方案，用户「按方案 1 和 2 实施」**：
  1. 成员行加拖拽手柄（↑↓ 保留）；
  2. 只读自动组里拖动成员 = 自动转成「我的组」草稿，保存后才生效。
- **改了什么**（纯前端 + 脚本 + 文档；Rust 零改动）：
  - `web-src/src/pages/models/GroupRow.tsx`
    - `MemberList`：新增 `dragAt/overAt`，每个 `<li>` 挂 `onDragOver`/`onDrop`，行首加 `.group-grip.member-grip`（`data-testid=group-member-grip-<i>`，`saving` 时 `draggable=false`）。drop 复用原有 `move(from, to)`，所以权重/停用状态跟着成员一起走。
    - **两个 `stopPropagation` 是必须的**：组行根节点本身挂着组的 `onDragOver`/`onDrop`，不拦住的话拖成员会顺带把**组**重排（`orderGroups` 被调用）。单测里专门断言了 `orderGroups` 没被调用。
    - ↑↓ 补了 `data-testid=group-member-up/down-<i>`：原来只有 `aria-label`，走查脚本按文案点，索引一变就点错行。
    - `FoundGroupRow`：新增 `onReorder(members)`，成员行同样可拖（`found-member-grip-<group>-<i>`，仅 `members.length > 1` 时渲染），drop 后把**重排好的数组**交出去；行尾补序号，展开区文案换成 `foundGroupDragOn`。
  - `web-src/src/pages/models/ConnectionModelsAndGroups.tsx`：把原来内联在 `onAdopt` 里的草稿构造抽成 `adoptFound(group, members = group.members)`，`onAdopt` 与 `onReorder` 共用；拖出来的草稿额外 `setNotice(foundReorderNotice)`，因为草稿生成在页面下方 80 个自动组之后，不给提示就像「什么都没发生」（这个坑之前模板/转为我的组已经踩过，靠 `scrollIntoView` 兜底）。
  - `web-src/src/i18n/{zh,en}.ts`：`groupMemberDragHint`、`foundGroupDragHint`、`foundGroupDragOn`、`foundReorderNotice` 四组。
  - `web-src/src/styles/features.css`：`.group-members li.dragging`（.45 透明）、`.group-members li.drag-over`（accent 内阴影线，与组行同一套语言）、`.member-grip`（`min-height:0` 覆盖组行手柄的 `height:100%`，否则成员行被撑高；`.off` 时 `cursor:default`）。
- **证据**：
  - `npx tsc --noEmit` 干净；`vitest run` **290 项全绿**（原 288 + 新增 2）：
    - `reorders the members of a group by dragging one onto another`：拖 0→1 后 Save 收到 `[pc_b, pc_a]`，且 `orderGroups` 未被调用；
    - `turns a found group into a draft in the order its members were dropped`：拖 found 组第 2 个到第 1 位 → 草稿首行是 `Other`，notice 含「草稿」。
  - 真浏览器（18815 预览实例，最新构建，`scripts/ui-member-drag-check.mjs`）：
    - found `auto-deepseek-v4.1-flash`：拖 1→0 → `draftOpened: true`，草稿顺序 `[#bxd32s, workbuddy, #coan5n, #zbfflg, workbuddy-ai]`（原文 `[workbuddy, #bxd32s, …]`），`draftGrips: 5`，notice「已按你拖的顺序在下方生成草稿」，取消后 `draftClosed: true`；
    - 自有组 `steady`：拖 0→第 3 位 → `[zen-free-all, cline, opencode-zen-free]`，`saveEnabled: true`，再点 ↓ 箭头 `arrowStillWorks: true`，最后取消（未写库）；
    - `errors: []`。
  - `ui-audit --width 390`：`modelGroups` 无溢出，整体 `PASS no overflow, no covered controls, no sibling overlap`（成员行加手柄后窄屏没被撑破）。
  - `ui-crawl PAGES=modelGroups BUDGET_MS=240000`：`clicked: 547`、`overlays: 0`、`errors: []`；`remainingUnseen: 172` 是因为展开组之后成员控件越点越多，240s 预算内没点完（不是失败）。走查前后 `groups-snapshot` diff 为 `{orderChanged:false, changed:[]}` —— 保存/删除都被确认框取消，预览数据零变化。
- **剩余 / 边界**：
  - 折叠态（>12 成员，如 `free` 的 65 个）只能拖**前 12 行**，拖不过折叠线；这是刻意的，全量移动仍走 ↑↓。`free` 本身是网关自动收集的组，拖动顺序能否保留取决于下一轮收集是否重写，未验证。
  - 拖拽只用 HTML5 DnD，没有触屏支持（移动端 390 只能点 ↑↓）。

---

## 2026-12-21（`usage:day` 对齐社区契约：空日期=今天、`from=all`、逐日 `days`）

- **怎么发现的**：页面失败隔离做完后，用 `plugin-page-inner-walk` 点 Day card，帧里显示 **`Couldn't read usage: PAGE_READ_PARAMS_INVALID`** ——说明上一轮那个「上一轮已支持 `usage:day`」的结论只对了一半：名字对了，形状不对。
- **真实契约**（从页面自己的 `page/app.js`、`view.js` 反推，不是猜）：
  - 第一次调用是 `read('usage:day', { date: '', tz })` ——**空日期 = 今天**，页面用它同时拿到「今天是几号」和「有哪些天」。我们把它当参数错误拒了。
  - `from` 可以是 `YYYY-MM-DD`，也可以是字面量 **`all`**（「全部历史」）；页面靠 `day.from` 判断自己拿到的是单日还是区间（`span !== 'day' && !day.from` → 报 `usage:day from`）。
  - 返回必须是**扁平** token 字段 `input/output/cacheRead/cacheWrite`（外加 `cacheUnknown`），并且带一个 **`days` 数组**（每天一行同样的字段）——卡片用 `days` 算连续天数、日均、缓存命中率；只给一个聚合数字它算不出来。
- **改了什么**：
  - `crates/gateway-storage/src/requests.rs`：新增 `RequestDay` + `request_days(since, until)`，SQL 里按 `strftime('%Y-%m-%d', created_at/1000, 'unixepoch')` 分组，一次算出每天 calls/errors/cancelled、in/out/cacheRead/cacheWrite、`cache_unknown_tokens`（上游完全没报缓存的行）、cost、priced。聚合放在 SQL 里是必须的：表里是全部保留历史，浏览器侧求和会只算到一页。
  - `crates/gateway-control/src/pages.rs::read_usage_day` 重写：空/缺日期 → 今天（UTC）；`from="all"` → 从 0 起；`from` 回显原样；返回 `{date, from, today, tz, calls, errors, succeeded, cancelled, priced, unpriced, cost, input, output, cacheRead, cacheWrite, cacheUnknown, prompt, tokens, days[], models[]}`；畸形日期仍是 `400 PAGE_READ_PARAMS_INVALID`。
  - `PLUGIN-PAGE-CONTRACT.md` §三 补一段 `usage:day` 的完整形状与「空日期=今天」这条坑；`scripts/README.md` 无需改（不在脚本层）。
- **证据**：
  - Rust：`page_reads` **8 项全绿**，其中 `usage_day_is_served_with_its_window_and_counts` 新增/改写断言——`{date:""}` 返回今天且 `today` 一致、`days` 长度与字段（`input=150`、`output=20`、含 `cacheRead`/`cacheUnknown`）、`from:"all"` 回显 `all` 且 calls 累计、畸形日期仍 400。
  - 真浏览器（18860 健康副本）：`plugin-page-inner-walk --pkg @magpie-community/page-day-card` → 帧里不再有 `Couldn't read usage`，Day card 渲染出**真实日报**（`DAILY AI STATEMENT / $6.00 TOTAL API COST / 6 DAYS`，来自副本里的请求账本）；点 Day/Week/Month/All 与 Today 均无报错，`PASS 5 checks / 0 console error`。
  - `tsc`/`vitest` 未受影响（本轮无前端改动）；`vite build` 不需要重跑。

---

## 2026-12-21（页面失败隔离：沙箱页面不答复就换成「停止了工作」卡片，对齐参考实现）

- **需求**：用户「继续，把剩下差距也补齐」。先做只读盘点，确认剩下的真实差距：
  - **读接口**：本机 18 个已装 page 包实际调用的 read 名只有 `usage:day`、`usage:summary`、`providers:list`（脚本扫 `page/*.js` 的 `read(...)` 与 `package.json` 的 `magpie.permissions` 双向核对），三者上一轮已全部支持 → **没有剩余缺口**；社区目录里另有 `skills:read`（`tools-skills`，本机未装，网关也没有 skills 概念）。
  - **桥能力**：参考的页面桥是 `ready / read / options.get / options.set / theme`，我们五个都有（`usePluginBridge.ts`）→ 无缺口。
  - **真正的缺口 = 失败隔离**：参考里页面 10 秒不 hello 就换成「此页面停止工作」卡片，其它页照常；我们**只有面板**有这道超时（`pluginPanelStopped`），页面没有——服务没起来的页面就永远是一张浏览器错误页或空白帧。
  - `page.service` 的空闲释放/`keepAlive`：我们按会话 token 起停（`pages.rs:60-122`），会话结束即杀进程，比参考的 10 分钟空闲释放更保守，不算缺口。
- **改了什么**（纯前端 + 脚本 + 文档；Rust 零改动）：
  - `web-src/src/pages/plugins/PluginPage.tsx`：`PluginFrame` 新增 `PAGE_READY_TIMEOUT_MS = 15_000`，从**帧开始加载**（session 到手）计时而不是从点击计时——`page/open` 自己起服务可能吃掉半分钟，那段等待已经由「正在启动这个页面自带的服务」说明。超时后把帧换成卡片：`{name} 停止了工作` + 原因提示 + 服务失败原因（若有）+ 重试按钮，并**卸载 iframe**（页面自己的脚本一并停掉），`plugin-page-service` 那条重复提示在卡片态不再显示。
  - 判活口径不是「必须 hello」：`usePluginBridge` 新增 `onActivity`，任何 `magpieBridge`/`magpiePanelHeight` 消息都算活着。契约要求页面 `await magpie.ready`，但现实里不少社区页面只调 `read`——把它们误判成死页比沉默更糟。
  - i18n：`pluginPageStopped` / `pluginPageStoppedHint`（中英）；CSS：`.plugin-page-stalled`。
  - `PLUGIN-PAGE-CONTRACT.md` §二 改写：页面与面板同样有失败隔离，窗口 15 秒、从帧加载算起、卡片会卸载帧。
  - 新 `scripts/plugin-page-stall-check.mjs`（`--port/--token/--shots`）：逐个打开实例上启用的 page 包，25 秒后判定「卡片 / 帧仍在」，卡片态再点重试确认帧能重新挂上；两种样本都缺时输出 INCONCLUSIVE 而不是让套件变红。已接入 `ui-e2e-all.sh`（`UI_E2E_STALL=1`）。
- **证据**：
  - `tsc --noEmit` 0；`vitest run` **36 文件 / 288 项全绿**，其中新 `tests/pluginPageStalled.test.tsx` 5 项：超时成卡片、及时 hello 不误伤、只 `read` 不 `ready` 不误伤、卡片重试会重新打开（`openPluginPage` 第二次调用）、服务失败原因只出现一次。测试要点：假定时器下必须用 `act` 包住推进（`useEffect` 挂在 React 调度器里，不在 timer 队列），否则「更新后新排定的定时器」永远不会跑。
  - 真浏览器（18860 健康副本，12 个启用 page 包）：`@magpie-community/opencode-atomcode-auth`（服务起来但根路径 404）与 `magpie-agy-switcher` **被隔离成卡片**，卡片文案「AtomCode diagnostics 停止了工作 / 沙箱页面 15 秒内没有应答…」，点重试后帧重新挂载（`retry re-mounts the frame: true`）；`page-day-card`、`page-usage`、`page-free-tokens`、`magpie-jet-hub`、`plugin-sync`、`providers-hub`、`workbuddy-plus`、`workbuddy-tasks`、`agy-usage`、`plugin-mobile` 等 **10 个仍在正常出帧**，无误伤。截图 `%TEMP%/gw-stall-shots`。
  - 服务型页面（Council / fingerprint / kettu-quotas）在 25 秒采样点仍是「既无卡片也无帧」——`page/open` 还在等它的服务（缺二进制/缺运行时，最长约 31 秒），属正常等待而非缺陷。
  - **Linux 编译验收（本机推进到的极限）**：`rustup target add x86_64-unknown-linux-gnu --toolchain stable-x86_64-pc-windows-msvc` 装上 std 后，`cargo check --workspace --target x86_64-unknown-linux-gnu` 在 37 个 crate 通过后停在 `ring v0.17.14`：`failed to find tool "x86_64-linux-gnu-gcc"` —— 本机没有 Linux 的 C 交叉编译器（ring 的汇编与 rusqlite bundled 都需要），属环境限制而非代码缺陷。纯 Rust 的三个 crate 单独检查全绿：`gateway-domain`、`gateway-contracts`、`gateway-plugin-api`（EXIT=0）。运行期验收仍需 docker/podman/WSL 发行版（本机 `wsl --status` 报未安装）。
  - 顺带修 `scripts/plugin-sidebar-check.mjs`：页面打开的判定从「必须有 iframe」改成「iframe **或** 停止工作卡片」，否则新加的失败隔离会让侧栏检查把「被正确隔离的页面」报成缺陷；同时 `page body is rendered` 在卡片态直接算通过。复跑 18860：**25 项全过 / 0 console error**。

---

## 2026-12-21（模型分组页第三批：拖拽排序、多选批量删除，参考实现的最后两处）

- **需求**：上两轮之后剩下「拖拽排序」「多选批量删除」两处未对齐，用户「继续」后补齐。
- **改了什么**（纯前端 + 测试脚本；后端/API/DB 未动）：
  - **拖拽排序**：`GroupRow` 行左侧新增手柄（`group-grip-<name>`，`draggable`），容器持有 `dragName/overName` 状态；`dragover` 阻止默认行为并高亮目标行（`.drag-over` 内描边），`drop` 时按**未过滤的完整组序列**重排再 `POST /groups/order`。原 ↑↓ 按钮保留（键盘/无障碍），并且也改成基于完整序列——之前用搜索过滤后的 `myGroups` 计算，筛选中排序会把顺序算错。
  - **多选批量删除**：工具栏在自有组 >1 时出现「选择」开关（`aria-pressed`）；进入后每行渲染勾选框（`group-pick-<name>`），条上显示「已选 N 个 / 删除所选 / 清空所选」（`group-pick-bar`）；删除先一次确认（列出数量），再**串行** `DELETE`（并发会与存储顺序竞争）。
  - **拾起已选清理**：已选组被删除后自动从选择里剔除；依赖用 `mineNames` 字符串而非数组（数组每次渲染都是新引用 → effect 每次 setState → 无限重渲染，实测直接把 vitest worker 跑崩）。
  - **`ui-crawl` 去重键修正**：`aria-pressed`/`aria-expanded` 的控件不再把文案算进 key。之前「选择」点一次变「完成」→ 被当成新控件又点一次 → 关回原状，它揭开的 `group-pick-*` 永远扫不到。修后一次爬取覆盖 toggle 1 次、3 个勾选、删除所选、清空所选。
  - i18n：`groupSelect / groupSelectDone / groupSelectOne / groupSelectClear / groupSelectedCount / groupDeleteSelected / groupDeleteSelectedConfirm / groupDragHint`。
  - CSS：`.group-row.dragging`（半透明）、`.group-row.drag-over`（accent 内描边）、`.group-grip`（居中抓手）、`.group-pick`、`.group-pick-bar`。
- **证据**：
  - **真浏览器**（`%TEMP%/gw-group-dnd-check.mjs`，demo 实例 18858，自建 zz-a/zz-b/zz-c 再清理）：6 项全过——三组按序、拖拽时目标行 `drag-over`、拖 zz-a 到 zz-c 后服务端顺序 `zz-b,zz-c,zz-a`、选择条显示「已选 2 个」、删除弹一次确认、只剩未勾选的 `zz-c`。拖拽事件必须**分三个任务**派发（同一 tick 内 React 状态还没提交，dragover 拿到的是 null——脚本第一版就踩了这个）。
  - **门禁**：`tsc` 0；`vitest` **35 文件 / 283 项**（新增 2 项：拖拽重排调用 `orderGroups(['b','c','a'])`、多选删除只删勾选的两个且串行）；`vite build`（`index-GZdi4Ajz.js`）；`cargo build -p gatewayd`。
  - **回归**（18815，最新构建）：`ui-audit` 390×844 与 1440×900 **PASS**；`console-errors-e2e` PASS。
  - **全元素爬取**（18859 副本 + 18858 自建 4 组）：modelGroups 117 点击 / 0 error / remainingUnseen 0（18859）；18858 含选择模式时 68 点击 / 8 弹层 / 0 error，覆盖「选择 / 3 个勾选 / 删除所选 / 清空所选」；爬取点到「删除所选」会弹确认框，**没**点确认（组仍在），但这也说明爬取必须跑副本。
- **备注**：爬虫点开关类控件会改数据（连接/分组/插件开关），这是既有约定，已写在 `scripts/README.md`。

---

## 2026-12-21（模型分组页第二批：行内切路由、权重标注、自动组也显示成员行、390 宽溢出修复）

- **需求**：上一轮把分组行改成「名字 + 成员行」，用户「继续吧」后继续补齐与参考实现的差距。
- **改了什么**（纯前端，后端/API/DB 未动）：
  - **关闭态行直接改路由**：`GroupRow` 新增 `InlineStrategy`——行右侧一个紧凑下拉（`data-testid=group-strategy-<name>`）显示当前排序方式，选中即 `onSave` 立即保存。它放在 head 按钮**外面**（控件套按钮是非法结构，点一下也会把行展开），且只在行关闭时渲染，避免覆盖已打开的草稿。参考实现的「点路由 tag 直接换」由此对齐。
  - **成员行权重**：`strategy === 'weighted'` 且 `weight !== 1` 时，成员后补 `(权重 N)`；默认权重不显示（全组都印「权重 1」只是噪声）。
  - **自动发现组也有成员行**：`FoundGroupRow` 原来只有头像堆叠，现在补 `found-members-line-<name>`：`provider · model` 用 ` → ` 连接，超过 4 个截断为「… 另 N 个」，完整名单在 `title`；头像叠层去掉（成员名已列出）。
  - **`.group-head` 只让可编辑行竖排**：上一轮把 `.group-head` 全局改成 `flex-direction: column`，连带把自动组行与路由别名 chip 也压成竖排（截图里「自动 / 2 个供应商 / 5 个成员」各占一行、头像被挤到右侧独立一行）。改为新增 `.group-head.stacked` 只给 `GroupRow` 用，`.group-head` 恢复单行。
  - **390 宽溢出修复**：`.group-head.stacked > * { min-width: 0; max-width: 100% }`。列向 flex 的子项默认按 max-content 撑开，徽章行/成员行把整卡撑到 1043px（`ui-audit` 390 报 16 项 overflow）。
  - i18n：新增 `groupMemberWeight`、`groupStrategyInlineHint`。
- **证据**：
  - **真浏览器功能验证**（`%TEMP%/gw-inline-strategy-check.mjs`，demo 实例 18855，脚本自建临时组再删除）：6 项全过——行内有下拉、初值等于存储值、`change` 后服务端存到 `rotate`、行未展开、权重组显示「(权重 3)」、临时组已删。
  - **门禁**：`tsc --noEmit` 0；`vitest run` **35 文件 / 281 项全绿**（新增 3 项：策略下拉初值与文案、关闭态改路由直接保存且不展开、权重标注、自动组成员行）；`vite build` 过（`index-CIBvcK28.js`）；`cargo build -p gatewayd` 过。
  - **回归**（18815 预览实例，34 连接已重新启用）：`ui-audit` 390×844 与 1440×900 **PASS**（390 修前 16 项 overflow → 修后 0）；`console-errors-e2e` **PASS**（0 页面问题）；`ui-crawl` modelGroups **117 点击 / 0 error / remainingUnseen 0**（含 3 次策略下拉、自动发现开关）。
  - **截图目检**：桌面 14 个自动组行「名字 + group/ref + 徽章 + 成员行」单行不再错位；`free` 行成员行截断到 4 个 + 「另 N 个」；`steady` 行右下角「按列出顺序」下拉 + 开关；390 宽 `group-row` 宽 328、`scrollWidth` 与 `clientWidth` 相等。
- **顺带发现**：18815 预览副本里 34 个连接在上次全元素爬取中被点成停用（models 全空），导致 `PUT /api/v1/groups` 一律 `400 INVALID_ROUTE_GROUP`（成员不可用）；已逐个 PATCH 重新启用，预览恢复正常。

---

## 2026-12-21（模型分组页：关闭态行显示成员行与策略标签，对齐参考项目分组卡）

- **需求**：用户「你这个模型的分组页还是很简陋呀。你看一下参考项目，它的模型分组就很简洁明了」→ 看参考项目 `_refs_magpie/client.js::groupRow`（行 = 图标栈 + 名字 + `group/<id>` + 成员行 `provider · model` + 路由 tag + 编辑/开关）后按方案改造。
- **改了什么**（纯前端展示层，后端/API/DB 未动）：
  - `web-src/src/pages/models/GroupRow.tsx`：新增 `GroupMembersLine`——关闭态行显示每个成员的 `连接名 · 模型名`，`strategy === 'order'` 用 ` → ` 连接、其余策略用 `, `；停用成员标 `（已停用）`；超过 4 个截断为 `… 另 N 个`，完整名单在 `title` 悬浮；内层组/模式数一并显示（`groupNestedCount` / 新增 `groupPatternsCount`）。
  - 成员行并入 `group-head` 按钮内部（`.group-head` 改竖排：`.group-head-title` 横排行 + 成员行），整行点击都会展开编辑，和参考的「点卡片开编辑器」一致。
  - 策略标签改为**始终显示**（原来仅非 order 才显示）；其余标签（自动/已关闭/成员数/内层组/固定模型/会话保持/账号范围/访问密钥/规则数/空组警告）保留原位。
  - `web-src/src/styles/features.css`：`.group-head` 改竖排；新增 `.group-head-title`/`.group-members-line`/`.group-members-text`/`.group-strategy-tag`（单行省略、无横向溢出）。
  - `i18n/zh.ts` / `en.ts`：新增 `groupMembersMore`、`groupPatternsCount`。
  - `web-src/tests/modelsAndGroups.test.tsx`：新增 2 项——关闭态行出现 `River · model-a → Lake · model-b` 且带「已停用」、order 策略标签可见；7 成员截断为前 4 + `另 3 个`、title 含全量。
- **证据**（18815 预览实例，数据副本 2 组 3 成员）：
  - `tsc --noEmit` 0；`vitest run` **35 文件 / 278 项全绿**；`vite build` 过（`index-DC4iyHwD.js` 442.73 kB）；`cargo build -p gatewayd` 过。
  - `ui-audit` 390×844 与 1440×900 **PASS**（0 overflow / 0 covered / 0 sibling）；`console-errors-e2e` **PASS**（0 页面发现）。
  - `ui-crawl` 单页 modelGroups：**32 点击 / 0 error / remainingUnseen 0**；390 宽成员行实测 241px 宽无溢出、文档 390。
  - 截图目检：成员行在名字行下方左对齐，`magpie · opencode-zen-free · subq-savant-1.4-free → magpie · zen-free-all · … → magpie · cline · openrouter/auto`；`free` 空组仍显示「空组：调用会返回 GROUP_EMPTY」。

---

## 2026-12-20（真实下载安装页插件 + 页面内部逐元素点击；补 `usage:day` 读接口）

- **需求**：继续全面测试，「每个元素都不要落下，也要点击，比如插件的下载，以及下载后的一些界面和内部内容」。
- **改了什么**：
  - **后端 `usage:day`**（`crates/gateway-control/src/pages.rs`）：`read` 的允许清单新增 `usage:day`，按 `params.date`（`YYYY-MM-DD`）到次日 UTC 零点的窗口，用现有 `request_insights` 聚合出 `{date, from, tz, calls, errors, unpriced, priced, tokens, cost, models}`；可选 `from` 给周/月窗口；`tz` 只回显（网关无时区库，窗口按 UTC，写进 `PLUGIN-PAGE-CONTRACT.md` §三）。社区页面（如 Coding 日报）读的就是这个名字，之前落 `400 PAGE_READ_UNSUPPORTED` 只能看到演示数据。权限仍按声明名逐字匹配：只声明 `usage:summary` 的包拿不到 `usage:day`。
  - `utc_day_start_ms` / `civil_from_days`：纯整数日期换算（Howard Hinnant 算法），不引 chrono。
  - **契约**（`scripts/openapi.mjs` → `openapi.json`）：`pluginPageRead` 的 `name` 枚举补 `usage:summary` / `usage:day` / `providers:list`，并写明 `usage:day` 的返回形状；`contracts.mjs` PASS（110/129）。
  - **测试**：`crates/gateway-control/tests/page_reads.rs` 新增 `usage_day_is_served_with_its_window_and_counts`（`pkg_page` 只声明 `usage:summary` 被 403 拒；`pkg_day` 声明 `usage:day` 得到 200，校验 calls/errors/cost/unpriced/models、`from` 周窗口、缺/畸形 date 400）。
  - **新脚本 `scripts/plugin-page-inner-walk.mjs`**：打开一个页面插件的沙箱页，attach 到 Chrome 暴露的 `type:"iframe"` target，逐个点击帧内可见控件并每步截图。收进 `ui-e2e-all.sh`（`UI_E2E_INNER=1 UI_E2E_INNER_PKG=<包名|id>`，可选）。原因：帧是 `sandbox="allow-scripts"` 的 opaque origin，主文档 `Runtime.executionContextCreated` 看不到它，只能走 target attach。
- **真实下载/安装证据**（隔离副本 18850，`--plugin-dir examples/plugins --provider-dir examples/providers`，之前开了「国内镜像」走 jsDelivr dist 回退）：
  - **发现页**：点开「发现」tab、「页面」分类（22 个）、回「全部」、搜索 `@magpie-community/page-agent-office` → 卡片出现（Agent Office / magpie 社区 / 安装按钮）→ 点「安装」→ 按钮变「安装中…」；期间 `POST /market/packages/latest` 走 dist index 耗时 ~34s（每次装 dist 包都要重下 2.3MB index），`POST /market/packages/install` 32.6s 返回 201、78 文件、status=installed。
  - **API 链路**：`install`（201 `installed`）→ `enable`（200 `enabled`，`runnable:true`）→ `/market/panels` 的 `entries` 从 16 变 18（新包 `pkg_65537220223c6bf235ff50288e0f25c9`、`pkg_d224c5d0d76c592e4db35fa93c54b98d` 都在）→ 侧栏出现新条目。
  - **页面内部点击**（`plugin-page-inner-walk.mjs`，iframe target）：
    - `@magpie-community/page-agent-office`：frame 文本 265 字符，9 个可见控件（Office/List/2D/ISO/3D/Today/Panel/Picture in picture/Settings）**全部点过**，11 张截图；点 3D 渲染 3D 办公场景，点 Picture in picture 出浮窗，点 Settings 出设置面板（Sample agents / Show finished agents / Language / Scene / Quality 等）；0 console error。
    - `@magpie-community/page-coding-daily`：frame 文本 147 字符，20 个可见控件点过 18 个；日/周/月切换（周显示「12/14 – 12/20」）、‹ › 换期、「2026 年 11 月」月度报告、报纸/极简/终端三种版式、5 个折叠区展开、浏览样刊出现完整样刊（AI 公司经营日报/互联网大厂/勋章墙）；0 console error。**页面自己显示「演示数据 · 仅作展示」**：它的数据由插件自带的 Bun 宿主写 `edition.js`，网关不跑那个宿主，所以 `scan()` 等 90s 后落回样刊；`usage:day` 修复后成本块可读到真实值，但主报告仍需宿主。这是插件自身的限制，不是控制台缺陷。
  - **观察到的边界**（未改，记录）：dist 包每次 `latest`/`install` 都重下 2.3MB index（~34s/次），没有进程内缓存；`page.service` 型插件（AtomCode 根路径 404、Council 缺 `magpie-council.exe`、fingerprint 缺 Bun）仍只显示「正在启动」提示或浏览器错误页。
- **剩余**：Linux/容器实机验收仍缺环境；18 个未装的 dist page 包未逐个下载（已装两个跑通链路）。

---

## 2026-12-19（页面插件在侧栏有入口：对齐参考实现「Plugins 分组下的页面」）

- **需求**：装的不是供应商插件，而是界面类插件（`magpie.page`）时，插件页或左侧栏应当出现可点击的页面入口。参考实现 magpie 的做法是把插件页面加为侧栏 **Plugins 分组下的 tab**；本控制台六个主导航项是固定契约，因此做成主导航下方独立的「插件页面 / Plugin pages」分组。
- **改了什么**：
  - **后端**（`crates/gateway-control/src/pages.rs`）：`GET /api/v1/market/panels` 新增 `entries`（所有启用的 page 包：`package_id/package/name/title/icon/replaces/permissions`）；原 `pages`（仅接管内置页的包）语义不变。不改库表，全部实时派生。
  - **契约**（`scripts/openapi.mjs` → `openapi.json`）：`pluginPanels` 响应加 `entries` 并列为 required；`node scripts/contracts.mjs` PASS（110 paths / 129 ops）。
  - **前端**：
    - 新 `web-src/src/lib/pluginPages.ts`：`sidebarPluginPages`（过滤掉 `replaces` 已接管内置页的包，且对缺 `entries` 的旧响应做数组守卫）、`pluginPageTitle`（title→name→package 回退）、`pluginPageIdFromHash`、`pluginPageHref`。
    - `App.tsx`：解析 `#plugin-page/<package_id>`，命中时整页渲染现有 `PluginPageInline`（同一沙箱 iframe + `_magpie/bridge.js`）；未知/停用 id 回落 `#overview`；复用 `plugin-panels` query（60s）。
    - `Shell.tsx`：主导航下新增分组，条目 `data-testid="nav-plugin-page-<package_id>"`，active 态与面包屑「插件页面 / <title>」；`pages` 常量仍 6 项（`navLabels.test.ts` 契约不变）。
    - `i18n`：`pluginPages` 中英文案；`layout.css`：桌面 `32vh` 内滚动，≤760px 第二组独立横排，≤480px 限高 132px 并在组内滚动、保留分组标题。
    - `PluginPage.tsx`：`page.service` 型包打开要等服务启动（实测 Council 31.5s），原来只有 spinner；超过 10 秒补一行「正在启动这个页面自带的服务；它可能要几十秒才会应答」。
  - **测试**：
    - Rust `crates/gateway-control/tests/page_reads.rs`：`entries` 含无 `replaces` 的 page 包、停用包不进、`replaces` 包两份列表都在、字段完整。
    - 前端新 `web-src/tests/pluginSidebar.test.tsx`（7 项）：分组过滤、标题回退、hash 解析、原 6 页不变、条目录染、active/面包屑、无插件时不渲染分组。
    - 新 `scripts/plugin-sidebar-check.mjs`（25 项检查 + 每步截图）：真浏览器验证分组渲染、每个条目打开整页并高亮、刷新保持、未知 id 回落、六个内置页不受影响、停用后条目消失且深链回落、390px 无横向溢出且组内滚动。已接入 `scripts/ui-e2e-all.sh`。
  - **`scripts/ui-crawl.mjs` 修三个覆盖缺陷**（本轮暴露）：
    - 重载后只等「控件数 > 3」就开扫，慢渲染时读到半截列表，plugins 页被误判为「39 个控件已覆盖完」；改为等控件数连续 5 次采样一致且再等 1.2s；
    - 结束判定原为「reload 一次仍为空」，改为**两次独立重载都无新候选**才收工；
    - `Page.navigate` 25s 超时未捕获会把整轮结果丢掉：加重试一次（先 `Page.stopLoading`），并把主循环包进 try/catch，异常仍写出 `summary.json`；退出码改为反映覆盖完整性（页数不足/有未覆盖/有错误即非 0）。
  - **`scripts/console-errors-e2e.mjs`**：`Image` 的 `ERR_NETWORK_ACCESS_DENIED` 等本机网络策略错误计入环境噪声（第三方插件 logo 本就有 initials 兜底），不再误报。
- **证据**（隔离副本 + `--provider-dir examples/providers --plugin-dir examples/plugins`）：
  - **门禁**：`cargo test --workspace` **800 passed / 0 failed**（58 条 result）、`clippy -D warnings` 0、`fmt --check` 0、`build -p gatewayd` 0；前端 `tsc --noEmit` 0、`vitest run` **35 文件 / 276 项**全绿、`vite build` 过（`index-nniY6-ht.js` 442 kB）、`contracts.mjs` PASS。
  - **侧栏检查**（18842）：25 项全过，0 console error。截图目检：桌面分组 16 条（`Plugin pages` 标题 + 滚动条）、条目进整页（面包屑「插件页面 / Day card」、`usage:day` 权限提示）、`Usage glance` 页正常渲染 usage 数据、停用后条目消失（15 条）、390×844 分组限高 132px 且标题保留、主内容首屏可见。
  - **全元素爬取**（18847，六页）：**1163 点击 / 503 弹层 / 0 console error / remainingUnseen 全 0 / 1165 张截图**（overview 8、providers 254、plugins 504、modelGroups 114、keys 77、activity 206）。plugins 页从修复前的 39 次恢复到 504 次（含安装、详情、页面按钮与三个 tab）。
  - **其余控制台层**（18842）：`ui-audit` 390×844 与 1440×900 PASS（0 overflow / 0 covered / 0 sibling）；`console-errors-e2e` 六页 + 抽屉 0 条真实发现（注入自检照旧抓到）；`console-flows-e2e` 25 项 PASS。
- **已知边界**（写进 `PLUGIN-PAGE-CONTRACT.md` §七、§九）：`replaces` 为 `usage`/`routing` 的包不进侧栏（入口就是它接管的那页）；`sessions`/`library` 在本网关不生效故照常进组；`page.service` 型插件自身服务不可用时，iframe 是浏览器错误页或服务自己的 404（实测 @magpie-community/opencode-atomcode-auth 的 service 根路径回 404、Council 缺二进制、fingerprint 缺 Bun），本次只补了「正在启动」提示，未改服务启动语义。

---

## 2026-12-18（控制台全元素逐点击截图复检：1028 点击 / 1028 张截图 / 0 JS 错误）

- **改了什么**（仅 `scripts/ui-crawl.mjs` 与文档；产品代码零改动）：
  - `ui-crawl.mjs` 每次点击后都截图（`SHOTS/<page>/NNN-<testid或tag>.jpg`），并写 `clicks.jsonl`；`summary.json` 增 `controlsAtLoad / clicked / remainingUnseen / overlays`，每页 `remainingUnseen: 0` 才算覆盖完。
  - 修候选去重键：原 `tag|testid|text|hostTestId` 对无 testid 的重复行按钮（activity 60 个「详情」、同文案按钮）全部折叠成一个 key → 只点了 1 个。新 key 加 `aria-label` 与行/条目身份（`tr` 的 `code.request-id`、`article/li` 的 testid 或文本）→ activity 206 点击/200 弹层，六页共 1028 点击。
  - CDP 每条命令 25s 超时（此前在 connection-detail 抽屉处 `Page.captureScreenshot` 不再返回，整跑无输出卡死 20+ 分钟）；关闭弹层加第二遍 Escape/关闭按钮兜底（`关闭`/`Close` + dialog 内关闭键）。
  - 数据卫生：第一轮在已经被上一轮爬虫点坏的数据上跑（34 连接全停用、17/18 密钥停用、49/55 插件停用，overview/activity 元素塌缩）；改为每次从健康副本重跑（启用连接/密钥/分组、每包启用最新版）后，原始 ui-crawl 基线（providers 253/plugins 285/modelGroups 109/keys 78/activity 205）复现。
- **证据**（隔离副本 18840，`--provider-dir examples/providers --plugin-dir examples/plugins`）：
  - 逐页：overview 8 点击/0 弹层；providers 254/132；plugins 369/156；modelGroups 114/0；keys 77/36；activity 206/200。合计 **1028 点击 / 524 弹层 / 0 console error / 0 exception / remainingUnseen 全 0**，1028 张截图（`%TEMP%/gw-walk3-shots`，64MB）。
  - 目检抽样（ViewImage）：概览 KPI+流水线、添加连接抽屉（160 平台/分类计数正确）、连接详情（模型检测列表）、连接账号面板+更多菜单、已安装/发现/Agent 三 tab、插件详情抽屉（加载态）、路由组与管理组（steady）+ 新建组表单/导入/模板/开关、访问密钥页、轮换提示、删除确认弹窗、请求详情弹窗（结果/尝试 list）、高级：原包自定义实现表单 —— 无溢出、无遮挡、无错位、无乱码。
  - `ui-audit` 健康数据 390×844 与 1440×900 仍 PASS。
- **剩余**：Linux/容器实机验收（本机无 docker、WSL 未装内核）。

---

## 2026-12-18（全面复测：B1 门禁 + 49 个 API/适配器脚本 + B2 三入口 + 控制台套件与六页全元素爬取）

- **改了什么**（仅 3 个测试脚本 + 文档；产品代码零改动）：
  - `scripts/catalogue-login-integration.mjs`：mock 平台 server 从未关闭，全部 5 项断言通过后 Node 事件循环挂着永不退出（套件里表现为 EXIT=124/302s）。修：记录 server 列表，`finally` 里 `closeAllConnections()` + `close()`。
  - `scripts/device-login-integration.mjs`：同样在全部 15 项通过后卡在收尾（`child.once('exit')` 等待 + `platform.close` 等 keep-alive 连接）。修：退出等待加 5s `Promise.race` 上限，`platform.closeAllConnections()` 后再 close；修后整跑 **11s** EXIT=0。
  - `scripts/providers-integration.mjs`：断言落后于当前目录语义 —— 补 `charity` 分组（26 个 provider）进合法组与 `/providers/groups` 顺序；`login = "password"`（apk-loomy）进合法登录类型；驱动型登录允许 `login_params.token_direct_callback = true` 无 `token_endpoint`（apk-trae）；`login = "none"` 的不变式改为注册表真实规则（无 login_params、无 login_url），允许 `client` 组的匿名额（apk-metaso）。
- **为什么**：用户要求按之前的测试方式继续全面检测；49 个脚本首轮 46 个 EXIT=0、3 个异常（2 个挂起、1 个陈旧断言），全部定位为脚本自身问题并修掉。
- **证据**：
  - **B1 Rust**：`cargo test --workspace --no-fail-fast` → **799 passed / 0 failed / 0 ignored**（58 条 test result），EXIT=0；`clippy --workspace --all-targets -D warnings` 0 warning；`fmt --all -- --check` EXIT=0（**必须带 `+stable-x86_64-pc-windows-msvc`**，默认 gnu 工具链没装 rustfmt）；`build -p gatewayd` EXIT=0。
  - **B1 前端**：`tsc --noEmit` 0；`vitest run` **34 文件 / 269 项全绿**；`vite build` 过（`index-DZCBy_-T.js` 439.94 kB / gzip 142.84 kB）；`node scripts/contracts.mjs` PASS（110 paths / 129 ops）。
  - **脚本套件**：49 个 `*-integration`（exe=`D:/gw-target/.../debug/gatewayd.exe`，每个独立 `timeout 300s`）→ 46 个首轮 EXIT=0，`catalogue-login`/`device-login` 挂起、`providers-integration` 断言失败；修后三者单独重跑均 **EXIT=0**（catalogue-login 5 checks、device-login 15 checks/11s、providers 9 checks）。断言总数 >270（含 integration 32、routes 13、plugin 13、auth-shapes 11、subscription 10、device-login 15）。
  - **B2 三入口**：`--demo` 隔离实例 18836 → `/v1/models` 2 个模型（`demo-chat@pc_demo_local`,`group/free`）；`chat/completions`、`responses`、`messages` × JSON/SSE 六路全 200，SSE 终态齐（`[DONE]` / `response.completed` / `message_stop`）。
  - **控制台**：隔离副本 18835（需 `--provider-dir examples/providers --plugin-dir examples/plugins`）→ `ui-e2e-all.sh` **全 PASS**（ui-audit 390×844 与 1440×900、console-errors 0 findings + 注入全抓到、console-flows 25 项）；`ui-crawl.mjs` 六页：overview 7 点击、providers 226/105 弹层、plugins 60/3、modelGroups 32、keys 76/36、activity 6/1，**errors 全空**，146 张截图（`%TEMP%/gw-crawl-final`）。
- **环境备注**：本会话 bash 的 `HOME` 被重定向到 `SPB_Data`，`$HOME/.cargo/bin` 不存在 → cargo 需显式 `PATH=/c/Users/liang.zhao/.cargo/bin:$PATH` 且 `CARGO_HOME=C:/Users/liang.zhao/.cargo RUSTUP_HOME=C:/Users/liang.zhao/.rustup`。
- **剩余**：Linux/容器实机验收仍缺环境（无 docker、WSL 未装内核）；另 `device-login`/`catalogue-login` 的收尾挂起说明类似"脚本跑完但事件循环未清"的模式可能在未遇到的脚本里潜伏（后续新脚本在 finally 里关掉自建 server）。

---

## 2026-12-18（控制台驱动脚本对齐当前 UI；旧 Sources UI 驱动退役；双分支推送完成）

- **改了什么**：
  - `scripts/ui-audit.mjs`：STATES 改为 6 页（overview/providers/plugins/modelGroups/keys/activity）；DRAWERS 改为当前控制台的 3 个抽屉（add-connection picker、add-custom form、plugin detail），打开前等 opener 出现（`provider-new` / `plugin-open-*` 需等页面数据加载），抽屉用 `.drawer` + `drawer-close` 收口；删除只对旧 `article.source-card` 生效的 `UI_AUDIT_DUMP` 调试块；sibling 探针忽略 `.group-avatars`（22px 头像圆 -4px 叠放是设计）。
  - `scripts/console-errors-e2e.mjs`：PAGES 改为 6 页（加 plugins/providers）；抽屉段改为 provider-new → add-connection → add-connection-custom 与 plugins 的 plugin-open → plugin-detail；tunnel 段改 `#providers`。`Network.loadingFailed` 排除跨源远程图标（`Image` + `ERR_ACCESS_DENIED/ERR_BLOCKED_BY_ORB`，控制台本就有 initials 兜底，属环境事实）。
  - `scripts/ui-e2e-all.sh` 改为跑当前套件：ui-audit 390×844 + 1440×900、console-errors-e2e（+可选 tunnel）、console-flows-e2e、`UI_E2E_CRAWL=1` 时可选 ui-crawl。
  - 退役并 git rm：`login-drawer-audit.mjs`、`login-paste-e2e.mjs`、`model-test-e2e.mjs`、`remaining-flows-e2e.mjs`、`free-group-e2e.mjs`、`create-sources-from-main.py`、`test-account-model-sync.py`（全部驱动已删除的 Sources/free 分组 UI 或一次性迁移工具）。
  - `scripts/README.md` 增补「Console-era drivers」段。
- **为什么**：剩余脚本仍指向被删除的 UI（`#sources`、`source-add`、`group-free` 等），跑起来必红；需要把可用的几何/控制台错误门禁迁到今天控制台。
- **证据**（隔离副本 `%TEMP%/gw-audit-run*`，`gatewayd.exe` 带 `--provider-dir examples/providers --plugin-dir examples/plugins`）：
  - `ui-audit --width 390 --height 844`：6 页 + 3 抽屉 **PASS**（0 overflow / 0 covered / 0 sibling；发现并排除 1 例 `group-avatars` 设计叠放）。
  - `ui-audit --width 1440 --height 900`：**PASS**（抽屉面板宽 860）。
  - `console-errors-e2e`：6 页 + 抽屉 **0 条**控制台/网络发现；注入式 console.error/warn/uncaught 全部被抓到。
  - `ui-e2e-all.sh 18832`：**全部 PASS**（console-flows 25 项：key creation 7、connection creation 5、password login 8、oauth paste 5）。
  - 注：不带 `--provider-dir` 起的实例 Add-connection 列表没有 `apk-loomy`/`sub-claude`，console-flows 会报「is not listed」——是实例参数缺省目录，不是脚本问题。
  - 推送：`origin/newpanel` = `68b8110`、`origin/main` = `029e229`（本机代理恢复后已推，`7625d9b` 与 `68b8110` 两轮一并上远端）。
- **剩余**：Linux/容器实机验收仍缺环境；本批纯脚本/文档改动，产品代码未动。

---

## 2026-12-18（测试脚本第四批：API 级集成脚本全部迁到 Provider connections，退役 4 个失去功能的套件）

- **改了什么**（只改 `scripts/` 与 README/CHANGELOG，产品代码未动）：
  - 手工迁移 12 个仍打 `/api/v1/sources` 的集成脚本：`cookie-auth`(4)、`codex-cline`(4)、`signing`(4)、`reverse-proxy`(5)、`auth-shapes`(11)、`plugin`(13)、`plugin-identity`(4)、`snapshot`(1)、`subscription`(10)、`device-login`(15)、`account-pool`(4，改写为多连接分组 failover)、`examples-integration`(5)。
  - 退役并删除 4 个对应功能已在 G6 物理/路由删除的套件：`adjust-integration.mjs`（per-source adjustments，引擎已删）、`endpoint-probe-integration.mjs`（probe 路由 410）、`verification-integration.mjs`（批量验证 worker 不启动）、`import-sources.mjs`（`examples/sources/tier-a.json` 旧来源批量导入）。
  - `scripts/README.md` 增补「Third migration batch」：逐脚本检查数、对应证明、退役理由与迁移中发现的行为说明。
- **为什么**：这些脚本仍打退役的 `POST /api/v1/sources`（一律 410 `LEGACY_SOURCES_RETIRED`），永远红，不能当验收证据。
- **证据**（全部用 `D:/gw-target/x86_64-pc-windows-msvc/debug/gatewayd.exe` 逐个独立运行，EXIT=0）：
  - 12 个迁移脚本检查数合计 **84**：cookie 4 / codex-cline 4 / signing 4 / reverse-proxy 5 / auth-shapes 11 / plugin 13 / plugin-identity 4 / snapshot 1 / subscription 10 / device-login 15 / account-pool 4 / examples 5。
  - 新语义（实测，非推断）：
    - `model-check` 发非流式请求，mock 必须回 JSON completion；回 SSE 时结果是 `failed / UNEXPECTED_CONTENT_TYPE`。
    - 目录同步失败（如 `502 upstream_invalid_response`）保留已声明的 models，不空目录。
    - `PATCH /provider-connections/:id` 不能清空 `credential_ref`（`""` 等同省略），解绑靠禁用连接后删订阅账号（删除时清引用）。
    - 并发手动 refresh 只有在「版本快照早于赢家写入」时才合并；keep-alive 池化的 fetch 会把并发串行化，脚本改用每请求独立 TCP 连接后 3 并发 → 1 次 token 请求。
    - 未知 implementation 在创建时不拒（201），首次 sync 才报 `503 PLUGIN_NOT_AVAILABLE`。
    - 无凭据的凭据型连接创建为 `unconfigured`，调用时 `422 CONNECTION_CREDENTIAL_MISSING`（旧 `POST /sources` 是创建时 400 `SECRET_REQUIRED`）。
- **剩余**：
  - 非 API 级旧控制台驱动（仍指向退役 Sources UI，`#sources` 已重定向）：`ui-audit.mjs`、`login-drawer-audit.mjs`、`login-paste-e2e.mjs`、`model-test-e2e.mjs`、`remaining-flows-e2e.mjs`、`ui-e2e-all.sh`；一次性工具 `create-sources-from-main.py` / `test-account-model-sync.py`。
  - 上一轮本地提交 `7625d9b` 与本轮提交因本机代理 `127.0.0.1:7890` 未启动尚未 push 到 origin（newpanel/main 均待推）。
  - Linux/容器实机验收（无 docker / WSL 内核）仍阻塞。

---

## 2026-12-18（测试脚本第三批：全元素爬取工具入库 + monkeycode/qoder 适配当前语义，23/23 通过）

- **改了什么**（仅脚本与 README）：
  - 新增 `scripts/ui-crawl.mjs`：CDP 全元素点击爬取（v6）。Node 侧维护 seen 集合（key = tag|testid|text|祖先 testid），每步重查 DOM 并点击第一个未见控件；`left===0` 时先重载再判一次（筛选/tab 会把列表缩空）；重载 URL 的 query 放在 `#` 前；弹层截图后按 `drawer-close`/`confirm-cancel`/`prompt-cancel`/Esc 关闭；收集 console error 与 page exception。
  - `scripts/monkeycode-adapter-integration.mjs`：改为断言 ACP 的 fail-closed —— `502 upstream_requires_user_input`，且 WebSocket 上**没有** `auto-approve`/`user-input` 帧（网关不再替调用者批准远端 agent 动作）。
  - `scripts/qoder-adapter-integration.mjs`：改为断言身份跳 fail-closed —— `401 upstream_authentication_failed`，loopback mock 未收到 `/api/v1/userinfo`（身份 host 固定 `https://openapi.qoder.sh`，除非登录账号带 `identity_host`）。
  - `scripts/README.md`：23/23 通过的说明 + `ui-crawl.mjs` 用法。
- **为什么**：用户要求「每一个元素都要测试」并把爬取沉淀成工具；两个 fixture 的原断言基于旧语义（自动批准、可指向本地身份跳），当前实现刻意 refuse，fixture 必须跟着改，否则永远红。
- **证据**：
  - `ui-crawl.mjs` 在 18815 预览副本跑出：providers 253 点击 / 132 弹层；plugins 285 点击 / 131 弹层；modelGroups 109 点击；overview 71；keys 78 / 36；activity 205 / 200；**0 JS 错误**，截图 264 张。
  - 23 个迁移脚本全量复跑：**23 × EXIT=0**（含 kiro/monkeycode/qoder）。
  - `node --check` 全过。
- **剩余**：18 个仍调 `/api/v1/sources` 的脚本要手工迁；`ui-crawl` 会在页面上真的点开关与确认（确认框取消），只能跑临时数据副本。

## 2026-12-18（测试脚本第二批：console-flows 25 项全过 + 23 个 adapter 脚本机械迁移）

- **改了什么**（仅测试脚本与 README）：
  - `scripts/console-flows-e2e.mjs`：`source creation` 改走 Add-connection 抽屉（`provider-new` → `add-connection-custom` → `add-connection-custom-form`，字段 `add-custom-protocol-*` / `add-custom-endpoint` / `add-custom-key`）；密码串与 OAuth 串改为先选平台再点平台自己的登录方式（`add-provider-choose-apk-loomy` → `add-connection-login-password`，`add-provider-choose-sub-claude` → `add-connection-login-oauth`）；清理阶段改删 `/provider-connections`。
  - 新增 `scripts/_migrate_sources.py`：一次性 codemod，把仅「建源」的脚本改成建连接（`name`→`display_name`、`plugin_id`→`provider_id`+`implementation_id`、`auth_kind: bearer`→`api_key`、补 `implementation_kind`/`capabilities`）。
  - 对 23 个脚本执行该 codemod；`console-gating-integration.mjs` 另手改两处断言（`plugin_id`→`implementation_id`、去 `has_secret`、列表改 `/provider-connections`）。
  - `scripts/README.md` 增补第二批迁移记录与剩余清单。
- **为什么**：`console-flows-e2e.mjs` 与 42 个 adapter/login 脚本仍打退役的 `POST /api/v1/sources`，B3 走查里有 3 段只因脚本腐坏而失败。
- **证据**：
  - `console-flows-e2e.mjs`（18815，headless Chrome + CDP 真事件）→ **25 项全过**：key creation 7、connection creation 5、password login 8、oauth paste 5，cleanup 正常。
  - 23 个机械迁移脚本逐个独立跑：**20 个 EXIT=0**（accio/autoclaw/cloudcode/commandcode/console-gating/coze/deepseek/devin/doubao/glm/joycode/kuku/metaso/mimo/opencode/orcaterm/qwen/raccoon-lobster/trae/yuanbao）。
  - 仍失败 3 个（适配器层，与迁移无关）：`kiro`（fixture 直接把 `data:` 行当 JSON 解析）、`monkeycode`（关闭 upstream 时挂住，超时 13）、`qoder`（身份跳返回 401）。
  - 仍引用退役 API 的脚本从 42 降到 **18** 个（多为 create 之外还有 PUT/DELETE/sync 或旧导入工具）。
- **剩余**：18 个脚本需手工迁移；kiro/monkeycode/qoder 三个 fixture 需按当前适配器行为修正。

## 2026-12-18（B3 390 宽与补点走查；B4 Windows 备份恢复演练；Linux/容器受环境阻塞）

- **改了什么**：无产品代码改动，本条只记验证结果与阻塞。
- **证据**：
  - **390 宽**：headless Chrome + CDP `Emulation.setDeviceMetricsOverride(390×844, dsf2)`，登录态用 `Page.addScriptToEvaluateOnNewDocument` 注入 `sessionStorage.gateway.console.admin`。六页（overview / providers / plugins / modelGroups / keys / activity）均为 `clientWidth=390`、`scrollWidth=390`、溢出元素 0；整页截图落在 `%TEMP%/b3-mobile/*.png`。
  - **走查补点**（CDP 真实点击事件）：插件页 `plugins-tab-agents` 可切（0 项空态）；`plugin-open-<pkg>` 打开插件详情抽屉（包标识/0.1.24/sha512/安装时间、版本列表含「已启用 · 活动版本」、登录方式、README 内滚动），Esc 可关闭。此前已覆盖：密钥创建（`console-flows-e2e` 6 项通过）、删除确认弹窗、复制分组输入框、模板草稿滚动、成员折叠、KPI 文案。
  - `scripts/console-flows-e2e.mjs` 现状：key creation 6 项通过；`source creation`（`#sources` 页面已不存在）、`password login (apk-loomy)`、`oauth paste (sub-claude)` 失败——脚本腐坏，不是 UI 回归。
  - **B4（Windows 部分）**：`%TEMP%/b4-src`（`--demo` + 一条 `api_key` 连接）→ `powershell -File scripts/backup.ps1 -Task backup`（VACUUM INTO、`integrity_check: ok`、标注 `vault: windows-dpapi-machine-bound`、无 key 文件）→ `-Task verify` 通过 → `-Task restore` 到 `%TEMP%/b4-restore` → 起 18819：`/api/v1/health` 200、连接 2 条（含带密钥那条）、`/v1/chat/completions` 200、`PRAGMA user_version = 45`、`access_keys = 1`。
  - **B4（Linux/容器）阻塞**：本机无 `docker`，`wsl -l -v` 提示未安装 WSL 内核 → Dockerfile 与 `gatewayd.service` 无法实机验收。
- **剩余**：Linux/容器实机需要一台 Linux 或 Docker 主机；`console-flows-e2e.mjs` 的三段流程（源创建 → 连接抽屉、平台命名）待迁移；`scripts/` 下 42 个旧脚本仍调 `POST /api/v1/sources`。

## 2026-12-18（B2 续：5 个三入口/流式回环脚本迁到 Provider connections，61 项检查全过）

- **改了什么**（只改测试脚本与 `scripts/README.md`，产品代码未动）：
  - `scripts/integration.mjs`：建源改 `POST /api/v1/provider-connections`（`first_party` + `openai-compatible` + `api_key`），sync 改 `/provider-connections/:id/sync`；SSRF 断言改为「创建接受 URL、调用时拒绝」；「换上游要重填密钥」改为「PATCH 未知字段必须拒绝」。
  - `scripts/anthropic-integration.mjs`：同上建连接，模型统一用 `conv-model@<id>`。
  - `scripts/aggregate-integration.mjs`：建连接指向 `client-relay-v2` 实现（其 descriptor 声明 `streaming_only`），模型用 `mock-model@<id>`。
  - `scripts/request-map-integration.mjs`：建连接指向 `mapped-vendor` 实现（带 `protocol_profile.request_fields` 映射），sync 走连接端点。
  - `scripts/routes-integration.mjs`：两条连接替代两个源；`PUT /sources/:id`（改模型 / 启停）改为 `PATCH /provider-connections/:id {enabled}`；路由别名目标用连接 id。
  - `scripts/README.md`：新增「Migrated entry / streaming set (2026-12-18)」章节，列 5 个脚本的检查数与迁移中确认的当前语义。
- **为什么**：B2 首轮跑这 5 个脚本全部卡在 `POST /api/v1/sources` → `410 LEGACY_SOURCES_RETIRED`（脚本腐坏）。不迁就等于 Anthropic 入口转换、流聚合截断、请求字段映射、显式路由的「独立二进制回环」覆盖全空。
- **证据**（同一份 `D:/gw-target/.../debug/gatewayd.exe`，逐个独立临时 data + loopback fixture）：
  - `integration.mjs` **32** 项、`anthropic-integration.mjs` **5** 项、`aggregate-integration.mjs` **7** 项、`request-map-integration.mjs` **4** 项、`routes-integration.mjs` **13** 项，合计 **61** 项全过，5 个 EXIT=0；`node --check` 全过。
  - 迁移中确认的当前语义（已写入 README，不是回归）：显式形式只认 `model@pc_...`，`alias@pc_...` 报 `MODEL_NOT_FOUND`；路由指向不存在连接是 `400 INVALID_MODEL_ROUTE`（不是 404）；`PATCH` 未知字段是 `422`；连接创建接受任意 http(s) URL，SSRF 在调用时拦截；连接模型清单只能由 sync 写入，`PATCH` 只能切 `enabled` 等字段。
- **剩余**：`scripts/` 下仍有 **42** 个脚本（各平台 adapter / 登录 fixture）引用已退役的 `POST /api/v1/sources`，会在第一个 source 调用处失败；要全部恢复需逐个按连接模型重写。

## 2026-12-18（B2 三入口 + 流式回环；修 `--demo` 重启后演示连接指向死端口）

- **改了什么**：
  - `crates/gatewayd/src/main.rs`：`--demo` 下若 `pc_demo_local` 已存在，也把它 `base_url` 重指到本次 mock 监听地址（`store.update_provider_connection`，`capability_changed=false`、`credential_ref=None`，其它字段不动）。
  - 其余为验证，无其它改动。
- **为什么**：B2 回环时，带既有 data 目录的 `--demo` 实例（18815）三入口全部 502 `upstream_connection_failed`。根因：mock 每次启动绑新临时端口，而种子连接只在 `provider_connection("pc_demo_local")?.is_none()` 时写入 → 旧 data 里的 `pc_demo_local.base_url` 指向上一次的已死端口。
- **证据**（`gatewayd.exe` = `D:/gw-target/.../debug/gatewayd.exe`，12-18 构建）：
  - 4 个现行回环冒烟脚本全过：`tool-usage-integration` 5 项、`response-map-integration` 6 项、`observability-integration` 5 项、`provider-model-check-integration` 6 项。
  - 全新隔离实例（18816，新 data，`--demo`）实时三入口回环 `demo-chat@pc_demo_local`：chat / responses / messages 非流式 → 200 且形状正确（`choices[].message` / `object=response,output[]+output_text` / `content[].text,stop_reason=end_turn`）；三者流式 → 200 SSE，终态标记齐全（`[DONE]` / `response.completed` / `message_stop`）；`/v1/chat/completions` 读首块后 abort → `/api/v1/requests` 记 `status=cancelled,status_code=499,error_code=CLIENT_CANCELLED`，`/requests/{id}/attempts` 可查。
  - 修复后重启 18815（旧 data，修前同脚本 7 个请求全 502）→ 三入口 JSON/SSE 全 200。
  - 门禁：`cargo test -p gatewayd` 2 passed；`clippy -p gatewayd --all-targets -D warnings` 0；`fmt --check` 过。
- **剩余**：
  - 5 个旧回环脚本（`integration.mjs`、`anthropic-integration.mjs`、`aggregate-integration.mjs`、`request-map-integration.mjs`、`routes-integration.mjs`）仍调已退役的 `POST /api/v1/sources`（410 `LEGACY_SOURCES_RETIRED`）→ 脚本腐坏，不是产品回归；未迁到 `/api/v1/provider-connections` 前，Anthropic 转换 / 流聚合截断 / 路由歧义的「回环级」覆盖缺失（Rust 单测仍覆盖一部分）。
  - 真上游凭据未测（demo mock 用量恒 `null`，真实 token 计数只由 tool-usage / response-map 的 fixture 覆盖）。
  - `/api/v1/requests` 行里没有 entry 字段（chat/messages/responses），三入口归属目前只能从 stderr 结构化日志看。

## 2026-12-18（B1 全量门禁：全 workspace 测试 799 绿 + 契约产物漂移修复）

- **改了什么**：
  - `openapi.json` 重新生成：`/api/v1/groups/{name}/plan` 的 5 个查询参数 `session` / `tokens` / `images` / `effort` / `agent` 在 `scripts/openapi.mjs` 已声明但上次生成的 `openapi.json` 漏了（产物与脚本漂移），本次补回（+54 行，无其它差异）。
  - 其余 B1 仅执行验证，未改代码。
- **为什么**：用户问“有完全测试吗”，决定按 B1 全量构建与门禁跑一遍，把“只跑过改动 crate”升级为“全 workspace 真绿”；重生成 OpenAPI 时发现上述漂移。
- **证据**（newpanel `3e373c5` 工作树，MSVC、`CARGO_TARGET_DIR=D:/gw-target`、`NODE_OPTIONS=` 清空、`--offline`）：
  - `cargo test --workspace --no-fail-fast` → **799 passed / 0 failed / 0 ignored**（58 个 test binary；基线 793 + 新增 6：anthropic 3、aggregate 1、packages 2），EXIT=0（5m13s）。
  - `cargo clippy --workspace --all-targets -- -D warnings` → 0 warning，EXIT=0（59s）。
  - `cargo fmt --all -- --check` → EXIT=0。
  - 前端：`tsc --noEmit` 通过；`vitest run` **34 文件 / 269 项绿**；`vite build` 通过（`index-DZCBy_-T.js` 439.94 kB / gzip 142.84 kB）。
  - `node scripts/openapi.mjs` 重生成；`node scripts/contracts.mjs` → PASS 110 API paths / 129 operations。
- **剩余**：B2（三入口 + 流式真/回环验收）、B3（UI 走查补完 + 390 宽）、B4（Linux/容器 + schema 45 备份恢复演练）未做；真上游凭据缺失。

## 2026-12-18（UI 走查修复续：复制分组改应用内输入框 + 插件方式数单复数）

- **改了什么**：
  - `components/Confirm.tsx` 新增 `usePrompt()`：基于 `Modal` 的应用内文本输入框（`prompt-input`/`prompt-ok`/`prompt-cancel`，空值禁用确认，取消或空串 resolve `null`）；`i18n/zh.ts`、`en.ts` 新增 `promptTitle`。
  - `pages/models/ConnectionModelsAndGroups.tsx` 的 `onCopy` 从 `window.prompt` 改为 `prompt.ask(t('groupCopyPrompt'), \`${group.name}-copy\`)`，页面渲染 `{prompt.dialog}`。全仓 `window.confirm`/`window.prompt`/`window.alert` 归零。
  - 插件卡登录方式数：`i18n` 新增 `entityMethodsOne`，`Plugins.tsx` 在 `count === 1` 时用单数（英文「1 method」不再显示「1 methods」）。
- **为什么**：前一条的「剩余」提到复制分组仍用原生 `window.prompt`——原弹窗不可翻译、且自动化驱动下阻塞页面；插件卡英文单复数与「account expired· 1 ...」粘连同源。
- **证据**：`tsc --noEmit` 过；`vitest run` **34 文件 / 269 项全绿**（`modelsAndGroups.test` 的复制用例改为：点 `group-copy-hand` → 断言 `prompt-input` 初值 `hand-copy` → 点 `prompt-ok` → `copyGroup('hand','hand-copy')`）；`vite build` + `cargo build -p gatewayd` 重嵌并重启 18815；Chrome 实测：复制分组弹出应用内「Enter a value / Copy to which group name?」输入框（初值 `steady-copy`）并可取消；插件页 Cline 卡显示「account expired · 1 method」；模板「Use template」后页面自动滚到草稿行（组名/描述/3 成员可见，证明 12-18 首条的滚动修复在实机生效）；未改动分组展开时 Save 按钮为 disabled（dirty 门控实机生效）。
- **剩余**：发现页大卡 `align-items:start` 仅目测（未见拉伸留白）；Activity `title` tooltip 未悬停验证；模型目录在搜索/筛选时仍会一次性展开所有匹配来源。

## 2026-12-18（UI 走查修复：P0 交互/确认闭环 + P1 文案/布局/列表收敛 + P2 tooltip）

- **改了什么**：
  - **确认对话框**：新增 `web-src/src/components/Confirm.tsx`（`useConfirm()` → `ask(message)` Promise + 渲染 `<Modal>` 的 `dialog`，按钮 `confirm-ok`/`confirm-cancel`）；把全站 8 处原生 `window.confirm` 全部替换——`pages/keys/KeyRow.tsx`（轮换/删除）、`pages/Keys.tsx`（关闭一次性密钥弹窗）、`pages/Providers.tsx`（删除连接）、`pages/providers/ConnectionDetail.tsx`（包声明的 usage action 确认）、`pages/models/ConnectionModelsAndGroups.tsx`（删除分组）、`pages/models/RouteAliases.tsx`（删除别名）、`pages/plugins/DiscoverPanel.tsx`（安装目录外包）、`pages/Plugins.tsx`（删除插件）。
  - **用量「立即读取」反馈**：`ConnectionDetail.tsx` 的 `ConnectionUsage` 在无 reader 时不再发空请求，直接提示 `usageNoReader`；有请求但没产出读数时提示 `usageUnavailable`，成功读到才提示 `usageRefreshed`，文案渲染在 `data-testid="usage-refresh-result-<id>"`（`role=status`）。
  - **模板草稿可见性**：`ConnectionModelsAndGroups.tsx` 用 `useEffect` 在 draft 出现后 `scrollIntoView({ block: 'center' })`（不用 rAF——后台/遮挡标签页会被暂停）；`NewGroupRow` 根节点 `data-testid` 从 `group-new` 改为 `group-draft`（原与工具栏「新建组」按钮重名，导致选择器取到错误元素）。
  - **保存按钮门控**：`GroupRow.tsx` `group-save` 增加 `!dirty` 禁用条件。
  - **长成员列表折叠**：`GroupRow.tsx` `MemberList` 超过 12 个成员只渲染前 12 个，`data-testid="group-members-more"` 展开（复用 `planShowAll`/`planShowLess` 文案）。
  - **插件卡文案**：`Plugins.tsx` 登录方式数量前补分隔符（`· {count} methods`），修掉「过期1 种方式」粘连。
  - **发现页大卡留白**：`styles/features.css` `.discover-rec-grid` `align-items: stretch → start`。
  - **统计卡口径**：`providerNeedsLoginStat` 从「需要登录 / Need sign-in」改为「已启用中需登录 / Enabled, need sign-in」。
  - **价目错误码人话化**：`i18n/errors.ts` 增加 `PRICE_FEED_UNREACHABLE/STATUS/UNREADABLE/TOO_LARGE/INVALID` 中英映射。
  - **未知字段提示**：`ActivityTable.tsx` 请求记录的 TTFB/Token 未知单元格加 `title`（`unknownFieldHint`「旧记录没有记录这个字段」）。
  - **i18n**：新增 `confirmTitle`/`confirmOk`/`usageRefreshed`/`unknownFieldHint`（`i18n/zh.ts` + `en.ts`）。
- **为什么**：2026-12-17 用内置浏览器/Chrome 对 18815 预览实例逐项实机走查，确认 9 项问题（原生 confirm 还会把自动化标签页卡死；立即读取点完无反馈；使用模板后草稿渲染在 80 个自动组之后不可见等），用户拍板「全做，按 P0→P1→P2 推进」。
- **证据**：`tsc --noEmit` 通过；`vitest run` **34 文件 / 269 项全绿**（原 264 + 新增 5：keys 取消/确认走应用内弹窗、plugins/pluginsDiscover 弹窗确认、connection 无 reader 反馈与包无读数提示、保存 dirty 门控、成员折叠、模板滚动 `scrollIntoView` 断言）。`vite build` → `web-dist`，`cargo build -p gatewayd` 重嵌前端；在 18815 预览（Chrome）实测：删除测试密钥弹「Please confirm」应用内弹窗确认后删除成功且无卡死；agnes「Read now」显示「This package reports no usage.」；free 组展开仅 12 行 + 「Show all 65」；KPI 显示「Enabled, need sign-in」；插件 Cline 卡「account expired · 1 methods」。模板自动滚动在 Chrome 标签页因点击工具不稳未实机复现，由单测覆盖。
- **剩余**：发现页大卡 `align-items:start`、Activity tooltip 未在 Chrome 内逐项目检（仅代码/单测）；`ConnectionModelsAndGroups` 的「复制分组」仍用原生 `window.prompt`；模型目录搜索/筛选时仍会展开所有匹配来源（未改分页）。

## 2026-12-17（P0：Anthropic 上游流式工具参数分片组装）

- **改了什么**：`PlatformAdapter` 新增带流状态的方法 `read_stream(&self, frame, &mut StreamState)`（默认委托给无状态 `read`）；`StreamState`/`ToolBlock` 记录每个 tool_use 块的厂商 block index、OpenAI tool index、id、name 与已累加的 arguments。Anthropic 适配器实现 `read_stream`：`content_block_start` 开启一个 `ToolBlock` 并发出 `{index, id, type, function:{name, arguments:""}}`；`content_block_delta` 的 `input_json_delta.partial_json` 累加并以 `{index, function:{arguments: fragment}}` 转发；未声明的 block index 直接拒绝（`TOOL_BLOCK_NOT_STARTED`）。三个流式消费点接入：`chat.rs` 主 SSE 循环、`aggregate_stream`/`collect_package_stream`（经 `push_frames` 传状态）、`anthropic_package_response` 工作线程。`aggregate.rs` 的 `absorb_adapter_calls` 对带 `index` 的调用改走 `absorb_calls` 按 index 合并（不带 index 的整调用仍走原来的追加路径）。
- **为什么**：此前 `read` 无状态，`input_json_delta` 被丢弃，流式下客户端只拿到 `content_block_start` 的空 `input`；`HANDOFF-2026-12-15.md` §4 与台账 M3/R5 都把这条列为未完成。
- **证据**：`gateway-relay` 新增 3 个单测（跨帧累加+block index→tool index 映射、未声明 block 拒绝、多 tool 块 index 递增）；`gateway-control` `aggregate` 新增 1 个单测（indexed adapter 增量合并成一个完整 tool_call）。`cargo test -p gateway-relay -p gateway-control`（MSVC 工具链、`CARGO_TARGET_DIR=D:/gw-target`、清空 `NODE_OPTIONS`）全绿；`cargo fmt --check`、`clippy -D warnings` 通过。
- **剩余**：未做真实 Anthropic 上游流式工具调用的回环/真实验收；未覆盖 `content_block_start` 带非空 `input` 的厂商变体（逻辑保留 seeded 分支但无测试）。

## 2026-12-17（P0-2 部分：回滚目标预检）

- **改了什么**：`packages::rollback` 在切换前做两项预检——目标版本若被显式停用（`disabled_at` 有值）返回 `409 PACKAGE_DISABLED`；目标已存 tarball 缺失或 sha256 与记录不符返回 `422 PACKAGE_INTEGRITY_MISMATCH`。预检失败不进入事务，当前活动版本与跟随连接保持不变。
- **为什么**：回滚此前会直接把 `disabled_at` 清空并激活任意已装版本，等于把操作员的显式停用静默撤销；tarball 损坏或被删的记录也会被点到活动位，直到下次加载才暴露。属 `HANDOFF-2026-12-15.md` §4「O1 剩余：回滚目标完整预检」的一部分。
- **证据**：`crates/gateway-control/tests/packages.rs` 新增 `rollback_refuses_an_explicitly_disabled_target`（显式停用 → 回滚 409 且活动版本不变 → 显式 enable 后再回滚 200）；`cargo test -p gateway-control --test packages -- rollback` 3 通过。未单独用损坏 tarball 造负例（代码路径简单，无对应存储写接口）。
- **剩余**：O1 仍待做——显式跟随/固定策略（含固定到当前活动版本，需要连接级策略列与迁移）、启用/回滚的权限差异预览、全部在途撤销。本项只做回滚预检，不改 schema 与 API 形状。

## 2026-12-17（P0-2 续：连接级包版本固定策略 — 显式跟随/固定）

- **改了什么**：迁移 `045_package_pins.sql` 新增 `provider_connection_package_pins(connection_id PK, pinned_at)`（独立表，不改连接行形状、不破坏 37 处结构体字面量）。`Store::set_provider_connection_package_pin` / `provider_connection_package_pinned`；`PATCH /api/v1/provider-connections/:id` 增加 `package_pin: bool`（`true` 把连接钉在当前版本，即使它现在就是活动版本；`false` 恢复跟随）；`switch_package_with_followers` 的跟随选择加 `AND id NOT IN (SELECT connection_id FROM provider_connection_package_pins)`；OpenAPI `ProviderConnectionPatch` 加该字段并改描述（原「package pin immutable」过时），`openapi.json` 重新生成。
- **为什么**：此前连接只能隐式跟随「上一个活动版本」，无法把连接固定在当前活动版本上；配置了一个跟随连接就无法让它停在一个已验证版本。属 `HANDOFF-2026-12-15.md` §4「O1 剩余：显式跟随/固定策略（含固定到当前活动版本）」。
- **证据**：`crates/gateway-control/tests/packages.rs` 新增 `a_pinned_package_connection_does_not_follow_a_version_switch`（两条 1.0.0 跟随连接，pin A 后启用 2.0.0 → `migrated_connections=1`，A 仍在 1.0.0、B 到 2.0.0；unpin A 后 pin 状态为 false）。`node scripts/openapi.mjs` 重写 `openapi.json`；`node scripts/contracts.mjs` 通过（110 路径/129 操作）。`cargo test -p gateway-storage -p gateway-control` 全绿（含迁移 45 后 storage 的 `SCHEMA_VERSION` 断言）。
- **剩余**：O1 仍未收口——权限差异预览、全部在途撤销；连接的读接口还不返回 pin 状态（仅 PATCH 可写，`provider_connection_package_pinned` 供查询）；备份脚本 `Get-RequiredSchemaVersion` 已同步 45，但未做 schema 45 的 backup→verify→restore 实机演练；前端无 pin 控件。

## 2026-12-12（O1 部分：原包连接的空目录文案不再要求手填模型）

- **改了什么**：连接模型抽屉在目录为空且该连接运行已安装原包时，改为说明「模型清单由原包提供，请同步；升级后旧清单会撤下直到重新同步」，不再显示「请手动添加模型 ID」——原包连接本来没有手填模型的入口。中英文案成对新增。
- **为什么**：上一条改动让升级后的跟随连接目录归零；旧文案把这种情况指向一个做不到的操作。
- **证据**：`providerConnections` 组件测试新增一例，断言原包空目录显示新文案且不出现手填提示（**21 项**通过）；前端全量 **264 项 / 34 文件**、typecheck 与生产构建通过。构建产物已重嵌入网关，重建后的二进制复跑四套回环冒烟：工具/用量 **5**、模型检测 **6**、响应映射 **6**、可观测性 **5** 项通过。日志：`D:/gateway-rust-verify-aab46a7ffc/o3-final-smoke.log`。
- **剩余**：该文案只有组件测试与构建证据，没有为「原包空目录」专门做一次真实浏览器实操（需要先安装一个真实原包才能造出该状态）。Rust 侧本轮未改动，沿用 793 项检查点。

---

## 2026-12-12（O3 部分：三入口工具透传与用量记账回环验收）

- **改了什么**：新增 `scripts/tool-usage-integration.mjs`。回环上游对同一问题返回一个 `tool_calls` 回答和固定用量，脚本分别经 Chat、Messages、Responses 调用，断言三个入口都能把工具调用送到客户端、用量按上游上报记账，且网关不自行执行或补发工具调用。产品代码未改。
- **为什么**：台账把「跨入口工具与记账」列为未收口项；此前只有各入口的单元转换测试，没有一次真实二进制 + 真实出站的三入口对照。
- **证据**：新二进制上 **5 项通过**。Chat 原样保留 `tool_calls`（id／name／arguments）与 `finish_reason: tool_calls`；Messages 产出 `tool_use` 块并把参数解析成 `{city:"Paris"}`，`stop_reason: tool_use`；Responses 产出 `function_call` 项（call_id／name／arguments）。三条请求记录均为成功，用量 11／5／16 与上游一致，各只有一次出站尝试；上游恰好收到 3 次请求，证明没有工具执行后的第二次调用。stderr 不含夹具凭据与正文。同一二进制另跑模型检测 **6**、响应映射 **6**、可观测性 **5** 项通过。日志：`D:/gateway-rust-verify-aab46a7ffc/catalogue-invalidate-smoke.log`。
- **剩余**：只覆盖非流式回答。Anthropic 上游的**流式**工具参数分片仍未组装（`input_json_delta` 需要跨帧状态），流式下客户端拿到的是 `content_block_start` 里的空 `input`；需要完整参数时应使用非流式。该限制仍写在适配器注释与台账 R5，未在本轮改动。

---

## 2026-12-12（M1／O1 部分：包版本切换时撤下旧目录与协议类型）

- **改了什么**：启用或回滚把跟随连接改绑到新版本时，同一事务内删除这些连接的模型目录与逐模型协议类型；连接版本、摘要、执行指纹和修订号照旧提交。固定在其他版本的连接不受影响。操作员需要重新同步才能看到新版本的目标。
- **为什么**：目录和协议类型是上一个版本的代码产出的。保留它们等于把没人对新版本同步过的目标当作可用，正是 O1 要求「目录失效跟着执行指纹」要禁止的。
- **证据**：存储回归 `package_switch_rolls_back_slot_and_followers_together` 现在先给两条连接写入模型和协议，再断言跟随连接的目录与协议被清空、固定版本连接的目录与协议原样保留；既有启停/回滚 HTTP 测试仍通过。隔离目录全量门禁：Rust 工作区 **58 目标 / 793 通过 / 0 失败 / 0 忽略**，严格 Clippy 与新二进制构建退出 0；该二进制复跑模型检测 **6**、响应映射 **6**、三入口可观测性 **5** 项通过。日志：`D:/gateway-rust-verify-aab46a7ffc/catalogue-invalidate-verify2.log`、`catalogue-invalidate-smoke.log`。
- **剩余**：界面尚未为「升级后目录已撤下」给出专门的提示，操作员看到的是模型数归零；同修订并发同步的完成顺序、权限差异预览、显式跟随/固定策略与在途撤销仍未收口。

---

## 2026-12-12（M3／O3 部分：Responses 不把半截流报告为完成）

- **改了什么**：Responses 事件转换要求上游有 `[DONE]`，或有非空 `finish_reason` 且正常结束；缺少终止信号、帧格式错误或读取失败时发 `response.failed`，不发 `response.completed`。
- **为什么**：之前转换器只要发出过正文，就可能在读取异常或无终止信号时发完成事件。
- **证据**：隔离 MSVC `responses` **9/9**，含新回环截断用例，验证已收到正文后只报失败、请求记录为 `STREAM_TRUNCATED` 且上游仅收到一次请求。`build.ps1 -Task verify` 在本机 C 盘写满（`ENOSPC`）时停在前端测试阶段，因此改用隔离目录分项复验同一工作树：Rust 工作区 `--no-fail-fast` **58 目标 / 793 通过 / 0 失败 / 0 忽略**（构建目录与临时目录在 D 盘，并把 `HOME`/`USERPROFILE` 指向同一临时目录，以避开既有 `path_outside_home` 路径保护），严格 Clippy 与新二进制构建退出 0，前端 typecheck / **263 项** / 生产构建通过，契约 **110 路径／129 操作**。用该二进制复跑模型检测 **6**、响应映射 **6**、三入口可观测性 **5** 项。日志：`D:/gateway-rust-verify-aab46a7ffc/m0-final-rust-isolated-home.log`、`m0-responses-isolated.log`、`m0-responses-isolated-smoke.log`。
- **剩余**：分项复验覆盖了 `verify` 的同一组检查，但不是一次 `build.ps1 -Task verify` 的原子退出码；C 盘仅余数十 MB，后续完整门禁需先释放空间或改用 `-TargetDir` 与 D 盘临时目录。跨入口的工具参数与用量完整矩阵仍未验收。

---

## 2026-12-12（M3／O3 部分：原包 OpenAI 流不再把截断算成功）

- **改了什么**：原包 OpenAI SSE 路径只转发已解码的完整帧；没有 `[DONE]` 或有效 `finish_reason` 的 EOF 返回 `STREAM_TRUNCATED`，不记完成、不重放。按字段保留已报告的用量；正常收尾仍等待宿主处理凭据写回。
- **为什么**：以前只要宿主通道结束且下游未断开，就把半截回答记为成功。
- **证据**：`plugin_hooks` 的正常流和截断流均用真实宿主及回环上游；夹具等待客户端读到首帧才放行后续帧。截断用例收到正文后再收到 `STREAM_TRUNCATED`，没有 `[DONE]`，请求记录为失败且只有一次出站尝试；正常流与流结束凭据轮换回归仍通过。该检查点 Windows `verify` 退出 0：Rust **792/0/0**、前端 **263**、严格 Clippy、生产构建、契约 **110 路径／129 操作**；同一二进制的模型检测 **6 项**、映射 **6 项**、可观测性 **5 项**通过（其后新增的 Responses 截断改动见上一条）。日志：`D:/gateway-rust-verify-aab46a7ffc/m0-final-verify.log`、`m0-final-smoke.log`。
- **剩余**：本项只关闭原包 OpenAI 流转发的截断错误；不等于 Anthropic 原生流、Responses 自身事件终态、工具参数、取消和用量的全矩阵验收。

---

## 2026-12-12（M5 部分：三入口请求日志关联）

- **改了什么**：Responses 的 JSON 和 SSE 成功回复保留共享执行器签发的 `X-Gateway-Request-Id`；OpenAPI 记录该头。可观测性冒烟从 Chat 扩至 Chat、Messages、Responses。
- **为什么**：Responses 转换会丢失请求编号，客户端无法据此定位日志；只验 Chat 无法证明另外两条入口的关联行为。
- **证据**：隔离最终二进制的三入口 200／429／404 各恰有一条同 ID 的结构化日志；六次真实回环出站、三次未选中模型零出站，指标请求数 +6、失败 +3。日志与指标不含这次的夹具凭据和正文。Responses 流式测试另核对响应头 ID 存在于请求历史。`verify` 退出 0，Rust **791/0/0**、前端 **263**、严格 Clippy、生产构建通过；独立契约复核 **110 路径／129 操作**。日志：`D:/gateway-rust-verify-aab46a7ffc/m5-three-entry-verify.log`、`m5-three-entry-smoke.log`。
- **剩余**：三入口非流式夹具通过，不等于全部流式、取消、原包失败或分布式追踪验收。本机未发现 Docker，WSL 列表命令退出 1，未做 Linux 实机验收。

---

## 2026-12-12（M3／O3 部分：目录与协议类型同事务提交）

- **改了什么**：连接同步在同一个 SQLite 事务中写模型目录、逐模型协议类型、成功状态及清单补全的地址。提交前核对连接修订；连接已改动时返回 `409 CONNECTION_CATALOGUE_STALE`，不写入旧结果。失败诊断也只写未改变的连接。同步提示中英同步更新。
- **为什么**：原先目录和协议类型分别提交，第二次写入失败会让新模型配上旧协议；同步过程中连接被替换或禁用，晚到结果也可能覆盖新状态。
- **证据**：存储故障注入证明协议写入失败时旧目录、旧协议和连接信息均保留。新二进制回环测试先暂停目录响应，再禁用连接后释放响应，实收 `409`，旧目录及禁用状态不变；模型检测冒烟 **6 项**、M3 映射 **6 项**、M5 **5 项**通过。Windows `verify` 退出 0：Rust **791/0/0**、前端 **263**、格式、严格 Clippy、生产构建、契约 **110 路径／129 操作**。日志：`D:/gateway-rust-verify-aab46a7ffc/catalogue-atomic-verify.log`、`catalogue-atomic-smoke.log`。
- **剩余**：未验迟到同步提示的浏览器路径；未覆盖同修订并发同步的完成顺序、包版本切换后旧目录下架，也不等于完成跨入口流终态、工具与记账验收。

---

## 2026-12-12（M0：Provider 单模型可用性检测）

- **改了什么**：在连接模型行增加按需检测及三态结果，后端仅接受模型 ID，复用该连接的 Chat 执行路径，不走别名或分组降级。检测保留请求与尝试记录，不改连接健康或目录；显式目标的模型名可包含 `group/` 前缀。
- **为什么**：目录同步只能证明模型被列出；旧 Sources 的检测入口已退役，新流程此前没有模型检测动作。
- **证据**：最终二进制的 `provider-model-check-integration.mjs` **5 项通过**：同步只发目录 GET；有效文本、拒绝、空白分别判可用、失败、未确认；上游独立校验实际模型、Bearer 和短请求；无权限／未知／禁用请求零出站，目录及连接状态不变。1280 中文与 390 英文真实控制台实操并截图（[桌面](C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_4a229495c4a749d9a529ef59ad5477f2-tool-result-e667872e-8c17-475c-841f-3e1d807fc42e.png)／[手机](C:/Users/liang.zhao/.zcode/cli/artifacts/sess_6144bf7a-bef8-4866-b604-f6c6d2b04082/call_03ca30ab39f74545b31c6220b273cc61-tool-result-7c528f36-9773-4ea5-9cdb-640c4429a582.png)），390 视口和抽屉内容宽均为 390；截图已生成，当前模型仅能核验 DOM 与宽度。Windows `verify` 退出 0：Rust 789 项、前端 263 项、严格 Clippy、生产构建、契约 110 路径／129 操作。日志：`D:/gateway-rust-verify-aab46a7ffc/m0-provider-model-check.log`、`m0-m1-final.log`。
- **剩余**：只验证按需短文本及第一方回环机制；未验真实平台、各类原包或长上下文，不恢复旧批量验证。未替换运行实例、未读用户数据库。

## 2026-12-12（M1 部分：包版本与跟随连接原子切换）

- **改了什么**：启用和回滚在同一个 SQLite 事务中变更活动版本与匹配旧版本、旧摘要的连接，连同新版本摘要、指纹和修订号一起提交；回滚要求指定的旧版本仍处于活动状态，已切到目标则返回幂等结果。宿主通知在提交之后。新启用候选先核对已存包摘要；依赖安装失败返回 `PACKAGE_DEPENDENCIES_NOT_READY`，不激活候选也不回显 npm 原始输出。
- **为什么**：此前先提交活动版本，再逐连接改绑，失败可能留下部分连接和活动版本不一致。
- **证据**：`package_switch_rolls_back_slot_and_followers_together` 注入改绑失败，证明活动位和连接修订均回滚；另验证陈旧前提、重复操作和固定到其他版本的连接。`failed_dependency_install_leaves_current_version_active` 证明依赖安装器不可启动时，候选不激活、旧活动版本保留；HTTP 版本启停／回滚和计时宿主回归通过。最终 `verify` 退出 0：Rust 790 项、前端 263 项、严格 Clippy、生产构建、契约 110 路径／129 操作；日志 `D:/gateway-rust-verify-aab46a7ffc/m1-dependency-final.log`。未在浏览器复测包回滚冲突。
- **剩余**：当前以匹配原活动版本和摘要认定跟随者，不能表达固定到当前活动版本；回滚完整预检、统一就绪、权限差异、旧目录与验证失效、宿主在途撤销未收口。

---

## 2026-12-12（M3：非流式 JSON 声明式响应映射）

- **改了什么**：第一方 OpenAI-compatible 描述符可声明 `protocol_profile.response_fields`，用受限 JSON Pointer 读取选项、正文、结束原因和可选用量，先识别标准错误封装，再生成并校验标准完成响应。Chat、Messages 和 Responses 共用此映射，按各自协议输出；未映射时保持现有行为。映射参与描述符执行指纹；同步 OpenAPI 生成器和配置说明。
- **为什么**：请求字段改名不能从非标准响应中提取正文与用量。固定目标字段、严格类型检查和缺失值规则避免把异常响应包装成成功，或凭空补零。
- **证据**：`node scripts/response-map-integration.mjs <新 gatewayd.exe>` **6 项通过**。回环上游独立确认 11 次请求的路径、Bearer、模型、消息与流式标记；三个客户端入口均收到映射正文和用量，Chat 收到映射结束原因，Messages 收到等价 `max_tokens`，请求记录中的计数与返回一致。坏路径拒绝加载，错误或畸形响应不映射为成功；同样的非标准 JSON 在无映射连接被拒，标准 JSON 原字节和已声明支持的原生 SSE 不变。M5 冒烟复测 **5 项通过**。隔离 Windows MSVC `verify` 退出 0：Rust **788 通过／0 失败／0 忽略**，格式、严格 Clippy、前端类型检查／**262 项**／生产构建、OpenAPI **109 路径／128 操作（31 正／97 负）**通过。日志：`D:/gateway-rust-verify-aab46a7ffc/m3-response-map.log`、`m3-m5-regression.log`、`m3-verify.log`。
- **剩余**：范围是非流式文本成功响应，不含 SSE 字段、工具字段、自定义错误映射或 Magpie 原包响应；不替代 O3 其它跨入口语义验收。本轮未改界面，未验证真实上游，未操作用户运行实例或数据库。

---

## 2026-12-12（M5：Provider 指标与结构化请求日志端到端验收）

- **改了什么**：`scripts/observability-integration.mjs` 改用 Provider 连接 API、独立网关进程、临时库和回环假上游。移除普通转发路径向 stderr 输出上游正文的调试日志；Chat／Responses 已由请求日志记录的错误不再重复记录为入口拒绝。
- **为什么**：旧脚本使用已退役的 Sources API 和指标名。新脚本首轮实测还发现回环上游拒绝正文进入调试日志，且一次上游 429 对应两条同 ID 的结构化记录。
- **证据**：在 D 盘隔离构建的新二进制上，冒烟脚本 **5 项通过，退出 0**。未鉴权和仅用客户端 Key 均不能读取管理指标；上游收到两次预期转发（200、429），未配置模型返回 404 且不上游。连接与启用数各 +1、已记录请求 +2、失败 +1；模型在途归零、峰值为 1。三种响应各对应一条同请求 ID 的 JSON 日志；stderr 和指标不含本次夹具凭据、请求及响应正文或上游拒绝信息。Rust 工作区 **783 通过、0 失败、0 忽略**，严格 Clippy、Rust 格式及契约 **109 路径／128 操作**通过。日志：`D:/gateway-rust-verify-aab46a7ffc/m5-observability.log`、`m5-rust-gate.log`。
- **剩余**：只证明隔离环境下所测 Chat 路径及指标，不等于分布式追踪、所有日志路径或整体 M0–M7 交付。未改界面、未访问真实上游，原网关 PID、启动时间和路径未变。

---

## 2026-12-12（M6：Windows schema 44 备份、校验、恢复及调用验收）

- **改了什么**：未改产品代码。在 D 盘全新临时目录初始化 schema 44 测试库，通过 API 建立启用的本地连接、客户端 Key 及绑定该 Key 的手动路由组。使用与仓库 SHA-256 一致的 `backup.ps1` 副本和显式路径执行 `backup -NoArchive` → `verify` → `restore`，恢复目标为另一个空目录。
- **为什么**：完整性检查只证明备份可读；恢复后还要实际证明原客户端 Key 仍有效、路由仍可用、Vault 凭据能解密并用于出站。
- **证据**：三步退出码均为 0；源库、备份和恢复库均为 schema 44，`integrity_check: ok`。恢复实例未重建连接或签发新 Key：用原 Key 在 `/v1/models` 找到手动组，再经 `/v1/chat/completions` 得到 HTTP 200 `restore-ok`。独立回环假上游分别验证了备份前及恢复后的 Bearer 和实际模型，恰好收到两次合规请求。恢复库沿用原有 1 条请求记录，调用后增至 2 条，源库仍为 1 条。原运行实例 PID 94348、启动时间和路径未变，未读取用户数据库；本轮测试数据和凭据已清理。
- **剩余**：本次验收的是同机器同账户 Windows DPAPI 与目录备份（不含 ZIP），不代表 Linux／容器、跨账户迁移或真实上游已经验收。未改界面，不涉及浏览器验收。

---

## 2026-12-12（独立目录补验：完整 Rust 工作区通过）

- **改了什么**：不改产品代码。用 D 盘独立 Cargo 目标目录新建 `gateway-provider-host.exe`，再跑工作区测试与严格 Clippy；未停止或替换原有网关实例。
- **为什么**：共享构建目录中的宿主 EXE 正在被使用，Windows 文件锁阻止了上一轮的完整门禁。
- **证据**：`D:/gateway-rust-verify-aab46a7ffc/verified-run.log`：`cargo test --workspace --no-fail-fast` **783 通过、0 失败、0 忽略**，含普通响应及 SSE 两条原包凭据轮换回归；`cargo clippy --workspace --all-targets -- -D warnings` 通过，两项退出码均为 0。Rust 格式与 OpenAPI 契约（109 路径／128 操作）亦通过。首轮因将 `TEMP` 放在用户主目录外触发路径保护；保留独立构建目录、恢复默认 `TEMP` 后完整复跑通过，未改断言或保护规则。最终复跑前后的原网关 PID、启动时间和路径相同，复跑开始时的 42 个网关及宿主进程均仍在。
- **剩余**：这次只补 Windows Rust 门禁，不是 Linux／容器实机、真实平台授权或整体产品验收。

---

## 2026-12-12（O2 部分：原包轮换写回与重启验证）

- **改了什么**：原包对话的 `client.auth.set` 将新凭据合并进后续请求读取的 `package_auth`，同步更新网关的访问凭据、刷新字段和过期时间。保留未更新的包字段及 metadata 项。写回对比当前 Vault 密文与发起请求时的密文，不覆盖此后重新导入或已经轮换的凭据。SSE 宿主在读取完响应体时取最新的 `auth.set`，在关闭帧通道前完成写回。
- **为什么**：之前只写顶层 token，原包仍从旧 `package_auth` 取值；流式路径还可能在异步写回前结束。
- **证据**：使用新构建的 Windows 宿主，`plugin_hooks` **21 项**、`package_wire` **2 项**通过；存储测试覆盖当前快照可写／旧快照不可写。三个受影响 crate 的严格 Clippy、Rust 格式检查与契约 **109 路径／128 操作**通过。用新构建的独立 `gatewayd` 和回环假上游分别跑 JSON 与 SSE：上游实收旧凭据 → 紧接着实收新凭据 → 停止并以同一临时 SQLite、Vault 重启进程后实收新凭据；两次 PID 不同，脚本退出 0。只记录代次，不输出密钥。
- **剩余**：全工作区测试在链接正在使用的宿主 EXE 时被 Windows 文件锁阻止，未停用户实例；上述结果不算全工作区通过。未改界面、未调用真实平台。此批覆盖原包对话的写回；目录/用量等钩子、所有续期写入点的代次统一，以及其它入口流式结束语义不在此次验收范围。

---

## 2026-12-12（O2 部分：三入口指定账号，不隐式换号）

- **改了什么**：Chat、Messages 和 Responses 共用 `X-Magpie-Account`／`X-Gateway-Account` 解析，冲突、重复或格式错误时拒绝。指定账号必须在显式目标、别名、路由组或裸模型的候选中唯一匹配；不向其他连接注入凭据，也不降级到其他账号。普通连接遇上游 401 时只续期本次尝试使用的账号，不重新按连接 ID 读取可能已变化的绑定。同步 OpenAPI 和 README。
- **为什么**：旧逻辑只识别网关私有头，且在选路后尝试替换插件连接的账号；遇到同平台多连接时，指定账号不是可靠的路由约束。
- **证据**：本地 `magpie_accounts` 回归以同平台 A／B、独立回环上游和凭据校验覆盖三个入口。指定 A 时仅 A 收请求；A 停用或返回 429／503 时 B 的调用数为 0；不带账号头的对照请求可由 B 成功处理。另测双头、显式目标冲突、清单中的直连 Key 和免凭据连接。`plugin_hooks` 验证旧头也不能替换显式插件连接的凭据。MSVC 工作区 **781 项**、严格 Clippy、OpenAPI 契约 **109 路径／128 操作**通过。
- **剩余**：本次是请求 API 行为，没有界面改动，未复跑浏览器；未调用真实平台或替换用户实例。O2 的 Vault 凭据代次统一及显式换绑确认仍待处理，整体交付门禁未关闭。

---

## 2026-12-12（O2 部分：登录只绑定发起授权的连接）

- **改了什么**：平台登录、插件 OAuth 和插件 API Key 从连接卡发起时携带 `connection_id`。发起时校验 Provider 与实现（插件含名称、版本、摘要），在服务端登录流程中保存连接 ID 和修订号；完成时以参数绑定的条件更新只写这一行。未指定连接或目标已变更时，账号可保存，但不会自动绑定。同步与界面提示只使用目标连接的绑定结果；新建连接使用授权返回的账号 ID 明确绑定。
- **为什么**：原逻辑按 `provider_id` 批量改绑，可能覆盖同平台另一站点或另一账号连接。
- **证据**：本地 `loopback_login` 和 `plugin_hooks` 走完整回调／轮询，验证同平台另一连接的账号引用与修订不变；回环用例另测目标编辑后迟到的回调，以及未指定连接。MSVC Rust 工作区 **775 项**、严格 Clippy、前端 **260 项／34 文件**、生产构建与契约 **109 路径／128 操作**通过。1280 中文浏览器使用本地假 API，确认 A 卡发出 `pc_a`，授权后 A 显示新账号，B 仍显示原账号；该证据只验证前端，实际绑定由 Rust 集成测试验证。
- **剩余**：本次未改独立的通用／预设 OAuth 接口、凭据轮换或请求时的 Magpie pin，未调用真实平台，未替换运行实例；窄屏／英文端到端实操未复验。

---

## 2026-12-12（O1 部分：显式停用插件版本后停止选路与执行）

- **改了什么**：显式停用与「不再是默认版本」分开。`execution_package` 拒绝已停用版本；连接选路、客户端模型发布、目录同步、包续期／用量／签到和授权继续操作接入相应检查。停用会停止 Provider 计时器和已登记的策略宿主；不改绑连接、不删除管理端目录。新增 `PACKAGE_DISABLED` 双语提示和 OpenAPI 409 说明。
- **为什么**：原先切换了插件开关，按名称和版本寻找包的执行路径仍可能接受它。旧版本如果只是让出默认位置，其独立连接绑定不应被误伤。
- **证据**：离线 MSVC 工作区测试 **775 项通过**，Clippy `--all-targets -- -D warnings` 通过；前端 **256/34 文件**、生产构建、契约 **109 路径／128 操作**通过。`package_wire` 回归覆盖非默认旧版本仍发布、显式停用后撤下目标及其单成员路由组、管理端目录保留、调用和管理操作拒绝。新构建的隔离 Windows 网关实测 Chat／Messages／Responses 均返回 `409 PACKAGE_DISABLED`。浏览器 1280px 中文走了「插件关闭 → 接入连接 → 同步模型」，实际显示停用原因且旧模型仍可查看；截图见本轮会话产物。
- **剩余**：只验证了本次局部准入和界面，不是 O1 或 M0–M7 全部验收。完整在途撤销、升降级事务、就绪判定、O2 账号归属与 pin、Linux 发布及真实授权仍各有独立门槛。本轮未调用真实上游，未切换用户的网关实例。

---

## 2026-12-12（UI-4：概览模型汇总与长模型目录分页）

- **改了什么**：概览复用连接摘要，一次读取模型计数，仍只计入已启用且批准 `models` 能力的连接；摘要缺行显示「—」，不把未知当成 0。模型目录和接入连接的模型抽屉共用 `ModelPages`，每页最多渲染 40 条；搜索先匹配完整目录再分页，修改搜索回到首屏。抽屉看不到计数时显示「未知」，目录读取失败可以就地重试。
- **为什么**：概览原先为了显示一个数字逐连接请求完整目录；长目录展开时一次挂载全部模型，抽屉的滚动限高也不会减少 DOM 行数。
- **证据**：全量前端测试 **256/256（34 文件）**、`npm --prefix gateway-next-recovery/web-src run build`、`node gateway-next-recovery/scripts/contracts.mjs`（**109 路径 / 128 操作**）均通过。用最新前端构建和本地只读假 API 提供 82 条模型进行浏览器实操：概览显示 82，首屏记录 1 次摘要与 0 次逐连接模型请求；1280px 中文模型目录每页 40 条，翻到 41–80 后搜索仍能找到末页模型；390px 英文连接抽屉同样可翻页并搜到末页项。截图见本轮会话浏览器产物。
- **剩余**：`build.ps1 -Task verify` 被当前 PowerShell 执行策略拒绝，外层退出码不代表门禁通过；未重跑完整 Rust 门禁、未打包新版网关二进制。浏览器只证明本次前端行为，非完整主题、满数据矩阵或真实上游验收；未改产品 API、路由、账号或数据库。

---

## 2026-12-12（阶段 5 收尾：manual 组、一轮规则、会话保持、账号/Key 绑定）

- **改了什么**：
  1. 迁移 `044_group_manual_rules.sql`（加法）：`route_groups` 加 `picked_source_id`/`picked_model`/`affinity`；新增 `route_group_accounts`、`route_group_keys`、`route_group_rules` + `route_group_rule_targets`、`group_affinity`，以及组删除时的清理触发器。`scripts/backup.ps1` 同步到 44。
  2. **manual 组**：`strategy=manual` 时请求只交给 `picked` 指定的成员，不切换；保存必须给出属于本组的固定成员（`GROUP_PICKED_REQUIRED` / `GROUP_PICKED_MISSING`）。`free` 是自动收集组，拒绝 manual（成员会被采集改写）。UI 在移除成员时自动改选/清空。
  3. **一轮规则**：最多 8 条，条件 AND——轮长 ≥ N（约 4 字符/token 估算）、带图片、推理强度（`on` 或 ≥ level）、Agent 名单；命中规则把目标按规则顺序排到最前，再按组策略排其余，冷却成员不会被规则提到最前。规则目标必须是本组成员；没有条件的规则拒绝（`GROUP_RULE_NO_CONDITION`），非法目标/强度拒绝（`INVALID_GROUP_RULE`）。手动组保留规则但不使用。
  4. **会话保持**：`off`（默认）/`session`/`strict`。会话键依次取 `X-Gateway-Session`、`X-Magpie-Session`、`X-Conversation-ID`、`X-Claude-Code-Session-Id`，都没有则用「密钥 + 开场用户消息」的哈希；持有 12 小时。`session` 在原成员冷却/不可用时重新选路，`strict` 直接 409 `GROUP_AFFINITY_STRICT`；计划预览可带 `session` 读取持有，不写入。
  5. **账号范围**：非空时只允许名单内的连接服务本组（对模式/嵌套展开后的成员同样生效）；成员全不在名单内返回 `GROUP_ACCOUNTS_NONE`；保存校验连接存在（`INVALID_GROUP_ACCOUNT`）。
  6. **Key 绑定**：非空时调用必须来自名单内的访问密钥（403 `GROUP_KEY_DENIED`，上游零请求），`/v1/models` 对其它密钥隐藏该组；管理员/无密钥调用不受限；删除密钥自动从组里解绑；分享/导入不携带账号与 Key（本机凭据），复制携带。
  7. **分享/导入/复制**：`picked`、`affinity`、`rules` 按 provider/model 往返；导入时目标解析不到的规则计入 `missing_rules` 并丢掉；复制是完整本地副本。
  8. **UI**：策略下拉加「手动」；新增固定成员、会话保持、账号范围（可搜索）、访问密钥名单、规则编辑器（条件 + 目标 chips）；组头显示固定成员、会话保持、账号/Key/规则计数。中英文案、错误码解释与 OpenAPI（含 plan 预览查询参数）同步。
- **为什么**：参考项目这些能力对应真实需求——两个订阅账号不能互相花钱（账号范围）、长短轮/带图/不同 Agent 用不同模型（规则）、轮转不该每轮丢掉提示缓存（会话保持）、一个组只给某些密钥用（Key 绑定）。
- **证据**：Rust 新增 `group_controls` 5 条集成测试（本地 mock 上游）：manual 只走固定成员、缺固定成员/固定成员不在组内分别拒绝；规则按 tokens/images/effort/agent 及组合排序，空条件与非成员目标拒绝；账号范围收窄到一条连接、全不在范围返回 `GROUP_ACCOUNTS_NONE`；Key 绑定对其它密钥 403 且零上游请求、`/v1/models` 不可见、删除密钥后解绑并放行；`rotate` 组同一会话两次调用落在同一成员、新会话轮到另一成员、`strict` 在原成员停用后返回 `GROUP_AFFINITY_STRICT`；预览读取持有不写入。前端新增 1 条测试覆盖手动/会话保持/账号/Key/规则的保存 payload。真实浏览器：创建 `ctl-group`（两个成员），设为手动并固定第二个、会话保持 `session`、勾选两个账号与一个访问密钥、加一条「轮长 ≥ 100 → 第二个成员」的规则并保存；组头显示固定成员与计数，计划只含固定成员；改成按顺序后用带 `tokens` 的预览确认规则把目标排到最前；1440/390、zh/en 无横向溢出；测试组已删除，访问密钥未新建。
- **校验**：`verify` 全绿（Rust **774/0**、前端 **253/34 文件**、契约 **109/128**，`build_exit=0`）。
- **剩余**：分类器组/意图路由（需要真实分类模型证据）、规则的时间窗/文件夹/暂停形态、成员级 `#account` 固定，仍默认不做。会话持有是 12 小时的本地表，存在 SQLite，重启不丢，但不跨网关同步。

---

## 2026-12-11（嵌套组：组里放组，8 层上限与防环）

- **改了什么**：
  1. 迁移 `043_group_nested.sql` 新增 `route_group_nested(group_name, position, nested, weight)` + 反向索引 + 删除触发器，不改已执行迁移。`RouteGroup` 增加 `nested`，列表、计划、复制、导出、导入都带上它。
  2. **选路时展开**：外层自己的成员 → 模式匹配 → 内层组，内层组按同样规则递归展开；每个组自己的暂停成员与关闭状态都生效（内层暂停的成员不会因为被外层引用就复活，关闭的内层组不贡献任何成员）；跨层重复的 `(连接, 模型)` 只出现一次。`weighted` 下内层引用的 `weight` 按倍数放大它带来的成员（上限 1000）。
  3. **保存校验**：目标组必须存在、不能是自己、不能形成环（沿现有 nested 图能回到本组即拒绝，`GROUP_NESTING_CYCLE`）、链深超过 8 层拒绝（`GROUP_NESTING_TOO_DEEP`）、目标不存在 `GROUP_NESTED_MISSING`。省略 `nested` 保留已存引用，空数组才清空，控制台的成员保存与 `free` 自动收集不会误删引用。
  4. **分享/复制/导入**：分享文档新增 `patterns` 与 `nested`；内层组按**组名**往返，不内联它的成员；导入时解析本机已有组，缺失的进 `missing_groups`；复制连同模式与嵌套一起复制；删除组会清掉其它组指向它的引用，不留悬空名字。
  5. **`/v1/models` 广告改用展开后的形状**：只有嵌套组或只有模式的组只要当前可达就会出现在模型列表；内层关闭导致不可达时不再广告。这同时修掉了「只含模式成员的组从不被广告」的旧缺口。
  6. **UI**：「组中组」区（下拉只列不会成环或超 8 层的组、加入/移除、weighted 权重），组头显示内层组数；`nested` 进入类型、API 与 OpenAPI；三个错误码有中英文解释。
- **为什么**：参考项目的组可以把另一个组当成员（最多 8 层）。只能复制成员时，内层组一改外层就过时；按名引用让「免费池」「某地区组」这类子组合只维护一份。
- **证据**：Rust `route_groups` 35 条测试：展开顺序 `m-c → m-a`、内层暂停的 `m-b` 不出现、内层关闭后只剩 `m-c`；自含/互含/缺组分别返回对应 400 且未落库；`d0…d8` 八层链可计划、再套一层 `GROUP_NESTING_TOO_DEEP`；分享只带组名、导入解析 1 个内层组、缺失组进 `missing_groups`；复制保留模式与嵌套、删除内层后两个外层引用清空；`/v1/models` 广告 `group/outer` 与 `group/inner`，内层关闭后两者都消失。前端测试：选择器排除会成环的候选、加入/移除后保存 payload 正确。真实浏览器：创建 `nest-inner`/`nest-outer`，外层计划展开内层成员、组头显示「1 个内层组」，内层选择器不含 `nest-outer`；1440/390、zh/en 均无横向溢出；测试组已删除，路由组回到 `auto`/`free`。
- **校验**：`verify` 全绿（Rust **769/0**、前端 **252/34 文件**、契约 **109/128**，`build_exit=0`）。
- **剩余**：阶段 5 仍未做：manual 组（固定成员）、规则（轮长/图片/推理强度/Agent）、会话保持、组级账号/Key 绑定。嵌套展开是请求期计算；没有缓存，因为组数量小且内层成员随时可能变。

---

## 2026-12-11（通配符模式成员：以后上架的模型自动进组）

- **改了什么**：
  1. 组成员除精确的 `(连接, 模型)` 外，新增**模式成员** `<provider>/<model glob>`，可加 `free:` 前缀只匹配免费模型；`*` 任意长度、`?` 单个字符，大小写敏感、两端锚定。迁移 `042_group_patterns.sql` 加 `route_group_patterns` 表，不改已执行迁移。
  2. 模式在**请求选路时**展开：模型后来上架会自动进组，模型下架自动移除；重复的模式匹配去重，并与显式成员去重。全不匹配的组返回 `409 GROUP_PATTERN_NO_MATCH`，不再误报 `GROUP_EMPTY`。
  3. 组的 `GET/PUT` 响应增加 `patterns`；`POST /groups/{name}/plan` 额外给每个模式当前 `matched` 数，控制台成员行顶部的计数把模式也算进去，只有模式时提示文案改为「按当前匹配的模型调用」。
  4. 组编辑器增加「模型模式」区：输入框、加入/移除、格式校验；非法模式在保存前被拒绝（`INVALID_GROUP_PATTERN`）。`saveGroup` 省略 `patterns` 时保留已存模式，空数组才清空。
- **为什么**：参考项目的 `provider/*:free` 等模式能把以后新增的免费模型自动纳入组；逐个手加模型会在上游更新后过时。
- **证据**：Rust：glob 单测覆盖 `*` / `?` / 锚定 / 大小写；集成测试建 `demo/glm-*` 组，计划返回 `glm-5`、`glm-5.3` 且 `matched=2`，给连接新加 `glm-6` 后无需改组即进入计划；`ghost/none-*` 调用返回 `GROUP_PATTERN_NO_MATCH`；`no-slash` 保存返回 400 `INVALID_GROUP_PATTERN`。浏览器：模式组 `loomy/DeepSeek-*` 计划显示 1 个实际模型、模式标签正常；0 alert。
- **校验**：`verify` 全绿（Rust **763/0**、前端 **251/34 文件**、契约 **109/128**，`build_exit=0`）。
- **剩余**：阶段 5 仍未做：嵌套组、manual 组、规则（按轮长/图片/推理强度/Agent）、会话保持、组级账号/Key 绑定。模式的 `free:` 只依据本地目录的 `free` 标记，不推断价格。

---

## 2026-12-10（路由组复制、导出/导入文本）

- **改了什么**：
  1. 组编辑器底部加「复制」与「导出文本」。复制问一个新组名，落成独立组（成员、权重、停用状态一并复制，之后互不影响）。
  2. 导出把组写成 `gateway-next/route-group` JSON：成员记 **provider id + model + weight**，不写本机连接 id，也不含账号或密钥。导出在抽屉里显示全文，可直接复制。
  3. 工具栏「导入」展开文本框：粘贴文本即导入；同名组已存在时默认拒绝（`409 GROUP_NAME_TAKEN`），另有「导入并覆盖同名组」。本机解析不到的 provider/model 会在提示里报数量，不静默丢弃。
  4. 新接口 `GET /groups/:name/share`、`POST /groups/:name/copy`、`POST /groups/import`；`SharedRouteGroup` 契约新增。
- **为什么**：组是配置的产物，换机器或重建环境时只能手抄；而连接 id 是每台机器自己的行号，直接搬会得到一个没人能服务的组。用 provider id 作契约、导入时解析，才可移植。
- **证据**：Rust 测试：导出文本不含 `pc_` 前缀、成员 `provider=demo`、权重保留；改名利导入后 2 个成员全部解析；同名导入 409、`replace:true` 成功且 `replaced=true`；`ghost` provider 的成员计入 `missing`、组仍建立但 0 成员；复制后 `name` 返回副本名。真实浏览器：`share-src`（1 成员）导出抽屉显示 JSON 且不含 `pc_`；复制成 `share-copy` 成功；导入一个含 1 个有效 + 1 个不存在模型的文本，提示「已导入…1 个成员；1 个成员在这台网关上找不到，已跳过」；0 alert。测试组已删除，路由组回到 `auto`/`free`。
- **校验**：`verify` 全绿（Rust **760/0**、前端 **250/34 文件**、契约 **109/128**，`build_exit=0`）。
- **剩余**：导出不含组的启用状态（导入按启用落库）；不支持部分成员的部分导入确认（缺失只报告不重试）；阶段 5 的嵌套/通配符/账号绑定仍未做。

---

## 2026-12-10（自动组单独开关 + 按供应商跳过）

- **改了什么**：
  1. 每个自动组行右侧加**开关**：关闭后该组从自动组列表、`/v1/models` 和选路中消失；关闭的名字记在设置 `groups.found.off`（逗号分隔），模型消失再回来仍保持关闭。页面顶部「已关闭 N 个自动组」可直接点 × 恢复。
  2. 「按供应商跳过」折叠面板：列出所有可贡献自动组的连接，取消勾选即把该 provider 从**所有**自动组中排除；存 `groups.found.skip`。状态与 `skipped` 标记随 `GET /groups/found` 返回。
  3. 新增 `POST /api/v1/groups/found/:name/switch`；`POST /api/v1/groups/found` 现在接受可选 `skip` 数组。`FoundGroups` 契约增加 `skip`/`off`/`skippable`。
- **为什么**：上一轮自动组只能整体开关或转成我的组；操作员要的是按组/按来源细粒度控制，否则 80 个自动组里混进一个不想用的来源只能全关。
- **证据**：Rust 新增测试：关闭 `auto-shared-model` 后列表为 0 且 `off` 记下名字，重新打开后回到 1；`skip:["beta"]` 后同名模型只剩一个供应商，组消失，且 `skippable` 里 `beta` 标为 skipped。真实浏览器：关闭一个自动组后提示「已关闭该自动组」、出现「已关闭 1 个自动组 ×」、点 × 恢复并提示「已重新启用」；跳过面板勾掉一个供应商后摘要「已跳过 1 个」、再勾回「已跳过 0 个」；0 alert、无横向溢出。截图 `.local/provider-redesign/found-group-switch-1440.png`。
- **校验**：`verify` 全绿（Rust **759/0**、前端 **248/34 文件**、契约 **106/125**，`build_exit=0`）。
- **剩余**：自动组不能排序（需先转为我的组）；组的复制/分享/导入、阶段 5 的嵌套/通配符/账号绑定仍未做。

---

## 2026-12-10（路由组级启用/停用与列表排序）

- **改了什么**：
  1. 组增加**启用开关**：关闭后组和成员都保留，但按组名调用会返回 `409 GROUP_DISABLED`，不会悄悄落到同名模型或别的组；`/v1/models` 不再广告关闭的组。迁移 `041_group_enabled_order.sql` 增加 `enabled`、`position` 两列（加法迁移）。
  2. 组行左侧增加**上移/下移**：保存整份顺序（`POST /api/v1/groups/order`）；未列出的组按原相对顺序排在后面，部分列表不会丢组。
  3. `POST /api/v1/groups/:name/switch` 单独控制启用状态，成员保存不会重置它。
- **为什么**：操作员要求「模型之间需要能够排序和单独启用」。上一轮做的是**成员**级；这一轮补**组**级，两者语义分开：组关闭=调用被拒，成员停用=选路时跳过。
- **证据**：Rust 新增两条测试：关闭组后 `GET /groups` 仍返回该组与其成员、调用返回 `GROUP_DISABLED`、`/v1/models` 不再列出；`order` 只列一个名字时其余组仍保留（5 个组都在），未知名字返回 404。前端新增两条测试：组开关调用 `switchGroup(name,false)`；上移调用 `orderGroups(['second','first'])`。真实浏览器创建 `grp-one`/`grp-two`：上移 `grp-two` 后顺序变为 `grp-two, grp-one`，刷新后仍是这个顺序；关闭 `grp-one` 后行标「已关闭」、刷新后仍关闭；直接调用 `grp-two` 走到上游（回归：`UPSTREAM_PACKAGE_REFUSED` 是 Cline 账号没订阅，不是组的问题），调用 `grp-one` 返回 `GROUP_DISABLED`。截图 `.local/provider-redesign/group-switch-order-1440.png`。
- **校验**：`verify` 全绿（Rust **758/0**、前端 **246/34 文件**、契约 **105/124**，`build_exit=0`）。
- **剩余**：拖拽排序未做（用上下箭头）；组的复制/分享/导入、按供应商跳过自动组、阶段 5 的嵌套/通配符/账号绑定仍未做。

---

## 2026-12-10（组成员单独启用/停用、排序；自动组可转为我的组后编辑）

- **改了什么**：
  1. 组内每个成员增加**启用开关**：停用后成员保留在列表与顺序里（位置、权重不变），选路时跳过；`/groups` 返回 `members[].enabled`，保存接受 `enabled`。迁移 `040_group_member_enabled.sql` 用 `route_group_disabled_members` 记录停用对，不改已有迁移。
  2. 成员行仍可用上移/下移调整顺序，权重只在「按权重」时出现；停用行显示「已停用」并变淡。
  3. 自动组（`auto-<model>`）仍是只读，但展开后有「转为我的组」：按原成员/顺序生成草稿，保存后成为可编辑的「我的组」，可以排序和单独停用；自动计算列表会因同名组已存在而不再显示它。
- **为什么**：操作员要求「模型之间需要能够排序和单独启用」。原成员只能整体移出，自动组完全不能编辑；停用后保留位置比删除再重加更符合实际调优。
- **证据**：真实浏览器创建 `audit-members`（2 个成员）→ 停用第 1 个并保存 → 刷新后仍为停用（`checks=[false,true]`）→ 重新启用 → 上移第 2 个并保存 → 顺序变为 `minimax-m3.1-flash、deepseek-v4.1-flash-1017`。自动组 `auto-MiniMax-M3` 展开「转为我的组」后草稿名为 `auto-MiniMax-M3`、2 个成员、说明注明可排序/停用。0 alert。
- **校验**：`verify` 全绿（Rust **756/0**、前端 **244/34 文件**、契约 **103/122**，`build_exit=0`）。
- **剩余**：未转为我的组的自动组仍不能直接排序/停用；按供应商跳过、自动组单独启停、组级启停/排序/复制/分享/导入、嵌套/通配符/账号绑定仍未做。

---

## 2026-12-10（自动发现同名模型组：默认关闭、可开关、只读、group/auto-&lt;model&gt; 可调用）

- **改了什么**：
  1. 后端按参考语义计算自动组：同一模型被 **两个及以上 provider id** 提供时生成 `auto-<model>`，成员是这些连接；不落库，按当前连接/模型实时计算。
  2. `GET/POST /api/v1/groups/found`：读/写开关（设置键 `groups.found`，默认关闭）；`/v1/models` 在开启时列出 `group/auto-<model>`；解析器接受 `group/<name>` 与裸组名。
  3. 页面「自动组」增加「自动发现同名模型」开关；开启后显示自动组（只读，前 8 个，可查看全部 80 个），关闭后只保留 `free`。自动组不提供保存/删除，避免被误改成手工组。
- **为什么**：参考项目最有价值的能力之一就是同名模型跨供应商自动成组；本机有 80 个这样的模型，如果默认全量展示会把刚整理好的页面重新撑乱，所以默认关闭、按需开启。
- **证据**：真实浏览器 1440：开关关闭时页面 696px；开启后显示「80 个自动组」，前 8 个（如 `auto-glm-5.3`、`auto-auto`）带 `group/auto-...` 引用、供应商数与成员数，页面 1304px，0 alert；再关闭后自动组消失、页面回 755px。截图 `.local/provider-redesign/groups-found-on-1440.png`。Rust 新增测试：默认 off、开启后 `auto-shared-model` 有两个供应商、`/v1/models` 含 `group/auto-shared-model`。
- **校验**：`verify` 全绿（Rust **755/0**、前端 **242/34 文件**、契约 **103/122**，`build_exit=0`）。
- **剩余**：按供应商跳过自动组、自动组单独启停、把自动组复制成我的组未做；`smart`/`fast` 模板、阶段 4 的组启停/排序/复制/分享/导入、阶段 5 的嵌套/通配符/账号绑定仍待做。

---

## 2026-12-10（模型与分组页重做：路由组/模型目录两页、可搜索选择器、模板、组引用）

- **改了什么**：
  1. 「模型与分组」拆成两个标签页：**路由组**与**模型目录**。全局「模型路由/别名」面板从本页移除（后端 API 保留，后续迁到访问密钥）。
  2. 路由组分区：**自动组**（`free` 自动收集，标「自动」）与**我的组**；空 `auto` 不再显示。`free` 的 65 个成员折叠在组行内，可展开调整/排除。
  3. 新建组改为**就地编辑器 + 草稿**：名称/说明/策略/成员，保存前不改网关；成员用**一个可搜索模型选择器**加入（搜索模型名、显示名、来源），不再先选连接再选模型。成员行显示来源缩写、权重、上下移动/删除。
  4. 实际顺序并入编辑器：小组成员自动显示 `/groups/{name}/plan`；大组默认折叠，打开后只列前 12 个，可「显示全部」。
  5. 模板：多供应商兜底、便宜优先、订阅优先、轮流分摊；按当前连接的上下文窗口/免费标记/登录方式预填，使用前可改。强/便宜分层（smart）与最快优先（fast）未做——分别需要分类器和延迟数据，本版没有。
  6. 新增 `GET /api/v1/model-catalogue`：一次返回 33 条连接的 936 个模型、免费标记、上下文、价格与已入组位置；模型目录页按来源折叠、搜索、只看已入组。
  7. `/v1/models` 现在广告 `group/<name>`；解析器接受 `group/<name>` 与裸组名。这样 agent 能发现并调用路由组。
- **为什么**：操作员指出分组页很乱，要求参考 magpie。参考项目把路由组与模型目录分开、组内用可搜索选择器、组有 `group/<id>` 引用；原页面把组、全局别名、源模型目录三套东西堆在一页，4,349px 高，33 条连接重复出现。
- **证据**：真实浏览器 1440：页面高度 **4,349px → 716px**，0 alert、0 横向溢出；390 宽 803px，仍无溢出；中文/英文标签完整。新建 `audit-grp` → 搜索 `loomy` → 选 `DeepSeek-V4.1-Flash` → 保存成功（提示「已保存路由组」），再删除成功（提示「已删除路由组」）。模板 `steady` 预填 3 个成员；模型目录显示 33 个来源/936 个模型，搜索 `demo-chat` 显示 `free #1`。截图 `.local/provider-redesign/groups-v2-1440.png`。
- **校验**：`verify` 全绿（Rust **754/0**、前端 **241/34 文件**、契约 **102/120**，`build_exit=0`）。
- **剩余**：自动发现组已在同日下一条补齐（默认关闭）；按供应商跳过、自动组单独启停、复制成我的组未做；smart/fast 模板未做；组启停/排序/复制/分享/导入、嵌套组、通配符、组级账号/Key 绑定、manual 组与会话保持仍按 `PLAN-2026-12-09-MODEL-GROUPS-ALIGNMENT.md` 的阶段 4–5 执行。全局别名 API 保留但页面不再暴露。

---

## 2026-12-09（Loomy 连接不显示登录方式：静态扫描在 UTF-8 边界 panic）

- **改了什么**：
  1. `extract_auth_methods` 的 400 字节前瞻窗口改为落在 UTF-8 字符边界（逐字节回退 `is_char_boundary`）。此前源码第 400 字节若落在中文注释/文案中间会 panic，`detail` 返回 `PACKAGE_READ_FAILED`，控制台于是显示“这个包没有声明可用的登录方式”。
  2. `ConnectionAccountPanel` 现在显示 `marketPackageDetail` 的错误与重试，不再把读取失败伪装成“没有登录方式”；同时非 package 连接不会再因为被禁用的查询一直显示加载中。
- **为什么**：用户看到 loomy 连接已有账号，却在“添加另一个账号”下面显示没有登录方式。网关日志里是 `end byte index 400 is not a char boundary` 的 panic；根因是字符串按字节切片，不是包真的没有方法。
- **证据**：修复前 `GET /market/packages/pkg_51fe…` 返回 500 `PACKAGE_READ_FAILED`；修复后 1 秒返回 `methods_source=runtime`，`auth_methods` 含「短信验证码登录（SMS sign-in）」与「手动粘贴 session（Paste token）」。真实浏览器 loomy 账号面板显示这两个按钮，`connection-no-method-*` 消失、0 alert。新增 Rust 单测把中文放在 400 字节边界；新增前端测试断言读取失败显示 `PACKAGE_READ_FAILED` 而不是“无方法”。截图 `.local/provider-redesign/loomy-login-methods-1440.png`。
- **校验**：`verify` 全绿（Rust **752/0**、前端 **246/34 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：运行时枚举让首次打开 package 详情约 1 秒；这是枚举真实工厂的代价，未做缓存。

---

## 2026-12-09（插件卡片介绍固定 3 行 + 展开/收起）

- **改了什么**：新增 `ExpandableText` 组件，已安装插件卡片的介绍固定为 **3 行（54px）**，超出部分省略；只有真正溢出时才在右侧显示 22×22 的展开按钮，点开后显示全文，再点收起。短介绍不显示按钮。发现页卡片原本已是 2 行截断，未改。
- **为什么**：Providers Hub 的作者介绍有 414px 高，把单张卡片撑到 500px，整行都被拉高；用户要求固定尺寸、显示不全就省略，并可在右侧展开。
- **证据**：真实浏览器 1440：Providers Hub 卡片 **500px → 188px**，介绍区 54px（全文 scrollHeight 414），展开后 536px、收起回落 188px；展开按钮 22×22 可见。390 宽：卡片 172px、无横向溢出。新增组件测试 2 条（溢出才显示按钮、展开/收起切换）；`verify` 全绿（Rust **751/0**、前端 **245/33 文件**、契约 **101/119**，`build_exit=0`）。截图 `.local/provider-redesign/plugins-summary-clamp-1440.png`。
- **剩余**：卡片整体高度仍会因标题换行、badge 与更新按钮在 161–215px 间变化，固定的是介绍区；点开全文时该卡片会主动变高。

---

## 2026-12-09（插件全功能复查：发现页更新版本、非接入源登录文案、页面重试、删除整包等 7 处）

- **改了什么**：
  1. 发现页「更新」改用检查结果里的 `latest_version` 并带 `allowUnlisted`，不再用可能滞后的 npm 周统计版本；`PACKAGE_ALREADY_INSTALLED` 走统一 `installAndEnable`（找到已装副本并启用），成功后立即从卡片移除更新标记，避免重新检查前二次点击。
  2. 发现页接上 `market.error`：市场查询失败时显示错误与重试，不再无限转圈；启用失败也显示错误（此前静默）。
  3. tagged 仓库卡片/详情复用安全的图标组件：品牌名、相对路径、永不响应的图片都回退首字母；已启用的 tagged 卡片显示「已启用」，不再重复给「启用」按钮。
  4. 插件页面打开失败后的「重试」现在真的会重开（此前只清状态，effect 依赖没变，永远停在加载）；插件安装单把「已安装但未启用」也视为已安装，不再重复安装到 409。
  5. 卡片删除按**整包**处理：先检查是否有连接钉住任一版本，有则拒绝；否则删除该包全部保留版本。详情里空的 Provider 行不再显示。
  6. 工具/页面/中间件等非接入源包不再显示「登录」：已安装卡片显示「无需登录」，发现页已安装状态显示「已安装」；接入源包仍保留登录入口。
  7. 清除选项后提示「已清除覆盖，回到默认值」，不再沿用「已保存」。
- **为什么**：逐项复查插件页时发现这些状态说错或动作无效的地方；其中发现页更新用错版本、删除只删一个版本会让用户看到“更新了但没生效”“删了还在”。
- **证据**：前端新增/更新测试覆盖：发现页更新用 `latest_version`、tagged 品牌名首字母、非 Provider 已安装态、非 Provider 无登录、删除全部保留版本、页面重试、安装单识别未启用副本。真实浏览器 1440/390、zh/en：已安装 48 卡、0 alert、0 破图、无横向溢出；搜索 `page` 3 卡、页面分类 6 卡；详情 README 4242 字符；回滚 0.3.8→0.3.6→0.3.8；AtomCode 登录折叠出 2 个方法且不弹抽屉；插件页面 iframe 打开 `127.0.0.1:3478`；选项保存/清除均成功；Calc 安装→禁用→启用→删除全通；发现页 tagged 加载后 953 条，来源筛选 145/32/776、按名/热度排序正常；Aider Agent 安装后 Agent 页出现行、配置预览列出 YAML 3 个键。截图 `.local/provider-redesign/plugins-all-features-1440.png`。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **243/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：tagged 目录在慢网络下单次加载 40 秒到 2 分钟，加载前「发现」角标先显示 177，完成后才变 953；dist-only 包安装（如 Kilo Agent）在慢源上可能数分钟停在「安装中」；Agent 配置的 apply/restore 未在真实用户配置上执行（只做了预览），多版本整包删除只有单测覆盖、真实浏览器只删了单版本测试包。

---

## 2026-12-09（插件更新 409 收口：已装版本直接启用、更新列表即时出列、检查更新并发化）

- **改了什么**：
  1. 「全部更新」/单个更新遇到 `PACKAGE_ALREADY_INSTALLED`（409）不再当失败弹红条：先把本地已装的那一份（含回滚保留的非活动版本）直接 `enable`；若本地视图滞后，则重新读取已装包，找到同版本后启用。只有真正无法定位的版本才继续抛错。
  2. 更新成功后立刻把「包名→刚处理的版本」记进 `handledUpdates`，`outdated` 与卡片上的更新标记按该版本过滤。这样在「检查更新」重新走完 48 个包之前，刚更新的条目不会留在横幅里被第二次点击；出现更新的版本号时过滤自动失效。
  3. `POST /market/packages/updates` 从逐个查 npm 改成最多 8 个并发，dist 索引仍只下载一次（`OnceCell`）。干净状态下 48 个包 **3 秒**返回；此前顺序查询在慢网络上超过 2 分钟，导致用户看到旧列表再次点击。
- **为什么**：用户现场点「全部更新」后看到 `HTTP 409 PACKAGE_ALREADY_INSTALLED`。根因不是安装失败，而是更新检查慢、成功后的列表没有立即失效，第二次点击把“已经装好的版本”又提交了一次。
- **证据**：新增前端测试两条：更新成功后横幅立即消失（即使 `packageUpdates` 仍返回旧列表）；`install` 抛 409 时改为启用已装的 `pkg_latest`，不出现 alert，并提示「已更新 1 个插件。」。真实浏览器：10 个可更新 → 单个更新成功（横幅 10→9）→「全部更新」9 个全部成功，提示「已更新 9 个插件。」，**0 个 alert**，横幅消失；48 卡、0 破图、镜像开关可见、无横向溢出。截图 `.local/provider-redesign/plugins-update-fixed-1440.png`。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **236/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：9 个 dist-only 包在 dist 索引里查不到版本，检查更新对它们返回空（不误报有更新，但也没有“无法检查”的逐包提示）；并发数 8 是经验值，网络更差时仍可能慢。

---

## 2026-12-08（UI-0/UI-1/UI-2：插件首屏零逐包请求、离线状态拆开）

- **改了什么**：按 `PLAN-2026-12-08-CONSOLE-UI-OPTIMIZATION.md` 开工。UI-0 基线：满数据（48 包/33 连接）、1280px 实测**首屏逐包详情 29 次、工厂枚举 29 次**，截图 `.local/provider-redesign/ui0-plugins-1280-before.png`。UI-2：插件页详情请求改为 `enabled: openLogin === group.active.id`，只在展开某个登录入口时取那一个包；A→B 切换只取 B。UI-1：市场刷新错误只在「发现」页显示；已安装页不受远程目录离线影响；发现页区分「无缓存且失败」「有旧缓存但刷新失败」「已加载但筛选无匹配」「未配置」，无缓存时不显示「0 条」与搜索框；「发现 0」角标在空态隐藏。概览「上游源页」旧文案改为「接入连接页」。
- **为什么**：逐包详情会枚举包工厂，48 个包首屏跑 29 次是纯浪费；市场离线时已安装页也弹 502、发现页同时显示推荐/0 条/无匹配；这些都属于 UI 专项明确列出的验收项。
- **证据**：单测新增「首屏 `marketPackageDetail` 0 次，展开后 1 次」「离线时已安装无 alert、发现页有 alert 且无空推荐」「有缓存刷新失败仍显示目录与安静提示」「发现角标不显示 0」。满数据真实浏览器：首屏逐包详情 **0**，展开 A 后 **1**，切到 B 后 **2**（只取当前卡），同一时刻只有 1 个展开体。隔离实例（清空市场缓存 + `GATEWAY_MARKET_URL=http://127.0.0.1:9/registry.json`）：已安装 48 卡且 **0 个 alert**；发现页 1 个 alert、无搜索框、无「0 条」、无推荐卡，截图 `.local/provider-redesign/ui1-discover-offline-1280.png`。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）；前端相关测试 `plugins.test.tsx` 15、`pluginsDiscover.test.tsx` 17 全过。
- **剩余**：UI-3（连接页主动作与失败提示）和 UI-4（其余四页一致性）尚未动；UI-2 的「关闭后忽略晚到结果」由 React Query 缓存去重保证，未做取消令牌；未在 390 深/浅色逐页截图。

---

## 2026-12-08（插件页三修：未列名包更新、镜像开关常驻、图标不再空白）

- **改了什么**：
  1. 更新失败 `PACKAGE_NOT_IN_MARKET`：插件更新调用现在带 `allowUnlisted: true`。更新对象是**已安装**的包，来源（npm/dist）与版本由检查更新给出，按钮本身就是显式操作；目录外的包仍会按包自身的 `unreviewed` 标记显示。
  2. 国内镜像开关从「发现」页内部移到插件页签行右侧，已安装/发现/Agent 三个页签都可见；发现页无缓存、未配置或提前返回时也不会再把它藏掉。
  3. 图标：注册表里的 `icon` 有 URL 和**品牌名**两种（如 `cline`、`gemini-color`）。之前把品牌名直接塞进 `<img src>`，被解析成 `/app/cline` 后 404，所以只剩通用包图标。现在只有 `http(s):`/`data:` 才当图片；品牌名/空值使用按包名哈希的**首字母色块**。远程图片 8 秒未响应也回退首字母，不再长期空白。
- **为什么**：用户现场三问都指向同一类“界面没说清真实状态”：更新把已安装包当成未授权的新装、镜像开关被页签/空态遮住、图标名被当成 URL。
- **证据**：真实浏览器 1280/390：48 卡、**镜像开关可见**、**0 个 broken img**、0 alert、0 横向溢出；48 个图标位全部有内容（品牌名回退首字母，URL 图加载成功则显示图）。更新实测：`@magpie-community/opencode-minimax-auth` 0.2.13→0.2.14（npm）与 `@magpie-community/opencode-mclaw-auth` 0.5.6→0.5.7（dist）均成功启用，页面提示「已更新 1 个插件。」，无 404。新增测试锁定：更新带 `allowUnlisted`、镜像开关在已安装页签可见、品牌名图标渲染首字母、绝对 URL 图标仍渲染 `<img>`。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **235/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：品牌名图标目前是首字母色块，不是厂商 logo（参考项目把品牌图标打包在桌面应用里，本仓库没有该资源映射）；tagged GitHub 卡片仍只按 URL 渲染，未加超时回退。

---

## 2026-12-08（P5 真实图文验收：同一张图在 Chat/Anthropic/Responses 三入口答出 X；流式 Responses 完整；流式 usage 补记）

- **改了什么**：无协议改动；用真实账号（trae-cn / `Doubao-Seed-2.1-Pro`）对同一张 64×64「黑色 X」PNG 做三个入口的真实调用，并把 Responses 流式事件逐条核对。另修一个记账缺口：package 的 OpenAI 形流式帧里带的 `usage` 之前只转发不记录，现在在转发前用 `SseDecoder` 读取末帧 usage 写入请求记录。
- **为什么**：P5 要求三种入站都支持文本与图片；P9 要求真实调用证据。此前只有机制与假包测试，图片/流式 Responses 没有账号平台证据。
- **证据**：
  - Chat 入口：`image_url` + data URL → 200，content=`X`，finish=`stop`。
  - Anthropic Messages 入口：`image` base64 块 → 200，text=`X`，usage 1363/39。
  - Responses 非流式：`input_image` → 200，`status=completed`，`output_text=X`，usage 1363/38/1401。
  - Responses 流式：事件序列 `response.created → output_item.added → content_part.added → output_text.delta → output_text.done → content_part.done → output_item.done → response.completed`，**无 `[DONE]`**，`status=completed`，`output_text=X`。
  - 带图流式 Responses：同样 completed、`X`、usage 1363/30/1393。
  - 流式记账修复后，最新请求记录 `stream=1, input_tokens=1363, output_tokens=30`（修复前为 `None/None`）。所有测试密钥已删除。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）；`package_wire` 新增 OpenAI 形流式 usage 断言（7/2）。
- **剩余**：图片只验证了 trae-cn 这一条真实车道；其他平台是否接受 data URL/图片由厂商决定。Responses 仍不支持 `reasoning`/`web_search` 等平台侧扩展（按设计拒绝未知字段）。测试图是生成的字母图，不含用户数据。

---

## 2026-12-08（P9 订阅整链跑通：包账号可从参考凭据续期，重启后仍真实可调用）

- **改了什么**：从参考项目 `~/.config/magpie/plugin-auth.json`（用户再次明确授权）取 68 条凭据，用原名称重导入到网关，**27 条连接绑定的账号原位替换**，不产生新副本。补一个真实缺口：`subscriptions::import` 以前保留整条 sign-in 但不设 `package_ref`，包账号刷新落到「不可续期」；现在按已安装包的 `provider_ids`（顶层或 `magpie`）推断 `package_ref`，导入的账号走包自己的 `auth.refresh`。
- **为什么**：P9 要求订阅来源「授权→刷新→模型→真实调用→重启后仍可调用」。之前只做到导入+调用，刷新一律 `not_refreshable`，整链断在第二步。
- **证据**：① 重导入后 `refresh` 实测 `atomcode / workbuddy / qwenwork / trae-cn` 全部返回 **`renewed`**（此前为 `not_refreshable`）。② 续期后真实非流式对话：atomcode `Qwen4-35B-A3B`、**qwenwork `deepseek-flash`**、**trae-cn `DeepSeek-V4-Flash`**、raccoon、workbuddy 显式 pin `auto@pc_7e8c2561…` 均 **200 `pong`**。③ **重启网关后** atomcode / qwenwork / trae-cn 再次真实调用仍 200 `pong`。④ 测试期间创建的 3 把客户端密钥全部删除；请求历史记录 `success/200/None`，不再记成 cancelled。凭据未打印、未写入任何文档或截图。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。新增后端测试 `an_imported_account_gets_a_package_ref_when_a_matching_package_is_installed`：有匹配的已安装包时刷新进入包路径（`PACKAGE_REFRESH_UNAVAILABLE`）而不是通用 `SUBSCRIPTION_NOT_REFRESHABLE`。
- **剩余**：仍缺**图片输入**与**流式 Responses** 的真实账号证据；失败车道（loomy/qoder-cn 等）按平台/账号事实如实记录，不写成网关缺陷；参考账号文件里的凭据可能继续轮换，后续要复测需重新导入。

---

## 2026-12-08（UI-5 补验：同类网格扫描、A→B 登录切换、发现页状态流转）

- **改了什么**：无新代码；按 UI 专项补三项剩余操作流验收。
- **为什么**：之前 UI-5 只做了静态矩阵 + 键盘，专项还要求「展开 A 后切 B」与「发现无缓存→有缓存→搜索无结果」逐步操作。
- **证据**：① 六页网格扫描：把按 y 分组的子元素高度逐一比对，`entity-grid` 行内卡片已全部等高；其余报差的是扫描器把卡片自身 40px 图标 + 内容当两行、`app-shell` sticky 侧栏、`overview-grid` 独立堆叠列、`pipeline-call` 1px 取整，均非缺陷。② 插件 A→B：展开豆包卡（1 个登录体，内容「在豆包窗口中登录」）→ 切到商汤小浣熊卡，始终只有 1 个展开体、只有 B 的三种登录方式，A 的内容无残留。③ 发现页：有缓存时显示目录条目、搜索框、freshness、5 个分类架；搜索一个不存在的包名后只显示「没有匹配的插件 / 清除筛选」，无分类架、无伪「0 条」结果行。
- **校验**：无需改代码；前序 `verify` 已全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**）。
- **剩余**：冷/热首屏可交互时间对照未做；Firefox/Safari 未测；改动未提交 Git。

---

## 2026-12-08（UI-5 整体验收：六页 × 两视口 × 中英 × 深浅）

- **改了什么**：无新功能；按 UI 专项清单做真实浏览器矩阵与键盘验收。六页（概览/接入连接/插件/模型/密钥/请求）× 1280/390 × zh/en × dark/light 共 **24 组**，重载后记录标题、语言、主题、横向溢出、DOM 节点、alert、加载态与卡片数；补 4 组代表截图；请求详情新增「最终结果/实际尝试/未发送」三段；More 菜单 Escape 关闭与焦点回退写成单测。
- **为什么**：专项明确「无截图、未操作、版本不明、仅有旧数据或快照，不能标界面验收完成」。本轮之前只有 960 与部分 1280/390 的零散证据。
- **证据**：24 组 **0 横向溢出、0 alert、0 卡在加载**；zh-dark-1280 六页标题/节点：概览 654、接入连接 1023、插件 1875、模型 1007、密钥 1062、请求 1045；en-light 对应 646/1015/1857/999/1054/1037，390 请求页 445/437 节点（卡片布局分页）。截图：`.local/provider-redesign/ui5-overview-zh-dark-1280.png`、`ui5-providers-zh-dark-390.png`、`ui5-plugins-en-light-1280.png`、`ui5-activity-en-light-390.png`。键盘实测：More 按钮聚焦 → 菜单开 → Escape 关 → 焦点回到 More（单测同样断言）。概览装饰 `brand-orbit` 的自溢出是 `overflow:hidden` 的设计元素，不影响页面，已核实。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：UI 专项的「冷/热对照首屏可交互时间」与逐页操作脚本（A→B 登录切换、发现无缓存→有缓存→无匹配完整流程）未逐条截图；未测 Firefox/Safari；改动未提交 Git。

---

## 2026-12-08（UI-4 起步：请求详情按最终结果/实际尝试/未发送分层）

- **改了什么**：请求详情弹层拆成三段独立区块：**最终结果**（状态、错误、耗时、usage、成本）、**实际尝试**（attempts）、**未发送的候选**（skips）。此前失败尝试混在结果表里、skips 有数据才出现；现在三段都有标题，加载失败与「旧记录没有该数据」用不同文案区分，未知值仍显示「未知」而不是 0。
- **为什么**：UI 专项要求「不把请求次数和出站次数混算；不补造 attempt 或改写旧账」。把 429 的尝试写在结果表里会让读者以为这一次请求失败了，而最终记录可能是重试成功。
- **证据**：`activityLayout` 新增断言：三段标题与 `request-result` 区块存在，attempts/skips 仍按位置显示账号与错误码。`verify` 全绿（见下）。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：UI-4 的概览/模型/密钥三页本轮只复核未大改（概览零请求已有 `pipelineEmpty` 空态；密钥完整令牌只在创建/轮换后的一次性弹层显示，列表只有前缀）；UI-5 多视口/中英/深浅/键盘完整验收未做。

---

## 2026-12-08（卡片等高：同一行不再一高一矮）

- **改了什么**：`entity-grid` 从 `align-items:start` 改为 `align-items:stretch`，`entity-card`/`entity-content` 高度 100%，`entity-foot` 用 `margin-top:auto` 贴底。同步把 `provider-grid`/`provider-card` 与 `discover-grid`/`discover-card` 也改为同行等高。
- **为什么**：用户指出 kiro 与 loomy 同一行却一卡 204px、一卡 155px——有「需要登录」原因行的卡把行撑高，另一张卡底部操作悬在半空，视觉不齐。这是网格按内容定高，不是数据问题。
- **证据**：真实浏览器 1280/960/390 对每行按 y 坐标分组比对高度，**所有行内卡片高度一致**；底部操作与卡片底边间距 13–15px；0 横向溢出。新增源码级测试 `layout.test.ts`：锁定 `align-items:stretch`、`height:100%`、`margin-top:auto` 不被回退。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：等行高意味着短卡在底部留白，这是有意的对齐；展开登录体时该卡会变高并带动同行，属预期。

---

## 2026-12-08（UI-3：接入连接每卡一个主动作，失败原因直接可读，删除进 More）

- **改了什么**：接入连接卡片标题区只保留启用开关（删除移入「More」）。卡内新增**唯一**高亮动作，优先级：调用失败 → 查看原因 → 停用 → 查看停用原因 → 包缺失 → 查看插件诊断 → 待登录 → 去登录 → 无目录 → 重试同步 → 其余 → 查看模型。失败/停用/无目录的原因写成卡片内文字，不再只靠徽章 tooltip。`重试同步` 接 `api.syncProviderConnection`。More 菜单含模型/用量/高级/删除；删除确认明确「模型目录会一并删除」，不暗示删 Vault 账号。
- **为什么**：UI 专项要求「每卡只突出一个下一步」与「失败不靠悬停才能看到」。此前标题区直接放删除按钮，错误只在徽章 `title` 里，键盘/触屏都无法获得。
- **证据**：新增 `providerConnections` 测试，锁定错误优先于登录/同步、停用/登录/空目录三种主动作、同步按钮真调 API、删除不在卡面而在 More。真实浏览器 33 卡：1280/960 两列、390 单列，均 **33 个主动作 + 33 个 More + 0 个直接删除按钮、15 条可见原因、0 横向溢出**。More 菜单实测四项（模型/用量/高级/删除）。首张工具激活时菜单曾跑到左上角（脚本 click 的 clientX/Y=0），已改为按按钮矩形定位并补 Escape 关闭与焦点回退，复测锚定在按钮下方 (376,498) 而非 (0,0)。截图：`.local/provider-redesign/ui3-providers-960.png`。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：UI-4（概览/模型/密钥/请求四页一致性）与 UI-5 整体验收未做；390 深/浅色、A→B 切站与取消后晚到轮询未逐项截图；包缺失诊断只是打开「高级」页签，未丰满诊断内容。

---

## 2026-12-08（O4 控制台 UI 与前端显示专项）

- **改了什么**：从优化总方案 O4 链接到[控制台 UI 与前端显示专项](PLAN-2026-12-08-CONSOLE-UI-OPTIMIZATION.md)。补齐六页显示职责、核心两页布局示意、异常与空态、列表查询、响应式和交互验收。
- **为什么**：总方案只有改动摘要，不能直接作为逐页实现和验收规格。保留新版导航、卡片和账号归属，不恢复旧接入源页。
- **证据**：专项区分上轮隔离浏览器、历史响应式记录、源码核对与本轮待实施目标；UI-0～UI-5 列出顺序、接口依赖及可复验证据。本次只改文档。
- **剩余**：实现和当前构建的满数据浏览器验收均未开始。

---

## 2026-12-08（Provider、Magpie 插件与控制台优化执行方案）

- **改了什么**：新增[优化执行方案](PLAN-2026-12-08-MAGPIE-OPTIMIZATION.md)，从 Magpie 替换专项计划链接。按 O0–O7 明确包生命周期、账号绑定与 pin、三入口转发、控制台、宿主部署及最终验收。
- **为什么**：旧体系已退役，后续重点是让普通连接与原包连接共用治理规则，并让界面准确反映可用性，而不是重做市场或恢复旧页。
- **证据**：方案记录上轮源码断点、独立复跑、历史真实调用与浏览器样本各自的边界；常驻路由策略预算核对到实际 `CALL_BUDGET = 2s`。本次只新增与链接文档，未运行新的产品测试或真实上游。
- **剩余**：O0–O7 待实施；首批先冻结基线、统一包准入、收紧账号绑定与 pin。

---

## 2026-12-07（请求记录页按宽度与缩放重排：窄桌面用紧凑表，手机才变卡片）

- **改了什么**：请求表改为固定列宽 + 百分比。**≥1101px** 保留八列（请求 ID / 模型 / 状态 / 耗时 / 首字节 / 用量 / 时间 / 操作）；**901–1100px** 换成六列的紧凑表，把首字节与用量移到「详情」（详情里本来就有）；**≤900px** 才变成一卡一请求，三列字段；**≤520px** 两列。分页上限随布局变为 60 / 40 / 20。状态徽章与「详情」按钮强制不换行，请求 ID 用满自己的列宽。
- **为什么**：960px 下八列被挤成状态 44px、操作 51px，`已取消` 与 `详情` 都竖排成每行一个字；浏览器缩放到 125% 时（1280 屏等效 1024px CSS 视口）同样如此。根因是自动表格布局允许列宽低于文字宽度，而不是「字段太多」。
- **证据**：真实浏览器实测——960px 为紧凑表，六列 132/198/79/79/105/66px、行高 62px、无横向溢出，状态徽章单行、「详情」按钮 40px；901px 表宽 601、无溢出；1101px 八列表宽 801、无溢出；900px 为三列卡片、20 行；390px 为两列卡片、20 行、无横向溢出。截图：`.local/provider-redesign/activity-960-after.png`、`activity-390-after.png`。
- **测试**：新增「窄桌面用 40 行紧凑表」与「卡片时降为 20 行且保留 TTFB/用量」两项；`activityLayout` 的 11 项原有断言不变。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **232/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：请求 ID 在表里仍是省略号（完整值在「详情」与复制按钮中）；手机卡片较高（每条 8 个字段），本轮优先保证不溢出与可读；没有新增字号设置。

---

## 2026-12-07（包对话记账：不再把每次 package 请求记成 `cancelled 499`）

- **改了什么**：`package_chat_response` 现在接管请求的 `Journal`。上游拒绝时按真实状态与错误码 `finish("error", …)`；非流式成功按返回体写 usage 后 `finish("success", 200, …)`；流式在响应体结束时结算（客户端中途断开才记 `cancelled 499`）；Anthropic 翻译流把 `message_start`（input）与 `message_delta`（output）的 usage 累加进记录。
- **为什么**：package 分支把 journal 直接 drop，而 `Journal::drop` 的兜底是 `cancelled 499 CLIENT_CANCELLED`。真实库统计：**package 连接 151 条请求全部是 cancelled 499，0 条 success/error**，而客户端同时间收到的是 200/4xx。请求历史、成功率与成本因此全是错的；这也是 21/32 冒烟结果在页面上看不出来的原因。
- **证据**：`tests/package_wire.rs` 新增记录断言：非流式 `success/200` 且 usage input 3 / output 1；流式 `success` 且同样 usage；未声明 wire 的 404 记为 `error/404/UPSTREAM_PACKAGE_REFUSED`。运行 `cargo test -p gateway-control --test package_wire` 通过（包含真实隔离宿主）。真实预览复测：对已安装的 agnes 包连接发一次非流式请求，包内 fetch 失败（`PACKAGE_CHAT_FAILED: fetch failed`），请求历史**首次**把 package 请求记为 `error/502/PACKAGE_CHAT_FAILED`，而不再是 `cancelled 499`；测试密钥用后删除。浏览器 `#activity` 顶部该请求显示「异常 502」，其下的旧 package 请求仍显示「已取消 499」，两者对照即证据。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **225/32 文件**、契约 **101/119**，`build_exit=0`）。
- **剩余**：库里的 151 条旧记录是旧行为的结果，**不回写**（无法从现有数据区分真实答案）；raw OpenAI package 流式的 usage 仍不累加（帧里的 usage 未被解析，记录为 0），本轮只修 Anthropic 翻译流与非流式。真实账号复测仍待 Kiro 重新登录。

---

## 2026-12-07（包对话按声明的 wire 发请求：修好只认 `/messages` 的 Kiro 类插件）

- **改了什么**：package 对话不再一律发送 OpenAI 形状。宿主的 descriptor / `provider.models` 输出新增 `wire`（来自模型 `api.npm`，缺省用 provider 级 `npm`）；同步时把非默认 wire 按 `(connection, model)` 写入新表 `package_model_wires`（迁移 **039**，无行 = OpenAI 兼容默认）。对话时按该行选择：`anthropic` 用现有 Anthropic adapter 生成 Messages body、调用 `/messages`；非流式用同一 adapter 的 `read` 折叠，流式把 Anthropic SSE 事件逐条翻译成 `chat.completion.chunk` 并在 `finish_reason` 后补 `[DONE]`；包若返回单条 Messages JSON 则折成 OpenAI completion。Anthropic body 不交给网关 middleware（middleware 只认 OpenAI body，混形状会改坏请求）。
- **为什么**：Kiro 的插件只回答 Anthropic `/messages`，对 `/chat/completions` 直接 404。冒烟记录里的 20/32 对话失败中，kiro 属于「协议缺口（可补）」——同步能成功、目录也对，只有出站形状错。这不是平台拒绝，也不是账号问题。
- **证据**：Rust 单测 `only_the_anthropic_sdk_selects_the_messages_wire`（host）、`a_runtime_model_sdk_name_selects_the_wire`（models 模式）、`only_rows_that_declare_a_wire_are_stored`（同步映射）、`an_anthropic_message_is_folded_into_an_openai_completion` 与 `an_anthropic_package_stream_is_translated_into_openai_chunks`（control）；存储 `package_wires_round_trip_and_follow_the_catalogue`；新增集成测试 `tests/package_wire.rs`，用真实隔离宿主跑一个只认 `/messages` 的假包：非流式 200 `pong`、流式 200 且含 OpenAI chunk/`[DONE]`/不含 `content_block_delta`、未声明 wire 的同包模型仍走 OpenAI 形状并得到插件的 404。`backup.ps1` 期望 schema 38 → **39**。
- **校验**：`verify` 全绿（Rust **751/0**、前端 **225/32 文件**、契约 **101/119**，`build_exit=0`）；`cargo fmt` 已执行，clippy `-D warnings` 通过。
- **剩余（诚实标注）**：① 本机 kiro 账号的导入 token 已过期且 `/refresh` 返回 `not_refreshable`，所以**没有重跑真实 kiro 调用**；重新登录并同步后 `package_model_wires` 才会写入该连接的模型。② 只识别 `@ai-sdk/anthropic`；其它未知 npm 保持 OpenAI 默认，不猜。③ Anthropic 流式工具参数仍受 adapter 既有边界限制（`input_json_delta` 分片不组装，见 R5），本轮未改。④ 静态回落的清单行本身没有 `api.npm` 时，会继承 provider 级 `npm`（Kiro 属于这类，已覆盖）；只有两级都不声明时才按默认形状调用。

---

## 2026-12-07（清掉前端死代码：未用文案 227/227、未用 CSS 规则 179）

- **改了什么**：扫描 `web-src` 全部 TS/TSX/测试/HTML 的实际引用，删除 zh/en 各 227 条不再使用的文案键（字典 639 → 449）；删除 CSS 中 95 个完全无引用的 class 及对应 179 条规则/选择器（`features.css` 1080 → 793 行、`base.css` 132 → 109 行）。`badge-*`/`tone-*` 这类由模板字符串动态拼出的 class 保留，实体卡片/网格/登录折叠相关样式未动。
- **为什么**：旧版 IA（来源页、账号池页、字段调整抽屉等）被重构掉后，文案与样式留在字典和 CSS 里。它们不产生功能，却让每次改文案/调样式都要在多出来的几百条里找目标，属于用户要求的「每一处都精简了吗」里的可证伪反例。
- **证据**：`npx tsc --noEmit` 无错误；`npx vitest run` 225/225；`verify` 全绿（Rust **742/0**、前端 **225/32 文件**、契约 **101/119**，`build_exit=0`）。原始文件备份在 `%TEMP%/gw-edit/backup-i18n/`（本轮排错用，不入库）。
- **剩余**：字典/CSS 中还存在「选择器含一个死 class + 一个活 class」的复合规则，按整条规则保留，未强行拆分；本轮另回扫 `REQUIREMENTS-LEDGER.md` 12-03 条里「多模态/Responses/agent 写配置/MCP server 尚未开始」的过时结论，就地标注已被 12-04 实现推翻。真机浏览器复测见下一段：新二进制 960px 下 48 张卡、2 列 342px、无横向溢出、登录入口 48 个、无缺失文案键泄漏。

---

## 2026-12-07（插件/接入连接改三段卡片：自动列数，登录在卡片内折叠）

- **列数不再写死**：新增共享 `entity-grid`，`repeat(auto-fit, minmax(min(100%, 21.25rem), 1fr))`。实测 1440px 为 **3 列**（378.9px×3）、1280/1152/1000/960 为 2 列、900/800/720/390 为 1 列；九个宽度下 `scrollWidth == clientWidth`（无横向溢出），名称/简介/账号行 `scrollWidth <= clientWidth`（无裁切、无省略号）。960px 原来会掉成一张 696px 的单列卡，调小最小宽度后保持两列 342px。
- **插件卡片三段式**：左侧图标；第一行名称 + 启用开关 + 删除；第二行完整简介（不 clamp、不 nowrap）；第三行登录/账号入口默认折叠，点开在卡片内展开方法列表。移除了右侧“选择登录方式”抽屉（`LoginMethodsSheet` 删除）和每行 380px 的固定操作列；打开页面/选项/Agent/更新改为第三行右侧的图标/更新按钮，不再挤第一行。
- **登录交互**：API Key 方法点开直接出现卡片内表单（`PackageKeyForm`，含 prompts），不再开任何抽屉；OAuth/设备码/浏览器轮询仍在专用登录窗完成（二维码与轮询需要焦点窗口），但不再有“先开抽屉选方法”这一层。已登录状态显示“已登录 · 账号 · 状态”和方式数量；停用插件的登录入口禁用。
- **接入连接同样三段式**：从 `ConnectionDetail` 抽出 `ConnectionAccountPanel`，账号/续期/包登录/第一方登录/Key 表单全部在卡片第三行展开；模型、用量、高级仍走原有抽屉（只保留这三个页签，账号页签删除，删除按钮移到卡片第一行）。账号名去掉 `magpie · provider ·` 前缀，空名显示“账号”。
- **测试**：前端 **225** 项全过；插件测试改为“先展开第三行再选方法”，新增“默认折叠时方法不在 DOM”“API Key 走内联表单且无抽屉”“接入账号展开不打开详情抽屉”等断言。Rust **742/0** 不变。
- **浏览器实测**：1440px 插件页 48 张卡 3 列、接入连接 33 张卡 3 列；1280/1152/1000/960 两列；900/800/720/390 单列，均无横向溢出。豆包卡片展开显示“在豆包窗口中登录”；Cloudflare 的 API Token 方法展开出现内联表单、无 dialog；doubao-work 账号在卡片内展开，模型按钮才打开抽屉。截图：`.local/provider-redesign/round4-plugins-cards-1440.png`、`round4-providers-cards-1440.png`、`round4-providers-cards-390.png`；最终二进制重启后复测 960px 仍是 2 列 342px、48 张卡、无溢出无裁切（`.local/provider-redesign/round6-plugins-960.png`）。
- **校验**：`verify` 全绿（Rust **742/0**、前端 **225/32 文件**、契约 **101/119**，`build_exit=0`）。

---

## 2026-12-07（插件页登录入口统一 + 豆包登录可见 + 列表排版）

- **插件页改为两列紧凑瓦片**：一行一个在 1440px 下把大半宽度留给空操作区，48 个插件要滚约 6000px。现在桌面端两列（每列 575px），每块只保留图标、名称/状态、包名+版本和一行操作；描述与 Provider chips 移入详情抽屉。瓦片高 84–92px，整页滚高 **2765px**（约为原来一半），登录按钮仍是操作列第一位；980px 以下自动单列（390px 下瓦片 106px，无横向溢出）。截图：`.local/provider-redesign/round3-plugins-grid-1440.png`。
- **插件页每行一个登录入口**：不再把每个 `auth.methods[]` 平铺成按钮（4 个方法的包会横出一排、1 个方法的包只有一格，操作列因此每行都不一样）。现在每块固定一个「登录」按钮，打开统一的方法弹层，每个方法等宽；重复的「已启用」「magpie 社区」徽章删除（状态由开关与问题徽章表达）；活动计数从行内移到插件详情抽屉。
- **豆包工作终于有登录入口**：两个原因叠在一起——后端静态扫描只读 `exports["."]`（豆包指向无 methods 的 OpenCode 2.x helper），运行时枚举又因工厂会查桌面 App 而被隔离宿主的 `child_process` 禁令拦下。静态扫描改为遍历包内所有 JS 模块（跳过 test/node_modules，去重、上限 16），前端在 runtime 为空时回退到 `auth_methods`；连接抽屉也走同一回退。真实详情接口现在返回 `[{type:"oauth", label:"在豆包窗口中登录"}]`，插件页与 doubao-work 连接抽屉都出现该入口。
- **接入连接列表减噪**：按 `provider_id` 排序（同 Provider 的多账号相邻）；标题去掉 `magpie · ` 前缀；与标题相同的 `provider_id` 不再重复显示；账号名去掉 `magpie · <provider> · ` 前缀，只留人或账号标识；全量为「已配置」的状态徽章不再显示（只在失败/停用/未配置时出现），错误码收进状态徽章的 tooltip；行高 62–65px、操作按钮固定最小宽度，1280/1440 与 390 下均无横向溢出（1425/1425、375/375）。
- **测试**：插件登录测试改为「打开方法弹层再选方法」，新增“runtime 枚举为空时回退到包静态声明的方法”（豆包场景）；`relativeTime` 已按语言输出。前端 **225** 项全过；Rust **742/0** 不变。
- **浏览器实测**：插件页 48 块两列（575.4px × 2）、40 个可登录入口、块高 84–92px、整页滚高 2765px；豆包行动作为「登录 / 禁用 / 删除」；390px 下单列、块高 106px、无横向溢出。接入连接 33 行、无横向溢出。截图：`.local/provider-redesign/round3-plugins-grid-1440.png`、`round2-providers-1440.png`、`round2-providers-390.png`。
- **校验**：`verify` 全绿（Rust **742/0**、前端 **225/32 文件**、契约 **101/119**，`build_exit=0`）。

---

## 2026-12-07（接入连接页按参考供应商页重做；插件更新可续传）

- **插件更新失败的真因**：只发布在社区 `dist` 分支的包要下载 `index.json`（约 5.5 MB），链路在中途截断（实测 1.8 MB 左右）后报 `PACKAGE_DOWNLOAD_FAILED`，更新与安装一起失效。`dist_index_body` 现在把已收字节保留，用 `Range: bytes=N-` 续传（最多 8 次、校验 `Content-Length`、服务器忽略 Range 时重新下载），并且先用 `Accept-Encoding: identity` 避免压缩表示上的字节偏移；主源 404 时仍会试镜像。真实复测：`@magpie-community/opencode-agy-cli-auth` 0.1.225 → 0.1.226 安装 201、启用 200（此前同一请求 502）。
- **更新真的会生效**：启用新版本（或回滚）时，跟随原 active 版本的 package 连接会改绑到新版本/回滚目标（响应里的 `migrated_connections`），sha256 与 execution fingerprint 一起更新；钉在其他版本上的连接不动。否则界面说“已更新”，请求仍在跑旧代码。测试覆盖 enable 与 rollback 两个方向。
- **接入连接页重做**（按参考项目 Models/Providers 页的信息层级）：每行只放扫描需要的事实——Provider 名、状态、`provider_id`/站点、模型数、账号身份与状态（有效/已过期/状态未知/已配置密钥/需要登录）、最近同步时间与最后一次错误；搜索 + 「全部/已启用/需要登录/已停用」筛选；停用连接折叠。包名/版本、指纹、能力、删除移入抽屉的「高级」页签，不再在每张卡上重复插件页的信息。
- **账号入口统一**：每行一个「账号/登录」按钮打开抽屉的「账号」页签；列表里不再平铺 Qoder 的四条登录方式。页签内：已绑定账号卡（续期）、包自身 `providers_runtime` 声明的登录方式（走 `PackageLoginDrawer`，不再只认第一方 catalogue 的 methods）、第一方 methods（`LoginDrawer`）、以及可直接粘贴 API Key 的表单。没有可用方式时明确说明原因，而不是留空。
- **后端**：`PATCH /api/v1/provider-connections/{id}` 新增只写 `secret` 与 `auth_kind`（密钥进 Vault；空串拒绝；绑定账号的连接拒绝新 key，返回 `CREDENTIAL_SOURCE_CONFLICT`，因为账号在请求时优先）；新增 `GET /api/v1/provider-connections/summary` 一次返回每连接的模型数与最近同步时间，避免列表为 33 行发 33 个请求。OpenAPI 到 **101 路径 / 119 操作**。
- **测试**：`provider_connections.rs` 覆盖“先建未配置连接、后补 key 变 ready”和“绑定账号拒绝 key”；`packages.rs` 用裸 TCP 服务器模拟“先截断、后 Range 续传”（hyper 不允许服务端发不匹配的 Content-Length，所以不用 axum）；前端新增 3 项（保存 key 且输入清空、绑定账号不出现 key 表单、包运行时登录方式出现在账号页签）。`relativeTime` 现在按语言输出（中文不再混 “10h ago”）。
- **浏览器实测（2026-12-07）**：`#providers` 显示 33 行（32 magpie + demo）、936 个已同步模型、11 条“需要登录”；搜索 `workbuddy` 命中 5 行，筛「需要登录」恰为 11 行；打开 qoder-cn 的账号抽屉能看到已绑定账号、到期时间、续期和包自带的 4 条登录方式，点第一条确实向原包发起了登录（未完成时窗口如实报“登录未完成”，测试后关闭，没有改动账号）；1280×720 与 390×844 均 `scrollWidth == clientWidth`（1265/1265、375/375）。截图：`.local/provider-redesign/desktop-1280.png`、`.local/provider-redesign/mobile-390.png`。
- **校验**：`verify` 全绿（Rust **742/0**、前端 **224/32 文件**、契约 **101/119**，`build_exit=0`）；浏览器实测见上条。

---

## 2026-12-07（32 条 package 连接的真实冒烟：21/32 非流式成功，修掉 6 个拦截缺陷）

- **冒烟口径**：对全部 32 条 `magpie · …` 连接逐条 `POST /sync` → `GET /models` → 经客户端密钥发一次真实非流式 `/v1/chat/completions`（`max_tokens=32`）。结果：**27/32 同步 200，20/32 对话 200**；`officeace` 首次同步瞬时 422 `PROVIDER_DESCRIBE_FAILED`，单独复测同步 200、对话 200（`deepseek-v4-flash-0731` 返回 `pong`），按 21/32 计。
- **成功**：agnes、atomcode、autoclaw-cn、cline、cloudflare-workers-ai、codearts、kilo-free-all、loomy、officeace、orcaterm、qoder-cn、qwenwork、raccoon、trae-cn、trae-global、workbuddy ×4、workbuddy-ai。其中 `codearts`/`loomy` 因 32 token 预算被推理占满而 content 为空、`finish_reason=length`，仍是 200 正常回答。
- **失败分类（均为账号/厂商事实，不是网关拒绝）**：4 条参考项目 token 已过期（doubao-work、doubaowork-direct、dumate、zcode，同步 401 `SUBSCRIPTION_EXPIRED`）；kiro 的包只接 Anthropic `/v1/messages`，对 `/chat/completions` 明确 404；marvis 上游风控要求 Beacon SDK 现算 `uskey` 且依赖包内 `native/` 文件；minimax-code 返回 `direct_route_not_configured`；opencode-zen-free/zen-free-all 免费额度用尽 429；qoder 账号 0/0 credits 429；teleagent 需要本机安装 TeleAgent 桌面端（不可部署到服务器）。逐条原文见 `FULL-COMPARISON-2026-12-06.md`「批量移植记录」。
- **本轮修复（全部由真实冒烟暴露，均有测试）**：
  1. `chathost.mjs` 把包内 `fetch` 钉在 `config.api` 的 origin：AutoClaw 会访问另一台登录/资产主机，被误报 `chat fetch left the provider origin`。改为只拒绝非 `http(s)` scheme。
  2. loader 返回 `baseURL: ""` 时未读模型自己的 `api.url`：按 `loaderOut.baseURL → model.api.url → provider api` 取，WorkBuddy 的 `/v2` 路径不再拼错。
  3. `subscriptions::import` 只留 token、丢掉 `metadata`/`accountId`/`uid`/`deviceToken`：Cloudflare 因此报“需要 32 位 Account ID”。新增 `package_sign_in` 保留整条 sign-in（只定 `type`、镜像 `expires_at→expires`），并支持同 `provider+名称` **原位替换**（200）——`gateway-storage` 新增 `replace_subscription_credential`，连接绑定不断。
  4. 上游拒绝原文被吞：`UPSTREAM_PACKAGE_REFUSED` 现在带 ≤400 字单行响应体；正是它显示 WorkBuddy 的 “Non-stream chat request is currently not supported”。
  5. package 同步先读静态描述：Qoder CN 拿到已下线的层级名。现在有账号时先跑 `provider.models(models,{auth})`，成功即用，失败才退回描述符/静态目录（`plugin_hooks.rs` 用“静态旧目录 + 账号新目录”锁定顺序）。
  6. 只支持流式的厂商无法服务非流式客户端：非流式请求被 4xx 且文案指明 non-stream 不支持时，以 `stream:true` 重问一次，再用与其它聚合路径相同的完成判定折成 `chat.completion`；没有 `finish_reason`/`[DONE]` 仍按截断失败。新增 `a_stream_only_vendor_answers_a_non_stream_client_once`；WorkBuddy 5 条连接的非流式 `pong` 是真实上游证据。
- **浏览器实测（2026-12-07）**：`#providers` 渲染 **33** 条连接（32 magpie + demo），agnes 展开显示 7 个模型；`#plugins` 显示已安装/已启用 **48**、接入连接 33、发现 170。1280×900 与 390×844 均 `scrollWidth == clientWidth`（1265/1265、375/375），截图在会话产物目录。中途一次“控制台无法显示”来自重建前打开的旧 bundle 在哈希切换时取到过期懒加载块，`reload()` 后恢复；新开页面不再复现。
- **镜像开关保持开启**：本机到 `registry.npmjs.org` 与 dist 主源的大响应会被链路截断，批量安装/更新曾因此报 `PACKAGE_DOWNLOAD_FAILED`；`market.mirror` 现保持开启（npmmirror + jsDelivr），索引下载另做 Range 续传，见下一条。移植的 48 个插件、68 个账号、32 条连接保留在 `.local/data`（不入库）。
- **校验**：`verify` 全绿（Rust **740/0**、前端 **221/32 文件**、契约 **100/118**，`build_exit=0`）。

---

## 2026-12-06（导入外部账号 + 批量移植参考项目的插件/账号）

- **账号导入端点**：`POST /api/v1/subscriptions/import`，接受在别处取得的登录态（参考项目 `plugin-auth.json`、旧安装、官方客户端保存的 sign-in）。`{key}` 存成 `{type:"api"}`，`{access,refresh,expires,deviceToken,uid,chatHost,identityHost}` 存成 `{type:"oauth"}`；现在**保留整条 sign-in 的其余字段**（`metadata`、`accountId`、`uid`、`deviceToken`、cookies 等），账号初始状态 `unknown`（导入不是授权，不声称平台同意流程在本网关跑过）。OpenAPI 从 99/117 增至 **100/118**，`boundaries.rs` 覆盖 OAuth/Key 导入、重导入原位替换、空凭据拒绝与非法 provider 拒绝。
- **批量移植**：按参考项目 `plugins.json` 的 **51 个插件**逐个安装/启用（51 个中 **48 个**安装并启用；3 个被安装器按 `PLUGIN_TYPE_UNSUPPORTED` 拒绝——“包没有声明可识别的 kind 或 hook”：`@kevinfx/magpie-wps-lingxi`、`github:mu-zi-lee/magpie-our-free-model`、`github:asterwyx/magpie-agentrouter`），并把 `plugin-auth.json` 里可导入的 **68 个账号**（69 条中 `github-copilot` 只有 refresh、没有可用 token）经导入端点写入 Vault；随后按包声明的 provider id 建 **32 条 package 连接**，同步目录并对每个连接做一次真实冒烟对话。同一 `provider+名称` 再次导入会**原位替换**凭据（返回 200）并保留连接绑定，用于修复早期只存 token 的账号。结果与失败原因见 `FULL-COMPARISON-2026-12-06.md`「批量移植记录」。
- **校验**：`verify` 全绿（Rust **740/0**、前端 **221/32 文件**、契约 **100/118**，`build_exit=0`）。

---

## 2026-12-06（按全量对比与真实账号实测修缺陷）

- **连接级模型声明**：`ConnectionInput` 新增 `models`（≤256、去重、1–200 字节），建连接时与静态清单一起播种目录；自定义端点表单新增可选「模型清单」，填了就不再请求 `/models`。OpenAPI 生成器、前端类型、`addConnection.test.tsx` 与 `provider_connections.rs` 同步。修复了「厂商没有模型列表接口就连上了也选不到模型」（Cloudflare 的兼容端点对 `/models` 返回 405）。
- **Qoder 静态目录纠错**：`qoder-cn` 原来只有 4 个大小写不对的层级名，`qoder-team` 同样且未标静态；按参考 `plugin-providers.json` 改成 14/4 个真实小写 id，并加 `static_models = true`，建连接即得到目录（不再是 403/空目录）。
- **模型名里的 `@`**：`plan_targets` 原来把任何含 `@` 的模型都当 `model@连接`，Cloudflare 的 `@cf/...` 因此 410 `LEGACY_SOURCE_TARGET_RETIRED`。现在只有后缀是 `pc_...`（或旧 `src_...`，保留 410）才算显式目标，其余整串当模型名；`tests/failover.rs` 新增回归用例。
- **OpenAI 兼容回复的 null 字段**：Cloudflare 成功回复带 `function_call: null`（`tool_calls` 也可能为 null），`inspect_message` 只接受字段不存在，把 200 判成 `upstream_invalid_response`。现在 null 等同不存在，只有真实的旧 `function_call` 对象才拒绝；`gateway-relay` 单测覆盖。
- **文档回扫**：README/ARCHITECTURE 里与代码相反的旧断言（`openPlugin` 未实现、options 在 localStorage、agent 只改 JSON、市场包不执行、SourceInput/Source 概念）已按现状重写，接入单位统一为 Provider 连接。
- **真实账号复测（参考 MAGPIE 的账号，测完删除）**：Cloudflare 用声明模型后 `@cf/meta/llama-3.3-70b-instruct-fp8-fast` 与 `@cf/qwen/qwen2.5-coder-32b-instruct` 都 200 且 content=`pong`（`llama-3.1` 已被 Cloudflare 标 deprecated，上游 410）；Qoder CN 目录 14 条但静态导入的 token 仍 401（参考的 token 不是本网关适配器要的 job token/COSY 登录态）；Qoder 国际版流式/非流式均 502，需单独对照适配器帧格式排查。结论与清理写进 `FULL-COMPARISON-2026-12-06.md` 实测记录。
- **校验**：`verify` 全绿（`build_exit=0`；Rust **734/0**、前端 **221/32 文件**、契约 **99/117**）。测试用连接/密钥/账号已删，`.local/data` 只留原有 demo 与历史账号。

---

## 2026-12-06（全量功能/架构对比 + 用参考项目的真实账号验收）

- **对比文档**：新增 `FULL-COMPARISON-2026-12-06.md`。参考侧依据 `yetone/magpie` commit `83f061e` 的 `docs/reference.md`（4808 行）、19 份 `docs/subsystems/*.md`（routing/middleware/hooks/sessions/library/memory/artifacts/sync 等）、社区插件 README（43+ provider 包）、以及本机 `~/.config/magpie` 的实际配置（settings/providers/routing/usage 等）。按 20 个域逐项列出：形态与架构、Agents、Providers/模型元数据、订阅与账号池、入口协议、路由/亲和/降级、用量/额度/成本/OTLP、隐私遮罩、Library/技能/subagents、MCP/搜索/Artifacts、Sessions/记忆、插件体系、管理与共享、同步/导入/镜像/更新、设置/桌面/CLI、安全运维、测试契约。状态用「对齐/部分/缺失/范围外（附理由）」四分，结论与最有价值的补齐顺序在文末。
- **真实账号验收**（用户授权从参考 MAGPIE 取账号；凭据未打印、未入库到文档）：用参考项目 `~/.config/magpie/plugin-auth.json` 的 **Agnes AI** 账号，经本网关建连接 → 同步 13 个模型 → 客户端密钥 → 三个入口全部真实调用成功：
  - `/v1/chat/completions` 非流式：200，`finish_reason=stop`，content=`pong`，带 `reasoning_content` 与缓存计数（prompt 317 / completion 27，cache read 256）；流式：200，11 个 SSE 帧 + 真实 `[DONE]`。
  - `/v1/messages`：200，`type=message`，text=`pong`，input 317 / output 33。
  - `/v1/responses`：200，`status=completed`，text=`pong`，usage 317/22/339。
  - 请求记录里 5 条 `agnes-2.5-flash` 均 `success 200`（1 条流式）。这是本轮新增的真实上游证据，此前只有 web-glm。
- **两个如实记录的未通过**：① Cloudflare Workers AI：连接可建，但厂商兼容端点没有 `/models`（同步 405），连接目录 0 → 选不到模型；根因是本项目没有该平台的静态模型清单，不是凭据被拒。② Qoder CN：把参考项目保存的 access 当静态凭据导入，模型 403、对话 404；参考保存的 token 与本网关 Qoder 适配器需要的 job token/COSY 登录态不是一回事，必须走本网关自己的登录流程。
- **清理**：测试用 3 条连接、4 把客户端密钥、1 个静态账号已删除；`.local/data` 恢复为原有 demo 与历史账号。本轮只有文档变化，代码未改，最后一次 `verify` 仍是 Rust **732/0**、前端 **221/32 文件**、契约 **99/117**（`build_exit=0`）。

---


参考的 page 契约不只是「一个沙箱页」：页面可以开安装 sheet、往控制台自己的页面里放面板、往 provider/agent 行的菜单里加项、接管一个内置页。这批把它们补上，并把页面选项从「控制台本地副本」改成服务端同一份存储。

- **`magpie.openPlugin(name)`**：桥新增该方法（npm 包名、1.5 秒一次）；控制台的 `usePluginBridge` 再限一次并把名字交给 `PluginSheetHost`（挂在 `App`，所以抽屉里的页和页面里的面板都能唤起同一个 sheet）。sheet 显示目录说明、最新版本与 Install；**按下之前不装**，目录外的包显式标未审查并只在该按钮下用 `allow_unlisted` 安装。旧式页面用 `typeof magpie.openPlugin === "function"` 判断时会走真实分支。
- **`magpie.panels`（≤8）**：解析 `slot/file/title`，只认 `agents|usage|settings|provider`，未知槽位、越界路径、缺文件的条目在声明处丢弃（不是挂一个打不开的卡）。`GET /api/v1/market/panels` 一次列出所有启用包的槽位与接管声明。控制台：`usage` → 活动页末尾，`settings` → 插件页「已安装」页签底部（没有面板时不出现），`provider` → 连接卡里按需展开（参考把它放在 provider 编辑器里；本控制台没有独立编辑器，展开卡是等价位置，也避免给每个连接常驻 iframe），`agents` → 插件页「Agent 应用」页签末尾（见下方「补齐」）。面板用同一套沙箱与桥；页面自报高度（上限 2400px）；打不开或 10 秒内没有 `ready` 显示「{name} 停止了工作」+ 重试，周围页面不受影响。
- **菜单项（`actions` + `magpie.onAction`）**：解析 `{id, menu, title, titles}`（id 小写/数字/连字符 ≤40，menu 只认 provider/agent，≤8，重复 id 丢弃）。provider 行与「Agent 应用」行右键出现插件项，点选打开插件页并投递 `{id, provider:{id,name}}` / `{id, agent:{id,name}}`；页面在 `ready` 之后、`onAction` 注册之前收到也会在桥内排队，不丢点击。
- **`magpie.page.replaces`**：可声明 `usage|routing|sessions|library`；`usage` 会让「活动」标签直接打开插件页（页内内联，不是再开一个抽屉）。`routing` 接管「模型与分组」页里的分组与别名区域（模型目录仍保留；控制台没有独立路由页，这是与参考的 IA 差异），sessions/library 属范围外，声明会被保留但不生效。
- **页面选项 = 钩子的选项**：`GET/PUT /pkg-page/{id}/{token}/options` 用页面会话令牌读写 `store.package_options`，也就是中间件/钩子读的那一份；`null` 清除覆盖。之前页面写的是 `localStorage`，页面里改的设置对钩子不可见——这是行为缺陷，不只是实现差异。
- **打开指定文件**：`page/open` 接受 `{file}`，只允许页面入口或声明过的面板文件；越界（`../`、绝对路径）400 `PAGE_FILE_INVALID`，未声明的文件 404 `PAGE_FILE_NOT_DECLARED`。带面板的包不会因此把整包变成可浏览目录。
- **契约**：`/market/panels`、`/market/actions`、`/pkg-page/{id}/{token}/options`（GET/PUT）进生成器；`page/open` 补请求体与 `replaces` 字段。
- **证据**：`tests/page_reads.rs` 新增 3 项（面板/菜单/接管声明与丢弃规则；面板文件白名单与越界；页面选项写入服务端存储、`null` 清除、非对象拒绝）＋ `pages.rs` 单测 2 项；前端 `pluginPanelsAndSheet.test.tsx` 5 项（面板失败回退、高度上报与 2400 上限、已有对话框时不叠开安装 sheet、sheet 未按不装/按下才装、右键菜单投递）。
- **浏览器实测（2026-12-06）**：用本地 npm 目录 + 本地 market 目录安装一个真实走安装/解压/启用流程的 page 包（`@magpie-community/page-panels-demo`：声明 3 个面板、1 个 provider 菜单项、`replaces:"usage"`），在 preview 实例上全程点击验证；测完删除该包与测试连接。
  - 活动页被接管：`#activity` 直接渲染插件页（页内内联，沙箱 + 权限行）；帧内 `calls=0 tokens=0` 来自 `usage:summary` 读取。截图 `.local/w4/activity-replaced-1280-zh.png`、`activity-replaced-1280-en.png`、`activity-replaced-1280-en-light.png`、`activity-replaced-390-zh.png`；375 宽下 `scrollWidth == clientWidth`，无横向溢出。
  - `magpie.openPlugin`：页内按钮打开同名安装 sheet，先显示「不在社区目录中，未经审查」，本地 npm 没有这个包时落到「查不到最新版本；版本未知时安装按钮不可用」且 Install 禁用；全程未安装。截图 `.local/w4/openplugin-sheet-1280-zh.png`、`openplugin-sheet-settled-1280-zh.png`。
  - settings 槽位：插件页底部出现「Demo settings」面板，点「设为 brief」后页内显示 `options={"tone":"brief"}`，服务端 `GET /api/v1/market/packages/{id}/options` 返回 `effective:{tone:"brief"}`——页面写的就是钩子读的那一份。截图 `.local/w4/plugins-settings-panel-1280-zh.png`、`-390-zh.png`、`-1280-en.png`；插件页行内同时显示「在行菜单里添加：查余额 (provider)」。
  - provider 槽位与菜单：接入卡「插件面板」展开「Provider notes」；右键连接卡出现菜单「查余额」，点选打开插件页抽屉，帧内显示 `action=check provider=Browser Fixture`（DOM 证据）。截图 `.local/w4/provider-panel-1280-zh.png`、`provider-menu-1280-zh.png`。
  - **发现（契约行为，已记录）**：不调用 `magpie.ready` 的页面会被面板在 10 秒后判为「{name} 停止了工作」+ 重试——这是参考对面板的约定；测试 fixture 补上 `await magpie.ready` 后恢复。插件作者文档需要写明这一点（见剩余）。
- **补齐（同日）**：`agents` 槽位与 `agent` 菜单项落在插件页新增的「Agent 应用」页签——列出装了 `magpie.agent` 的包（配置按钮复用原流程），行右键出现 `menu:"agent"` 的页菜单项，页签末尾渲染 `agents` 槽位面板；不新开第七个导航项（`navLabels.test.ts` 的六项是契约）。`replaces:"routing"` 接管「模型与分组」页里的分组与别名区域（模型目录仍保留），`sessions`/`library` 仍范围外。插件作者契约写成 `PLUGIN-PAGE-CONTRACT.md`（含 `await magpie.ready`、四槽位、两类菜单、文件与选项规则、本网关差异）。测试：`tests/pluginAgentAndRouting.test.tsx` 3 项（Agent 页签列表/配置菜单、routing 接管时不渲染分组但仍渲染模型目录、无接管时保留分组）。**浏览器实测抓到一个真缺陷**：新增第三个页签后，原来的 `tab === 'installed' ? … : <DiscoverPanel>` 把 `agents` 也落进发现分支，Agent 页签下会同时渲染发现页；已改成显式 `tab === 'discover' ? … : null`，并在测试里加「Agent 页签下已安装搜索框与发现页刷新按钮都不存在」的断言。浏览器复验（同一 preview、三个真实安装包）：「Agent 应用」列出 `Agent demo`，末尾面板读 `providers:list` 显示 `providers=1`；行右键「检查 Agent」打开页面抽屉，帧内为 `action=inspect agent=Agent demo`；「模型与分组」页的分组/别名被 `Routing board` 接管、模型目录仍在。截图 `.local/w4/agents-tab-1280-zh.png`、`agents-tab-390-zh.png`、`agents-tab-1280-en.png`、`agent-menu-1280-zh.png`、`agent-action-page-1280-zh.png`、`routing-takeover-1280-zh.png`、`routing-takeover-390-zh.png`（390 宽均 `scrollWidth == clientWidth`）。settings 面板改到只在「已安装」页签下渲染（发现/Agent 页签不再带出无关面板）。
- **剩余**：`sessions`/`library` 是参考桌面应用的页面，范围外；agent 菜单只覆盖装了 agent 模块的行（这就是本控制台能定义「agent 行」的位置）。

## 2026-12-06（W5 部分 / W6 / W7：选项与用量行同源、冻结条款回扫、剩余项裁定）

- **W5（数据面统一）**：`onUsage` 的通知原先固定带 `options: {}`，且 usage 行里 `cost` 被第二个 `"cost": null` 覆盖（注释还写着「还没有价格表」——已经不成立）。现在按 host 记住 `package_id`，每次用量通知用 `effective_options` 读**同一个存储**（策略、中间件、页面选项读的是它），`cost` 保留记录里的真实值。运行时合并（策略与钩子在同一个 JS runtime 共享模块实例）不做，理由写进 `PLUGIN-GAP` 与 `PARITY-GOAL`：策略模块可以用 Node API，QuickJS 不能；按请求共享还要把 request id 穿过选路层，收益只有「同一包同时导出钩子和策略」这一种写法。
- **W6（需求回扫）**：`REQUIREMENTS-LEDGER.md` 新增 W6 段，逐条核对 §4 的 12 条硬约束（每条给代码/测试证据）、P0–P9 状态与缺口。两处 `127.0.0.1` 受控例外写明：page 本地服务（控制台自己的 UI，不是接入源）与 agent 配置的 Host 缺省回退（正常路径用请求 Host）。P9 明确**未达成**：三条主链路只有 web-glm 有真实调用。
- **W7（剩余项裁定）**：pi 包现在**安装时拒绝**（`PI_PACKAGE_UNSUPPORTED`，测试 `a_pi_package_is_refused_by_name_not_installed_silently`），而不是装完后永远不工作；单文件插件、TypeScript 直跑、决策 API、搜索上游四项的结论与替代写进 `PLUGIN-GAP-2026-12-05.md` §12（搜索钩子本身已可经 MCP 调用，缺的是「标记模型代其他模型搜索」）。
- **证据**：`strategies.rs` 的 host 注册表改为携带包 id；`cost` 重复键删除；`packages.rs` 新增 `pi_package` 与拒绝分支。**校验**：`scripts/build.ps1 -Task verify` 全绿（`build_exit=0`；fmt、clippy `-D warnings`、Rust **732/0**、前端 **221 项 / 32 文件**、契约 **99 路径 / 117 操作**）。W4 的界面证据来自 preview 实例上的真实安装包点击（`.local/w4/`）；测试包、测试连接与本地目录的 market 缓存跑完已删除，只留 `.local/data` 原有内容。

---


## 2026-12-05（网关中间件 P0：进程内 QuickJS 跑 onRequest）

按参考实现（moejs，进程内、编译一次、每请求一个 runtime）落第一段。选进程内而不是复用子进程宿主，是因为逐事件钩子必须微秒级，而行 RPC 往返是毫秒级。

- **发现**：`magpie.middleware`、其别名 `magpie.gateway`，或包里唯一的 `*.middleware.js`/`*.gateway.js`（两个则视为歧义，不猜）。
- **运行**：`rquickjs`（workspace 已有）每个包 **2 个 worker 线程**，每个线程持一个编译好的模块（QuickJS context 不能跨线程）；一次 `onRequest` 是一条消息 + 答复，250ms 中断（`set_interrupt_handler`），64MB 内存上限，`catch_unwind` 兜底，插件把引擎弄崩不会带走网关进程。
- **语义**（与 `magpie.hooks` 相反）：中间件可以改 `model`（改了重新选路）、可 `ctx.reject(status,message)` 直接拒绝（按 agent 协议返回，上游一个字节都不发）、拿 `ctx.options` 与每次请求新建的 `ctx.state`；抛错/超时/返回非对象 → 按「不存在」处理，请求照常（fail-open），计入统计。
- **入口**：Chat 与 Messages 两个入口都在异步 hooks 之后、选路之前跑；拒绝会记一条请求记录（`MIDDLEWARE_REJECTED`）。
- **统计**：`plugin_stats` 增加 `middleware`/`middleware_failures`，插件页显示「中间件 N 次（M 失败）· 平均 X ms」；契约 `InstalledPackage.activity` 补齐——顺带发现它原先只写在 `openapi.json` 里，每次 `openapi.mjs` 重生成都会被覆盖，已移进生成器。
- **测试**：`tests/middleware.rs` 6 项（改 model 重选路、reject 不发上游、抛错 fail-open 且计数、死循环 250ms 被打断、选项到达钩子、Messages 入口同样生效）。
- **P1（同日续做）**：`onEvent` 与 `onResponse` 接在 Chat 入口。`onEvent` 在翻译/去重之后、写出之前跑，按 agent 协议的事件形状；返回对象替换、`null` 丢弃、`undefined` 原样；`export const events` 按事件名过滤，Chat 块没有事件名所以带过滤的中间件不看 Chat 流；预算 50ms，事件计数单独记（`middleware_events`，避免把逐事件调用混进请求级平均）。`onResponse` 在非流式回复写回前跑，返回对象替换整包，`ctx.status` 可见；没有中间件改动时仍发上游原始字节（保留扩展字段与数字格式）。
- **P1 续**：`onProvider` 接进 Chat 候选循环——每个候选发出前跑，body 从 `onRequest` 留下的重新开始，带 `ctx.provider {id,name,account,model,origin}`，只影响该次尝试（测试：首个候选 503，改写只出现在第一个上游，第二个仍是原始 body）。`onAccount` 接在候选发送之前（未解析凭据、未构造 body）：`account.ref` 是 HMAC-SHA256(安装期密钥, 中间件名+provider+账号)，跨重启稳定、每中间件不同、大小写折叠；`{skip:true}` 让过该账号并写入 `account_skipped_by_middleware` 的 skip 轨迹，不冷却。密钥存 `<data-dir>/account-ref.key`，读不出来时用进程内临时密钥并在日志说明。
- **测试**：`tests/middleware.rs` 增至 14 项（新增 `onProvider` 每次尝试独立、`onAccount` 跳过并写入 skip 轨迹）；`middleware` 单元测试 1 项（ref 稳定性/大小写/来源隔离）。
- **未做**：`ctx.account` 回填到同一尝试的后续钩子；Messages 入口的 `onEvent`/`onResponse`（请求侧 `onRequest` 已有）；同一模块里的 `strategies`/`onUsage` 仍走子进程宿主（`magpie.gateway` 会被两边各加载一次，模块状态不共享），合一放在 P3。
- **P1 收尾（Messages 入口）**：`onEvent` 与 `onResponse` 也接到 `/v1/messages`。流式侧把 6 类出站事件（message_start、content_block_start/delta/stop、message_delta、message_stop，含工具块）统一经过 `send_event`，按 Anthropic 事件名过滤，`null` 丢弃后仍视为成功发送；非流式侧在整包写回前跑 `onResponse`，"上游流式、客户端非流式"的聚合路径也接上了。测试：Messages 整包改写、Messages 流式 `content_block_delta` 改写。
- **真实包验收（Messages 入口）**：同一套 `think-tags` 包，走 `/v1/messages` 流式请求（上游返回 `<think>secret</think>hello`），客户端收到的 Anthropic 事件里 `content_block_delta.text` 只有 `hello`；插件统计 `Events 6 (0 failed)`，同请求的 `system-prompt` 显示 `Middleware 1`。
- **校验**：verify 全绿（Rust **718 项 / 0 失败**，契约 95 路径 / 112 操作）；本批无前端界面变化，故未做浏览器走查，行为由线上字节级的集成测试与真实包端到端锁定。
- **`ctx.state` 按请求共享**：中间件 worker 是池化的，状态不能放 JS 全局；用「请求 id 做键 + 同键散列到同一 worker + worker 内 Map 保存」实现——同一请求的所有事件落到同一个 runtime，`think-tags` 这类跨事件暂存文本的中间件才能工作。请求结束（`Journal::finish`，含取消）统一清除，另有 5 分钟 TTL 兜底。
- **P1 测试**：`tests/middleware.rs` 增至 12 项（整包改写、逐事件改写并计数、丢弃事件、`events` 过滤不看无名 Chat 块、跨事件 `ctx.state`）。
- **真实包验收（onEvent）**：从 npm 装 `@magpie-community/middleware-think-tags@0.1.0`（未改一行）并启用；让上游流式回复 `<think>secret</think>hello`，客户端收到的是 `hello`——`<think>` 块被 onEvent 在流式路径上剥掉，靠的正是跨事件共享的 `ctx.state`。插件页显示「Events 2 (0 failed)」，同一次请求里 system-prompt 包显示「Middleware 1 (0 failed)」。
- **真实包验收**：从 npm 安装社区包 `@magpie-community/middleware-system-prompt@0.1.0`（未改一行），启用后发一次 Chat，上游收到的 body 第一位是它的默认系统提示「Reply in the language the user writes in.」；插件页显示「Middleware 2 (0 failed) · 0 ms avg」。过程中发现 `ctx.protocol` 我们用了 `openai-chat`，而参考实现与现成包按 `chat` 分支——已改成 `chat` 并加测试锁定。

---

## 2026-12-06（W3：agent 插件的 YAML / TOML / ENV 配置）

- **新增 `configdoc`**：四种格式的读值与写值统一入口。JSON 仍走保留注释的 `jsondoc`；TOML 经 `toml_edit`（离线加入，0.22.27）：改一个键不动其余排版与注释，对象写成自己的表，标量想覆盖已有表时明确拒绝，**TOML 解析失败的文件一字不动**；YAML 是行级编辑器：替换值保留行内注释、追加缺失的扁平键、新文件可从 patch 建嵌套、已有文件里缺父级的嵌套路径返回 `yaml_parent_missing` 而不是乱插；ENV 保留注释与 `export` 前缀、追加缺失键，嵌套路径明确拒绝。
- **接线**：`prepare_target` 不再拒绝非 JSON；预览的"当前值"按格式读取；apply 按格式写入，文件不存在时用该格式的空文件起手；备份/还原路径不变。
- **测试**：`configdoc` 5 项（TOML 注释与嵌套表/坏文件拒绝、YAML 注释与追加与建嵌套、ENV 注释与追加）；`agent_config` 集成测试把"YAML 不支持"改成真实链路（YAML 文件带注释 → 预览 → apply → 注释保留、模型与新键写入 → restore 原样回滚），另把"不支持格式"改为"TOML 解析失败"这一唯一真实情况。
- **已知边界**：YAML 只做"能看见才改"——已有文件里缺父级的嵌套路径拒绝；注释之后紧跟的值若跨多行（块标量）不在支持范围，会以编辑拒绝而不是重写文件。
- **契约**：无接口形状变化；`verify` 全绿。



- **读数带上按钮**：`auth.usage` 结果里的 `actions` 按参考实现的边界校验（id 小写字母/数字/`_`/`-` ≤40，label ≤40，confirm ≤200，最多 8 个）后随读数一起缓存；`GET …/usage` 返回 `actions`。
- **只允许声明过的 id**：`POST /api/v1/provider-connections/{id}/usage/action` 先核对最近一次读数里的 `actions`，未声明的一律 `422 ACTION_NOT_DECLARED`，不会拿任意 id 去问 vendor；id 格式非法是 400。
- **宿主**：`chathost.mjs` 新增 `action` 操作，`auth.action(getAuth, provider, {id, signal})`，25 秒预算；`{url}` 或 `{message}` 原样返回。
- **界面**：用量卡按声明渲染按钮，`confirm` 先弹确认；`{url}` 用 `window.open(..., 'noopener')` 打开，`{message}` 显示在按钮旁，失败显示错误码。zh/en 文案成对。
- **测试**：`plugin_hooks.rs` 端到端（读数里出现按钮、两个按钮各返回 url/message、未声明 id 422）；前端 `providerConnections.test.tsx`（按钮只在点击后调用、确认句被询问、url 打开新页、message 显示）。
- **契约**：新增 1 条路径与 `UsageAction` schema，**96 路径 / 113 操作**。
- **剩余**：终端/菜单栏的同一入口不存在（桌面专属）；`auth.action` 的结果没有写入活动日志（参考项目也没有）。



### 目标

- 新增 `PARITY-GOAL-2026-12-06.md`：把"符合项目要求 + 参考项目绝大多数功能"落成可验收的工作流（W1–W7）、量化口径（约 66 项能力表，✅ 目标 ≥85%）与明确的**范围外清单**（Library/托盘/TUI/pi 运行时/TypeScript 直跑/单文件插件），每项都要有证据，不允许"应该支持"。

### W1：`provider.models` 播种 models.dev 目录

- **迁移 038**：`catalog_models(provider, model, entry, fetched_at)`，导入价目时同一份 feed 也把每个模型对象落库（单条 ≤8KB）；按 provider 隔离，同 id 不同家的条目互不借用。
- **宿主**：`models` 模式的请求新增 `catalog`，`provider.models` 从它起步而不是 `{}`——插件写 `{ ...provider.models[id], name }` 就能继承 limit/cost/能力，这正是参考项目的行为。诊断端点（按包 + 手填 Key 试模型）没有连接，故不播种并已在注释说明。
- **测试**：宿主测试（`provider_models_is_seeded_with_the_catalogues_entries`）验证 spread 后继承 `context_window/max_output_tokens/reasoning/cost`；存储测试验证 provider 隔离与未知 provider 为空。
- **剩余**：目录只随"导入价目"更新，没有定时拉取；`strategies`/`onUsage` 与中间件仍未共用一个加载器（W5）。



- 找到并通读 `magpie/docs/subsystems/gateway-middleware.md`（实现级，不是作者文档），把关键机制写进 `PLUGIN-GAP-2026-12-05.md` §9.5：moejs + 编译一次 + 每中间件 runtime 池 + 每请求一个 runtime（ctx.state 因此共享）；钩子顺序 onRequest → 选路 → 每候选 onAccount → onProvider → 发送 → onEvent/onResponse；事件按名过滤、`null` 丢弃、压缩回复旁路；预算 250ms/钩子、50ms/事件、1s 加载，失败即「不存在」；账号 ref 是安装期密钥的 HMAC，跨重启稳定、每中间件不同、plan 变则变；plugins.json/文件变化 1 秒内生效；内部请求与嵌套搜索/图片描述不进中间件。
- 更正上一轮判断：进程内引擎不是「从零」——`rquickjs` 已在 workspace（provider host 用它跑 models 钩子），每请求 runtime、中断预算、无 fetch/timer 的沙箱都能对齐；真正的工作量在 ES module loader（仅包内相对导入）、runtime 池与请求生命周期、onAccount/onProvider 接候选循环、事件 writer 包装。最大取舍是 QuickJS 在网关进程内崩溃会影响主进程（moejs 用 Go 内存安全规避），需要内存上限与 panic 隔离。
- 另一处语义更正：`magpie.gateway` 是 `magpie.middleware` 的**别名**，同一模块可同时导出 hooks/strategies/onUsage；我们现在按 `magpie.hooks` 与 `magpie.gateway` 分两个宿主加载，同一文件写两种能力会被拆开跑、模块状态不共享。

---

## 2026-12-05（插件差距复核 + 请求钩子补齐）

### 复核

- 新增 `PLUGIN-GAP-2026-12-05.md`：逐节对照 `usemagpie.ai/docs/plugins` 原文，给出每项的代码证据与状态（已对齐/部分/缺失/不适用）。结论按影响排序：中间件整体缺失（且逐事件钩子与子进程架构冲突）、page 契约不兼容、`provider.models` 不播种 models.dev、`auth.action` 缺失、agent 插件仅 JSON。

### 修正两处「说做了、没做」

- **`/v1/messages` 原来不跑 `onRequest`**：CHANGELOG 之前写「接在 Chat 与 Messages 入口」与代码不符（只有 `chat.rs` 一处调用）。现在 Messages 入口也跑，body 是 Anthropic 形状（钩子拿到的是调用方自己的协议）；`hook_failed` 贯穿 `record/record_failure` 与三个 translator，失败钩子的请求不发 `onResponse`。
- **`ctx.agent` / `ctx.key`**：原来 `agent` 恒为空、`key` 只有 `{id}`。现在 `agent` 取 `X-Magpie-Agent`（网关唯一知道的调用方身份），`key` 为 `{id, name}`（key 的标签，不变量仍是绝不出现 token）。`key_identity_for_token` 一次查询同时取 id 与 label。

### 其它修正

- 钩子选项从「宿主创建时快照」改为「每次调用读取」：改 `magpie.options` 后下一次请求生效，不再需要重启宿主（与参考项目一致）。
- `host_for` 不再需要 `GatewayContext`。

### 测试

- `tests/hooks.rs`：新增 `onrequest_runs_for_the_messages_entry_too`（Anthropic `system` 注入到达上游）、`the_hook_context_names_the_agent_and_the_key`；钩子模块改为按协议注入 system（Anthropic 顶层 `system`，其它 system 消息），计数器断言改为增量（见上一轮说明）。

### page 契约对齐（让现成页插件能跑）

- **权限位置**：参考项目把 `permissions` 写在 package.json 顶层，我们只读 `magpie.permissions`。现在两者取并集（`page_declaration`），否则 magpie 页插件的每个 read 都会被 403。
- **read 名字**：新增 `usage:summary`（`period: today|7d|30d`，UTC 起点，返回 calls/errors/tokens/cost 与最忙 20 个模型，SQL 聚合）与 `providers:list`；旧名字 `usage`/`providers` 等保持不变。
- **bridge**：`magpie.ready` 改为 thenable（`await magpie.ready` 与 `magpie.ready()` 都可用）、补 `magpie.onTheme(fn)` 与 `magpie.theme.{dark,lang,tokens}`（保留 `current`/`onTheme` 旧形状）、`options.set` 1 秒限流；未实现 `openPlugin`（页面按其存在性回退）。
- **测试**：`tests/page_reads.rs` 3 项——顶层 permissions 下 `usage:summary`/`providers:list` 可用且数字正确、未声明的 read 403、非法 period 400、`node --check` 保证 bridge 脚本可解析（字符串里的语法错误会让所有页面白屏）。

---

## 2026-12-05（成本可见性：按调用方金额 + 模型页价目）

- **调用方金额**：`request_agents` 聚合加 `cost_usd`/`priced_calls`；`AgentLoad` 与契约同步。概览「按调用方」在有钱可算时显示「约 $0.003」——谁在花钱，而不只是谁在忙；没有计价调用就不显示，避免读成免费。
- **模型页价目**：`GET /api/v1/provider-connections/{id}/models` 的每个模型多一个 `price`（四个价桶 + `over_200k` + `source: catalogue|models.dev`），由 `prices::priced_for` 解析；页面上是「$3/$15 每百万」的小标签，悬停显示来源、缓存价与 200k 分段价。没有价目就没有标签——空着不等于免费。
- 测试：`tests/insights.rs` 调用方测试补金额断言；`tests/cost.rs` 两个用例各补一次 `GET …/models` 的 `price.source` 断言（目录 vs models.dev）；前端 overview 与 modelsAndGroups 各 1 项。
- 契约：`AgentLoad`/`ProviderConnectionModel` 更新；仍是 **95 路径 / 112 操作**。
- **浏览器实测**：模型页展开 tencent 连接后显示 `$0.3/$1.2 per 1M`（models.dev）与 `$3/$15 per 1M`（目录声明），悬停提示 `From the models.dev price list · Input $0.3 · output $1.2 · cache read $0.06 · Past 200k tokens: input $0.6 · output $2.4`；概览「By caller」的 zcode 行显示 `≈ $0.3024`，与该行 3 次调用合计一致。

---

## 2026-12-05（长上下文计价 + 插件运行统计）

### 长上下文计价（迁移 037）

- models.dev 对 823 个模型给了第二组价格（`cost.context_over_200k`）。没有它，30 万 token 的请求按基础价记账，会低估账单。新增 `model_prices.over_200k`（JSON），导入时解析并随 provider 空行一起比较（价格不同就不生成空行）。成本计算里，prompt（未缓存 + 缓存读 + 缓存写）超过 200k 时**整次请求**改用这组价格——厂商就是按整段提示收这个价，不是只对超出部分。
- 连接目录里插件声明的 `cost` 只有一组价，长上下文价仍取公共快照；两者都缺时按基础价，并在文档里写明。
- 测试：`tests/cost.rs` 新增 1 项（250k prompt × $4/M + 500 × $8/M = 1.004）；`prices` 单测覆盖「分词价随价格一起走」。

### 插件运行统计

- 新增 `plugin_stats`：按（网关实例, 包 id）记录 `onRequest/onResponse/onSignIn` 与选路决策的次数、失败数、耗时、最后错误（≤200 字符）。实例进键是因为一个进程可以托管多个网关（测试就是），否则一个实例的计数会出现在另一个实例的插件页里，也会让断言用别人的流量通过。
- `GET /api/v1/market/packages` 的每个包在有活动时多一个 `activity` 对象；没跑过的包不出现这一行，不显示「0 次」。
- 界面：已安装行显示「钩子 12 次（2 失败）· 平均 4 ms · 完成通知 10 次 · 最后错误 HOOK_CHAIN_TIMEOUT」，`title` 注明「自本次启动以来」。
- 顺带修：`InstalledPackageList.runtime.reason` 在钩子可用时服务端返回 `null`，类型与契约原写 `string`；改为 `string | null`。
- 测试：`plugin_stats` 单测 2 项（分类计数、平均只算计时调用）、`tests/gateway_strategy.rs` 1 项（一次计划读取后包列表出现 `strategies=1`、`last_at>0`、钩子计数为 0）、前端 plugins 2 项（有统计才显示、无统计不显示）。

**测试稳定性**：hooks 测试原来断言「第一个请求」的计数器，而钩子宿主是懒启动的——冷启动（Node 启动 + import 模块）在全套测试并发跑时可能超过单钩子预算，按设计这次请求就不带钩子，于是断言偶发失败。改为先预热宿主、再测增量，并在注释里写明冷启动可能跳过钩子。三连跑稳定通过。

**浏览器实测（真实二进制 + 本地假上游）**：
- 长上下文：同一条 25 万 token 的请求，走 `tencent-tokenhub`（快照里 base 0.3/1.2、over 0.6/2.4）记 `$0.1512`，走 `opencode`（只有一组价）记 `$0.0756`——按整段提示切换价目，不是只加超出的部分。概览汇总 `$0.302667（4/4 有价目）`，模型行 `minimax-m3 $0.3024`、`mock-cached $0.000267`。
- 插件统计：把分组策略改成 `reserve/ceiling` 并读一次计划后，`GET /api/v1/market/packages` 里 reserve 的 `activity` 为 `{strategies:1, strategy_failures:0, average_ms:1}`；插件页显示「Routing 1 (0 failed) · 1 ms avg」，`title` 为「Since this start」。
- 顺带确认：旧快照（迁移前导入）没有 `over_200k`，重新导入后才有——所以“导入一次就永久够用”不成立，这一点已写进文档。

**证据**：verify 全绿；Rust **696 项 / 0 失败**、契约 **95 路径 / 112 操作**。

---

## 2026-12-04（成本：价目与每请求金额）

依据 magpie 官方文档的规则：模型成本是插件在 `models` 里声明的 `cost`（US$ / 百万 token），没声明时用 models.dev 的条目。上一版宿主把 `free/rate` 之后新增的 `cost` 也没有接收，这里补齐。

- **迁移 036**：`requests.cost_usd`；`provider_connection_models` 加四个价格列；新表 `model_prices(provider, model, input, output, cache_read, cache_write, currency, source, fetched_at)`。`backup.ps1` 期望版本 35 → 36。
- **价格来源与优先级**：连接模型目录里插件声明的 `cost` 优先；否则 models.dev 快照里该 `(provider, model)` 的行；再否则「所有 provider 同价」的 provider 空行。同名不同价时不写空行——不拿别家价格冒充。
- **导入**：`POST /api/v1/market/prices/refresh` 拉 `GATEWAY_PRICE_FEED`（默认 models.dev，限制 32 MB / 10 万行），一次事务替换快照；`GET /api/v1/market/prices` 只回报行数/来源/时间。网关不会自己联网取价，界面有「导入 models.dev 价目」按钮（未导入时显示）。
- **每请求金额**：请求结束、usage 已知时按当时价目算一次并写死；缓存读/写按各自单价计，缺缓存单价时按输入单价（提示侧的上限），缺输出单价则金额记为未知而不是猜。`null` 是「没有价目」，`0` 是真实免费。
- **onUsage**：行里新增 `cost`、`cache_read_tokens`、`cache_write_tokens`（magpie 的 usage 行同样带 cost）。
- **接口**：insights 的模型行与总计新增 `cost_usd` / `priced_calls`；概览在占用面板下显示「成本 ≈ $0.0021（2/3 次有价目）」，没有价目时显示导入入口，有价目但本窗口没有可计价调用时说清楚，不显示 `$0.00`。请求详情在有价时显示「成本」。
- **测试**：`tests/cost.rs` 3 项（目录价优先且忽略冲突快照、全局唯一价回退、无价目为 null 且 priced_calls=0）、`prices` 单测 2 项（两种价格写法、feed 冲突不产生空行）、前端 overview 2 项 + activity 1 项。
- **契约**：`/market/prices` 与 `/refresh` 两条路径、`PriceSummary`/`PriceRefresh`、`RequestRecord.cost_usd`、`ModelLoad`/`InsightsTotals` 的金额字段；契约 **95 路径 / 112 操作**。
- **未做**：models.dev 的分段价（`tiers`、`context_over_200k`）不参与计算，只记基础三段价；价目导入是手动的，没有定时任务。
- **浏览器实测（真实二进制 + 本地假上游，1280/390）**：目录声明价 `{input:3, output:15, cache_read:0.3}` + 使用量 input 100（含缓存 40）/output 5 → 成本 `$0.000267`，与手算一致（60×3 + 40×0.3 + 5×15 每百万）；导入前显示「未导入公共价目；目前只统计模型目录自带价格的调用」与入口，点击后 `Imported 12377 prices`，入口消失；`GET /market/prices` 返回 `rows=12377`；早于价目的三条请求仍是 `cost_usd: null`，重新导入没有改写它们；概览「Cost ≈ $0.000267 (1/4 priced)」、模型行「Cost $0.000267」、请求详情「Cost $0.000267」，无价目的旧请求不显示该行；「By caller」显示 zcode 3 次 / claude-code 1 次。
- **浏览器走查发现并修的两处**：①导入入口原先只在「本窗口没有计价调用」时出现——一旦某条调用用了目录自带的价格，公共价目的入口就消失，混合部署无法补齐；改为按快照状态判断（`priceSummary.rows === 0` 就显示）。②这种情况下文案原本写「价目未导入，成本无法计算」，与紧挨着的金额自相矛盾；新增一句「未导入公共价目；目前只统计模型目录自带价格的调用」。③导入成功后刷新价目摘要，入口消失、确认句保留，不再允许重复导入而看不出已经导入过。

---

## 2026-12-04（按调用方归集）

- **SQL 聚合**：`request_agents(since, until)` 按 `COALESCE(agent,'')` 分组，返回调用/成功/失败/取消、输入/输出/缓存读入 token 与最后时间；排序 `调用数 DESC, 命名优先, 名字`——未命名行是兜底，不和用户起的名字并列。
- **接口**：`/api/v1/insights` 新增 `agents[]`（契约新增 `AgentLoad`，`Insights.agents` 为必填）。未命名请求的 `agent` 为 `null`；名字原样返回（入口已限长 64 字节且滤控制字符）。
- **界面**：概览右栏新增「按调用方」面板——标签、调用次数、失败徽标、token 总量；只有未命名请求时显示一行说明而不是一行灰字；窗口内无请求时整块不渲染，避免把「安静」画成「坏了」。
- **测试**：`tests/insights.rs` 新增 1 项（三行聚合、求和等于 totals、命名优先于未命名）；前端 overview 新增 3 项（分行与失败徽标、仅未命名时一行说明、空窗口不渲染）。类型/契约通过。
- **剩余**：`purpose` 维度未单独归集（已在记录里，可按需再加）；成本仍缺。

---

## 2026-12-04（三批改动的验证收尾：verify 全绿 + 浏览器实测）

**verify**：`build.ps1 -Task verify` 全绿——契约 PASS（93 路径 / 110 操作）、Rust 686 项通过、clippy `-D warnings` 无告警、前端 typecheck/test/build 通过。

**verify 过程中被门禁抓到的四个真问题**（都不是新代码的语法错误，而是「之前没跑到」或不一致）：

1. `hooks.rs` 的 `onSignIn` 抑制集合是进程级的，同一进程里多个网关实例（测试就是）会互相「解除抑制」：A 实例的成功把 B 实例的抑制清掉，B 的第二个 401 又通知一次。改为按实例（`data_dir`）+ provider + account 复合键；生产只有一个实例，行为不变。
2. `gateway-storage` 的列名 tripwire（故意钉死 `requests` 表列）没跟上 034/035 两次迁移——它一失败就让 `cargo test` 的 fail-fast 把后面的 insights 测试全部跳过，所以上一个「全绿」其实没跑到它们。补齐 `purpose`/`agent`/三个缓存列。
3. `request_window`（概览的调用条）的 SELECT 漏了 034 加的两列，任何非空窗口都会在行映射处失败；insights 新测试覆盖了这条查询。
4. `chat.rs` 的 `Journal::start` 参数超过 clippy 上限，把「请求级常量」收进 `RequestScope`。

**浏览器实测**（真实二进制 + 本地假上游，1280 与 390、zh/en 截图）：

- 概览页：`缓存命中 40%（120 / 300 prompt tokens）`——三个请求各上报 `cached_tokens: 40`，与 `/api/v1/insights` 返回的 `prompt_tokens=300 / cache_read_tokens=120 / cache_hit_rate=0.4` 一致；没有上报的来源不会出现 0%。
- 请求记录：模型旁显示 `claude-code` + `test` 两个调用方标签；详情里 `调用方 agent / 用途 / 缓存命中 40`，未上报 `cache_write` 时这一行不出现（英文界面为 `Cache read`）。
- 组件页：安装 `@magpie-community/middleware-reserve` 后出现「选项」入口，抽屉显示包声明默认值 `{"ceiling": 80}`，保存 `{"ceiling": 20}` 后提示「已保存，下一次请求生效」，`GET …/options` 返回 `options={"ceiling":20} effective={"ceiling":20}`。
- 顺带修一句英文文案：`This is the override of the package its own magpie.options` → `This overrides the package's own magpie.options`（原句缺谓语/所有格，属 033 的漏改）。

**证据**：截图见会话产物；`/api/v1/requests`、`/api/v1/insights`、`…/options` 的返回在走查脚本里各取了一次原文。

---

## 2026-12-04（提示缓存统计）

- **migration 035**：`requests` 加 `cache_read_tokens`、`cache_write_tokens`、`prompt_includes_cache`。`backup.ps1` 的期望 schema 由 34 改 35（契约会校验两者一致）。
- **解析**：`usage_from_openai` 读 `prompt_tokens_details.cached_tokens`；Anthropic 适配器读 `cache_read_input_tokens` / `cache_creation_input_tokens`；流式帧里的缓存计数也累加。`0` 是真实上报（缓存未命中），缺字段才是未知。
- **为什么多一个 `prompt_includes_cache`**：OpenAI 的 `prompt_tokens` 已含缓存、Anthropic 的 `input_tokens` 不含。没有这个标记，跨来源的命中率会把一类的缓存 token 算两遍。SQL 按每行的约定分别算 prompt 大小（含 Anthropic 的缓存写入），再统一相除。
- **接口与界面**：`/api/v1/insights` 的模型行与总计新增 `prompt_tokens` / `cache_read_tokens` / `cache_write_tokens` / `cache_hit_rate`（无人上报时 `null`，不是 0）；概览页只在有上报时显示「缓存命中 35%（70 / 200 prompt tokens）」，请求详情里出现缓存读写两行、没有上报就不显示。
- **顺带修复**：`request_window`（概览的调用条）的 SELECT 漏了 `purpose`/`agent` 两列，任何非空窗口都会在行映射处失败——`cargo test` 的 fail-fast 让 insights 测试此前没跑到。新增的 insights 测试同时覆盖这个查询。
- **契约**：`Usage`、`ModelLoad`、`InsightsTotals` 同步；`node scripts/contracts.mjs` PASS（93 路径 / 110 操作）。
- **测试**：relay 单测（两种来源的缓存计数与 0/未知的区别）、Anthropic 适配器单测、`tests/insights.rs` 新增命中率与往返用例、前端 overview 2 项 + activity 1 项。
- **剩余**：成本/单价仍缺（只有 token，不算金额）；`auth.calls` 未接。

---

## 2026-12-04（包 options 编辑 + `magpie.hooks` + 调用方标签）

用户要求「先建任务列表，然后逐步执行，不要写一点停一下」。本轮连续做完三件事。

### 包 options 编辑

- **migration 033** `package_options(package_id, options, updated_at)`；**GET/PUT `/api/v1/market/packages/{id}/options`**：返回 `{defaults, options, effective}`——`defaults` 读包自己的 `magpie.options`，`options` 是覆盖（`null` 表示没有），`PUT {"options": null}` 清除覆盖、空对象是显式「什么都不开」，两者不同。非对象 `OPTIONS_NOT_OBJECT`、超过 16 KiB `OPTIONS_TOO_LARGE`。
- **传给运行时**：`strategies::run` 与 `magpie.hooks` 的 `ctx.options` 都用 `effective_options`（覆盖 > 包默认 > `{}`），所以 `reserve` 的 `ceiling` 终于可调。
- **界面**：已安装包若声明了 options 就出现「选项」按钮，抽屉里是 JSON 编辑器（从覆盖或默认值起）、包默认值只读展示、「清除覆盖」。保存前在本地 JSON.parse，非法 JSON 不发请求。
- **测试**：`tests/gateway_strategy.rs` 新增一项（覆盖值改变策略顺序、非对象与超长被拒、清除回到默认）；前端 `tests/packageOptions.test.tsx` 2 项（保存/清除、非法 JSON 不发送）。

### `magpie.hooks`

- **宿主**：`hooks-serve` 模式 + `hookshost.mjs`（模块只加载一次，`onRequest/onResponse/onSignIn` 都可选，支持只导出 `onSignIn`）；入口按 `magpie.hooks` 或唯一的 `*.hooks.*` 解析，重名报歧义。权限与其它宿主一致（读限包目录、禁写、禁网）。
- **onRequest**：在 Chat 与 Anthropic 入口的 body 解析之前跑，能替换 body；模型/`stream`/`tools`/`tool_choice` 与调用方原值比对，**任何一个变了就丢弃该钩子的整次结果**并按失败处理（这一请求不再发 `onResponse`）。`ctx` 带 protocol/model/stream/path/key/query 与 options，未知身份字段按参考项目留空而不是编造。单钩子预算 `gatewayTimeoutMs`（默认 1 s，100 ms–30 s 夹紧），链预算 2–10 s。
- **onResponse**：请求结束后异步通知，内容是 status/model/usage/耗时/是否流式（不传正文，也不碰正在进行的流）。
- **onSignIn**：凭据级失败（`upstream_authentication_failed`）时通知一次，按 provider+account 抑制，成功一次后清除抑制；事件不带 token。
- **测试**：`tests/hooks.rs` 3 项（真实宿主 + 真实 Node + 本地假上游）：onRequest 注入的系统消息到达上游、onResponse 在第二次请求时已计数、改 model 的钩子整次作废、`onSignIn` 两次 401 只通知一次、成功后再失败再通知一次。
- **接线范围诚实标注**（2026-12-05 更正）：当时只接在 Chat 入口——写「Chat 与 Messages」是错的，一直没人复核；Messages 入口的接线与测试在本日补齐（见 12-05 条目）。Responses 入口的 body 是翻译后的形状，暂不跑请求钩子（否则钩子会看到调用方从没发过的形状）。

### 调用方标签（purpose / agent）

- **migration 034** 给 `requests` 加 `purpose`、`agent` 两列；`X-Magpie-Agent` / `X-Magpie-Purpose` 在三个入口读取，最长 64 字节、控制字符或空值丢弃（HTTP 层本身也会拒绝含控制字符的头，这一层是纵深防御）。
- **记录与界面**：请求记录里可见；活动页在模型旁显示两个小标签，详情里各一行；契约 `RequestRecord` 同步。
- **测试**：`tests/attribution.rs`（两个请求：带标签的记上了、80 字节的被丢弃）；前端 `tests/activityLayout.test.tsx` 新增一项（标签在模型旁与详情里）。

**证据**：`verify` 全绿，契约 **93 路径 / 110 操作**。前端 3 个测试文件（activity/options/hooks 相关）全过。

---

## 2026-12-04（provider 工厂的常驻侧车：定时器负载上报）

用户原话「可以」，接的是「provider 插件常驻」。这一轮做的是**工厂侧车**，不是把请求搬进常驻进程——理由写在最后。

- **为什么不是「请求也常驻」**：B 型 chat 现在是每请求一个隔离子进程（流式帧、`savedAuth` 回传、按账号隔离都靠它）。把请求搬进一个共享常驻进程要重做流式多路复用与凭据并发语义，风险远大于收益；而缺的那件事——**工厂自己的定时器**——不需要请求共享进程。所以：请求保持隔离，工厂另起一个常驻侧车。
- **侧车做什么**：`gateway-provider-host provider-timer <dir>` 转发一个 Node 子进程，子进程 `providerserve.mjs` 导入包、调用每个导出的工厂一次（传 `{client, magpie, getAuth:null}`），然后把事件循环留给工厂的 `setInterval`；`input.magpie.load` 与 chat 宿主是同一份实现（字符串 provider、对象 loads、0–10000 夹紧、null=未知、一次最多 1000 条、返回条数），报告仍然只走 stderr 的 `GW-LOAD` 行。带父进程看护（5 秒探测）。
- **生命周期**：`packages::enable` 启动、`disable`/`remove` 停止、`rollback` 与换版本时停旧起新（`stop_other_versions` 按包名清掉其余版本）、`gatewayd` 启动时对已启用的 provider 包补起（`start_enabled`）。侧车只对 `kind=provider` 的包启动，工具/页面包不受影响。
- **控制面**：`provider_timer` 模块按物化目录登记侧车；stderr 线程把 `GW-LOAD` 直接交给 `Metrics::apply_report`，所以负载表、`GATEWAY_BUSY_LOAD_PERCENT` 与「繁忙排后」自动生效，无需请求参与。
- **测试**：`tests/provider_timer.rs` 一项（真实宿主 + 真实 Node）：装一个工厂里 `magpie.load` + 每 100 ms 重复的 provider 包 → `enable` 后负载表收到 42；`disable` 后清空负载、等 600 ms 仍为空（证明定时器随侧车停止）。
- **真实运行抓到的 bug**：`entry::resolve` 返回的是**绝对路径**，而 `providerserve.mjs` 又 `join(dir, entry)`，得到 `dir\dir\index.mjs`，Node 报 `MODULE_NOT_FOUND`，侧车静默不工作。手动跑一次宿主就看见了；现在绝对路径直接使用。
- **诚实说明的代价**：工厂运行两次（侧车里一次、请求进程里一次），所以工厂为 fetch 准备的内部状态不跨进程共享；一个负载上报/心跳没问题，一个工厂级缓存不行。这条写进了 README 而不是藏着。
- **剩余**：① 请求仍每请求一个进程，常驻的只有工厂；② `magpie.hooks`（onRequest/onResponse/onSignIn）与 `auth.calls` 未接；③ 包 `magpie.options` 无编辑入口。

---

## 2026-12-04（常驻宿主：路由策略不再每次起进程 + `onUsage`）

用户原话「可以」，指的是先做常驻宿主、再进第 6 批。这一轮落地**网关模块**的常驻宿主（路由策略 + `onUsage`），provider 插件的常驻留到下一步（原因见下）。

- **常驻是「每包一个进程，模块只加载一次」**：`gateway-provider-host gateway-serve <dir>` 这个模式把 Node 子进程的 stdin/stdout/stderr 双向转发给网关；权限模型仍只在一个地方实现（读限包目录、禁写、禁网）。控制面新增 `gateway_rpc`：写线程 + 读线程按 `id` 回包、`call(budget)`、`notify`（队列满即丢）、超时即 kill。协议是每行一个 JSON：`{"id":7,"op":"run",…}` → `{"id":7,"ok":true,"order":[…]}`；另有 `list`/`usage`/`ping`。
- **超时只损失一次调用**：`CALL_BUDGET=2 s`（进程边界内，不是 magpie 的 20 ms；先设 500 ms，并行测试下出现假超时，改为 2 s）；超时杀死宿主，下一次 `host_for` 检测到不存活就重开。测试用「挂 5 秒的策略」验证：第一次计划回落并带原因，改回正常策略后计划立刻正确。
- **冷回退仍在**：包没有物化目录（测试、或装了没启用）时退回「一次决策一个进程」，行为不变。
- **`onUsage` 接上**：同一模块导出的 `onUsage(row, options)` 会收到**每个已完成请求**的用量行——两个入口的 `finish`/`record` 都调用 `strategies::report_usage`，字段是 `request_id/provider/source/account/key/model/input_tokens/output_tokens/total_tokens/ms/ttft_ms/status/error`，`cost` 为 `null`（价目表还没有，不编 0）；不含提示词、正文与错误文本；通过 `notify` 异步送达，队列满则该行丢弃（与参考项目一致）。
- **测试**：`tests/gateway_strategy.rs` 从 3 项扩到 5 项——新增「模块状态跨调用保留」（`onUsage` 累计数改变下一次排序，一次性进程会永远从 0 开始）、「挂死→杀→重启后仍可用」。写测试时抓到一个真 bug：`gateway-serve` 在 spawn 之后立刻删了 runner 脚本，Node 还没读到，报 `MODULE_NOT_FOUND` 并以「模块加载失败」的假象回落；现在等子进程退出后再删。
- **真实包证据**（`@magpie-community/middleware-reserve@0.1.0`，真实网关、临时数据目录）：同一个分组连续三次取计划，**首次 556 ms（冷启动：起进程 + 导入模块），第二次 9.9 ms、第三次 8.9 ms**；三次都把订阅账号排在 key 车道之前，`strategy_fallback` 为空。
- **健康页与文案**：limitations 里「每次决策起一个进程」已经不准确，改为「宿主常驻、模块只加载一次，一次决策是一次跨进程往返（预算 500 ms），仍不是进程内 20 ms」；README 同步写清常驻、超时重启与 `onUsage`。
- **剩余**：① provider 插件（B 型）仍是每次调用一个子进程，所以插件自己的 `setInterval` 不会跑——`input.magpie.load` 的定时器上报要等 provider 宿主常驻；流式帧与 `savedAuth` 让那一步比这里的行协议复杂得多，我不想在没把握时动它；② `magpie.hooks`（onRequest/onResponse/onSignIn）与 `auth.calls` 仍未接；③ 包的 `magpie.options` 仍无编辑入口，策略以默认 options 运行。

---

## 2026-12-04（第 5 批续：模型负载上报 + 忙碌排后 + 插件路由策略）

用户原话「可以，然后再增加插件路由功能」。两项都按参考项目的真实契约做，并逐条对照了原文（`input.magpie.load`、`*.gateway.js` 的 `strategies`）。

### 模型负载上报（`input.magpie.load`）

- **宿主**：`chathost.mjs` 给插件的 factory 与 `auth.loader` 都传入 `input.magpie`；`load(provider, loads, {account})` 按契约校验（provider 必须是字符串、loads 必须是对象，否则 `TypeError`；数字夹紧到 0–10000、`null` 保留为未知、字符串/NaN 丢弃、一次最多 1000 条、返回接收条数）。
- **通道**：报告写成 `GW-LOAD {json}` 到 **stderr**，不进入 stdout 的帧协议（参考项目也把插件输出导到 stderr）。同时把插件的 `console.log/info/debug` 重定向到 stderr——在此之前，插件一句 `console.log` 会插进帧流被当成帧读，最坏可以伪造一条 `ok`。
- **转发**：`gateway-provider-host` 的 chat 路径把 node 的 stderr 中带标签的行转到自己的 stderr；控制面 `package_chat` 以管道读取，`PackageChat.loads` 交给 `run_package_chat`，由一个后台阻塞任务写入 `Metrics`。
- **表与语义**：`Metrics::report_load/clear_load/load_of`，按模型名小写匹配，`model@256k` 回落到 `model`；**5 分钟**过期（与 magpie 相同），过期即未知、不是 0；夹紧 0–10000。
- **排序**：`Seat.busy` 由上报值与 `GATEWAY_BUSY_LOAD_PERCENT`（默认 0=关）比较得出；`arrange` 末尾的降级键变成 0=空闲、1=繁忙、2=冷却中，即「繁忙排在空闲之后、冷却之前」。没有上报时行为与之前完全一致。`plan` 预览新增 `load`/`busy`，界面显示「繁忙 xx% / 负载 xx%」，并说明为什么排在后面。
- **测试**：`tests/package_chat.rs` 新增一项（真实宿主 + 真实 Node）：factory 与 loader 各上报一次、非法 provider 抛错、字符串被丢弃、`null` 保留、**报告不出现在 stdout**；`metrics` 两项（新鲜期、大小写与 `@` 后缀、清空、阈值解析）；`routing` 两项（繁忙排在空闲后/冷却前、同段内保持策略顺序）；`tests/busy_routing.rs` 一项（组计划：90% > 阈值 80 时排后，80 不算，清空恢复，阈值关时只显示不排序）。前端契约与类型同步。

### 插件路由策略（`magpie.gateway`）

- **契约**：包用 `magpie.gateway` 或 `*.gateway.js` 导出 `strategies = { <name>: (pool, seats, options) => [indexes] }`（也接受 `{ order }` 对象）；组里用 `<包短名>/<策略名>` 命名（如 `reserve/accounts-first`）。`GET /api/v1/strategies` 列内置与已启用包声明的策略；保存分组时校验该策略确实被某个已启用包声明，拼错直接 400 而不是静默变成列出顺序。
- **执行**：宿主新增 `gateway` 命令与 `gatewayhost.mjs`（内嵌，只读包目录与两个临时文件、禁网），每次决策起一个子进程，总预算 2 秒；返回**必须是排列**（同一成员一次、不增不减），否则按列出顺序。策略之后仍走同一个 `demote`：繁忙与冷却无条件排后。
- **座位字段按真实包的单位**：`middleware-reserve` 的源码写明 `used` 是 **0–100 的百分比**、`account` 只在订阅账号时为真。因此 `Seat` 新增 `account: Option<String>`（取连接的 `credential_ref`）与 `used_percent`（由 `left_share` 换算，`spent` 为 100，未知为 `None`）；`soon`=到期时间，`pace`/`tokens` 本网关不跟踪，如实为 `null`（不回填 0）。
- **失败可见**：抛错、超时、非排列都回落到列出顺序，`plan` 的 `strategy_fallback` 带原因，界面显示「插件策略未生效，当前按列出顺序：…」。
- **界面**：策略下拉新增「插件路由策略」分组；已保存但对应包已停用的策略仍保留为可选项（否则打开分组会静默改策略）。
- **文案与健康页**：原来的 limitations 写着「插件路由策略未执行」，现在不成立，改为「已执行，但在隔离子进程里：每次决策起一个进程，达不到进程内 20 ms 预算；超时/非排列按列出顺序」。
- **测试**：`tests/gateway_strategy.rs` 3 项（真实宿主 + 真实 Node：发现 `demo/reverse`、计划按策略倒序、抛错回落并带原因、非排列被拒）；前端 `tests/strategyPicker.test.tsx` 3 项（下拉含插件策略并按 id 保存、包消失时仍可选中、计划显示回落原因）。
- **真实包验收**：从 npm 装 `@magpie-community/middleware-reserve@0.1.0` 并启用后，`/api/v1/strategies` 返回 `reserve/ceiling` 与 `reserve/accounts-first`；把「key 车道在前、订阅账号车道在后」写进组，选 `reserve/accounts-first`，`plan` 把**订阅账号排到第一位**、`strategy_fallback` 为空。
- **剩余**：① 策略每次决策一个子进程（数百毫秒），没做常驻宿主，因此达不到 magpie 的 20 ms——这是隔离模型的代价，已写进健康页；② 包的 `magpie.options` 还没有编辑入口，策略以默认 options 运行（`middleware-reserve` 的 `ceiling` 因此固定 80）；③ 同一模块里的 `onUsage` 尚未接入（属于「插件自报用量」）。

---

## 2026-12-04（按用户质询复核参考项目：MCP 地址/工具短名/工具预算）

用户原话「参考项目是这样处理的吗」。逐条回到 `usemagpie.ai/docs/plugins` 与 `magpie_docs/` 核对，发现三处**确实没按参考项目处理**，已改：

- **MCP 地址**：参考项目的服务器地址是 `/mcp/magpie/tools`（Streamable HTTP）。我们只开了 `/mcp`，照它文档配过来的客户端会 404。现在两个地址是同一个处理器，契约里各有一个 operationId。
- **工具名**：参考项目是 `<插件短名>_<tool>`，短名 = 去掉 `@scope/` 与 `agent-`/`tools-`/`middleware-`/`page-`/`search-`/`routing-` 前缀（`@magpie-community/middleware-model-map` → `model-map`）。我们原来用完整包名（`@magpie-community/tools-calc_eval`）。现在列表用短名（`calc_eval`），调用时短名与完整包名都接受；两个包短名撞车返回 `TOOL_NAME_AMBIGUOUS`，不随便挑一个。
- **单工具预算**：参考项目给一个工具 55 秒。我们的 `package_hook` 一律 25 秒，一个合法的慢工具会被当成「工具不存在」。现在 `toolcall` 55 秒，其它钩子仍 25 秒（middleware 在请求路径上，不能被一个钩子拖 55 秒）。
- **证据**：`tests/mcp.rs` 新增 1 项（`@magpie-community/tools-calc` → `calc_echo`，短名/全名都能调，`/mcp/magpie/tools` 能 initialize）；原有 9 项测试包名不带前缀，行为不变。真实二进制复测见下条。

**仍未按参考项目处理、且已在上一节说明原因的**：插件路由策略（参考项目跑在进程内 moejs、20 ms 预算，我们每次调用一个子进程，达不到）、`input.magpie.load` 负载上报（参考项目由插件定时器上报、5 分钟过期）、`magpie.hooks` 的 onRequest/onResponse/onSignIn、`onUsage` 与 `auth.calls` 自报用量。这几项不是「参考项目也做不到」，而是**我们的宿主模型不同**；上一版小结里的措辞不准确，特此更正。

---

## 2026-12-04（第 5 批，第一批：账号发现 + 登录态判定）

计划第 5 批按价值排序，本轮交付前两项；其余四项是插件运行时特性，见下面的「剩余」。

- **`GET /v1/magpie/accounts`（新）**：字段照 magpie 的列表给——`id`、`pin`（`<provider>/<id>`）、`kind`（`account`/`key`/`none`）、`label`、`user`、`plan`、`on`。本网关的账本就是连接：绑定了订阅账号的连接是 account，自带凭据的是 key（用连接 id，绝不是密钥），匿名车道是 none。`user`/`plan` 本网关没有这类事实，如实为 `null`，不编。任何 `id` 都不是凭据。
- **pin 的形态**：`x-gateway-account` 现在同时接受列表给出的 `<provider>/<id>` 与裸账号 id；前缀与连接 provider 不符时仍按原 id 处理（于是得到 `ACCOUNT_NOT_FOUND`），不会因为带前缀就放行别人的账号。
- **`X-Magpie-Sign-In`**：三个客户端入口的错误响应统一带这个头。`expired` = 凭据被拒（刷新后仍 401）；`kept` = 账号没问题、只是这个模型不服务或无权限（model-level 401 / 403）；其它错误（传输、超时、请求被拒）**不带**，因为网关确实不知道。流式响应在头发出去之后无法追加这个头，所以只对非流式失败生效。
- **顺手修一处顺序缺陷**：账号 pin 原先在 `connection_transport`（读凭据、解密）**之后**校验，于是一个「pin 指错人」的客户端错误会被一个无关的 vault/传输错误盖住。现在两个入口都先校验 pin 再解析凭据，错误码说的是真正的问题。
- **证据**：`tests/magpie_accounts.rs` 3 项（列表的 kind/pin/label 与「不含密钥」、列表给的 pin 被接受、别家 provider 的 pin 仍 404）；`tests/failover.rs` 新增 3 项（model-level 401 → `kept`、凭据被拒 → `expired`、传输失败不带头）；契约 **90 路径 / 106 操作**。全量 `verify` 退出 0。
- **剩余（本批未做，逐条说明原因）**：
  1. **插件自报用量（`magpie.usage`）与外部调用（`auth.calls`）**：需要宿主把插件在 fetch 里上报的事件转成正式记录，并把「插件自己发给厂商的调用」去重入账。这是宿主协议改动，不是配置；本轮未动。
  2. **模型负载上报 + 忙碌排后**：插件通过 `input.magpie.load` 上报；需要 `chathost` 上报通道、`Metrics` 的负载表、`Seat` 的负载字段与排后规则。设计已明确，本轮未实现。
  3. **插件自带路由策略（`magpie.gateway`）**：与产品既定限制冲突——宿主为每次调用单进程，满足不了 magpie 的 20 ms 策略预算；`health` 的 limitations 已如实声明「插件路由策略未执行」。要做就得先改宿主架构，不作为本批补丁。
  4. **搜索复用登录态 / 异步网关钩子（`magpie.hooks` 的 onRequest/onResponse/onSignIn）**：需要新的钩子文件解析与「每请求一次、失败回滚」的语义；本轮未动。

---

## 2026-12-04（第 4 批：真 MCP server + 从 agent 插件配置本机应用）

计划第 4 批。两项都先读了参考项目的真实契约再动手，没有按我原先的猜想实现。

### 4.1 MCP server（`POST /mcp`）

- **协议**：Streamable HTTP、JSON-RPC 2.0、**无状态**（不签发 `Mcp-Session-Id`）。支持 `initialize`（只声明 `tools`，`listChanged:false`）、`ping`、`tools/list`、`tools/call`；其余方法 `-32601`，解析失败 `-32700`，非法请求 `-32600`，批量请求明确拒绝。无 id 的通知返回 202 空体。`GET /mcp` 405（没有服务端主动消息），`DELETE` 也不做（没有会话）。
- **鉴权**：与其它客户端入口同一把 Bearer 访问密钥（`auth::guard` 既有规则），不是 admin token。
- **工具来源**：与 `/api/v1/mcp/tools` 共用 `plugin_tools::{tool_entries, call_tool}`，所以 REST 与 MCP 不可能给出不同清单。工具失败**写在结果里**（`isError:true` + 稳定错误码），不是 JSON-RPC 错误——调用方 agent 要能看到原因。
- **边界**：网关只在客户端调用 `tools/call` 时执行工具（隔离 Node 宿主），从不替模型发起调用（REQUIREMENTS §4.12）。
- **证据**：`tests/mcp.rs` 9 项（initialize 能力声明、未知版本回落、通知 202、未知方法/坏 JSON/批量、版本头、GET 405、真实 tools 包 list+call、失败在结果里、缺密钥 401）。**真实二进制 + 真实 npm 包**：装上 `@magpie-community/tools-calc@0.1.0` 并启用后，`tools/list` 返回 3 个工具，`tools/call` 计算 `2^64` 得到 `18446744073709551616`，未知工具返回 `isError:true` + `TOOL_NOT_FOUND`。
- **剩余**：工具声明的 `args` 只是示例而不是 JSON Schema，所以 `inputSchema` 用开放对象（不伪造更窄的 schema）；`resources`/`prompts` 不声明也不回应。

### 4.2 agent 插件写配置（预览 → 确认 → 备份后逐键写入）

- **先纠正我自己的设计**：计划里写的是「在隔离 Node 里拦截 fs 写入」，但参考项目的真实契约是**声明式**的——`connect({gateway, models})` 返回要写的键值，写入由宿主做（`usemagpie.ai/docs/plugins#agents`）。按真契约实现：宿主只运行 `connect`，读权限限包目录+两个临时文件，**写与网络均禁止**；Rust 侧负责算差异、备份、写入。
- **宿主**：`gateway-provider-host` 新增 `agent` 命令与 `agenthost.mjs`（内嵌），入口解析 `package.json` 的 `magpie.agent`，否则包根唯一 `*.agent.js|mjs`（多个即报歧义）；运行 10s 超时；物化目录存在就用它（有 `node_modules`），否则回退 tarball。
- **写文件不覆盖整份**：新增 `jsondoc.rs`——按字节区间定位键值、原地替换/插入，跳过 `//` 与 `/* */` 注释、允许尾逗号，保留用户的键序、缩进与注释；新增中间对象时整链插入。6 项单测覆盖替换、插入、空对象、尾逗号、拒解析与读取。CRLF 文件写回时保持 CRLF。
- **三个端点**（admin）：
  - `preview`：列每个文件的 `path/format/supported/reason/exists` 与每个键的 `current → next`，附 `paths_hash`（排序后的 `<file>|<key>` 的 SHA-256）、`not_applied`（Library/launch/base）、`warnings`（未选模型）。**不写任何东西**。
  - `apply`：`confirm:true` + `paths_hash` 缺一不可；哈希不符 `AGENT_PREVIEW_STALE`；任一文件不受支持则整次拒绝（`AGENT_FILE_UNSUPPORTED`），不写半套。写入前逐文件备份到 `<data_dir>/backups/agent-<pkg>-<agent>-<ts>/` 并写 `manifest.json`（路径、是否原本存在、写入内容 sha256）；随后生成或**轮换**该包的专用访问密钥（同一包重复写入只有一把 key）；侧车 `<data_dir>/agents/<pkg>.json` 记录 key 与备份位置。
  - `restore`：`confirm:true`；原本存在的文件按备份还原，原本不存在且内容仍是网关写的那份则删除，被用户改过则保留并报告；删除专用密钥与侧车。
- **路径边界**：`~`/`$VAR` 展开后必须是绝对路径、无 `..`，且**规范化后仍在用户主目录内**（`path_outside_home`）；符号链接逃逸由“规范化最近的已存在祖先”拦住。只处理 JSON/JSONC；YAML/TOML/env 显示 `format: …` 原因并拒绝整次写入；无法解析的 JSON 也拒绝（`unparsable_json`），不猜。
- **界面**：已安装行在包声明 agent 时出现「配置本机应用」，抽屉按文件列出键/当前值/写入值、不支持原因、不写的部分、模型选择（模型清单来自预览），「确认并写入」按预检禁用，「恢复原配置」。键值经控制台 `sanitize()`，真实密钥在界面里始终是 `[REDACTED]`；占位符用单 token `(created-on-apply)`，避免被截成半句。
- **证据**：Rust `tests/agent_config.rs` 7 项（预览不写、缺 confirm/错哈希、写入只动确认的键且保留用户键、恢复逐字节、删除自建文件、YAML 拒绝、越界路径拒绝、重复写入只轮换一把 key）；`jsondoc` 6 项；前端 `tests/agentConfig.test.tsx` 5 项（按钮条件、预览清单、带哈希写入、不支持即禁用、恢复）。**真实浏览器 + 真实 agent 包**：把社区仓库的 `kilo.agent.js` 打成包装上，抽屉显示 `~/.config/kilo/kilo.jsonc`、`model` 与 `provider.magpie` 两个键的当前值/写入值、Library 不写；1280 英文与 390 中文截图确认可读、无横向溢出。**只做了预览，没有在真实主目录点写入。**
- **剩余（诚实标注）**：① 只支持 JSON/JSONC，36 个社区 agent 里 2 个 YAML、1 个 env 只能预览不能写；② Library（instructions/MCP/skills）、`launch`/`base` 包装、`own` 自定义模型选择器未实现，预览里逐条说明；③ `merge` 已按成员合并，`startup` 的 model+keys 已写，但没有做 `base` 文件语义；④ 没有做 per-agent 的 CLI 启动包装（`magpie <id> run` 之类）。

---

## 2026-12-04（第 3 批：图片/多模态 + `/v1/responses` 入口）

计划第 3 批。两件事一起做，因为它们共用同一处形状改动：消息内容从「只有字符串」变成「字符串或 part 数组」。

- **内容形状**（`gateway-domain`）：`MessageContent` 新增 `Parts(Vec<ContentPart>)`，`ContentPart::{Text, Image{url, detail}}`。序列化与 OpenAI 的两种写法一一对应（`{"type":"text","text"}` / `{"type":"image_url","image_url":{url,detail}}`），反序列化对**未知 part 类型、part 内的未知字段**直接报错——不静默丢弃，因为丢掉一个 part 就等于换了调用者的问题。字符串/null/缺失三种旧形状保持不变，`multipart_content_round_trips_and_keeps_part_order` 断言逐字节往返、part 顺序不变。
- **校验落在会转发的地方**（`gateway-relay::validate_request`）：一个 user 轮最多 32 个 part、一张请求最多 16 张图；文本累计 1 MiB；`detail` 只接受 `auto/low/high`；图片 URL 只接受 `https://`、`http://` 或格式正确的 `data:image/…;base64,…`。`file:`、裸路径、非 base64 的 data URL 一律 400——网关从不替调用方去 fetch 或解码。system/developer/assistant/tool 轮不接受 part（tool 结果本身是文本）。
- **平台不支持时发请求前拒绝**：`PlatformAdapter` 新增 `accepts_images()`（默认 `false`），只有 Anthropic 适配器声明 `true`。`send_with_profile_and_body` 在 `prepare`（可能发网络请求）**之前**判断，返回 `image_not_supported_by_platform`。此前每个文本适配器都在 `_ => String::new()` 里把图片变成空串——请求照发、图片消失、答案答的是另一个问题。
- **Anthropic 双向映射**：出站适配器把 `data:` 图变成 `{"type":"image","source":{"type":"base64","media_type","data"}}`，远程 URL 变成 `{"type":"url"}`，顺序与 part 一致，`detail` 不伪造。入站 `/v1/messages` 接受 `image` 块（base64 里的换行会被去掉，再拼成 data URL；`file` source、非 image media_type、缺 data 一律拒绝）。带图的一轮会合成**一条** user 消息（Text/Image 按序），拆成多条会让模型以为图是单独发来的。
- **`UNSUPPORTED_CONTENT_PART`**：`chat` 入口先取原始 JSON 再转 canonical，失败时扫描是否含未知 part 类型，是则返回这个稳定码而不是笼统的 `INVALID_CHAT_REQUEST`。
- **`POST /v1/responses`（新，`responses.rs`）**：请求翻译成同一个 `CanonicalRequest`，因此选路、降级、冷却、凭据、attempt 账本与 Chat 入口完全一致。范围**只有文本与 function tools**：
  - 入站：`input` 字符串或条目数组（message / `function_call` / `function_call_output`），`instructions` 变 system 轮，`input_image` 变 canonical 图片 part；扁平 function tool 翻译成 Chat 的嵌套形状。
  - 出站：`output[]`（`message` 的 `output_text`，或 `function_call` 项）+ `output_text` + `usage`。
  - 流式：`response.created` → `response.output_item.added` → `response.content_part.added` → `response.output_text.delta`… → `*_done` → `response.completed`；上游是网关错误帧时发 `response.failed`。**不发 `[DONE]`**（Responses 协议没有这个哨兵），也不伪造没发出的事件。
  - 明确拒绝：`previous_response_id`、`store:true`（网关不保存响应状态，接受就等于悄悄开新会话）、非 `function` 工具（web_search 等无法用 canonical 表达）、未知字段。
- **顺手修掉一处日志不诚实**：`Journal` 原来把 route 写死成 `/v1/chat/completions`，`/v1/responses` 复用同一条执行路径后，请求记录与 reqlog 会把入口写错。现在 route 作为参数贯穿 `execute_attributed`/`Journal::start`，三个入口各自署名。
- **文案回扫**：前端 `textOnly`（健康面板的运行时说明）原写「暂不支持图片」，与新生事实相反，中英同步改为「图片只转发，不解码、不落盘；音频等其它类型会被拒绝」；`README.md` 与 `OPERATIONS.md` 的「不提供图片 / 当前离线列表含图片」一并改掉，并把已经存在的订阅刷新从「不支持」列表移除。
- **证据**：
  - `scripts/build.ps1 -Task verify` 退出 0；契约 **PASS 85 API paths / 101 operations，30 正例 / 85 负例**（新增 `/v1/responses` 与 `ContentPart`，负例含「未知 part 类型」「part 字段封闭」「detail 枚举」「assistant 不接受 part」「tool 结果只能是文本」）。
  - Rust：domain 新增多模态往返测试；relay `local_upstream` 新增「图片原样到达通用上游」「文本适配器在发请求前拒绝」；Anthropic 适配器新增出站映射与 `accepts_images` 断言；control 新增 `tests/multimodal.rs` 4 项（OpenAI parts 逐字节透传、Anthropic image 块→canonical、未知 part 码、`file://` 被拒）与 `tests/responses.rs` 8 项（非流式对象、工具映射、工具调用输出项、function_call 回放、流式事件序列且无 `[DONE]`、两种拒绝、未知字段拒绝）。clippy `-D warnings` 全绿。
  - **真实二进制**（临时数据目录 + 本地假上游，非进程内）：`/v1/chat/completions` 带 `image_url` → 上游 body 原样含 `{"detail":"low","url":"data:image/png;base64,AAAA"}`；`/v1/responses` 非流式返回 `output_text="hello world"`、`usage.total_tokens=5`；流式事件顺序与测试一致；`previous_response_id` 返回 `UNSUPPORTED_PROTOCOL_FIELD`；`/v1/messages` 带 base64 image 块 → 上游收到 `image_url` part，回答按 Anthropic 形状返回。
  - **浏览器**：概览页运行时说明在中文显示新文案；切英文后 1280/390 两个宽度截图确认可读、`scrollWidth == clientWidth`（375/375，无横向溢出）。390 宽首次截图超时一次（已知的窄屏绘制伪影），等待后重试成功。
- **剩余（诚实标注）**：① 「支持图片」取决于上游：通用 OpenAI-compatible 透传与 Anthropic 适配器成立，其它内置适配器一律在发请求前拒绝——没有逐平台验证过图片；② Responses 不含 `reasoning`/`web_search`/`code_interpreter` 等平台侧工具与 `include` 类扩展，未知字段直接拒绝；③ 流式工具调用只发 `function_call_arguments.delta` 与最终 item，不发上游没提供的中间事件；④ 三条新能力仍未做真实平台调用（第 7 批，需要账号）。

---

## 2026-12-03（第 2 批：降级链真的生效；401 刷新分支原来从未执行过）

用户批准的计划第 2 批：「首字节前失败换下一个候选 / 401 跨账号重试 / 模型级 401 ≠ 凭据失效」。

- **原来的行为**：`plan_group` / `plan_route_target` 只在**选路时**跳过不可用成员；一旦请求打到一个坏上游（503、限流、凭据被拒），就直接失败，配置里排好的第二个成员从未被使用。降级链只是界面上的一个列表。
- **选路改成「给出一整条有序计划」**：新增 `routes::plan_targets` —— 显式 `model@pc_...` → 单个；别名链 → 链序，**未冷却的在前、冷却中的按恢复时间排在后面**（原来是「两遍扫描只取一个」，现在同一套规则产出整条链，且不再重复记录 skip）；组 → `plan_group` 的完整顺序；直接匹配 → 单个。`select_source_recording` 改为取 `plan_targets` 的第一个（后因无调用者删除），两个入口共用同一套顺序。
- **执行侧改成「准备一个候选 → 执行一个候选 → 按下一条计划继续」**：`chat.rs` 拆出 `prepare_target`（transport/凭据/账号 pin/协议档案/聚合判定）与 `run_target`（原单目标执行的全文），外层按计划循环。`anthropic.rs` 同构拆出 `prepare_forward` 并在 `forward` 内循环。**一个请求仍然只有一条请求记录**：journal 在第一次准备后创建，换候选时 `retarget` 只改 source/model 并换占用计数，中间失败的成员写进 attempt 账本与 skip 轨迹，不产生「同一 request_id 两条记录」。
- **什么情况才换候选（`execution::failover_eligible`）**：以 relay 自己的 `retryable` 为准，另加三个「说的是账号/套餐、不是这次请求」的码：`upstream_authentication_failed`、`upstream_model_unserved`、`upstream_quota_exhausted`。一个 400「请求体被拒」**不**扩散到所有成员——那只会把同一条拒绝重放 N 遍，并把真正的错误埋掉（有测试锁定）。
- **断言「未发出任何字节」的结构性依据**：relay 的 `check_status` 在任何非 2xx 上只读一小段错误体并返回 `Err`，body 从未交给客户端；流式路径的 `bytes_stream` 只在 `Ok` 之后才被调用。因此 `Err + eligible` 时客户端确实一个字节都没收到。
- **修掉一个「写了但从未执行」的分支**：`send_connection_once` 原来在 `Ok(response)` 分支里判断 `status == 401` 再刷新重放，但 `check_status` 早已把 401 变成 `Err`，这个分支**永远不可能进入**——注释里承诺的「401 刷新一次再重放」实际上从未发生。现在移到 `Err` 路径：401 且该连接有可刷新的账号时刷新一次并重放，两次都失败才换下一个账号；attempt 账本按请求全局编号（`position` 游标跨候选递增），不再每个成员从 0 开始撞主键。
- **测试（新增 `tests/failover.rs`，本地真实 HTTP 假上游，4 项）**：① 第一个成员 503 → 第二个 200，断言两边各命中 1 次、请求记录 source=`pc_b`、attempt 0/1 分别 `upstream_unavailable`/success、skip 里 `pc_a` 的原因就是 `upstream_unavailable`；② 401 → 下一个成员 200；③ 400 → 只命中第一个成员，第二个 **0 次**；④ 流式在第一帧之后断流 → 客户端拿到 `partial` 与 `STREAM_TRUNCATED`，第二个成员 **0 次**（硬约束 9：已开始的输出绝不重放）。
- **证据**：`scripts/build.ps1 -Task verify` 退出 0；契约 `PASS 84 API paths / 100 operations`；工作区全部测试通过（`failover` 4 新增、`route_groups` 20、`plugin_hooks` 18）；clippy `-D warnings` 零告警。`route_groups::a_group_request_records_the_members_it_passed_over` 的期望按新行为更新为两行（一行选路跳过 `model_not_offered`，一行失败尝试 `source_dns_failed`）。
- **剩余**：① 刷新后重放这段现在可达，但它的真实路径需要「绑定了可刷新账号的 connection」，本轮没有对应账号，属第 7 批真实验收；② task / multi-hop / package 三类目标仍是「一次即终局」，不参与换候选（它们自己持有整个请求生命周期，重放代价与语义都不同）；③ `X-Magpie-Sign-In` 的 `expired/kept` 语义尚未对外暴露（模型级 401 已在 relay 里区分成 `upstream_model_unserved`，但还没有响应头）。

---

## 2026-12-03（第 1 批：四个「已经坏了」的缺陷）

计划第 1 批，四处都不是缺功能，是坏了。

- **skip 轨迹永远为空**：`store.record_request_skips` 全仓没有调用者，`/api/v1/requests/:id/skips` 永远返回空数组。`routes::record_skips` 现在由两个入口在选路后调用；`plan_group` 记录 `connection_missing / connection_disabled / capability_not_approved / credential_missing / model_not_offered`，别名链记录 `target_unavailable / account_resting`。`SkipNote.reason` 从 `&'static str` 改为 `String`——请求开始后失败尝试的原因也是要记的，那是运行期才知道的稳定错误码。
- **发现页把 page 说成「范围外」**：`market.rs` 对 page 仍返回 `PLUGIN_SCOPE_OUTSIDE_GATEWAY`，而 `pages.rs` 已经能打开页面。改为 `runnable=true`、`blocked_reason=NONE`；agent 改为 `PLUGIN_AGENT_RUNTIME_NOT_EXECUTED`（识别但不执行），routing 为 `PLUGIN_ROUTING_STRATEGY_NOT_EXECUTED`。前端 i18n 同步：旧的 `plugin_page_and_agent_not_rendered` 保留给旧服务端，新的两条分开表述，测试断言 agent 那条**不再**提 page。
- **health 的 limitations 同样过时**：换成分开的两个事实（agent 运行时不执行、插件路由策略不执行），不再把已经能跑的 page 一起否掉。
- **Anthropic 入口不读账号 pin**：`/v1/messages` 现在与 `/v1/chat/completions` 同口径读 `x-gateway-account`，走同一个 `apply_account_pin`（跨 provider 拒绝、非 package 连接 pin 别人拒绝、package 连接把 pin 设成它的 credential）。
- **证据**：`market.rs` 测试显式断言 page `runnable==true`、agent 的 `blocked_reason`；i18n 测试锁定文案边界；Anthropic pin 由 `plugin_hooks::a_pinned_account_selects_that_credential_and_foreign_ones_are_refused` 覆盖。该测试在第 2 批回归时暴露了「所有候选都在准备阶段失败时错误码被换成 ROUTE_TARGET_UNAVAILABLE」的问题，已修：没有 journal 时返回最后一个真实错误。

---

## 2026-12-03（重估与 magpie 的差距；约束文件按用户裁定更新）

用户原话：「现在我们跟参考项目的差距还有多少？你帮我重新归纳一下，出一个完整的计划」，随后裁定「桌面能力边界与连图片/多模态一起补，顺带再更新一下约束文件」。

- **差距重估的方法**：两边各做一次独立盘点（我们这边按路由/模块/测试逐处读码，magpie 那边按 `magpie_docs/` 逐节提取），不采信任何自报。按 magpie 的 58 项具体能力逐条打分：**完整对齐 24 / 部分 10 / 未做 24**（2 项因我们没有内置 provider 而不适用）。口径不是「功能条数」而是**产品定位**——magpie 是桌面应用，本项目是可部署到服务器的中转网关，桌面生态类能力默认不抄。
- **盘点同时发现 4 个真实缺陷**（不是缺功能，是坏了，已排进第 1 批）：`/requests/:id/skips` 永远为空（`record_request_skips` 全仓无调用者）；`market.rs` 仍把 `page` 标成 `PLUGIN_SCOPE_OUTSIDE_GATEWAY`，而 `pages.rs` 已经能打开页面；`health` 的 limitations 同样过时；Anthropic 入口不读 `x-gateway-account`（OpenAI 入口读）。
- **约束文件更新**（本轮唯一的冻结文件改动，用户裁定）：① `REQUIREMENTS.md` **P5** 明示三种入站（OpenAI Chat / Anthropic Messages / OpenAI Responses）与**文本+图片**内容；② **§3** 的「不写客户端配置」改为「**不自动**写」——agent 类插件在**逐次确认 + 备份原文件**后可写，写入前必须列出确切路径、越界拒绝；③ **§4** 增第 11 条（多模态只透传/等价转换，不解码、不存储、不落盘，日志只记 part 类型与数量）与第 12 条（插件工具可经 MCP 暴露，但网关仍不执行模型返回的工具调用）。
- **回扫并修掉自相矛盾的旧措辞**：`README.md`（能力描述、agent 一节）、`PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md`（Page/Agent/Tools 三行）、`REQUIREMENTS-DISTANCE-AUDIT.md`（两处）。历史快照（`VERIFICATION.md`、`TOOL-WORKBENCH-UI-EVIDENCE.md`、`DELIVERY-REVIEW-2026-11-14.md`、`PLAN-2026-11-25-SOURCE-PLUGINS.md`）按台账规则保留原样，不回改。
- **本轮不做的事**：不把「未做 24 项」直接排成待办。`REQUIREMENTS.md` 明确不做的仍不做：聊天工作台、agent 编排/执行模型工具、多租户计费、默认限流预算、托盘/TUI/Skills/Library。
- **本轮未改代码**：约束先行，实现按批准计划分批进行；下一步是第 1 批（4 个缺陷）。

---

## 2026-12-03（点击插件应有预览、卡片应显示版本、安装失败的三种真因、page 插件容器）

用户原话：「为啥点击插件，不会弹出信息预览？而且为啥没有直接显示版本？」「为啥安装经常会请求失败？」「像这种workbuddy-plus等插件，会需要一个新的插件页面，你现在好像也没有处理吧，看一看参考项目怎么处理的」。

- **tagged 卡片点了没反应**：只有 curated 卡片绑了 `onClick`，tagged 卡片没有详情也没有版本，所以「点击」和「版本」是同一处缺失。新增 `TaggedDetail` 抽屉：来源仓库、星标、license、最近推送、kind，以及**安装会取的版本**（`latest` 先问 npm、再问社区 dist；两者都没有时明说「版本在安装时由 commit 确定」）。卡片上也加了版本芯片：已装取 commit、curated 取 npm 统计，**预览解析出的版本会回填到卡片**（实测点开后卡片显示 `v2026.12.3-8809.gfbe4f5c`），不必为了看版本而反复打开。
- **安装「经常失败」的三个真因，逐个实测确认**：
  1. **目录刷新**：`refresh` 用 15 秒总超时打 raw.githubusercontent，而 tagged 实测同一线路要 69 秒，于是每次打开页面都刷新、每次都失败，顶栏一条大红条——尽管本地缓存完全可用。改为连接 10s/总 120s、主源失败回落 jsDelivr 镜像，**且只有缓存不可用才把失败当错误**（有缓存时只写一行提示）。自动刷新也从「每次打开」改成「仅当缓存过期或从未取过」。
  2. **GitHub 归档超过 8MB**：`magpie-workbuddy-plus` 的仓库归档 **8.46MB**，被 `MAX_TARBALL_BYTES` 拒成 `PACKAGE_TOO_LARGE`。仓库归档是整仓（含截图、文档），单独给它 64MB 上限，解压上限 32MB→256MB、文件数 512→4096；npm tarball 仍是 8MB。宿主侧同样的两个常量一并放宽。
  3. **超时太短且错误不可读**：GitHub 客户端总超时 90s，实测这个仓库下载要 **>290s**（同线路约 29KB/s）。放宽到 600s；`PACKAGE_DOWNLOAD_FAILED` 现在带出底层原因（读到一半断开 / 超时），不再是一句没有信息的话。修完后该仓库**真实装上**：`201`，耗时 304s，版本为 commit，`page` 已记录。
- **page 插件容器（新）**：新增 `crates/gateway-control/src/pages.rs`。`POST /market/packages/{id}/page/open` 为一次打开签发 30 分钟的随机 token（**不是 admin token**），frame 从 `/pkg-page/{id}/{token}/…` 加载包内文件；响应带 `default-src 'none'; script-src 'self'; connect-src 'none'; frame-ancestors 'self'`，iframe 用 `sandbox="allow-scripts"`（无 same-origin，够不到控制台存储）。`_magpie/bridge.js` 由**网关**提供、在任意深度都认这一路径，页面无法自备一个来绕过检查；`read` 只在包的 `permissions` 里出现时才允许，未声明的读取返回 `PAGE_READ_NOT_PERMITTED`，未知名字返回 `PAGE_READ_UNSUPPORTED`（不是空数据）。已实现 `providers`/`groups`/`requests`/`usage` 四种读取，均不含凭据。
- **provider 旁的 page 是附属品**：`magpie-workbuddy-plus` 同时声明 `main`（provider 模块）与 `magpie.page`。上一轮把它判成 `page`，既放错货架也丢掉登录入口。`manifest_plugin_kind` 现在：`agent/search/routing` 仍直接生效，而 **page/middleware/tools 只在包没有任何模块时才算 kind**，否则交给运行时枚举；枚举不出 provider 时再回落到声明的附属 kind。`manifest` 新增 `page{file,title}`，界面据「包是否声明 page」显示「打开页面」，不再只看 kind。
- **证据**：Rust **610** 过、clippy `-D warnings` 零告警；前端 **189** 过；契约 **84 路径 / 100 操作**（页面路由以路径 token 鉴权，已在契约里显式登记为无 header 安全方案）。新增测试：`pages.rs` 5 项（含 service 声明解析、服务模块解析）（声明解析、无 page 拒绝、token 不重复——这条抓到 Windows 兜底熵同毫秒重复的真实缺陷）、`packages.rs` 「provider 旁的 page 仍算 provider」、前端「点击 tagged 弹出预览并显示版本」。实测：`magpie-page-token-widget` 打开页面，`index.html`/`boot.css`/`boot.js`/`_magpie/bridge.js` 全部 200，未声明权限时 `read` 返回 403，`..%2f` 穿越返回 400；`magpie-workbuddy-plus` 从 GitHub 真装成功。
- **page 的 host service（本轮补上）**：`magpie.page.service{port, option}` 或模块里的 `server()` 会让页面导航到包自己的 127.0.0.1 服务。实现：`page/open` 里起一个 Node 子进程，`import` 模块 → 找 `{server}` 导出（default 或任一导出）→ `server({directory: <包目录>}, {...options, port})` → **轮询端口直到真的在听**才算成功；成功时 `frame_url` 指向 `http://127.0.0.1:<port>/`，失败则保留静态页面并把子进程自己的报错读回来（`service_error`），界面显示「本地服务没启动：<原因>」。声明端口被占用时自动换一个空闲端口并通过 `option` 名传进去。子进程带父进程看护：Windows 不会随父进程结束子进程，曾实测留下孤儿占用 8790；runner 现在每 5 秒 `process.kill(ppid, 0)` 探活，实测网关被杀 12 秒后 8790 已关闭。
- **三处实测撞出来的细节**：① `--allow-net` / `--allow-fs-write` **必须与 `--permission` 同时给**才被接受，单独探测一律返回不支持（宿主里原有的 `net_flag` 是对的，新写的一开始错了）。② 服务会探测包目录之外的机器状态（token-widget 在 `AppData` 里找 `tailscale.exe`），只读沙箱让它直接退出——因此服务进程的**读放开、写仍限包目录**，与 magpie 把服务跑在无沙箱宿主里的实际权限相比仍更严。③ 服务要求 `input.directory`（magpie 传宿主工作目录），传空对象会得到「The Magpie plugin host is required.」。
- **实测**：`magpie-page-token-widget` 打开页面 → `frame_url=http://127.0.0.1:8790/`、`service_port=8790`，服务自带的 `index.html`/`style.css`/`app.js` 全 200，iframe 指向它且 `sandbox="allow-scripts"`；网关被杀后服务自动退出。
- **剩余（诚实标注）**：① 服务的网络权限是 Node 的 `--allow-net`（不区分目标），没有把它限制在回环；② `options.get/set` 仍存在浏览器 localStorage，不是网关侧共享；③ 安装速度受线路制约（8.4MB/304s）；④ `magpie-muse-web` 工厂构造时扫描本机浏览器仍被枚举沙箱拒绝（那是枚举期，不是服务期）；⑤ agent 写配置未做。

---

## 2026-12-03（GitHub 标签不该独立成栏；登录入口为什么一直不出现）

用户原话：「你看看你这里为啥单独一列 GIYHUB标签？很突兀啊，你到底有没有好好看参考项目，它是这样处理的吗？」「为啥还是没有登录入口？都说了多少次了？」

- **独立成栏是错的**：magpie 把 tagged 仓库按 `package.json` 声明的 kind 放进**同一套** Provider/Middleware/Agent/Tools/Page 货架，kind 过滤器同时统计两套目录（`provider-plugins.md:276`：「the card's chip and the GitHub strip's kind filter」）。我上一轮把 686 条单列成一个「GitHub tags」货架，读起来像另一种东西，实际不是。
- **改法**：新增 `DiscoverItem` 统一类型，`taggedCategory()` 把 tagged 的 kind 映射到同一套分类（`hooks` → middleware；**没声明 kind 的按 provider 处理**——magpie 对「有模块但不声明其他钩子」的包就是这么判的）。分类货架、kind 过滤器、计数、搜索、排序全部作用于两套目录的并集；独立货架删除；`origin !== 'github'` 对分类货架的门控也删掉（它同时让 curated 分类在 GitHub 视图下消失）。tagged 的加载/失败提示保留在页面底部，但不再是一个区块。
- **登录入口的真因（两层）**：
  1. **`magpie-muse-web` 那类问题在 orcaterm 上重演**：`opencode-orcaterm-auth` 的 `exports["."]` 指向 `opencode2.mjs`——那是它给 **OpenCode 2.x** 用的工具模块（只有 `packageOf`/`pluginsOf` 之类），真正的 magpie 插件在 `main`（`opencode.mjs`，再 re-export `index.mjs`）。我上一轮引入的 `declared_entry` 优先 `exports`，于是加载了辅助模块，枚举返回 `kinds:[]`、`providers:[]`，界面自然没有登录按钮。改成 `declared_entries` 返回**全部候选**，枚举逐个试、取第一个真正产出 provider 的。实测 orcaterm 现在报出 2 个登录方式（微信扫码 / 粘贴 Cookie）。
  2. **包声明 `provider_id: "orcaterm"`，目录里是 `apk-orcaterm`**。`packageLoginEntries` 靠手工别名表匹配，表里没有 orcaterm。这属于系统性前缀差异，逐个登记迟早再漏，因此登录入口也走运行时枚举（`providers_runtime`），不再依赖目录 id 对齐。
- **顺带的诚实标注**：未启用的 provider 包不显示登录按钮（`status === 'enabled'` 才渲染），这是既有行为，不是缺陷；界面上先用「已安装」徽章说明。
- **证据**：Rust `gateway-provider-host` 10 项（新增「exports 指向辅助模块不遮蔽 main」「magpie.<hook> 也是候选」两条）、`gateway-control` 全绿、clippy `-D warnings` 零告警；前端 **188 项**（「tagged 上分类货架而非独立区块」取代旧的「默认视图显示 tagged」，「kind 计数含两套目录」）。契约 80/96。
- **浏览器实测**（1280）：发现页不再有独立「GitHub tags」区块，tagged 卡片出现在 Provider 等分类货架里；已安装页 OrcaTerm 显示 2 个登录按钮、`opencode-notion-auth` 3 个、`magpie-zszapi` 1 个（启用后）。截图有长页面拼接伪影，按钮数量以 DOM 读取为准。
- **剩余**：① `magpie-muse-web` 仍在工厂构造时 `existsSync` 扫描本机浏览器，权限模型下被拒（沙箱与插件探测本机的冲突，未解）；② agent 写配置（D 阶段）未做；③ 仍未完成真实验收。

---

## 2026-12-03（tagged 目录真正可装：加载器兼容 + GitHub 直装 + 依赖真实安装）

用户原话：「都要，而且 686 条 tagged 目录的也需要能安装」。上一轮我把 686 条一律说成「需构建、装不了」，**是错的**。

- **先纠正事实**：686 条里 150 条是纯 npm spec（实测 **148 个在 npm 上真实存在**，2 个 404），511 条是 `github:owner/repo`。抽 14 个仓库逐个读 `package.json`：**0 个需要 build 脚本**，全是可直接运行的 JS；12 个无运行时依赖，2 个有（`@opencode-ai/models`、`@jsquash/*`）。
- **试装 `magpie-muse-web@0.7.3` 得到 `422 PLUGIN_TYPE_UNSUPPORTED`**，挖出四个独立缺陷，全是「我们只认一种写法，把其他合法写法判成不是插件」：
  1. **入口硬编码 `package/index.mjs`**（`main.rs:249`/`:599`、`chathost.mjs:28`、`models_mode.rs:89` 四处）。`magpie-turn-guard` 是 `src/index.js`、`magpie-token-receipt` 是 `page/app.js`。
  2. **provider id 只认 `plugin.provider.id`**：muse-web 把 id 放在 `plugin.auth.provider`（实测返回 `{config, auth, "chat.headers"}`），2 个登录方式被整个丢掉。
  3. **扁平点号钩子键** `'chat.headers'` 读不到。
  4. **声明式类型不认**：`manifest_plugin_kind` 只读 `magpie.kind`/`magpie.providers`，而 magpie 的写法是 `magpie.agent`/`middleware`/`page`/`tools`/`search`/`routing`（`provider-plugins.md:276`）。抽样 10/14 是这些形态。
- **A 阶段（加载器兼容）**：新增 `crates/gateway-provider-host/src/entry.rs`——入口按 `exports["."]` → `main` → **`magpie.<hook>` 声明的文件** → `index.mjs/js/cjs` 解析，路径必须落在包内。四处硬编码全部改调它。两个 mjs 加 `providerIdOf`（`provider.id ?? auth.provider`）与 `hoistDotted`（把 `'chat.headers'` 搬进 `chat.headers`，不覆盖已有对象）。`manifest_plugin_kind` 补声明式钩子；`agent` 优先于 `provider`（照 magpie 文档）。
- **A 阶段的一个真回归（已修）**：声明式类型生效后，`magpie-turn-guard` 被判为 `middleware` 就不再跑运行时枚举，于是它**同时导出的 provider id 丢了**。条件从「kind 是 provider 且无 id」改成「无 id 就枚举」。
- **B 阶段（`github:` 直装）**：新增 `github.rs`。`github:owner/repo[#ref]` → GitHub API 解析 **commit sha** → codeload 按 sha 取 tarball。**版本记 commit**（前 12 位），`manifest.spec`/`manifest.commit` 各记一份，这样 rollback 与更新检查有确定含义，分支不会变成移动靶。调用方给的 version 必须匹配该 commit，否则 409。codeload 的归档根是 `<owner>-<repo>-<sha>/` 而非 `package/`，`sanitized_tar_path` 与宿主两处解压都做了归一。
- **B 阶段的两个真障碍（实测撞到）**：① codeload tarball 首条是 `pax_global_header`（commit 元数据，无路径无内容），原来被判成「links and special entries」直接拒绝；② 归档根目录条目只有一段路径，被 `sanitized_tar_path` 的「至少两段」规则拒绝。两处都改为跳过/归一。
- **C 阶段（依赖真实安装）**：新增 `materialize.rs`。**enable 时**把包解压到 `<data_dir>/plugins/<id>/`，在该目录跑 `npm install --omit=dev --ignore-scripts --no-audit --no-fund --no-package-lock`。`--ignore-scripts` 是照参考项目的既有行为（Bun 默认只对 `trustedDependencies` 跑 postinstall），不是我自己加的保守策略；有单测用一个假 npm 断言这个参数在，且依赖的 postinstall 标记不会出现。npm 找不到时会探测 `ProgramFiles/nodejs` 等常见位置（网关作为服务启动时 PATH 常常没有 Node），仍找不到就如实报「set GATEWAY_NPM」。依赖装失败**不**当作安装失败：文件在、包可查，界面显示 npm 的原话。
- **C 阶段诚实标注**：enable 返回 `dependencies{needed,ok,error}` 与 `needs_build`（`scripts.build` 存在且 `main` 指向构建产物时才算），并在物化目录上**再枚举一次**——这是依赖第一次真的在场、provider id 第一次能被如实读出的时刻。
- **前端**：tagged 卡片从禁用的「GitHub 源」换成真安装按钮，走 `spec` 而非 npm；补 `onError`（原来失败时按钮只是停止转圈，什么都不说——浏览器实测发现）；货架说明从「需要构建、本网关不能安装」改成实际行为。
- **证据**：Rust **281** 项 gateway-control 全绿（新增 `entry.rs` 8 项单测、`github.rs` 4 项、`materialize.rs` 5 项、`packages.rs` 4 项集成含仓库形态与身份校验）；前端 **188 项**（新增「失败要报错」）。真实安装并跑通：`magpie-page-token-widget`(page)、`magpie-ducoro`(agent)、`magpie-turn-guard`(middleware，`src/index.js`)、`opencode-notion-auth`(provider)、`magpie-plugin-baohe` 与 `magpie-cline-pass`（GitHub 仓库，版本是 commit）、`magpie-image-webp`（4 个 `@jsquash/*` 依赖，实测 `node_modules` 2.3M 真的装上）。浏览器实测：686 条 tagged 卡片均有可用 Install 按钮，说明文案已更新。
- **剩余（诚实标注）**：① `magpie-muse-web` 在**工厂函数构造时**就扫描本机浏览器安装路径（`browserOptions` 调 `existsSync`），Node 权限模型下被拒——这是「沙箱」与「插件构造时探测本机」的冲突，需要单独裁定，本轮未解；② page 类插件能装能看元数据，但本控制台没有沙箱 iframe 与 `_magpie/bridge.js`，界面如实标注；③ agent 的写配置（D 阶段）未做；④ 仍未完成真实验收（无真实账号的平台调用）。

---

## 2026-12-03（GitHub 标签目录：为什么「插件只有 158 个」、以及它为什么一直加载失败）

用户原话：「参考项目里不止这一点啊？是不是漏了？」（附 magpie 截图：全部 816 / 订阅 516 / 中间件 69 / Agent 121 / 工具 8 / 页面 102）。

- **漏的是第二套目录**：magpie 的 Discover 是两份目录的并集，不是一份。`registry.json`（人工整理，我们一直有，158 条）+ `tagged.json`（GitHub 标签派生，686 条）。并集 809，交集 35。我们**早就接了** `GET /api/v1/market/tagged`，但前端把它藏在「来源：GitHub 标签」这个筛选后面，而同一个筛选还会把 registry 的结果清空——于是默认视图里两套都不显示，看着就像只有 157 个。
- **前端改法**：`enabled: origin === 'github'` 去掉，默认视图就拉 tagged；栏头加「GitHub 标签 686」；合计行改为 `base.length + taggedPlugins.length` / `entries.length + taggedPlugins.length`；Discover 标签页的计数也改成两套并集（**去重**——直接相加会显示 844，而页内写 809，两个数字互相打脸）。
- **它为什么一直 502**：`MARKET_TAGGED_FAILED: error decoding response body`，30 秒超时。查下来不是解码问题，是**慢**：同一个 7.7MB 文件，本机实测 jsDelivr 2s / 9s / 34s / **118s**，raw.githubusercontent **69s**，而客户端总超时写死 30s。开了国内镜像反而更糟：`tagged_url()` 在镜像开启时只认 `GATEWAY_PLUGIN_DIST_MIRROR`，没设就退回 `DEFAULT_TAGGED_URL`（raw.githubusercontent），于是镜像开着也去啃最慢的那个主机。
- **四处修**：
  1. **连接超时与总超时分离**（10s / 120s）。单一个 30s 把「慢但能成」误判成「坏」。
  2. **镜像优先、主源兜底**，与 `packages::dist_bases` 同一套规则：镜像开着就试 jsDelivr 再试主源；主源失败再试镜像。之前是二选一，选错了就没有退路。
  3. **迁移 032 磁盘缓存**（`plugin_tagged_cache`，与 `plugin_market_cache` 同形）。之前只有内存缓存，**每次重启重下 8MB**。现在重启直接读盘。
  4. **失败保留上一份并标注**：刷新失败不再把 686 行换成红框，而是返回旧副本 + `error` 字段说明原因，界面显示「上次刷新失败，下面是本地保存的上一份目录：…」。失败按 5 分钟退避，避免每次打开面板都再等一轮。
- **缓存键是来源集合而不是时间**：镜像开关一拨，地址变了，缓存必须失效；只按时间缓存会让操作者拨了开关却继续看旧源一小时。
- **测试**：`market_tagged.rs` 4 项——裁剪与内存缓存、镜像优先于主源、镜像死掉回落主源、重启后从磁盘读出且标注失败。前三项要改进程级环境变量，用 `tokio::sync::Mutex` 串行（`std::sync` 的 guard 跨 await 会被 clippy 拦，且多线程运行时有真死锁风险）。
- **证据**：Rust **580 过**、clippy `-D warnings` 零告警；前端 **187 过 / 27 文件**（新增「旧副本要标注」一项）；契约 **80 路径 / 96 操作**。浏览器实测（1280 / 390，`scrollWidth - clientWidth = 0`）：`Discover 809` 标签与页内「Showing 809 / 809」一致；GitHub 标签栏 686 条、31 张卡片先渲染；把两个源都指向死地址重启 → 仍返回 686 条、2.1s，并显示「The last refresh failed; this is the copy saved locally: …」。
- **剩余**：`tagged.json` 里全是 GitHub 仓库，本网关不跑构建脚本，所以这些卡片只有「GitHub 源」按钮、不能安装——这是**如实标注**，不是缺陷。仍未有真实平台验收。

---

## 2026-12-03（修镜像源安装失败 + 发现页「插件很少」的读法）

用户原话：「这个安装失败 了；而且为啥插件这么少啊」。

- **安装失败的真因（不是网络）**：`PACKAGE_TARBALL_UNREACHABLE — tarball status 302 Found`。`registry.npmmirror.com` 的每个 tarball 都 302 跳到 `cdn.npmmirror.com`，而下载用的 client 是 `.redirect(Policy::none())`。于是**只有开了镜像才失败**，官方 npmjs 直连 200 反而正常——这正好是最容易踩的组合。
- **修法不是「允许重定向」那么简单**：原注释的理由成立（包 URL 是第三方元数据，跟随重定向可把网关带到操作者没配置过的主机）。改为给 tarball 单独一个 client：允许跳转，但**每一跳都校验**——必须 https（loopback 例外，与 `validate_tarball_url` 同口径）、不得带凭据、不得指向 loopback/私网/链路本地/组播/`169.254.169.254` 一类的云元数据地址，域名层面拒绝 `localhost` / `.local` / `.internal` / `metadata.google.internal`；最多 3 跳。字节仍由 registry 自己公布的 sha512 绑定，所以换主机可以、换内容不行。
- **测试反了**：`unsafe_archives_platform_mismatches_and_redirects_are_refused` 断言的正是「重定向被拒」。改为「同一 registry 内的 302 会被跟随并安装成功」，并保留平台不匹配与不安全归档的拒绝断言；夹具的 302 目标改为真实存在的 tarball 路径（原目标是 `/tarball/redirected`，404 会走进 fallback 分支）。
- **「插件这么少」是读法问题，不是数量问题**：目录实际 **157 个**（Provider 66 / Middleware 27 / Agent 35 / Tools 8 / Page 21），页面也确实显示「Showing 157 / 157」。但默认停在「已安装」标签（当时 1 个），且发现页按分类分栏、每栏只露 6 个，栏头那个光秃秃的数字看起来像总数。
- **发现页改法**：栏头改成「Provider 66」+ 显眼的 `查看全部 66 个` 按钮（原来是一个灰色小链接），让「下面这 6 个不是全部」一眼可见。
- **证据**：Rust **577 过**、clippy 零告警；前端 **185 过**；契约 **80 路径 / 96 操作**。浏览器实测：真实镜像源安装 `@magpie-community/opencode-zen-free-auth@0.1.33` 成功（API 201 + 文件清单 + 指纹），UI 内安装 `Squeeze v0.3.1` 成功并提示「已安装并启用」；发现页栏头显示 66/27/35/8/21 与各自的「查看全部 N 个」。
- **剩余**：重定向只对 tarball 放开，metadata 请求仍拒绝跳转（一个声明了别的主机的 registry 文档是配置错误，不是要去追的下载）。仍未有真实平台验收。

---

## 2026-12-03（额度趋势历史、到期预警与消耗估算）

承接上一轮：`expiring` 策略让快到期的额度先消耗，但额度只存**最新一次读数**（迁移 030 的注释原文「this is a cache, not a history」）。于是三件事做不到：看不到额度在降；不知道会不会到期作废；无法验证 `expiring` 是否真的在优先消耗。

- **迁移 031（纯增量）**：`connection_allowance_history`，主键 `(connection_id, hour)`，`hour = read_at / 3_600_000`，加 `hour` 索引供清理扫描。每 5 分钟刷新写约 12 次、同一小时后写覆盖先写。`backup.ps1` schema 30→31。
- **按小时而非按天**：有的平台是 5 小时/日窗口，按天会把重置点抹平。保留 14 天（336 行/连接）——覆盖一个完整周周期。
- **不存 `aside` 窗口**：它们本就不参与排序，混进趋势会让曲线为一个从不影响选路的数字跳动。`left_share` 为 `NULL` 表示「平台没给比例」，与 0 在图上必须可区分。
- **合并重复写入（唯一的重构）**：`allowance_loop` 与 `refresh_now` 原本各写一遍「put 缓存 + save_connection_allowance」，字段顺序一样。抽成 `store_reading`，三件事（缓存、当前值、历史点）只写一处。加历史时不合并就会变成三份拷贝。
- **读失败不写历史点**：否则「没问到」会在曲线上画成一条 0% 的直线，正是这个模块一直拒绝做的谎报。
- **`burn_estimate`（纯函数）**：从最新往回走，遇到**余量下降**即停——那是重置点。向量是旧→新，往回走余量应当只升；下降说明该点是上一个窗口的末尾。跨过重置取平均会在重置后报出**负的**消耗率，而那正是操作者打开面板的时刻。样本 <6 个不给估算；持平不给（除以零会宣称「永不耗尽」）；无 `left_share` 的点跳过而非当 0。
- **`GET /api/v1/allowances`**：`hours` 默认 168、上限 336，超限**拒绝而非静默截断**（与 `insights` 的 `window` 同口径）。每个连接返回当前读数、`hours_to_expiry`、逐时 `history`、`burn`、`warning`。需要留意的排前、按到期时间升序，其余按名字。
- **两个 warning 码，各自对应一句能行动的话**：`unused_before_expiry`（≤7 天到期、余量 ≥50%、且按当前速度到期时仍剩 >20%——**真正的浪费**）；`expiring_soon`（≤7 天、余量 ≥25%，但会花完）。已耗尽的账号不给提醒；没有 `expires_at` 时 `warning` 为 `null` 且界面写「平台没有提供到期时间」，**不当作永不到期**。
- **概览页新面板**（左栏、占用面板之下）：标题徽章「N 个需要留意」、逐条「剩余 X%」+ 72×20 的 SVG 折线 + 到期/估算。**两种空态分开**：「没有能上报额度的来源」与「没有即将到期」——旧实现里两者都表现为空列表，会被读成「一切正常」。折线少于 2 个可绘点不画（单点会被读成一条平线）。
- **Providers 用量面板加徽章与估算**，复用同一个 `/allowances` 查询，不新增单连接端点。
- **浏览器实测抓到的两个真缺陷（已修）**：① 徽章文案「3d 到期到期」——`planExpires` 模板自带「到期」，而徽章模板又加了一次；改为传裸相对时间。② 没有任何可读连接时，标题仍显示「没有即将到期」绿徽章——把「什么都没监控」说成「一切正常」；改为只有真读到东西才给健康结论。
- **证据**：Rust **577 过**（`allowance_outlook.rs` 13 项集成测试 + `burn_estimate` 8 项单测，含回升截断、样本不足、持平、单小时样本、无比例点跳过）；clippy `-D warnings` 零告警；前端 **185 过 / 27 文件**（概览新增 5 项）；契约 **80 路径 / 96 操作**。
- **浏览器实测（临时数据目录 + 注入历史，未访问真实平台）**：注入 12 小时缓降曲线 → 折线画出、「按最近 12 小时的速度，约 20 小时后用完（估算）」；90% 余量 + 3 天到期 → 红色「大部分会作废」；80% + 30 天 → 无提醒；无读取器 → 「无读数」且面板不报健康；Providers 用量面板同时显示徽章与估算；1180/390px、zh/en 截图，`scrollWidth - clientWidth = 0`。
- **迁移与备份**：schema 31 的库 `backup.ps1 -NoArchive` 备份→verify 通过；v30 真实库副本（42 连接 / 2002 分组成员 / 32 请求）用新二进制启动升级到 31 后**旧计数一项未变**，新表为空。
- **剩余（诚实标注）**：整条链路仍只有注入的假历史 + 本地假上游，**未完成真实验收**（缺真实账号的 `auth.usage` 时间序列）。历史从本版本首次读到额度时开始，不回溯；面板已写明。不做按天长期归档、不做跨账号汇总（不同 provider 的 `left_share` 相加没有意义）。

---

## 2026-12-03（路由策略：按额度到期优先消耗、冷却、权重、别名链编辑器；顺带清掉 G6 遗留死代码）

用户原话：「还是需要增加依据额度数据情况来调节的策略，因为有些客户端的返贷，我们要看它的积分情况。比如它有快 7 日或者 3 日内过期的积分，我们就优先去消耗积分，你看一下参考项目的策略是什么？我们这边能不能再思考、完善、优化一下」。按批准计划执行；magpie 的策略表是从**已安装二进制 v0.1.5328** 读出的，不是文档转述。

- **迁移 030（纯增量）**：`route_groups.strategy`（默认 `order`）、`route_group_members.weight`（默认 1）、`connection_allowances`（每连接一行读数缓存）、`connection_cooldowns`（主键 `(connection_id, model)`——一个模型被限流不代表同连接其他模型不可用）。不改任何旧迁移；`backup.ps1` 的 schema 常量 29→30。
- **额度读数（`allowance.rs`）**：照 magpie 的三条硬规则归一 —— `aside:true` 的窗口只展示不参与排序；`credits:true` 的窗口用满**不算**耗尽（账户继续花积分）；钱包余额只在同一 `unit` 内可比。`used` 缺失但有 `amount`+`limit` 时按比例算；秒级时间戳不会被当成毫秒（`< 1e11` 视为秒）。读数由后台循环每 5 分钟刷新一次并落库（失败按指数退避，**失败不清空上次读数**，只记 `error`），请求路径只读内存快照——每请求启一个 Node 子进程（80ms+）不可接受。
- **读取来源**：package 连接走自己的包；first_party 连接**借用**同 provider 的已装启用包（`provenance = borrowed:<pkg>`），因为配额 API 属于平台而不属于操作者配置的车道；都没有则 `provenance = none`，界面写「没有已安装的包能读取」，**不显示成 0 或满额**。
- **五种策略（`routing.rs`，纯函数）**：`order` / `rotate`（最久未用优先，来自 `requests` 的 `MAX(created_at)`，重启自愈）/ `weighted`（平滑加权轮转，1–1000）/ `expiring`（**用户要的那个**：有读数未耗尽 → 按 `expires_at` 升序；未知夹在中间；已耗尽最后）/ `most_left`（剩余比例降序，未知按 magpie 的 "unknown counts as unused" 排最前）。
- **未知 ≠ 0 ≠ 满**是一等公民：`expiring` 里未知排在「有读数」和「已耗尽」之间，既不饿死也不被抽干。这是本轮最容易被写错的一条，单测专门锁住。
- **转发与预览共用同一个函数**（`routes::plan_group`）：`GET /api/v1/groups/{name}/plan` 与真实选路调用同一实现，界面显示的顺序不可能与网关实际使用的不一致（Agent2API 的教训：两处各写一份必然分叉）。
- **冷却**：`execution.rs::rest_connection` 在最终失败后按**白名单**写冷却（限流/额度耗尽/凭据/模型不服务/瞬态），请求形状错误（`upstream_request_rejected`、`upstream_redirect_blocked`）**不冷却**——那是我方或客户端的问题，冷却会把可用成员踢出轮转并掩盖真 bug。冷却成员在所有策略下都垫底但**不被剔除**，全员冷却时仍能应答（取最早恢复的）。
- **别名链也尊重冷却（浏览器实测抓到的缺口）**：原本只有分组会跳过冷却成员，别名链仍会每次重试刚 429 的主目标。修法：`resolve_route_target` 两轮扫描——先跳过冷却成员，全都在冷却时再取「最早恢复」的那个。新增端到端测试 `an_alias_skips_a_resting_target_and_keeps_it_as_the_last_resort`（mock 上游计数证明第二次请求落到备选）。
- **面板**：分组行有策略下拉（每项一句 tooltip），`weighted` 时成员行出现权重输入（1–1000，越界拒绝）；展开时拉 `/plan`，逐位显示真实顺序 + 状态徽章（`可用 / 额度未知 / 额度已用完 / 冷却中 · Ns`）与「剩余 80% · 3d 到期」。**`/plan` 查询不缓存**（`staleTime: 0`）——它是活状态快照，缓存 15 秒会让面板显示网关已经不再使用的顺序。
- **恢复别名链编辑器**：G6 删掉了组件但后端与契约一直有 `targets`。新建 + 链内 ↑↓/删除/添加备选（≤8）+ 整链保存 + 删除确认；按钮文案改为「删除路由」（原先误用「删除分组」）。
- **用量面板改为读缓存**：`GET /provider-connections/:id/usage` 不再每次启 Node，返回 `{readable, read_at, provenance, windows, error, summary}`；新增 `POST .../usage/refresh` 做实时读取。`readable` 区分「这里没有读取器」与「还没问过」——两者在旧实现里都表现为空列表，而空列表会被读成「额度为 0」。两个端点共用同一个 `usage_body`（原先 refresh 少了钱包余额，字段随按钮而变）。
- **诚实化**：`runnable` 改为 `host_available()`（原先是硬编码 `false`，与「provider/tools/middleware/search 已能经隔离宿主执行」直接矛盾）；`blocked_reason` 只对 page/agent（`PLUGIN_SCOPE_OUTSIDE_GATEWAY`）与 routing（`PLUGIN_ROUTING_STRATEGY_NOT_EXECUTED`，理由：宿主每请求单进程，无法满足 magpie 的 20ms 预算）给出；`Health.limitations` 删掉已不成立的 `plugins_descriptor_only`，换成 `plugin_page_and_agent_not_rendered` + `plugin_routing_strategies_not_executed`。
- **连接状态徽章（浏览器实测抓到的真缺陷）**：状态为 `error`（上次调用失败但连接仍启用）时，徽章显示「已停用」，与旁边的启用勾选框矛盾；右侧第二个徽章又把 `enabled` 映射成 `ok` 显示「正常」，与「上次调用失败」并排。修法：状态徽章按 `ready/unconfigured/error/disabled` 四分（error 为红并附 `last_error` 说明），启用徽章只报启用与否。`ProviderConnection.status` 类型补 `error`。
- **清掉 G6 遗留死代码约 1000 行**：clippy 此前从未真正跑过（测试先失败）。`sources.rs` 的旧增删改/同步/探测/验证处理器、`adjust` 模块、`send_with_rotation`、`pin_source`、`create_source`、`PlannedMember` 全部无调用者（对应路由 G6 已 410）。删除后 `CooldownCause::from_code` 改为返回 `Option`（未知码不冷却），与 `rest_connection` 原本手抄的一份分类器合并成一份。
- **选路查询放大（本轮实测发现并修复）**：`plan_group` 原本对每个成员做 3 次 SQL（连接、目录、密文），而它跑在请求路径上。实测 2000 成员的 `free` 组：一次对话 **120–150 ms**（直连同一上游 10 ms），其中约 110 ms 全是选路。改为三次批量查询（`provider_connections()` + `provider_connection_models_all()` + 新增 `connections_with_secret()`）后降到 **17–21 ms**，`/plan` 从 150 ms 降到 50 ms。新增 `Candidates` 与 `available_connection` 并排，并补 3 项测试锁住「丢了模型 / 没有凭据的成员不算候选」这两条（正是原先按成员查的那两个谓词）。
- **证据**：Rust 工作区 **546 过**（`route_strategy.rs` 13 项、`allowance.rs` 14 项归一单测、`plugin_hooks` 改为断言缓存/刷新两段、`packages`/`market` 的 `runnable` 改为与 `host_available()` 比较）；clippy `-D warnings` 零告警；前端 **180 过 / 27 文件**（新增 `routeAliases.test.tsx` 6 项、`providerConnections` 4 项用量与状态徽章）；契约 **79 路径 / 95 操作**通过。
- **浏览器实测（本地假上游 + 注入读数，未访问真实平台）**：`expiring` 下 3 天后到期的成员排到 30 天后到期的前面，且**实际请求落在排第一的那个**（上游计数佐证）；`weighted` 3:1 在 8 次调用里得到 6:2；`rotate` 交替；lane a 429 后 plan 显示「冷却中」并垫底，下一请求由 lane b 接；别名链主目标 429 后改走备选（修复后）；用量面板显示「包自带 · 19m 前读取」，未读取时显示「还没有读取过」；桌面 1280 / 390px、zh/en、深/浅色各截图，`scrollWidth - clientWidth = 0` 无横向溢出。390px 下发现计划行把模型名挤成逐字换行（`shared-model` 显示为 `shar e-m odel`），已改为窄屏两行布局并复测。
- **迁移与备份演练**：schema 30 的库 `backup.ps1 -NoArchive` 备份→verify 通过；把 v25 的真实库副本（11 sources / 669 source_models / 3 别名 / 115 请求）用新二进制启动，升级到 30 后旧计数**一项未变**，573 条旧 `src_...` 分组成员按 G6 既定规则剪除。
- **剩余（诚实标注）**：额度驱动排序只用假读数与本地假上游验证过，**未完成真实验收**——需要真实账号的 `auth.usage` 读数。不做 magpie 的 `pace`/`pace-drain`/`drain`/`fast`/`cheap`/`fit`/`smart`（缺周期推断、TTFT、价格、上下文窗口数据）；不执行插件自带 strategies 钩子；不做请求内跨成员重试（已发出的调用不改道）。

---

## 2026-12-02（添加连接改回「选平台 → 登录 → 自动建连接」，恢复自定义三字段，补自动签到开关）

承接 G6 后的距离审计 §3-2：旧接入页删掉后，「新建连接」退化成 7 字段工程表单（Provider ID / 实现 / 实现 ID / 站点 / API 地址 / 认证方式……），操作者必须知道 `apk-qoder`、`openai-compatible` 这类内部值；R4 的「自定义只需协议/端点/Key」也随旧 UI 一起被删，属于回归。本轮按批准计划补齐。

- **默认入口改为平台目录**：`provider-new` 打开新的 `AddConnectionDrawer`——分组（official/sub/client/charity/free/custom，带数量）+ 搜索 + 平台卡片（本地化名称、provider id、可用登录方式、模型数/静态目录标记、「已连接 N」）。选中平台后只出现该平台真正需要的东西：`manual` → 一个 API Key 输入；`none` → 无输入；`device/oauth/qr/one_click/密码` → 方法按钮。
- **字段全部派生**：新增 `web-src/src/lib/connectionDraft.ts`，`providerDraft` 从目录取 `provider_id`/`display_name`/`implementation_id`/`base_url`，`capabilities` 默认 `chat/models/stream`，`enabled=true`。登录只会绑定**已存在**的同 provider 连接，所以驱动登录路径先建连接（状态 `unconfigured`）再打开 `LoginDrawer`，两步不叠加；取消登录时连接保留，可从卡片重试。
- **自定义端点恢复（严格三字段）**：协议（OpenAI 兼容 / Anthropic）+ 端点 + API Key；名称取主机名（去 `www.`、保留非默认端口）、provider id 由主机名生成合法 slug、实现按协议选 `openai-compatible`/`anthropic`、能力 `chat/models/stream/tools`。组件测试断言自定义表单**恰好 2 个输入框、无名称/实现/启用/内网字段**。
- **高级入口保留原包**：原 7 字段表单移到「高级：原包 / 自定义实现」（`provider-advanced-toggle`），package 指纹派生逻辑不变。
- **静态目录不假装同步**：first_party 且目录 `static_models=true` 时，创建成功后后端把声明的模型写入 `provider_connection_models`；前端跳过 sync，提示「使用平台静态目录 N 个模型」，不再把「平台没有可拉目录」显示成添加失败。
- **自动签到（逐连接）**：迁移 029 `provider_connections.checkin_enabled INTEGER NOT NULL DEFAULT 1`（不改旧迁移）；domain/storage/PATCH/OpenAPI 全链补齐，`checkin_loop` 跳过关闭的连接，手动「立即签到」不受影响。卡片仅在 `capabilities` 含 `checkin` 时显示该开关；切换后的提示按新值说「已开启自动签到」或「已关闭自动签到；手动签到仍可用」，不再复述开关名字。
- **卡片显示绑定账号**：复用 `GET /api/v1/subscriptions`（只有元数据），按 `credential_ref` 匹配后显示「账号：{name} · {status}」，无绑定不显示。
- **文案与错误码对齐**：G6 后仍写「上游」的三处标签改为「连接」（启用此连接、连接名称、请先启用此连接），并补 7 个此前未映射的 `SUBSCRIPTION_*` 错误码（账号仍被引用、已过期、不可续期等），避免删除/续期失败只显示通用错误。
- **浏览器实测（临时数据目录 + 保留域名，未访问真实上游）**：目录 160 个平台、分组计数 81/11/38/26/4/0；搜 `qoder` 得 4 条并显示各自登录方式；进入 `apk-qoder` 确认页只有两个登录按钮，无工程字段；自定义端点表单实测 **2 个输入框、0 个复选框**；用 `https://example.invalid/v1` 创建后连接出现、提示「模型同步失败：source_dns_failed」就地可见、删除可用；`apk-doubao` 走 Key 路径创建后提示「静态目录 6 个模型」，API 侧确认 6 条 `provider_connection_models` 已 seed；高级入口可展开原 7 字段表单；桌面 1280/窄屏 390px/英文/浅色各截图，`scrollWidth - innerWidth = 0` 无横向溢出。
- **浏览器实测抓到的真缺陷（已修）**：PATCH 只改签到开关时，状态从 `ready` 被重算成 `unconfigured`——更新分支只看了 `credential_ref`，没算已存的直接 Key（创建分支算了）。修法：`update` 复用 `provider_connection_secret` 判断 `has_secret`；新增集成测试 `a_checkin_patch_keeps_a_connection_holding_a_direct_key_ready`，实测同一 PATCH 修复前返回 `unconfigured`、修复后 `ready`。
- **证据**：Rust 工作区 **510 过**（新增静态目录 seed 与签到 PATCH 两项集成测试；`provider_connections` 增加签到默认值/PATCH 断言）；前端 **169 过 / 26 文件**（新增 `addConnection.test.tsx` 7 项、`connectionDraft.test.ts` 9 项）；契约 **77 路径 / 93 操作**通过（`ProviderConnection`/`ProviderConnectionPatch` 增 `checkin_enabled`）；schema 常量 28→29；`backup.ps1 -NoArchive` 备份→verify→restore 演练通过（restore 后 `user_version=29`、3 条连接、`checkin_enabled` 列在）。
- **剩余**：真实平台登录仍未做本轮端到端验收（需要账号授权）；账号台账独立页仍未补（只显示绑定账号）；`.zip` 备份在本机被企业透明加密改写，验证走 `-NoArchive` 目录模式。

---

## 2026-12-02（G6：旧接入体系退场，旧库只读，选路只走 Provider 连接）

用户原话：「现有的模型接入源以及接入源页的框架，都不要了，要适配这Magpie项目以及插件来做彻底的整改」。按批准计划执行 G6，硬约束是**切换不得删除数据**。

- **旧写入口 410**：`/api/v1/sources*`（list/create/update/delete/sync/catalogue/probe/adjustments/test/subscription/accounts/verification/verification/stop/probe-models）与 `/api/v1/market/packages/:id/source` 保留原方法，但全部返回 `410 LEGACY_SOURCES_RETIRED`。旧表不再有任何 HTTP 写入口。
- **只读退役摘要**：新增 `GET /api/v1/retirement/preview`，只返回旧 sources/source_models/source_account/别名/分组成员/请求等计数，以及当前连接和账号绑定数；不含凭据、密文或账号 ID。Providers 页用折叠面板展示“保留备份／审计、不自动导入、不恢复旧路由”，不提供回旧页链接。
- **停旧选路**：删除 `RouteTarget::Source`。显式 `model@src_...`、仍指向旧源的别名、含旧成员的分组一律 410 `LEGACY_SOURCE_TARGET_RETIRED`，不静默改道。裸模型名改为在 enabled + chat/models + 有凭据的连接目录中唯一匹配；0 个 404、多个 409。`/v1/models` 只发布连接目录和可解析到连接的别名。
- **free 组与账号生命周期**：`free` 从连接目录收集（模型 free/名称或 Provider free/charity 车道），启动时剪掉旧 `src_...` 成员；keepalive 只续期绑定到 Provider 连接的账号；登录不再自动创建旧 source，改为绑定同平台连接并同步连接目录；删除账号会清空连接上的悬空 `credential_ref`。
- **旧主动任务**：不再启动 legacy verification worker，也不再在启动时 reconcile 只写 `sources` 的插件执行状态；demo 模式改为种一条 `pc_demo_local` 连接，不写旧 source。
- **前端删除**：删除 `Sources.tsx`、`pages/sources/*` 旧表单/卡片/抽屉/号池/验证/市场抽屉、`Subscriptions.tsx`、旧 `ModelsAndGroups.tsx`/`AccountAdmin.tsx`、`sourceFilters`、`Verification`/`PluginFields` 等约 4.6k 行；`LoginDrawer`/`PackageLoginDrawer` 移至 `pages/providers/`。旧 `#sources`/`#subscriptions` 哈希落到 Providers。API 与类型删除 Source/Verification/Adjustment/Probe 旧面。
- **契约**：OpenAPI 更新为 410 响应、Health 改为 `connections/enabled_connections/legacy_sources_retired`，新增 `RetirementPreview`；删除 Source/SourceInput/Verification 旧 schema。契约门禁 **77 路径 / 93 操作**通过。
- **测试**：新增 `retirement.rs` 6 项（预览计数、全部旧写路由 410、旧 id/别名/分组 fail-closed 且无出站、连接裸模型/别名/分组可调用、重启保持、free 剪枝）。删除纯旧子系统测试（account_pool/account_union/verification/source_editing/source_models/provider_host_api 及 13 个旧前端测试）；route_groups/route_chain/tool_transport 等夹具迁到 Provider 连接。Rust 工作区全绿；前端 **153 过**（24 文件）。
- **预演证据（旧库副本，不碰正式数据）**：把 `.local/backups/refactor-20261130-214108/original-gateway.sqlite` 复制到临时目录启动 → 迁移到 schema 28；preview 返回 sources=11、source_models=661、source_accounts=13、aliases=3、alias_legacy_targets=3；Providers 面板中文/英文、桌面/390px 窄屏、深/浅色均可见且无横向溢出；`POST /api/v1/sources` 410；`/v1/models` 为空（旧库 0 连接）；`gpt-4o@src_old` 410；重启后 preview 计数与 410 不变；`backup.ps1 -Task backup` → `verify` 通过，restore 到新目录后 sources=11/source_models=661/aliases=3 仍在。
- **边界与剩余**：旧表、旧加密凭据与请求历史原样保留，不迁移、不自动绑定；旧号池/冷却/legacy verification 代码仍留在源码中但已无入口、无 worker、无选路（编译警告约 42 条，待后续物理删除）；49 个引用 `/sources` 的旧脚本不再适用于新流程；账号台账 UI 未在新 IA 补回（登录仍产生账号并绑定连接，`/api/v1/subscriptions` 可读/刷新，但没有独立账号页）；本轮旧库副本没有真实 Provider 连接，连接直调只由 mock 集成测试覆盖，未做真实上游调用验收。

---

## 2026-12-02（插件商店三项：镜像开关 / 任意 npm 安装 / GitHub 标签目录）

按批准的计划补齐参考项目有、我们没有的三项。所有新增能力仍保持「只收可校验产物、不执行安装脚本、不自动启用未审查包」。

- **A 国内镜像开关（持久化）**
  - 迁移 028 `gateway_settings(key,value,updated_at)`；Store 增加 `setting`/`set_setting`/`market_mirror`；备份脚本 schema 常量 27→28，契约门禁通过。
  - `registry_base` / `dist_bases` / npm search 读取数据库开关：开启时 npm 用 `GATEWAY_NPM_MIRROR`（默认 npmmirror），dist 用 `GATEWAY_PLUGIN_DIST_MIRROR`（缺省 jsDelivr），并保留主源回退；关闭时恢复原主源/原有失败重试。
  - 新端点 `GET/POST /api/v1/market/mirror`；发现页头部「国内镜像」开关，切换后重取目录与下载榜。浏览器实测开关改变 `npm_registry` 与 `dist_base`，重启后仍为开启。
- **B 任意 npm 包安装（显式未审查）**
  - `InstallInput` 增加 `allow_unlisted`；未列目录的包必须显式允许，仍走精确版本、sha512/包身份校验、归档安全检查，绝不执行安装脚本。
  - 类型判定：优先 `package.json` 的 `magpie.kind`/`magpie.providers`；否则在隔离 Node 宿主运行工厂，枚举 `kinds`（provider/middleware/tools/search/page/agent/routing）。无法判定 → 422，不猜。
  - 未审查包安装后 `active=false`，manifest 记 `unreviewed:true`；已安装页显示「未审查」徽章。
  - 发现页底部「已有想装的？」只接受 npm 包名；`github:`/URL/本机路径明确拒绝并解释；提交前 confirm 列出「未审查、不运行脚本、不自动启用」。
  - 测试：未列 provider 包装入成功且不启用；无 allow → 404/409；无可识别 kind → 422；目录内已有测试不受影响。
- **C GitHub tagged 目录（仅发现）**
  - 新端点 `GET /api/v1/market/tagged`：懒加载 `dist/tagged.json`（12MB/30s 上限，1 小时内存缓存），去掉 data: 图标，只保留 spec/package/repo/owner/stars/pushed/license/description/kind/icon。
  - 发现页来源增加「GitHub 标签」；卡片显示 stars/owner/未审查；GitHub-only 条目按钮禁用并说明「需要构建，本网关不执行构建脚本」。
  - 测试：本地 fixture 验证裁剪与缓存；前端验证来源切换、stars、禁用安装。
- **证据**：后端 **45 套件全绿**（新增 `market_mirror`、`market_tagged`，`packages` 增至 18（含运行时枚举分类用例））；前端 **257 过**（`pluginsDiscover.test.tsx` 11 项）；契约 **76 路径 / 92 操作**；浏览器实测镜像开关与重启持久化、发现页三项、GitHub 标签禁用安装；schema 28 备份→verify 通过（DPAPI 库无 key 文件）。
- **边界**：本机文件夹安装不做（服务器无客户端目录）；GitHub 源不构建、不安装；镜像只影响 npm/dist/tagged，不改社区 `registry.json` 地址。

---

## 2026-12-02（插件页与插件商店按参考项目重做：发现页、更新、自动刷新）

用户：「插件页太简略，点击不获取最新信息，插件更新也没有；插件商店不好用，照着参考项目把功能融进来，保持现有前端框架」。对照 `magpie_docs` 与上游 `internal/gui/assets/plugins.js` 重做了 Plugins 工作区。

- **已安装页**（仍是原来的 page/panel/button 框架）：
  - 一行一个包（不再一行一个版本），显示图标、市场名、社区徽章、类型、当前版本、安装时间、摘要、provider、连接/登录状态；版本数与回滚挪进详情抽屉。
  - 进入页面自动检查更新（`/market/packages/updates`），有更新时顶部横幅 + 每行「更新到 vX」+「全部更新」；更新 = 安装最新精确版本并启用，旧版本保留供回滚。
  - 每次进入插件页自动刷新市场目录（每页会话一次，后台请求，不阻塞已显示内容）；顶部「检查更新」可手动重查。
- **发现页**（替换原来的窄抽屉，保留 Drawer 做详情）：
  - 本周区：今日推荐（每日轮换）、下载最多（npm 搜索索引的周下载）、替代内置（目录 `replaces`）。
  - 分类计数条（接入源/中间件/Agent/工具/页面）、来源筛选、热门/名称排序、搜索。
  - 按类型分架（每架 6 张 + 查看全部），卡片含图标/社区/摘要/类型/周下载/版本/替代内置/登录状态；一键安装最新精确版本并启用；已安装未登录显示「登录」，点击回到已安装页并过滤到该包。
  - 新端点 `GET /api/v1/market/stats`：用 npm search 的 1~3 次批量查询取周下载/最新版本/发布者（三个查询并行），内存缓存 1 小时；查不到不影响目录浏览，UI 明说「未被收录的包不显示下载数」。
- **修掉两个实测缺陷**：
  1. 真实 registry 的 `replaces` 是字符串，前端按数组 `.map` 直接白屏。后端统一归一成数组，前端再做一次防御。
  2. 更新检查原先要求「最新版比所有已装版本都新」，保留旧版本回滚后「更新可用」永不消失。改为与**当前活动版本**比较（无 active 取最新已装），并在响应里加 `current_version`。
- **证据**：后端 43 套件全绿（`market` 新增 stats 测试，`package_updates` 新增活动版本判定）；前端 252 过（新增 `pluginsDiscover.test.tsx` 6 项：周推荐/分类过滤/一键安装+启用/更新/过期自动刷新/自动检查更新）；契约 74 路径 / 89 操作。浏览器实测：发现页 128 个目录条目、分类计数 52/24/29/8/15、下载榜（WorkBuddy 472k、ZCode 172k、Qoder 163k）、Qoder 真实从 0.2.84 更新到 0.2.85 后更新横幅消失。截图：发现页 `call_00_ET_JnIKypkBqpeqUFzTyeJf8873-tool-result-8180508a-d44e-42e0-a17b-54ca20ffb3c0.png`、分类架 `call_00_XlvRbl2RSu25vBh9gO4r4256-tool-result-b470ee76-04ae-48dc-a1a5-fb03ac9b211d.png`、已安装页 `call_00_cNyD6joYSAIfZlLiFbSz7115-tool-result-dc3a931e-ff50-42d8-a02b-41232ecf2d13.png`。
- **范围边界（诚实）**：参考项目的「任意 npm / GitHub 仓库 / 本机文件夹安装」没有照搬——本网关只接受社区目录内的包并校验 sha512，避免执行未审查代码；「国内镜像」仍由部署环境变量控制，没有做面板开关；GitHub `tagged.json` 的 686 个仓库未并入目录。

---

## 2026-12-02（插件登录按钮可点了 + 同步模型有就地反馈）

用户报两个现场问题：「这几个插件怎么登录选项无法点击？同步模型点击后无反应」。两个都不是渲染 bug，是功能缺口与反馈位置问题。

- **根因 1：包自有登录从未执行，按钮却被说成「没有接入实现」**。river/agnes/zcode 的 provider id 不在第一方 catalogue（或 catalogue 只有 manual），`runtimeLoginEntries` 找不到可用 spec → `disabled`。但这些包自己声明了 `auth.methods[].authorize`，magpie 由宿主执行；我们没接。
- **改了什么**
  - Node 宿主新增 `auth` op：按枚举同一套过滤后的 `method_index` 选中方法；`api` 方式返回表单元数据，`oauth` 方式运行原包 `authorize`，先回授权页，再运行包自己的 `callback` 并把 success 载荷回给控制面。`method:"code"` 也接上了：控制面把操作者粘贴的 code 写进本次登录的临时文件，包内 callback 轮询该文件完成交换。
  - `gateway-provider-host` 新增 `auth` 命令，逐行转发 flow/success/failure；`provider_host.rs` 新增长驻登录任务表（start/snapshot/take/cancel），成功载荷只允许被认领一次。
  - 新端点：`POST /market/packages/:id/login`、`GET /market/packages/logins/:login_id`、`POST .../cancel`、`POST .../code`、`POST /market/packages/:id/account`（API Key）。账号写入 Vault 并绑定同 provider 的连接；绑定后**自动同步该连接的模型**（`connection_sync.connections[].model_sync`），登录完直接有模型，不必再点一次同步。
  - 上游 401 自动续期重试：package chat 第一次收到 401 时，若连接绑定了账号，调用该账号的刷新（包账号走原包 `auth.refresh`）并重放一次；第二次仍是 401 就按上游答案返回，不会循环。
  - 包账号续期：`StoredSubscriptionCredential` 新增 `package_ref`（安装包名/版本/provider）。到期前 60 秒、手动刷新或保活循环会调用原包 `auth.refresh`，把返回的新 access/refresh/expires 合并后重新入库；`signIn:"expired"` 标记账号 invalid 并报 401。
  - 凭证形状修复：`StoredSubscriptionCredential` 新增 `package_auth`，保存包登录对象原文（`{type:"api",key,…}` 或 `{type:"oauth",access,refresh,…}`）；chat、sync、usage/checkin 钩子统一按它取 auth。此前一律塞 `{type:"oauth",access}`，包内 API-Key loader 读不到。
  - 前端新增 `PackageLoginDrawer`：API Key 表单（含 select/text prompts）与 OAuth 授权页轮询（OAuth 方法先收集 prompts 再启动，zcode 团队登录的 site 选择实测可选）；插件页运行时方法一律可点，能在 catalogue 驱动的仍走原第一方抽屉。枚举补充 prompt 的 `options`（zcode 的 site、agnes 的 keyProfile 是固定选项，之前被丢成文本框）。
- **顺带修掉宿主沙箱的真实漏洞**：实现包登录时验证发现，`chathost.mjs`/`enumerate.mjs` 里「把 `node:child_process` 的 spawn 赋值为抛错函数」对 ESM 无效（命名空间只读，赋值直接抛 TypeError，包自己的 `import { spawn }` 仍是原函数）；实测包仍能 spawn 子进程。改为 Node 权限模型（`--permission`，旧版回退 `--experimental-permission`）：只允许读包目录与 runner 自身文件，写与子进程默认拒绝；枚举不给 `--allow-net`（连网也禁），chat/hook/auth 才显式 `--allow-net`（Node 25+ 权限模型会限制网络）。证据：独立探针在 permission 下 `spawn` 返回 `ERR_ACCESS_DENIED`；`package_chat`、`plugin_hooks` 16 项、全量 43 套件均通过。
- **根因 2：同步模型的提示在页顶**。点击发生在卡片上，结果渲染在页面顶部；接口本身 0.17s 成功返回。现在按钮就地显示「同步中…」「已同步 N 个模型。」，错误也只显示在触发它的卡片（此前一个 mutation 的错误会渲染到所有卡片）。
- **证据**：`plugin_hooks` 18 项全过，新增 API-Key 形状、OAuth 全流程绑定、粘贴码成功/失败、包自有 refresh、401 刷新后重放、method 类型错配；全量后端 43 套件全绿；前端 246 过；契约 73/88（新增 5 条路径已进 openapi）。浏览器实测：插件页 River/ZCode 登录按钮 `enabled=true`，River 点开是「填写 API Key」；接入连接页 River 同步后就地显示「已同步 6 个模型。」（截图 `call_7908dd6c…png`、`call_6f5101f2…png`）。
- **剩余（诚实）**：未在预览里提交真实 API Key（避免改动预览账号）；ZCode OAuth 未发起真实授权（避免无授权访问平台）；Agnes 的 browser sign-in 依赖本机 Chrome/CDP，服务器端会明确提示改用 API Key；包账号的续期已接 `auth.refresh`（到期前/手动/保活/401 后重放一次）；第二次仍 401 时按上游答案返回，不做第三次。

---

## 2026-12-02（需求重新审计：修 4 个真实缺陷 + 全量复核；剩余距离成文）

用户：「之前是别的 AI 做的，你帮我仔细重新梳理一下需求，看一下现在距离需求还有多远」。本轮不采信任何自报，独立跑测试、实测 API、真实启动走查，结论写入 `REQUIREMENTS-DISTANCE-AUDIT.md`。

- **修掉的真实缺陷**
  1. **Anthropic 入口对 package 连接静默走第一方 adapter**（违反「不得用内置适配器代替原包」）：`/v1/messages` 现在与 OpenAI 入口共用 `run_package_chat`，原包应答再翻译成 Anthropic。测试用 mock 回显上游实收 Authorization，断言应答内容是包实际发出的 `Bearer ANTH-TOKEN`。
  2. **市场抽屉仍能「从这个包创建来源」**（旧体系生产入口，违反 R25-D）：删除按钮/表单/describe 依赖；测试改为断言其不存在；浏览器复核 128 卡 0 入口。
  3. **执行指纹无法获得且不校验**（G1 契约形同虚设）：改为 `execution_fingerprint_for(name,version,sha256)` 派生、安装视图暴露、创建时严格比对（新增 mismatch 422 负例）、前端选包后只读自动填充。
  4. **备份脚本 schema 常量漂移 26↔27**：修复并在 `contracts.mjs` 加门禁（从 migrations.rs 数迁移数与脚本常量比对；故意改回 26 时门禁确实失败）。演练 schema 27 备份→verify→恢复，表数量一致。
- **文案回归**：市场「对话调用尚未接入」已不实，改为「都在隔离宿主中运行」；模型页「接入源/选择来源」→「连接/选择连接」；密钥页客户端接入「来源模型/来源页面」→「连接模型/接入连接」；徽章「接入源插件候选」→「Provider 插件候选」。
- **本轮核实结论（详见审计文档）**：G0/G1/G2 主体、G3 双闭环（B 型含流式；River A 型目录真实同步 6+ 模型）、G4 部分、G5 部分；**G6 未开始——旧 `/api/v1/sources` 实测仍可 POST 201 并被路由**，这是「旧框架都不要了」的唯一硬门。真实平台验收仍只有历史 web-glm 一条；Linux/容器未实测。
- **证据**：后端 43 套件全绿（`run-full-tests.ps1`）；前端 242 过；契约 68/83 + 新增备份门禁；浏览器走查六页、市场 128 卡、指纹自动填充、模型/密钥页文案均复核。

---

## 2026-12-02（补 B 型闭环最后一环：账号驱动的原包模型同步；请求可 pin 指定账号）

- **核实出的功能洞（阻塞整条 B 型链）**：package 连接绑定账号后，`sync` 仍把令牌当 **api_key** 交给 QuickJS models 模式——而 `node:*` 包在 QuickJS 里跑不了。结果：**登录成功也拿不到模型**，于是 `模型@连接` 路由 404，chat 根本走不到。上轮「B 型已接」在真实账号下其实是断的。
- **账号驱动的 models 钩子**：Node 宿主新增 `models` op，跑 `provider.models(bootstrap,{auth})`（magpie 形状），网络限 declared origin；透传 free/rate/limit。`sync` 在连接**有绑定账号**时优先走它，无账号才回退原 api_key 路径。
- **抽出共享落库尾**：`persist_models` / `sync_from_rows`，让空列表判定、ready/disabled 状态、返回行在所有 sync 路径一致（避免新路径漏掉 last-good/状态处理）。
- **请求 pin 指定账号**（magpie `X-Magpie-Account`）：新增 `x-gateway-account` 头。**必须属于目标 provider**，否则 `ACCOUNT_PROVIDER_MISMATCH` 422；未知账号 404。绝不把别人的凭据发给这个厂商。契约已记录该头。
- **证据**
  - `plugin_hooks` **10 过**（新增两条）：
    - 账号模型同步：包 `import node:crypto` 且用 `auth.access` 算 md5 前缀命名模型 → 断言模型 id 带该前缀（证明凭据到达钩子且 node:* 可用）、free 模型 context=1000、paid 模型 **rate=0.5 存活**。
    - pin：mock 回显收到的 Authorization → 未 pin 得 `Bearer TOKEN-A`、pin sub_b 得 `Bearer TOKEN-B`（**观测上游实收**，不是看返回码）；跨 provider 422、未知 404。
  - workspace **43 套件全绿**；前端 **242 过**；契约 **PASS 68/83**；浏览器回归插件页 12 按钮无报错。
- **仍未做**：page/agent UI 渲染/CLI 编排（中转范围外）；真实平台验收需授权。

---

## 2026-12-02（B 型真流式：此前是全量缓冲；checkin until/captcha 与 keepAlive:false 语义）

- **自查发现的第二个言过其实**：上轮说 B 型「流式」已接，但 `chathost.mjs` 用 `resp.text()` —— **全量缓冲**。客户端要流式，实际拿到的是等vendor说完的一坨。
- **真流式（三层都改）**
  - 宿主 JS：SSE 响应改为 `for await (resp.body)`，逐块 `emit({chunk})`，末尾 `{done,savedAuth}`；非流式仍一行整包。
  - 宿主 Rust：`chat` 命令**逐行转发**runner 输出（不再只读第一行、也不等全部），`chat` 成功不再包一层 JSON。
  - 控制面：`PackageChat` 增 `frames`（阻塞 recv → 工作线程桥接到 async）与 `saved_auth_after`（轮换凭据随末帧到达）；chat.rs 用 `Body::from_stream` 转发，**不聚合**。
  - 顺带修：读线程持有 `Child` 负责 reap（原来会留僵尸），去掉 taskkill 旁路。
- **checkin 语义**（magpie plugin_checkin）：新增 `CheckinLedger`——claimed/done/ineligible/inactive 结算当天；**captcha 站当天不自解**；failed 半小时后重试；`until` 覆盖等待。循环改为每 30 分钟看一次、由 ledger 决定谁到期（厂商中午换天也能当天再问）。宿主问不到 ≠ 有结论，半小时后重试而非结算当天。
- **keepAlive:false**：新增 `authflags` op 读包声明；声明 false 的账号**只在被使用时续期**，保活循环跳过（续期有代价/refresh 被别的客户端持有的情形）。
- **测试测出的真实逻辑错**：`until` 我原来只在「未来」才采纳，导致**过去的 until 仍结算当天**。magpie 比较的是时刻，改为直接采纳（过去=该问了）。测试先红后绿。
- **证据**
  - `plugin_hooks` **8 过**（新增流式增量性测试：mock 扣住第二帧直到客户端收到第一帧，缓冲实现必然失败；新增 ledger 语义测试）；`package_chat` 1 过（协议更新后同步修正）。
  - **计时实证**（直连新建宿主 + 真 SSE 上游，帧间隔 3s）：FIRST **0.28s**、SECOND **3.28s** —— 真增量，非缓冲。
  - workspace **43 套件全绿**；前端 **242 过**；浏览器回归：插件页 12 登录按钮、无 console 错误。
- **仍未做**：page/agent UI 渲染/CLI 编排（中转范围外）；真实平台验收需授权。

---

## 2026-12-02（补实测欠账：钩子/tools/middleware 端到端验证、search 端点、两个真实缺陷、模型 free/rate 与冲突提示）

上一轮我把几条只做过**编译验证**的路径记成了「完成」。这轮先核实再补，不重复同样的错。

- **核实出的欠账（都已补）**
  - `search` 只加了宿主 op，**没有端点**——上轮误记完成。本轮新增 `GET /search/vendors`、`POST /search/ask`（vendor id `<package>:<id>`，不覆盖内置）+ 宿主 `searchlist` op。
  - usage/checkin/options/import 与 MCP tools **零测试**。新增 `plugin_hooks.rs`：真实包声明钩子→端点跑通并断言返回值（usage 窗口/checkin claimed/options key/import 两条），tools 包 MCP `<package>_<tool>` 列出+调用回显、未知工具 404、**禁用包不列任何工具**、第一方连接拒绝钩子（CONNECTION_NOT_PACKAGE）。
  - middleware 上轮只编译过。新增端到端测试：middleware 包改写 body → **mock 上游实收 model 为改写值**，证明它真的作用于出站请求。
- **测出并修掉的两个真实缺陷**
  - **宿主临时目录按 PID 命名**：控制面并发跑多个 host 子进程（chat + 每个 middleware 包）时同名目录互相覆盖/删除 → 改为 `run_tag()`（pid+纳秒+序号）唯一命名。
  - **package_chat 吞掉宿主错误**一律报 `PROVIDER_HOST_UNAVAILABLE`：改为返回宿主原因，chat 报 `PACKAGE_CHAT_FAILED` + detail。这条正是定位问题的关键——先怀疑自己的请求，别把「我请求错」写成「运行时不可用」。
- **模型 free/rate 上 UI**：此前只落库不显示。模型行显示厂商自己的 `free` 徽章与 `{rate}× 额度`（不从 rate 推 free）。
- **同 provider 多实现冲突提示**：一个 provider 同时启用两种实现时提示裸模型名有歧义、建议 `模型@连接ID`。**不照抄 magpie 的 prefer**——我们的连接允许同 provider 多账号/多站点，照抄会误报。
- **我自己测试的缺陷也修了**：手写 TcpListener mock 误解析请求，让一条**本来正确**的 middleware 链路看起来坏了；改用 axum mock 后一次通过。教训：mock 也会骗人，先用独立手段（直连宿主 + Python 真 HTTP mock）证明文件链路本身是通的，再改产品代码。
- **证据**：`plugin_hooks` 6 测试全过；workspace **43 套件全绿**；前端 **242 过** + typecheck；契约 **PASS 68 路径/83 操作**（新增 7 条）；浏览器实测模型行「免费」「0.5× 额度」正确渲染（截图，测试行已清理）；`/search/vendors`、`/mcp/tools` 实测返回空列表（未装该类包，符合预期）。
- **仍未做**：page/agent 的 UI 渲染/CLI 编排（中转范围外，已标注）；真实平台验收仍需授权。

---

## 2026-12-01（全面对齐 magpie：账号健康/模型元数据/宿主负例/版本治理/B 型执行/各钩子/非 Provider 能力）

用户要求「全部都做，所有功能和框架要向参考项目对齐」。按 MAGPIE-GAP-AUDIT.md 逐块落地：

- **A 账号健康**：续期失败退避 30s→30min（`RenewBackoff`，magpie RENEW_RETRY）；空闲保活循环 `keepalive_loop`（到期即续，magpie KeepPluginsSignedIn）；401 区分「模型不服务」与「登出」（`model_only_401`→`upstream_model_unserved`/`ModelRefused`，短冷却不标登出）。
- **B 模型元数据**：host Model 透传 free/rate（此前丢弃）；连接模型存 rate（迁移 027）；`ProviderConnectionModel.rate`。
- **C G4 宿主负例**：`host_negatives.rs`（卡死被 interrupt/kill、崩溃报失败、非法模块报失败）+ 回滚失败不切换版本。
- **D 版本治理**：withdrawn 拒新装（`PACKAGE_WITHDRAWN`）+ 市场 licence/withdrawn 徽章；安装门放开全 kind。
- **E/F Node 宿主 + B 型执行**：`chathost.mjs` 通用 hook 分发（chat/usage/checkin/options/import/tools/toolcall/middleware/search），隔离 Node 子进程、禁 spawn、网络限 declared origin、超时 kill；`package_chat` 跑原包 loader fetch 并转发应答、回写 client.auth.set 轮换凭据（`save_rotated_access`）；chat.rs 对 package 连接走 B 型。
- **G 钩子端点+UI**：`/provider-connections/:id/{usage,checkin,options,import}`；Providers 页用量面板+立即签到。
- **H 全 kind + MCP tools**：安装门收 provider/tools/page/middleware/agent/search/routing；`/mcp/tools` list/call（tools 包）。
- **I middleware**：package chat 前跑 enabled middleware 包 reshape body。
- **K checkin 循环**：`checkin_loop` 每日对声明 checkin 能力的 package 连接按压签到。
- **J 诚实范围**：page/agent 包安装登记但详情标注「不在中转范围、不作模型路由」。
- **证据**：workspace 41 套件全绿；新增 `package_chat.rs`（原包 loader fetch 对本地 mock 上游签名并返回应答，0.55s 过）；前端 239 过+typecheck；浏览器实测 Qoder 12 登录按钮、无 console 错误。
- **边界**：B 型/钩子为机制验证（本地 mock/真实包枚举），真实平台验收仍需授权；page/agent 的 UI 渲染/CLI 编排不在中转网关范围（已诚实标注）。

---

## 2026-12-01（对齐 magpie 框架：登录按钮来自运行工厂枚举，不是注册表/文本扫描）

- **改了什么**
  - **先分析框架**：写 `MAGPIE-FRAMEWORK-ANALYSIS.md`。结论：magpie 的登录按钮来自宿主**运行每个导出工厂**后读活的 `auth.methods`（host.js `init` 的 `provides`），注册表只负责发现/安装。我们之前用静态扫描+目录别名近似，所以漏（注册表没列的 provider、模板字符串标签）。
  - **Node 枚举 sidecar**：`gateway-provider-host` 新增 `methods` 命令，内嵌 `enumerate.mjs`——解包后在隔离子进程 import 模块、对每个导出工厂调用 `(stubClient)`、读 `provider.id`+`auth.methods`（type/label/prompts）。约束失败关闭：fetch/WebSocket/child_process.spawn/fs 写全 throw；不传凭据；20s 超时 kill；整目录 staging（zcode 依赖兄弟模块）。
  - **detail 端点**优先运行时枚举（`providers_runtime`+`methods_source:"runtime"`），空枚举/无 Node 回退静态（`methods_source:"static"`）。`host_path` 兼容测试二进制从 deps/ 运行（向上一级找 host）。
  - **前端**：插件行用 `useQueries` 拉每包 detail，优先 `runtimeLoginEntries`（按结构映射：password 无 text→pat、text key vpc/dedicated→对应 spec），运行时 provider 无目录匹配时按钮禁用+提示而非隐藏。详情抽屉按 provider 分组列方法。
- **为什么**：用户问「为啥 magpie 导入后能显示所有登录按钮，我们不行？不是说要完全兼容吗？」——差距在发现机制：必须运行工厂枚举，而非抄注册表。
- **证据**
  - 枚举真实包：qoder **5 provider/12 方法**（含注册表未列的 qoder-team 4 方法）、zcode **6 方法**（静态只扫到 3）、agnes 4。
  - 后端 packages 13 过（新增 `detail_enumerates_factory_providers_at_runtime`：两个工厂、team 不在注册表仍出现）；workspace 40 个测试套件全绿；前端 239 过（新增运行时全量按钮测试）；契约 PASS。
  - 浏览器实测：Qoder 行 **12 个登录按钮全启用**（含 Teams 设备/PAT/VPC/专属域）；qoder-team 设备登录发起 → 授权 URL 在 qoder.com.cn（组织域）+CN clientId；zcode 行 6 按钮、agnes 行 4 按钮（无目录匹配者禁用+诚实提示）。截图存证。
- **剩余/边界**：登录**执行**仍走第一方 adapter；Node 包原包 fetch 执行属 G3 后续。枚举只读结构、不发起登录、不碰网络。无 Node 环境回退静态并标注。真实验收仍需操作者授权。

---

## 2026-12-01（Qoder 家族全量登录：5 站点 9 方法逐行读包后接入，不再只接一个）

- **改了什么**
  - **先梳理后动手**：逐行读完 opencode-qoder-auth 0.2.84 全部 4649 行源码 + magpie 宿主 `Method` 契约，写成 `QODER-PLUGIN-MATRIX.md`（5 个 export provider × 9 个登录方法 × 全部 HTTP 接口 × token 生命周期 × 网关落点/缺口）。用户批评「我说一点改一点」，这次把整块一次做完。
  - **目录 spec**：修正 intl clientId 为 CLI 生产值 `732aef47`（旧稿误用 CN 的 e883ade2）；qoder-cn 重写（clientId e883ade2、去掉已废的 qoder-work-cn:// redirect、deviceChat 回退、4 方法：设备/PAT/VPC/专属域）；新增 `qoder-team`（组织管理域 qoder.com.cn + org 后缀，4 方法）、`qwenwork-enterprise`（输入企业域名，same_host）；`apk-qwenwork` 从「manual Key 透传」重写为设备登录（deviceOnly、target:"c" 续期、account-context 身份、QwenWork 客户端头族、redirect qwenwork-cn://）。
  - **后端登录链路**（login.rs/registry/domain/subscriptions/relay）：
    - `LoginParams` 新增 device_only / device_chat_fallback / device_refresh_endpoint / device_refresh_extra / userinfo_path / userinfo_unwrap / host_rule(vpc|dedicated|same_host) / host_rule_domain / host_rule_client_id / client_headers；`LoginMethod` 新增 `prompts`（magpie 的 inputs 契约）。
    - `outcome_from` 三分支：无 job 端点=设备令牌即 chat；job 200=换 job；job 4xx+deviceChat=回退设备令牌（CN 的正常分支，不是错误）。身份 hop 用**设备令牌**读 uid（job 令牌不服务 userinfo），deviceOnly/企业站点 uid 为空即登录失败。
    - 企业主机解析 `resolve_enterprise_hosts`：VPC 三主机规则、专属域首标签 -openapi/-gateway + 版本探测（404=Lingma 1.0 → `LOGIN_LINGMA_UNSUPPORTED` 明确拒绝）、same_host 同域；解析出的 chat/identity 主机 + uid + device_token 落库到凭据。
    - `run_qoder` 按账号主机路由（不再写死 openapi.qoder.sh）；续期按凭据类型选 job/device 端点，device 续期带 target:"c" 与客户端头族；企业账号续期走自己的 openapi 主机。
    - 设备/job 过期单位区分（device expires_in=秒，job expires_in=毫秒）。
  - **前端**：插件行/市场卡按 **provider×method 全量**出登录按钮（`packageLoginEntries` + 显式别名映射 qoder→apk-qoder、qwenwork→apk-qwenwork，不靠前缀猜）；LoginDrawer 新增 prompts 表单（先填企业主机/PAT 再发起，答案走 `inputs`）；zh/en 成对新增 loginPromptStep/loginPromptHint。
  - **契约**：login 请求补 inputs/login_id/password、platform 改为目录驱动；providers.methods 补 prompts。
- **为什么**：用户指出「明明可以登录的有很多版本，为啥现在插件登录接口只有一个？」——包导出 5 个 provider 共 9 个登录方法，网关此前只手工接了 qoder 国际站 2 个。magpie 宿主对每个 provider 独立列出全部 methods，网关必须同样全量出入口。
- **证据**
  - 后端 workspace 全绿（含 login 新增 5 个单元测试：VPC 实例名/企业 origin/首标签主机/过期单位/身份解包）；registry 33+10 过（新 spec 无 skip）。
  - 新增 `qoder-family-login-integration.mjs` 6 检查全过：CN job 拒绝回退设备令牌并在 device 端点续期、QwenWork deviceOnly 不换 job+account-context+target:c+客户端头、same_host 企业主机重建+续期路由、企业主机校验（IP/localhost/路径/http 拒绝）、缺答案 LOGIN_INPUT_REQUIRED、Lingma 404 拒绝。
  - 既有 catalogue-login（修了一处**预先存在**的 mock 缺陷：只解析 JSON body 而默认 poll 是 form，sawGrant 永假）/device-login 15/subscription 10 全过。
  - 前端 238 passed（新增多 provider 全量按钮、别名映射、prompts 表单 3 测试）；typecheck 过；契约 PASS 61 路径/75 操作。
  - 浏览器实测（重建二进制+刷新）：Qoder 插件行与市场卡各 8 个登录按钮（intl 设备/PAT、CN 设备/PAT/VPC/专属域、千问办公公有云、千问办公企业版）；VPC 填 acme → 授权 URL 重建到 acme.vpc.qoder.com.cn（CN clientId）；企业域名 → corp.vpc.qwenwork.cn 且**无 redirect_uri**；公有云带 redirect_uri=qwenwork-cn://；qoder-team 可新建连接（201）。截图存证。
- **剩余/边界**
  - 包注册表（magpie 上游）只声明 4 个 provider（qoder/qoder-cn/qwenwork/qwenwork-enterprise），**qoder-team 虽在源码导出但未注册为独立登录**，故插件行按注册表出 8 按钮；qoder-team 作为目录平台仍可新建连接+登录。这是上游注册表事实，不是网关漏接。
  - Lingma 1.0 专属域（读 IDE 缓存）未做，探测到 404 明确拒绝；签到/用量/freeView 重登/并发闸门属 G5，矩阵已备案。
  - **全部为模拟测试 + 参考项目实测结论移植，无真实账号授权证据，未完成真实验收**（REQUIREMENTS §10）。

---

## 2026-12-01（其他插件也显示登录方式：静态提取 auth.methods，Node 包诚实标注）

- **改了什么**
  - 后端 `GET /market/packages/{id}` 详情新增 `auth_methods`（对包源码做文本扫描提取 `type: "oauth"/"api"` + `label:`，不执行任何代码）与 `needs_node`（源码含 `node:` 内置模块引用）。`read_readme` 改为 `read_readme_and_methods`。
  - 前端插件详情抽屉新增「登录方式」区块：逐条列出 oauth/api 徽章 + 标签；`needs_node` 时附一句诚实说明（QuickJS host 无法执行 Node 包，此处仅静态列出声明的登录方式，暂不能本机发起登录）。zh/en 成对新增 `pluginLoginMethods`/`pluginNodeLogin`；`.plugin-methods` 样式。
  - 契约 `packageDetail` 补 `readme/auth_methods/needs_node` 字段定义。
- **为什么**：用户问「其他的插件呢，怎么没有账号登录？？」——此前只有 Qoder 手工接了登录按钮，agnes/zcode 行上什么都没有。事实是这两个包依赖 `node:child_process/crypto` 等，QuickJS 跑不了，登录无法在本机发起；但包源码里明确声明了登录方式（agnes 3 oauth + 1 api，zcode 2 oauth + 1 api），应当如实展示而不是留白。
- **证据**
  - 用真实已装包验证（只读预览库 tarball，Python 复刻同一算法比对）：agnes 4 条、zcode 3 条、qoder 0 条（其标签是模板字符串 `` `Sign in with ${site.name}` ``，文本扫描提不到；Qoder 登录已由目录手工接通，行上两个按钮仍在）。
  - 后端 packages 12 passed（detail 测试断言 needs_node=true + 2 条方法）；前端 235 passed（新增 Node 包登录方式展示测试）；契约 PASS 61 路径/75 操作。
  - 浏览器实测（重建二进制+强制刷新后）：agnes 详情抽屉列出 4 条登录方式 + Node 说明，截图确认；zcode 列出 3 条 + 说明，截图确认（README 首屏空白为截图伪影，滚动后正常绘制，DOM/计算样式均正常）。
- **剩余**：Node 包真正可登录需 Node sidecar（计划 G3+）；静态提取只认双引号字面量标签，模板字符串标签（qoder）提不到——已知局限，不影响已手工接通的 Qoder。

---

## 2026-12-01（插件/供应商页仿 magpie：修贴边、行内登录/启停/删除、README 详情）

- **改了什么**
  - 修「文字贴边」：Plugins/Providers 的卡片 `article` 只有 `source-card`（无内边距），补 `panel` 类（18px 内边距）。
  - 插件页仿 magpie 插件列表：每个已装包一行，右侧 登录/启用/禁用/删除；点击行开详情抽屉，显示版本/Provider/校验信息 + 从存储 tarball 读出的 README（纯文本，不执行）。
  - 后端新增 `GET /market/packages/{id}`（详情+readme）与 `DELETE /market/packages/{id}`（删除；被连接钉住时 409 `PACKAGE_IN_USE`，不静默删连接）。
  - 接入连接页仿 magpie 供应商页：启用改为开关 checkbox，保留 模型/同步/登录/删除，去掉冗余能力徽章行与 auth/base 提示行，界面更简。
- **为什么**：用户建议照 magpie 的模型-供应商页与插件页逻辑——登录方便、界面简洁；原卡片贴边、插件页只有「插件市场」一个按钮，登录要跨页找。
- **证据**
  - 后端 packages 12 passed（新增 detail/remove 测试：README 读出、钉住 409、删除后 404）；契约 61 路径/75 操作。
  - 前端 234 passed（plugins 新增行内动作+README 抽屉测试；provider 改用开关）。
  - 浏览器实测：插件行右侧 登录/禁用/删除 齐全，Qoder 行出两个登录按钮；点击开 README 抽屉（42KB Qoder README）；供应商页 18px 内边距、启用开关。
- **剩余**：签到（checkin）开关未做（上游用量/签到属 G5）；README 为纯文本展示，未渲染 Markdown。

---

## 2026-12-01（去掉市场重复警告：诚实说明只留一处）

- **改了什么**：删掉每张卡片/每个版本重复的三条琥珀警告——`marketNotRunnable`（每卡「不会出现在来源或路由」）、`marketRunnableBlocked`（每版本「对话调用尚未接入」）、`marketNodeRuntimeRequired`（每 Node 包一大段）。三者与灰色能力行、抽屉顶部说明重复。能力事实保留为一条灰字 `marketPackageRequires`，并去掉其「（当前隔离 host 未提供）」冗余括注；「对话调用尚未接入」的诚实说明只在抽屉顶部 `marketHint` 出现一次。三个 i18n key 从 zh/en 同步删除。
- **为什么**：用户指出这些提示没必要——同一句话在每张卡、每个版本重复，且与已有灰字/顶部说明重叠，是噪音而非信息。
- **证据**：前端 233 passed（market 测试改为断言警告已移除、能力灰字仍在、Node 包仍不出 API Key 同步）；typecheck 通过；浏览器实测市场 `market-node-runtime-*`=0、卡片/版本琥珀警告=0、能力灰字=3、顶部说明含「对话调用尚未接入」、Qoder 登录按钮仍在。
- **剩余**：Node 包不可对话是事实，仍由顶部说明与「不出 API Key 同步/建来源」的行为表达，不再逐条弹警告。

---

## 2026-12-01（修安装 502：dist 镜像回退；市场分类页与插件块内登录）

- **改了什么**
  - 安装 502 `PACKAGE_TARBALL_UNREACHABLE` 的根因是主 dist 主机（raw.githubusercontent）在本网络不可达/不携带产物。新增 `GATEWAY_PLUGIN_DIST_MIRROR`：主 dist 传输失败或 404 时按同路径重试镜像；下载字节仍按索引 sha512 校验，镜像不能换产物。无镜像时 404 仍按「无 dist」回答，不变成 502。
  - 市场分类从下拉改为分类页签（全部/agent/middleware/page/provider/tools），与参考项目的分类页一致，查找更直接。
  - 已安装且启用的 provider 包，在市场卡片内直接出该平台的登录按钮（复用 LoginDrawer），即「插件页安装后直接在插件块点登录」。
- **为什么**：用户实测 agnes 安装 502；且参考项目有分类页与插件块内登录，旧的下拉+分离登录入口查找不便、步骤复杂。
- **证据**
  - 新增测试 `an_unreachable_dist_host_retries_the_configured_mirror`（主 dist 闭端口→镜像安装成功）；packages 11 passed；clippy 通过。
  - 预览实测：`POST install agnes 0.1.2` 经镜像返回 201（18994 字节，sha512 校验过）。
  - 浏览器：市场出分类页签；Qoder 已装卡片内出「使用 Qoder 登录 / 使用 Qoder PAT 登录」。
  - 前端 233 passed。
- **剩余**：镜像需操作者配置（README 已记）；未配置镜像且主 dist 不可达时仍会 502，属网络事实而非代码缺陷。

---

## 2026-12-01（消化 Magpie 登录全流程，Qoder 登录/PAT/续期接通到连接）

- **改了什么**
  - 新增 [MAGPIE-LOGIN-FLOW.md](MAGPIE-LOGIN-FLOW.md)：把参考项目（provider-plugins / qoder README / qoder index.mjs）的 ownership、auth.methods、设备登录、PAT、job 续期、COSY 请求整套流程整理成表，并标出网关落点与缺口。
  - 登录链补全：`LoginParams` 增加 `job_token_endpoint` / `refresh_endpoint` / `pat_exchange_endpoint`；设备 poll 拿到 device token 后按参考客户端交换 job token；PAT 作为独立 login method（`begin_with_pat`）一次交换完成。
  - 续期：job 凭据存 `refresh_endpoint`+`token_json`，`subscriptions` 增加 job_shape 分支（JSON `{refresh_token}`，无 grant_type），读 token 用 `read_token/read_refresh` 兼容 `token` 字段；qoder 系平台进入 `platform_is_refreshable`。
  - 登录成功后 `attach_account_to_connection` 把账号绑到同 provider 的启用连接（写 `credential_ref`），新路由立即可用；旧 source attach 保留为无连接时的兜底。
  - 连接 transport 与 sync 共用平台 adapter（qoder 的 COSY/信封），不再一律 openai-compatible；`run_qoder` 的 userinfo 改走 openapi host。
  - Providers 页每条连接按 manifest methods 出登录按钮，复用 LoginDrawer；PAT 表单只留 PAT 单字段、标题/提示/提交条件均按 PAT 调整。
- **为什么**：用户指出「有插件但没法登录」。参考项目的登录是 auth.methods 驱动的完整链（设备/PAT→job token→续期→绑定），此前网关只到「安装/启用」，登录与续期没接，属于半成品。
- **证据**
  - 浏览器：Qoder 连接出「使用 Qoder 登录 / 使用 Qoder PAT 登录」；设备登录抽屉授权链接参数与参考一致（challenge/nonce/client_id/machine_id，无 redirect_uri）；PAT 表单单字段、输入后提交可用（未发真实请求）。
  - `cargo test` workspace 全绿；`clippy -D warnings` 通过；前端 233 passed。
  - manifest 加载测试通过（apk-qoder 双 method：device+pat）。
- **剩余**：真实 job token 验收需操作者浏览器授权或真实 PAT；包 B 型 fetch（Node 依赖）仍需独立 sidecar；空闲续期 keeper 与 usage/checkin 未移植（见 MAGPIE-LOGIN-FLOW §5）。

---

## 2026-11-30（重构切换：备份后清空旧目录，新 IA 接管）

- **改了什么**
  - 先备份再删除：用 SQLite backup API 生成一致副本，`integrity_check=ok`；原始库 schema 15、预览库 25 各一份，目录 `.local/backups/refactor-20261130-214108/`。
  - 删除旧来源/目录/账号绑定/别名/分组/验证数据：原始库 11 源、576 分组行、3 别名、13 绑定；预览库 11 源、669 模型、464 账号目录行、573 分组行、3 别名、13 绑定。保留订阅账号（20）、访问密钥（2）、请求历史（114/115）、已安装包（2）与插件缓存。
  - 新增迁移 `026_system_groups.sql`：只补空 `auto`/`free` 两行，不恢复成员或旧目录。
  - 面板一级导航改为「概览 / 接入连接 / 插件 / 模型与分组 / 访问密钥 / 请求记录」，旧「上游源」退出导航与路由；旧文件保留仅作归档，不再可达。中文界面不再混用英文 Providers。
  - 新增 Plugins 工作区：已安装包台账 + 插件市场抽屉；「接入连接」仍是唯一建立连接、批准能力和同步目录的入口。
  - 模型与分组页改为读取 Provider 连接目录与分组，不再读旧 source/旧平台；Overview 统计改为连接数与连接目录模型数；活动页与客户端示例也改为读连接和连接目录。
  - 包连接同步支持 `package` 实现：A 型先走原包 `config`（describe）取 base URL 与模型，空 base URL 自动回填；describe 不可用时才走带凭据的模型钩子。失败保留 last-good；包连接仍要求已安装包身份与执行指纹。
- **为什么**：这是重构而非兼容层。旧目录不能继续作为默认来源或隐式兜底；用户明确要求备份后删除旧数据，新 IA 必须只认新连接。
- **证据**
  - 备份校验：`original-gateway.sqlite` / `preview-gateway.sqlite` 均 `integrity ok`；备份目录含备份时计数。
  - 删除后：原始库与预览库 `sources=0`、`source_models=0`、`route_groups` 仅剩迁移重建的 `auto/free`；`requests`、`subscription_accounts`、`access_keys`、`installed_packages` 保留。
  - 预览实测：`user_version=26`；nav 6 项为「概览/接入连接/插件/模型与分组/访问密钥/请求记录」，无英文 Providers、无旧「上游源」；接入连接/插件/模型页均加载，插件页显示 2 个已安装包；系统空组 auto/free 已重建；旧数据不再进入 `/v1/models`。
  - 前端 **233 passed（36 文件）**；workspace Rust 全绿；契约 **60 路径 / 73 操作**。
- **剩余**：G3 包 A/B 型真实执行、账号授权与续期；G4 宿主版本撤销/并发/崩溃负例；G5 Middleware/Hooks/Page 落点；G6 旧 API 写入关闭、旧来源页文件删除与最终切换预演。

---

## 2026-11-30（G2 连接目录与选路 + Providers 工作区首版）

- **改了什么**
  - 迁移 `025_connection_models.sql`：连接自有模型目录、连接级加密凭据和显式 `allow_private`。
  - 新增 `GET/POST /api/v1/provider-connections/{id}/models`、`POST …/sync`：只对已批准 `models` 能力、已启用、第一方 `openai-compatible` 实现同步；失败保留 last-good 目录并记录错误码。
  - 两条入站共用新选路：`model@pc_...` 显式目标、别名链路、分组都接受新连接；连接禁用、能力未批准、模型不在目录时明确报错，不回退到旧来源。
  - `/v1/models` 增加新连接目录（`model@pc_...`）；旧来源目录在切换期仍保留，G6 移除。
  - 新 Providers 一级工作区：列表/新建（first-party 或已安装原包）/启停/同步/查看模型/删除；导航在概览之后加入 Providers，旧上游源暂留到 G6。
- **为什么**：G2 要让选路只认“连接 + 精确模型”；只加 API 而不给可用页面，操作员仍无法建立和验证连接。
- **证据**
  - 新增 6 项 `provider_connections` 测试：注册/授权、包身份负例、目录同步与失败保留、显式目标、禁用/未批准/缺失连接不回退、Anthropic 入口共用解析。
  - workspace Rust 测试全绿；`clippy -D warnings` 通过；契约 **60 路径 / 73 操作**；迁移后 `user_version=25`。
  - 前端 **272 passed（36 文件）**；浏览器实测 Providers 页新建 `UI Probe` 连接成功并显示“已创建连接/已停用”，测试连接随后通过 API 删除。
- **剩余**：包 A/B 型执行、账号/续期、目录验证任务、旧来源管理 API 关闭、Plugins 工作区、G3–G6 切换均未完成；旧 `上游源` 页仍在导航中。

---

## 2026-11-30（Magpie G0 退役盘点 + G1 连接契约首片）

- **改了什么**
  - 新增 [G0 退役清单](MAGPIE-G0-RETIREMENT-INVENTORY.md)：冻结参考快照与候选版本，逐项列出旧页面、平台目录、28 个适配器文件、旧来源/订阅/验证后端、市场宿主和消费者的处置；统计预览库 11 源 / 669 模型 / 13 绑定 / 573 个 free 成员 / 3 个失效别名 / 115 条请求。
  - G1 首片：迁移 `024_provider_connections.sql` 与 `ProviderConnection` 领域类型；实现存储 CRUD 和 `GET/POST /api/v1/provider-connections`、`GET/PATCH/DELETE /api/v1/provider-connections/{id}`。
  - 能力批准走显式 PATCH：安装/注册不等于授权，默认能力为空；PATCH 可替换批准集合并启停，revision 递增，实现身份不可变；禁用保留已批准清单。
  - 连接注册强制精确实现身份：first-party 要 `implementation_id`；package 要已安装的包名/版本/sha256 和 `execution_fingerprint`，摘要不一致或未安装分别返回 422；同一 Provider+站点出现不同实现返回 409，不按“最后安装”胜出。
  - 能力按显式批准清单保存（默认空），凭据只存不透明 `credential_ref`，不接收/返回密文字节；state 只表达 unconfigured/ready/disabled，不代表真实上游可用。
- **为什么**：旧来源体系整体退役必须先有影响面和版本基线；G1 用新对象锁住“哪一版、哪份内容、哪种实现、批准了哪些能力”，后续 G2 才能只按新连接选路。
- **证据**
  - 新增 `crates/gateway-control/tests/provider_connections.rs` 4 项：first-party 注册与未知能力拒绝、package 摘要/未安装/实现冲突负例、删除与不透明凭据引用、PATCH 授权/rev 递增/身份不变。
  - workspace Rust 测试全绿（含新增 4 项）；`clippy -D warnings` 通过；契约 **58 路径 / 71 操作**；迁移后 `user_version=24`。
  - 预览实例实测：`POST` 新建 first-party 连接返回 201/`status=ready`，列表可见；`PATCH` 批准 `chat`+`models` 后 `status=ready`、`revision=2`；`DELETE` 204 后列表为空，测试行已删除。
- **剩余**：G1 仍非完整：能力批准变更接口、第一方实现注册表、非 Provider 格式注册未做；G2–G6 未开始，旧来源仍在新流程外运行；本片未改前端，未切换数据或调用真实上游。

---

## 2026-11-30（调整范围：替换旧来源体系，按 Magpie Provider 与插件重建）

- **改了什么**：重写[专项计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md)的目标架构、页面边界和切换工单，同步 R25、需求与总计划。新版按 Provider 执行归属组织账号、目录和转发；Providers 与插件并列；旧来源、目录和页面退出新版正式链路。
- **为什么**：用户明确现有模型接入源和接入源页框架都不要，不能继续按旧页内增设插件入口执行。
- **证据**：专项计划引用用户原话和 Magpie ownership 契约，并列出旧链接、旧写入、旧模型、路由和后台任务退役门槛。此次仅改文档。
- **剩余**：G0–G6 尚待实施；未切换来源、未迁移数据、未构建或浏览器实测、未调用真实上游。

---

## 2026-11-30（Magpie 插件兼容与业务接入专项计划）

- **改了什么**：新增 [Magpie 兼容专项计划](PLAN-2026-11-30-MAGPIE-COMPATIBILITY.md)，从需求台账 R25、总计划 P3-M 和 §10 链接；保留既有安装与宿主交付的历史记录。
- **为什么**：市场安装、原包模型发现与实际业务使用是不同层次。整改重点是补精确版本的来源绑定、真实请求钩子和非 Provider 分类的业务应用，不是新增入口。
- **证据**：专项计划 §2 记录源码落点以及当前断点；§4–§6 给出分类处置、G0–G6 工单和验收证据要求。本次仅修改文档，未重新运行测试、浏览器或真实上游。
- **剩余**：专项工单待实施；尚无 Magpie 原包真实转发验收。

---

## 2026-11-30（安装版本自动填充 + 长模型列表懒渲染/分页）

- **改了什么**
  - 新增 `GET /api/v1/market/packages/latest?package=...`：先查 npm `latest`（4 s 预算），失败再查社区 `dist/index.json`；返回 `{package, version, source}`。
  - 市场「安装版本」打开时自动填入最新版，字段仍可编辑；安装仍要求精确 semver 并校验 sha512。查询失败时留空并提示手动填写，不编造版本。
  - 来源卡的模型列表只在展开时挂载，每页 40 行，带过滤框与「显示更多」；修复源级「测试连接」按钮因读取已删除下拉的空值而永久禁用的问题。
  - 分组成员每页 50 行 +「显示更多成员」，`free` 组 573 个成员不再一次性挂载。
  - 订阅能力文案改为与证据一致：web-glm 已完成真实调用，Claude Code / WorkBuddy / Cline 仍未完成真实验收。
  - 修复过滤计数在窄容器中被压成竖排的 CSS。
  - 已安装版本的重复安装不再报原始 409：预填时即识别“该版本已安装”，显示提示并禁用「安装并校验」；后端仍返回 409 时也转成同一提示，不再暴露 `PACKAGE_ALREADY_INSTALLED` 错误块。
  - 依赖 `node:*` 的包（Qoder / ZCode 等账号登录型 Provider）不再显示「用 API Key 同步原包模型」和「创建来源」：改为说明它使用平台账号登录、当前 QuickJS host 不提供 Node 能力，不能用 API Key 代替。相关按钮文案也从含糊的「Key / 凭据」改为明确的「API Key」。
- **为什么**：要求手输版本的理由是“精确锁定并校验一个已发布的包”，但让操作员自己记版本号没有必要；自动填入 latest 保留了精确安装契约。来源页常驻 657 行模型（约 9k DOM 节点）导致点击与截图卡顿，分页后降到约 2.4k。
- **证据**
  - 前端 **269 passed（35 文件）**；Rust `package_updates` **1 passed**；`clippy -D warnings` 通过；契约 **56 路径 / 66 操作**。
  - 浏览器：来源页节点 **9608 → 2454**、按钮 **773 → 112**、折叠时模型行 **0**；展开 Kilo 为 40 行、显示更多后 80 行、过滤 `kilo-auto/free` 后 1 行；`free` 组展开 50 行、显示更多后 100 行。
  - 市场安装表单实测自动填入 **0.1.9**（dist 源）；接口实测 npm 包返回 `7.65.0`（npm）。
  - 已安装的 `opencode-zcode-auth 0.1.76`：打开安装表单自动填入 0.1.76，显示「已安装」且提交按钮禁用，不再产生 409。
  - 已安装的 `opencode-qoder-auth 0.2.84`：条目只剩「禁用」，不再出现 API Key 同步/建来源；提示 `node:child_process …` 与「使用平台账号登录，不能用 API Key 代替」。核对原包 README/index.mjs：Qoder 用 PKCE 设备码或 PAT 换取 job token，`models(provider,{auth})` 取的是 `type:"oauth"` 凭据，而非 API Key。
- **剩余**：npm 不可达时，dist-only 包的最新增值查询最多多等约 4 s（有“正在获取最新版本…”提示）；dist 索引未做进程内缓存，每次打开安装表单会重新拉取。该 zcode 包声明需要 `node:child_process` / `node:fs` / `node:module` 等 Node 能力，当前 QuickJS 隔离 host 不提供，安装/启用后仍不能用于对话；这是运行时边界，不是安装错误。

---

## 2026-11-28（预览启动 + 市场文案纠正：别再写「运行时未实现」）

- **改了什么**
  - 用 `.local/data` 的副本启动本机预览（127.0.0.1:8830，令牌单独存放），原数据目录未改动；社区目录由 18951 静态服务提供。
  - 市场抽屉文案从 M2 阶段的「运行时未实现，包不可调用」改为与 M3 一致：隔离 host 已能跑描述与模型发现，对话调用尚未接入。同步改 zh/en 文案与 market 测试断言。
- **为什么**：M3 已交付 describe/models/source，界面上仍写“运行时未实现”属于事实错误；用户按界面判断能力会被误导。
- **证据**
  - 前端 `npm --prefix web-src run test`：**262 passed（35 文件）**，market 8 项断言新文案。
  - 浏览器实测：登录→概览 10 个已启用来源、660 条路由；市场刷新后显示 128 条，卡片文案为「当前隔离 host 只运行描述与模型发现，对话调用尚未接入」；截图见本轮浏览器记录。
  - `/api/v1/health` 带令牌 200；`/app/` 返回 `index-BmMOQ7s9.js`（重新嵌入）。
- **构建注意**：本机默认 Rust 工具链是 `stable-x86_64-pc-windows-gnu`，其自带 `dlltool.exe` 在 Windows 上 `CreateProcess` 失败，导致 `windows-sys` 编译中断；改用 `cargo +stable-x86_64-pc-windows-msvc` 并在 VsDevCmd 环境中构建成功。
- **剩余**：预览进程与静态市场服务仅在本次会话内运行；对话调用仍未接入隔离 host。

---

## 2026-11-28（P3 账号级单账号同步：`account_id` 选择器 + 每行按钮）

- **改了什么**
  - `POST /sources/{id}/sync?account_id=...` 显式只刷新一个已绑定账号；未绑定账号返回 `ACCOUNT_NOT_BOUND`；该账号失败时不发布空目录。
  - 账号级并集仍保留其他账号 last-good；单账号成功只替换该账号行，来源目录重新求并集。
  - 账号池每行新增「同步此账号」按钮；成功沿用“来源目录共 N 个模型”提示，并刷新来源/目录/账号查询。
- **为什么**：全量同步能修复并集，但排障时需要只重试某个失败账号，而不触碰其他账号。
- **证据**
  - 门禁：Rust **493 passed / 0 failed**（账号并集测试增加按账号选择与未绑定 400）；前端 **262 passed（35 文件，账号池 5 项）**；契约 **55 路径 / 65 操作**。
  - 浏览器：账号池行按钮同步成功，提示“已同步全部账号，来源目录共 2 个模型”，来源 `models=["m-one","m-two"]`、`model_count=2`；截图 `78-account-pool-sync-one-1440-zh-light.png`。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-28k/`）。
- **发布物**：release 重建，`gatewayd.exe` 16,496,128 字节、sha256 `3a36a48d…`。
- **剩余**：账号级“只允许哪些模型”的权限模型仍未做；后台自动刷新仍不做。

---

## 2026-11-28（M2/M4 包更新检查：最新版本 + 更新可用标识）

- **改了什么**
  - 新增 `POST /api/v1/market/packages/updates`：按已安装包查 npm `latest`；npm 404/失败时才查社区 `dist/index.json`，比较语义版本，返回 `latest_version`、`source`、`installed_versions`、`update_available` 和稳定错误码。
  - 市场抽屉新增「检查更新」；已安装包若有新版，在包分组显示「更新可用 {version}」。安装仍走原有精确版本表单，不自动更新。
  - 修复浏览器测试暴露的 30 秒延迟：原实现每次请求都先抓 dist 索引；现改为只有 npm 失败才懒加载，且一次请求只抓一次。
- **为什么**：M4 要求显示“更新可用”；只有安装/回滚而没有更新检查，操作员不知道是否落后。
- **证据**
  - 门禁：Rust **493 passed / 0 failed**（新增 npm latest/dist fallback/无来源错误 1 项）；前端 **261 passed（35 文件，market 8 项）**；契约 **55 路径 / 65 操作**；`verify` exit 0。
  - 浏览器合成包：安装 1.0.0 → 「检查更新」→ 显示「更新可用 2.0.0」，API `latest_version=2.0.0`、`source=npm`；截图 `77-market-update-available-1440-zh-light.png`。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27j/`）。
  - release 重建：`gatewayd.exe` 16,488,448 字节、sha256 `19538395…`。
- **剩余**：安装新版本仍由用户显式选择；没有后台自动更新；真实 npm/dist 之外的签名/发布者信任未做。

---

## 2026-11-27（P3 账号级目录并集：迁移 023 + 全账号同步 + 账号池 UI）

- **改了什么**
  - 迁移 023 新增 `source_account_models`：按 `(source_id, account_id, model)` 记录每个账号上次成功同步列出的模型；来源级 `source_models` 仍是对外并集，`Source.models` 仍是兼容列表。
  - `POST /api/v1/sources/{id}/sync?all_accounts=true` 显式遍历已绑定账号：逐个取 token、抓目录、替换该账号行；单账号失败不删除其他账号，失败账号保留 last-good；全部账号失败才返回错误，不发布空目录。
  - 来源目录取所有账号并集；单账号同步也会记录该账号行，后续 union 有据可查。
  - `GET /sources/{id}/accounts` 增加 `model_count`（上次账号目录的模型数；未同步为 null）；账号池 UI 显示数量并提供「同步全部账号」，成功显示“来源目录共 N 个模型”。
  - `backup.ps1` schema 上限 22→23。
- **为什么**：一个来源多个账号时，单账号目录会低估可用模型；失败账号也不应把另一个账号仍能服务的模型删掉。
- **证据**
  - 门禁：Rust **492 passed / 0 failed**（新增 all-account union 1 项：两账号并集、单账号失败保留 last-good、恢复后再次并集）；前端 **260 passed（35 文件，账号池 4 项）**；契约 **54 路径 / 64 操作**；`verify` exit 0。
  - 浏览器：`Pool UI source` + 静态账号 → 账号池显示“2 个模型”→「同步全部账号」→ 提示“来源目录共 2 个模型”，API `models=["m-one","m-two"]`、`model_count=2`；截图 `75-account-pool-sync-all-1440-zh-light.png`。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27i/`）。
  - schema 23 备份 `integrity ok`、verify 通过；release 重新构建，`gatewayd.exe` 16,440,320 字节、sha256 `082a696d…`。
- **未做**：账号级权限/按账号可见性没有建模，并集仍是来源级；后台自动刷新仍不做；真实多账号平台验收未做。

---

## 2026-11-27（M4 UI：已启用包“同步账号模型”）

- **改了什么**
  - 市场已安装台账的“已启用”行新增「同步账号模型」；表单只要求 API Key，调用 `POST /market/packages/{id}/models`，展示原包返回的模型 id/名称（最多 20 条）与数量。
  - 该调用只读原包目录，不创建/修改来源；失败显示 503/504/422 稳定错误；API Key 不落日志、不回显。
  - 只有活动版本显示入口；未启用/已禁用仍只有启用/回滚。
  - 中英文案、移动端表单/列表样式与 API 客户端同步。
- **为什么**：M3 的 `provider.models` 已经能跑，但操作员只能靠 curl；M4 需要可见入口，且要明确“这是账号目录，不是来源创建/调用”。
- **证据**
  - 门禁：Rust **491 passed / 0 failed**；前端 **259 passed（35 文件，market 7 项）**；契约 **54 路径 / 64 操作**；`verify` exit 0。
  - 合成包浏览器验收：本地 npm/market 目录安装 `demo-magpie@1.0.0` → 启用 → UI 输入 Key → host 调本地 `/v1/models` → 显示 `demo-one`/`demo-two`、`原包返回 2 个模型`；截图 `73-market-sync-models-form-1440-zh-light.png`、`74-market-sync-models-result-1440-zh-light.png`。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27h/`）。
- **发布物**：release 重新构建，`gatewayd.exe` 16,404,480 字节、sha256 `21bc602e…`；解包校验仍包含 host 二进制。
- **剩余**：真实 River Key 的 models/call/stream 未验收；包仍 `runnable:false`。

---

## 2026-11-27（P5 部分：免费车道真实调用验收）

- **环境**：复制 `.local/data` 到临时目录后启动当前 HEAD（原库未启动、未迁移）；随机管理员令牌只写临时文件；访问密钥运行时创建；未使用付费订阅账号。
- **Kilo Gateway 免费池（真实上游）**
  - `GET /v1/models`：660 条可调用条目；`POST /sources/{id}/sync` 真实返回 **465** 个模型、`status=ok`。
  - 非流式 `kilo-auto/free`：HTTP **200**，3 秒内返回，`finish_reason=length`，usage 52/8/60，`cost=0`。
  - 流式同一模型：HTTP **200**，4 个 data 帧，末帧 `finish_reason=length`，以 `[DONE]` 结束。
  - 重启同一数据目录后再调用：HTTP **200**，模型列表仍 465、来源 `verified`，证明真实调用与目录都持久化。
  - Anthropic 入口 `/v1/messages` 同一免费模型：非流式 HTTP **200**（`stop_reason=max_tokens`，usage 52/8）；流式 HTTP **200**，事件 `message_start → message_delta(stop_reason=max_tokens) → message_stop`。
- **真实错误路径**：Our Free Model 的 `deepseek-v4.1-flash-free` 在网关内返回 **429 `upstream_rate_limited`**，没有被伪装成空成功。
- **web-glm 免费 guest 车道**：`/subscriptions/login` 免费 guest 授权成功，新建账号并绑定来源；`glm-4-flash` 非流式 HTTP **200**（内容 `pong`），流式 HTTP **200**（`finish_reason=stop`、`[DONE]`），约 2 秒。自动目录同步一次 `upstream_request_rejected`，来源标记 `stale`，但聊天成功；记录这个目录/聊天不一致，不据此改 adapter。面板截图 `76-real-webglm-guest-activity-1440-zh-light.png`。
- **客户端协议免费账号尝试（未通过）**：DeepSeek 网页 Cookie 返回 401 `upstream_authentication_failed`；元宝返回 401/502；豆包非流式 502、流式 200 后 `STREAM_TRUNCATED`；小浣熊 404 `upstream_request_rejected`。这些账号状态均为 `unknown`，先按“凭据过期/账号不可用”记录，不据此判定 adapter 正确或平台永久拒绝；未做重新登录。
- **面板证据**：请求记录页显示 `kilo-auto/free` 的 200、耗时、首字节时间与用量；截图 `72-real-free-lane-activity-1440-zh-light.png`。
- **未完成**：客户端反代与订阅平台各一条真实链路仍未验收；免费 Magpie 包 `zen-free` 需要 `node:fs`/`node:crypto` 等宿主能力，当前宿主不提供，不能作为真实原包样板。付费账号未使用。

---

## 2026-11-27（M3 宿主 fetch + provider.models）

- **改了什么**
  - `gateway-provider-host` 新增 `models` 模式：异步 QuickJS 运行时执行未改源码的 `provider.models`；宿主提供 `fetch`，只允许 provider 配置声明的 origin（scheme+host+port），无重定向、15 秒超时、2 MiB 上限；密钥经 stdin 传入，不写 argv/日志，也不出现在响应里。
  - `fetch` 在 QuickJS 内是异步桥：JS `await fetch()` → Rust `ureq` 同步请求 → 返回 `{ok,status,body}`；`getAuth`、`AbortSignal`/`AbortController` 由宿主补齐。非白名单 URL 直接拒绝。
  - gatewayd 新增 `POST /api/v1/market/packages/{id}/models`：包必须为活动版本，`api_key` writeOnly；返回原包列出的模型（含 context/output/modalities/reasoning），不创建/修改来源。
  - 测试新增 host `models` 2 项（本地 mock 的 fetch+models；非 provider origin 被拒）；产品 mock 全链测试扩展为先调 models 再 source→sync→chat。
- **为什么**：M3 的“目录”不能只靠 config 里的 bootstrap 模型；原包的 `provider.models` 往往要访问平台。没有受控 fetch，就不能证明目录钩子在隔离环境里可用。
- **证据**
  - 门禁：Rust **491 passed / 0 failed**；前端 **258 passed**；契约 **54 路径 / 64 操作**；`verify` exit 0。
  - host 测试输出：本地 mock 返回 `m-one/m-two`（context 1000/output 100/image+text/reasoning），stdout 不含测试 Key；`fetch("http://evil.example/steal")` 返回 `ok:false`。
  - 产品 mock：`/packages/pkg_mock/models` 返回 2 个模型，随后 source→sync→chat 仍得到 `mock-ok`。
- **发布物**：重新构建 release，`gatewayd.exe` 16,400,384 字节、sha256 `8d1b4e34…`；解包后的 host 用同一 `models` 请求对本地 mock 返回 2 个模型，证明打包产物可用。
- **未做**：没有真实 River 调用；`provider.models` 的刷新/流式/续期未验证；市场 UI 没有“同步账号模型”入口；包仍 `runnable:false`。

---

## 2026-11-27（M4 UI：已启用包“创建来源”闭环）

- **改了什么**
  - 市场已安装台账的“已启用”行新增「创建来源」按钮；表单先调 `describe` 显示原包返回的 provider/name/base_url/模型数，再要求来源名称与 API Key/凭据。
  - 提交调用 `POST /market/packages/{id}/source`；成功提示“已创建来源 X，包含 N 个模型”，刷新来源列表；失败保留表单并显示稳定错误码。
  - 只有 `enabled`（活动版本）显示入口；未启用/已禁用版本仍只有启用/回滚，不提供假入口。
  - 中英文案、移动端表单样式与类型/API 客户端同步；市场仍固定显示“运行时未实现”，不把创建来源等同于可调用。
- **为什么**：M3 的 describe/source 已经能跑，但操作员不能只靠 curl；M4 要求从市场完成“安装→启用→配置来源”，这一步补上可见闭环。
- **证据**
  - 门禁：Rust **489 passed / 0 failed**（新增 package→source→sync→chat mock 全链 1 项）；前端 **258 passed（35 文件，market 6 项）**；契约 **53 路径 / 63 操作**；`verify` exit 0。
  - 全链模拟：合成原包 config 指向本地 mock；`/source` 创建来源（`allow_private` 显式 true）→ `/sources/{id}/sync` 得到 m-one/m-two → 用访问密钥调 `/v1/chat/completions` 得到 `mock-ok`。证明原包产出的来源能走现有 OpenAI 执行器，不依赖真实平台。
  - 浏览器 1440：River 行点「创建来源」→ 显示 `River · https://api.river.ai/v1 · 6 个模型` → 填名称/假 Key → 提示“已创建来源”，来源数 10→11；截图 `68-market-source-form-1440-zh-light.png`、`69-market-source-created-1440-zh-light.png`。
  - 浏览器 390：同一流程无横向溢出，来源数 11→12；截图 `70-market-source-form-390-zh-light.png`、`71-market-source-created-390-zh-light.png`。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27g/`）。
- **发布物**：UI 改动后重新构建 release，`gatewayd.exe` 16,298,496 字节、sha256 `7f8cd0979b0a7e906a64e62bf92c49933d1b0dc44037f7198491935b58a78e5a`；解包校验同时包含 `gateway-provider-host.exe`。
- **剩余**：host 仍不执行 `provider.models`/真实 `auth.loader`/流式；没有真实 River 调用；包仍 `runnable:false`。`allow_private` 只为本地 mock/自建内网来源显式开放，默认 false。

---

## 2026-11-27（M3 worker host + describe/source API）

- **改了什么**
  - 新增 workspace crate `gateway-provider-host`：独立进程，内嵌 QuickJS 0.14，读取 JSON-lines 协议；`describe` 接收 base64 tarball，在内存中 gzip/tar 解包 `package/index.mjs`，调用未改源码的插件工厂与 `config`，返回 provider id/name/base_url/models。
  - 沙箱边界：64 MiB 堆上限、10 秒 CPU 中断、tarball 8 MiB、模块 2 MiB、模型 500；`process`/`require` 不存在，`fetch` 在 describe 模式直接抛错；tar 路径拒绝 `..`/反斜杠；无文件/环境/命令/网络能力。
  - gatewayd 新增 `POST /api/v1/market/packages/{id}/describe` 与 `POST /api/v1/market/packages/{id}/source`：前者从 `installed_packages` 的 tarball 调 host，后者要求包是活动版本，把 host 返回的 base_url/models 与用户输入的密钥写成 `openai-compatible` 来源；host 找不到/超时/拒绝分别映射 503/504/422。
  - release 脚本把 `gateway-provider-host.exe` 放进发布包并在解包后校验；Dockerfile 同时复制两个二进制；host 必须与 gatewayd 同目录。
  - 协议支持 `shutdown`；错误只返回稳定文本，不回显脚本内容。
- **为什么**：M3 需要一个真正独立的 worker 载体，而不是把 QuickJS 放进 gatewayd；这一层解决“原包如何被安全加载、产出 Provider 配置并落成来源”，再接真实调用。
- **证据**
  - 门禁：Rust **488 passed / 0 failed**（host 协议 2 项 + source API 1 项：缺失/未启用/无 host/成功）；前端 **257 passed（35 文件）**；契约 **53 路径 / 63 操作**；`verify` exit 0。
  - 真实 River：已安装 0.1.1 启用后，`POST /source` 经 host 创建来源，`base_url=https://api.river.ai/v1`、6 个模型、`auth_kind=bearer`、`has_secret=true`，密钥只入 Vault；未发真实上游请求。
  - 发布包：解包后同时含 `gatewayd.exe` 与 `gateway-provider-host.exe`；直接向打包 host 发 River tarball，返回 `ok=true`、provider `river`、6 个模型。
- **未做**：host 的 `fetch` 仍禁用，尚未运行 `provider.models`/真实 `auth.loader`/流式调用；没有 UI 的“创建来源”表单；所有包仍 `runnable:false`，M4 调用闭环未完成。

---

## 2026-11-27（M2 补齐社区 dist 安装回退，真实安装 River 0.1.1）

- **改了什么**
  - 安装流程仍先查 npm 的精确版本；只有 npm 返回 404（“这个版本不在 npm”）才回退社区 `dist/index.json`，其他 npm 失败不被 dist 掩盖。
  - `dist` 路径校验：索引上限 16 MiB、拒绝重定向；条目必须有 `file` 与 sha512 `integrity`；tarball 必须与配置的 dist 同源同端口，禁止 userinfo/query/fragment；索引里的 manifest 若给出 name/version 必须匹配。
  - 新增 `GATEWAY_PLUGIN_DIST_URL`（默认社区 `dist/` 分支）；索引 404 视为“该版本无受信来源”，不伪装成网关故障。
  - 下载/解包/校验/storage 复用 M2 原路径：tarball 8 MiB、解压 32 MiB、512 文件、tar 路径安全、包身份与平台检查、无生命周期脚本执行。
- **为什么**：52 个 Provider 包里 29 个只在社区 `dist`；只做 npm 会让“兼容 Magpie 插件”在安装层就断掉，River 这类干净候选也装不进来。
- **证据**
  - 门禁：Rust **485 passed / 0 failed**（新增 3 项 dist 测试：npm 404→dist 成功、dist 完整性不符/缺版本不留行、npm 500 不触发 dist）；前端 **257 passed（35 文件）**；契约 **51 路径 / 61 操作**；`verify` exit 0。
  - 真实来源：`@magpie-community/opencode-river-auth@0.1.1` 经 npm 404 → 社区 dist 安装成功，13,130 字节、6 个文件、sha512 校验通过、`provider_ids=["river"]`、`runnable:false`。
  - 浏览器：插件市场已安装台账显示 River `0.1.1／已安装／node:fs／运行时未实现`，1440 无溢出；截图 `67-market-dist-only-river-1440-zh-light.png`。
- **剩余**：M3 worker 接网关、River 的本地 mock 目录/调用、真实 River 调用（需 P5 授权）；签名/发布者信任仍没有。

---

## 2026-11-27（M3 运行时决策：52 个 Provider 包静态盘点，River 作为 PoC）

- **改了什么**：新增决策文档与独立 PoC，不改产品代码。对社区 52 个 Provider 包做只读静态盘点：22 个在 npm、29 个仅社区 `dist`、1 个两处都没有；成功扫描 51 个。51 个都有 `node:fs` 读取，32 个出现 `spawn/exec/fork` 迹象，38 个使用 `process.env`，23 个有文件写入，45 个使用 `fetch`。
- **关键发现**：大量 `node:fs` 只是包装层读取自己的 `package.json`，不能按 import 名单一票否决；`@magpie-community/opencode-river-auth@0.1.1` 的 `index.mjs` 没有任何 `node:` import，是 API Key + OpenAI 兼容的干净候选。qoder/kiro/cursor 等需要外部凭据/进程的包不进入首批。
- **决策**：新增 [M3-RUNTIME-DECISION.md](M3-RUNTIME-DECISION.md)，建议独立 worker + 内嵌 QuickJS + 宿主中介（包内只读视图、按目的地约束的 `fetch`、无 env/进程/原始网络），拒绝主进程、无隔离 Bun/Node、OS 子进程单边界和 TOML 改写。PoC 目标 River，先做本地 mock 的加载/认证/目录/负例，不调用真实 River。
- **PoC 第一门**：新增 `poc/m3-runtime/`（独立 crate，不进产品 workspace/发布物）。未改源码的 River `index.mjs` 在 QuickJS 中加载；`config` 得到 6 个 bootstrap 模型，`auth.loader` 得到 baseURL/假 Key，`provider.models` 得到 2 个模型行；`process`/`require` 不存在、`import("node:fs")` 与非白名单 fetch 被拒绝；CPU 中断在 10,002 次检查后终止死循环，8 MiB 内存上限让 64 MiB 分配失败；父进程 kill 死循环 worker 后能启动新 worker 继续列模型。
- **PoC 第二门**：输入改为 `river.tgz`，由 Rust 在内存中 gzip/tar 解包并只取 `package/index.mjs`（不写盘），不再依赖预解压文件；单进程与 worker/parent 重跑输出一致。仍是从外部文件读 tarball，尚未接网关 `installed_packages` BLOB。
- **为什么**：R25 的关键路径是“未改源码的原包可运行”，必须先证明隔离与能力边界；直接加启用按钮或拿安装成功当兼容都不是 M3。
- **证据**：`M3-RUNTIME-DECISION.md`、`poc/m3-runtime/README.md`；记录输出 `loaded=ok export=RiverPlugin ... models=2 ... denied_import=true denied_fetch=true`、`limits=ok cpu_interrupt=true memory_limit=true`、`worker=ok load=ok models=2 killed=true restart=ok`；静态扫描输出在 Temp（不入库），未执行任何真实上游请求；计划 §9/§10 与 R25 已同步。
- **剩余**：Rust 宿主 fetch 中介、从 `installed_packages` 解包、worker stdio 接网关、River 本地 mock 的目录/调用、29 个仅 `dist` 包的安装回退、真实来源验收（需 P5 授权）。

---

## 2026-11-27（整改计划二次整理：现行任务台账）

- **改了什么**：只改文档，不改产品代码。计划 §1/§5 更新为当前工作树事实（170 个变更路径/59 未跟踪、schema 22、Rust 482/前端 257/契约 51-61）；§6 P3-M 标注 M1/M2 已交付、M4 UI 部分交付、M3 未实现；新增 §10「现行整改台账」，按 R25 四层重排剩余任务与阻塞；§9 历史证据保留并注明以 §10 为执行顺序。
- **为什么**：用户更新了「兼容 Magpie 插件和插件市场」的计划；旧 §5 仍写迁移 019、87+18 改动和“P3-M 尚未实现”，与当前工作树矛盾，会让接手 AI 重做已完成部分或低估 M3 的关键路径。
- **证据**：计划 §1/§5/§6/§9/§10 与 R25 文本核对；当前门禁沿用 `.local/verify-final-p3.log`（482/257/51-61）和 `.local/ui-audit-2026-11-27e/`（12/12）。本轮未新增代码、未重跑门禁、未提交。
- **剩余**：M3 隔离运行时选型/PoC、M4 调用闭环、P3 账号级并集、Linux 实机、P5 真实调用（需授权）、commit/push（需授权）。

---

## 2026-11-27（P5 就绪盘点，未做真实调用）

- **改了什么**：无代码改动；只读清点本机 `.local/data`（复制到临时目录后启动，原库未动），没有发出任何真实上游请求。
- **盘点结果**：订阅账号 20 条，其中 `web-glm` 多条 active、`apk-qoder` active、`wb-gateway` active，另有 qoder/orcaterm/raccoon/yuanbao/deepseek/kilo/zen/wps/doubao 等手填或未知状态；来源 11 个，含 Qoder(16 模型)、Our Free Model(108)、WorkBuddy(45)、Kilo(467)、OrcaTerm(9) 等。
- **为什么不做调用**：`REQUIREMENTS.md` 与整改计划要求真实平台授权/调用单独授权；本轮没有新的明确授权，不能用既有账号消耗额度或触发平台风控。
- **剩余**：P5 的 API Key、客户端协议、订阅平台各一条真实「目录→调用→错误/刷新/重启」验收仍未做；拿到明确授权与指定来源后才执行，并逐源登记命令、截图与未测项。

---

## 2026-11-27（P4 部分：release 解包实机、schema 22 备份恢复；Linux 未实测）

- **改了什么**：无产品代码改动；本轮只做发布物与恢复链验证，并把无法实测的 Linux/容器路径如实记录。
- **证据**
  - `build.ps1 -Task release` 全门禁通过（测试/clippy/契约后构建），产物 `gateway-next-0.2.0-win64.zip` 与解包目录；P4 时点 `gatewayd.exe` 16,077,312 字节，sha256 `e3b9fb98b76e685f790b4a3123de15fd990cb99fe7b2d065539a2e49a3b77716`；M3 host 接入后重新构建，哈希见 M3 条目。
  - 解包到独立目录后启动：`/api/v1/health` 返回 0.2.0 / sqlite_wal / 40 plugins；`/app/` 返回内嵌控制台根节点；`/api/v1/market/packages` 返回空列表与 `runtime.supported=false`；创建 Key 后 `/v1/models` 带 Bearer 返回 200。
  - schema 22 备份/恢复：data-a（含 `source_models` 与 4 个已安装包）`backup` integrity `ok`，`verify` 通过，恢复到新目录并启动后：Metadata fixture 仍有 3 条 details（`fixture-labs`/128000/32000），`market/packages` 仍有 4 条。
- **未做 / 阻塞**：本机没有 Docker（`docker: command not found`）且 WSL 未安装，无法执行 Linux/容器/systemd 实机与 SIGTERM 演练；`deploy/Dockerfile`、`deploy/gatewayd.service` 只做了静态复核，不标通过。P4 的 Linux 实机验收保持未完成。
- **剩余**：Linux/container/systemd 实机；P5 三类来源真实验收（须用户提供账号/授权）。

---

## 2026-11-27（P3：source_models 元数据、弃用保留、目录详情）

- **改了什么**
  - 迁移 022 新增 `source_models`：model/display_name/owned_by/reasoning/context_window/max_output_tokens/modalities/kind/free/origin/status/fetched_at/first_seen_at/last_seen_at/deprecated_at；从现有 `sources.models` 直接回填（unknown 字段留空，origin=manual），不猜字段。
  - relay 新增 `CatalogModel { id, raw }` 与 `models_detailed_with_profile`；同步保留平台返回的原始条目，控件层据此提取元数据，路由仍只用 id。
  - 同步写两套视图：`sources.models` 保持兼容；`source_models` 按上游返回更新为 `available`，本次未出现的旧模型标 `deprecated` 并保留 `deprecated_at`，再次出现恢复 `available` 且不清空 `first_seen_at`。
  - `/v1/models` 在弃用后 7 天宽限内继续公布该模型（带 `deprecated:true`），让既有路由/客户端有时间迁移；超过宽限不再公布，元数据行仍保留。
  - 手动保存只补新增模型、把移除项标弃用；仅改名/改凭据不动已同步元数据。删除来源由外键级联清理。
  - `GET /api/v1/sources/{id}/catalogue` 增加 `details[]`；模块详情抽屉显示每个模型的归属、上下文/输出上限、模态、推理、免费与可用/弃用状态，超过 50 个截断并注明。
  - `backup.ps1` schema 上限 21→22。
- **为什么**：只存 id 列表无法回答“这个模型是谁的、多大上下文、为什么消失”；直接删除又会让既有路由/验证绑定静默失效。
- **证据**
  - Rust **482 passed / 0 failed**（新增 `tests/source_models.rs`：元数据提取、弃用保留/恢复、改保存留、级联删除）；前端 **257 passed**（模块详情断言归属/上下文/推理/免费/弃用）；契约 **51 路径 / 61 操作**。
  - 浏览器：`Metadata fixture` 同步 3 个模型，`meta-alpha` 显示 `fixture-labs · 128,000 ctx · 4,096 out · image+text · 推理 · 免费`；截图 `64-source-model-metadata-1440-zh-light.png`、`65-...-390-zh-light.png`、`66-...-390-en-dark.png`，390 无横向溢出。
  - 几何矩阵：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27e/`）。
- **剩余**：账号级目录并集/权限未做（同步仍用当前路由账号）；自动刷新未做，硬约束「不自动访问真实上游」优先于计划里的自动刷新；P3 退出所需的真实平台「目录→调用」样板仍归 P5。

---

## 2026-11-27（P3-M M4 部分：市场安装/启用/回滚 UI）

- **改了什么**
  - 插件市场抽屉新增「已安装包」区：按包分组、逐版本显示 `installed/enabled/disabled`、活动版本、provider ids、sha512 已校验、字节数/文件数/安装时间；每行固定显示「运行时未实现：此版本不可调用」。
  - Provider 候选卡片新增「安装版本」表单：必须手填精确 semver，提交后显示安装结果；安装成功刷新已安装列表。未支持类型仍无安装入口。
  - 已安装版本可显式「启用 / 禁用 / 回滚到 {version}」；回滚按钮只在存在活动版本且目标不同时出现，目标版本写在按钮上，不提供隐式“随便换一个”的操作。
  - 前端 API/类型补齐 `marketPackages/installMarketPackage/enable/disable/rollback`；中英文案与移动端样式同步；`marketNotRunnable`、`marketHint` 改成“安装只校验、不执行代码”。
  - 安装时静态扫描脚本里带引号的 `node:` 模块与 `fetch(`/`WebSocket(`，把 `requires` 写入 manifest 并显示在已安装版本行；只作为证据，不提供任何宿主能力。
- **为什么**：M2 的安装与版本指针需要可操作、可观察的入口；但 M3 运行时不存在，UI 不能把 `enabled` 显示成可调用。真实 Provider 包（qoder/zen-free）引用 `node:fs`、`node:crypto`、`node:child_process` 等；当前宿主没有满足隔离要求的 JS 运行时，因此不引入主进程/Bun/Node 无隔离执行。
- **证据**
  - 浏览器真实流程（18841，社区目录 128 条，真实 npm 包）：预装 0.2.74/0.2.73 → 搜索 Qoder → 安装 0.2.72 → 启用 → 回滚；最终 API 为 0.2.72 installed、0.2.73 enabled(active)、0.2.74 installed，三条均 `runnable:false`；通知文案含“已校验，尚未启用”。
  - 能力扫描真实样本：qoder 0.2.71 的 `requires` 为 `network:fetch`、`node:child_process`、`node:crypto`、`node:fs`、`node:fs/promises`、`node:http`、`node:os`、`node:path`、`node:url`；界面逐条显示，仍不提供能力。
  - 截图：`53-market-installed-two-versions-1440-zh-light.png`、`54-market-install-form-1440-zh-light.png`、`55-market-install-done-1440-zh-light.png`、`56-market-enable-1440-zh-light.png`、`57-market-rollback-1440-zh-light.png`、`61-market-installed-4-versions-1440-zh-light.png`、`62-market-installed-4-versions-390-zh-light.png`、`63-market-installed-4-versions-390-en-dark.png`。
  - 几何矩阵复跑：五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light **12/12 PASS**（`.local/ui-audit-2026-11-27d/`），市场抽屉此时含 4 个已安装版本与能力清单；390 下无横向溢出。
  - 测试：前端 **257 passed**（market 5 项，新增安装、启用/禁用/回滚、未支持类型只读）；Rust **481**；契约 **51 路径 / 61 操作**。
- **剩余**：M3 受控运行与真实原包调用；M4 的「配置来源 → 列模型/调用」依赖 M3，当前没有可路由的 Magpie 包。

---

## 2026-11-27（P3-M M2：原包安装、校验与版本选择）

- **改了什么**
  - 迁移 021 新增 `installed_packages`：保存包名、精确版本、SRI `sha512`、原始 tarball 的 `sha256`、字节数、安装时间、活动版本与允许清单内的 manifest 摘要；`(package, version)` 唯一，`WHERE active=1` 每包唯一。
  - 新增 `GET /api/v1/market/packages`、`POST /api/v1/market/packages/install`、`POST /api/v1/market/packages/{id}/enable|disable|rollback`。
  - 安装只接受缓存社区目录里 `providers` 非空的包；从 `GATEWAY_NPM_REGISTRY`（默认 `https://registry.npmjs.org`）按**精确 semver** 取元数据，要求 `dist.integrity` 为 sha512，tarball 主机必须与 registry 主机一致、禁止重定向、禁止 userinfo/query/fragment；http 只允许 loopback。
  - tarball 上限 8 MiB，解压后上限 32 MiB、文件数 512、`package.json` 256 KiB；tar 只接受 `package/` 下的普通文件/目录，拒绝软硬链接、设备、绝对路径、`..`、反斜杠、重复路径和声明长度不符的条目。身份以 registry 元数据与 `package.json` 双向一致为准，`os/cpu` 不匹配拒绝。
  - **不执行插件代码**：不解压到磁盘、不调用 npm/Bun、不读取 `.npmrc`、不运行 `preinstall/install/postinstall`；manifest 只记录 `has_install_scripts`。
  - 启用/禁用/回滚只改变已安装版本的活动指针；禁用不会自动选中其他版本，回滚目标必须显式指定或为同包最近的其他已安装版本；所有接口返回 `runnable:false`、`blocked_reason=MAGPIE_RUNTIME_NOT_IMPLEMENTED`。
  - `backup.ps1` 的 schema 上限 20→21；OpenAPI 增加 5 条路径与 `InstalledPackage` schema。
- **为什么**：R25/P3-M M2 要求先证明「这个字节就是 registry 发布的那个版本」，再谈运行；目录展示不能代替身份与完整性校验。
- **证据**
  - 门禁：Rust **481 passed / 0 failed**（新增 `tests/packages.rs` 7 项）；契约 **51 路径 / 61 操作**；clippy `-D warnings` 通过。
  - 夹具覆盖：完整性不符、包身份不符、未列入目录、非 Provider、路径穿越、平台不符、重定向 tarball、重复安装、未知版本、非法包名/版本、重启持久化、启用/禁用/回滚。
  - 真实 npm 原包：`@magpie-community/opencode-qoder-auth@0.2.74`（90,343 字节，6 个文件）与 `@0.2.73`（88,880 字节）经真实 `registry.npmjs.org` 下载并通过 sha512；启用 0.2.74→禁用→回滚到 0.2.73 后重启，活动版本仍为 0.2.73；两条记录均 `runnable:false`。
  - schema 21 备份/恢复：包含 tarball 的数据库 `backup` 完整性 `ok`，`verify` 通过；恢复到新目录后启动，仍列出 0.2.73(enabled)/0.2.74(disabled)。
- **剩余**：M3 受控运行；M4 的安装/启用/回滚 UI 已在同日后一条记录交付，但「配置来源/列模型/调用」仍依赖 M3；社区 `dist` 分支回退、来源与包绑定、签名/发布者信任未实现。当前没有可路由的 Magpie 包。

---

## 2026-11-27（Magpie 原包与社区市场兼容，需求更新）

- **改了什么**：需求台账增加 R25；整改计划增加 P3-M，分开记录目录发现、原包安装、指定版本运行和真实上游验收；架构说明不再将第三方插件限定为 WASM。
- **为什么**：用户明确要求兼容 Magpie 插件及插件市场；市场展示和 TOML 改写都不能替代原包兼容。
- **证据**：核对本地 Magpie 参考文档的社区索引、npm/dist 发布及 Provider 运行说明；当前网关仍使用描述符扫描和内置适配器。
- **剩余**：仅更新需求和计划。未接入市场、安装或执行第三方插件，未运行代码测试或浏览器验收。

---

## 2026-11-27（P0 浏览器矩阵 + 两个真实布局缺陷）

- **改了什么**
  - 修复关闭的 `<details>` 仍渲染内容：`.model-list { display:flex }` 覆盖了浏览器对 `details:not([open])` 的隐藏规则，折叠的模型行泄漏到来源卡下方，被操作按钮行压住。新增 `details:not([open]) > *:not(summary) { display: none; }`。
  - 修复 390px 下模型分组成员横向溢出：`.group-members` 的 `minmax(480px,1fr)` 改为 `minmax(min(100%, 480px), 1fr)`。
  - **P3-M / M1 插件市场发现**：迁移 020 缓存社区 `registry.json`；新增 `/api/v1/market` 与 `/api/v1/market/refresh`（15 秒超时、2 MiB 上限、拒绝重定向、失败保留旧缓存）；前端「上游源 → 插件市场」抽屉支持搜索/分类、显示获取时间/陈旧/未配置；Provider 型标记为接入源候选，`runnable` 恒 false，不提供安装/启用按钮。
  - **P1.5 账号池编辑**：新增 `SourceAccountView`、`Store::source_account_views` 与 `GET /api/v1/sources/{id}/accounts`（按 `account_ids` 顺序返回，附冷却状态与原因）；前端「账号池」抽屉支持上移/下移/移除并保存 `account_ids`，冷却中的账号显示徽标但不出池。
  - `ui-audit.mjs` 支持 `UI_AUDIT_LANG/THEME`，可在同一套几何探针上跑中英/深浅矩阵；`UI_AUDIT_FULL` 可打印完整发现（含覆盖元素矩形）。
- **为什么**：P0.5 要求浏览器实测而非只看 DOM。几何审计在 390/761/1440 下都报出真实覆盖/溢出；截图矩阵进一步证明中英、深浅下页面可用。
- **证据**
  - `ui-audit` 五页 + 八抽屉 × 390/761/1440 × zh/en × dark/light：**12/12 组合 PASS**（no overflow / no covered controls / no sibling overlap）；新增扫描模块详情、账号池、插件市场三个抽屉，每组合均为 5 页 + 8 抽屉。
  - 复跑证据：`.local/ui-audit-2026-11-27b/audit-*.log`（12 个组合，每个 `pages=5 drawers=8`）。
  - `ui-e2e-all.sh`：console-flows、login-paste、remaining-flows、console-errors、model-test、free-group 全部 PASS；free-group 在补到 24 个成员后按脚本设计验证折叠/排序。
  - 40 张截图：`.local/ui-matrix-2026-11-27/`。
  - 门禁：Rust **474 passed / 0 failed**；契约 **46 路径 / 56 操作**；前端 **255 passed（35 文件）**；设备码模拟 15 项；schema 20 备份恢复 `ok:true`。
  - 市场证据：社区目录 128 条（52 provider / 29 agent / 24 middleware / 15 page / 8 tools）；浏览器显示 128/128，搜索 Qoder 2 条；截图 `50-market-128-entries-1440-zh-light.png`。
  - 账号池证据：浏览器打开池抽屉读到 1 个已绑定账号，行数与接口一致；上移/下移/移除保存后重新拉取顺序不变；截图 `52-account-pool-1440-zh-light.png`。
- **剩余**：P3-M 的 M2–M4（原包安装/校验/回滚、受控运行、真实原包调用）、P3 的 `source_models` 完整元数据/账号级目录、P4 的本地包生命周期与 Linux 实机、P5 的三类来源真实验收。真实平台授权/调用未开始。

---

## 2026-11-26（整改 T0–T3：基线、面板六态/分组、共用执行器、登录闭环）

- **改了什么**
  - **T0 基线**：记录 `HEAD=8f7c7da`、87 个已改文件与 18 个未跟踪条目；在独立 target 目录跑 `verify`（453 Rust / 233 前端 / 40 路径 50 操作，exit 0）。用隔离数据目录造 6 类来源（API Key、免密、已绑定、未绑定、静态目录、断目录）+ 同名模型 + 别名 + 历史请求，完成「备份→恢复→恢复实例再调用」；`backup.ps1` 的 schema 上限仍写死 13，导致自己的备份被拒绝恢复，已改为 16 并实测。
  - **T1 面板**：`SourceCard` 区分加载/查询失败/确实未绑定/免密/已绑定（含过期）/插件缺失；免密源正常展示模型，账号查询失败保留目录并给重试。`ModelsAndGroups` 去掉 `groups[0]` 隐式写入，改为显式「目标分组」，并补自定义组创建/删除；`auto/free` 后台拒绝删除。free 组新增排除表（迁移 016）：用户移除的成员不再被下一次同步加回，重新加入即显式恢复；只收集能出示凭据的来源；达到上限时返回 `eligible/limit` 并提示。
  - **T2 执行**：新增 `execution.rs`，OpenAI 与 Anthropic 两条入口共用同一套「按 revision 解析凭据→发送→仅在未执行且未输出时换号/刷新」；新增 `pin_source`，把路由决定钉在同一行配置快照。隐式路由（组/别名/同名直选）跳过无凭据来源。验证读取按适配器真实线格式分流为 SSE / NDJSON / 二进制 Event Stream，NDJSON 与 Kiro 各有测试。Anthropic 入口遇 task/multihop 适配器明确拒绝 `PROTOCOL_ENTRY_UNSUPPORTED`，不再走普通一次性转发。
  - **T2.3 边界**：清单里的 `auto_approve_remote_actions = true` 改为加载即拒绝（`PluginError::InvalidField`），宿主下发硬编码 `false`；新增插件契约测试，钉住「远端动作审批不是插件能决定的事」。
  - **编译修复**：`SourceRecord` 补 `#[derive(Clone)]`，供 `Journal` 保存完整路由快照（`matching_source` 会比较 `encrypted_secret`，不能只存 `Source`）。
  - **T4.3 目录来源/时间**：迁移 018 加 `models_synced_at`；同步成功写入；新增只读 `/api/v1/sources/{id}/catalogue`，区分 `static/synced/manual`、最后同步、stale；模块详情展示。
  - **T6.1 恢复回归**：解压包布局与源码布局各做一次「备份→恢复→启动」；未来 schema、缺 manifest、坏库、目标不可写均拒绝且不留半恢复。
  - **T6.2 优雅退出**：Unix 补 SIGTERM，收到后停止接收新连接并在飞等待；默认 7 秒 drain，`GATEWAY_DRAIN_SECS` 可调，超时退出。Windows 编译通过；Linux 实机未跑。
  - **T5.1 跳过账本**：迁移 019 新增 `request_skips`；冷却账号在每次出站前记为 skip（不冒充 attempt）；`GET /api/v1/requests/{id}/skips` 与详情抽屉展示；换号测试断言 1 请求/2 尝试/1 跳过。
  - **T5.2 概览复核**：确认占用条按峰值缩放、无容量分母时不造假百分比，coverage/未知用量均有明确展示；未改代码。
  - **T5.1 请求/尝试账本**：迁移 017 新增 `request_attempts`；共用执行器每次出站记录位置/来源/账号/模型/状态码/错误码/时长；新增 `GET /api/v1/requests/{id}/attempts` 与详情抽屉的尝试列表；换号测试断言“1 个请求、2 条尝试”；task/multihop 路径也补记单次尝试；客户端中途断开时请求落为 `cancelled`、已出站尝试仍保留。候选跳过与出站尚未分开计数。
  - **T4.4 多方法选择**：平台有多个可用登录方法时先弹出方法选择；`available:false` 的方法不渲染；选择后按 kind 走登录或表单，`LoginDrawer` 携带稳定 method id。本地包安装/更新/回滚仍未做。
  - **T4.4 模块详情**：来源卡新增只读「模块详情」抽屉（模块类型、插件/版本/契约版本、所属平台、能力、模型/账号数、状态、失效影响）；明确当前构建没有安装/更新/卸载入口，不显示假按钮。
  - **T4.2 能力边界**：`embeddings/reranking/vision` 声明为 true 改为加载即拒绝（当前没有端点/校验/UI 消费者），新增契约测试；其余已声明能力都有实际执行路径。
  - **T4.3 目录陈旧标记**：同步失败保留上次成功清单，来源状态置 `stale` 并记录错误码；下一次成功同步清回 `ok`；来源卡显示“上次成功同步的模型”提示。统一目录/账号级并集未做。
  - **T4.1 方法契约与所有权**：新增 `LoginMethod`（稳定 id/kind/可选 params/宿主计算 `available`），旧 `login` 在加载时归一化为单方法；`/subscriptions/login` 接受 `method`，未知或不可用方法返回 `LOGIN_METHOD_UNSUPPORTED`；`ARCHITECTURE.md` 增五类标识与所有权规则。多方法选择 UI 留到 T4.4。
  - **T3.1/T3.2 登录闭环**：`ModelSyncOutcome` 不再返回 `null`，区分 `synced/kept/bind_failed/source_failed/unavailable/sync_failed`；来源匹配改为 `provider_id` + 精确 `base_url`（同平台不同站点不再串）；账号入池改为 `append_source_account`（`BEGIN IMMEDIATE` 内分配位置并写入，两个并发登录不再互相覆盖），绑定后同步刷新 free 组。
- **为什么**：先收住主链路与可见错位，再谈扩展。原状态下免密源被误判未绑定、未绑定来源被 `/v1/models` 广告、free 组会收集不可调用模型、用户移除会被同步悄悄加回、两条入口的换号策略不一致——这些都是操作者能直接遇到的错误，不是代码风格问题。
- **证据**
  - Rust：`verify` **472 passed / 0 failed**，`contracts.mjs` 通过；新增测试覆盖 free 排除与恢复、系统组保护、`/v1/models` 不广告未绑定、隐式路由跳过未绑定、NDJSON/Kiro 验证、Anthropic 入口换号与 task/multihop 拒绝、清单远端审批拒绝、账号池原子追加。
  - 登录模拟：`scripts/device-login-integration.mjs` **15 项**通过；新增「未知登录方法被拒绝」「登录成功但无可附着来源」「登录→来源→目录→`/v1/models`→转发→重启」连续闭环断言。
  - 逐源验收：`SOURCE-ACCEPTANCE-2026-11-26.md`，158 源全部列明；5 条历史真实验收、152 条未验收、1 条新增未验收，不含凭据。
  - 前端：`typecheck` + **249 passed（33 文件）**；新增 `sourceCredentialStates` 7 项、`modelsAndGroups` +3、`providerCatalogue` +2，已合套。
  - 基线复跑：schema 19 上「备份→恢复→启动→读取→调用」通过（`ok:true`），同时确认未绑定来源不再进 `/v1/models` 与 free 组；未来 schema（99）的备份被拒绝且未产生半恢复目录。
  - 浏览器：`.local/t0-evidence`（五页基线）、`.local/t1-evidence/report.json`（六态、显式目标、建/删组、free 移除经来源编辑仍不回归）、`.local/t1b-evidence/report.json`（五类切换、跨类搜索、单一自定义/两协议、A→B 不串态、路由链保存、账号治理、请求调整持久化）全部断言为 `true`。
- **剩余**：T4.3、T4.4、T6.2 为部分；T6.3 未开始（无真实账号）。计划 25 项 = **21 完成 / 3 部分 / 1 未开始**。真实平台授权/调用仍未开始。

---

## 2026-11-26（Magpie 对照与整顿交接，未实施）

- **改了什么**：新增 `PLAN-2026-11-26-MAGPIE-REMEDIATION.md`，记录 Magpie 全功能地图、采纳/暂缓/排除、当前差距 G1–G9、T0–T6 工单、测试与截图门禁；`REQUIREMENTS-LEDGER.md` 增 R23，仅标规划交付。保留原有未提交产品改动。
- **为什么**：先修当前操作错位、账号到模型的数据闭环与转发一致性，再扩展接入源模块；不能用上轮历史审查替代工作树事实，也不能直接照搬 Magpie 的 Agent 控制台或插件运行机制。
- **证据**：基线 `8f7c7da` 加当前工作树；核对 D 盘 worktree 的完整 Magpie 文档及 SHA-256。`npm --prefix gateway-next-recovery/web-src run typecheck` 与 `npm --prefix gateway-next-recovery/web-src test` 退出 0（32 文件、233 项），`node gateway-next-recovery/scripts/contracts.mjs` 退出 0（40 路径、50 操作）。这些是工作树基线，不是整改后验收；Magpie 在线提交页复核超时。
- **剩余**：T0–T6 尚未按本单实施；未重跑完整 Rust 构建、当前二进制浏览器截图、实际厂商授权/调用或部署。执行方从 T0 开始，不复用旧截图冒充当前验收。

---

## 2026-11-25（文档到位：全文复核 + 计划 v2）

**起因**：用户指出上一版计划所依据的中文文档其实在。复核确认：文档在**同一项目的 D: 盘 git worktree**，不在 `C:\Users\liang.zhao\Downloads\网关项目\`。上一条「已不在工作区」是只搜 C 盘得出的错误结论。

**证据**

| 项 | 值 |
|---|---|
| 路径 | `D:\Users\liang.zhao\AppData\Roaming\SPB_Data\.zcode\worktrees\68d7\网关项目\magpie-完整功能文档-2026-11-25.md` |
| 大小 / 行数 | 116,827 bytes / 1,432 行 |
| sha256 | `51237fac36d0b3791d42a50c15eb0e3f3379d52b736eee5758db6bcd28f57f8b` |
| 快照 | `yetone/magpie@5a62ff9`（2026-11-25 14:48 +0800）、`plugins@bbd3a2e` |

**改了什么**

1. `PLAN-2026-11-25-SOURCE-PLUGINS.md` 重写为 v2：
   - §0 更正文档位置与 v1 的检索错误；§0.1 列出**对 v1 的 13 条实质增量**（目录双源/离线/刷新/弃用、`/v1/models` 富字段、导入即接管、读数不阻塞、插件额外键、同 id 冲突与 `movers`/`min`、签到 6 态、20/30 秒界限与两类 401、request/attempt 字段、SIGTERM drain、供应链规则、规模修正、范围撤回）。
   - 新增 **D9**：凭据默认只读导入、永不回写客户端配置；接管是逐源显式选项并提示「源客户端会登出」。
   - 新增 **D10**：目录/额度读取永不阻塞聊天，只用缓存读数 + 时间戳。
   - 新增 **D11**：模型目录是一等能力（last-good / 静态表兜底 / 定时刷新 / 弃用宽限），**不引入 models.dev**。
   - 新增 **D12**：`/v1/models` 与面板共用模型元数据契约（`display_name/context_window/max_output_tokens/modalities/kind` + `?kind=`/`?format=text`）。
   - §5.1 **撤回** v1 的「网关密钥能力矩阵」（产品边界不做限流配额）；Sessions/Library/MCP/Artifacts/Masking/遥测/remote 明确不做。
   - P0 增 `credentials.import`、catalogue 策略、`options[]`、超时；P1 增目录韧性与 `/v1/models`；P2 ABI 增只读凭据句柄与无文件系统/无 socket；P3 包格式改为**无压缩 `.tar`**（仓库现无 `tar/zip/zstd/flate2` 依赖）+ 冲突裁决；P4 增只读/接管两条导入流程；P5 attempt 字段按文档口径。
   - 工作量 6–8 周 → **7–9 周**；待裁决 Q1–Q5 → **Q1–Q8**。
2. 本轮新查的现状证据（写入计划 §3）：`/v1/models` 只输出 `id/object/created/owned_by`（`gateway-control/src/sources.rs:769-806`）；`gatewayd` 只处理 `ctrl_c`、Unix SIGTERM 未处理（`gatewayd/src/main.rs:207`）。
3. `REQUIREMENTS-LEDGER.md`：R18 `部分` → `已完成` 并更正路径/哈希；R19/R20/R21 同步到 D1–D12；新增 **R22**（依据文档再分析）；走偏记录新增「只搜 C 盘就断言文件不存在」。
4. `ARCHITECTURE.md` §不做的事：把「不做 Sidecar/子进程」限定为**不做子进程**，写明沙箱内 wasm（`wasmi`、无文件系统/无原始 socket、内存与指令受限）不是子进程；「不把描述符宣传成可执行插件」补上判据：`builtin`/`openai_compatible` 只声明不执行，可执行插件必须显式标 `adapter_kind = "wasm"`。

**为什么**：文档是用户点名的验收依据。上一版计划在事实层有错（如把「45 个本地包 / 72 个 provider id」写成「52 个 provider 插件」），且漏掉了对产品最要命的一条——magpie 的凭据导入会**接管**登录，而我们的硬约束是「不覆盖用户配置」。

**剩余**：仍是**规划 + 文档改动，零代码**。P0 契约的失败测试、`WASM-PLUGIN-ABI.md`、attempt 表、`source_models` 表结构均未开始。`ARCHITECTURE.md` 的措辞已改（见上），P2 不再被它挡住。

---

## 2026-11-25（规划：接入源插件整改）

用户点名 `magpie-完整功能文档-2026-11-25.md`，但该文件**已不在工作区**（只剩 `magpie-windows-amd64.exe`）。没有拿记忆摘要顶替，重新读上游源码复核：`yetone/magpie@83f061e`、`magpie-community/plugins@bbd3a2e`（证据落在 `网关项目/magpie_docs/`）。

> **更正（2026-11-25 晚）**：上面这句「已不在工作区」是错的——文档在同一项目的 D: 盘 worktree（路径、哈希见上一条）。本条的源码复核仍然有效，但事实层以文档全文为准，冲突处已在计划 v2 修正。

**产出**：`PLAN-2026-11-25-SOURCE-PLUGINS.md`（R18-R21 对应台账条目）。
- magpie 的「接入源插件」是**可执行 ESM 包**：`auth.methods[]`（多登录）、`auth.refreshLead/rotating/refresh`、`auth.loader`（接管整个聊天请求）、`provider.models`（按账号目录）、`checkin`。
- 我们现状：39 个描述符插件 / 158 个来源 / 21 个内置 adapter；无安装更新、无版本下限、无 attempt 观测、密钥只有 5 字段。
- **与 `ARCHITECTURE.md:95-100`「不做 Sidecar」冲突**，裁决为：不做子进程，新增 `adapter_kind = "wasm"`（复用已有 `wasmi` 与 `deepseek_sha3.wasm` 先例）。
- 分 P0 契约 → P1 声明式 → P2 WASM → P3 分发 → P4 面板 → P5 观测；每阶段列了验收断言与风险；Q1–Q5 为待裁决项。

**未做**：任何代码改动；ARCHITECTURE 的两句措辞仍待改（计划里的第一批动作）。

---

## 2026-11-24（Qoder 国内/国际双版本 + 四个真实 bug 修复）

用户指出 Qoder 分国内版和国际版且国际版账号已登录。逐个对照 qoder2api-hub 的
`REALM_CONFIGS` 与 COSY 签名实现，**在真实账号上定位并修复了四个叠加的 bug**：

1. **userinfo 主机错**：`api/v1/userinfo` 必须打 `openapi.qoder.sh`（国际版）/
   `openapi.qoder.com.cn`（国内版），不是 `base_url` 里的推理主机 `api1.qoder.sh` /
   `gateway.qoder.com.cn`。原来打 api1 返回 404。修复：给 `CatalogIdentity` 加 host
   覆盖，并新增 Provider 字段 `models_identity_host` 经 control 层传入；覆盖主机仍走
   同一套 SSRF 校验。
2. **身份跳缺 Bearer**：userinfo 要 `Authorization: Bearer <token>`，而 Qoder 的聊天
   profile 是 `auth_placement = "none"`（凭据在 COSY 头组里），所以之前没带认证头 →
   `missing authorization token`。修复：有 host 覆盖的身份跳强制加 Bearer。
3. **号池选错账号**：一个 source 同时挂了「登录成功的 active 账号」和「早先手填、
   已失效的 unknown 账号」，`pick_account` 只看冷却不看状态，选中失效账号 →
   `invalid token`。修复：`bound_credential` 排序 pool，active 优先，unknown 次之，
   expired/invalid 最后；同档内保持操作员配置顺序。
4. **签名 path 包含 query 导致 `Signature invalid`**：参考实现用
   `urlparse(url).path` 签名（不含 `?Encode=1`），我们的手写 split 把 query 算进了
   path。chat 端点容忍，但目录端点严格 → 403 `{"code":"101","message":"Signature invalid"}`。
   修复：签名 path 去掉 `?`/`#` 之后的部分。

另外按参考实现给目录 GET 补上了与签名一致的 body（`qoder_encode("{}")`）。

**结果**：国际版账号真实同步成功，**拉到 16 个模型**，`status: ok`、`last_error: null`，
日志确认使用的是登录成功的 active 账号（`sub_683ce…`）。

**附带修复**：模型同步成功后旧的 `path_error` / `last_error` 仍留在卡片上，出现
"16 个模型 + 失败状态" 的自相矛盾。现在同步成功后显式清除旧错误状态——显式放在
control 层，而不是改 storage 里 `update_models_if_current` 的契约（它的测试明确要求
只更新模型、不碰验证状态）。

**新增国内版 provider `qoder-cn`**（此前两个 qoder provider 都指向国际版）：
`gateway.qoder.com.cn` + `openapi.qoder.com.cn` + CN `client_id` +
`redirect_uri = qoder-work-cn://`。国际版 provider 更名为「Qoder 国际版」。

**验证**：`verify` 0（453+ 测试）、浏览器 8/8 PASS。

---

## 2026-11-24（Qoder 目录 400：按参考实现补上带签名 body）

qoder2api-hub 的 `read_dynamic_models` 写得很明确：目录 GET `/algo/api/v2/model/list?Encode=1`
的签名覆盖 `qoder_encode("{}")`，**请求必须带同样的 body，裸 GET 会被拒**（它记的是 403，
我们实测是 400）。此前我们的 `adapter_catalog` 发的是空体 GET，签名也按空体算——与参考
实现不符。

**修复**：`ModelCatalogRequest` 新增 `CatalogBody::QoderEmptyJson`，relay 先把
`qoder_encode(b"{}")` 算一次，用**同一份字节**设置 GET body 和 COSY 签名
（`CosySession::headers` 的 body 参数）。新增 `verify` 已通过。

**仍未解决**：带 body 后 Qoder 仍返回 `upstream_request_rejected`(400)。可能的剩余原因是
账号与网关区域错配（`apk-qoder` 指向国际版 `api1.qoder.sh`，而账号标注为"手填凭据"，
无法确认属于国内版还是国际版），或凭据本身失效。**没有有效账号，无法进一步区分**——
不再通过猜改协议。

---


## 2026-11-24（账号接入链路：不再「登录了却没模型、也没提示」）

### 根因一：五个客户端反代平台只写「手动填凭据」，没告诉人去哪取

审计 157 个 provider 中的 24 个反代类平台后，发现 web-deepseek / apk-doubao /
apk-yuanbao / apk-orcaterm / apk-raccoon 全是 `login = "manual"` + 空
`login_params`，表单里只有一句通用的「API 不会返回密钥」。用户看到的就是一个
不知道该填什么的密码框——这就是「我根本登录不了账号」。

依据 Agent2API 最新版的 `add-account-configs.ts`（1261 行，各平台官方凭据表单）
和 `deepseek_login.rs` 逐个纠正：

- **DeepSeek**：凭据是 `chat.deepseek.com` 浏览器 **localStorage.userToken**，
  **不是** platform.deepseek.com 的收费 API Key。清单删掉臆造的
  `deepseek-chat` / `deepseek-reasoner`，只留上游真实支持的两个模式
  `deepseek-v4-flash`（default）/ `deepseek-v4-pro`（expert）。
- **豆包**：凭据是 doubao.com 整段登录 Cookie。清单从 8 个砍到 6 个——
  `doubao-fast` / `doubao-lite` / `doubao-2.1-lite` 在 adapter 里没有开关分支，
  选它们等于选默认模式，却谎称是不同模型。
- **元宝**：Cookie 必须含 `hy_user` + `hy_token`（adapter 本地就校验，缺了直接说）。
  目录来源标注「待资料确认」——不是已排除。
- **OrcaTerm**：写明三条凭据来源（官方 OAuth 扫码 / 本机 `data.bin` /
  Web Cookie `ot_session`），以及 9 个模型与桌面端面板逐项对齐的出处。
  保留 `static_models` 并写明这是**有排除记录**的平台事实。
- **小浣熊**：写明登录页 / 本机 `auth.json` / 手动粘贴三条路，以及目录
  `data.categories[].models[].name` 的形状——**模型名在 `name` 里，根本没有 `id`**。

这些说明通过 plugin manifest 的 `auth_schema.fields[].description` 直接进入表单
（`PluginFields.tsx:80` 会渲染它），用户不再对着空密码框猜。

### 根因二：登录成功后同步失败被 `let _ =` 完全吞掉

`attach_account_to_source` 在账号入库后调用 `sync_models`，结果被丢弃。
于是「账号加好了，但模型没刷新」和「登录成功」在界面上完全一样，用户只能看到
空模型列表却不知道为什么。

**修复**：
- `attach_account_to_source` 返回 `ModelSyncOutcome { status, source_id,
  model_count, error_code }`。同步失败**不让登录失败**（账号确实已入库），
  但把稳定的错误码返回给控制台。
- 平台本身没有目录（WPS / DeepSeek / 豆包 / OrcaTerm 等）返回 `status: "kept"`
  而不是错误——「平台没有可枚举清单」是正常结果，不是故障。
- `LoginPoll.account` 与登录响应都带 `model_sync`；登录抽屉在「已授权」下方
  明确显示三种情况：已同步 N 个 / 平台无目录保持内置清单 N 个 / 刷新失败及原因。
- 新增单元测试 `a_post_login_model_failure_is_reported_without_failing_the_login`。

### 验证

- `verify` `REAL_EXIT=0`，**453 个测试**，前端 233 项通过。
- 浏览器套件 **8/8 PASS**（含三视口登录抽屉、真实键盘输入、所有写路径）。
- 逐个源真实同步：WorkBuddy 45、Our Free Model 108 成功；Qoder 上游 400、
  小浣熊上游 401（凭据问题）；四个无目录平台明确返回 `STATIC_MODEL_CATALOG`。

**未完成真实验收**：Qoder / 小浣熊的目录代码没有成功调用过（手上凭据被拒），
DeepSeek / 豆包 / 元宝 / OrcaTerm 的真实凭据也未在本机验证——**这些平台的
「能登录 + 拿到模型」端到端链路尚未证明可用**，需要有效账号才能确认。

---

## 2026-11-24（复核参考项目最新版，修正目录模型的两处设计）

### 1. 参考项目多数已更新，Agent2API 发生了架构级重构

对 30 个本地参考项目逐个比对远端 `refs/heads/main`：**8 个活跃项目有更新**，其中 Agent2API 从本地 `a55e1eb`（10-16, v3.0.7）跳到 `33f5e797`（11-23, v3.5.1）。完整复核见 `../参考项目全量梳理-2026-11-24-v2.md`。

**Agent2API 的关键变化**：`providers/` 下的原生 provider 模块大量消失（orcaterm / raccoon / trae / catpaw / codearts / officeace / antigravity / commandcode / kuku 全部 GONE），迁到 `plugin_host/wasm/`（399 个文件，其中 wasm 261 个）。`adapter.rs` 从 60KB 增到 147KB。模型目录改成**四层**：native provider / WASM 插件 / script 插件 / legacy。目录能力位是 `catalog.accounts.v1`，数据是按账号的快照 `host.catalog.v1`——粒度从「平台」变成了「平台 × 账号」。

### 2. 修正：`static_models` 的注释还在讲一个已被推翻的结论

`PluginCapabilities::static_models` 的文档原先写着「WorkBuddy 是逼出这个字段的案例：copilot.tencent.com 对每个 models 路径都回 404」。**这句话本身是错的**——404 是因为路径不对（正确路径是 `/v3/config`）。留着它会误导下一个读代码的人。改为写清两种合法用法（平台无对话端点 / 模型是适配器别名）与明确禁止的用法（本构建没找到端点）。

### 3. 新增 `models_tolerant`：按平台放宽「必须有 id」

Agent2API 的 `enforces_permissions()` 有 14 个平台的豁免名单（`officeace`/`chatglm`/`lobsterai`/`loomy`/`tabbit`/`tabbit-intl`/`accio`/`accio-cn`/`monkeycode`/`monkeycode-intl`/`qwenwork`/`qwenwork-intl`/`zcode`/`zcode-intl`），因为这些平台的官方目录用 display_name / alias / upstreamKey 当模型名，**id-only 的门会拒绝合法请求**。

我们的 `catalog_ids` 之前只按「形状」区分严格/宽松，遇到「同样是 `data[]` 却给 display_name」的平台会整次同步失败。新增 `models_tolerant`（plugin 协议级 + provider 级），让平台自己声明这件事：

- 默认 `false`：缺 `id` 仍然报错——静默缩短的列表和无 bug 的同步看起来一样。
- 声明 `true`：跳过该条目，其余目录照常入库。
- Qoder 适配器已声明 `tolerant: true`（它的目录键是 `key`，模型名在 `display_name`）。

**为什么用声明而不是硬编码名单**：名单应该在 manifest 里让操作员看得见，而不是藏在这个 crate 的源码里。

### 证据

- `verify` `REAL_EXIT=0`，**452 个测试**（新增 tolerant 用例）
- WorkBuddy 真实同步仍为 **45 个模型**（无回归）
- 浏览器套件 **8/8 PASS**
- 顺带记录一个环境坑：本机 git 全局配了 `http.proxy=127.0.0.1:7890` 而代理没运行，导致所有 `git fetch` 失败。用 `git -c http.proxy= -c https.proxy=` 直连可绕过。这与之前代理 fake-IP 劫持 DNS 是同类陷阱：这台机器上「连不上 GitHub」先查代理。

**仍未完成**：Qoder / 小浣熊的目录拉取代码已完成但**没有一次成功的真实调用**（手上凭据被上游拒绝）；元宝目录来源仍「待资料确认」。

---

## 2026-11-24（修正：所谓「平台固定清单」是错的）

### 结论先写：把「没实现」当成「平台没有」，是一次真实的错误

上一轮我给 8 个平台打了 `static_models = true`，理由是主项目 manifest 写着 `models_policy = "static"`。**主项目的 static 是它自己没实现，不是平台事实。** 逐个查参考实现后推翻了其中 4 个：

| 平台 | 参考实现中的真实接口 | 依据 |
|---|---|---|
| WorkBuddy 国内/国际 | `GET /v3/config → data.models[]`；企业账号再取 `/console/enterprises/{id}/config/models` | Agent2API `core/models/mod.rs:429-500`；workbuddy2api `converter.py:499-540` 另用 `/v2/enterprises/{eid}/models` |
| Qoder | `GET /algo/api/v2/model/list?Encode=1`（COSY 签名，签名覆盖账号 uid） | Agent2API `providers/qoder/models.rs:427-520`；`_refs/qoder2api-hub-main/qoder_proxy.py:2008-2070` |
| 小浣熊 | `GET {llmBase}/model_catalog`（`data.categories[].models[].name`） | Agent2API `providers/raccoon/models.rs:247-300`，llmBase = `xiaohuanxiong.com/api/web/llm/v2` |
| OrcaTerm | **确实没有**：`DescribeAIModelList` 对普通账号返回空数组，`DescribeAIModels` 等动作不存在，`/v1/models`、`/models`、`/assistant/models` 都不给清单 | aigw2 `crates/aigw-relay/src/orcaterm.rs:632-700`（有四次尝试的实测记录） |

Agent2API 的源码把这条教训写在了 `adapter.rs:685-694`：

> CatPaw 与 AutoClaw 曾返回 false，理由是「上游没有目录接口、清单是静态表」。那个结论**两次都错**：接口一直都在，只是找法错了……**「这家没有某接口」的结论要能说清是怎么排除的，否则它只是一个还没找到的接口。**

### 改了什么

1. **`PlatformAdapter::model_catalog()`**（`crates/gateway-relay/src/adapters/mod.rs`）：适配器可以声明自己的目录请求（路径、查询串、固定头、是否需要先取身份、以及响应形状）。返回 `None` 不表示"平台没有目录"，只表示"本次构建没有为它实现"——同步此时继续走通用路径，让操作员看到一次可读的 404，而不是被一个断言挡住。Qoder 已接入（COSY 签名复用 `CosySession`）。
2. **`ProtocolProfile::models_shape` + `Provider.models_path/models_shape`**（`gateway-plugin-api` / `gateway-plugin-registry`）：manifest 驱动的平台也能描述自己的目录形态，不必为每种形状写一个 Rust 适配器。WorkBuddy 两个站点改用 `models_path = "v3/config"` + `models_shape = "models_array"`；小浣熊用 `api/web/llm/v2/model_catalog` + `categories`。
3. **`catalog_ids` 统一解析**（`crates/gateway-relay/src/lib.rs`），五种形状一处实现。严格度按形状区分：OpenAI 形状与 `data[]` 对企业接口**严格**（缺 id 即报错，沿用 `local_upstream.rs` 既有契约）；平台目录**过滤**（它们本来就混着嵌入/图像/视频条目）。
4. **`vends_chat` 对话模型过滤**：照抄 workbuddy2api `upstream_compat.is_non_chat_model` 的实测口径（`nes-`/`completion-`/`codewise-` 前缀、`maxOutputTokens ≤ 256`、`text-to-image` 标签），并补上按名段排除 `image`/`video`/`tts`——`hunyuan-image-alpha-edit` 到达时是空条目。
5. **同步不再被 manifest 白名单截断**：`models.retain(model_policy.allows)` 删掉了。平台实际给出的目录是权威的；白名单只管手输。
6. **`static_models` 语义收窄**：现在只表示"平台确实无可枚举的目录"，不再是"本构建还没学"的遮羞布。只剩 5 处：WPS（主项目记为 `chat_supported = false`，无对话端点）、OrcaTerm（有排除记录）、DeepSeek / 豆包 / 元宝（模型名是适配器自己的模式别名，上游没有模型枚举接口；元宝标注为"待资料确认"，因为没有参考实现做过排除尝试）。
7. **前端判断改为按 provider**：`Sources.tsx` 只在 `static_models && !models_path` 时禁用同步；`SourceCard` 接收 `providerModelsPath`。

### 证据

- **WorkBuddy 国内站：17 → 45 个模型**（原始目录 57 条，过滤掉 12 条非对话条目）。这是本轮唯一有可用账号的平台，其余为凭据问题而非实现问题：
- Qoder `upstream_request_rejected`(400)、小浣熊 `upstream_authentication_failed`(401)、WPS `STATIC_MODEL_CATALOG`（如预期）。
- `verify` `REAL_EXIT=0`；新增 `catalogue_shapes_are_read_from_their_own_nesting` 覆盖五种形状、去重、空目录报错。

**仍未完成真实验收**：Qoder / 小浣熊的目录拉取代码已完成但**没有一次成功的真实调用**——手上这两份凭据已被上游拒绝，需要有效账号才能确认解析正确。元宝的目录来源仍是「待资料确认」。

---

## 2026-11-24（free 组·模型测试·固定清单）

### 1. free 组排序失败：根因是失效成员阻塞整次保存

**现象**：`free-group-e2e.mjs` 的排序断言失败，`PUT /api/v1/groups` 被拒 `400 INVALID_ROUTE_GROUP`。

**根因**：组里 3 个自动归集来的成员在源同步后已不存在（`kwaipilot/kat-coder-pro-v2.5:free`、`nvidia/nemotron-3-super-120b-a12b:free`、`glm-5.3-flash-free`）。`save` 会逐个校验成员是否可调用，一条失效行就让**整次保存**失败——于是操作员既不能排序、也不能删除。

**修复**（`crates/gateway-control/src/groups.rs`）：
- `save`：`free` 组是目录自动生成的，失效行**静默剔除**而不是报错；手工组仍原样拒绝（`a_manual_group_still_refuses_an_invalid_member`）。
- `sync_free_group`：先剔除失效行，并且**只有剔除也落盘**（`added == 0 && removed > 0` 时依然保存），否则失效行会永远留在库里。上限仍为 `FREE_GROUP_LIMIT = 2048`。
- 两条新集成测试：`a_stale_collected_member_does_not_block_saving_the_free_group`、`a_manual_group_still_refuses_an_invalid_member`。

**证据**：真实网关 `PUT` 返回 201，256 → 253 成员（3 条失效被剔除），前两位顺序确实交换；`free-group-e2e.mjs` 6/6 PASS（折叠、无成员行、253、三控件齐全、上移交换、下移复原）。

### 2. 模型测试一律显示「认证被拒」：三态被压成两态

**现象**：单模型测试对真实源永远显示认证被拒，即使上游 403/429 与凭据无关。

**根因**：`test_model` 只返回 `status`/`duration_ms`，把 `VerificationJob.error_code` 丢了；而 UI 只把 `verified` 当成功、其余全部渲染成「认证被拒」。所以 `inconclusive`（429、超时、返回体异常）被错误归咎于账号。

**修复**：
- `crates/gateway-control/src/verification.rs`：`test_model` 返回 `error_code`，让失败有原因。
- `web-src/src/pages/sources/SourceCard.tsx`：模型行按 `verified` / `unavailable` / `inconclusive` 三态显示，失败时带错误码译文与实测耗时（`data-status` 供断言），源级结果块同样带原因并加 `data-testid`。
- 证据：`beam-free` 现在显示「无法确定 · 上游拒绝了访问权限（403） · 218 ms」，而不是无差别的「认证被拒」。

### 3. 固定清单平台不再提供注定失败的同步按钮

7 个平台（wb-gateway / wb-gateway-intl / qoder / doubao / deepseek / yuanbao / orcaterm 插件级；apk-raccoon / apk-wps 在共享 `openai-compatible` 上按 provider 级）没有模型列表接口，同步必然 409 `STATIC_MODEL_CATALOG`。现在：
- `PluginSummary` 透出 `static_models`（`gateway-plugin-registry/src/lib.rs`）。
- Sources 页按 provider + plugin 两个来源联合判定，按钮禁用并带 `title` 说明，`data-testid="source-sync-<id>"` 供断言。
- `model-test-e2e.mjs` 新增 3 条断言：8 个固定清单源禁用、禁用必带说明、2 个可拉取源仍可用。

### 4. 「无法获取模型」的一次误判：代理 fake-IP 劫持 DNS

排查中发现所有源报 `source_address_blocked`，SSRF 防护拦下的是 `198.18.0.0/15`（RFC 2544 保留段）。这是本机代理的 fake-IP 模式劫持 DNS 所致，**不是代码缺陷**；关掉代理即恢复。已记入文档，避免下次再把它当 bug 修。

### 5. 统一 UI 套件补进两套，并真正跑公网隧道

- `scripts/ui-e2e-all.sh` 之前只跑 6 套，后加的 `free-group-e2e` 与 `model-test-e2e` 没被任何统一入口调用；已接入，`RESULTS.md` 同步列出。
- 隧道检查原来只能手动传 `--tunnel`，默认总是「跳过」——而「跳过」在汇总里和「通过」长得一样。改为读 `GATEWAY_TUNNEL_ORIGIN`，并在 `RESULTS.md` 写明 `tunnel origin: none (that check reported skipped)`，不再让跳过伪装成通过。
- 实测：`https://apm67uku-18815.devbridge-s2.hwtunnel.com` 上 5 个页面 + 抽屉 + 自检注入**零** console.error / 未捕获 / 5xx。

**本轮证据**：`verify` `REAL_EXIT=0`；统一套件 **8/8 PASS**（含隧道），截图与 `RESULTS.md` 在 `%TEMP%/gateway-ui-e2e-20261124-164443`。

**剩余**：10 个已接入源里只有 2 个能真正拉到模型列表；其余 8 个的模型目录是平台固定的，现在如实标注而不是反复失败。`apk-raccoon` 需要系统注册自定义 scheme；web-qwen OAuth 仍返回 405；`codearts` 仍缺 HMAC adapter；`api-officeace` 无 manifest。以上均**未完成真实验收**。

---

## 2026-11-24（任务列表 · 续二）

### 调研全部完成，实现**部分完成**——这里如实标注剩余

四份只读调研全部完成并入库：`PROVIDER-PORTING-AUDIT-2026-11-24.md`（159 provider：153 已接入/3 不做/3 待接入；D 档 32 项只缺 `api-officeace` 与 `codearts`）、`HEADER-ASSERTION-AUDIT-2026-11-24.md`（六平台权威请求头清单）。

**已落地的实现**

1. **opencode（部分）**：修掉 adapter 文件里一个**真实 NUL 字节**，并把 session hash 前缀从 4 字节 NUL 改成 aigw2 源码的 5 字面字节 `ses\\0`（`opencode.rs:88`）。这两个字节差异会改变所有派生的 session id，并使 rustfmt 把文件当二进制。调研指出的其余差异（12 小时 fallback session、metadata.conversation_id、工具 alias 响应还原、历史 reasoning 补齐、403 分类、非流式 SSE、usage 估算、`streaming_only` 错配）**尚未实现**。
2. **MonkeyCode WebSocket 握手头**：补齐参考实现要求的 `Accept-Language`、`Cache-Control`、`Pragma`、`Origin`（`lib.rs:1318+`）。没有手写 RFC 6455——当前用 tokio-rustls 0.26 做 TLS、tungstenite 0.21 的 handshake feature 做标准握手与 `Sec-WebSocket-Accept` 校验；手写帧解析会引入协议风险且没有收益。调研证实目标平台是 `web-monkeycode`/`-intl`，不是 web-qoder。
3. **请求头断言（部分）**：Qwen 集成脚本从「只采 authorization」改为采集全部头并断言 15 项（`scripts/qwen-adapter-integration.mjs`，5/5 PASS）。过程中发现并修掉一个真实缺陷：relay 在 adapter 声明的 `Accept` 后又追加通用值，导致发给 Qwen 的是 `application/json, text/event-stream` 而不是平台要求的 `application/json`（`lib.rs:423+`，仅在 adapter 未声明时补默认值）。MiMo/GLM/Accio/Coze/Devin 五个脚本的断言**已补齐并通过**（6 个脚本合计 Qwen 5 + MiMo 4 + GLM 6 + Accio 3 + Coze 4 + Devin 5 = 27 项检查全过）。过程中又修掉两个真实缺陷：Devin 的 session start/poll 会把 `Accept` 重复成 `application/json, application/json`（lib.rs:559/594，与 chat 路径同类问题）；GLM 集成脚本还把凭据当 Cookie，而插件早已改成 bearer（plugin.toml:74-85），已改为 token。

`verify` `REAL_EXIT=0`（446 个测试）；服务与隧道均已恢复 200。

**为什么没有全部完成**：这几项每一个都是独立的中等任务（opencode 是 1043 行参考实现的忠实移植；五个脚本各自要改采集与断言），继续在同一次回答里硬做完会把「已完成」写成「假装完成」。五项请求头脚本、两份清单文档均已落地。

**跟进（同日）**：

- **账号治理入口已完成**：没有恢复第六个导航项（保持 `navLabels.test.ts` 契约），而是在 Sources 页「授权新账号」区加了「管理账号」按钮，点击才挂载治理抽屉（`GrantPanel.tsx` + `SubscriptionsPage embedded`）。直接嵌进默认渲染会发起额外后台查询、污染两个单测，所以选择按需挂载。`remaining-flows-e2e.mjs` 从 10 增至 **17 条断言**（抽屉打开、账号可见、删除带正确 id；三视口 390/800/1440 无溢出，抽屉宽 390/800/860px）。统一 UI 套件 6/6 仍全 PASS。
- **opencode 剩余差异的处置**：调研列出的 12 小时 fallback session / metadata.conversation_id / 响应侧 alias 还原 / 历史 reasoning / 403 分类 / usage 估算都需要扩 `CanonicalRequest` schema 或 adapter trait，而 anon-zen 已被文档裁决「不做」（`SOURCE-MATRIX.md:28,104`）。为一条裁决不做的车道做大范围 schema 改造风险大于收益，所以保留现状，只修了会改变所有 session id 的 NUL/hash 前缀错误。`streaming_only=true` 也保持：源实现能处理非流式 SSE，而本仓库没有对应聚合能力，声明 streaming_only 才是诚实的。

---

## 2026-11-24（任务列表 · 续）

### 自动化 UI 测试统一入口

新增 `scripts/ui-e2e-all.sh`：一条命令跑完六个浏览器驱动套件——几何审计、登录抽屉布局、粘贴回调交互、密钥/来源写路径、路由与授权窗口、控制台告警。token 经 `GATEWAY_ADMIN_TOKEN` 传入，不写进任何仓库文件。

实测：`./scripts/ui-e2e-all.sh 18815` → **6/6 套件全 PASS**，截图落在带时间戳的临时目录。

## 2026-11-25（WorkBuddy 端点纠错 + 每模型测试）

### 用户指出的三处：两处是真实缺陷，一处已按要求改

**① 国际站登录跳到国内站（真实缺陷）**

`wb-gateway` 与 `wb-gateway-intl` 两个 manifest 的 `base_url` **完全一样**，都是 `https://copilot.tencent.com`。参考实现 `aigw2/providers/wb-gateway-intl.toml:18` 记录了真实机制：对话端点**确实共用**，站点靠 `X-Domain: www.workbuddy.ai` 区分，登录页走 `workbuddy.ai`。截图里跳到 `codebuddy.cn` 是上游按请求来源判定，不是本仓库能单方面改的；本仓库该做对的（`X-Domain`、登录页域名）与做不到的（上游按 IP 判定站点）已分别记录。

**② 同步模型一直失败（真实缺陷）**

`models_path = "v2/user_info"` 是错的——那是账号信息端点。参考实现 `aigw2/crates/aigw-relay/src/wb.rs:189` 明确写 `copilot.tencent.com` **没有模型列表端点**，`models_policy = "static"`，模型是 manifest 里的固定清单。所以每次「同步模型」都在向账号端点要模型，必然被拒。

修法：新增 `PluginCapabilities::static_models`；两个 WorkBuddy 插件声明它；`sync_models` 见到它就返回 `409 STATIC_MODEL_CATALOG`，而不是去打错误的端点。`models_path` 恢复为合法相对路径（profile 要求），注释说明永不调用。

**③ 模型验证单独一行 / 每个模型要有测试按钮（已按要求改）**

- 删掉列表下方「下拉选择 + 测试」那一行
- 折叠标题右侧放源级「测试连接」
- **每个模型行右侧**加独立测试按钮，测完在同行显示延迟（`延迟 N ms`），失败则显示失败而非数字
- 后端 `test_model` 返回值补充 `duration_ms`（检查记录里本来就有，之前没带出来）
- 模型按钮的 aria-label 带模型名，避免多个同名按钮无法区分

**验证**
- `verify` `REAL_EXIT=0`（修了 4 个测试：模型面板折叠、禁用源隐藏面板、fixture 凭据、按钮标签冲突）
- 新增 `scripts/model-test-e2e.mjs`，**6/6 通过**：面板默认折叠、标题有测试按钮、17 个模型行、每行有测试按钮、测试前无延迟、测试后有结果（该源真实失败，如实显示）
- 截图 `51-models-open.png`：折叠标题 + 每行测试按钮 + 滚动条

---

## 2026-11-25（折叠 / 未接入隐藏 / 登录后自动拉模型）

### 四条要求 + 一次真实模型拉取实测

用户要求：① 模型默认折叠 ② 没有接入的源不显示模型 ③ 登录后自动拉取模型 ④ 测试已登录账户的模型拉取是否正常。

**① 默认折叠**
源卡片的模型列表原本平铺，17 个模型把卡片撑到几百像素高。改成原生 `<details>`，默认收起，标题显示模型数量。模型与分组页按源展开的列表本来就是默认折叠。

**② 未接入的源不显示模型**
- `enabled = false` → 「这个上游已停用，不展示它的模型」
- 没有 secret 且没有绑定账号 → 「还没有绑定凭据」
- demo 源豁免（它的用途就是演示完整形态）

**③ 登录后自动拉取模型**
新增 `attach_account_to_source`：登录成功创建账号后自动 1) 找到或新建该平台的源（复用已有源，多账号进同一个池）2) 把新账号绑进池子 3) 立即调用 `sync_models` 拉真实模型。失败不致命（账号已保存），但账号从此不会「登录了却没有模型」。

**④ 真实模型拉取实测**（`scripts/test-account-model-sync.py`，逐个源调真实 sync）

| 源 | 结果 |
|---|---|
| Our Free Model (OpenCode Zen) | **9 → 105 个模型**，成功 |
| Kilo Gateway | 504 上游超时 |
| OrcaTerm | 502 上游错误 |
| 腾讯元宝 | 502 认证失败（主项目 cookie 已过期） |
| DeepSeek 网页版 | 502 响应格式无效 |
| 豆包 / 小浣熊 / WPS / Qoder / WorkBuddy | 404 模型端点不存在 |

**结论：10 个源只有 1 个能真正拉到模型。** 其余 9 个是两类问题：主项目导入的凭据大多已失效（元宝认证失败），以及部分平台的 models 端点路径尚未按参考实现接对（404）。这是当前真实状态，已如实记录，没有用「模拟测试通过」掩盖。

验证：`verify` `REAL_EXIT=0`。

---

## 2026-11-25（长列表滚动）

### 源卡片的模型列表改成有界滚动

用户：「里面的模型不能做一个滑轨吗？非要直直的展示一长排。其他这种展示的，都要处理一下」

17 个模型直接堆在卡片里，卡片被撑到几百像素高，旁边只有 0 个模型的卡片大半是空的，整页节奏全乱。

- 新增 `.model-list-bounded`：`max-height: 260px` + `overflow-y: auto` + `overscroll-behavior: contain`（滚到底不把整页带下去）
- 只在该源模型数 > 6 时启用，短列表不出现多余滚动条
- 两处都改：**接入源页的卡片**（`SourceCard`）和**模型与分组页按源展开的列表**（`SourceModels`）
- 顺带查了其余 20 个纵向列表（`plugin-skipped`、`detail-list`、`route-chain`、`occupancy-list` 等）：都有天然上限或属于短列表，不需要同样处理

验证：`verify` `REAL_EXIT=0`；截图 `20-sources.png` 可见 OrcaTerm（9 个模型）出现滚动条、两张卡片高度接近、顶部对齐。

---

## 2026-11-25（删冗余 + 排版）

### 「免费模型」区块是重复的，删掉；free 组排版重做

用户指出两点，都成立：

> 「上面都有FREE了，你放个免费模型在这干嘛，怎么老干这么多余的事呢？」
> 「这页面无论是排版还是缩放UI都很乱吗？」

**删掉重复区块**：`free` 组已经自动归集了同样的 15 个模型（含来源），我又单独渲染了一个「免费模型」section，等于一份数据画两遍。整块删除，连带 `freeModels` 计算、`useProviders`/`groupOf` 依赖和三个 i18n key。模型页现在只有两块：路由分组（auto/free）+ 接入源的模型。

**排版修复（三处真实缺陷）**：

1. **按钮被拉开**：`.group-members li .icon-button { margin-left: auto }` 对三个按钮各生效一次，每个都右浮，行中间留出两道大片空白。改成只有第一个吸收余量，三个按钮成组贴右。
2. **一屏只看 8 条**：单列全宽堆叠，15 个成员要滚两屏。改成两列网格（`minmax(480px, 1fr)`）——先试过三列，模型名被截成 `kilo-auto/ba…`，而名称正是这行存在的意义，所以退到两列。
3. **名称与来源争宽**：`.mono` 与 `.hint` 都加 `flex`/`min-width: 0`，模型名优先保留，来源标签先收缩。

**验证**：`verify` `REAL_EXIT=0`；`scripts/free-group-e2e.mjs` 4/4 通过（15 个成员、按钮齐全、上移交换、下移复原）；截图 `40-free-group.png` 一屏显示全部 15 条、两列、名称可读。

---

## 2026-11-25（free 自动归集）

### 带 free 的模型自动进 free 组，且可增删排序

用户要求：「后续带free的都要自动归集进去，而且要可以支持增删排序」。

**后端**
- `groups::sync_free_group`：把符合条件的模型追加进 `free` 组。条件是模型名含 `free`（不区分大小写），或所在源的 provider 属于 free/charity 车道。跳过 demo 与停用的源。
- 触发点：建源、改源、同步模型、删源之后各调一次——后续新增的源或模型会自动进来，删源后也不会留下指向空处的成员。
- 只追加、不改已有序：手动排序不会被下一次归集打乱；现有成员不会重复添加。
- `free` 组上限 256（手动组仍是 16）：用户要的是「都要归集」，截断在 16 会静默丢成员；保存路径也按组名放宽上限。

**前端**
- 每个组成员新增 ↑ / ↓ 按钮，与删除、添加并列。顺序即第一可用成员优先，所以排序立即保存，与增删同语义。

**验证**
- 3 个新 Rust 集成测试：自动归集（含大小写）、追加不重排、停用源不参与；`verify` `REAL_EXIT=0`，449 个测试
- `scripts/free-group-e2e.mjs` 浏览器实测 **4/4 通过**：15 个成员、每个都有上移/下移/删除、上移确实交换位置、下移复原
- 截图 `40-free-group.png`：free 组 15 个成员，来自 Kilo 与 Our Free Model 两个源

---

## 2026-11-25（执行完成）

### 按 PLAN-2026-11-25-IA.md 执行完毕：账号归源、模型可见、免费模型可见

**数据层（A 阶段）**
- 从主项目 `aigw2/data/accounts.json` 导入 **11 个账号**（不输出任何 secret 原文；经本机 API 写入 Vault），当前账号总数 7 → 18
- 放宽 `POST /subscriptions` 的平台白名单：接受 provider 目录中的已知平台 id 作为凭据标签，使外部账号能导入；未知平台仍拒绝
- 从主项目 provider 建 **10 个源**并绑定账号；修掉三个建源障碍：模型名按 plugin `model_policy` 而非 provider manifest、账号绑定型源不需要 source secret（`sources.rs` 放宽 client/sub 组）
- 当前：**11 个源、11 个账号已绑定、74 个源模型声明、`/v1/models` 返回 21 个模型**（含 kilo/anon-zen 免费模型）

**前端 IA（B 阶段）**
- 模型与分组页**删除 AccountAdmin**，只保留：路由分组（auto/free）→ 新增「免费模型」区块 → 按源折叠的模型+协议
- 接入源页 SourceCard 新增「本源账号」区块：账号名、状态、平台、刷新错误，一眼可见谁登录了这个源
- 源页默认展开（阈值 3 → 100），让 11 个源的账号和模型第一眼可见；用户手动折叠的选择仍持久化
- 清理测试契约：模型页测试改为断言账号区块不存在；源折叠测试改为断言默认展开

**验证**
- `verify` `REAL_EXIT=0`（446 测试）；统一 UI 套件 **6/6 全 PASS**
- 截图实证：`20-modelGroups.png` 显示免费模型区块 + 每源模型且无账号；`20-sources.png` 显示 11 个源卡片，每个卡片有「本源账号」和模型列表
- 浏览器实测命令：`./scripts/ui-e2e-all.sh 18815`

---

## 2026-11-25

### 用户否定 IA：模型/账号/源全乱了，启动全面梳理

用户截图并原话：「模型呢？我登录了这么多号，模型去哪了？免费模型呢？怎么都没有？下面订阅账号几个字对吗？？账号放这页干嘛？？不是说了是模型与分组栏吗？接入源页，我接入的上游源账号呢？？怎么都不见了？……给我全面每个页面，每个元素都检查几遍……梳理框架，给出完整计划，然后自己反复推敲修改计划，然后自己执行，不要依赖我了，直到你做好这个项目为止」

**先查到的事实（没有猜）**：`/api/v1/sources` 只有 1 个 `enabled: false` 的 demo 源；`/api/v1/subscriptions` 有 7 个账号但全部 `linked_sources: 0`。所以「登录了这么多号却没模型」是**数据层就断了**：账号从未绑定到任何源，模型汇总自然为空。前端 IA 又进一步错乱：模型页显示账号，接入源页看不到账号。

**立即启动的调研（不依赖主项目单一视角）**：① 逐页逐元素审计当前 IA；② 对照 _refs 几十个参考项目 + aigw2 的模型/账号/分组框架做法；③ 从主项目提取所有账号可获得的模型与免费模型，验证能拿到多少。

## 2026-11-24（任务列表）

### 按用户任务列表开工：UI 交互补齐 + 账号治理页的契约冲突

用户指出我之前一直在做自己发现的问题，而任务列表里的项目没动。回到列表，从第 1 项开始。

**已完成：`scripts/remaining-flows-e2e.mjs`（10 条断言全过）**

- 模型路由：面板展开、空表禁用、三项填全后启用、完整 body 上报（`PUT /api/v1/routes`）、成功后表单清空
- 路由删除：行渲染、删除控件、DELETE 带正确 alias
- 三条授权窗口回归：device（cline）、preset/oauth（sub-claude）、password（apk-loomy）仍能通过来源抽屉打开

过程中修掉的都是脚本自身的测量错误：Chrome 的 `window.confirm` 在无头页会阻塞，必须用 CDP `Page.javascriptDialogOpening` 应答；`saveRoute` 是 **PUT** 不是 POST；账号删除按钮要从行内取而不是全局取第一个。每一条都记进脚本注释，避免下次再踩。

**发现一个需要用户决策的冲突：账号治理页没有入口**

`web-src/src/pages/Subscriptions.tsx`（115 行）实现了已登录账号的**状态、过期时间、上次刷新、刷新错误、号池绑定、手动刷新、删除**，并有自己的单元测试（`subscriptions.test.tsx`、`pageDuties.test.tsx`）。但它**没有任何路由渲染它**：

- `web-src/src/components/Shell.tsx:11` 的 `pages` 只有 5 项，没有 `subscriptions`
- `web-src/src/App.tsx:5-11` 的 `routeComponents` 也没有
- 全项目只有测试文件 import 了 `SubscriptionsPage`

我尝试把它挂回导航，结果 `web-src/tests/navLabels.test.ts:35` 明确断言：

```ts
// The old page is gone; its label survives only for the account panel inside
// the new page, so it must no longer name a page.
expect(pages).not.toContain('subscriptions');
```

测试是项目契约，所以我**撤销了这次改动**，没有单方面推翻它。当前 `verify` 恢复 `REAL_EXIT=0`。

但事实是：测试注释说「label 只作为新页面里的账号面板存活」，而 `Models.tsx` 与 `Sources.tsx` 里都没有渲染那个面板——所以**这些治理能力当前对用户完全不可达**。这不是我能靠改测试解决的问题，需要用户决定：要么恢复账号页入口（同时更新那条契约测试），要么把治理面板嵌回 Sources/Models 页。在用户拍板前，自动化脚本里这段标记为 skipped 而不是伪造 PASS。

---

## 2026-11-24（补）

### 真实上游跑通后，挖出三个流式缺陷——全都是「看起来正常」的那类

为了让真实对话链路可复现，先查清了上一轮失败的原因：**不是 token 过期，是我建来源时漏了 `plugin_id`**，默认变成 `openai-compatible`，于是请求打到 `{base}/v1/chat/completions`，而 GLM 的路径是 `backend-api/assistant/stream` —— 上游 404。补上 `plugin_id: "web-glm"` 后，**非流式与流式都真实打通了**（`"OK"`、正确 OpenAI chunk + `[DONE]`）。

跑通之后立刻看到三个此前没有任何测试能发现的缺陷：

**1. 累积快照被当成增量发出去（客户端会看到重复文本）**

GLM 每帧发的是「目前为止的完整答案」。`Frame::cumulative` 这个字段**契约写得很清楚**（"The caller keeps only the latest value in that case"），adapter 也正确地把它设为 `true` —— 但**没有任何调用方消费它**。实测输出是 `"OK" "OK" "OK"`，正确答案只有 `"OK"`。

修法：`openai_chunk` 接收「已发送文本」，累积帧算出差量；并加了 5 个测试锁住（重复快照不重发、增长快照只发新增、答案被改写时整体替换、增量平台原样透传、终止帧保留 finish_reason）。

**2. 每个流结尾多发一次完整答案**

修复 1 后仍有残留：GLM 在流末尾发一个「完整答案确认帧」，内容与已发送的完全相同。转发它等于把整个答案再发一遍。实测每一轮都以重复的全文结束。

修法：累积帧、无 finish_reason、无 tool_calls、且算出的差量为空 → 丢弃。终止帧不丢（否则客户端不知道流结束）。

**3. 平台用 200 + JSON 说明拒绝原因，网关却报「内容类型不对」**

guest 车道用尽后 GLM 返回：
```
{"status":500,"message":"您已多次体验过对话, 请登录后继续使用"}   content-type: application/json, HTTP 200
```
网关要的是 SSE，于是报 `UNEXPECTED_CONTENT_TYPE`。这个码**技术上没错，但毫无用处**——它把排查方向引向 content-type，而平台早已说清原因。我为此多花了三步才定位。

修法：非 SSE 且是 JSON 时，先把 body 读出来找 `message`/`msg`/`error.message`，找到就报 `UPSTREAM_REFUSED_CHAT` 并把**平台原话**放进响应的 `message` 字段（`ApiError::detail`，有长度上限并过滤控制字符）。实测：

```json
{"error":{"code":"UPSTREAM_REFUSED_CHAT","message":"您已多次体验过对话, 请登录后继续使用", ...}}
```

4 个测试锁住（读平台原话、读嵌套 error.message、无 message 时不编造、超长截断到 300）。

### 另一个自省

写测试时我把中文字符数「估」成 24，实际 19 —— 测试当场失败。改成断言语义（包含特定词）而不是硬编码长度：**凭猜写断言之值和凭猜写实现一样不可靠**。

**仍差的**：GLM 的 guest 车道有次数上限，已用尽，所以那条真实链路现在会返回上面那句拒绝。要再验一次成功路径，需要一个真实登录的 web-glm 账号（不是 guest）。

## 2026-11-24

### 补上从未有过的一层：浏览器控制台告警监控 + /v1 边界行为

**之前的每一类探针测的都是「结果」**——几何、文案、点击产生了什么。没有一层看页面在到达那里的过程中**抱怨了什么**。React key 警告、未处理 rejection、后台 5xx、水合不匹配，这些都能让界面看起来完全正确，而且截图一张都拍不到。

`scripts/console-errors-e2e.mjs` 监听三件事：`console.error`/`warning`/`assert`、未捕获异常与 rejection、5xx 与网络失败（`ERR_ABORTED` 不算，那是取消的请求；4xx 也不算——控制台探测可选端点时 404 是正常的，把它算缺陷会淹没真问题）。

结果：**五个页面 + 两个抽屉 + 隧道，零告警**。

**监控本身被证明能抓到问题**（否则 PASS 只说明它跑过）：注入 `console.error`、`console.warn`、一个 `setTimeout` 里抛出的异常，三种全部被捕获。

**`/v1` 边界行为**（用真实密钥打真实端点）

| 输入 | 结果 |
|---|---|
| 未知模型 | `404 MODEL_NOT_FOUND` |
| 无效密钥 | `401 ACCESS_KEY_REQUIRED` |
| 空 `messages` | `400 INVALID_CHAT_REQUEST` |
| 非 JSON body | `400 INVALID_CHAT_REQUEST` |
| 流式 + 未知模型 | `404`，不是挂住的 SSE 连接 |
| 5 个并发同模型 | `404 404 404 404 404`，无 500、无竞态 |

四种拒绝都带了稳定错误码与 request_id，**没有一处静默成功**。

**一个必须说清楚的发现：当前没有可用的真实上游**

想重跑真实对话链路时发现：7 个账号全部 `linked: 0`，唯一的来源 `demo-local` 指向 `127.0.0.1:61211`（早已不存在的端口）且 `enabled: false`。

我临时建了 `relay-check` 来源、绑定 `e2e-glm` 账号、发真实请求，结果 `upstream_request_rejected`。查根因：该账号 refresh 返回 **`outcome: "not_refreshable"`** —— 它是之前会话留下的登录态，**token 早已过期且不可续期**。

**这不是本轮引入的缺陷，网关的行为是对的**：它如实返回 `upstream_request_rejected` 并在来源上记 `status: error`，没有伪装成功。`/v1/models` 返回空列表也正确——没有启用且可用的来源。

验证用的来源、账号绑定、密钥**全部已删除**，库恢复为 `keys: 0 / sources: 1`（剩下的就是那个残留 demo）。

**仍差的（这次说得更准确）**：真实对话链路**当前不可复现**，因为唯一的账号不可续期。要证明网关能真用，需要重新登录一次 web-glm（`login = "device"`，走账号登录）拿到新 token。

## 2026-11-23（夜）

### 补齐写路径的真实交互：密钥创建、自定义端点、三字段断言

上一轮只驱动了 loopback 粘贴这一种形态。这一轮补的是**控制台的写路径**——失败时最不容易被发现的那一类：表单没提交、密钥建了却没显示、行没出现。

`scripts/console-flows-e2e.mjs` 覆盖：

**密钥创建**
- 真打字后标签生效、创建按钮由禁用转为可用
- **密钥明文被显示出来**（`gwk_` 前缀）——这条最要命：服务端只存哈希，这里没截到就永久丢失
- 新密钥出现在列表里
- 弹出的一次性密钥对话框可以关闭，且关闭后真的消失
- 重名标签不会创建第二个密钥

**自定义端点**
- 抽屉恰好问三件事：**协议、端点、API Key**；并额外断言**没有名称输入框**（名称由 URL 推导），否则就变成四项
- 两种协议都提供
- 不可用的端点（`not-a-url`）**不会静默保存**，抽屉保持打开
- 合法端点保存后，新来源出现在列表
- 跑完自动删除本轮创建的探针密钥与来源（这轮清掉了前几次累积的 9 个探针密钥 + 2 个探针来源）

**过程中修掉的都是脚本自身的测量错误，不是产品缺陷**，但每条都记下来因为下次还会踩：

| 现象 | 真因 |
|---|---|
| 「密钥字段无法聚焦」 | `scrollIntoView()` 与 `getBoundingClientRect()` 在同一轮执行，量到的是滚动**前**的位置，点击落到了元素原来的地方 |
| 「密钥明文没显示」 | 明文在只读 `textarea` 的 **value** 里，`innerText` 看不到 |
| 「找不到添加源按钮」 | 一次性密钥对话框还是模态，所有点击都落在遮罩上 |
| 「自定义表单没打开」 | testid 是 `custom-endpoint-*`，我按 `source-*` 去找 |
| 「抽屉问了 4 件事」 | 把协议卡片算两次（button 里也含文本），且没意识到名称是推导出来的 |

**仍差的**：密码登录（apk-loomy）与 OAuth 粘贴码（sub-claude/sub-codex）这两条**登录**交互尚未在真实浏览器里驱动；它们需要真账号才能走到成功路径，能做的是验证表单交互与失败上报。

## 2026-11-23（傍晚）

### 真实交互测试抓出三个缺陷——布局全 PASS 时它们全都藏着

上一轮验的是**布局**（几何、遮挡、重叠），三视口全绿。这一轮做的是**真实交互**：`scripts/login-paste-e2e.mjs` 用 CDP 的 `Input.insertText` 与鼠标事件真打字、真点击（不是赋值给 `.value`，那会绕过 React 的 onChange，让一个完全没接线的输入框看起来能用），并逐张看截图。

**抓到的三个缺陷**

| # | 缺陷 | 布局探针为何看不见 | 修法 |
|---|---|---|---|
| 1 | **粘贴被拒时界面毫无反应**。`submitCallback` 的 catch 只 `setError`，而 `ErrorNotice` 只在 `phase === 'failed'` 渲染；粘贴失败又**不该**把流程置为 failed（登录还活着、轮询还在等浏览器），于是错误被记录却从不显示 | 探针只量元素，不驱动状态 | 粘贴错误改成**内联**渲染在输入框下方（`login-paste-error`，复用 `ErrorNotice` 同一套 code→句子映射），流程保持存活 |
| 2 | **轮询的 `warning` 从来没显示过**。后端明确返回 `{"status":"pending","warning":"…"}` 表示"轮询失败但登录还活着"，前端丢弃了它——操作员看到的是永远"等待中" | 同上 | 状态行增加 `login-poll-warning`，干净轮询时清除，避免旧告警残留 |
| 3 | **同一屏上两句矛盾的话**：上面写「这个平台不需要输入代码」，紧下面就是要求粘贴回调地址的输入框 | 几何完全合法，只是文案打架 | loopback 流程改用 `loginLoopbackNoCode`（"没有验证码要输入……浏览器会跳回本机地址"）；另修掉错误文案里残留的 markdown `**`（界面上显示成星号） |

缺陷 1 和 3 都**只有看截图才能发现**——这是 `UI-VERIFY.md` 里"present ≠ visible"之外的另一类：**"各自合法 ≠ 整体自洽"**。

**新增的守卫**（都进了 `login-paste-e2e.mjs`，共 15 条断言）

- 真打字后输入框内容一致、提交按钮由禁用转为可用（证明 React 收到了变更）
- 提交发出的 `callback_url` 与输入**逐字一致**，且带 `x-gateway-admin` 头
- 成功后字段清空、提示"正在换取凭据"（投递成功 ≠ 登录成功）
- `already_received` 显示"不会覆盖"
- 拒绝时**内联显示可读句子**、不是裸错误码、不含残留 markdown、且不谎报成功
- 同屏不自相矛盾（`不需要输入代码` 与 `粘贴` 不得同时出现）
- 三视口几何：手机输入框 264px、平板/桌面 617px，无溢出无重叠

**真实二进制七平台链路**

七个 loopback 平台逐个走「启动 → 粘贴整条回调 → 轮询」：**7/7 粘贴都成功进入兑换**。Trae 两个 `authorized` 并建号（探针账号已删）；Accio×2 与 Lobster 走到真实平台换码才因假 code 被拒；Antigravity×2 因本机连不上 Google 报 `Transport`。**五个失败全部如实上报原因**，没有伪装成成功。

过程中还纠正了我自己测试脚本的一个错误：Lobster 是 hash 路由，`state` 在 `#` 之后，脚本只读 `parsed.query` 于是取到空串，被误报成"state 不匹配"。改成同时读 fragment 后，Lobster 正常走到平台换码。**这条是真值钱的**：它证明网关在 URL 拼接时把 state 正确写进了 fragment，而错误信息准确指出了我的输入问题——报错指对了地方，就没白报。

**仍差的**：7 个平台仍无真实账号验收；Antigravity 需要能连 Google 的网络。

## 2026-11-23（下午）

### 「必须同机」不是死路：粘贴回调地址

用户直接指出：「条路径要求网关与浏览器同机，这一点是可以绕过的吧？你有好好对比参考项目怎么处理的吗？」

**两个都说对了。** 我上一版把「loopback 只能在同机用」写成了结论，而且**没有**去查参考实现怎么处理非单机部署——这正是 `REQUIREMENTS.md` 里「不凭空假定授权流程」要求我做的事，我没做。

**参考项目的解法（都查清了出处）**

| 项目 | 做法 | 出处 |
|---|---|---|
| Agent2API | `POST /api/session/login/callback` `{state, callbackUrl}`；Trae 那支把原始 query **注入同一个 listener** | `web_shim.rs:250-283`、`core/login.rs:740-800`、`api/session.rs:467-503` |
| trae2api-cn | 生成本机助手 `127.0.0.1:8765` 接回调再转发服务器 | `start_auth.sh:5`、`auth_helper.py:363,438` |
| CPA-Manager | 「粘贴回调 URL」，明确要求不要手动截 code/state | `CPA-Manager-Plus-docs.md:895-899` |

**本仓库的实现**

`POST /api/v1/subscriptions/login/{id}/callback`，body `{callback_url}`：

- 接受地址栏里**整条** URL，只取 query。不要求操作员挑出 `code`——这个平台到底认 `code`、`refreshToken` 还是 `authCode`，是 manifest 说了算，操作员不可能知道。
- 投递到**真实回调写的同一个槽位**（`Loopback::deliver`），所以 state 校验、一次性换码、幂等、落账号全部是同一份代码。**这是投递通道，不是绕过校验**：别人的回调照样被 state 拒。
- 第一个回调胜出：第二次粘贴返回 `already_received` 而不是覆盖，否则会把平台没签发的授权码配上本流程的 verifier。
- 空 body / 无 query 的 URL 拒绝（`LOGIN_CALLBACK_URL_INVALID`）——那是授权页地址，不是回调。缺 scheme 的（`127.0.0.1:18080/...`）自动补 `http://` 而不是拒绝。
- `GET` 仍是浏览器重定向入口（无 admin 头，靠一次性 flow id）；`POST` 是控制台调用，**带** admin 头。契约检查因此改成**按方法**区分 browser-reached，否则要么破坏控制台调用，要么让重定向被迫要求浏览器发不出的头。

**控制台**：loopback 流程的登录窗口里多一个粘贴输入框 + 提交按钮；收到后明确写「正在换取凭据，请勿关闭」——投递成功不等于登录成功，轮询还要换码。非 loopback 流程不显示（没有本地重定向可粘）。

**验证**

- 单测/集成：`tests/loopback_login.rs` 从 4 个用例增至 9 个，新增覆盖粘贴成功、重复粘贴幂等、无 query 拒绝、state 不匹配仍被拒、流程结束（410）后拒绝粘贴。
- 前端：`loginDrawer.test.tsx` 新增 3 个用例（粘贴框提交、`already_received` 的真实文案、非 loopback 不显示）。
- **真实二进制实测**：`POST` 粘贴 → `{"status":"received"}` → 轮询 `authorized` 并建立账号；空 URL → `400 LOGIN_CALLBACK_URL_INVALID`；第二次粘贴 → `already_received`。探针账号已删除。
- **三视口实测**：手机 390 / 平板 800 / 桌面 1440 全 PASS，粘贴输入框可用宽度 264 / 617 / 617px，无溢出、无遮挡、不与按钮重叠。
- `verify` 真实退出码 `0`。

**仍差的**：这 7 个平台仍未做真实平台授权（没有账号）。粘贴通道让**部署形态**不再是障碍，但「平台是否接受这些参数」仍只有真登录能证明。

## 2026-11-23

### loopback 登录：网关自己绑本地端口，收回调，换一次码

用户在上一轮结尾问「那 9 个 loopback 平台，在自托管单机场景下是可以做的……要我现在实现它吗」，回答是「需要」。**这不是新增功能，而是把 7 个此前标成「做不到」的平台从 manual 变成真能点的登录。**

**做了什么**

1. `crates/gateway-control/src/loopback.rs`（新）：绑 `127.0.0.1:0`，只接受声明路径上的 `GET`，把 query 里的参数原样交出去，`600s` 后自行关闭。路径校验拒绝 scheme/query/fragment/`..`——一个 manifest 不能把回调指到别处。6 个测试：路径校验、percent 解码（含畸形 `%zz`）、真实 TCP 回调、`/favicon.ico` 不终止流程、**每次轮询都能读到同一个回调**（不是一次性消费，否则第二次 poll 会说「还没到」）、**drop 后端口释放**。
2. `ProviderFlow.loopback_id` + `GatewayContext.loopbacks`：`Pending` 每次 claim 都 clone，而 socket 不能 clone，所以流程里只存 id，监听器放进程级注册表。
3. `poll_loopback`：浏览器没到 → `pending`（这是 99% 的轮询）；到了 → 校验 `state`、处理 `error=`、按声明决定「回调直接带凭据」还是「用 code 换」。
4. `LoginCodeExchange`（新 manifest 结构）：换码的形状按平台声明，而不是假定 RFC 6749。Accio 是 JSON + camelCase + **没有** `grant_type`；Lobster 要 4 个额外字段，其中两个是「登录开始时间」和「现在」。`extra`/`extra_timestamp_ms`/`extra_started_at_ms` 三种声明覆盖它们。
5. `loopback_host`：Antigravity 的 Google desktop client **逐字**要 `localhost`，不是 `127.0.0.1`。这个差异只有平台本身在意，所以它在 manifest 里，不在代码里。
6. hash 路由：Lobster 是 `/portal#/login`，参数必须写在 `#` **之后**——fragment 不发往服务器，路由从浏览器读。
7. 取消与成功都立刻释放端口；失败原因被记住，后续轮询重复同一个原因，而不是把已花掉的 code 再送一次、报出第二个看起来无关的错误。
8. 控制台：`login-loopback` 提示（说明必须与浏览器同机）+ 显示声明出去的回调地址 + 等待文案改成「正在本机端口监听回调」+ `LOGIN_LOOPBACK_UNAVAILABLE` 的中英文案，且它被归入「重试无用」那一类。

**7 个平台的依据**（全部来自参考实现，不是猜的）

| 源 | 路径 | 换码 | 出处 |
|---|---|---|---|
| apk-trae / web-trae | `/authorize` | 回调直接带 `refreshToken` | 实测（`localhost` → 「登录失败 网络错误」）+ `trae2api/login.go:56-65` + `trae-login-vectors.json:262` |
| apk-accio / apk-accio-cn | `/auth/callback-accio` | JSON camelCase 无 grant_type | `Agent2API/accio/oauth.rs:1-56`、`endpoints.rs:67,174-186` |
| apk-antigravity / sub-antigravity | `/` + host `localhost` | Google 标准 form | `AIClient2API/gemini-oauth.js:25-33,335-345`、`antigravity/oauth.rs:100-137` |
| lobster | `/auth/callback` | JSON + 4 个额外字段 | `lobsterai2api/cmd/login/main.go:9,35-37,178-230,262-294` |

`apk-raccoon` **没有**改：它用 `office-raccoon://` 自定义协议，由操作系统分派给已注册的客户端，浏览器里的网关收不到。loopback 解决不了，写进文档而不是谎称支持。

**验证到什么程度，没到什么程度**

- `cargo test` 全绿（`REAL_EXIT=0`），含 `tests/loopback_login.rs` 4 个端到端用例：启动 → 真实 TCP 回调 → 换码 → 落账号（断言了换码请求里的 `code`/`grant_type`/`redirect_uri`/`client_id`/`code_verifier`，并断言凭据不是明文存储）；state 不匹配 → 不带原因去平台且拒绝；平台 `error=access_denied` → 原因出现在控制台且重复轮询给同一原因；取消 → 端口可被重新绑定。
- 前端 232 个测试全绿，含新增 2 个（loopback 提示出现；普通 device 流程不出现该提示）。
- **真实二进制跑过一遍**（2026-11-23，`gatewayd` 监听 18815，157 个源全部加载，`skipped: 0`）：
  - `/api/v1/providers` 里这 7 条的 `login` 已从 `manual` 变成 `device`，`loopback_path`/`loopback_host` 与 manifest 一致，`apk-raccoon` 仍是 `manual`。
  - 逐个 POST `/api/v1/subscriptions/login`，四个平台各自拼出了**不同的**正确 URL：Trae 的 host 是 `www.trae.cn` 且 `auth_callback_url=http://127.0.0.1:<port>/authorize` 原样带上（这条是正则硬校验的，必须逐字）；Antigravity 的 host 是 `localhost` 不是 `127.0.0.1`；Lobster 的参数落在 `#/login?` 之后；Accio 用 `return_url`。
  - 对 Trae 的监听端口实测：`/favicon.ico` → **404** 且流程不结束；带错误 state 的回调 → 200 但轮询返回 `callback state did not match the started login`；带正确 state 的回调 → 轮询返回 **`authorized`** 并建立了账号。探针账号已删除（它是假令牌，不能留在库里）。
- **仍然没有真实平台验收。** 这 7 条按 `REQUIREMENTS.md` §4 标注「未完成真实验收」：我没有这些平台的账号，无法走完一次真实授权。上面证明的是「流程和 URL 形状对」，不是「平台接受这个请求」。

**剩余**

- 7 条的真人授权仍未做；`apk-raccoon` 需要系统级 scheme 注册，单机网关做不到。
- 另外 11 个平台参考项目里也没有实现（`CLIENT-RELAY-CREDENTIALS.md` §2.2），不在 loopback 的能力范围内。

## 2026-11-22

### 客户端反代凭据：先去真实浏览器里点，再改能改的，并把做不到的原因写清楚

用户两句话都成立：**「这些跳转登录的接入源，你都点击过吗」**——没有，我此前只在 App 内模拟点击；**「一大半都要手动填写凭据，这已经违背了客户端反代组的初衷」**——35 个源里 27 个要手填，确实是问题。

**第一步做了此前从未做过的事：在真实 Chromium 里逐个打开 15 个授权页。**

这一步立刻纠正了我三个错误判断：

| 平台 | 真实浏览器看到 | 我此前的判断 |
|---|---|---|
| 豆包 | `login_url` 指向的 `/chat/login` 是**不存在的页面**（「未找到页面」） | 以为可用 |
| Trae | 授权 URL **缺参数时直接报「登录失败 网络错误」**，不降级 | 以为能打开 |
| Qoder | 授权页是**邮箱+密码+短信验证码** | 我按纯设备码实现的 |
| 秘塔 | 匿名即可搜索 | 标成了手动 |
| Raccoon | 「商汤小浣熊客户端 希望使用你的账号登录 → 登录并继续」 | 标成了手动 |
| Antigravity | `accounts.google.com` **连接超时**（本机不可达） | 未验证 |

**改掉的（2 个）**

- `apk-metaso`：`manual` → **`none`**。实测 `GET /api/my-info` 返回 `errCode:401` 但搜索照常出结果；凭据是页面 `meta-token` + `JSESSIONID`，adapter 每次自取，不是账号。
- `web-qoder`：`manual` → **`device`**。实测 `openapi.qoder.sh` 的 poll 端点返回 404（会话未就绪）而非 401，端点仍有效。

**同时修掉两个框架缺陷**（没有它们上面两条表达不出来）：

1. `LoginKind::Qr` 在校验里**同时**出现在「不能带 login_params」和「必须带 login_params」两个分支——任何 qr 条目都无法通过校验。
2. 「只有 `free` 组可以免凭据」把「无凭据」和「免费池」混为一谈。改为检查入口实际声明了什么：免凭据就不能有 `login_params`、也不能有 `login_url`。原测试 `only_a_free_lane_may_be_credential_free` 一并重写为 `a_credential_free_entry_offers_no_way_to_sign_in`——它守的旧假设正是要推翻的。

**为什么剩下 25 个仍要手动**（`CLIENT-RELAY-CREDENTIALS.md` 逐条列证据）：

| 类别 | 数量 | 代表 | 真实原因 |
|---|---|---|---|
| 平台强制 loopback 回调 | 9 | trae×2、accio×2、antigravity×2、lobster、raccoon | 授权页硬校验回调必须是 `127.0.0.1:<port>`。**Trae 已实测**：换 `localhost` 就报「登录失败」。服务器部署时用户浏览器回调不到服务器本机 |
| 参考项目里根本没有实现 | 11 | yuanbao、coze、nano、wps、joycode、qwenwork、deepseek-web、monkeycode×2、mimo、orcaterm | 逐条给了「零命中」的否定证据，没有依据就不能编 |
| 需真人扫码 | 2 | doubao、kuku | 端点**实测可用**（拿到 CSRF 和「请使用抖音 APP 扫码」文案），但扫码必须真人手机完成 |
| 平台端点已失效 | 1 | web-qwen | `POST chat.qwen.ai/api/v1/oauth2/device/code` → **405** |
| 不属于本组 | 1 | coze | 开放平台 PAT，不是客户端反代 |

证据：`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；API 实测 client 组 `manual` 27→25、`device` 7→8、`none` 0→1，157 条目录 `skipped: 0`。

剩余：
- 那 9 个 loopback 平台要可用，需要网关在**自托管单机**场景下临时绑本地端口收回调。技术上可行（`tokio::net::TcpListener` 已在用），但这是一个独立模块，本轮未做。
- `apk-coze` 应从 client 组移到 official 组，未做（会改变分组计数，需要一并调整测试）。
- 豆包 / 库库的扫码流程可做到「出码 + 轮询」，但没有账号无法验证到扫码成功，按规则须标「未完成真实验收」。

## 2026-11-22

### 登录窗口：七个平台三种骨架，统一成一套

用户说「这个还是有问题」。这次我没有靠猜——**把七个登录窗口逐个打开并测量了 DOM 结构**，问题立刻清楚了：

| 平台 | 子元素序列 | login-step 高度 |
|---|---|---|
| Cline / MiniMax / Kiro | head → hint → code块 → 按钮 → hint → hint → actions | 150px |
| WorkBuddy / Qoder | head → hint → **无 code 块** → 按钮 → hint → hint → actions | **141px** |
| Loomy | head → **无 hint** → 表单 → actions | 306px |

同一个登录功能，出现了三种元素集合和三档高度。这就是「框架元素不一样」的具体内容。

**三个具体成因**：

1. WorkBuddy / Qoder 的 `authorize_url` 是平台首页（不携带 code），所以没有码块——但界面对此**什么都没说**，只是少渲染一段，看起来像缺了一块。
2. `start.instruction` 是后端返回的 **英文**句子（`"Open authorize_url in a browser, finish signing in, then poll this login."`），直接显示在中文界面里。
3. Loomy 的密码流程不显示通用 hint（这是对的，那句话会说「密码不会经过网关」），但也没给替代说明，于是标题和内容贴在一起。

**改法：一套骨架，内容按形态变**

```
drawer-head → [hint] → login-step(标题 + body) → [login-status] → actions
```

- `login-step` 是统一的步骤块，标题说明「这一步是什么」（下一步 / 填写账号 / 已授权 / 登录未完成），body 内部按形态渲染（码块 / 无码说明 / 密码表单 / OAuth 粘贴框）。
- 无码平台也有码块那个位置，显示「这个平台不需要输入代码」——**保留位置比省略更能表达意图**。
- `login-status` 是状态行，**中文**，取代后端的英文 `instruction`。
- 成功时状态行隐藏、标题带 CheckCircle 图标、按钮从「取消」变成「完成」。

**顺带修掉一个真实的 UX 缺陷**：web-glm 的游客登录在**一次请求内**完成，所以点击后窗口瞬间消失——实测点了 `web-glm` 后 `drawers: []`，账号 `sub_ff5dc48d…` 已入库，但操作员什么都没看到。现在成功后停住，显示「已授权，账号已创建」+「完成」按钮，关闭时才刷新列表（`authorized.current()` 从轮询里移到 `cancel()`）。

证据：重新测量后七个窗口元素计数为 **7×drawer-head、7×login-step、7×actions**，`login-status` 出现 6 次（web-glm 成功态正确隐藏）。`verify` REAL_EXIT=0（前端 228 tests）；`ui-audit` 412×915 与 1440×900 PASS。

**一处我自己造成的断言错误**：改完后原有测试 `stops polling once authorized` 失败，因为它断言「授权后立即回调 `onAuthorized`」。测试的意图（停止轮询）是对的，但断言点跟着实现走错了方向——改成断言「成功标题可见 + 轮询停止 + 点完成才回调」。

## 2026-11-22

### 第一条真实的端到端链路：登录 → 入库 → 绑定源 → 上游真实调用 → 标准格式返回

需求台账 R17 是「每条登录链路必须走到真实发一次对话」。这篇是第一次做到。

**链路**：`web-glm` 游客登录 → 账号入库 → 建源 → 绑定账号 → 客户端 key 发 `/v1/chat/completions` → GLM 上游真实返回。

```
非流式: {"choices":[{"message":{"content":"OK"}}],"object":"chat.completion"}
流式:   data: {"choices":[{"delta":{"content":"1, 2, 3!"}}],"object":"chat.completion.chunk"}
        data: [DONE]
```

**走通的过程中修掉 5 个真实缺陷**，每个都是拦路的：

| # | 缺陷 | 症状 |
|---|---|---|
| 1 | **源必须有密钥才能创建**，但凭据来自订阅账号——先有鸡还是先有蛋 | `SECRET_REQUIRED`；登录拿到的账号无处可绑 |
| 2 | 对话路径用 `source.has_secret` 判断「有没有凭据」，不算订阅账号 | 绑定成功的源仍然拒绝服务 |
| 3 | `web-glm` 插件声明 `auth_placement = "cookie"`，但游客 token 是 JWT 需要 `Authorization: Bearer` | 上游 `40001 bad request`——和签名错同一个码 |
| 4 | adapter 缺少 `X-Device-Id`/`X-Request-Id`/`X-App-*` 头 | 同上，`40001`，无法区分是缺头还是签名错 |
| 5 | adapter 把 `content` 发成字符串，GLM 要**块数组** `[{type,text}]` | 上游 `400 invalid param` |

**还有一个最严重的架构缺陷**（不是 glm 特有，影响所有 adapter 平台）：

- `aggregate` 被 `eof_completes_stream()` 强制为真 → **`stream: true` 静默变成 `stream: false`**，客户端要流式却收到一整个 JSON。
- 流式分支用 `inspect_chat_json` 检查 OpenAI 形状，**从不调用 `adapter.read`** → adapter 平台的流式请求全部被判 `INVALID_SSE`。
- 更隐蔽：我加了 adapter 转换后，发送语句仍然用原始 `frame` 字符串，**转换结果被丢弃**。诊断打印 `adapter=Some("glm")` 但输出仍是 GLM 原始帧才暴露。

修法：`aggregate` 只看 `streaming_only`（`eof_completes_stream` 是「流结束即完成」的事实，不是「要聚合」的理由）；流式分支对 adapter 帧调用 `read` 并转成 `openai_chunk`；发送 `value` 而不是 `frame`。

**两个 manifest 层面的修正也只有在真实调用下才能发现**：GLM 的 `content` 块数组、`meta_data` 信封。我把 4 种 body 变体都实测了一遍（minimal / +model / +prompt / +model+prompt+stream 全部 200），确认**多余字段无害，唯一的硬要求是 `content` 必须是块数组**——所以 `model`/`prompt` 保留，只改 content 形状，并在 adapter 测试里固定住这个断言。

**保留了一个诊断**：`check_status` 在 debug 构建下打印上游 4xx 的响应体（截断 400 字符）。理由是：上游 4xx 对调用方只报稳定错误码、不带 body，这让「请求形状错」和「凭据被拒」看起来完全一样——这个歧义已经让我误诊两次（URL 带 query 的 400、content 是字符串的 400）。

证据：两种模式都实测通过（上面两段输出）；`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿含新增的 content 块断言）。测试数据（账号/源/key）已清理。

剩余：
- 只有 `web-glm` 一条链路走完。另外 6 个已验证登录的平台（cline/minimax/wb×2/qoder/kiro/loomy）**没有对应 adapter 的端到端验证**——它们的 adapter 是否也有同类「字段形状与上游不符」的问题，只有真实账号能发现。
- 游客身份能力受限（`is_guest: true`，只能调免费模型）。

## 2026-11-21

按 `CLIENT-RELAY-REFERENCES.md` §1 继续，这一条是这批里最省事的——**没有验证码，没有浏览器，没有扫码**。

**流程**（两跳，参考 `_refs/Patrick130306-loomy2api/docs/PROTOCOL.md` §4.1）：

1. `POST /login/account/getPuKey` → `{pukey: <base64 DER>, rcode: <服务端 nonce>}`。**`rcode` 是服务端 nonce，不是人机验证码**，这是整条链路可脚本化的关键。
2. `POST /login/account/byPwd`，密码用 RSA PKCS#1 v1.5 加密，随 `rcode` 提交 → `{session, userid}`。

两个接口都要 HMAC-SHA1 签名，签的是**九行**字符串（其中两行在没有自定义头时为空但必须保留）。少一行就是 `401 Unauthorized`，看起来像「密码错了」。

为此新增：`LoginKind::Password`、`LoginParams::password`（两跳端点与字段名）、`LoginParams::account_signature`（签名方案 + `base` 信封 + 随机字段）。

**三个只有实测才发现的坑**：

| 现象 | 真实原因 |
|---|---|
| `010003 请求参数错误` | `base` 信封缺 `traceid`（必须 32 位 hex 且每次不同）。错误文案既不说是哪个字段，也不说为什么 |
| `401 Unauthorized` | 九行签名里那两行空行必须保留 |
| `LOGIN_START_FAILED`（网关自己的 502） | 平台用 **HTTP 200 + `code`** 表达业务失败（`220202` 解密失败 / `220204` 密码错误），网关只看到「没有 token」就当成自己的故障了 |

最后一条改了两个错误码：`LOGIN_KEY_UNAVAILABLE`（取公钥那跳失败）与 `LOGIN_CREDENTIAL_REFUSED`（平台拒绝这组账号密码），不再把平台判定说成网关故障。

**这是第一条密码经过网关的流程**，所以界面文案必须诚实：原来的通用提示是「网关会打开平台自己的授权页；你的密码不会经过网关」——对这条流程是错的。现在 password 流程不显示通用提示，改为「密码会经过网关（加密后发给平台），但不会被保存」。密码只在那一次请求里存在：提交后立刻从组件状态清除。

实测：`getPuKey` 返回 200 + 公钥；用真实 RSA 加密提交后平台返回 `220204 密码错误`；网关把它转成 `LOGIN_CREDENTIAL_REFUSED` 并显示中文说明；提交后密码输入框已清空（`passwordValue: ""`）。`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；`ui-audit` 新增 `drawer-login-password` 步骤，412×915 与 1440×900 全 PASS。

剩余：
- 没有可用的真实 loomy 账号，**密码正确的那一步未验证**（只验证到「加密正确、平台判定凭据错误」）。
- `apk-antigravity` 未接：Google OAuth 在本机被墙（`accounts.google.com` 返回 HTTP 000），无法实测授权链路。
- 参考实现里还有 12 条可代跑链路未接。

### 客户端反代登录：上一轮我把「我们发错请求」写成了「平台拒绝」

用户贴了 WorkBuddy 截图：界面说 `LOGIN_REFUSED_BY_PLATFORM`。我去查 `_refs/` 里的参考实现，四个平台**全是我们请求错**，上游一个都没拒绝：

| 平台 | 我们发的 | 参考实现（路径:行） | 实测结果 |
|---|---|---|---|
| WorkBuddy | `POST /v2/plugin/auth/state`，无 query 无头 | `?platform=workbuddy` + 四个 `X-No-*: true`（`Agent2API login.rs:995`、`endpoints.rs:330-335`） | 修正前 400 `platform is empty`；修正后 **200 + authUrl** |
| Cline | `api.cline.bot` 收 JSON | `api.workos.com/user_management/authorize/device` 收 form（`luawei1-cline2api/auth.go:18-19,131`） | 修正前 401「请用最新版 Cline」；修正后 **200 + user_code** |
| MiniMax | 不存在的 `agent.minimax.cn/v1/device/*` | `account.minimax.cn/oauth2/device/code` form + PKCE（`Ebony…/minimax-oauth.ts:203-224`） | 修正前 HTML 错误页；修正后 **200 + user_code** |
| Qoder | 不存在的 `deviceToken/create` | **无 create 请求**，本地拼 PKCE 授权 URL，轮询 `openapi.qoder.sh`（`qoder2api-hub-main/qoder_accounts.py:3229-3310`） | 修正前 404；修正后 **200 + 授权 URL** |

**三层根因，逐层掩盖**：

1. 端点与参数错（上表）。
2. `device_login_request` 里硬编码 `header::CONTENT_TYPE, "application/json"`，把调用方传入的 `application/x-www-form-urlencoded` 覆盖掉了。表单参数以 JSON 发出 → 平台拒绝。这一条修之前，即使端点改对了也照样失败。
3. `security::base_url` 拒绝任何带 query 的 URL（它守的是聊天目的地，那里 query 可能改写凭据落点）。登录端点需要 `?platform=`，于是校验在**请求发出前**返回 400 `invalid_source_url`，又被 `login_start_error` 映射成「平台拒绝」——所以加了日志也一条上游响应都没有。

第 3 条最恶劣：**一个 URL 校验失败，被我写成了对四个平台行为的判断**，还固化进目录（`login_refused = true`）、界面（「登录已被上游拒绝」徽章）和测试。全部撤销。

**改了什么**：

- `LoginParams` 新增 `body_encoding`（query/form/json）、`auth_query`、`auth_headers`、`pkce`、`audience`；`DevicePending` 新增 `status200_or_400_pending`（MiniMax 两种「还在等」形态都认）。
- 授权请求与轮询都按 manifest 构造，PKCE verifier 留在进程内、只发 challenge。
- 支持**没有 create 请求**的授权 URL 形态（Qoder）：整条这一类的登录原本完全不可达。
- `device_login_request` 尊重调用方的 `Content-Type`；带 query 的登录 URL 只校验 origin。
- 网关侧校验失败改为 `LOGIN_REQUEST_MALFORMED`（500），不再冒充「平台拒绝」。
- 5 份 provider.toml 的 `[login_params]` 按证据重写，每条都写明参考实现的文件与行号。

**新增文档** `CLIENT-RELAY-REFERENCES.md`：35 个客户端反代源逐条对照参考实现，分「自动登录可行（15）/ 需人介入（13）/ 参考项目根本没有（6）」，并列出 14 个参考项目已支持但我们还没纳入的平台。

证据：五平台实测全部 `OK`（cline `user_code`、minimax `user_code`、两个 wb `authUrl`、qoder `authorize_url`）；`verify` REAL_EXIT=0（前端 228 tests，Rust 全绿）；`ui-audit` 412×915 / 1440×900 PASS。

剩余：
- 参考实现里可代跑的另外 15 条登录链路尚未接入（`CLIENT-RELAY-REFERENCES.md` §1 有逐条参数）。
- 需人介入的 13 条（扫码/短信/读客户端存储）与参考项目也没有的 6 条，只在文档里定性，未做界面引导。
- 轮询拿到 token 后的凭据入库与 token→chat 头族的完整链路，本轮未做端到端验证（只到「拿到 device_code / authUrl」这一步）。

### 三处分类与登录缺陷：官方 Key 混入转售商、订阅混入客户端反代、客户端反代登录走不通

用户报的三条我都复现了，其中两条是真的，第三条比用户描述的更严重。

#### 一、官方 Key 里混进了第三方转售商（真）

参考项目自己的 notes 里有 12 个源被描述为「聚合网关」，例如 `api-302ai`：「按量付费的聚合网关：一个 Key 覆盖 Claude / GPT / Gemini」。它们的 Key 不是模型厂商签发的，但被 `api-` 前缀机械归进了 official。

判据用 `ProviderGroup::Charity` 自己的定义（「Key 不是厂商签发，服务不承诺可用性」）来分，而不是用「是否聚合」：

| 处置 | 条目 | 理由 |
|---|---|---|
| official → charity | 302.AI、AiHubMix、AiOnly、BurnCloud、CherryIN、DMXAPI、ocoolai、ph8、Tokendance（9 个） | 转售别家模型，与模型厂商无合同关系 |
| 保持 official | Vercel AI Gateway、腾讯云 TokenHub、PPIO（3 个） | 厂商自营的聚合服务，有合同主体 |

official 90 → 81，charity 17 → 26。

#### 二、订阅反代里混进了客户端反代（真）

按 `REQUIREMENTS.md` §1.1 的定义（客户端反代 = 复刻只服务自家客户端的私有协议）判：`sub-antigravity`（cloudcode）、`sub-devin`（devin）、`sub-kiro`（kiro，凭据从客户端导出）三个绑的是客户端协议插件，凭据来自客户端，不是订阅 OAuth 授权。

**只改 group，不改 id**：已有源用 `provider_id` 引用，重命名会静默解除关联。sub 14 → 11，client 32 → 35。

#### 三、客户端反代无法跳转授权（真，且根因不止一个）

逐个实测 5 个「设备登录」平台，**上游本身就在拒绝**：

| 平台 | 上游响应 |
|---|---|
| Cline | `401 Unauthorized: Please make sure you're using the latest version of Cline` |
| Qoder | `404` on `/api/v1/deviceToken/create` |
| MiniMax | 返回 HTML 错误页，不是 JSON |
| 腾讯 copilot（2 个） | `400 10001:platform is empty` |

网关原来把这些全部折叠成 `LOGIN_START_FAILED`（502、可重试），于是「平台拒绝」看起来像「网关故障」，操作员会一直点重试。

修了四层：

1. **错误区分**：`device_login_request` 把上游状态带出来，4xx → `LOGIN_REFUSED_BY_PLATFORM`（400，不可重试），5xx/无应答 → `LOGIN_START_FAILED`（502，可重试）。Cline 走的是编译内 connector，单独接上同一个分类函数。
2. **错误码文案**：11 个登录错误码（`LOGIN_START_FAILED`、`LOGIN_FLOW_UNSUPPORTED`、`LOGIN_EXPIRED`、`LOGIN_IN_REFUSED_BY_PLATFORM` 等）在 `i18n/errors.ts` 里**一条都没有**，全部只显示泛化提示。补齐。
3. **可操作出口**：失败时不再只给「重试」。平台 4xx 拒绝时显示「改用『手动填凭据』」，并真的打开该平台的凭据表单。目录里加 `login_refused` 字段，5 个平台标注后列表直接显示「登录已被上游拒绝」，点之前就知道。
4. **订阅 OAuth 完全没入口**（用户没提，我查出来的）：`sub-claude` / `sub-codex` 声明 `login = "oauth"`，但 `login::start` 只接受 `device`/`qr`，前端也只会调它，所以点登录必然 `LOGIN_FLOW_UNSUPPORTED`；真正能用的授权面板所在的页面已不在导航里。后端 `preset_start` 其实**已经支持**任意目录 oauth 平台（实测 `sub-claude`、`sub-codex` 都能生成真实授权 URL），缺的是前端调用。补了授权码流程（打开授权页 → 粘贴平台显示的码 → 完成），并把 `PresetPlatform` 从 `'claude_code'` 放开为 `string`。

#### 顺带修的两个真 bug

- **抽屉搜索跨分类**：搜索时列表被限制在「第一个有命中的分类」里，搜 `MiniMax` 只显示 official 的 2 条，`minimax`（客户端反代）被静默丢弃。改为搜索结果跨分类，并给每行标出所属分类。
- **两个搜索框同名**：页面搜索和抽屉搜索都用 `aria-label="搜索名称、地址或模型 ID"`，读屏无法区分，脚本也会驱动到被遮住的那个。抽屉改为「在平台目录里搜索」+ `data-testid="drawer-search"`。这一条是我自己测试时踩到的——`fill` 一直没反应，查出是命中了页面那个输入框。

证据：
- `verify` `REAL_EXIT=0`：前端 **229 tests / 32 files**（新增 2 项：跨分类搜索、拒绝登录徽章），Rust 全绿（新增 4 项不变量：客户端协议必属 client、转售商不得为 official、厂商自营聚合保留 official、拒绝标记不得改写 login 种类）。
- API 实测分组：official 81 / sub 11 / client 35 / charity 26 / free 4 / custom 0，合计 **157**，`skipped: []`。
- 登录状态实测：cline / apk-qoder / minimax / wb-gateway 均 `LOGIN_REFUSED_BY_PLATFORM retryable=false`。
- 浏览器实测（412×915）：Cline 抽屉显示完整中文解释 + 「改用『手动填凭据』」按钮，点击后 `form: true`；`sub-claude` 抽屉生成真实授权 URL 并出现授权码输入框。
- `ui-audit` 412×915 / 1440×900 / 761×900 三视口全 PASS（5 页 + 4 抽屉）。
- 截图：`.local/login/M1-client.png`、`M2-sub.png`、`M3-cline-refused.png`、`M4-manual-form.png`、`N1-oauth-claude.png`。

剩余（真实、未修）：
- **这 5 个平台的自动登录在修好之前无法使用**：上游已拒绝，不是网关能绕过的。目前给出的路径是「手动粘贴客户端里的令牌」，这需要用户自己有对应客户端账号。
- `sub-copilot`、`sub-grok`、`sub-kimi`、`sub-zcode` 等声明 `login = "manual"` 但 notes 里写了设备码/OAuth 流程 —— 它们的 `login` 比实际保守（手动可行，自动未接），未改动。
- 目录里 `free-*` 公益站与转售商同组，名称已改为「第三方中转」以覆盖两类。

### 「自定义」重做成三个字段，并为它补上 Anthropic 出站协议

用户的原话是判据：「我要的自定义，你看看我们的记录，我说的是只需要选择协议、端点和 APIKey」。记录（`.workbuddy/memory/2026-10-19.md:58`）写的是「名称/协议(OpenAI兼容|Anthropic协议)/URL/Key → 保存并同步模型」。

**我错在哪**：上一版把 `onCustom` 接到 `SourceForm` 并把 `preset` 置空，于是「自定义」得到的是完整上游表单——名称、适配插件、接口地址、API Key、模型 ID、模型验证、启用开关。这跟「手动录入上游」逐字重复，用户一眼就看出来：「跟我的其他地方的功能不是重复的吗？你为什么老偷懒呢」。

**新实现**：`web-src/src/pages/sources/CustomEndpointDrawer.tsx`，只有三项。

| 项 | 形式 |
|---|---|
| 协议 | 两张卡片：`OpenAI 兼容` / `Anthropic`，各带一行「实际会怎么发」 |
| 端点地址 | 一个 URL 输入框，切换协议时若为空则预填该协议的官方 origin |
| API Key | 一个密码框 |

其余全部派生：名称取主机名（非默认端口才带端口）、`plugin_id` 由协议决定、`enabled` 恒真、`allow_private` 恒假、模型不发送而是在保存后拉取（抽屉里也有手动拉取按钮）。

**协议选项不能只是文案**。原来网关只有 OpenAI 兼容出站，Anthropic 只有入站（`/v1/messages` 转 OpenAI）。要放这个选项就得真有实现，否则就是 `REQUIREMENTS.md` §4 禁止的能力谎报。因此新增：

- `crates/gateway-relay/src/adapters/anthropic.rs`：请求体（`system` 提顶层、`max_tokens` 必需、工具用 `input_schema`、工具结果转 `tool_result` 块）、SSE 具名事件读取、`end_turn/stop_sequence → stop`、`refusal → content_filter`、用量读取。17 个单元测试。
- `examples/plugins/anthropic/plugin.toml`：`chat_path = "v1/messages"`、`auth_placement = "header"` + `auth_header = "x-api-key"`、`api_version_header = "anthropic-version"`、`builtin_id = "anthropic"`。
- `adapters/mod.rs`：注册进 `builtin()` 与 `builtin_ids()`。

**端到端实测**（本地假上游，非真实厂商）：上游收到 `POST /v1/messages`、`x-api-key: sk-ant-test`、`authorization: null`、`anthropic-version: 2023-06-01`，请求体 `{"max_tokens":16,"messages":[{"content":[{"text":"hi","type":"text"}],"role":"user"}],"model":"…","stream":true,"system":"Be terse."}`；网关回给 OpenAI 客户端 `finish_reason: stop`、`content: "Hello."`。

**顺带修掉一个通用缺陷**：`aggregate.rs` 用 `self.usage = usage` 整体覆盖。Anthropic 的 `input_tokens` 在 `message_start`、`output_tokens` 在 `message_delta`，第二次把第一次冲掉，于是每条回复的 `prompt_tokens` 都是 `null`——看起来像「该平台不报用量」，实际是这里丢了。改为按字段合并并派生 `total_tokens`，实测从 `null` 变为 `9`（输入 9 + 输出 3 = 总 12）。补了 `usage_reported_across_two_frames_is_merged_not_replaced`。

**同时修了 `ui-audit` 三处自身缺陷**（都是这次新增抽屉步骤暴露的）：

1. 清理语句按 `aria-label` 找关闭按钮，而那个标签是翻译过的（`关闭`/`Close`），什么都没匹配到 → 抽屉一直开着 → 后续步骤全部失败。给 `Drawer` 加了 `data-testid="drawer-close"`（顺带修掉用 `:last-of-type` 却选中主题按钮的问题）。
2. 每个步骤都改为自己打开需要的抽屉：原来的步骤依赖上一步的抽屉还开着，清理一旦生效就报「did not open」——失败在步骤的前置条件，不在 UI。
3. 探针的扫描范围只认 `source-form-drawer`/`add-source-drawer`，新抽屉没列进去，于是扫到背后的页面，报了 13 条「被遮挡」。补上选择器后归零。

证据：
- `verify` `REAL_EXIT=0`：前端 **232 tests / 32 files**、Rust 416 项、40 API paths / 49 operations。
- `ui-audit` 412×915、1440×900、761×900 三视口全 PASS，含 5 页 + 4 抽屉（新增 `drawer-custom-endpoint`）。
- 浏览器实测：`fieldCount: 2`、`hasNameField: false`、协议切换预填 `https://api.anthropic.com`、拉取模型真实失败时如实显示 `upstream_forbidden`。
- 截图：`.local/custom/K-{phone,desktop}-{1-open,2-anthropic,3-probe}.png`。
- 需求固化：新增 `REQUIREMENTS-LEDGER.md`（R1–R11 + 走偏记录），内含本轮两条走偏条目。

剩余：
- **无真实 Anthropic 或第三方 Anthropic 兼容代理凭据，未做真实验收**（已在适配器注释、清单注释和台账 R5 三处写明）。
- 工具调用的 `input_json_delta` 分片参数未组装：`read` 是无状态单帧函数，拿不到跨帧累加；`content_block_start` 给出的工具名与 id 是可靠的，完整参数需非流式回复。已写在适配器注释里，不谎称支持。
- 测试用的源与客户端密钥已删除（204），假上游进程已停止。

### 自定义入口：被列表溢出压住，又被剩余空间甩到底部

操作员两次指出「自定义」不对：先是它作为分类条里的一个 chip，点开就离开列表、手机上还滚出屏幕；我把它移进列表，测得 `top: 928`、`inView: false`（要滚过 58 个平台才够得着）；再移到 `.drawer-body` 之外，截图里**「再显示 78 个（共 90 个）」的按钮压在它身上**。

**根因不是位置，是滚动。** `.drawer-items` 在手机上只有 `flex: 1 1 auto; min-height: 0`，**没有 `overflow-y`**，所以列表内容 727px 撑不进 652px 的盒子时并不滚动，而是向下溢出 75px 画在自定义行上（`.drawer-list` 底边 918，自定义行 862–903，重叠 15px）。Playwright 直接报 `elementHandle.click: ... <button class="drawer-custom-row"> intercepts pointer events`——这不是观感问题，是**「再显示」按钮点不动**。

三处一起修：

1. `.drawer-items` 变成真正的滚动容器（`min-height: 0` + `overflow-y: auto` + `overscroll-behavior: contain`）。证据：`overflowY: "auto"`、`scrollH 729 > clientH 660`、`scrollTop` 设 400 → 实际变 69（到底了），抽屉本身 `scrollTop` 设 200 → 0（不再整页滚）。
2. `.drawer-body` 从 `flex: 1 1 auto` 改为 `flex: 0 1 auto`。改前免费车道（4 项）下自定义行被钉在 `862`，中间空 400px；改后 `431`，紧贴第 4 项。长分类仍在 `862`（不把行顶出屏幕）。
3. 桌面端自定义行与平台列同宽：`width: calc(100% - var(--drawer-rail) - var(--drawer-rail-gap))`，两个值来自 `.drawer` 上新增的 `--drawer-rail: 220px` / `--drawer-rail-gap: 14px`，和 `.drawer-body` 的网格轨道共用同一组变量（先写过 `calc(100% - 234px)`，手算的 234 正是这两个数之和，漂移只是时间问题）。实测桌面 585px = 列表宽度；手机 388px = 全宽。

**顺带修了探针自己的假阳性**：改完后 `ui-audit` 报两条 `covered`（`show-all` 被 `drawer-custom-row` 遮挡）。查下来 `.catalogue-more` 的矩形有 15px 在裁剪区外，中心点落在自定义行上——**那个按钮根本没渲染出来**。探针改成只测「可视部分」的中心（与所有裁剪祖先求交集，交不出 4px 就跳过）。改完必须证明它还抓得住真事：注入一个 `position: absolute` 浮到「再显示」按钮上的自定义行，`clean: []` → `injected: [{tag:"button","by":"button.drawer-custom-row"}]`，说明裁剪逻辑没有把真实遮挡一起吞掉。

另修一个假 flake：`tests/auth.test.tsx` 里「注销后草稿被清空」那步在和 cargo 并行时偶发失败、单跑必过。该测试自己写明「断言的是草稿没了，不是表单怎么到达」，1s 默认轮询让它变成机器负载的测量。三处 `findByTestId` 显式放宽到 5000ms。

证据：
- `verify` 通过（`REAL_EXIT=0`）：前端 215 tests / 31 files、40 API paths / 49 operations。
- `ui-audit` 三个视口全 PASS（412×915、1440×900、761×900），每个都含 5 页 + 3 抽屉。
- 截图：`.local/custom/H-phone-*.png`、`H-desktop-*.png`（两视口各 open / list-bottom / expanded / form）、`J-{official,subscription,client,charity,free}.png`（五个分类逐个切换）、`I-injected-occlusion.png`（注入遮挡，证明探针有效）。
- 五个分类实测行位置：免费车道 `rowTop 431`，其余 `862`；`gap` 一律 12px；`rowW` 手机 388 / 桌面 585。

新增到 `UI-VERIFY.md` 的陷阱：设了 `flex: 1` 但没设 `overflow`（溢出压住下层并抢点击）、对裁剪区外元素做命中测试（假阳性）、内容区用 `flex: 1 1 auto`（短内容撑出空白）、`cd` 不跨调用保留（`REAL_EXIT=127`）、把 `findBy*` 的 1s 当结论、只看进程数不看父子关系、隧道 `host already connected` 其实是本机旧 supervisor 在占用。

剩余：隧道核对时发现本机有两支 supervisor（11/21 01:17 起的 45040/10480 一直在维持隧道，我 10:42 又起了一支 6720），已停掉多余的那支，只留原来一支 + 1 个 `devbridge`，隧道实测 200。这支旧 supervisor 的启动方式（key 从 stdin 传入）没有留下记录，下次重启前需要按 `scripts/tunnel-supervisor.sh` 头部说明重新注入 `DEVBRIDGE_KEY`。

### 抽屉空白：flex 把剩余空间分给了搜索框

操作员截图里，选中「免费车道」后搜索框和分类条之间有一大段空白。我一开始测不出来，因为**只在默认的「官方 Key」分类下测**——那个分类有 12 项，列表填满，没有剩余空间可分配。

复现条件：**选一个项目少的分类**（免费车道只有 4 个）。这时 `.drawer` 是 flex 列，`.drawer-body` 只需 226px，**剩余空间被分给了搜索框那个 flex 项**，它从 37px 被拉到 **522px**。

修法：只有滚动区参与拉伸，其余子项 `flex: none`：

```css
.drawer > .hint, .drawer > .search-field, .drawer > .drawer-head, .drawer > .actions { flex: none; }
.drawer > .drawer-body { flex: 1 1 auto; min-height: 0; }
```

修后五个分类实测完全一致：搜索框 **37**、分类条 **44**、列表 **712**、间距 12。

**顺带修掉选中项跑出视野**：横条在手机上横向滚动，从滚动后的位置点分类，选中的 chip 会留在视野外——列表显示一个分类、横条看起来选中另一个，读起来像选错了。加 `scrollIntoView({ inline: 'nearest' })`：五个分类实测选中项均在视野内，`scrollLeft` 从 0 递增到 231。

**我的测量失误**：第一次只测默认分类，得出"没有空白"的错误结论。教训——**测布局要用极值数据**（最少、最多），默认值往往是最"正常"的那个。

---

## 2026-11-21

### 接入源窗口不统一：根因是 React 复用了同一个表单实例

操作员说"几个接入源的窗口还是不统一"。逐个截图后，测出来**三个窗口的内容完全一样**——都显示上一次打开的那个平台（OVHcloud）。

**根因**：`SourceForm` 挂在 `{editing && <SourceForm .../>}` 上，**没有 `key`**。React 复用同一组件实例时，`useState(初始值)` 只在首次挂载执行，之后不再重置。所以：

- 先开 OVHcloud → 名称/地址/模型都是 OVH
- 再开 DeepSeek → 仍是 OVH 的名称和地址
- 再开「自定义」→ 还是 OVH

三个窗口看起来一样，不是因为样式不统一，而是**内容是残留的**。

**修法**：`key={editing === 'new' ? \`new-${preset?.id ?? 'custom'}\` : editing.id}`。按平台 id 生成 key，每次打开都是新实例。

**顺带修掉一处文案矛盾**：DeepSeek 窗口的密钥框存在且可填，上方却写"此协议不发送上游凭据，请选择无需认证"。原因是 `authKindFor` 在密钥为空时返回 `none`，提示按 `auth` 分支取值。新增 `pluginKeyOptionalUnset`：「当前未填写密钥，因此不会发送凭据；填写后将以 Bearer 令牌发送。」

同时删掉 `full` 分支里重复的 `authHint`——编辑窗口原本把同一句提示打印两次。

**验证**（每次先重新加载页面，避免残留抽屉被当成新窗口测）：

| 窗口 | 名称 | 密钥字段 | 提示条数 |
|---|---|---|---|
| 免 Key（OVH） | OVHcloud AI Endpoints | **无** | 0 |
| DeepSeek | DeepSeek 官方 API | 有 | 1 |
| 自定义 | **空** | 有 | 1 |

**教训**：我前一轮"验证三种表单"时，因为没在用例之间重新加载页面，测出来的全是同一个残留窗口，于是得出"三处都正常"的错误结论。**测多个窗口必须在每个用例前重置页面**，否则测的是上一次的状态。

---

## 2026-11-20

### 抽屉宽度：column flex 里的两个 CSS 陷阱；自定义表单归入同一套

操作员指出「免费车道」和「自定义」两处仍没对齐。实测（412×915）确认两个问题都存在，而且**第一个问题我修错了两次**。

**问题一：抽屉列表只有 59% 宽**

| 尝试 | 结果 |
|---|---|
| 原始 | 分类横条 469px（比抽屉 412 还宽），挤压列表 → 列表 **230px** |
| 第一次修：`width: 0; min-width: 100%` | 横条被推到抽屉**底部**，上方一整屏空白 |
| 第二次修：`min-width: 0; max-width: 100%` + 父容器 `align-items: stretch` | **388px 满宽，位置正确** |

两个陷阱都记进 `UI-VERIFY.md` 了：

- **column flex 里 `align-items: start` 控制的是水平方向**。桌面 grid 需要它，手机 flex 列需要 `stretch`；一个词之差让每个子元素按内容收缩。
- **column flex 里给滚动容器 `width: 0` 是 `flex-basis: 0`**，会把它推到容器末尾，不是"允许它比内容窄"。正确的是 `min-width: 0`。

**问题二：自定义表单是另一套**

选「自定义」时 `preset` 为 null → `shape = 'full'` → 渲染完整表单（含「所属平台」「适配插件」两个下拉）。虽然也是同一个抽屉组件，但字段构成不同，读起来像另一个窗口。

新增 `manual` 形态：与 `credential` 共用字段布局，只额外保留「适配插件」（手填没有平台可继承适配器），去掉「所属平台」。实测该表单现在只有：名称 / 适配插件 / 地址 / 密钥 / 模型 / 验证 / 高级选项——与其他平台一致。

顺带补回一处遗漏：窄形态原本不显示「凭据如何发送」的说明，而那是适配器决定的、每种形态都该有的信息。加回后既有测试 `通过 x-api-key 发送` 恢复通过。

**工具也补了**

`ui-audit` 之前只扫五个页面，**抽屉完全不在覆盖范围内**——这次的缺陷就只在抽屉里，工具会一路 PASS。现在加了三个抽屉步骤（选择抽屉、公益分类、免 Key 表单），并规定**抽屉打不开算失败而不是跳过**。实测 `card: 388`（满宽）。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 215 项；`ui-audit` 在 412×915 与 390×844 下五个页面 + 三个抽屉全部通过。

---

## 2026-11-20

### 手机端逐个入口、逐个展开态全量检查：修掉吸顶遮挡

操作员问"你有从第一个侧栏查到最后一个侧栏吗"。这次按清单全部走一遍，不跳。

**清单（5 页 / 7 处折叠 / 4 处弹层 / 2 处 details）与结果（全部 390×844）**

| # | 入口/状态 | 结果 |
|---|---|---|
| 1 | 概览，4 屏 | 无溢出无遮挡 |
| 2 | 上游源，折叠态 | 无 |
| 2 | 上游源 + 已配置展开 | 无 |
| 2 | 上游源 + 授权新账号展开 | 无 |
| 2 | 上游源 + 模型路由展开 | 无 |
| 2 | 上游源 + 三者全展开（5672px） | 无 |
| 3 | 模型与分组，折叠态 | 无 |
| 3 | 模型与分组 + 3 个源展开 + 订阅账号展开 | 无 |
| 4 | 访问密钥 | 无 |
| 4 | 一次性密钥弹窗 | 无 |
| 5 | 请求记录 | 无 |
| 5 | 请求详情弹窗 | 无 |
| 6 | 源卡片「模型验证」details 展开 | 无 |
| 7 | 表单抽屉 顶部 / 中部 / 底部 | 无 |
| 7 | 表单抽屉 +「高级选项」展开 | 无 |
| 8 | 选择抽屉（分类横条 + 列表） | 无（上一轮已修） |
| 9 | 登录抽屉 | 无（上一轮已修） |

**这一轮找到的真实缺陷：吸顶栏压住表单内容**

`P7-form-bottom` 截图里，手机端表单抽屉的**吸顶标题盖住了「API 密钥」输入框的一半**，吸底按钮区截断了最后一行。

第一次修（负边距 + `scroll-padding`）**没修好**，实测仍有 2 个字段压在标题栏下。原因是 **sticky 元素在文档流中仍占位**，滚动内容会从它下面穿过；`scroll-padding` 只影响 `scroll-into-view`，不影响自由滚动。

**最终方案：手机上取消吸顶。** 长表单照常滚动——标题随内容滚走，操作按钮在表单流末尾的自然位置。没有东西浮在输入框上方，符合"手机上用手指滚一屏表单"的实际用法。

**一个测量口径的自我纠正**：`controlsOutside: 8` 曾让我以为还有遮挡，但那是在统计"滚动容器内的控件超出视口"——那就是滚动本身。改按"控件是否被其它元素覆盖"判断后归零。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **215 项 / 31 文件**。演练用的密钥已删除，源 4 个、分组两个空组，恢复基线。截图在 `.local/full/`。

---

## 2026-11-20

### 登录面板是真的坏：它渲染在页面底部，不在屏幕上

操作员说"还是没改好"。上一轮我只统一了选择抽屉和表单抽屉，**漏了第三个外壳**：登录面板。

实测（390px）点开 Cline 登录后：`present: true`，但 **`top: 3037`、`inView: false`** —— 面板在页面最底部 3000px 处，用户点了"登录"屏幕上什么都没发生。得手动滚到底才能看到设备码。

这就是"没改好"的实质：`login-drawer` 是个内联 `panel`，不是浮层。

**修法**：改用同一个 `Drawer`。修后实测 `top: 0, bottom: 844`（正好一屏）、`onScreen: true`、`bodyOverflow: hidden`、`position: fixed`、`aria-modal: true`。

**三套外壳变一套**：选择抽屉、表单抽屉、登录面板现在都是 `Drawer`。

**为什么之前的测试没抓到**

所有相关测试只问"它在不在 DOM 里"。登录面板一直"在"，只是不在屏幕上。新增 `loginPanel.test.tsx` 4 项改问操作员会问的问题：

- `aria-modal="true"` 且父元素是 `drawer-backdrop`（浮层而非内联）
- 打开时 `body` 滚动锁定，卸载时释放
- Escape 可关闭（与其他面板一致）
- 设备码可见（流程唯一必需的信息）

**顺带一处**：`.drawer` 加 `overscroll-behavior: contain`，滚动到抽屉底部不会带动背景页面。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **215 项 / 31 文件**。

**我在这一轮里判断错过的**：第一遍看概览截图时以为"最后一次"和"正在运行"行重叠，放大到 2x 后确认**没有重叠**，是 JPEG 压缩造成的错觉。测量坐标也证实两行间有 20px 间隙。记在这里，免得后面有人按那条"缺陷"去改动好的布局。

---

## 2026-11-20

### 抽屉统一 + 手机端逐入口截图，找出 1 处真实重叠

操作员两条意见，都成立。

**一、添加上游的自定义为什么弹窗、别的却是侧栏 —— 统一性没做好**

核实：选平台用的是 `AddSourceDrawer`（右侧栏），但选完平台打开的表单用的是 `<Modal>`（居中 dialog）。**同一条流程走了两种外壳**。

修法：新增 `Drawer` 组件作为唯一外壳，两侧都改用它。原生 `<dialog>` 的便利（Escape、焦点陷阱）在侧栏里没了，所以在组件里**显式实现**：Escape 关闭（忙碌时禁用）、焦点移入并在关闭时恢复、Tab 循环、背景禁止滚动。

代价：原来的测试断言 `<dialog>` 的 `cancel` 事件，改写为断言 Escape —— 这是行为等价物，不是放宽。

**二、手机端重叠**

用 390×844 实测，写了自动重叠探测（元素越界 + 文本矩形相交），逐页、逐抽屉、逐展开态扫描。

**找到的真实缺陷**：选择抽屉里的**分类横条被平台列表压住**，只露出半截（"官方 Key 90"被第一张卡片遮住）。

根因：`.drawer-body` 在窄屏是单列 `grid` + `align-items: start`，横向滚动条没有自己的行高，被列表覆盖。改为 `flex` 列 + 分类条 `flex: none`、列表 `flex: 1`。实测修复后分类条底部 189、列表顶部 199，间隔 10px。

**验证矩阵（全部 390px，零溢出零重叠）**

| 入口/状态 | 溢出 | 文字重叠 |
|---|---|---|
| 概览（顶部/中部/底部） | 0 | 0 |
| 上游源 | 0 | 0 |
| 选择抽屉 | 0 | 0 |
| 表单抽屉 | 0 | 0 |
| 模型与分组（折叠） | 0 | 0 |
| 模型与分组（展开源 + 适配器事实） | 0 | 0 |
| 订阅账号展开 | 0 | 0 |
| 访问密钥 | 0 | 0 |
| 请求记录 | 0 | 0 |

**一个测量教训**：第一次探测把页面和半透明抽屉一起扫描，报出 11 处"重叠"——那全是抽屉遮住的背景文字。改成只扫描抽屉内部后归零。**测量范围错了会造出假缺陷**，这次我差点据此去改没有问题的布局。

**顺带解决了一个长期 flake**

`verify` 偶发一条前端测试超时、单独跑必过。原因是文件级并行共享 jsdom 全局与每文件安装的假 fetch。改为 `fileParallelism: false`：**消除整个失败类别**，而不是把超时调大到它不再出现。代价是前端测试从约 5 秒变 30 秒。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **211 项 / 30 文件**，串行连跑两次均全过。真机手机端全部入口截图存于 `.local/mobile/`。

---

## 2026-11-20

### 逐页点击截图自查：修掉 3 处 UI 缺陷，其中 1 处我改错两次

按操作员要求，把五个页面逐一点击、截图、逐张分析（不是断言元素存在）。

**无缺陷的三页**：上游源（三列对齐、折叠正常，高度 1776 ↔ 1004）、访问密钥（布局合理）、请求记录（表格字段完整）。

**缺陷 1：流水线图在数据少时像坏了 —— 我改错了两次**

4 条调用时，柱子挤在左边 100px 内，右侧 1000px 全空。三次尝试：

| 版本 | 结果 | 问题 |
|---|---|---|
| `flex: 0 0 20px` | 100px 宽 | 整块面板看着是空的 |
| `flex: 1` + `max-width: 64px` | 256px 宽 | 右侧仍有三分之二空 |
| `flex: 1` 无上限 | 4 × 273px | **矫枉过正**：巨大色块，不再像耗时柱状图 |

最终方案按数据量分档：**< 24 条用 10px 窄条，≥ 24 条铺满**。理由是诚实——4 个数据点本来就不该填满画布，把它撑满才是看起来坏掉的原因。修“太空”的正确方式是更多调用，不是更宽的柱子。

真机：4 条 → 10px、`data-count=few`；7 天 40 条 → 25px、`data-count=many`，铺满。

**缺陷 2：「0 个在跑」徽标飘到卡片最右侧**

与标题相隔约 900px，读起来像两个无关元素。改为紧跟标题（`h2` 内联）。

**缺陷 3：分组卡片留白过大**

`auto` / `free` 各占约 100px 高，内容只有一行标题 + 一行下拉。两个组合计 303px，信息密度极低。padding 12→10、gap 9→7 → **289px**。

**一处我自己的截图错误**：03/04 两张图的文件名写反了（`collapsed` 实为展开、`expanded` 实为收起）。数据本身正确（1776 → 1004），但文件名会误导后来的人。

**验证**：`verify` 全绿，前端 211 项。

**未解决**：`verify` 在重负载下偶发一条前端测试超时，仍未定位到具体测试名。

---

## 2026-11-20

### 概览自动刷新、公益站角标

两项遗留都做了，而且都是**真机验证**的，不只断言元素存在。

**一、概览页自动刷新（30 秒，仅前台）**

语义定清后才实现，因为自动刷新与既有的"请求记录不自动刷新"约定冲突，必须说明为什么这一处例外：

- 概览显示的是**在飞请求数**，一个一分钟前的数字不是"稍旧"而是**误导**——所以这里必须自动刷新，其他页面仍然手动。
- **只在前台**：复用 `usePageVisible`，隐藏时 `enabled: false`，定时器根本不启动。控制台在后台标签放一夜不会一直查本地服务。
- **数据时间显示在头部**，与窗口切换器并排：两个控件都关于"数据的时间"。没有时间戳的数字无法与过期数字区分。

真机实测：时间戳 `16:54:05 → 16:54:35`（正好 30 秒），网络请求 `+1`。

**二、公益站角标**

`SourceCard` 在平台分组为 `charity` 时显示橙色「公益站」角标。位置选在**源卡片**而不是添加抽屉的分类说明：分类说明读一次，几个月后源出问题时才想起来看的是卡片。

关键约束：`provider_id` 为空的来源（手填端点）**不猜分组**。按地址猜公益站，在真正要紧的场景（一个看起来正常的域名其实是公益中转）恰好会猜错。

真机实测：新建一个 `provider_id = free-berf` 的源，卡片徽标行为「**公益站** 自定义上游 未测试」；演练源已删除。

**测试上的一处自我纠正**

我第一版写了 `expect(INTERVAL).toBe(30_000)` 当作"验证了轮询"——那是假测试，只测了常量等于自己。改成用 `renderHook` 挂真实组件、以 40ms 间隔断言**至少触发 3 次**（一次性定时器只会有 2 次），并单独测 `enabled: false` 时**一次都不发**。

过程中还试错了两次：`QueryObserver` 不挂载消费者时 TanStack 根本不会 arm 定时器；`waitFor` 自己也跑在定时器上，所以假定时器会死锁。

**验证**：`verify` 全绿，前端 **211 项**（新增 `refreshAndCharity` 4 项 + `refreshInterval` 3 项）。

**已知遗留**：`verify` 在重负载下偶发一条前端测试超时，单独跑 211 项全过、重跑 `verify` 也过。失败那次的日志没截到测试名，**尚未定位**——已把 `findBy*` 超时提到 3000ms，但这个缺口不能当作已解决。

---

## 2026-11-20

### 阶段 D：「模型与分组」页完成，导航收为 5 项

上一轮留下的前端部分做完了。

**导航：6 → 5 项**

`概览 / 上游源 / 模型与分组 / 访问密钥 / 请求记录`。「协议实现」页移除。

移除的依据是操作员那句"这页就没啥用了"，而实测也支持：39 个适配器卡片全是 `category = "chat"`，页面上是一张 39 格的目录，回答的是"有哪些适配器"——运维网关时没人问这个。真正会问的是"这个来源用的哪个适配器、它的路径是什么"，所以这些事实移到了来源自己的展开区。

**「凭据与授权」→「模型与分组」**

旧页只有刷新与删除账号，空态时自己写着"此页只治理已有凭据"——一个页面把"我没有用途"写在脸上。现在页面按顺序是三块：

1. **路由分组**：`auto`、`free` 两个默认组，成员按顺序列出，序号就是路由顺序；空组显式写"调用会返回 GROUP_EMPTY"；加成员先选来源再选模型（同名模型可能存在于多个来源，只给模型名是歧义的）。
2. **接入源的模型**：按来源折叠，展开后看到该来源的模型、每个模型属于哪个组第几位，以及适配器的事实（id、对话/模型路径、凭据放置方式、能力）。这就是原「协议实现」页的信息，按来源重新组织。
3. **订阅账号**：刷新/删除/号池关联，默认折叠——维护动作，不是这个页面的主题。

**真机点击验证**（不只看元素存在）

- 导航实测 5 项
- 展开 WorkBuddy → 适配器信息完整（`client-relay-v2`、`v2/chat/completions`、`v2/user_info`、`bearer`、能力：对话·流式·工具调用）、3 个模型行
- 通过下拉选来源+模型 → 点「加入」→ `auto` 组出现 1 个成员，模型行显示"auto 组第 1 位"
- 分组添加行实测宽 720px（原先撑满 1100px，两个下拉像空框）

**顺带修的排版**：`.group-add` 加 `max-width: 720px` 与 `select` 单列最大 300px。之前两个下拉横向拉满，在两个组各占一行时显得松散空洞。

**验证**：`verify` 全绿（40 路径 / 49 操作），前端 **204 项**（新增 `modelsAndGroups.test.tsx` 7 项）、后端 428 项。演练加入的分组成员已清空，`auto`/`free` 恢复为空组。

**剩余**：概览页仍不自动轮询；`charity` 与 `official` 的可用性差异只在分组提示里，未标到源卡片上。

---

## 2026-11-20

### 三处 UI 缺陷、新建源自动获取模型、路由分组（后端完成）

本轮改动量最大的一次，计划见 `PLAN-2026-11-20-GROUPS.md`。**已完成阶段 A–C（三处 UI 缺陷 + 自动获取模型 + 路由分组后端）；阶段 D（「模型与分组」页前端）尚未开始。**

**一、三处 UI 缺陷（已修）**

| 缺陷 | 根因 | 修法 |
|---|---|---|
| 三列尺寸不一致 | 「已配置的上游」是裸 `section.stack`，另两个是 `section.panel` | 改为 `panel`，标题移入；三个宽度实测均 **1161px** |
| 「已配置上游」没有符号 | 其 `h2` 里只有文字，另两个有图标 | 加 `Network` 图标 |
| 抽屉里两个「自定义」，一个点了没反应 | `GROUP_LABELS` 自动渲染一次（成员恒为空），我手写的入口又渲染一次 | `byGroup` 过滤掉 `custom`，只保留手写入口。实测仅剩 **1 个** |

**二、新建源自动获取模型（新增接口）**

原 `sync`/`probe` 都要求源已存在（`Path(id)`），所以"新建时拉模型"做不到。新增 `POST /api/v1/sources/probe-models`：

- **不落库**：按请求构造内存中的 `Source`，走 `validate_source` + `runnable_plugin`，与保存路径同一套校验 —— 探测通过但保存被拒的情况不会出现。
- 复用现有 SSRF 守卫；实测私有地址返回 `source_address_blocked`。
- 失败**不返回错误码**：`200 + status=failed`，因为表单要保留原列表而不是弹红条。

前端：选完平台自动尝试一次（`useRef` 守卫防循环），并提供「从端点获取模型」按钮；三种状态分别显示"已获取 N 个"/"未能自动获取（code）"。

实测：`anon-zen` **拉到 91 个模型**；`pollinations` 报 `upstream_invalid_response`（真实）；`api-deepseek` 无密钥报 401（正确）。

**三、路由分组（后端完成）**

与别名是**两种不同东西**：别名钉住一个目标、只在目标不可用时前进；分组是"这批候选里挑一个能用的"，这才是 `auto`/`free` 的含义。

- 迁移 `015_route_groups.sql`：`route_groups` + `route_group_members(position)`，植入 `auto`、`free` 两个**空组**。
- 解析顺序：显式 `model@source` → 别名 → **分组** → 直接匹配。真实模型名因此天然优先于同名组。
- 空组返回 `GROUP_EMPTY`（不是 404 也不是 502）：操作员建了这个组，就得让他知道里面没人。
- 全部成员不可用返回 `GROUP_UNAVAILABLE` 并记一行日志（含成员数），区别于"空组"。
- 组名不能与别名或真实模型同名（`GROUP_NAME_CONFLICT`）：否则会静默截走本该去那个模型的流量。
- 组内**不因限流切换**，与别名链的既定语义一致。

实测：建 `auto` 组 → 调用 `model: "auto"` → **真实返回**（status stop、61 tokens、model 显示 hy3）；组名与 `glm-5.3` 冲突被拒。演练数据已清理，两个组恢复为空。

**顺带修掉的两处门禁缺陷**

1. `contracts.mjs` 只把 `:id` 归一化成 `{id}`，新增的 `:name` 被当成字面量比较 → 门禁对正确挂载报错。改为归一化任意 `:param`。
2. 三个迁移测试把版本号 **14 硬编码**，加一版迁移就让三条断言失败 —— 它们测的是自己那份重复的数字。新增 `SCHEMA_VERSION`，三处改为从迁移表长度派生。

**验证**：`verify` 全绿（**40 路径 / 49 操作**），前端 196 项，后端含新增 `tests/route_groups.rs` 9 项。

**剩余**：阶段 D —— 「模型与分组」页（删「协议实现」导航项、按源展开显示模型与协议信息、组内成员编辑）。当前导航仍是 6 项。

---

## 2026-11-20

### 按真实点击走了一遍，找出 3 个上一轮验收没发现的缺陷

上一轮我"验收"的是元素存在与高度数字，没有像用户那样真的点一条完整路径。这次逐步点击后确认：**数字全对，但流程有三处是坏的**。

| # | 缺陷 | 怎么发现的 |
|---|---|---|
| 1 | **从目录选的平台不带模型**：`useState(source?.models ?? '')` 只读已存在的源，完全没读 `preset.models`。选 OVH 后模型框是空的、还显示占位符 `gpt-4o-mini`，而目录里明明记了它 9 个模型 | 点「选 OVH → 看表单」 |
| 2 | **验证列表跟着错**：模型为空 → `ModelSelection` 显示"暂无模型，请手动添加模型 ID 或同步"，可模型就在上面一行 | 同上 |
| 3 | **免 Key 形态把地址框也藏了**：用 `shape !== 'keyless'` 整块跳过 `PluginFields`，而地址输入框就在那个组件里 → 表单无法提交 | 真机保存失败 + 新写的测试报 `source-url` 不存在 |

第 1、2 条是同一个根因；第 3 条是我上一轮引入的新缺陷——为了"隐藏不需要的字段"把需要的字段一起隐藏了。

**修法**

1. `models` 初始化改为 `source?.models ?? preset?.models ?? ''`。
2. 随之自愈：模型有值时验证列表正常列出候选。
3. `PluginFields` 加 `hideCredential` 参数，**只跳过敏钥字段，保留地址与私有网络开关**。

**一个被测试挡住的错误改法**

我一度让新建源默认选中全部预填模型"以免看起来没生效"。既有测试 `defaults automatic verification off` 立刻失败，它锁的是**默认关闭自动验证**——这是对的：默认全选意味着每加一个源就对每个模型发一次真实上游请求，产生真实费用。改回不预选，并在代码注释里写明原因。

**验证**：`verify` 全绿；前端 **196 项**（新增 `presetModels` 3 项，锁住"目录模型必须带入表单"与"手填仍从空开始"）；真机逐步点击确认：9 个模型、地址已填、无密钥框、无"暂无模型"、验证候选 12 项、**实际保存成功且「已接入」0→1、「上游数量」4→5**（演练源已删除）。

**剩余**：`toHaveBeenCalled` 那类断言我曾写了一条与既有测试重复的用例，卡在 jsdom 的隐式提交行为上，已删除——重复覆盖不如把力气花在真机上。

---

## 2026-11-20

### 源页改为「已接入 + 添加抽屉」、拆出公益 Key、接入方式按平台分流

操作员三条意见：折叠不整齐、官方 Key 应拆出公益 Key、「添加上游」和完整目录重复且只有一个模板。计划见 `PLAN-2026-11-20-SOURCE-FORM.md`，执行结果如下。

**一、分组：拆出 `charity`**

先查了真实数据，结论与操作员的推测有一处不同，已在计划里写明：**公益站没有混进 official，而是混在 free 里**。official 90 个全是厂商直发 API（用「公益/免费/福利/试用」搜名字与备注，命中 0）；free 21 个里 17 个是 `free-*（公益）`，4 个是免凭据车道。

因此拆的是 free，不是 official：

| 组 | 前 | 后 |
|---|---|---|
| official | 90 | 90（一个不动） |
| charity | — | **17** |
| free | 21 | **4** |
| sub / client | 14 / 32 | 14 / 32 |

`official` 那 90 个用逐文件 sha256 基线比对，**改动 0 个**。这轮没有把 official 里「有免费额度」的厂商划走：那需要逐家核实额度政策，没有一手证据就判定会把要付费的 Key 标成公益。

**二、源页：只显示已接入**

页面高度 **5625 → 1100px**（正好一屏）。平台目录移进「添加上游」抽屉：左栏分类（6 项，含「自定义」路径）→ 右栏该分类平台（每类上限 12 + 展开）→ 选定后按平台决定表单形态。

**三、接入方式不再套一个模板**

`SourceForm` 现在按 `login` 决定形态，四种：

| 形态 | 显示什么 |
|---|---|
| `keyless` | 名称 / 地址 / 模型，**无密钥字段**，并说明「这个车道不需要凭据」 |
| `credential` | 上面 + 插件声明的那一个凭据字段 |
| `driven` | 上面 + 「需登录取得，不能手填」的提示；选平台时直接打开登录抽屉 |
| `full` | 全部字段（编辑已有源，或自定义端点） |

「插件」和「所属平台」两个下拉从窄形态里移除：选平台那一步已经决定了它们，再问一次就是操作员说的重复入口。收窄的表单把它们显示为只读摘要。

**四、折叠与栅格**

- 新增 `Collapse` 组件：`grid-template-rows: 0fr → 1fr` 过渡（这是唯一能过渡到「内容自适应高度」的纯 CSS 办法），尊重 `prefers-reduced-motion`。**收起后动画结束才卸载内容**——第一版让内容常驻，197 个来源全部挂载，等于把折叠变成视觉骗局。
- 「授权新账号」和「模型路由」改为**默认折叠**。它们才是页面被撑满的主因：展开时占了三分之二屏，把源列表挤到看不见。
- `.provider-grid` 从 `auto-fit` 改为固定 2 列 / 1 列：`auto-fit` 会在任意容器宽度突变列数，正是操作员说的「不整齐」。

**顺带修掉的真实缺陷**

1. **`apk-doubao` 被生成器写成 `login = "qr"` 但没有 `login_params`**，加载器直接拒收（`provider_invalid_descriptor`）。根因是当初修 `qr_scan → manual` 只改了自动映射表，漏了手写表那一行。豆包是「扫码后自己贴 Cookie」，正确值是 `manual`。
2. **`group_counts()` 里手写了一个 5 元素数组**，加 `charity` 后静默漏掉一整组。改为从 `ProviderGroup::ALL` 派生，测试也从 `ALL` 断言。
3. **测试环境缺 `showModal` polyfill**：`tests/setup.ts` 只补了 `matchMedia`，每个测试文件各自补 dialog，忘记补的那一个会在 `Modal.tsx` 里崩，报错指向组件而不是缺失的 stub。已统一进 setup。
4. **前端 flaky test 定位**：`findBy*` 默认等 1000ms，而测试运行时 Rust 在编译，重负载下偶尔超时。已在 setup 里提到 3000ms、`testTimeout` 10000ms。这是「只在 verify 里红、单独跑就绿」那类最难被认真对待的失败。

**验证**：`verify` 全绿（37 路径 / 45 操作），前端 **193 项**（26 文件，新增 collapse 4 项）、后端 419 项。真机：源页 1100px、抽屉 6 分类、公益 Key 17、抽屉 12 项 + 展开。

**剩余**：概览页仍不自动轮询；`charity` 与 `official` 的可用性差异只写在分组提示里，尚未在源卡片上标注。

---

## 2026-11-19

### 补齐三态矩阵：又找出 3 处问题，其中 1 处是我自己的实现缺陷

按上一轮遗留项，把协议实现、访问密钥、请求记录三页补上深/浅/窄三态。协议与密钥两页在三态下都正常（零横向溢出、主题确实切换、浅色可读）。请求记录页和两个新发现的问题需要修。

| # | 发现 | 性质 | 处理 |
|---|---|---|---|
| 1 | 窄屏请求记录页 **21677px**：200 条记录每行变一张卡片 | **真实缺陷** | 桌面 60 / 窄屏 20 条 + 展开按钮，降到 7973px |
| 2 | 改完才发现分页上限**不随窗口变化生效**：`isNarrow()` 在渲染时读一次，旋转手机后仍用桌面端上限 | **我自己的实现缺陷** | 新增 `useMediaQuery` / `useNarrowLayout` hook，监听 `change` 事件 |
| 3 | 协议实现页窄屏 6790px | **不是缺陷** | 12 张卡片在手机单列本就需要这个高度，且已有展开上限 |

**第 2 条值得记下来**：我第一版用 `matchMedia().matches` 在渲染函数里直接读，测试全过、截图也对，因为截图是重新加载页面后的状态。真机模拟“不刷新直接改窗口”时才暴露——行数仍是 57。这类缺陷截图和单测都抓不到，只有把“尺寸在会话中途变化”当成一个场景去验才会露出来。

**新增测试**：`useMediaQuery.test.tsx` 5 项（初始值、尺寸变化后跟随、卸载时移除监听、环境不支持时不崩、断点常量一致）、`activityPaging.test.tsx` 3 项（首页有界、条数少时无按钮、改筛选后重新收起）。

**验证**：`verify` 全绿，前端 **188 项**（25 个文件），后端 418 项。真机：桌面 57 行 → 不刷新直接切到 390px → 变成 20 行、高度 21677 → 7973，“再显示 37 个”出现在页脚。

**剩余**：概览页仍不自动轮询（与既有的“请求记录不自动刷新”约定一致，要改需先定语义）。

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

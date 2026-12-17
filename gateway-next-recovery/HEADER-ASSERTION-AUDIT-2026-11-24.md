# 六平台必需请求头审计（2026-11-24）

> 只读调研：qwen / mimo / glm / accio / coze / devin。以 aigw2 适配器为当前协议事实源，_refs 为一手逆向来源；两者不一致时明确指出。

---

只读调研完成，未修改任何文件。

## 0. 现有六平台集成测试/脚本断言在哪里

`gateway-next-recovery` 中六平台每个都有一份 Node 集成脚本；Rust 侧没有六平台端到端请求头测试，只有各 `adapters/*.rs` 内的单元测试，且这些单元测试基本只测 body 编解码/读流，不测实际 header。

- Qwen：`/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/scripts/qwen-adapter-integration.mjs:30` 仅采集 `authorization`；断言在 `:107-129`。注意 header 采集完全没有其他字段；`:84` 的错误提示仍写着 OrcaTerm，但不太可能是 bug。
- MiMo：`.../scripts/mimo-adapter-integration.mjs:29` 同样只采集 `authorization`；断言在 `:106-127`，:`83` 也有 OrcaTerm 文案。
- GLM：`.../scripts/glm-adapter-integration.mjs:35-42` 采集 `cookie/x-sign/x-nonce/x-timestamp`；断言在 `:126-157`。脚本注释 `:5` 仍称“cookie credential”，但当前实现是 bearer，见下文。
- Accio：`.../scripts/accio-adapter-integration.mjs:26` 仅采集 `authorization`；断言在 `:99-115`。
- Coze：`.../scripts/coze-adapter-integration.mjs:28-32` 仅采集 `authorization`；断言在 `:122-143`。
- Devin：`.../scripts/devin-adapter-integration.mjs:39` 仅在 start 请求采集 `authorization`；轮询请求 `:42-44` 完全未采集 header；断言在 `:118-141`。

Rust 单元测试位置：
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/qwen.rs:295`
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/mimo.rs:208`
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/glm.rs:311`
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/accio.rs:199`
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/coze.rs:243`
- `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/devin.rs:184`

这些测试中没有任何一个直接调用 `headers()` 并断言完整请求头。

## 1. 权威请求头清单

我把 `aigw2/crates/aigw-relay/src` 视为当前协议事实源，`_refs` 视为一手逆向来源。两者不一致时会在下文指出。

### Qwen（web-qwen）

权威实现：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/qwen.rs:110-138`；一手来源：`/c/Users/liang.zhao/Downloads/网关项目/_refs/xiaoY233-Chat2API/src/main/proxy/adapters/qwen-ai.ts:15-32, 98-107, 345-349`。

| Header | 权威值/规则 |
|---|---|
| `Accept` | `application/json`（`qwen.rs:113`；`qwen-ai.ts:16`） |
| `Accept-Language` | `zh-CN,zh;q=0.9`（`:114`；ts `:17`） |
| `Content-Type` | `application/json`（`:115`；ts `:18`） |
| `source` | `web`（`:116`；ts `:19`） |
| `User-Agent` | `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36`（`:22-23,117`；ts `:20`） |
| `sec-ch-ua` | `"Not:A-Brand";v="99", "Google Chrome";v="145", "Chromium";v="145"`（`:118`；ts `:21`） |
| `sec-ch-ua-mobile` | `?0`（`:119`；ts `:22`） |
| `sec-ch-ua-platform` | `"macOS"`（`:120`；ts `:23`） |
| `Sec-Fetch-Dest` | `empty`（`:121`；ts `:24`） |
| `Sec-Fetch-Mode` | `cors`（`:122`；ts `:25`） |
| `Sec-Fetch-Site` | `same-origin`（`:123`；ts `:26`） |
| `bx-v` | `2.5.36`（`:25,124`；ts `:27`） |
| `Version` | `0.2.7`（`:24,125`；ts `:31`） |
| `Timezone` | `Mon Feb 23 2026 22:06:02 GMT+0800`（`:126`；ts `:30`） |
| `Origin` | `https://chat.qwen.ai`（`:127`；ts `:32`） |
| `X-Request-Id` | 每请求 UUID-like（`:28-38,128`；ts `:102`） |
| `Authorization` | `Bearer <token>`（`:129`；ts `:101`） |
| `Cookie` | 完整登录 Cookie，非空才发（`:131-132`） |
| `Referer` | chat 请求为 `https://chat.qwen.ai/c/<chat_id>`（`:134-137`；ts `:105-107`） |
| `x-accel-buffering` | 仅 chat 请求加 `no`（`:298-300`；ts `:345-349`） |

`_refs` 额外写了 `bx-umidtoken`、`bx-ua`（`qwen-ai.ts:28-29`），但 aigw2 当前权威 adapter 明确没有它们；不建议把它们加入 gateway-next-recovery 的断言，否则会把当前事实源判错。

### MiMo

权威实现：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/mimo.rs:97-113`；一手来源：`/c/Users/liang.zhao/Downloads/网关项目/_refs/xiaoY233-Chat2API/src/main/proxy/adapters/mimo.ts:343-361`。

| Header | 权威值/规则 |
|---|---|
| `Content-Type` | `application/json`（aigw `mimo.rs:99`；ts `:345`） |
| `Accept` | `*/*`（`:100`；ts `:350`） |
| `Accept-Language` | `zh-CN,zh;q=0.9,en;q=0.8`（`:101`；ts `:352`） |
| `Origin` | `https://aistudio.xiaomimimo.com`（`:20,102`；ts `:347`） |
| `Referer` | `https://aistudio.xiaomimimo.com/`（`:103`；ts `:348`） |
| `X-Timezone` | `Asia/Shanghai`（`:104`；ts `:349`） |
| `User-Agent` | `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36`（`:21-22,105`） |
| `Cookie` | `serviceToken=<...>; userId=<...>; xiaomichatbot_ph=<...>`（`:106-112`；ts `:346`） |

`_refs` 还包含 `Accept-Encoding/Cache-Control/Pragma/Sec-Ch-Ua/Sec-Fetch-*`（`mimo.ts:351-360`），aigw2 当前清单未采用。

### GLM

权威 chat 请求：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/glm.rs:214-224`；token 刷新请求：`:167-172`；一手客户端头：`/c/Users/liang.zhao/Downloads/网关项目/_refs/Sark1tama-glm2api/src/glm2api/glm/client.py:554-570`；浏览器身份头：`/c/Users/liang.zhao/Downloads/网关项目/_refs/Sark1tama-glm2api/src/glm2api/glm/auth.py:78-103`。

| Header | 权威值/规则 |
|---|---|
| `Authorization` | chat：`Bearer <access_token>`（aigw `:217`；client.py `:562`）；刷新：`Bearer <refresh_token>`（aigw `:169`） |
| `Content-Type` | `application/json`（aigw `:218`；auth.py `:85`；刷新 `:170`） |
| `Accept` | `text/event-stream`（aigw `:219`；auth.py `:80` 对 stream 请求） |
| `User-Agent` | Chrome/131 Windows UA（aigw `:23-24,220`；auth.py `:95`） |
| `X-Nonce` | 每请求 nonce（aigw `:221`；client.py `:564`） |
| `X-Sign` | MD5 签名（aigw `:222`；client.py `:566`） |
| `X-Timestamp` | 带规则时间戳（aigw `:223`；client.py `:567`） |
| `X-Device-Id` | 每请求随机 hex（client.py `:563`） |
| `X-Request-Id` | 每请求随机 hex（client.py `:565`） |
| `X-App-Fr` | `default`（auth.py `:96`） |
| `X-App-Platform` | `pc`（auth.py `:97`） |
| `X-App-Version` | `0.0.1`（auth.py `:98`） |
| `X-Lang` | `zh`（auth.py `:101`） |

`_refs` 还有 `Accept-Language/App-Name/Cache-Control/Origin/Pragma/Priority/Sec-Ch-Ua/Sec-Fetch-*/X-Device-Brand/X-Device-Model/X-Forwarded-For`（auth.py `:80-102`），aigw2 当前 chat adapter 未采用；不建议纳入当前断言。`Referer` 在一手客户端是可选参数（client.py `:569-570`），不是固定必填值。

重要：当前 GLM 凭据是 bearer token，不是 cookie。`/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins/web-glm/plugin.toml:74-85` 已明确写 `auth_placement = "bearer"` 并解释 cookie 会被拒绝。

### Accio

权威实现：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/accio.rs:101-111, 232-245`；一手来源：`/c/Users/liang.zhao/Downloads/网关项目/_refs/Agent2API/desktop-tauri/src-tauri/server/src/server/core/providers/accio/chat.rs:106-128`。

| Header | 权威值/规则 |
|---|---|
| `Content-Type` | `application/json`（aigw `:241`；chat.rs `:107`） |
| `Accept` | `text/event-stream`（aigw `:110`；chat.rs `:108`） |
| `x-app-version` | `0.32.6`（aigw `:34,107`；chat.rs `:111-117`） |
| `x-package-region` | `CN`/`GLOBAL`，当前非 cn profile 为 `GLOBAL`（aigw `:102-108`；chat.rs `:118`） |
| `version` | `0.32.6`（aigw `:109`；chat.rs `:128`） |
| `x-language` | 一手来源要求（chat.rs `:109`），aigw2 当前未实现 |
| `appKey` | 一手注释称必带（chat.rs `:119-122`），aigw2 当前未实现 |
| `utdid` | 设备 ID，存在 device_id 时发（chat.rs `:124-127`），aigw2 当前未实现 |

另有 `sg_k` 查询参数，不是 header：`aigw2/.../accio.rs:238`。

### Coze

权威实现：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/coze.rs:135-140`。`_refs` 没有对应协议实现文件，`provider.toml` 也明确开放平台 v3 通道使用 PAT bearer：`/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/providers/apk-coze/provider.toml:11-17`。

| Header | 权威值/规则 |
|---|---|
| `Authorization` | `Bearer <PAT>[:<user_id>]`（`coze.rs:137`） |
| `Content-Type` | `application/json`（`:138`） |
| `Accept` | `text/event-stream`（`:139`） |
| `User-Agent` | `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36`（`:34,140`） |

### Devin

权威实现：`/c/Users/liang.zhao/Downloads/网关项目/aigw2/crates/aigw-relay/src/devin.rs:8-13, 30-31, 117-131`。`_refs` 没有对应协议实现，凭据字段 `org_id` 可从 legacy Devin 认证记录得到印证：`/c/Users/liang.zhao/Downloads/网关项目/legacy/cliproxy-src/internal/auth/devin/devin_auth.go:39,153,179`。

| Header | 权威值/规则 |
|---|---|
| `Authorization` | `Bearer <token>`，start 与 poll 都发（aigw `:119`；协议说明 `:8-13`） |
| `Content-Type` | `application/json`（`:120`） |
| `Accept` | `application/json`（`:121`） |
| `User-Agent` | `aigw-panel/1.0`（`:31,122`） |
| `X-Org-Id` | JSON 凭据含 `org_id/orgId/organization_id` 时发送（`:96,124-125`） |

## 2. recovery adapter 实现对照

结论：六个平台的核心凭据大多已实现；测试断言普遍只覆盖“凭据是否到位”，未覆盖浏览器身份头/普通协议头。

### Qwen

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/qwen.rs:105-146`。

- 已实现：`Accept/Accept-Language/Content-Type/source/User-Agent/sec-ch-ua*/Sec-Fetch-*/bx-v/Version/Timezone/Origin/X-Request-Id/Authorization/Cookie`，见 `:118-144`。数值与 aigw2 清单一致。
- 未实现：`Referer: https://chat.qwen.ai/c/<chat_id>`；aigw2 在 `:134-137` 明确添加，recovery 的 `headers()` 即使有 `X-Chat-Id` 也不加 Referer。
- 未实现：`x-accel-buffering: no`；aigw2 仅在 chat 请求添加（`:298-300`）。
- 实现差异：`X-Request-Id` recovery 是 32 位 hex（`:140`），权威是 UUID-like（aigw `:28-38,128`）。建议断言“非空”而不是固定格式；如果要求严格对齐，应修改实现而不是把错误格式写进测试。
- 现有断言：`qwen-adapter-integration.mjs:30` 只保存 `authorization`，实际上连这个字段也没有断言；body/cookie 断言在 `:112-116`。属于“没有请求头断言”，不是弱断言。

### MiMo

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/mimo.rs:61-77`。

- 已实现 adapter meta 头：`Content-Type/Accept/Accept-Language/Origin/Referer/X-Timezone/User-Agent`，见 `:65-76`。
- Cookie 已实现：`plugin.toml:71` 的 `auth_placement = "cookie"` 使宿主在 `lib.rs:2601-2644` 注入 `Cookie`；准备请求也使用同一凭据（`lib.rs:2265-2271`）。
- 按 aigw2 当前清单无缺失必填头。
- 现有断言：`mimo-adapter-integration.mjs:29` 采集 `authorization`，但 MiMo 根本不用 bearer，从未断言。`:109` 只断言 URL 中的 `xiaomichatbot_ph`，完全没有 Cookie/base header 断言。

### GLM

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/glm.rs:143-179`。

- 已实现：`Accept/User-Agent/X-Sign/X-Nonce/X-Timestamp/X-Device-Id/X-Request-Id/X-App-Fr/X-App-Platform/X-App-Version/X-Lang`，见 `:166-179`。
- 已通过宿主实现：`Authorization: Bearer <token>`，由 `plugin.toml:85` + `lib.rs:2601-2608` 注入；GLM ॉडAPTER 自身不重复写 Authorization 是正确设计。
- 按 aigw2 当前清单无缺失头；`Content-Type` 由 `outbound.json(&body)` 在 `lib.rs:432` 注入。
- 现有断言问题最严重：`glm-adapter-integration.mjs:138` 断言 `seen.cookie === cookie`，但当前 `plugin.toml:85` 是 bearer；脚本 `:35-42` 甚至没有采集 `authorization`。这不是“只检查 Authorization”，而是断言了错误的凭据头。签名头在 `:139-144` 已检查，但 `X-Device-Id/X-Request-Id/X-App-Fr/X-App-Platform/X-App-Version/X-Lang/Accept/User-Agent/Content-Type` 全未检查。`adapters/glm.rs:153-157` 的注释明确说缺 `X-Device-Id/X-Request-Id` 会返回 `40001`，因此这两个必须锁住。

### Accio

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/accio.rs:116-127`。

- 已实现 aigw2 当前清单：`Accept/x-app-version/x-package-region/version`；`Content-Type` 由 `lib.rs:432` 注入。
- 按 `_refs/Agent2API/.../accio/chat.rs:107-128` 还缺：`x-language`、`appKey`、`utdid`（可选设备指纹）。`appKey` 的一手注释 `:119-122` 明确说缺失会返回“版本不支持”的 HTTP 200 文本，这是高风险缺口。
- 现有断言：`accio-adapter-integration.mjs:102-103` 只检查 token 在 body、Authorization 不存在；四个实际已实现的 header 一个都没断言。

### Coze

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/coze.rs:102-110`。

- 已实现：`Content-Type/Accept/User-Agent`；`Authorization` 由 `plugin.toml:70` 的 bearer 注入。
- 按 aigw2 当前清单无缺失头。
- 现有断言：`coze-adapter-integration.mjs:126` 只断言 `Authorization`，`:124-125` 断言 body。这正是用户举例的“只检查 Authorization 不检查其他必填头”。

### Devin

实现位于 `/c/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/crates/gateway-relay/src/adapters/devin.rs:94-109`。

- 已实现：`Content-Type/Accept/User-Agent/x-org-id`；`Authorization` 由 `plugin.toml:64` 的 bearer 注入，并应用于 start/poll（`lib.rs:534-545, 570-580`）。
- 按 aigw2 当前清单无缺失头。
- 现有断言：`devin-adapter-integration.mjs:119` 只断言 start 请求的 Authorization；poll 请求 `:42-44` 完全没记录 header，因此无法锁住“每次轮询也必须带 Authorization/User-Agent/Accept”。`x-org-id` 也没有测试。

## 3. 应补的精确断言清单与放置位置

建议全部放在现有六个 `.mjs` 集成脚本中，而不是 Rust 单测：脚本能验证宿主凭据注入、manifest profile 和 adapter header 的合并结果；Rust 单测只看 adapter 内部函数。

先在六个 mock 的 `seen` 采集处把 `headers: req.headers` 或 `header(name)` 保存下来。下列断言名均使用 Node 小写 header 名。

### Qwen — `scripts/qwen-adapter-integration.mjs`

采集点：`:30`；已有断言块：`:107-129`。

在 `:116` 后补，至少覆盖两个请求：准备请求 `seen[0]` 和 chat 请求 `seen[1]`，并特别确认 chat 请求有 Referer。

```js
for (const hit of seen) {
  assert.equal(hit.headers.accept, 'application/json');
  assert.equal(hit.headers['accept-language'], 'zh-CN,zh;q=0.9');
  assert.equal(hit.headers['content-type'], 'application/json');
  assert.equal(hit.headers.source, 'web');
  assert.equal(hit.headers['user-agent'], 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36');
  assert.equal(hit.headers['sec-ch-ua'], '"Not:A-Brand";v="99", "Google Chrome";v="145", "Chromium";v="145"');
  assert.equal(hit.headers['sec-ch-ua-mobile'], '?0');
  assert.equal(hit.headers['sec-ch-ua-platform'], '"macOS"');
  assert.equal(hit.headers['sec-fetch-dest'], 'empty');
  assert.equal(hit.headers['sec-fetch-mode'], 'cors');
  assert.equal(hit.headers['sec-fetch-site'], 'same-origin');
  assert.equal(hit.headers['bx-v'], '2.5.36');
  assert.equal(hit.headers.version, '0.2.7');
  assert.equal(hit.headers.timezone, 'Mon Feb 23 2026 22:06:02 GMT+0800');
  assert.equal(hit.headers.origin, 'https://chat.qwen.ai');
  assert.ok(hit.headers['x-request-id'], JSON.stringify(hit.headers));
  assert.equal(hit.headers.authorization, `Bearer ${TOKEN_VALUE}`);
  assert.equal(hit.headers.cookie, COOKIES);
}
assert.equal(seen[0].headers.referer, undefined);
assert.equal(seen[1].headers.referer, `https://chat.qwen.ai/c/${CHAT_ID}`);
assert.equal(seen[1].headers['x-accel-buffering'], 'no');
```

注意：`x-accel-buffering` 和 chat `Referer` 当前 recovery 实现没有，补这些断言会先红；这是“锁住权威清单”的正确结果。

### MiMo — `scripts/mimo-adapter-integration.mjs`

采集点：`:29`；已有断言块：`:106-119`。在 `:114` 后补：

```js
for (const hit of seen) {
  assert.equal(hit.headers['content-type'], 'application/json');
  assert.equal(hit.headers.accept, '*/*');
  assert.equal(hit.headers['accept-language'], 'zh-CN,zh;q=0.9,en;q=0.8');
  assert.equal(hit.headers.origin, 'https://aistudio.xiaomimimo.com');
  assert.equal(hit.headers.referer, 'https://aistudio.xiaomimimo.com/');
  assert.equal(hit.headers['x-timezone'], 'Asia/Shanghai');
  assert.equal(hit.headers['user-agent'], 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36');
  assert.equal(hit.headers.cookie, TOKEN); // TOKEN 就是完整三段 Cookie
}
```

### GLM — `scripts/glm-adapter-integration.mjs`

采集点：`:35-42`；已有断言块：`:137-145`。

第一步修正错误断言：把 `:37` 的 `cookie: req.headers.cookie ?? null` 改为 `authorization: req.headers.authorization ?? null`；把 `:138` 改为 `assert.equal(seen.authorization, \`Bearer ${cookie}\`)`，因为脚本当前 source secret 就是 cookie 字符串，而 profile 是 bearer。或者更干净：把 `:104-107` 的 secret 改成纯 token，例如 `TOKEN_VALUE`，并断言 `Bearer ${TOKEN_VALUE}`。

第二步在 `:139` 后补：

```js
assert.equal(seen.headers['content-type'], 'application/json');
assert.equal(seen.headers.accept, 'text/event-stream');
assert.equal(seen.headers['user-agent'], 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36');
assert.match(seen.headers['x-device-id'] ?? '', /^[0-9a-f]{32}$/);
assert.ok(seen.headers['x-request-id'], JSON.stringify(seen.headers));
assert.equal(seen.headers['x-app-fr'], 'default');
assert.equal(seen.headers['x-app-platform'], 'pc');
assert.equal(seen.headers['x-app-version'], '0.0.1');
assert.equal(seen.headers['x-lang'], 'zh');
```

`X-Device-Id/X-Request-Id` 必须断言：`adapters/glm.rs:153-157` 已记录缺两者会得到 `40001`。

### Accio — `scripts/accio-adapter-integration.mjs`

采集点：`:26`；已有断言块：`:99-109`。在 `:103` 后补：

```js
assert.equal(seen.headers['content-type'], 'application/json');
assert.equal(seen.headers.accept, 'text/event-stream');
assert.equal(seen.headers['x-app-version'], '0.32.6');
assert.equal(seen.headers['x-package-region'], 'GLOBAL');
assert.equal(seen.headers.version, '0.32.6');
// 以下三项来自 _refs 一手客户端；当前实现未发，先补断言会暴露缺口：
assert.equal(seen.headers['x-language'], 'zh-CN'); // 以 endpoints::ACCEPT_LANGUAGE 实际值为准
assert.ok(seen.headers.appkey, JSON.stringify(seen.headers));
assert.ok(seen.headers.utdid, JSON.stringify(seen.headers));
```

`x-language` 的精确值来自 `_refs/.../accio/endpoints.rs` 的 `ACCEPT_LANGUAGE`，最终文本中我只确认了 `chat.rs:109` 引用它；落断言前应从该文件取到常量实际值再固定，不应猜。`appKey/utdid` 同理：`chat.rs:122,126` 引用了 `endpoints::app_key()` 和 account device id，精确值依赖配置，所以断言“存在/非空”比固定字面值稳妥。

### Coze — `scripts/coze-adapter-integration.mjs`

采集点：`:28-32`；已有断言块：`:122-128`。在 `:126` 后补：

```js
assert.equal(seen.headers['content-type'], 'application/json');
assert.equal(seen.headers.accept, 'text/event-stream');
assert.equal(seen.headers['user-agent'], 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36');
```

这正好补齐“只检查 Authorization”的缺口。

### Devin — `scripts/devin-adapter-integration.mjs`

采集点：`:39` 和 `:42-44`；已有断言块：`:118-126`。

先把 `:39` 改为 `seen.start = { auth: ..., headers: req.headers, body: ... }`；轮询分支 `:43-44` 增加 `seen.pollHeaders = []` 并每次 push `req.headers`。

在 `:119` 后补：

```js
for (const hit of [seen.start]) {
  assert.equal(hit.headers['content-type'], 'application/json');
  assert.equal(hit.headers.accept, 'application/json');
  assert.equal(hit.headers['user-agent'], 'aigw-panel/1.0');
}
for (const headers of seen.pollHeaders) {
  assert.equal(headers.authorization, `Bearer ${TOKEN}`);
  assert.equal(headers.accept, 'application/json');
  assert.equal(headers['user-agent'], 'aigw-panel/1.0');
}
```

`X-Org-Id` 需要单独用例：当前脚本 secret 是纯 token（`:13` 附近），没有 org。把 secret 改成 JSON（例如 `{"token":"...","org_id":"org-1"}`）后，在 start 与 poll 都断言：

```js
assert.equal(seen.start.headers['x-org-id'], 'org-1');
assert.ok(seen.pollHeaders.every(h => h['x-org-id'] === 'org-1'));
```

不过 recovery 的 `credential_field` 只接受 JSON（`adapters/devin.rs:22-33`），而 aigw2 还接受纯 token/cookie（aigw `devin.rs:90-105`）；两者有实现差异，组织场景必须走 JSON 凭据。

## 4. 优先级建议

1. 先修 GLM 脚本的错误断言：当前请求头是 bearer，不是 cookie。
2. 再补 Coze/Devin 的“Authorization 之外”断言，实现已具备，改动最小。
3. Qwen 补 `Referer` 与 `x-accel-buffering`，会暴露两个真实实现缺口。
4. Accio 补 `_refs` 要求的 `x-language/appKey/utdid`；其中 `appKey` 缺失风险最高。
5. 可选：把上述六份断言同步加一组 Rust 纯函数测试（位置见第 0 节），但不要替代 `.mjs` 端到端断言，因为凭据注入和 profile 选择只在端到端路径可见。
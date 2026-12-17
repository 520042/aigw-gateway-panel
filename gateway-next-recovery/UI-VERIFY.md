# 验收方法 · UI-VERIFY

> **这份文件解决的问题**：我反复犯同一类错误——只断言"元素在 DOM 里"就宣称改好了，而真正的问题是它在屏幕外、被遮住、或根本没渲染。
>
> 后续**每一次 UI 整改之后**，按本文件第 3 节的清单逐条执行，不许跳。清单之外的新入口，先补进清单再测。

---

## 1. 三条铁律（每一条都来自一次真实误判）

### 1.1 「存在」不等于「可见」

登录面板的 `present: true` 骗过了所有测试：它是内联 `panel`，渲染在页面 `top: 3037` 处，屏幕只有 844 高。用户点"登录"屏幕上什么都没发生。

**因此每次都要量 `getBoundingClientRect()`，判断 `top >= 0 && bottom <= innerHeight`**，而不是查 `querySelector` 是否为 null。

### 1.2 「没报重叠」不等于「没有重叠」

我的第一版重叠探测只比较**不同元素的矩形**，漏掉了两种真实情况：

| 漏掉的情况 | 为什么 | 怎么补 |
|---|---|---|
| 同一容器的两个子元素相交 | 探测只看跨元素 | 逐容器比较**直接子元素**之间 |
| 一个元素被另一个**覆盖**（z-index / sticky） | 矩形本身不重叠也可能被盖住 | 用 `elementFromPoint(中心)` 判断命中的是不是它自己 |

### 1.3 测量口径错了会造出假缺陷

两次触发：

- 把页面 + **半透明抽屉**一起扫，报出 11 处"重叠"——全是抽屉后面被压暗的页面文字
- `controlsOutside: 8` 看着像遮挡——那是**滚动容器内的控件超出视口**，就是滚动本身

**因此每次测量前先问：我这个扫描范围/判据，真的在测我想测的东西吗？**

---

## 2. 环境与方法

### 2.1 视口

| 场景 | 尺寸 | deviceScaleFactor | 备注 |
|---|---|---|---|
| 桌面 | 1440×900 | 1 | 基准 |
| 手机 | 390×844 | 2 | 断点 `max-width: 760px` 生效区 |
| 窄屏临界 | 761×900 | 1 | 检查断点两侧行为 |

**必须每次重新设置 `Emulation.setDeviceMetricsOverride`**：`Page.navigate` 会清除覆盖，实测 `window.innerWidth` 会从 390 变回 1407，导致所有手机检查在桌面布局上跑而毫无察觉。

### 2.2 登录与重置

```js
sessionStorage.setItem('gateway.console.admin', '<token>');   // 注意是 sessionStorage
localStorage.setItem('gateway.console.theme', 'dark');        // 注意键名是 gateway.console.theme
localStorage.removeItem('gateway.console.sources-groups');    // 折叠状态，测折叠要清
```

**`gateway.theme` 不是正确键名**（我曾用它，导致"浅色截图"实际全是深色）。

### 2.3 截图

```js
// 视口截图（推荐：短页面）
Page.captureScreenshot { format: 'png' }

// 元素放大截图：必须用**文档坐标** + captureBeyondViewport
const r = el.getBoundingClientRect();
clip = { x: r.left + scrollX, y: r.top + scrollY, width: r.width, height: r.height }
```

**两个坑**：
- 用视口坐标 + `captureBeyondViewport` → 截到空白
- `deviceScaleFactor: 2` 时 JPEG 压缩会让相邻文字看着像粘连，**先放大到 2x 再判断**，别在 1x 缩略图上判重叠

### 2.4 判定函数

```js
// 越界：元素超出视口且不在滚动容器里
for (const el of root.querySelectorAll('*')) {
  const r = el.getBoundingClientRect();
  if (r.right > vw + 1 || r.left < -1) {
    let p = el.parentElement, scrollable = false;
    while (p && p !== root.parentElement) {
      const o = getComputedStyle(p).overflowX;
      if (o === 'auto' || o === 'scroll') { scrollable = true; break; }
      p = p.parentElement;
    }
    if (!scrollable) report(el);
  }
}

// 覆盖：中心点命中的是不是自己
const r = el.getBoundingClientRect();
const hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
if (hit && hit !== el && !el.contains(hit)) report('covered', el);

// 同容器子元素相交
const kids = [...container.children];
for (i, j) if (intersect(kids[i], kids[j])) report('sibling overlap');
```

---

## 3. 必测清单（每次 UI 整改后逐条走）

### 3.1 页面 × 状态

| 页面 | 必测状态 | 截图数 |
|---|---|---|
| 概览 | 顶部 / 中部 / 底部 | 3 |
| 接入连接 | 空态 / 连接卡展开模型 / 登录抽屉 / 退役摘要 / 新建表单 | 5 |
| 插件 | 已安装 / 发现 / 安装与更新 / 卡内登录 / 详情抽屉 | 5 |
| 模型与分组 | 折叠 / 每个连接各自展开 / 新建与删除自定义组 / 分配目标选择 / 全展开 | 4+ |
| 访问密钥 | 列表 / 一次性密钥弹窗 | 2 |
| 请求记录 | 列表 / 详情弹窗 | 2 |

### 3.2 弹层（**每个都要单独测，不许只测一个**）

| 弹层 | 组件 | 触发路径 |
|---|---|---|
| 连接表单 | Providers 页内表单 | 接入连接 → 新建连接 |
| 登录抽屉 | `LoginDrawer` | 连接卡 → 登录方法 |
| 包登录抽屉 | `PackageLoginDrawer` | 插件卡 → 登录 |
| 一次性密钥弹窗 | `SecretDialog` | 访问密钥 → 创建 |
| 请求详情弹窗 | `RequestDetails` | 请求记录 → 详情 |

**每个弹层都要验**：`aria-modal`、背景滚动锁定、Escape 关闭、内容在屏内、内部滚动到底部（`scrollTop = 99999`）后无遮挡。

### 3.3 折叠与细节

- 每处 `Collapse`（分组、插件详情、连接模型）
- 每处 `<details>`（退役摘要、插件高级信息）
- 长列表的分页按钮（「再显示 N 个」）

### 3.4 数据状态

- 空态（无连接、无插件、无密钥、无记录、空分组）
- 单条 / 多条
- 超长文本（模型名 40+ 字符、URL、错误码）
- 查询失败（后端停掉或改 mock）

---

## 4. 记录要求

每次整改后，在 `CHANGELOG.md` 写清：

1. **测了哪些入口/状态**（用第 3 节编号）
2. **每个状态的结果**（通过 / 发现什么）
3. **截图目录**（`.local/<批次>/`）
4. **发现但未修的问题**，标为遗留，不许写成"已修复"

**不许出现**："应该没问题"、"看起来正常"（没量过就不许说）、"测试通过"（哪个测试、几条）。

---

## 5. 已知的测量陷阱（持续补充）

| 陷阱 | 现象 | 正确做法 |
|---|---|---|
| `Page.navigate` 清除视口覆盖 | `innerWidth` 变回 1407，手机检查跑在桌面布局上 | 每次操作后重设 `setDeviceMetricsOverride` |
| 截图 clip 用视口坐标 | 截出全黑或错位 | 用文档坐标 `+= scrollX/Y` |
| 1x 截图判断重叠 | JPEG 压缩让相邻行看似粘连 | 放大到 2x 再看，或量坐标 |
| 扫描含半透明遮罩的页面 | 报出大量"重叠"，实为背景文字 | 有弹层时只扫弹层内部 |
| 把"滚出视口"当遮挡 | `controlsOutside` 虚高 | 判断"被覆盖"用 `elementFromPoint` |
| sticky 元素压内容 | 负边距 + `scroll-padding` 都无法修 | sticky 在流中占位，内容会从下面穿过；要么不用 sticky，要么给内容留出等高空间 |
| 测试文件并行共享状态 | 单独跑必过、`verify` 里偶发超时 | `fileParallelism: false` |
| 用 `innerWidth` 当溢出基准 | 注入缺陷后基准被撑大，探测报 0 | 用 `documentElement.clientWidth` |
| 探针没验过就信它 | 空页面/登录页也报 PASS | 注入已知缺陷，证明能抓到 |
| 只扫页面不扫弹层 | 抽屉里的宽度/遮挡缺陷完全漏掉 | 抽屉逐个打开后单独扫 |
| column flex 里用 `align-items: start` | 子元素按内容收缩而非铺满（列表只有 59% 宽） | 用默认 `stretch` |
| column flex 里给滚动条 `width: 0` | 变成 `flex-basis: 0`，元素被推到容器末尾 | 用 `min-width: 0` + `max-width: 100%` |
| `Runtime.evaluate` 返回 DOM 节点 | 报 "object reference chain is too long" | 表达式末尾加 `; null` |
| 设了 `flex: 1` 但没设 `overflow` | 子元素不滚动而是**溢出画在下面那个元素上**，还抢走它的点击（`.catalogue-more` 压住自定义行 15px，Playwright 报 "intercepts pointer events"） | 滚动区必须同时有 `min-height: 0` + `overflow-y: auto`；用 `scrollTop` 能否改变来确认它真的能滚 |
| 对滚动容器外的元素做命中测试 | 矩形中心落在裁剪区外，报"被下方元素遮挡"——纯假阳性 | 只测可视部分的中心：取元素与所有裁剪祖先的交集，交不出 4px 就跳过 |
| `flex: 1 1 auto` 用在内容区 | 短内容把空白撑满整屏（4 项分类下自定义行被钉在底部，中间空 400px） | 用 `flex: 0 1 auto`：内容要多少给多少，不够时才收缩滚动 |
| `cd` 不跨 Bash 调用保留 | `build.ps1` 报"找不到文件"，`REAL_EXIT=127` | 每条命令都 `cd` 到仓库根，或全程用绝对路径 |
| 把 `findBy*` 的 1s 默认超时当结论 | 与编译并行时偶发失败、单跑必过，机器负载决定成败 | 断言与"快慢"无关时显式放宽 `{ timeout: 5000 }`，别让它冒充 flake |
| 同一 `aria-label` 出现在两处 | Playwright 的 `fill` / 原生 setter 会命中文档里第一个匹配，可能正是被模态遮住的页面级输入框，于是"搜索没反应"——实际是驱动错了元素 | 给每个输入框唯一 `data-testid`；同名 `aria-label` 本身也是读屏缺陷 |
| 用翻译过的 `aria-label` 定位按钮 | 审计脚本找关闭按钮用了 `aria-label`，而它是 `关闭`/`Close` —— 一条都没匹配到，抽屉永远关不掉，后续步骤全报 "did not open"，看着像 UI 坏了 | 交互元素要自带 `data-testid`；`aria-label` 是给人和读屏用的，会随语言变 |
| 用 `:last-of-type` 选"最后一个按钮" | `.drawer-tools` 里语言 `<select>` 之后的主题按钮才是最后一个 `<button>`，选中的不是关闭按钮 | 别靠结构猜，加稳定的 testid |
| 审计步骤依赖上一步的界面状态 | 清理逻辑生效后，靠"抽屉还开着"的步骤立刻变成 "did not open"——失败在前置条件 | 每个步骤自己打开它需要的界面 |
| 新增抽屉没加进探针的扫描范围 | 探针仍指向旧抽屉，扫到背后页面，报 13 条"被遮挡"，而抽屉本身画得没问题 | 新面板必须同时加进 `DRAWERS` 和 `panelSelector` 两处 |
| 只看进程数不看父子关系 | "只有 1 支 supervisor"是把父子两个 pid 数成两支 | 用 `ParentProcessId` 认出同一支；隧道占用者用 `Win32_Process.CreationDate` 找 |
| 隧道报 `host already connected` | 以为是云端会话没释放，其实本机还有个**旧 supervisor 在持有隧道** | 先列 `devbridge.exe` 的父进程，确认占用者，再决定是等还是接管；不要叠加新 supervisor |

---

## 6. 自动化工具

```bash
node scripts/ui-audit.mjs --port 18815 --token <admin token> --width 390
```

零依赖（自带最小 WebSocket 客户端，不引 npm 包）。对五个页各跑三项探测，有任何发现即以退出码 1 结束，可直接做门禁。

| 探测 | 抓什么 |
|---|---|
| `overflow` | 元素超出视口且不在滚动容器内 |
| `covered` | 控件中心被**其它元素**盖住（`elementFromPoint` 命中别人） |
| `sibling` | 同一容器内两个**在流内**的子元素相交 |

覆盖范围：五个页面各扫一遍，**外加三个抽屉**（选择抽屉、公益分类、免 Key 表单）。抽屉必须单独扫——这次的宽度缺陷就只在抽屉里出现，只扫页面会一路 PASS。

**抽屉步骤打不开是失败，不是跳过。** 探测到不了的地方等于没测。

### 6.1 这个工具本身必须被验证

第一版跑出 `PASS`，但它其实什么都没测：

1. 页面停在登录界面（`document 844px`），探测扫的是空壳；
2. 修好加载后仍报 0，因为 `overflow` 用了 `window.innerWidth` 当基准——**注入 900px 元素会把 `innerWidth` 从 390 撑到 932，基准跟着缺陷跑**，于是 931 < 932 判定为没溢出。

两处都修好后，做了**注入验证**：往干净页面塞一个 `900px` 宽的 div，探测必须报出来。

```
clean:    []
injected: [{"tag":"div","right":931}]   ← PASS
```

> **规矩**：任何"检测类"工具写完，必须构造一个已知缺陷证明它能抓到。只看到 `PASS` 不能说明工具有效，只能说明它运行过。

### 6.1b 弹层内部状态：`scripts/login-drawer-audit.mjs`

`ui-audit.mjs` 只扫五页的初始态，所以**抽屉里**的元素从来没被量过。loopback 登录提示是第一个必须在这种状态里验的东西，于是有了这个脚本：

```
node scripts/login-drawer-audit.mjs --port 18815 --token <admin token>
```

它做的事：三个视口下按操作员真实路径打开（添加源 → 客户端反代 → Trae → 登录），把 `/api/v1/subscriptions/login` 用 CDP 拦下来返回一份**后端真实会产出的** loopback 响应（不启动真实登录：那会在服务器上绑端口、注册一条没人完成的 pending 流程），然后在等待态量提示框：几何、计算样式、中心点 hit-test、与状态行/授权按钮是否重叠、文字是否被裁。

**这个工具也被注入了三种缺陷验证过**（否则 PASS 只说明它跑过）：

| 注入 | 期望 | 实测 |
|---|---|---|
| `display:none` | 报「存在但不可见」 | ✅ 同时报出 0px 高和被 `aside.drawer` 覆盖 |
| 真实元素盖在提示上（`--occlude`） | 报「被遮挡」 | ✅ `covered: true, coverTag: div` |
| `width:200vw` | 报溢出 + 文字裁剪 | ✅ `overflowsViewport: true, textClipped: true (989 > 780)` |

一次尝试性注入也顺便纠正了一个测量错误：用 `::after` 伪元素盖住时**探针没报**——伪元素不在 hit-test 链路里。所以遮挡验证必须用真实元素（`--occlude`），这条写进这里以免下次又用伪元素自我安慰。

干净运行的结果（2026-11-23）：

```
PASS phone   390x844 : hint 336x81 at 237px, callback shown, no overlap
PASS tablet  800x1000: hint 689x62 at 232px, callback shown, no overlap
PASS desktop 1440x900: hint 689x62 at 232px, callback shown, no overlap
intercepted: POST /api/v1/subscriptions/login, GET /api/v1/subscriptions/login/audit-loopback
```

第一版手机视口报「页面没加载」，查下来是测量口径问题而不是 UI 缺陷：`#sources` 是同文档 hash 跳转，不会重新加载，所以第一次导航后停在登录界面。改成先导航到无 hash 的 `/app/` 再带 hash 导航（并等待 `添加源` 真的出现）之后才通过。

### 6.1c 真实交互：`scripts/login-paste-e2e.mjs`

`login-drawer-audit.mjs` 量**布局**，从不打字。这一层的洞在于：几何全绿的窗口里，输入框可能根本没接线、提交可能没发请求、错误可能被吞掉。这个脚本补的就是交互：

```
node scripts/login-paste-e2e.mjs --port 18815 --token <admin token> --shots <dir>
```

做法与那三条铁律的关系：

- **真输入**：用 CDP `Input.insertText` + 鼠标事件，**不是**给 `.value` 赋值。赋值会绕过 React 的 onChange，一个完全没接线的输入框在测试里会显得完全正常。
- **真请求**：拦在 Fetch 层，断言控制台**实际发出**的 body 与头（含 `x-gateway-admin`），而不是断言"我点了按钮"。
- **真看**：每步截图，最后逐张三视口各一张。

这一次的产出是**三个缺陷，而且都没有被布局探针发现**：

| 缺陷 | 类型 |
|---|---|
| 粘贴被拒时界面毫无反应（错误被 set 但从不渲染） | 状态机与渲染条件不一致 |
| 轮询的 `warning` 从不显示（后端明说有，前端丢弃） | 契约字段被忽略 |
| 同一屏上「不需要输入代码」与「请粘贴回调地址」并列 | **各自合法，整体矛盾** |

> **新增的第四条铁律（来自这次的第三条缺陷）：各自合法 ≠ 整体自洽。**
> 每个元素单独量都合格，但它们说的意思互相打架。自动化只能守住可枚举的一致性（脚本里已加"同屏不得自相矛盾"的断言），**文案层面的矛盾仍然只能靠看截图**。

### 6.2 还没自动化的

| 项 | 现状 | 说明 |
|---|---|---|
| 其他弹层内部状态 | 手动 | `login-drawer-audit.mjs` 只覆盖登录抽屉；添加源/自定义/密钥等仍是手工 |
| 折叠展开态 | 手动 | 工具目前只扫初始态 |
| 截图对比 | 人工 | 界面还在改版，像素对比误报多；逐张看能发现"排得难看"这类自动化测不出的问题 |

**因此：工具跑 PASS 之后，第 3 节的清单仍要人工过一遍。**

---

## 6.3 远程访问（隧道）也要验

手机和外部访问走的是 DevBridge 隧道，它有一个不报错的失效方式：

| 现象 | 原因 |
|---|---|
| 本地 `200`、隧道 `404` | `devbridge host` 进程已退出 |
| 日志 `host already connected for this tunnel` | 上一个进程还在占用，新进程连不上；五次重连失败后**自己退出** |
| 后台启动后悄悄失效 | 没有进程看护，退出后无人发现 |

**每次改完 UI 都要单独验隧道，不能只看本地：**

```bash
curl -s -o /dev/null -w '%{http_code}
' https://<tunnel-host>/app/
curl -s -o /dev/null -w '%{http_code}
' -H "Origin: https://<tunnel-host>"   -H "x-gateway-admin: <token>" https://<tunnel-host>/api/v1/provider-connections
curl -s -o /dev/null -w '%{http_code}
' -H "Origin: https://evil.example"   -H "x-gateway-admin: <token>" https://<tunnel-host>/api/v1/provider-connections   # 必须是 403
```

第二项验的是**代理下同源判定**：隧道把 `Host` 改写成后端地址，若同源规则写错，这一项会 403 而页面看起来正常。

**跑隧道要用 supervisor 循环重启**：`scripts/tunnel-supervisor.sh`。

```bash
DEVBRIDGE_KEY=... bash scripts/tunnel-supervisor.sh apm67uku 18815
```

### 这个脚本踩过的两个坑（都会造成"隧道打不开"）

**坑一：重复启动产生的进程互相占位**

每次"修隧道"我都 `nohup` 起一个新 supervisor，旧的没停。最多时同时存在 **9 个** supervisor，它们互相争抢同一个隧道，日志里满屏 `host already connected for this tunnel`，而其中一个恰好能提供服务，所以 `curl` 又是 200 —— 看起来"能用"但极不稳定。

**检查数量，不是检查响应码：**

```bash
powershell -Command "(Get-Process devbridge -ErrorAction SilentlyContinue | Measure-Object).Count"   # 必须是 1
```

启动前先确认是 0，否则先全部停掉再起。

**坑二：长期 API key 出现在命令行**

`devbridge host ... --api-key devbridge_xxx` 会把凭据写进进程命令行，`ps` 和 `Win32_Process.CommandLine` 都能读到。

`devbridge token <id> --scope host` **从 stdin 读 key**，签发有效期很短的 JWT，再用 `--token` 启动。脚本现在这么做，密钥只存在于环境变量与 stdin。

**验收要覆盖 API，不只是页面**：页面返回 200 不代表同源判定正确——隧道把 `Host` 改写成后端地址，规则写错时页面正常而 API 403。

## 7. 一次完整检查的最短可执行版本

当时间紧、只能做最小验证时，**不许省掉**这三项：

1. **每个侧栏页在 390px 下各截一屏**，肉眼确认没有内容跑到框外
2. **每个弹层打开一次**，验 `onScreen`（`top>=0 && bottom<=innerHeight`）与 `aria-modal`
3. **把表单抽屉滚到底**，确认最后一行没被吸底按钮压住

这三项覆盖了本文件记录的全部真实缺陷（登录面板在屏外、分类条被压、吸头挡住字段）。

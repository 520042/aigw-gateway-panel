# 插件页面契约（本网关实现 · 2026-12-06）

给写 page 插件的人看的一页说明：页面能问什么、面板和菜单怎么声明、哪些做了、哪些没做。以参考实现（magpie）的 page 契约为准；与本网关不同的地方单独标出。

## 一、页面本身

- 页面是普通的 HTML/CSS/JS 文件，放在包目录里；`package.json` 里声明：

  ```json
  {
    "magpie": {
      "page": { "title": "Usage board", "file": "page/index.html", "replaces": "usage" },
      "panels": [
        { "slot": "usage", "file": "page/panel.html", "title": "Top models" }
      ],
      "actions": [
        { "id": "check", "menu": "provider", "title": "Check balance", "titles": { "zh": "查余额" } }
      ]
    },
    "permissions": ["usage:summary", "providers:list"]
  }
  ```

- 帧是 `sandbox="allow-scripts"` 的 opaque origin，CSP 为 `default-src 'none'; script-src 'self'; connect-src 'none'`：**页面自己没有网络**，不能读写控制台的 cookie/storage，脚本必须是文件（不能 inline）。
- 桥由网关在 `_magpie/bridge.js` 提供，页面按相对路径引用：

  ```html
  <script src="_magpie/bridge.js"></script>
  <script src="app.js"></script>
  ```

## 二、必须 `await magpie.ready`

```js
await magpie.ready;
const summary = await magpie.read('usage:summary', { period: 'today' });
```

`magpie.ready` 解析时才算「页面向窗口说过话」。**面板**在 10 秒内没有等到 `ready` 会显示「`{name}` 停止了工作」+ 重试；普通页面不设这个超时，但 `ready` 之前的读取同样要等窗口答复。

## 三、桥上的调用

| 调用 | 说明 |
|---|---|
| `magpie.ready` | promise（也可 `magpie.ready()`），解析出 `{ theme }` |
| `magpie.theme` / `magpie.onTheme(fn)` | `{ dark, lang, tokens }`，主题变化时回调；桥也会改 `<html data-theme lang>` |
| `magpie.read(name, params)` | 只允许 `permissions` 里声明过的名字：`usage:summary`（`period: today/7d/30d`）、`providers:list`；未声明的立刻拒绝 |
| `magpie.options.get()` / `.set(obj)` | 这个包自己的选项，**与中间件/钩子读的是服务端同一份存储**；`set` 一秒一次 |
| `magpie.openPlugin(name)` | 打开该 npm 包的安装 sheet（显示版本与 Install，按下才装；1.5 秒一次、已有对话框时不叠开） |
| `magpie.onAction(fn)` | 接收菜单项点击 `{ id, provider?, agent? }`；`ready` 之后、注册之前到达的点击会在桥内排队 |

## 四、面板（`magpie.panels`）

- 每个面板是包里一个独立页面，用同样的沙箱、桥和 `permissions`；一个包最多 8 个。
- 槽位：
  - `usage`：控制台「请求记录（活动）」页末尾
  - `settings`：插件页「已安装」页签底部（没有面板时不出现）
  - `provider`：接入连接卡里；点「插件面板」才挂载（参考把它放在 provider 编辑器里，本控制台没有独立编辑器）
  - `agents`：插件页的「Agent 应用」标签页末尾（参考把它放在顶层 Agents 页；本控制台六个导航项是固定契约，所以放在页签里）
  - 其他槽位会被丢弃，不会硬塞到别处。
- 面板高度由页面自己决定：桥读 `<html>`/`<body>` 的 `scrollHeight` 上报，控制台上限 2400px。不要给 `html`/`body` 固定高度。
- 面板打不开、抛错或 10 秒无 `ready`：只影响它自己那张卡（显示「停止了工作」+ 重试），周围页面和相邻面板照常。

## 五、菜单项（`actions` + `magpie.onAction`）

- `id`：小写字母/数字/连字符，≤40；`menu`：`provider` 或 `agent`；`title` 或 `titles`（按语言）；一个包最多 8 项。
- `provider`：接入连接行右键出现；点选后打开插件页，页面收到 `{ id, provider: { id, name } }`。
- `agent`：插件页「Agent 应用」里装了 agent 模块的行右键出现；页面收到 `{ id, agent: { id, name } }`。
- 没有 page 的包不会出现菜单项。

## 六、接管内置页（`magpie.page.replaces`）

- 可声明 `usage`、`routing`、`sessions`、`library`。
- `usage`：控制台「请求记录」标签直接打开插件页（页内内联，不是抽屉）。
- `routing`：「模型与分组」页里的**分组与别名**换成插件页；模型目录仍由控制台读取连接（本控制台把路由嵌在模型页，这是与参考独立 Routing 页的差异）。
- `sessions` / `library`：参考桌面应用的页面，本网关范围外，声明保留但不生效。

## 七、文件访问规则

- `page/open` 只允许打开页面入口或**声明过的面板文件**；`../`、绝对路径返回 `PAGE_FILE_INVALID`，未声明文件返回 `PAGE_FILE_NOT_DECLARED`。页面的 token 不是文件浏览器。
- 页面会话令牌 30 分钟有效，只授权这一个包的页面文件、读取和选项；不是管理员令牌。

## 八、页面的本地服务（可选）

`magpie.page.service = { port, option }` 时，网关以 loopback 起包自己的服务并把帧指向它；服务自己负责 Host/Origin 校验。服务起不来时页面仍以静态文件打开，并显示原因。面板永远是静态文件（不会为面板起服务）。

## 九、参考实现里有、本网关没有的

- 顶层 Agents 页面（本控制台用「Agent 应用」页签代替）、独立 Routing 页面（分组嵌在模型页）。
- `magpie://plugin?name=` 深链（桌面应用能力）。
- 页面里的自动样式表注入（`--magpie-*` 变量与默认排版）：本网关不注入，页面自带样式。

# 受控浏览器（Browser Use）安全与能力加固立项设计

> 状态（2026-12-09）：**B1 + B2 已于 2026-12-08 随 `6b63d369` 合入 `dev`、默认开启；B4（常驻远程状态与接管面板，`B-D12`）已于 2026-12-09 随 `32b51794` 合入 `dev`，待实机验收；B3 按 §8 第 8 项推迟**。设计已于 2026-12-07 合入 `dev`（`c117fe3c`），§8 全部 9 项决定均采用推荐项。已完成 Windows x64 桌面编译检查（`coda-core` / `coda-plugin-host` / `coda-runtime` / `coda-desktop` 及 `coda-runtime --no-default-features --features work`）、前端构建、契约校验与 Windows x64 实机验证（Edge 与 Chrome 均验证 `--remote-debugging-pipe` 零监听调试端口、Job 进程树回收、本机过滤代理、回环始终阻断、页内 `fetch`/WebSocket/Worker 回环阻断、`SENSITIVE_INPUT` 含跨源 OOPIF、`CONTROL_RECLAIMED` 与交还 `STALE_REF`、内嵌策略核验）。合入后的修复（网址外传闸门子串比对、Linux GNOME / KDE 系统代理检测与检测超时退让、按浏览器主进程退出结束会话）已通过 Linux x64 `coda-runtime` 编译检查，B4 按 `docs/remoteDesktopDesign.md` §10「第四批」排期落地（经现有账号接力即可跨网使用，不依赖 WebRTC 与 TURN；状态同步暂为轻量轮询）。**macOS 编译检查、macOS 与 Linux 实机验证、桌面与接力 UI 交互实测，以及 §5 的 B4 关键验收待完成**：原计划三平台实机核实后再合入，实际在 macOS / Linux 实机验证前已合入（§8 第 4 项要求的 Windows 管道原型核实已完成），跨平台实机核实在 `dev` / 本轮一并补做。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主与原生内置工具服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，回合污点与外传闸门的现行实现沿用 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2、§9，人机控制权语义沿用其 §5.5（`H-D18`），前端视觉服从 [`docs/designSystem.md`](./designSystem.md)。外部同类产品只作参考，本文只写本仓库自己的设计决策。

---

## 1. 现状（本分支基线 dev `ce899363`；下列文件与草案引用的 `69df553b` 无差异）

内置工具 `browser` 由 `crates/codaRuntime/src/builtinTools/browser.rs` 声明，`crates/codaRuntime/src/executors/browser/` 原生实现：

| 方面 | 现状 | 源码依据 |
| --- | --- | --- |
| 启动 | 探测本机 Edge / Chrome / Chromium，`--headless=new`，每个会话一个临时 profile，不带主人的登录态；经 `process::Owned`（进程组 / Job Object）托管 | `executors/browser/launch.rs:50-112,115-160` |
| CDP 连接 | `--remote-debugging-port=0`，从 stderr 读 `DevTools listening on` 的回环 WebSocket 地址 | `launch.rs:126,161-178`、`cdp.rs:40-58` |
| 会话 | 每个 `ownerSession` 独占一个浏览器进程，最多 8 个；没有闲置超时，满额时回收最久未用且空闲的会话；进程树回收后再删 profile | `executors/browser/mod.rs:27-29,100-122,195-223`、`launch.rs:12-33` |
| 动作 | `open`、`navigate`、`snapshot`、`read`、`click`、`hover`、`type`、`pressKey`、`scroll`、`screenshot`、`tabs`、`newTab`、`selectTab`、`closeTab`、`close`；逐动作白名单校验参数 | `builtinTools/browser.rs:15-31,209-351` |
| 结果 | 每个动作的结果都带当前页的 `url` 与 `title`（网页可控文字），`snapshot` / `read` / `tabs` / `screenshot` 另带页面内容或截图 | `actions.rs:497-507` |
| 感知 | 以无障碍树（`Accessibility.getFullAXTree`）分页快照，元素用 `ref` 引用，快照变化后旧 `ref` 失效（`STALE_REF`） | `executors/browser/actions.rs:182-263,348-372` |
| 脚本 | 不向模型开放任意脚本；`Runtime.evaluate` / `callFunctionOn` 只用于宿主自带的读取、定位与填写片段 | `actions.rs:275,296,340-346` |
| 网址策略 | 主导航只允许 `http(s)` 与 `about:blank`；`Fetch` 拦截每个请求（含重定向与子请求）；非页面目标（Worker 等）自动附加后同样装 `Fetch` 拦截，页面绕过 Service Worker；私网、回环、保留地址与字面 Fake-IP 拦截；域名经 DNS 预检（10 s 缓存）；可在配置里开启 `allowPrivateNetwork` | `executors/browser/policy.rs:94-149`、`session.rs:385-491` |
| 已知缺口 | DNS 预检与浏览器实际连接之间有重绑定窗口；WebSocket 与独立 Worker 不一定经过请求拦截（源码自带 `ACT:` 注释）；浏览器沿用系统代理设置，经代理出网时实际解析发生在代理侧 | `policy.rs:56-57` |
| 下载 | `Browser.setDownloadBehavior: deny`，一律拒绝 | `session.rs:147-152` |
| 上传 | 无上传动作 | — |
| 人工输入 | `/api/browser/stream` 推画面，`/api/browser/input` 接收人工点击与按键；与 Agent 动作经同一把 `actions` 锁串行，页面或输入状态在排队期间变化时返回 `409 PAGE_CHANGED`；没有「人在操作时挡住 Agent」的状态，人工登录后会话即带主人的登录态 | `routes/browser.rs:55-57`、`mod.rs:337-390` |
| 准入 | 工具调用：受限上下文与 Android 本机宿主拒绝；画面与人工输入路由：本机配对设备（`RequestSource::Paired`）拒绝，同账号接力按本机主人放行（路由不在 `relayLocalOnly` 中） | `mod.rs:89-98`、`routes/browser.rs:289-356`、`routes/guard.rs:11-35` |
| 权限审查 | 整个 `browser` 按一个工具审查：「每次询问」模式下需授权；自动模式直接放行（理由：临时 profile 不带登录态） | `packages/bot/src/index.ts:1025-1029,1480` |
| 回合污点 | **不是**污点来源：`taintSources` 按工具名登记，只含 `vps*`；网页内容也不记入本机内容指纹。`browser` 不在污点安全名单内，远端污点回合里每次浏览器动作都须主人确认 | `approval/guard.rs:9-52`、`approval/mod.rs:853-866`、`packages/bot/src/index.ts:1570-1614` |
| 外传闸门 | 只有 `harnessRemote` 使用（`localHits` + `harnessRemoteCards::exfilCard`）；`browser` 的 `type` / `navigate` 不比对本机内容指纹 | `builtinTools/harnessRemote.rs:759-773`、`builtinTools/harnessRemoteCards.rs:184` |
| 对外 MCP | 经 `NativeMcpSource` 暴露（只有 `harnessRemote` 被排除）；每次 MCP 调用新建一个 `TurnApproval`，没有提问通道，调用之间不共享污点与指纹 | `registry/mcpSource.rs:217,769,1550-1583` |
| 插件桥 | v2 插件可声明 `browser` 能力，经 `BrowserBridge` 直接调用同一执行器，结果归在插件自己的工具名下 | `crates/codaHost/src/browser.rs:1-48` |
| 反检测 | `--disable-blink-features=AutomationControlled`，并以从 `chrome://version/` 读到的客户端信息覆盖 UA（只去掉 `HeadlessChrome` 标记） | `launch.rs:129`、`session.rs:99-136,430` |

## 2. 问题

按严重度排序：

1. **网页内容可直接注入、且无护栏**：自动模式下 `browser` 免授权，读到的页面文字（含每个结果都带的标题）进入模型上下文后，回合不带污点；随后的本机高风险操作（`bash`、写文件）只走普通审查。这与远端终端已有的污点护栏不对称。
2. **本机内容可经浏览器外传**：模型读过本机文件后，可以把内容 `type` 进网页表单或拼进 `navigate` 的网址，外传闸门不覆盖。
3. **人机控制权不清**：人在画面里操作时，Agent 仍可在下一个锁窗口插入动作；人操作后 Agent 手里的 `ref` 可能已对应别的元素；主人在画面里登录后，Agent 自动模式免授权的前提（不带登录态）不再成立，但没有任何提示。
4. **本机其他进程可接管调试端口**：回环 WebSocket 端口在浏览器存活期间对本机任何进程（含其他系统用户）可连，可读写页面与 cookie。
5. **DNS 重绑定与绕过请求拦截**：见 §1「已知缺口」。
6. **能力缺口**：无受控上传；无受控下载。遇到登录、支付、验证码页面时交还主人的流程由 §3 `B-D6`、`B-D7` 解决。

## 3. 关键决策

### 3.1 护栏（B1）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D1` | 网页内容即污点 | `browser` 整体并入 `taintSources`：每个动作的结果都带网页可控的标题与地址，按动作拆分没有收益。污点回合内本机高风险操作沿用 `reviewTaintedTurn` 逐次确认，`taintedReason` 改为同时说明远端终端与网页内容。同时把 `browser` 除 `upload` 外的动作列入 `isTaintSafe`（§8 第 1 项），其出网内容由 `B-D3` 闸门兜底；`B-D1` 与 `B-D3` 必须同一阶段落地，否则读过网页后的每个浏览器动作都会弹卡 |
| `B-D3` | 外传闸门覆盖浏览器 | `type` 的文本与 `navigate` / `open` / `newTab` 的网址在执行前经 `TurnGuard::localContentHits` 比对本回合本机内容指纹；命中则弹主人授权卡（自动与完全访问模式也不免），只显示来源标签不显示内容。精度分两档（§8 第 3 项）：`type` 文本用现行整行与片段指纹，与 `vpsTerminalSend` 同一套；网址先做百分号解码（`+` 视为空格）再只用高精度凭据子集比对，避免 UUID、Git SHA 等常见网址片段误报；每个网址片段除整段比对外，原文与各解码结果的每一行还从行首及任一非字母数字字符之后按已登记凭据的长度截取子串比对（先以前缀滚动哈希查预筛位图、命中再精确比对，开销与「起点数 × 长度种类数」成正比），凭据被拼上前后缀、放进子域名、路径或文件名（如 `x_<凭据>`、`~<凭据>`、`<凭据>.png`、`<凭据>.example.com`）时同样命中；规范化后与原文不同的路径另行扫描。授权卡复用 `harnessRemoteCards::exfilCard`，抽到 `builtinTools` 公共位置由两处共用 |
| `B-D6` | 敏感输入交还主人 | 目标元素为密码框或支付卡号、验证码类输入（按 `type=password` 与 `autocomplete` 的 `current-password`、`new-password`、`one-time-code`、`cc-*` 判定，不按网址关键词猜测）时，`type` 一律拒绝并返回 `SENSITIVE_INPUT`，提示主人在画面里亲自输入。`pressKey` 发往当前聚焦元素前做同一判定，防止逐键代填。验证码页面同样交还主人，不做识别或绕过 |
| `B-D7` | 人机控制权 | 与 `H-D18` 及 `plan/remoteDesktop` `RD-D14`「人类输入即刻抢占」一致：会话增加 `control: agent \| human`，缺省 `agent`（与终端缺省「我控制」不同，理由是临时 profile 与自动模式免授权，见 §6）。① 主人在画面里任一人工输入（点击、按键、滚动，不含悬停移动与画面订阅）即切到 `human`；触发切换的那一下是否送达页面见 §8 第 7 项。② 切换时正在执行的 Agent 动作结束后返回 `CONTROL_RECLAIMED`，之后的 `click`、`hover`、`type`、`pressKey`、`scroll`、`navigate`、`newTab`、`selectTab`、`closeTab`、`upload` 均返回 `CONTROL_RECLAIMED`；`snapshot`、`read`、`screenshot`、`tabs` 仍可用。③ 只有主人点「交还」才回到 `agent`，Agent 不能自行恢复；交还时清空全部 `ref`，Agent 必须重新 `snapshot`。④ 交还提示写明：若主人在此会话中登录过，Agent 将以该身份继续操作，会话关闭即随临时 profile 删除；交还本身即主人对此的授权。⑤ 接管与交还经 `/api/browser/*` 现有准入：配对设备拒绝，同账号接力按本机主人放行 |

### 3.2 连接面（B2）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D4` | CDP 改走管道 | 用 `--remote-debugging-pipe` 取代 `--remote-debugging-port=0`，不再开放调试端口，`cdp.rs` 改为在管道上收发以 NUL 分隔的 JSON。POSIX 经子进程 fd 3/4 传入；Windows 下 `std::process::Command` 不能按 CRT 文件描述符继承句柄，需在保持 `process::Owned` Job 托管的前提下另行实现（§8 第 4 项），未经三平台实机核实前不写成已通过 |
| `B-D5` | 出网经本机过滤代理 | 浏览器以 `--proxy-server` 指向宿主进程内的回环过滤代理，只实现 HTTP 转发与 `CONNECT` 隧道，不解密 TLS；代理自行解析并按「实际连接的 IP」判定私网，消除重绑定窗口，覆盖 WebSocket 与 Worker。须同时：以 `--proxy-bypass-list=<-loopback>` 取消 Chromium 对回环地址的隐式直连，以 `--disable-quic` 强制走代理，以 WebRTC 只走代理的 IP 处理策略阻止 UDP 直连局域网（各标志实现时实机核实）。`Fetch` 拦截保留做导航层的可读报错。系统代理与 PAC 环境的处理见 §8 第 5 项；代理端口只放行公网目标 |

### 3.3 上传与下载（B3，已推迟，见 §8 第 8 项）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D8` | 受控上传 | 新增 `upload` 动作：按快照 `ref` 指向 `input[type=file]`，文件只能来自当前工作区相对路径（复用文件工具的工作区路径校验）；`packages/bot` 对 `browser` + `action: "upload"` 返回 `requireConfirmation`，判定放在 `autoTools` 与 `full` 提前放行之前，任何模式每次弹主人卡（属「对外发送或上传」）；文件内容同样过 `B-D3` 闸门；不列入污点安全名单 |
| `B-D9` | 受控下载 | 缺省仍拒绝。配置开启后只下载到工作区 `downloads/`，限制单文件大小与总量；`read` 等本机来源工具读取该目录内文件时改记回合污点、不记本机内容指纹，否则下载会成为绕过 `B-D1` 的通道 |

### 3.4 明确不做

- **不开放任意脚本**：继续不提供 `evaluate` 类动作，需要的读取能力以宿主内置片段实现。
- **不做反检测扩张**：保持 §1 现有的标志与 UA 覆盖，不做指纹伪装、验证码绕过或规避站点自动化检测。

### 3.5 对外 MCP、插件桥与 Science 研讨会话

- 新增与修改的动作经同一份注册对外暴露（`AGENTS.md`「一份实现，多处对接」）；`CONTROL_RECLAIMED`、`SENSITIVE_INPUT` 对 MCP 调用同样生效。
- Science 研讨会话（`/api/science/chat/stream`，自有工具循环）在桌面本机主人回合、原生浏览器桥已装配且内置 `browser` 未停用或卸载时开放同一 `browser` 工具（描述、Schema 与 `browserPrompt` 复用内置工具）；执行与 Coda 回合同走 `builtinTools::browser::callBrowser`（参数校验、`B-D3` 闸门、执行器与结果规范化只有一份），闸门主人卡走该会话的内联授权卡通道，没有通道即拒绝。每次结果经 `ApprovedCall::finish` 记账，`B-D1` 污点与 `B-D3` 指纹在该回合生效。浏览器归属为「论文工作区 + `science:<sessionId>`」，与 Coda 会话一样跨回合保留，动作执行中停止或页面断开即关闭该会话，不在回合结束时关闭；Science 页没有内嵌画面方块，经全局常驻胶囊（`B-D12`）查看、接管与关闭。接力与配对设备不开放。
- MCP 每次调用新建 `TurnApproval`，调用之间没有污点与指纹，`B-D1`、`B-D3` 在 MCP 下不起作用：外部 Agent 自己持有上下文，这一侧只由 `reviewToolCall()` 的权限模式与 Bearer 鉴权约束，不写成已受护栏保护。`upload` 在 MCP 下没有提问通道，直接拒绝。
- v2 插件经 `BrowserBridge` 调用浏览器时，结果记在插件工具名下，`B-D1` 按名登记覆盖不到。本立项不扩到插件，列为已知限制，与 §8 第 2 项一并由维护者决定。

### 3.6 常驻远程状态与接管面板（B4）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D12` | 跨模式常驻状态胶囊、标签页接管、Harness 侧边栏、ACP 注入与远程关闭 | ① 宿主新增 `GET /api/browser/sessions`（按启动时间列出运行中的受控浏览器、脱敏来源、当前状态、待输入标记 `attention` 与实时标签页列表 `tabs`；仅允许本机主人与同账号接力，未初始化桥接器时直接返回空列表不拉起浏览器）与 `POST /api/browser/close`（主人确认后立即关闭浏览器进程树并释放槽位）。② `/api/browser/{stream,input,handback,close}` 在保留既有 `directory` / `toolSessionId` 作用域校验的基础上，允许已核验的本机主人与同账号接力（`localOwner && !restricted`）省略作用域仅凭 `sessionId` 从全局常驻面板接入；本地配对受限设备（`RequestSource::Paired`）与非主人来源一律 `403`，非桌面目标保持 `404`。③ 会话状态增加 `attention: "sensitiveInput"`（模型 `type`/`pressKey` 命中 `SENSITIVE_INPUT` 时置位；人工按键/输入、导航、标签页切换、交还或关闭时清除，只读动作不清除）与 `tabs`（经 `#[serde(skip)]` 不污染模型 `toolResult` 上下文，仅向人工视图接口与 NDJSON `state` 帧输出）；`POST /api/browser/input` 扩充 `selectTab`、`newTab`、`closeTab` 标签页动作（均按工具栏抢占语义切至 `human`）。④ 前端新增全局常驻胶囊与接管弹窗（`browserStatusDock.vue` + `browserState.ts`），挂载于桌面全模式、Web 云端接力（`?relay=1`）与手机同账号接力：仅按需轮询 JSON 接口，绝不在后台常驻订阅画面流以免耗尽 HTTP/1.1 连接池，展开弹窗时才连接单条 `/api/browser/stream`，收起立即断流并发送 `release`；完整支持触屏轻点聚焦与拖动滚屏；当全部活跃浏览器会话已在当前视口的对话内嵌方块中可见时自动隐藏顶部悬浮胶囊，滚出视口、切会话或切模式后自动恢复。⑤ 会话内嵌固定横屏画面方块与 Harness 侧边栏联动：`messageList.vue`（`codacli`）与 `messageRows.vue`（桌面本机 `agy-acp`，兼容 `call_mcp_tool` 懒加载 MCP 调用 `coda-browser` 解包）均将重做后的 `browserPanel.vue` 原位嵌入助手消息流内部——采用圆角卡片外壳 + 左上状态点浏览器图标 + 双行实时动作/页面标题与「正在使用应用内浏览器」副标题 + `min(100%, 520px)` 固定 `16:10` 横屏网页视口（匹配 `1280×800` 画面，无遮挡角标、结束保留末帧，纯自有 UI 原语无 Element Plus 依赖）；桌面端外部 ACP 会话通过 `browserToolkit`（`coda-browser`，`coda_brt_` 随会话签发、关闭即收尾并联动污点权限卡，`harnessAcpDesign.md` `A-D14`）开箱复用同一套 `NativeBrowserBridge`；在 Coda Harness 下点击内嵌画面方块（或顶部悬浮胶囊）会在右侧检视栏动态增加并切到「浏览器」标签页（承载 `browserSidebarPane.vue`，支持多会话、标签页、导航、人机接管/交还、敏感输入提醒与关闭浏览器，标签自带 `×` 关闭）；当侧边栏正显示同一会话时，内嵌方块自动暂停独立 `/api/browser/stream` 并复用 `browserState.ts` 共享帧缓存同步画面，保持零重复 HTTP/1.1 流 |

### 3.7 轻量控制模型与高层浏览器任务委派（2026-12-10 追加）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D13` | 内置 `browser` 默认使用 `gemini-4-hydrogen` 执行多步网页操作 | ① 内置 `browser` 工具新增配置项 `controlModel`（默认 `"auto"`）：`"auto"` 按账号可用模型目录优先匹配 `gemini-4-hydrogen` → `gemini-4-hydrogen-*` → `gemini-3.8-flash` / `gemini-3.5-flash` / `gemini-3-flash` / `gemini-2.5-flash` 等轻量档，不可用时回退主对话模型；设为 `"inherit"` 沿用主对话模型；亦可填写显式模型 ID（接力受限环境仍自动跳过自定义供应商模型）。② 新增高层动作 `action: "task"`（实现于 `crates/codaRuntime/src/builtinTools/browserAgent.rs`），由主模型提交网页目标与可选起始网址后，经 `BoundModel::rebind`（保持相同账号/工程授权上下文）运行最多 24 步的独立浏览器原语子循环完成导航、快照与交互并只向主对话返回精炼摘要、当前网址与 `sessionId`——既避免把大量无障碍树快照塞进主对话上下文破坏前缀缓存，又降低重型主模型的推理延迟与成本。③ 子循环复用父回合的 `TurnGuard` 与 `BrowserContext`：`B-D1` 网页污点、`B-D3` 本机内容外传闸门（弹卡仍直达主人提问通道）、`B-D6` `SENSITIVE_INPUT` 立即停下交由主人输入、`B-D7` `CONTROL_RECLAIMED` 立即停下交还与 `B-D12` 每步 `emitUpdate` 实时画面预览全部 100% 沿用。④ 外部 `agy acp` 会话通过静态 `_meta.antigravity.systemPrompt.append` 与 `BrowserMcpSource` 说明引导重型主模型委派 `invoke_subagent(..., Model="flash")`（实测运行于 `gemini-4-hydrogen-*`）操作 `coda-browser`，并经 `BrowserActivitySink` 广播 `browserSessionId` 联动内嵌画面与右侧边栏（见 `harnessAcpDesign.md` `A-D14`） |

## 4. 落点

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 污点与闸门 | `crates/codaRuntime/src/approval/guard.rs`、`approval/mod.rs`、`builtinTools/browser.rs`、`builtinTools/harnessRemoteCards.rs` | `B-D1` 登记 `browser`；`B-D3` 网址解码与高精度子集比对，`exfilCard` 抽到公共位置 |
| 启动与连接 | `executors/browser/launch.rs`、`cdp.rs`、`executors/process.rs` | `B-D4` 管道连接与 Windows 句柄继承 |
| 网络 | `executors/browser/policy.rs`、新增 `executors/browser/proxy.rs` | `B-D5` 过滤代理与启动标志 |
| 动作 | `executors/browser/actions.rs`、`builtinTools/browser.rs`、`builtinTools/browserAgent.rs`、`packages/contracts/data/models.json` | `B-D6` 敏感输入判定（`type` 与 `pressKey`）；`B-D12` 敏感标记维护与人工标签页动作；`B-D13` `controlModel` 配置、`action: "task"` 轻量控制子循环（默认优先 `gemini-4-hydrogen`）与 `gemini-4-hydrogen*` / `gemini-4-neon` 目录登记；`B-D8` 上传、`B-D9` 下载（如实施） |
| 会话与路由 | `executors/browser/{mod,session}.rs`、`routes/browser.rs` | `B-D7` 控制权状态、人工输入即抢占、交还清 `ref`、交还路由；`B-D12` `GET /api/browser/sessions`、`POST /api/browser/close`、`tabs` / `attention` 同步与主人免作用域接入 |
| 审查与契约 | `packages/bot/src/index.ts`、`packages/contracts/frontendApi.json` | `isTaintSafe` 加入 `browser`（`upload` 除外）、`taintedReason` 改写；`upload` 登记为「对外发送或上传」并在提前放行前判定；重编 `crates/codaPluginHost` 内嵌策略；登记 `/api/browser/{sessions,close}` |
| 前端 | `apps/desktop/web/src/components/builtinTools/browser/`（`browserPanel.vue`、`browserSidebarPane.vue`、`browserStatusDock.vue`、`browserState.ts`、`browserClient.ts`、`browserTypes.ts`）、`apps/desktop/web/src/App.vue`、`apps/desktop/web/src/components/agent/conversation/messageList.vue`、`packages/harness/src/rightInspector/harnessInspectorPanel.vue` | 控制权标识与「交还」按钮、敏感输入提示、触屏交互、会话内嵌小窗、Harness 右侧边栏动态「浏览器」栏（零重复流共享帧同步）、全局常驻状态胶囊与多会话多标签远程接管弹窗 |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md`、`docs/docMap.md`、`builtinTools/browser.rs` 内嵌 readme 与提示词 | 同步 |

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **B1：护栏对齐** | `B-D1`、`B-D3`、`B-D6`、`B-D7` | 读过网页的回合里 `bash` 逐次确认，浏览器自身动作不额外弹卡；把本机文件内容 `type` 进网页或拼进网址时弹卡，网址里的普通 UUID 不误报；密码框经 `type` 与 `pressKey` 均拒绝代填；人工输入立即挡住 Agent、Agent 不能自行恢复、交还后旧 `ref` 失效；配对设备不能接管或交还 |
| **B2：连接面收紧** | `B-D4`、`B-D5` | 浏览器存活期间没有 CDP 调试端口；重绑定到回环的域名、`localhost`、WebSocket、Worker 与 WebRTC 均不能连到私网；系统代理环境下按 §8 第 5 项的选择行为正确；三平台启动正常 |
| **B3：上传与下载**（已推迟，有明确需求时再立项） | `B-D8`、`B-D9` | 工作区外路径上传被拒；完全访问模式下 `upload` 仍弹卡；MCP 调用 `upload` 被拒；下载超限被拒；读取下载目录文件后回合带污点 |
| **B4：常驻远程状态与接管面板**（已合入 `dev`，待实机验收） | `B-D12` | 空闲零干扰；打开受控浏览器后跨页面/接力自动浮现常驻胶囊；命中 `SENSITIVE_INPUT` 时高亮「需你输入」；点开弹窗可按需拉流、查看并切换/新建/关闭标签页、人工接管输入并清除提醒、二次确认交还与一键关闭浏览器进程；收起立即断流不耗尽 HTTP/1.1 连接池；配对设备访问 `/api/browser/{sessions,close}` 一律 403 |

- B1、B2 的护栏属于安全行为，合入 `dev` 即默认开启，与 `harnessRemote` 污点护栏「默认开启」一致；预览开关不能控制 Rust 宿主与 `packages/bot` 的判定，MCP、接力与后台任务也读不到页面的 `localStorage`。新增界面入口（控制权标识与「交还」按钮、下载列表）同样默认显示（原 `localStorage.codaBrowserHardeningPreview` 预览开关已于 2026-12-08 按维护者要求移除）。
- B1 后自动模式下读过网页的回合里，本机高风险操作会多弹授权卡；没有提问通道的后台与例行任务回合里，这些操作直接拒绝。合入说明须写明这一体验变化。

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/codabotAndCliHardening` | `PR-CB-15` 把**高精度凭据子集**外传闸门扩到 `web_fetch`、`browser`、`mcp_*` 与外发 `bash` | 与 `B-D3` 有重叠但不完全相同：`B-D3` 的网址比对直接用 `PR-CB-15` 的高精度子集，`type` 文本另用整行与片段指纹。高精度子集只实现一份，由先实施者落地，另一方改为引用 |
| [`sessionGoalDesign.md`](./sessionGoalDesign.md)（`G-D9`）、[`subagentForkDesign.md`](./subagentForkDesign.md)（`F-D8`） | 污点跨轮与分叉继承 | 浏览器带来的污点作为普通回合污点，同样适用段内续跑与分叉的继承规则，不另设规则。普通相邻回合之间污点不继承，上一回合读过的网页留在历史中而本回合不带污点，与 `vps*` 现状相同，列为已知限制 |
| `plan/remoteDesktop`（`RD-D14`） | 人机控制权 | 共用「人类输入即刻抢占、Agent 不能自行恢复、交还后先复检再操作」的语义（`B-D7`）。差异只在缺省持有者：浏览器缺省 `agent`，远端终端缺省「我控制」，`RD-D14` 的桌面工具逐次授权；差异原因在 `B-D7` 写明 |

## 7. 已知限制

1. `type` 文本被拆成短于指纹最小长度（24 字符）的多段、或经编码改写后发送，闸门比对不出；与 `vpsTerminalSend` 的现有限制相同。网址闸门同样比对不出经编码、改写大小写（如写进主机名后整体转小写）或前面直接粘连字母数字（如 `abc<凭据>`）的凭据；以 `_`、`-` 等非字母数字字符开头的凭据，前面紧贴字母数字时（如 `x_<以下划线开头的凭据>`）同样比对不出。反过来，敏感来源文件中形似高熵词的接口地址片段（如 `.env` 里较长的「主机名/路径」）也会收入高精度子集，访问该地址及其子路径都会弹卡。网址比对耗时随网址长度与本回合登记的凭据数上升，期间持有回合护栏状态锁：实测（release）登记 1 万条凭据时，64 KiB 对抗网址最坏约 30 ms，截断上限 1 MiB 最坏约 0.5 s。
2. 普通相邻回合之间污点与指纹不继承（见 §6）。
3. 对外 MCP 与 v2 插件桥不受 `B-D1`、`B-D3` 保护（见 §3.5）。
4. 主人经接力在画面里输入的密码会经过中继连接；界面在敏感输入提示中注明，建议在电脑本机输入。
5. 系统代理检测只识别标准代理环境变量、Windows WinHTTP 设置与 WPAD、macOS `scutil --proxy`、Linux GNOME（`gsettings`）与 KDE（`kioslaverc`）设置，浏览器策略文件等其他途径配置的代理识别不到；Linux 两种桌面设置都查、不按当前桌面区分。检测总时限 3 秒，超时（如 Windows WPAD 探测过慢）或无法确认时按已配置处理（§8 第 5 项：不让依赖系统代理上网的用户断网），该会话退回 `Fetch` + DNS 预检、失去过滤代理的加固，每次打开会话重新检测。
6. 会话以浏览器主进程退出为结束信号（每 0.5 秒轮询），关闭时进行中的 CDP 调用立即失败。Windows 上并发启动的其他子进程若在句柄继承窗口内拿到管道写端副本，会话仍能按时结束，但管道读线程与事件分发任务要等那个子进程退出才结束。`executablePath` 须指向浏览器主程序本身，启动后自行退出、另起浏览器进程的包装程序会被当作浏览器已退出。
7. 本机运行 TUN 模式代理并启用 fake-ip（域名解析结果落在 `198.18.0.0/15`）时，过滤代理只能看到假地址：为不让这类用户断网，DNS 结果中的 fake-ip 地址照常放行连接（字面 fake-ip 地址仍拦截），真实解析与出网发生在 TUN 代理侧，可能解析到私网或回环。这类环境不属于系统代理、也检测不出来，`B-D5`「按实际连接的 IP 判定」在此退化为依赖 TUN 代理自身的规则，残余窗口与系统代理环境相同。
8. Closed Shadow DOM（`attachShadow({ mode: "closed" })`）下，`type` 可经 AXTree 节点解析拦截，但 `pressKey` 的页面焦点脚本无法穿透 `el.shadowRoot === null`；跨源 OOPIF 由已附加的 iframe CDP 会话核验并按 fail-closed 拒绝未核实焦点。
9. 科研工具（`scienceKnowledge`、`scienceManuscript`、`zoteroLibrary` 等）不在本机内容来源名单内，读到的文献、文稿与题录不记指纹；Science 研讨会话与 Coda 回合里，`B-D3` 闸门实际只比对 `memory` 等已登记来源的内容。读过网页后，Science 回合里除 `memory` 读取检索外的科研工具同样按污点规则逐次确认（完全访问模式除外）。

## 8. 维护者决定（2026-12-07 确认，均采用推荐项）

| # | 决策 | 选项 | 决定 |
| --- | --- | --- | --- |
| 1 | `B-D1` 污点回合中浏览器动作的审查 | (a) `browser` 除 `upload` 外列入污点安全名单，出网内容靠 `B-D3` 兜底；(b) 不列入，污点回合里每个浏览器动作都逐次确认（读过网页后浏览器基本不可用） | **(a)**。注意 (a) 同时放宽了远端终端污点回合中浏览器动作的现行逐次确认 |
| 2 | `B-D2`：`web_fetch`、`web_search` 与带 `browser` / `network` 能力的 v2 插件是否成为污点来源 | (a) 不在本立项，另行评估；(b) 一并纳入，且同样列入污点安全名单 | **(a)**。影响面大于本立项 |
| 3 | `B-D3` 比对精度 | (a) `type` 用整行与片段指纹、网址用高精度凭据子集；(b) 两者都用整行与片段指纹；(c) 两者都用高精度子集 | **(a)** |
| 4 | `B-D4` Windows 管道实现 | (a) 三平台都改管道，Windows 先做原型核实句柄继承与 Job 托管，核实前 B2 不合入；(b) 只在 POSIX 改管道，Windows 保留端口；(c) 放弃 `B-D4` | **(a)**。(b) 造成平台行为分叉 |
| 5 | `B-D5` 系统代理与 PAC 环境 | (a) 检测到系统代理或 PAC 时不启用过滤代理，保留现行 `Fetch` + DNS 预检并在 readme 写明残余窗口；(b) 过滤代理串接上游系统代理（实际解析在上游，判定退化为 DNS 预检）；(c) 新增 `upstreamProxy` 配置 | **(a)**。不改变依赖系统代理上网的用户现状，改动最小 |
| 6 | `allowPrivateNetwork` 开启后是否仍拦回环 | (a) 回环始终拦截，只放行局域网；(b) 回环也放行 | **(a)** |
| 7 | `B-D7` 触发抢占的那一下人工输入是否送达页面 | (a) 只用于切换，不送达（与 `H-D18` 一致，避免落在已变化的画面上）；(b) 照常送达 | **(a)** |
| 8 | B3 是否实施 | (a) 推迟，保持现状（无上传、拒绝下载），有明确需求时再立项；(b) 只做 `B-D8` 上传；(c) 两项都做 | **(a)** |
| 9 | 自动模式下 `browser` 是否保留免授权 | (a) 保留：B1 后读网页即带污点，后果受控，登录态由交还授权覆盖；(b) 改为需授权 | **(a)** |

## 9. 评审意见处理记录

评审以本分支 HEAD 的源码逐条核对 §1 引用，并对照 `AGENTS.md`、`docs/harnessRemoteDesign.md` §5.5 与 §9、`plan/remoteDesktop` 的 `RD-D14`、`plan/codabotAndCliHardening` 的 `PR-CB-15`、`plan/sessionGoal` 的 `G-D9` 与 `plan/subagentFork` 的 `F-D8`。

| 级别 | 意见 | 处理 | 落点 |
| --- | --- | --- | --- |
| P1 | 草案 `B-D1` 只让 `browser` 成为污点来源，但 `browser` 不在 `isTaintSafe` 名单内：读过网页后每个浏览器动作（含 `snapshot`）都会逐次弹卡，核心功能不可用；`taintSources` 按工具名登记，而每个动作结果都带网页标题，按动作拆分不成立 | 采纳。整体登记 `browser`，除 `upload` 外列入污点安全名单，由 `B-D3` 兜底；两项同阶段落地；`taintedReason` 改写 | §3.1 `B-D1`、§4、§8 第 1 项 |
| P1 | §6 称 `PR-CB-15` 与 `B-D3` 是同一件事，不符：`PR-CB-15` 只用高精度凭据子集，并指出 `secretLike` 会命中 Git SHA 与 UUID；网址常含 UUID，按草案全量比对会高频误报，且自动与完全访问模式也不免卡 | 采纳。网址解码后只用高精度子集，`type` 用整行与片段指纹；高精度子集只实现一份；授权卡复用 `exfilCard` | §3.1 `B-D3`、§6、§8 第 3 项 |
| P1 | 草案 `B-D7` 要主人先点「接管」，与 `H-D18` 和 `RD-D14`「人类输入即刻抢占」不一致；未说明 Agent 能否自行恢复、接管期间能否读 | 采纳。人工输入即抢占，Agent 不能自行恢复，接管期间只读动作可用，错误码统一为 `CONTROL_RECLAIMED`，只有主人交还；缺省持有者差异写明原因 | §3.1 `B-D7`、§6、§8 第 7 项 |
| P1 | 自动模式免授权的前提是临时 profile 不带登录态，但现有 `/api/browser/input` 已允许主人在画面里登录，前提可被打破而无提示 | 采纳。交还提示写明以主人登录身份继续操作，交还即授权；会话关闭随 profile 删除 | §1「人工输入」、§2 第 3 项、`B-D7` ④、§8 第 9 项 |
| P1 | 草案把护栏放在 `localStorage` 预览开关后：Rust 宿主与 `packages/bot` 读不到页面存储，MCP、接力与后台任务也没有；`harnessRemote` 护栏为默认开启 | 采纳。护栏合入即默认开启，预览开关只管新增界面入口 | §5 |
| P1 | `B-D5` 缺边界：Chromium 默认对回环直连不走代理；WebRTC UDP 不走代理；浏览器现沿用系统代理，强制指向本机代理会让依赖系统代理上网的用户断网 | 采纳。补 `<-loopback>`、`--disable-quic` 与 WebRTC 策略（实现时实机核实）；系统代理环境列为待确认，推荐不启用过滤代理 | §3.2 `B-D5`、§8 第 5 项 |
| P1 | `B-D9` 下载后的文件经 `read` 读取时属本机来源，记指纹而不带污点，成为绕过 `B-D1` 的通道 | 采纳。读取下载目录改记污点；B3 整体列为待确认，推荐推迟 | §3.3 `B-D9`、§8 第 8 项 |
| P2 | §1 多处与源码不符：会话没有闲置超时（满额 8 个时回收）；反检测还有 UA 覆盖；Worker 目标已自动附加并装 `Fetch` 拦截；准入未区分配对设备与同账号接力；部分行号偏移 | 采纳。逐条更正，行号按本分支 HEAD 重核 | §1、§3.4 |
| P2 | 对外 MCP 每次调用新建 `TurnApproval`，`B-D1`、`B-D3` 在 MCP 下不生效，草案未说明，易被误读为已受保护 | 采纳。写明不生效及 MCP 侧的实际约束 | §3.5、§7 第 3 项 |
| P2 | v2 插件经 `BrowserBridge` 调用浏览器，结果记在插件工具名下，按名登记的污点覆盖不到 | 采纳为已知限制，并入待确认第 2 项 | §3.5、§8 第 2 项 |
| P2 | `B-D6` 只拦 `type`，可经 `pressKey` 逐键代填；主人经接力输入密码会经过中继 | 采纳。`pressKey` 同样判定；接力输入列为已知限制并在界面提示 | §3.1 `B-D6`、§7 第 4 项 |
| P2 | `B-D8` 未写明 `upload` 判定须在 `autoTools` 与 `full` 提前放行之前，也未写明不列入污点安全名单 | 采纳 | §3.3 `B-D8` |
| P2 | `B-D4` 的 Windows 难点在 `std::process::Command` 无法按 CRT 文件描述符继承句柄，须与 `process::Owned` 的 Job 托管兼容；B2 验收「无新增监听端口」与 `B-D5` 新增代理端口矛盾 | 采纳。写明实现约束；验收改为「没有 CDP 调试端口」 | §3.2 `B-D4`、§5、§8 第 4 项 |
| P2 | 普通相邻回合之间污点不继承，浏览器会话却跨回合存活 | 采纳为已知限制，与 `vps*` 现状一致，不另设机制 | §6、§7 第 2 项 |
| P2（收窄） | `B-D2` 是待决项而非决定；`B-D10`、`B-D11` 不改变任何行为 | 采纳。`B-D2` 移入待确认；`B-D10`、`B-D11` 并入「明确不做」，编号不再单列 | §3.4、§8 第 2 项 |
| — | 是否违反 `AGENTS.md` 硬性约束 | 未发现：不涉及凭据（临时 profile 不入钥匙串，`B-D4`、`B-D5` 不引入凭据）；新动作经同一注册对外暴露；`upload` 登记风险类别；接力与配对限权沿用现有准入；私网阻断只收紧不放宽 | — |

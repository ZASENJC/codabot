# 受控浏览器（Browser Use）安全与能力加固立项设计

> 状态（2026-12-07）：**B0 立项设计草案（规划中 · 未实施）**。本立项分支只含设计文档与索引条目，尚未进入源码实现、构建验证或实机验收；决策 `B-D1`～`B-D11` 待维护者确认。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主与原生内置工具服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，回合污点与外传闸门的现行实现沿用 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2、§9，前端视觉服从 [`docs/designSystem.md`](./designSystem.md)。外部同类产品只作参考，本文只写本仓库自己的设计决策。

---

## 1. 现状（dev `69df553b`）

内置工具 `browser` 由 `crates/codaRuntime/src/builtinTools/browser.rs` 声明，`crates/codaRuntime/src/executors/browser/` 原生实现：

| 方面 | 现状 | 源码依据 |
| --- | --- | --- |
| 启动 | 探测本机 Edge / Chrome / Chromium，`--headless=new`，每个会话一个临时 profile，不带主人的登录态 | `executors/browser/launch.rs:50-113,115-160` |
| CDP 连接 | `--remote-debugging-port=0`，从 stderr 读 `DevTools listening on` 的回环 WebSocket 地址 | `launch.rs:126,161-178` |
| 会话 | 每个 `ownerSession` 独占一个浏览器进程；空闲淘汰；进程树经 `process::Owned` 回收，再删 profile | `executors/browser/mod.rs:69-120`、`launch.rs:12-33` |
| 动作 | `open`、`navigate`、`snapshot`、`read`、`click`、`hover`、`type`、`pressKey`、`scroll`、`screenshot`、`tabs`、`newTab`、`selectTab`、`closeTab`、`close`；逐动作白名单校验参数 | `builtinTools/browser.rs:15,211-225,231-342` |
| 感知 | 以无障碍树（`Accessibility.getFullAXTree`）分页快照，元素用 `ref` 引用，快照变化后旧 `ref` 失效（`STALE_REF`） | `executors/browser/actions.rs:182-260,355-363` |
| 脚本 | 不向模型开放任意脚本；`Runtime.evaluate` / `callFunctionOn` 只用于宿主自带的读取与定位片段 | `actions.rs:275,296` |
| 网址策略 | 主导航只允许 `http(s)` 与 `about:blank`；`Fetch` 拦截每个请求（含重定向与子请求）；私网、回环、保留地址与字面 Fake-IP 拦截；域名经 DNS 预检（10 s 缓存）；可在配置里开启 `allowPrivateNetwork` | `executors/browser/policy.rs`、`session.rs:397-481` |
| 已知缺口 | DNS 预检与浏览器实际连接之间有重绑定窗口；WebSocket 与独立 Worker 不一定经过请求拦截（源码自带 `ACT:` 注释） | `policy.rs:56-57` |
| 下载 | `Browser.setDownloadBehavior: deny`，一律拒绝 | `session.rs:149` |
| 上传 | 无上传动作 | — |
| 人工输入 | `/api/browser/stream` 推画面，`/api/browser/input` 接收人工点击与按键；与 Agent 动作经同一把 `actions` 锁串行，但没有「人接管时挡住 Agent」的状态 | `routes/browser.rs:1-3,56,175`、`mod.rs:338-377` |
| 准入 | 受限设备与移动端拒绝 | `mod.rs:90-98` |
| 权限审查 | 「每次询问」模式下需授权；自动模式直接放行（理由：临时 profile 不带登录态） | `packages/bot/src/index.ts:1026-1028,1480` |
| 回合污点 | **不是**污点来源：`taintSources` 只含 `vps*`；网页内容也不记入本机内容指纹 | `approval/guard.rs:11-34` |
| 外传闸门 | 只有 `harnessRemote` 工具使用；`browser` 的 `type` / `navigate` 不比对本机内容指纹 | `builtinTools/harnessRemote.rs:761` |
| 对外 MCP | 经 `NativeMcpSource` 暴露（只有 `harnessRemote` 被排除） | `registry/mcpSource.rs:217,769` |
| 反检测 | 只有 `--disable-blink-features=AutomationControlled` | `launch.rs:129` |

## 2. 问题

按严重度排序：

1. **网页内容可直接注入、且无护栏**：自动模式下 `browser` 免授权，读到的页面文字进入模型上下文后，回合不带污点；随后的本机高风险操作（`bash`、写文件）只走普通审查。这与远端终端已有的污点护栏不对称。
2. **本机内容可经浏览器外传**：模型读过本机文件后，可以把内容 `type` 进网页表单或拼进 `navigate` 的网址，外传闸门不覆盖。
3. **本机其他进程可接管调试端口**：回环 WebSocket 端口在浏览器存活期间对本机任何进程可连，可读写页面与 cookie。
4. **DNS 重绑定与绕过请求拦截**：见 §1「已知缺口」。
5. **人机控制权不清**：人在画面里操作时，Agent 仍可在下一个锁窗口插入动作；人操作后 Agent 手里的 `ref` 可能已对应别的元素。
6. **能力缺口**：无受控上传；无受控下载；遇到登录、支付、验证码页面时没有交还主人的标准流程。

## 3. 关键决策（`B-D1`～`B-D11`，草案）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D1` | 网页内容即污点 | `browser` 的 `snapshot`、`read`、`screenshot` 结果使本回合带污点（并入 `taintSources` 或按结果条件登记），沿用现有 `reviewTaintedTurn`：污点回合内本机高风险操作逐次确认 |
| `B-D2` | `web_fetch` / `web_search` | 同属不可信网页内容。是否一并纳入污点来源列为待决（§7），因为影响面大于本立项，需维护者单独拍板 |
| `B-D3` | 外传闸门覆盖浏览器 | `type` 的文本与 `navigate` / `open` / `newTab` 的网址在执行前比对本回合本机内容指纹；命中则弹主人授权卡，自动与完全放行模式也不免，只显示来源标签不显示内容 |
| `B-D4` | CDP 改走管道 | 用 `--remote-debugging-pipe` 取代 `--remote-debugging-port=0`，不再开放任何监听端口；Windows 下需要把两端管道句柄继承给子进程（实现方式待核实，§7） |
| `B-D5` | 出网经本机过滤代理 | 浏览器以 `--proxy-server` 指向宿主进程内的回环过滤代理，代理按「实际连接的 IP」判定私网（解析结果即连接目标，消除重绑定窗口），覆盖 WebSocket 与 Worker；`Fetch` 拦截保留做导航层的可读报错 |
| `B-D6` | 敏感输入交还主人 | 目标元素为密码框或支付卡号类输入（按无障碍角色与 `autocomplete` 属性判定，不按网址关键词猜测）时，`type` 一律拒绝，提示主人在画面里亲自输入 |
| `B-D7` | 显式接管状态 | 会话增加 `control: agent \| human`。主人在画面里点「接管」后，Agent 动作返回 `BROWSER_HUMAN_CONTROL`；主人「交还」时清空全部 `ref`，Agent 必须重新 `snapshot` |
| `B-D8` | 受控上传 | 新增 `upload` 动作：文件只能来自当前工作区相对路径（复用现有工作区路径校验），每次弹主人授权卡（属「对外发送或上传」），外传闸门同样比对 |
| `B-D9` | 受控下载 | 缺省仍拒绝。配置开启后下载到工作区 `downloads/`，限制单文件大小与总量，下载结果不带污点豁免 |
| `B-D10` | 不开放任意脚本 | 继续不提供 `evaluate` 类动作；需要的读取能力以宿主内置片段实现 |
| `B-D11` | 不做反检测扩张 | 保持现有单一标志，不做指纹伪装、验证码绕过或规避站点自动化检测；遇到验证码按 `B-D6` 交还主人 |

对外 MCP：新增与修改的动作经同一份注册对外暴露（`AGENTS.md`「一份实现，多处对接」）；`upload` 的授权卡在 MCP 调用下没有提问通道时直接拒绝。

## 4. 落点

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 污点与闸门 | `crates/codaRuntime/src/approval/guard.rs`、`approval/mod.rs`、`builtinTools/browser.rs` | `B-D1` 污点登记；`B-D3`、`B-D8` 执行前比对 `turnGuard` 指纹 |
| 启动与连接 | `executors/browser/launch.rs`、`cdp.rs` | `B-D4` 管道连接 |
| 网络 | `executors/browser/policy.rs`、新增 `executors/browser/proxy.rs` | `B-D5` 过滤代理 |
| 动作 | `executors/browser/actions.rs`、`builtinTools/browser.rs` | `B-D6` 敏感输入判定、`B-D8` 上传、`B-D9` 下载 |
| 会话与路由 | `executors/browser/{mod,session}.rs`、`routes/browser.rs` | `B-D7` 接管状态与交还清 `ref` |
| 审查 | `packages/bot/src/index.ts` | `upload` 登记为「对外发送或上传」；自动模式放行范围不含 `upload` |
| 前端 | `apps/desktop/web/src/components/builtinTools/browser/` | 接管 / 交还按钮、敏感输入提示、下载列表 |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md` | 同步 |

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **B1：护栏对齐** | `B-D1`、`B-D3`、`B-D6`、`B-D7` | 读过网页的回合里 `bash` 逐次确认；把本机文件内容 `type` 进网页时弹卡；密码框拒绝代填；接管期间 Agent 动作被挡、交还后旧 `ref` 失效 |
| **B2：连接面收紧** | `B-D4`、`B-D5` | 浏览器存活期间本机无新增监听端口；重绑定到回环的域名、WebSocket 与 Worker 请求均被拦截；三平台启动正常 |
| **B3：上传与下载** | `B-D8`、`B-D9` | 工作区外路径上传被拒；下载超限被拒；MCP 调用 `upload` 无提问通道时拒绝 |

每阶段的新行为若改变默认体验（如 B1 让自动模式下读网页后的高风险操作多弹卡），在预览开关 `localStorage.codaBrowserHardeningPreview` 后先行验收，再由维护者决定是否设为默认。

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/codabotAndCliHardening` | `PR-CB-15` 计划把凭据指纹外传闸门扩到 `browser` 等工具 | 与 `B-D3` 是同一件事，合并为一处实现：由先实施者落地，另一方删去重复条目 |
| `plan/sessionGoal`、`plan/subagentFork` | 污点跨回合继承 | 浏览器带来的污点同样适用跨轮与分叉继承规则 |
| `plan/remoteDesktop` | 都有「人机控制权」 | 接管状态的语义（谁持有、如何交还、交还后复检）保持一致 |

## 7. 待决事项

1. `web_fetch`、`web_search` 是否一并成为污点来源（`B-D2`）。
2. Windows 下 `--remote-debugging-pipe` 的句柄继承在 `process::Owned` 现有启动方式中的实现方式（`B-D4`）。
3. 过滤代理对 HTTP/3（QUIC）的处理：倾向以 `--disable-quic` 强制走代理。
4. `allowPrivateNetwork` 开启后，过滤代理是否仍拦截回环（倾向：回环始终拦截，只放行局域网）。
5. 自动模式下 `browser` 是否保留免授权：B1 落地后读网页即带污点，后果已受控，倾向保留。

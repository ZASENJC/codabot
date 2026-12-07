# Coda Harness（`@coda/harness`）

`@coda/harness` 是产品系列中 **Coda Harness** 的前端模块包，提供基于 `codacli` 内核（并支持经官方 ACP v1 切换本机 Antigravity / `agy` 内核）的三栏式独立编程 Agent 工作台（`/harness`）及嵌入 Coda for Work 工作区顶栏切换的 Harness 覆盖层。本包不导入任何 `apps/*` 或 `@coda/workbench` 源码；共享能力统一经宿主在加载前注入的 `HarnessHost`（`harnessHostVersion = 6`）取用。内置 Agent 的后端回合能力（`/api/agent/*`）、Git 状态/Diff/分支切换路由（`/api/harness/git/{status,diff,branches,checkout}`）、远程 VPS 路由（`/api/harness/remote/*`）与外部 ACP 路由（`/api/harness/acp/*`）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随本包下载或删除。

## 公开入口与页面结构

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/harness` | `src/index.ts` | `installHarness(host)` 安装宿主；`loadHarnessPage()` 与 `harnessPage` 导出页面组件；导出 `HarnessHost` 等契约类型 |

内部文件只经公开入口取用，`package.json` 的 `exports` 不开放深层路径。主要内部结构：

- `src/harnessPage.vue`：空态入口与三栏悬浮停靠工作区容器（对齐 `@coda/science` 三栏骨架，支持左右 12px 隐形列宽拖拽、双击复位、键盘微调与 `localStorage` 记忆、左右栏折叠展开、中右互换、右栏一键放大 `Cmd/Ctrl+Shift+M` + 滑出保活对话抽屉、非输入态按 `Space` 快速展开并聚焦会话输入框，以及 `≤ 1100px` 窄屏左右侧滑抽屉）。
- `src/leftRail/harnessLeftRail.vue`：左栏聚焦多工程与历史会话管理（顶部返回/品牌/全局搜索触发/刷新/收起、多工程支持置顶与拖拽排序且各自独立折叠展开历史会话、活跃工程折叠时固定保留当前会话、点击任意工程内会话直接切换工程与对话、子 Agent 条目、运行中脉冲指示、项目与会话均支持右键或三点按钮呼出菜单执行置顶/重命名/删除/折叠与移除、新建对话与底部设置入口；工作树工程（`worktreeProjects`，设计 §3.4）以分支图标缩进排在主工程之后，菜单多「归档工作树…」；不做本地文件树）。
- `src/harnessSearchModal.vue`：居中悬浮快速搜索面板（点击左栏搜索图标或 `Cmd/Ctrl+K` 呼出），支持顶部下拉切换「命令 / 文件 / 会话 / 工程」四类检索，会话聚合所有已添加工程并显示所属工程标签与英文短时间（支持仅当前工程筛选），文件支持快速扫描定位并在右栏打开，全程支持 `↑↓` / `Enter` / `Esc` 键盘导航。
- `src/rightInspector/harnessInspectorPanel.vue`：右栏停靠卡，分检视面与远程面，各用各的 44px 顶栏、由中栏顶栏右端的两个面板开关（远程 / 检视）切换与收起，两面顶栏最右是同一组面板动作 `dockActions.vue`（放大态唤出对话、放大 / 还原、中右互换；桌面停靠不放收起按钮，窄屏抽屉传 `closable` 显示关闭）。检视面内置「文件」（`fileInspector.vue` + `fileDirList.vue`，经宿主 `useWorkspaceFiles` 提供多标签带行号 CAS 文本/代码编辑与媒体预览，窄宽度收起目录为点击弹层选择、宽宽度左代码右目录且目录支持收起与拖拽调宽）、「变更」（`gitDiffInspector.vue` + `gitChangedList.vue` + `gitBranchPicker.vue`，经 `src/gitApi.ts` 调用 `/api/harness/git/{status,diff,branches,checkout}` 展示与切换/新建分支、范围筛选、可展开上下文且自动折行的单行号行/词级高亮 Diff 与变更文件清单，窄宽度收起清单为点击弹层切换、宽宽度左 Diff 右目录且目录支持收起与拖拽调宽，并支持一键跳入「文件」页编辑，共用 `useDirDock.ts` 持久化宽度与折叠态）、「记忆」（复用宿主 `memoryPanel` 维护工作区 `.memory/MEMORY.md`）；远程面整块交给 `remotePanel.vue`（`remote` / `remoteFiles` 两个标签值对应它的终端与文件视图，不再与检视面共用 Tab 栏）。

## 宿主契约

`src/host.ts` 的 `HarnessHost`（`harnessHostVersion = 6`）列出 Coda Harness 对宿主的全部依赖：

- 工程与文件：`workspace`（由宿主独立 Pinia store `useHarnessWorkspaceStore` 提供，持久化键 `coda.harness.projectList`，仅走 `/api/workspaces/check` 校验目录而不生成 `.coda.json`，与 Work 的 `coda.projectList` 完全隔离）、可选 `pendingDirectory`（供 Science 等其他模块转接目标目录）、`useWorkspaceFiles`、`isMediaFile`、可选 `leaseClientId`、`agentScopeKey`。
- 环境与菜单：`hostCapabilities`（`agent`）、`hasInsetTitlebar`、`isStandaloneApp`、`narrowScreen`、`appMode`、`useMenuCommand`、`exitHarness`。
- 远程 VPS 桥：`remote`，包含 `request(method, path, body?, signal?)`（路径相对 `/api/harness/remote`，解开 `{code,data,message}` 信封，失败抛带 `status`、`code` 的错误）、`stream(path, onEvent, signal)`（NDJSON 事件流，忽略空心跳行）、`revealInFileManager(path)`、`openExternal(url)`（仅 http / https），以及可选的 `onFileDrop`（订阅外壳转发的系统文件拖放）与 `startFileDrag`（H2a 起由桌面网页宿主提供，调用 `POST /stages/drag`，在拖拽会话结束时 resolve；宿主不提供时文件栏拖动行只携带远端路径文本，传输改用「下载到…」）。
- 外部 ACP 内核桥：`acp`，包含 `request(method, path, body?, signal?)`（路径相对 `/api/harness/acp`）与 `stream(path, onEvent, signal)`（单条多路复用 NDJSON 事件流），由 `src/acp/{acpApi,acpSession,acpMarkdown,acpConversation}` 使用（会话里的思考、工具调用与执行时间线由 `acpToolStep.vue`、`acpToolMeta.ts` 与共用行样式 `acpRow.scss` 渲染，与内置内核的 Harness 视图同一种行）；宿主组件一并注入 `thinkingSlider` 与 `modelIcon` 供 ACP 输入浮岛直接复用 Coda 同款思考滑块与 Gemini 品牌图标。页面启动先做轻量本机探测，仅在检测到本机已安装 `agy` 时于顶栏右侧分支选择旁常驻同高 `[ Coda | Antigravity ]` 滑块胶囊（未安装不显示；已安装未登录时 `Antigravity` 旁亮起提示点并展示居中登录引导卡；草稿态即时切核、已有历史会话直接切核新建对话，不使用弹层）；切换内核或空草稿不在左栏占坑，仅在用户真实发出请求后才出现在左栏（带 `AGY` 标识，隐藏外部无法回放历史的 Antigravity App 会话）；底部输入浮岛样式、展开/收起交互与按钮布局均与 Coda Harness 保持一致（`agy` 路径作为独立设置项收在左侧 `+` 菜单；同一菜单里有「远程 VPS 工具包」开关，对应设置 `remoteToolkit`，只影响之后新建或载入的会话），回合结束自动刷新右栏 Git 变更检视；消息流与 Coda 内核的对话同样贴底跟随（停在底部附近时回复、思考、工具步骤与权限卡带来的增高自动滚到底，往上滚哪怕一点即停止跟随，滚回底部附近、发出消息或切换会话时恢复）；会话经注入的远程工具包读过远端内容后，`agy` 权限卡带 `tainted` 提示且不再提供「总是允许」类选项；输入浮岛的盾牌按钮是权限菜单：`agy` 提供的会话模式（选定后记住，之后新建与载入的会话自动补切）加终端沙盒与「完全访问」两项进程参数（`--sandbox`、`--dangerously-skip-permissions`，默认关闭，切换需确认并重启 `agy`，见设计 `A-D12`）。
- 提示、弹窗与宿主界面组件：`toast`、`confirmDialog`、`components`（`agent`（支持 `hideMenu`、`stateChange`、`turnSettled`、`send(text)` 与会话控制方法暴露）、`settings`、`workspacePicker`、`actionButton`、`dropdownMenu`、`dropdownItem`、`modalDialog`、`popoverPanel`、`selectBox`、`selectOption`、`checkBox`、`textInput`、`memoryPanel`、`spinnerIcon`（设计规范 §11.4 的 8 辐条转圈）、可选 `harnessMark`、可选 `thinkingSlider` 与 `modelIcon`（ACP 输入浮岛复用）、可选 `glowField`（输入浮岛下的光云，设计规范 §9.4）、可选 `markdownView`（远端 Markdown 文档的只读渲染，props `content` 与可选 `resolveImage(src)`，链接点击由本包在外层接管））。

宿主实现在 `apps/desktop/web/src/lib/harness.ts`：`loadHarness()` 动态导入本包并安装宿主；Work 工作区内的 Harness 覆盖层由宿主通过 `WorkbenchHost.embeddedHarness` 转接渲染本包页面（`embedded: true`，默认收起右栏），两个模块包互不导入。

## 右侧栏与远程终端

`src/remote/` 提供页面右侧的统一侧边栏，路由与协议见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)，类型来自 `@coda/contracts/harnessRemote`：

- `rightSidebar.vue`：空态页右侧可拖宽远程侧边栏，与工作区右栏同形制的悬浮卡，里面就是 `remotePanel.vue`（`v-model:view` 为终端 / 文件，关闭按钮放进面板顶栏最右；窄屏回落弹窗），工作区三栏模式下由 `harnessInspectorPanel.vue` 的远程面承载同一块面板，共用页面顶层 `remoteSession`；中栏顶栏的远程开关与首页「连接远程 VPS」入口在 `harnessPage.vue`。
- `remoteSession.ts`：每页一个远程会话，持有主机、终端状态与唯一事件流（`GET /events` 后以 `POST /events/:streamId/subscribe` 订阅可见终端，断线指数退避重连并重新订阅取快照）；终端与连接由服务端保持，侧边栏隐藏或切换工作区不影响；收到 `term.removed` 后记下该终端，之后迟到的 `term.state`（关闭时补发的「已结束」、Agent 状态更新）与移除前发出的列表应答都不会把它加回标签栏。
- `remotePanel.vue`：远程面板，顶栏 44px 一行（`lead` 插槽、「终端 / 文件」视图切换、主机选择（连接状态点在选择框内，编辑在下拉选项里）、延迟、端口转发、「⋯」（添加主机、导入、「外部 Agent 授权…」（`toolkit/grantDialog.vue`）、断开连接），最右是 `actions` 插槽放所在面板的动作；`dragRegion` 时顶栏空白处兼作窗口拖动区）；还没有主机或未连接时两个视图共用同一个空态；终端视图依次是单独一行的会话横条（`terminalTree.ts` 按 CLI Agent 会话记录里的工作目录 `workDir`、tmux 窗格目录或起始目录判断每个终端在哪个远端工作树：终端分在不同工作树或不在左侧工程同步的工作树里时标签标出分支，点标签时该工作树已开成工程就让左侧工程跟过去，否则由 `sync/syncAlerts.vue` 的提醒卡给出「开成新工程 / 让 <工程> 改为同步它」，左侧换工程时反过来换到在其中的终端；已打开终端在前、可拖动排序（`terminalOrder.ts`，按主机记在本机），远端后台受管会话以「程序 · 目录」弱化标签在后，点击接入、× 二次确认后结束；连接、切换主机、窗口获得焦点与关闭标签后自动刷新）、最右侧 `+` 新建终端（Shell / Claude Code / Codex，`terminalOpener.ts` 让新终端在当前工程同步绑定的远端目录启动，无绑定时用主机默认远端目录，再无则远端家目录）、终端，以及贴底的同步状态条；文件视图首次切到时才挂载 `files/fileBrowser.vue`；打开或切换工程（含重启后恢复）时 `remoteSession.ts` 自动选中该工程绑定所在主机；还没有任何主机时空态直接内嵌 `~/.ssh/config` 导入列表（配置里没有主机时退回「添加主机」空态，首页「连接远程 VPS」同样先展示该列表）；`hostDialog.vue`（主机档案，凭据只写不读）、`importDialog.vue`（导入对话框）与 `importList.vue` + `sshImport.ts`（两处共用的导入列表：全选 / 取消全选，新主机默认勾选，已存在主机与配置不一致时列为「可更新」并逐项展示差异、默认不勾，未成功的条目逐条展示原因，暂不支持的配置默认收起）、`connectDialog.vue` 与 `connectFlow.ts`（指纹确认、keyboard-interactive 作答、`HOST_KEY_CHANGED` 阻断与忘记指纹）。
- `terminalView.vue`、`terminalGuards.ts`、`terminalInput.ts`、`terminalWheel.ts`、`terminalTheme.ts`、`terminalIme.ts`：xterm.js 终端（Unicode 11、WebGL 可回退），按 `term.snapshot` / `term.output` 的 `seq` 还原画面并在缺口时重订阅；吞掉光标位置、设备属性等回读查询与 OSC 52，由后端 `PtyHub` 作为唯一应答者；输入按终端单飞队列合并发送，附单调 `inputSeq` 与来源（`key` / `paste` / `mouse` / `focus`）。远端程序接管鼠标或停在备用屏时，`terminalWheel.ts` 按滚过的距离折算行数逐行补发滚轮上报或方向键（鼠标一格 3 行、触控板按行高跟手，单个事件最多一屏），补齐 xterm 6 每个滚轮事件只发一次的缺口；tmux 终端的备用屏属于 tmux、里面可能是 shell，程序没开鼠标时改发受管 tmux 的滚轮私有键，由 tmux 决定给备用屏里的程序发方向键还是进入回滚模式翻看历史；主屏本地回滚仍由 xterm 原生滚动。macOS 上按住 Option 拖动可在接管鼠标的程序里照常选中文字（Windows / Linux 为 Shift）；复制键由 `terminalView.vue` 直接写剪贴板：macOS 为 ⌘C，其他系统为 Ctrl+Shift+C、Ctrl+Insert，有选中内容时 Ctrl+C 也复制并清掉选区（没有选中时照常中断），选中后右键菜单另有「复制 / 发到 Harness 对话」。`terminalTheme.ts` 按主题配色：底色、前景与选区（品牌主色，xterm 按 30% 叠加）跟随设计 token，浅色模式另换一套对浅色底板不低于 4.5:1 的 ANSI 16 色并开启 xterm 最低对比度 4.5，远端程序按深色主题输出的真彩色文字也会压暗到可读。`terminalIme.ts` 修补 xterm 6 的中文标点输入：不带修饰键的标点与符号键不交给 xterm 按键处理，由输入法照常上屏后按实际 insertText 送出，搜狗等不报 keyCode 229 的输入法打出的全角 `？（），。` 不再变成半角或丢失；组字与 keyCode 229 仍走 xterm 自己的路径。输出里的链接都按住 Ctrl / ⌘ 点击才打开：`terminalUrls.ts`（纯文本层，找 http(s) 网址并去掉句读、判断是否指向远端本机，把 `file://` 与 `vscode://file/…` 一类编辑器链接解析成远端路径与行列）、`terminalPaths.ts`（纯文本层，找像路径的片段（含 `Makefile`、`LICENSE`、`.gitignore` 等约定的无扩展名文件名）与 `:行:列`、`(行,列)`、`", line N` 后缀，含中文粘连与 `a/`、`b/`、`@` 前缀的候选写法）与 `terminalLinks.ts`（xterm 链接提供者：合并自动折行，上一行写满到最右一列时与下一行拼起来识别 Claude Code、Codex 自己折断的长路径与长网址，宽字符按格映射；网址直接成链接，指向远端本机的先经端口转发再在浏览器打开；路径相对时依次接到 Agent 工作目录、窗格目录、起始目录，经 `files/stat` 批量核实并缓存，只给远端真实存在的文件或目录加链接；程序输出的 OSC 8 超链接同样处理，编辑器链接只在远端打开；Claude Code 等接管鼠标时，Ctrl / ⌘ 按下即在捕获阶段按缓存同步查出链接并打开，整次点击不再上报给远端程序）；`openRemoteUrl.ts`（终端链接、远端打开请求与文档链接共用：远端本机地址先转发再打开；解析远端 `BROWSER` 转交脚本发来的 OSC 7766 打开请求，用户 3 秒内点过终端才直接打开，否则在终端下方提示条等用户点「打开」）：文件在 `files/fileViewer.vue` 只读查看框里打开（行号、定位并高亮目标行；Markdown 文档默认渲染、图标按钮切回源码，识别、链接与图片解析在 `files/markdownDoc.ts`，与「文件」视图的 `filePreview.vue` 共用），目录与查看框的「在远端文件中显示」经 `files/fileReveal.ts` 切到远程面板的「文件」视图进入目录并选中。
- `ports/`：主机栏「端口转发」弹层（`portPanel.vue`：打开即经 `GET /hosts/:hostId/ports` 发现远端监听端口，当前工程远端工作区里起的服务标「本工程」在前，系统与其他用户的端口折叠；「转发」或「转发并在本机浏览器打开」、手动添加 `端口` / `主机:端口` / 粘贴的地址，× 停止并忘记）与 `portMemory.ts`（按「工程目录 → 主机」记在 `localStorage` 的 `coda.harness.remotePorts`）；`remoteSession.ts` 的 `forwardPort` / `stopForward` 统一建立与停止转发（终端端口提议同样经此记住），主机连上或切换工程时按原本机端口恢复、被占用再交给后端另选，恢复从不打开浏览器。

- 远端文件与镜像同步（H2a / H2b）：
  - `files/`：远程面板的「文件」视图（`fileBrowser.vue` 等：跟随面板顶栏选中的主机，面包屑、预览、拖入上传、`fileDragOut.ts` 拖出暂存后调用宿主 `startFileDrag`、「下载到…」与传输进度），目录右键「同步此目录到本地工作区」经 `syncEntry.ts` 的 `requestSyncDialog` / `onSyncDialogRequest` 打开同步对话框；`dirTreePicker.vue` 是通用目录树选择器（逐级懒加载、只列目录，打开时展开到当前路径，可手输路径跳转、一键回到来源的起点、在选中目录下新建文件夹），数据来自 `dirSources.ts`：`remoteDirSource`（远端整棵目录树，供同步对话框的远端目录与主机对话框的默认远端目录「浏览…」）与 `projectDirSource`（经宿主 `useWorkspaceFiles` 只列当前工程之内的目录、路径相对工程根，供同步对话框的本机目录「浏览…」）。
  - `sync/`：同步对话框与设置（`syncDialog.vue`：本机目录限当前工程之内，工程名前缀加工程内相对路径或「浏览…」工程目录树选择 / 新建，已存在按 `current`、尚不存在按 `dedicated` 落点由后端新建，与已有绑定互相包含时提示并禁止，未打开工程时只提示先打开；远端目录可手输或「浏览…」；远端是 git 工作树（或这对目录留有旧绑定的同步记录，远端不是 git 时标题为「按上次同步记录对齐」并注明按哪次删除的记录判断）时预检给出「按 git 对齐」的预计结果（从远端更新 / 删除本机旧文件 / 保留本机改动 / 两端都改了 / 已一致，悬停看样本，本机 git 是否跟随、是否领先），开启时发 `initial: "git"`，不再三选一；其余情况初始化三选一时，所选方向会覆盖某端未提交改动的在选项旁与选中后点名警告；对话框末尾说明新绑定为单向镜像；`syncSettings.vue`，含「单向镜像（推荐）/ 实时双向」选项与适用场景）、状态条（`syncStatusBar.vue`：贴在远程终端视图底部，像 IDE 状态栏一样不加底板，提醒卡在它上方，「⋯ 更多」与「工作树 ▾」向上展开；打开了工程时只显示当前工程（含其子目录，按 `syncStore.forProject`）在该主机上的绑定，只占一行：状态点、短标签（当前工程名，落在子目录时为「工程名/子目录」⇄ 主机:目录名，完整路径在悬停提示）、可点即交接的「本机写 / 远端写」写者标记、越权写 / 冲突 / 待审 / 待推回计数，右侧只有构建、暂停 / 继续与「⋯ 更多」三个图标按钮，在左侧打开、查看远端 Git 改动、在文件管理器打开、回收站与同步设置收在「更多」菜单；远端是 git 仓库时显示 `worktreeMenu.vue`「工作树 ▾」下拉，点选后先说明影响再确认切换，切换与忽略经 `worktreeSwitch.ts`；下拉里的「在新工作树中开发…」与每行的「在新工程中打开 / 打开工程」经 `worktreeProject.ts` 建立工作树工程并切过去，可在新工作树新开远端终端）、详情面板（`syncDetail.vue`：计数、传输进度、「自动合并 N」行，悬停列最近 5 条；待审页在远端是 git 仓库时按「远端已提交（分支@提交）/ 远端未提交的改动」分组，每组可一次确认；冲突页每项标出两端修改时间、远端是否已提交（分支@提交与提交时间）与较新的一端，推荐对应的处理按钮，展开时给出本机版本最接近的远端提交，两项以上远端较新时可「采纳远端较新的 N 项」）、提醒卡（`syncAlerts.vue`：熔断、本机熔断、冲突、待审、「把写者交回远端？」提示、远端新建工作树的「在新工程中打开… / 切换过去… / 忽略」、「远端有 N 个新提交」的「拉取并跟上」（本机落后时本机 git 跟到远端提交，本机领先时只取入并用警告说明））、归档对话框（`archiveDialog.vue`：只归档本机 / 两端归档，远端有未提交改动时确认存入 stash；由左栏工作树工程的「归档工作树…」打开，成功后页面切回主工程并移出列表）、`diffView.vue`、过滤与构建预设编辑器；顶栏工程切换器同样显示写者端。
  - `helperCard.vue`：可选远端助手的主机级同意卡（用途、体积、存放位置、随会话退出且不常驻，「允许」或「不使用」按主机保存）。
  - `git/`：远端 Git 改动只读审阅窗口（`gitReview.vue`：按暂存 / 未暂存 / 未跟踪分组、差异按纯文本着色并提示截断与二进制、可刷新），入口为文件栏目录右键与空白处的「审阅 Git 改动」及同步状态条。
  - `jumpPath.ts` 与 `hostDialog.vue`：默认远端目录在主机已连接时可「浏览…」选择；多跳 `ProxyJump` 的路径显示（「连接路径：经 A → B → 本主机」，主机下拉与状态提示同样展示）与只列不会成环、不超过 4 跳的跳板候选。
- `toolkit/`：远程工具包对外开放（设计 [`docs/harnessRemoteToolkitDesign.md`](../../docs/harnessRemoteToolkitDesign.md)）。`approvalStack.vue` 是外部授权收件箱：agy 会话与对外 MCP 授权需要主人授权时，卡片经远程事件流的 `toolkit.approval` 到达、经 `Teleport` 挂到 `body` 在窗口右下角堆叠（来源、问题、可展开的工具参数，最多显示 3 张；Work 收起 Harness 覆盖层或退到后台时只要嵌入页仍挂载就照样可见），作答经 `POST /toolkit/approvals/:approvalId`，`toolkit.approvalResolved` 撤卡；主页面与工作台嵌入页同时挂载时只显示后挂载的一份。`toolkitStore.ts` 持有待批列表（`hello` 时清空，由后端补发），`toolkitApi.ts` 封装收件箱与授权管理路由。agy 在线且开启注入、或已有对外授权时，`harnessPage.vue` 常驻远程事件流，否则外部调用会因无人接卡被拒。
- 宿主契约版本为 `harnessHostVersion = 6`（v3 加入通用 `remote` 桥，v4 在 `components` 加入 `checkBox`，v5 融合三栏工作台新增 `useWorkspaceFiles`、`isMediaFile`、`pendingDirectory`、`leaseClientId`、`narrowScreen`、`confirmDialog`、`dropdownMenu`、`dropdownItem`、`popoverPanel`、`textInput` 及会话控制方法，v6 新增 `acp` 外部 ACP 内核桥与 `HarnessAgentHistory.kernel`，与 `crates/codaHarness` 的 `expectedHostVersion` 同步）；H1a-2 的历史、文件上传、探针、痕迹与转发请求以及 H1b 的收回请求、H2a / H2b / H3 的文件栏、镜像同步、远端助手同意与 Git 审阅请求复用同一 `request` / `stream` 桥（`onFileDrop` 与 `startFileDrag` 为可选成员，宿主缺省时对应能力自动关闭）；H2a 给 `AgentHandle` 增加可选成员 `send(text)`（向左侧当前对话代发消息，对话正忙或输入框有未发送草稿时拒绝），供「同步并在本地构建」与「发到 Harness 对话」使用。

## 构建与签名包

- **打包（开发模式）**：桌面开发模式直接以源码打包本包，宿主 `lib/harnessSource.ts` 动态导入 `@coda/harness`；线上 Web（`--mode web`）绝不打包或提供本包（`lib/harnessUnavailable.ts`）。
- **按需下载（桌面正式构建）**：设置 `CODA_WEB_HARNESS=installed` 时，宿主不打包本包，`lib/harnessSource.ts` 替换为 `lib/harnessInstalled.ts`，从本机 `/api/harness/files` 加载已验签的 `harness.js` 与 `harness.css`，并复用 `window.codaWorkbenchHost` 共享运行时依赖。
- **发布与验签**：`apps/desktop/shell/scripts/publishRelease.ts` 调用 `packHarness.ts` 构建并签名 `harness-<版本>.{js,css,sig.json}`（`kind: "harness"`、`hostVersion: harnessHostVersion`），与桌面更新共用同一把 Ed25519 密钥；服务端在 `crates/codaRuntime/src/routes/workbench.rs`（基于 `coda_core::update::verifyModule`）验签并托管至 `<数据目录>/harness/`。

## 常用命令

- `bun run --cwd packages/harness typecheck`：独立类型检查。
- `bun run --cwd packages/harness build`：构建 IIFE 产物到 `build/harness/`。

## 相关规范

- [设计规范 v3.0 §11.11 Coda Harness](../../docs/designSystem.md)
- [产品系列与模块架构](../../docs/productFamily.md)
- [Harness 远程 VPS 侧边栏、原生 TUI 操控、人机同控与工作树镜像立项设计（H0.3；H1a-1 至 H3 已合入）](../../docs/harnessRemoteDesign.md)
- [Harness 远程工具包开放设计（T1–T4 已合入）](../../docs/harnessRemoteToolkitDesign.md)
- [Harness 外部 ACP 内核接入（首期 Antigravity / `agy`）立项设计](../../docs/harnessAcpDesign.md)
- [仓库模块边界](../../AGENTS.md#模块边界)
- [Work 工作台说明](../workbench/readme.md)

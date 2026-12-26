# Harness 远程与外部内核

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 远程 VPS

- Harness 远程 VPS 侧边栏（`crates/codaHarness/src/remote/`、`packages/harness/src/remote/`，设计见 `docs/harnessRemoteDesign.md`）：`/api/harness/remote/*` 全部路由（含 GET 与事件流）经 `routes/guard.rs` 的 `strictLocal` 严格本机守卫，接力与配对设备一律 `403`，不进对外 `/mcp`；连接层显式拒绝服务端发起的转发、agent 与 X11 通道，不实现 `-A` / `-R`；指纹变更硬阻断。
  原生工具组 `harnessRemote`（`vps*` 工具）对本机主人的页面对话回合展开，另经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（见[工具化与 MCP](./tools.md)）；开新终端、申请接管、借用主人正在控制的终端、代答远端权限类对话框一律弹主人授权卡（自动与完全放行模式也不免），真人在接管期间按任意键立即收回且该键不发往远端；读过远端终端或命令输出的回合启用污点护栏（本机高风险操作逐次确认；完全访问模式下只对远程联调来信回合生效）与本机内容外传闸门。
  工作树镜像的信任门：镜像目录内有主人尚未确认的远端可执行配置或 Agent 指令文件改动时，本机 `bash` 运行前必弹 diff 卡（不受权限模式与「本轮都允许」豁免，拒绝或无提问通道即拒绝执行，模型不得绕过），「变更」页的提交会运行仓库钩子，有待审项时同样拒绝（不弹卡，回同步面板审阅），根目录 `AGENTS.md` 待审时本回合不载入；`vpsSyncHandoff` 的 `to=remote` 每次弹主人卡并列出要推送的提交，`to=local` 切换分支或改用远端历史时同样弹卡，`vpsWorktreeOpen`（新建工作树工程）每次弹主人卡。
  可选远端助手只在主人按主机明确同意后才下载、上传与运行（缺省不使用），仅经 SSH `exec` 通道 stdio 运行、随会话退出、不常驻、不开端口，且每次上传与启动前核对签名包的 SHA-256。远程联调（`docs/harnessRemoteLinkDesign.md`）默认关闭、由主人按同步绑定开启：通道由本机经助手发起（助手只在远端 `run/` 下监听本账号可连的 Unix 套接字），不实现 `-R`；远端只能读写该绑定的本机工作区（`.git/`、硬排除与密钥类文件除外，信任门清单不可写），本机命令默认逐条弹主人卡且主人不在即拒绝，主人可按绑定改为「智能允许」（规则先判、其余交给主人选定的判断模型，模型出错或超时一律弹卡）或有时限的「完全访问」（到期降级），硬性禁止在任何模式下都拒绝，删除目标不确定、待审项与隐藏字符在完全访问以外的模式必弹卡（`L-D13`），来信回合从第一步起带污点、只能操作来信所在主机，回复过外传闸门；联调状态只在内存，断线、停止、绑定删除或退出即失效。

## ACP 和本地内核

- **Harness 可信接力**：Harness 仅经 `/api/harness/relay/*` 允许已核验同账号的原生设备申请逐台授权。与 [Bot 设备](./bot.md#主工作机与对话同步)分开批准和撤销。电脑本机核对校验码，可随时收回或撤销。只有持有获批设备私钥且控制当前会话的用户才能输入和处理单次授权。持有获批设备并控制该会话的手机可以切换权限模式（含所有会话共用的 Coda 权限模式）、终端沙盒和完全访问，暂存、提交与切换工程的 Git 分支（HD-D13），处理含「始终允许」在内的授权选项，使用电脑自定义供应商的模型，并可发起内核登录，需要浏览器的步骤在电脑完成（[接力直达](../harnessRelayDirectDesign.md) HD-D11）。主机档案、SSH 凭据和首次指纹确认留在电脑，凭据不离开电脑。外部会话的归档表存在电脑设置里两端共用，只经专用路由与接力 `archive` 动作写入。原始 ACP、VPS、MCP 接口不放宽，未经账号验证的配对设备不可用。


- Harness 外部 ACP / 本地内核接入（`crates/codaHarness/src/acp/`、`crates/codaHarness/src/codex/`、`packages/harness/src/acp/`，设计见 `docs/harnessAcpDesign.md` 与 `docs/harnessDshDesign.md`）：原始 ACP 路由仅限桌面端 Coda Harness 会话面板，可信设备仅经上文独立接力接口访问（Bot 仅复用 Rust 适配，独立授权见 [Bot 单聊](./bot.md#单聊本地内核)），按供应商各建一个中枢（`agy`、`dsh`、`codex`，同一组路由以 `?vendor=` 区分，会话、设置与持久化文件互不相通）。
  `agy` 经本机未修改的官方 `agy acp` / `agy usage --json` 公开参数白名单运行（由 `coda_core::supervisor::processGroup` 托管进程组 / Job Object）；`initialize.clientInfo` 如实申报 `Coda Harness`，严禁伪装白名单 IDE、严禁读取或提取任何 `~/.gemini*` 凭据（凭据零接触，认证完全委派 `agy` 官方流程）、严禁接入 `modelProxy` / `offlineProviders` 用作模型代理；`/api/harness/acp/*` 全部路由（含 GET 与事件流）列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，不进对外 `/mcp`，默认不附 `--dangerously-skip-permissions`（只在主人于权限菜单亲手开启「完全访问」并确认风险后附加，`A-D12`）；`agy` 用自身原生工具，Coda 只经 ACP 公开字段 `mcpServers` 注入随会话授权的远程工具包（`A-D11`，设置项 `remoteToolkit`）、Coda for Work 协作空间工具包（设置项 `workspaceToolkit`，见 `docs/workWorkspaceToolkitDesign.md` §6）与桌面受控浏览器工具包（设置项 `browserToolkit`，`coda-browser`，复用宿主原生 `NativeBrowserBridge` 并在调用后触发会话污点），不桥接其他内部工具；前端默认按本机 `agy` 探测结果在顶栏切换条展示 Antigravity 图标入口（与 Coda、常驻远程 Claude Code 图标入口并列）。
  `dsh` 只启动用户自行安装或经主人确认由 Coda 安装、未修改且在支持版本表内的版本（会话参数只有 `--version`、`--profile acp`、`--patch <覆盖层>`，进程只追加 `DSH_TELEMETRY_DISABLED=1`），`initialize.clientInfo` 同样如实申报；严禁读取 `DSH_HOME` 下的凭据、`.env` 与档位配置，只读 `sessions/` 下的会话日志用于展示，以及各 profile 与已装插件的 `package.json` 用于插件管理，不直接写用户配置；模型路由插件只在本次启动经覆盖层加载，覆盖层只含一次性引导令牌、就绪即删；完全访问是 `dsh` 自己的权限预设，须主人亲手选择并确认，Coda 不代答授权；认证、额度、分叉与提问对 `dsh` 返回 `404 ACP_UNSUPPORTED`；前端按本机 `dsh` 探测结果展示 DeepSeek 图标入口。
  `codex` 经官方内置 `codex app-server --stdio`（JSON-RPC 2.0 over stdio，由 `coda_core::supervisor::processGroup` 托管）按宽松版本策略探测运行，同样如实申报 `initialize.clientInfo = Coda Harness`、零接触 `~/.codex/` 凭据且不改写用户 `config.toml`；按工程维护原生与 Coda 模型桥双通道进程（模型桥运行令牌只经进程环境变量 `CODA_CODEX_BRIDGE_TOKEN` 传入并由 `shell_environment_policy.set` 在子 shell 里置空），MCP 工具包经单线程 `config.mcp_servers` 注入，污点会话剥离授权卡「总是允许」选项，完全访问预设（`danger-full-access`）仅限当前会话、不持久化；前端仅在本机轻量探测到 `codex` 时在顶栏切换条展示 Codex 图标入口。

- **本机内核管理**（`crates/codaHarness/src/kernels/`、`crates/codaRuntime/src/routes/harnessKernels/`，设计见 `docs/harnessKernelManagerDesign.md`）：安装、更新、切换与插件变更都由主人在本机桌面窗口逐次点击确认，不自动更新、不提权、不修改内核程序、不碰凭据。
  `/api/harness/kernels*` 列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，不经接力、模型工具或对外 `/mcp` 开放。页面只能传内核、动作、支持表内的版本与插件名，程序、参数和下载地址由后端决定。
  来源只有官方安装脚本、npm 官方源（可选 npmmirror）、Homebrew 与固定 SHA-256 的 Node.js。已有程序按原安装方式更新，判断不出来源或目录不可写时不动。有回合在运行时不替换原位置的程序，替换期间占住程序、不启动新进程，退出应用时等替换完成。
  插件只经 `dsh plugin --profile acp` 增删；不提供不兼容插件的强制放行，安装脚本默认拦下，主人单独确认后只放行该次报告的包（`pnpm` 会记住，确认框须写明以后不再询问）。日志去掉令牌与地址里的账号。

## SSH 凭据与同步

- **Harness 远程 SSH 凭据**：私钥正文、密码与口令只存系统钥匙串作用域 `harnessSsh`（`coda_core::credentials::Vault::harnessSsh`），磁盘只留不透明句柄（`<data>/harness/sshHosts.json`）与服务器指纹（`knownHosts.json`）；同步元数据在 `<data>/harness/syncBindings/`（绑定索引、状态库、基准内容、冲突版本与本机回收目录，均在项目目录之外，不同步 `.git`），删除绑定时留存的同步记录在 `<data>/harness/syncRecords/`（30 天），对外 MCP 授权在 `<data>/harness/toolkitGrants.json`（只存令牌摘要），拖出暂存在 `<data>/harness/dragCache/`，可选远端助手包在 `<data>/harnessAgent/`，跨 App 同步绑定锁在用户级共享状态目录的 `coda-shared/syncBindingLocks/`（不在任何产品数据目录或项目目录内）；钥匙串不可用时直接报错，不降级为明文。
  `~/.ssh/config` 与 `~/.ssh/known_hosts` 只读参考，绝不写入。远端写入范围仅限 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/`（含上传、同步暂存区、远端回收目录与助手目录）、受管 tmux socket （`tmux -L coda-harness -f /dev/null`）与主人授权的推送（写进同步仓库的 `coda-local/*`，能快进时更新其工作区），不读取或修改用户的 `~/.tmux.conf` 与其他远端文件。

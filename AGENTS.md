本规范适用于整个仓库，是全仓最高优先级的唯一总纲硬性约束；与其他文档冲突时一律以本文件为准。客户端 Rust 模块、跨语言契约与插件体系的唯一技术规范白皮书为 [`docs/developerWhitepaper.md`](docs/developerWhitepaper.md)。新对话与每次任务开始前必须先读 [`docs/docMap.md`](docs/docMap.md)，按任务类型确定必读文档。维护者的生产运维与发布机器规则不在本仓库：本机存在同级目录 `../codaOps/` 时，开工前另读其中的 `AGENTS.md`。

本文只写约束与边界，实现细节以各节标注的领域文档为准。

# 开发规范

## 文档先行、实时同步与唯一性

- **一次开发，多端同步**：共享业务、授权与功能状态在宿主维护，接口按[白皮书](docs/developerWhitepaper.md)的 C4 清单和共享 Schema 生成 Rust、TypeScript、Swift 类型。每次功能变更须同步所有适用端及其说明，UIKit 与 Vue 各自原生呈现。平台未支持项明确记录，不能仅靠隐藏界面实施权限。iOS 跟随统一版本与说明，单独签名、按需本地导出，不自动上传。
- **变更前必先读文档**：任何功能新增、更新、重构或接口/契约变更前，先按 [`docs/docMap.md`](docs/docMap.md) 阅读本规范、目标主文件夹与模块的 `readme.md` 以及对应领域的唯一规范文档（客户端 Rust 与插件读 [`docs/developerWhitepaper.md`](docs/developerWhitepaper.md)、前端视觉读 [`docs/designSystem.md`](docs/designSystem.md)、产品归属读 [`docs/productFamily.md`](docs/productFamily.md)），核清模块边界与既有约束后再编码。
- **更改后实时更新文档**：功能更新、重构或行为/契约/目录变更后，在同一次改动中修改或补齐受影响的主文件夹 `readme.md`、子包/crate `readme.md`、领域规范与文档索引，严禁源码已改而文档滞后。
- **规则唯一、清理过期**：同一领域的现行规则只保留一份权威文档；各文件夹 `readme.md` 只说明本目录职责、公开入口、运行边界与常用命令，并链接到对应规范，不复制第二份规则。每次变更顺手更正过期表述；被取代的旧规范、阶段规划与一次性排查记录直接删除（维护者需要留存时移入私有运维仓库），严禁新旧两套规则并存。
- **只写已验证的结论**：文档中不得把未验证的平台、构建或付费生成写成已通过。

## 公开仓库内容边界

- 本仓库公开：代码、注释、文档、提交说明与推送的标签说明都不写主机别名与 IP、本机或服务器路径、凭据与密钥标识（含 Access Key ID、账号 ID）、生产数据与运行记录、合作方私有源码位置与商务信息，也不署 agent 名称。这些内容只放维护者私有运维仓库。
- 维护者专用脚本需要的主机、目录与凭据一律经环境变量读取，不在源码里写死。

## 命名与代码风格

- 实现简洁直接：少嵌套、无冗余分支、无不必要抽象；函数小而聚焦，只在复用或可读性有明确收益时抽取。优先复用已有工具函数与 Store 方法。
- **一律小驼峰**：自有变量、函数、ref、计算属性、事件处理函数、常量（不用全大写）、DOM 类名与样式选择器（SCSS 按 DOM 结构嵌套）、**所有新建文件与文件夹**（含组件文件，如 `showBox.vue`、`editorPanel/`）。禁止短横线、蛇形、帕斯卡、全大写文件名；仓库中已有例外不作参考。
- **模板标签禁止大驼峰**：自有组件的本地绑定名与标签用小驼峰（`import showBox from "./showBox.vue"` → `<showBox />`）；第三方组件优先用短横线标签（`<el-button />`、`<vue-flow />`）。
- **组件属性一律小驼峰**（含第三方组件、静态属性、动态绑定和具名 `v-model` 参数）：`showArrow`、`:nodeTypes`、`v-model:snapEnabled`，不写 `:node-types`。只有 Vue 语法与 HTML 标准强制的名称保留原写法：`v-if`、`v-model`、`aria-label`、`data-*` 等。
- 第三方导入保留原始导出名（`import { ElButton } from "element-plus"`），不为改大小写加 `as` 别名，名称冲突时才用别名。类型名按 TS 习惯命名；自动生成的声明文件不手改。
- `.vue` 顶层区块顺序固定为 `<template>` → `<script>` → `<style>`。
- **Rust**：源文件优先用单个小写单词（如 `window.rs`），多个词时用小驼峰；目录用小驼峰（如 `crates/codaCore`），Cargo 包名按 Cargo 惯例（如 `coda-core`）；`Cargo.toml`、`Cargo.lock` 等工具约定文件名保留原名。客户端 crate 统一在根 Cargo workspace 显式登记、共用根锁文件。

## 模块边界

### 仓库组织与产品

- **核心应用与外部服务边界**：本仓库按 `apps/desktop/{shell,web,mobile,updateServer}`（客户端外壳、统一前端、Android 移动端与本地更新服务）、`apps/ios`（iOS / iPadOS 原生应用）、`apps/lite/server`（线上 Web 后端）及独立边缘 Cloudflare Workers（`apps/relay`、`apps/site`、`apps/workspace`、`apps/news`、`apps/feedback`、`apps/telemetry`）组织；顶层 `deploy/` 仅存放用户自部署标准基础设施模板（如 `deploy/selfHostedTurn/` 远程控制自建 coturn 模板），不含二进制产物、不入客户端安装包。在线 OIDC 身份认证服务与 `/v1` 模型网关是独立外部服务，与本仓客户端、`apps/lite/server` 及 `apps/relay` 只经标准 HTTP / OIDC 接口交互。仓库内各应用互不穿透源码；云端 Bun 服务端的路由生成、响应格式、校验中间件与多语言复用 `@coda/server-kit`，前后端共享契约与工程清单放 `@coda/contracts`，跨端音乐目录与歌词服务放 `@coda/music-server`。
- **产品系列**（详见 [`docs/productFamily.md`](docs/productFamily.md)，新代码归属按该文档第 5 节确定）：
  - **组成**：**Coda Bot**（全平台个人 Agent，产品主体，不可关闭或删除）；**Coda Harness**（面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；经 ACP 内核接入本机 DeepSeek Harness，旧 DSH 兼容层不恢复）；**Coda for Work**（工作台画布、工作管理与协作空间，仅桌面；画布协作先限定为单人跨设备，团队协作空间采用离线本地与自建 Cloudflare Worker `apps/workspace` 双形态）；**Coda for Science**（面向科研，仅桌面，在本仓库单独立项）；**Coda News**（面向 AI 编程间隙的科技/AI 资讯伴侣，N1 作为 Coda Bot 桌面内置模块，不在移动端、线上 Web 或独立桌面 App 安装资讯模块，iOS 通过接力操作桌面资讯）。
  - **产品 ID**：`bot`、`harness`、`work`、`science`、`news`，新代码、设置键、路由与签名包 `kind` 都用这组 ID（`cli` 只作终端程序发布产物的签名 `kind`；`news` 在 N1 为桌面内置模块，N2 补齐签名包 `kind: "news"`）。Work 前端包沿用 `@coda/workbench`、`kind: "workbench"` 与 `settings.workbench`，路由为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间）。
  - **两种安装形态**：Harness、Work、Science 都可作为独立桌面 App 安装，也可作为模块装进 Coda Bot；两者共用同一套外壳源码与 Rust 核心，按构建档组装，不为独立 App 另写宿主、账号、审查或更新实现；同机共存时工程占用须跨 App 生效。
  - **一级入口与模块启停**：Coda Bot 里一级入口依次为 Coda、Work、Harness、Science、News（模块已安装且启用才出现）。每个模块可单独关闭（只管界面）或删除（删除前端包，保留工程、会话与设置；News 在 N1 支持「设置 → 模块」开关隐藏）；模块的后端能力一律常驻宿主，不随模块删除。
  - **模块与签名**：模块包之间不互相导入，联动经宿主转接；下载的模块包与 Coda 同版本、用同一把更新密钥签名并以 `kind` 区分；独立 App 的更新用同一把密钥，签名须绑定 App 身份，不能互相冒用。
  - **codacli 内核**：codacli（上游仓库 `Waitforw1nd/codacli`，原名 NoHumanCode；当前 Cargo 依赖固定在其 fork 的指定提交，见 `crates/codaKernel/readme.md`）是系列共用 Agent 内核，不单列为产品、没有一级入口；在 Coda Bot 与独立 App 里以进程内链接融合进宿主、接替 pi，不可关闭或删除。Tauri 桌面共用 `codacli`，开发者设置显示内核状态并提供旧会话转换；`settings.agent.kernel` 的旧值只作兼容。模型路由、工具注册与 `reviewToolCall()` 审查、会话存储与身份仍由宿主负责；内核能力只在 codacli 仓库实现，本仓库只写适配。它的终端程序即 Harness 的 CLI 形态，在终端直接调用，沿用统一发布链路分发并另发 npm 包。唯一的外部内核例外是桌面端 Coda Harness 的可选本地内核接入（官方 `agy acp`、本机 DeepSeek Harness `dsh --profile acp` 与本机 Codex CLI `codex app-server --stdio`，详见下文“工作台、Harness 与 Science 模块包”、`docs/harnessAcpDesign.md` 与 `docs/harnessDshDesign.md`），仅限桌面主人的交互式编程会话，包括经逐台批准的可信接力。不得用于后台任务；`agy` 不接任何模型代理，`dsh` 经内嵌的「Coda 模型路由」插件与宿主本机模型桥使用 Coda 账号模型与自定义模型（凭据与协议转换只在 Rust，插件只做传输），`codex` 在保留自身原生登录/模型的同时可经宿主本机模型桥（OpenAI Responses `/codex/v1/responses`）使用 Coda 账号模型与自定义模型（凭据同样不出 Rust）。
  - **设备支持**：iOS / iPadOS 26 起使用 `apps/ios` 原生 UIKit 和单 Rust 宿主，本机支持独立对话、群聊与记忆，电脑 Bot 手动切换。四个模块入口只访问电脑，Work 限协作空间。Android 保持卡牌舞台与本机单聊。详见[原生 iOS 设计](docs/iosNativeDesign.md)。
  - **兼容标识**：前端 `appMode` 统一为 `"bot" | "work" | "harness" | "science" | "news"`（旧本地存储 `"harness"` 自动迁移为 `"work"`）；Coda 工具名 `openInHarness` 保留以兼容会话历史（职责是在 Work 中打开工程）；旧设置 `codaWork.harness` 仅作老用户升级维护 Harness 模块包的兼容线索，不再用于切换 harness。
- **Rust 优先**（详见 `docs/productFamily.md` 第 3.3 节、[`docs/developerWhitepaper.md`](docs/developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](docs/nativeToolsAndRustBuildDesign.md)）：
  - 客户端各产品（Tauri 桌面、Android 与原生 iOS）的后端、内核与**内置工具**统一用原生 Rust 实现；客户端遗留 Bun 后端（`apps/desktop/server`、`packages/mcp`、`packages/dshHarness` 及 v1 工具插件构建）与桌面 DSH 兼容层已退役，不得恢复。唯一的非 Rust 例外是随桌面内嵌的 `dsh` 插件「Coda 模型路由」（`crates/codaHarness/assets/dsh/codaModelRouter.mjs`）：它运行在用户自己的 `dsh` 进程里，只做与模型桥之间的传输，不含业务逻辑、模型协议代码与凭据，不读写磁盘；`dsh` 只认 JS 插件且 Rust 原生扩展须随 `dsh` 版本逐平台编译，理由见 `docs/harnessDshDesign.md` §5.2。新增客户端业务与内置工具的后端一律写在 Rust crate，严禁在 `packages/tools/*` 新建 TS 工具包；内置工具专属前端 `.vue` 卡片与配置面板放 `apps/desktop/web` 按需懒加载。
  - 宿主无关的纯策略 TS（`packages/bot`）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `crates/codaPluginHost` QuickJS 中运行。
  - 客户端运行时与独立 App 均不打包 Bun。去 Bun 路线见 `docs/nativeToolsAndRustBuildDesign.md`：R1–R3 已完成（`build.rs` 由纯 Rust `codaBundler` 转译打包，内置工具全量原生化）；R4–R5（新建 `crates/codaTask` 以 `cargo xtask` 接管客户端脚本）尚未落地，`apps/desktop/shell/scripts/` 等现有开发、构建与发版脚本仍由 Bun 运行。客户端代码、脚本与 `build.rs` 严禁新增 `Bun.*`、`bun:*`、`@coda/file/bun`、`@types/bun` 或调用 `bun`。
  - 云端服务端与边缘 Worker（`apps/lite`、`apps/relay`、`apps/site`、`apps/workspace`、`apps/news` 等）继续用 TypeScript / Worker 原生运行。
- **外部项目只作参考**：技术栈与仓库保持统一（客户端宿主、内置工具与构建发版工具链用 Rust，云端服务端用 Bun/TypeScript/Express，桌面、Android 和 Web 前端用 Vue，iOS 用 Swift / UIKit，内核用宿主选定的内核）；外部项目按本规范重写，不搬运其目录、依赖与锁文件。

### 工作台、Harness 与 Science 模块包

详见 [`docs/moduleBoundaries.md`](docs/moduleBoundaries.md)。

- **包与职责**：Work 前端（`/work` 首页、`/workbench` 画布工作台与文件面板、`/workspace` 协作空间）在 `packages/workbench`（`@coda/workbench`）；Harness 前端（独立编程 Agent 页）在 `packages/harness`（`@coda/harness`）；Science 前端（论文工作区入口、三栏文献/圆桌/对照图表工作区）在 `packages/science`（`@coda/science`）；News 前端（`/news` 三栏刊物台与全局伴随抽屉）在 `packages/news`（`@coda/news`）。宿主 `apps/desktop/web` 只保留 Coda 与多方共用组件。各模块的后端能力（`/api/agent/*`、插件、工作区文件、`/api/workspace/*`、`/api/science/*`、`/api/news/*` 等）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随前端包下载或删除。
- **加载与隔离**：宿主只经 `apps/desktop/web/src/lib/workbench.ts` 的 `loadWorkbench()`、`lib/harness.ts` 的 `loadHarness()`、`lib/science.ts` 的 `loadScience()` 与 `lib/news.ts` 的 `loadNews()` 加载各自公开入口，不导入内部文件。模块包互不导入、不导入 `apps/*`，共享能力只经加载前注入的 `WorkbenchHost` / `HarnessHost` / `ScienceHost` / `NewsHost` 取用（安装版全局桥 `moduleBundleInstalled.ts` 挂载按需模块包宿主），契约变化两边同改。Coda 不依赖模块包内部实现，只经页面控制接口调用。
- **打包与下载**：桌面 Coda Bot 正式构建不打包三个按需模块包（`CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed`），按需从主更新源下载与 Coda 同版本的签名包（同一把更新密钥，`kind` 分别为 `"workbench"`、`"harness"`、`"science"`；`news` 在 N1 作为桌面内置模块打包，N2 补齐签名包下载），不得为下载另建信任根或放宽验签。开发模式直接打包；独立桌面 App 按 `CODA_APP_PRODUCT` 内嵌对应模块前端并停用其他模块。线上 Web（`--mode web`）**绝不打包也不提供 Work / Harness / Science / News 四个模块包**，只保留 Coda Cloud 与跨端接力入口。
- **关闭与删除**：三模块均可在「设置 → 模块」下载、删除与关闭（`settings.workbench.enabled`、`settings.harness.enabled`、`settings.science.enabled`，缺省开启），其他 Coda 与 Work 能力不受影响。
  - Work：后端 `isWorkbenchInstalled()` / `workbenchInstalled` 与前端 `workbenchAvailable` 语义沿用；开关只管 Work 界面，关闭前先按工作台离开守卫保存并释放占用；关闭后已下载的工作台仍供 Coda 后台操作，未下载或删除后不提供。
  - Harness：关闭或删除前先离开 `/harness`（页面留在后台时经 `registerHarnessLeaveGuard` 确认暂停进行中的对话后卸下），只隐藏入口并保留工程与会话。
  - **Harness 可信接力**：仅 `/api/harness/relay/*` 允许已核验同账号的原生设备申请逐台授权。电脑本机核对校验码，可随时收回或撤销。只有持有获批设备私钥且控制当前会话的用户才能输入和处理单次授权。可用电脑内核已登录的原生模型和 Coda 账号模型。主机配置、SSH 凭据、内核登录、电脑自定义供应商和完全访问设置留在电脑。原始 ACP、VPS、MCP 接口不放宽，未经账号验证的配对设备不可用。
  - Harness 远程 VPS 侧边栏（`crates/codaHarness/src/remote/`、`packages/harness/src/remote/`，设计见 `docs/harnessRemoteDesign.md`）：`/api/harness/remote/*` 全部路由（含 GET 与事件流）经 `routes/guard.rs` 的 `strictLocal` 严格本机守卫，接力与配对设备一律 `403`，不进对外 `/mcp`；连接层显式拒绝服务端发起的转发、agent 与 X11 通道，不实现 `-A` / `-R`；指纹变更硬阻断。原生工具组 `harnessRemote`（`vps*` 工具）对本机主人的页面对话回合展开，另经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（见下文「工具化与 MCP」）；开新终端、申请接管、借用主人正在控制的终端、代答远端权限类对话框一律弹主人授权卡（自动与完全放行模式也不免），真人在接管期间按任意键立即收回且该键不发往远端；读过远端终端或命令输出的回合启用污点护栏（本机高风险操作逐次确认；完全访问模式下只对远程联调来信回合生效）与本机内容外传闸门。工作树镜像的信任门：镜像目录内有主人尚未确认的远端可执行配置或 Agent 指令文件改动时，本机 `bash` 运行前必弹 diff 卡（不受权限模式与「本轮都允许」豁免，拒绝或无提问通道即拒绝执行，模型不得绕过），根目录 `AGENTS.md` 待审时本回合不载入；`vpsSyncHandoff` 的 `to=remote` 只要有待推回内容就弹主人卡，`vpsWorktreeOpen`（新建工作树工程）每次弹主人卡。可选远端助手只在主人按主机明确同意后才下载、上传与运行（缺省不使用），仅经 SSH `exec` 通道 stdio 运行、随会话退出、不常驻、不开端口，且每次上传与启动前核对签名包的 SHA-256。远程联调（`docs/harnessRemoteLinkDesign.md`）默认关闭、由主人按同步绑定开启：通道由本机经助手发起（助手只在远端 `run/` 下监听本账号可连的 Unix 套接字），不实现 `-R`；远端只能读写该绑定的本机工作区（`.git/`、硬排除与密钥类文件除外，信任门清单不可写），本机命令默认逐条弹主人卡且主人不在即拒绝，主人可按绑定改为「智能允许」（规则先判、其余交给主人选定的判断模型，模型出错或超时一律弹卡）或有时限的「完全访问」（到期降级），硬性禁止、删除目标不确定、待审项与隐藏字符在任何模式下都不免（`L-D13`），来信回合从第一步起带污点、只能操作来信所在主机，回复过外传闸门；联调状态只在内存，断线、停止、绑定删除或退出即失效。
  - Harness 外部 ACP / 本地内核接入（`crates/codaHarness/src/acp/`、`crates/codaHarness/src/codex/`、`packages/harness/src/acp/`，设计见 `docs/harnessAcpDesign.md` 与 `docs/harnessDshDesign.md`）：内核运行在桌面端 Coda Harness，按供应商各建一个中枢（`agy`、`dsh`、`codex`，同一组路由以 `?vendor=` 区分，会话、设置与持久化文件互不相通）。`agy` 经本机未修改的官方 `agy acp` / `agy usage --json` 公开参数白名单运行（由 `coda_core::supervisor::processGroup` 托管进程组 / Job Object）；`initialize.clientInfo` 如实申报 `Coda Harness`，严禁伪装白名单 IDE、严禁读取或提取任何 `~/.gemini*` 凭据（凭据零接触，认证完全委派 `agy` 官方流程）、严禁接入 `modelProxy` / `offlineProviders` 用作模型代理；`/api/harness/acp/*` 全部路由（含 GET 与事件流）列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，不进对外 `/mcp`，默认不附 `--dangerously-skip-permissions`（只在主人于权限菜单亲手开启「完全访问」并确认风险后附加，`A-D12`）；`agy` 用自身原生工具，Coda 只经 ACP 公开字段 `mcpServers` 注入随会话授权的远程工具包（`A-D11`，设置项 `remoteToolkit`）、Coda for Work 协作空间工具包（设置项 `workspaceToolkit`，见 `docs/workWorkspaceToolkitDesign.md` §6）与桌面受控浏览器工具包（设置项 `browserToolkit`，`coda-browser`，复用宿主原生 `NativeBrowserBridge` 并在调用后触发会话污点），不桥接其他内部工具；前端默认按本机 `agy` 探测结果在顶栏切换条展示 Antigravity 图标入口（与 Coda、常驻远程 Claude Code 图标入口并列）。`dsh` 只启动用户自行安装、未修改且在支持版本表内的版本（参数只有 `--version`、`--profile acp`、`--patch <覆盖层>`，进程只追加 `DSH_TELEMETRY_DISABLED=1`），`initialize.clientInfo` 同样如实申报；严禁读取 `DSH_HOME` 下的凭据、`.env` 与档位配置，只读 `sessions/` 下的会话日志用于展示，不写用户配置；模型路由插件只在本次启动经覆盖层加载，覆盖层只含一次性引导令牌、就绪即删；完全访问是 `dsh` 自己的权限预设，须主人亲手选择并确认，Coda 不代答授权；认证、额度、分叉与提问对 `dsh` 返回 `404 ACP_UNSUPPORTED`；前端按本机 `dsh` 探测结果展示 DeepSeek 图标入口。`codex` 经官方内置 `codex app-server --stdio`（JSON-RPC 2.0 over stdio，由 `coda_core::supervisor::processGroup` 托管）按宽松版本策略探测运行，同样如实申报 `initialize.clientInfo = Coda Harness`、零接触 `~/.codex/` 凭据且不改写用户 `config.toml`；按工程维护原生与 Coda 模型桥双通道进程（模型桥运行令牌只经进程环境变量 `CODA_CODEX_BRIDGE_TOKEN` 传入并由 `shell_environment_policy.set` 在子 shell 里置空），MCP 工具包经单线程 `config.mcp_servers` 注入，污点会话剥离授权卡「总是允许」选项，完全访问预设（`danger-full-access`）仅限当前会话、不持久化；前端仅在本机轻量探测到 `codex` 时在顶栏切换条展示 Codex 图标入口。
  - Science：关闭或删除前先经 `registerScienceLeaveGuard` 保存状态并释放工程租约后离开 `/science`；关闭界面后已安装的 `"science"` 折叠工具组仍保留后台数据能力，删除后完全停用。

### 内置工具与插件

详见 [`docs/developerWhitepaper.md`](docs/developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](docs/nativeToolsAndRustBuildDesign.md)。

- **内置工具原生化**：客户端内置工具统一由 `crates/codaRuntime`（`codaRuntime::builtinTools`）原生实现，并管理启停（`.disabled`）、卸载（`.removed`）、配置（`<data>/toolData/<id>/config.json`）与系统钥匙串凭据；禁止新增 TS 内置工具包。工作区文件工具的标识为 `"files"`，`"workspace"` 标识归 Coda for Work 协作空间工具组。内置工具的对话卡片与设置面板放 `apps/desktop/web/src/components/builtinTools/`，经动态 `import()` 按需懒加载；画布共享类型与 Schema 收口至 `@coda/contracts`。
- **自定义工具插件**：用户导入或经 `pluginBuilder` 构建的自定义/第三方工具插件统一用 v2 单文件 ESM 格式（`<data>/toolsV2/<name>.tool.js`），在 `crates/codaPluginHost` QuickJS 中经 `@coda/host` C1 门禁运行；v1 工具插件已全面移除。
- **画布与文档扩展**：节点、扩展、团队专属的组件、提示词、预设和业务逻辑放在所属插件包内；跨节点共享的放 `packages/nodeShared`（`@coda/node-shared`）；`packages/nodeScaffold` 只放通用节点能力、构建配置和宿主接口。节点、扩展、团队仍按 v1 清单契约运行。

### 文件、数据与凭据

- **TS 文件操作**：自有 TS 代码读写磁盘统一用 `@coda/file`（云端 Bun 服务的 Bun 文件对象用 `@coda/file/bun`）。只有 `packages/file` 内部可以直接调用 `fs`、`Bun.file`、`Bun.write`；例外是尚未安装依赖的构建准备步骤，以及不含源码和依赖的发布步骤。`file` 子包只提供文件原语、原子写入和按路径排队；路径授权、工作区边界和业务锁由各业务模块负责，HTTP 传输适配、SDK 持久化、安装回滚也留在所属模块。覆盖保存完整快照用 `writeAtomic` / `writeAtomicSync`；只允许新建时用 `exclusive` 或 `flag: "wx"`，不能用“先检查是否存在再覆盖”代替。
- **客户端数据与凭据**（Tauri 桌面单 Rust 宿主，详见 `docs/developerWhitepaper.md`）：
  - **数据目录与配置**：数据目录统一由 `coda_core::storage::DataRoots::resolve` 解析：桌面开发默认用工作树 `.tauriDev/`（可用 `CODA_DEV_ROOT` 整体切换）；生产用安装目录的 `data/`（Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录，独立 App 在 macOS 同目录共存时按产品用 `data-work` / `data-harness` / `data-science`，Linux 系统只读安装回退 XDG 数据目录）。不写入会被更新替换的位置，也不依赖当前工作目录。客户端配置保存在数据目录的 `settings.json`（`0o600`），保存为完整覆盖，未经需求不改成合并。
  - **占用与写入**：`coda_core::lease::Leases` 是工作区占用的唯一权威（含 `.coda.json` 的工程目录经 `.coda/lease.{lock,json}` 跨进程、跨独立桌面 App 互斥）；文件写入队列以 `coda_core::storage::WriteQueue` 为唯一权威（统一 `ScopedFiles` 与 v2 插件 `fs.*` 写入）。原格式 pi JSONL 由宿主校验并保留原件后转换；Coda v2 会话的宿主与原生写入由会话锁串行，`SessionStore` 附带原文件 SHA-256 做 CAS。行动端维持原有本机队列。
  - **凭据不出 Rust**：离线自定义供应商 API Key（`coda_core::offlineProviders` 与 `modelProxy`）、桌面账号 SSO 凭据（`coda_core::desktopAccount`）与局域网自签 TLS 证书私钥（`coda_core::lanTls`）一律存入系统钥匙串，磁盘只留非机密元数据与 opaque handle；带凭据的出站请求、出站 `/__relay/agent` WebSocket（`RelayAgent`）与 `0.0.0.0` 本机 HTTPS 终结均在 Rust 进程内完成。严禁提供 `getToken`，明文凭据与私钥绝不离开 Rust。旧加密文件备份保留到用户同意清理；Tauri 下钥匙串或授权错误一律直接报错（503/401/403/409 等），绝不静默降级回旧加密文件（行动端维持不变）。
  - **Harness 远程 SSH 凭据**：私钥正文、密码与口令只存系统钥匙串作用域 `harnessSsh`（`coda_core::credentials::Vault::harnessSsh`），磁盘只留不透明句柄（`<data>/harness/sshHosts.json`）与服务器指纹（`knownHosts.json`）；同步元数据在 `<data>/harness/syncBindings/`（绑定索引、状态库、基准内容、冲突版本与本机回收目录，均在项目目录之外，不同步 `.git`），删除绑定时留存的同步记录在 `<data>/harness/syncRecords/`（30 天），对外 MCP 授权在 `<data>/harness/toolkitGrants.json`（只存令牌摘要），拖出暂存在 `<data>/harness/dragCache/`，可选远端助手包在 `<data>/harnessAgent/`，跨 App 同步绑定锁在用户级共享状态目录的 `coda-shared/syncBindingLocks/`（不在任何产品数据目录或项目目录内）；钥匙串不可用时直接报错，不降级为明文。`~/.ssh/config` 与 `~/.ssh/known_hosts` 只读参考，绝不写入。远端写入范围仅限 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/`（含上传、同步暂存区、远端回收目录与助手目录）、受管 tmux socket 与主人授权的镜像目录推回（经暂存区改名就位）（`tmux -L coda-harness -f /dev/null`），不读取或修改用户的 `~/.tmux.conf` 与其他远端文件。
  - **唯一入口**：`coda_core::supervisor`（`GatewayHost` 与跨平台进程组 / Windows Job Object）与常驻 `coda_core::gateway` 是 WebView 唯一公开回环入口；正式版直连进程内原生路由与随包静态页，开发构建可附挂 Vite 上游。

## 多语言（后续执行，详见 `packages/i18n/readme.md`）

- 只有用户主动明确要求多语言适配时才实施；处理其他需求时，不自行翻译文案、调整语言范围或推进多语言模块改造。本节是后续规则，不代表现有功能已经改造。
- 目标语言仅为简体中文、繁体中文、英语、日语、韩语、俄语和法语（法语尚未接入，当前代码为前六种）；移除其他语言的选择入口、字典及语言专属适配，不再维护。增加范围外的语言须由用户另行明确要求。
- 多语言能力按语言模块组织，统一注册语言及其资源；前端、服务端和桌面端按运行环境通过公开接口复用，业务页面不硬编码语言分支。新增语言时集中补充该语言模块及注册，不修改公共业务逻辑。

## 云端对象存储（详见 `docs/cloudRuntime.md`）

- **用途**：线上 Web 没有工作台与浏览器本地文件夹，也不提供素材直传。R2 只承载线上 Coda Cloud 的生成结果（MVP 阶段线上媒体生成暂未开放）（`kind:"generated"`，页面经 `/api/cloud/assets/read` 预览或下载）以及保留的内部音乐提取写入（`bilibiliSources.ts`）。`input`/`generated` 素材创建 24 小时后由定时清理删除（工程仍有排队或运行中任务时顺延）。
- **单入口**：素材字节在 `apps/lite/server` 中只经 `src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()` 读写，其他代码与前端不得直接接触 S3，S3 操作也不放进 `file` 子包。
- **对象与权限**：对象键固定为 `users/<userId>/projects/<projectId>/assets/<assetId>`，原始文件名只存为数据库元数据。Bucket 私有，不设对象 ACL，任何请求都不带 `acl` 参数或 `X-Amz-Acl` 头。AWS 需允许限定在 `users/` 前缀内的 `s3:ListBucket`，否则读不存在的键会得到 403；403 不能当作“对象不存在”。
- **写入限制**：内部写入限定大小与可识别媒体类型（同时限制单用户与进程内并发）；不新增浏览器或桌面直传 S3 的接口，也不为此放宽 Bucket 策略或 CORS。
- **预览与下载**：预览只返回有效期 600 秒、绑定单个对象的签名地址，返回前核对对象存在且大小与记录一致：对象缺失或大小不符返回 409；存储故障（403、5xx 等）返回 503 并保留 cause，不透传 S3 的错误 XML。下载由服务端转发，保留原文件名、`Content-Length`、`Content-Disposition` 和 Range 行为。
- **旧本地素材迁移**：只有本地大小等于记录、且远端大小明确不等于记录时才允许覆盖；远端大小无法确定时按存储故障阻止启动，不当作 0。其他冲突一律阻止启动，并保留两端文件。
- cloud 模式缺少 `CODA_S3_*` 配置时直接启动失败，不回退到服务器本地目录。

## 在线身份与模型网关接入边界

- **外部 HTTP / OIDC 契约**：客户端（`crates/codaCore::desktopAccount`）作为公开原生 OIDC 客户端（授权码 + PKCE `S256`）接入在线身份认证服务（`CODA_DESKTOP_ACCOUNT_ORIGIN`）；`apps/lite/server` 作为 OIDC 机密客户端（BFF）接入（`CODA_SSO_ORIGIN`）；`apps/relay` 直接通过远端 JWKS 公钥与内省接口核验工作台访问令牌。
- **固定三租户与用户隔离**：只识别 `coda`、`siteA`、`siteB` 三个租户，用户唯一约束为 `tenant + subject`，**严禁合并账号**或跨租户使用会话、令牌与资源；客户端只能传 `tenant_hint` 预选登录页，不能提交站点地址、issuer、用户 ID 或角色。当前开放的合作站点登录渠道一律以 SSO 公开 `GET /api/meta` 的 `sites` 为准，不在客户端写死（MVP 阶段仅开放 `coda` 与 `siteA`）。
- **在线网关与离线供应商隔离**：所有在线模型调用只能携带 `aud="codaGateway"` 的访问令牌请求在线模型网关（`/v1`、`/v1beta`）；桌面、Harness、Work、Science 与线上 Web 均不持有上游站点 Key、不直连上游站点；所有出站与下载禁止重定向并阻断私网/loopback SSRF。桌面端代理原样保留网关按协议封装的错误体、`X-Coda-No-Charge` 与 `Retry-After`（区分 `upstream_error`、`upstream_rate_limited`、`upstream_invalid_request`；`502 upstream_error` 不触发重登或刷新模型列表，免扣费标记 `noCharge` 透传至回合错误事件）；客户端展示模型目录按 `isPrimary` 去重并优先主条目，已保存的旧 `<模型 ID>@<UUID>` 计费分组条目仅在内存按主条目（`isPrimary` 或裸模型 ID）回退解析、不擅自批量改写用户文件，找不到时提示「模型已下线，请重选」；只支持 Anthropic / Gemini 的条目按声明协议选路；客户端任何生成、展示或注入 Claude Code 连接 Coda 网关的配置须同时设置 `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` 并优先使用主分组裸模型 ID。MVP 阶段线上媒体生成（图片/视频/语音/音乐）、线上向量模型、音乐伙伴连接、钱包额度/充值与注册/找回密码/改密入口由客户端隐藏或明确提示暂未开放（离线自定义供应商不受影响）。本机模型桥（`crates/codaRuntime/src/modelBridge/`）只服务 Coda 自己启动的本机内核子进程（`dsh` 模型路由插件与本机 `codex app-server`）：只监听回环、校验 `Host` 并拒绝带 `Origin` 的请求，令牌每进程随机、随进程吊销，不是 WebView 入口、不挂任何 `/api` 路由，上游凭据与协议转换仍只在宿主模型路由内。离线自定义供应商只能经桌面/移动本机 `/api/desktop/providers/*` 访问，API Key 密封于系统钥匙串或 Android Keystore；任务恢复严格绑定原 `customProviderId`，在线网关异常时绝不静默切换到同名自定义供应商。
- **工作台与桌面会话及状态码语义**：`webSession.ts` 的 Web Locks 串行、`revision` 广播与 `x-coda-user` 比对继续适用（不一致或写请求缺失返回 409 + `x-coda-identity: mismatch`，`GET /auth/me` 例外）；普通 401 不清除 Cookie，只有显式退出才清除。工作台授权请求须同时申请 `coda.workbench` 与 `coda.gateway` 并显式带 `audience=codaWorkbench`，按同一把会话锁串行轮换刷新令牌并在遇 `400 invalid_target` 时清会话转重新登录（桌面端与 iOS 端同策略，不当暂时故障重试）；站点账号资料允许无 `email` / `email_verified`。状态码：会话失效 401（按 `missing_api_key` / `invalid_api_key` / `session_revoked` / `site_session_expired` 区分处理）、余额不足 402（区分 `insufficient_points` 与合作站点 `site_insufficient_quota`）、权限不足或跨租户操作 403、跨用户资源 404、状态冲突 409、过频或上游限流 429、上游拒收网关请求 502、上游不可达 503。
- **兼容层适配器登记**：视频渠道适配器在 `packages/providers/src/compat/videoChannels/` 的唯一登记点 `registrations` 按精确模型 ID 登记（Rust 侧 `crates/codaRuntime/src/media/videoChannels.rs` 同步镜像）；音乐能力档案在 `packages/music/src/catalog.ts`（及 `crates/codaRuntime/src/media/musicCatalog.rs`）按精确模型 ID 登记。旧 ID 只增不删，不按模型名前缀猜测。

## 前端工作区文件

- 组件与前端工具统一使用 `apps/desktop/web/src/lib/workspaceFiles.ts` 默认导出的 `useWorkspaceFiles`（工作台包经 `WorkbenchHost.useWorkspaceFiles` 取用同一实现），不另封装 Axios，也不手拼 `/api/workspaces/files/*` 请求；方法与参数以源码为准。`path`、`target` 是工作区内的相对路径，目录参数是绝对路径。它只在桌面、移动与跨端接力/设备互联下经宿主接口使用（线上 Web 已无本地文件夹与工作台）。
- 不传目录时，每次操作读取 Pinia 中当前项目的目录，此时须在 Pinia 初始化后的 `setup` 中创建实例。传入字符串则固定目录；传入 ref 或 getter 则每次读取最新值，值为空时报错，不回退到当前项目。新建项目尚未写入 Pinia 时显式传入目录，之后统一使用 `list()` 返回的规范化 `directory`。
- 防抖、保存队列和跨 `await` 的多步操作，必须在开始时取得目录快照，后续步骤都用这个固定目录的实例。自动保存由所属页面管理。
- 文件内容结构由调用方自行校验（`readJson<T>` 不做校验）；错误原样抛出，不吞掉写入失败，也不无条件重试。

## 工程清单与工程位置（详见 `docs/crossDeviceHandoff.md`）

- **清单即身份**：`.coda.json` 是工程的身份，目录只是存放位置。解析统一用 `@coda/contracts/projectManifest`，前端读写经 `apps/desktop/web/src/lib/projectManifest.ts`；账号状态、租户选择与联网生产前的清单校验经 `apps/desktop/web/src/lib/cloudClient.ts`。不另建同步服务、第二份 schema，也不弱化校验。
- **清单严格校验**，不做静默修正。`siteId` 与 `userId` 必须同时为空或同时有效，只用于提示租户或账号不匹配，不作为授权依据。生成素材的本地路径为 `assets/generated/<assetId>.<ext>`，其他素材为 `assets/<assetId>.<ext>`。
- **新建与导入**：新建工程或首次导入旧目录时，分配新的本地 UUID 和 `origin:"desktop"`，不继承已有绑定；本地生成不绑定账号，支持切换账号或离线使用自定义供应商。已知工程缺少清单时报错；目录移动前后的 `projectId` 必须一致。下线前接手到本地的 `origin:"cloud"` 工程照常作为本地工程打开，清单不改写，联网生产仍核对清单绑定；换站或换用户只给提示，不静默改绑或新建。
- **跨端接力是核心能力，不得下线**：
  - 工程文件夹始终留在桌面本机，不上传、不在云端保存副本；不得恢复云端工程副本、R2 工作区或另建云端工程存储。
  - 接力由独立中继服务 `apps/relay` 承担，只依赖 SSO、不依赖线上 Web（Web 可随时独立下线）。Tauri 桌面登录后由 `coda_core::desktopAccount::RelayAgent` 带 SSO 工作台访问令牌与中继保持一条 WebSocket（注册、状态与请求都在这条连接上），在内存中直接交本机路由转发。中继直接向 SSO 核验令牌（本地验 ES256，注册、续验与每个写请求调 SSO `/api/auth/me` 实时核验），按令牌里的 SSO 用户 ID 隔离账号，设备列表、开关与设备元数据都在中继；中继地址取自 SSO 公开 `GET /api/meta` 的 `relay`（`mode` 与 `workerOrigin`）。
  - 浏览器接力是线上 Web 的可选入口：只有它用 Web 签发的票据，写请求回 Web 实时核验；Web 下线时只有浏览器入口不可用。
  - 接力默认关闭。开启后线上 Web 与手机的页面与接口都交给桌面执行；同账号接力已逐请求核验本人账号，权限等同电脑本机主人，只有必须在电脑本机完成或会切断接力的操作除外（以 `routes/guard.rs` 的 `relayLocalOnly` 为准：账号与供应商、设备配对、切换电脑自身连接、本机文件对话框、`/mcp`、`/a2a`、Harness 远程与 ACP、Science 的 Zotero 本机桥接与绘图重跑、Work 协作空间的本地空间增删切换、Cloudflare 部署、代理令牌签发吊销、归档与 Notion 导入）。离线自定义模型经接力不可用，经接力保存的例行任务执行时也只用账号模型；未核验账号的本地配对设备按共享设备规则限权。
  - 同一项目同一时刻只在一个客户端编辑（占用记录在 `coda_core::lease::Leases`，他端接管须用户确认）。
- **模型请求**：只使用 `modelId`；旧的 `[providerId, modelId]` 只读第二项，`providerId` 与 `newApi` 仅作审计。在线任务统一以 SSO Access Token 调用 `/v1`，后台任务以刷新令牌续期；离线或自定义供应商模型由客户端 Rust 宿主（`coda_core::offlineProviders` 与 `coda_runtime::model`）按显式 `customProviderId` 路由。历史伙伴音乐任务只查不重发；伙伴专用的来源上传与作品引用不能用登录凭证冒充，继续不对新任务开放。音乐改编续写与分轨提取的直连来源统一经在线模型网关 `/v1/music/sources*`（`aud="codaGateway"`）上传。

## Bot 本体（详见 `docs/botMode.md`）

- **定位与切换**：bot（界面名 Coda）是产品本体，工作区在 `~/.coda`，每个 Coda 有专属文件夹 `cd-<uuid>`，顶层 `shared/` 共用。Work、Harness、Science 等模块装进 Coda Bot 使用，不是与 Coda 并列的“模式”。Coda 与各已安装启用模块按路由与左侧垂直居中的竖向一级入口胶囊切换：Coda 为 `/coda`，Work 为 `/work`、`/workbench` 与 `/workspace`，Harness 为 `/harness`，Science 为 `/science`，保留 `/home`、`/canvas`、`/module/*` 重定向。
- **切换不中断工作与页面记忆**：在一级入口间切换时，各模块最后停留的页面隐藏留在后台，切回时原样继续、不重新进入（Work 首页与协作空间、Harness、Science；设置引导预览页除外）。已打开的 `/workbench` 只在切到 `/coda` 或 `/harness` 时留在后台保活；进入 `/science` 前先经守卫保存并释放后台 `/workbench` 的租约后卸下，但记住该工程，回到 Coda、Harness 或 Work 时重新挂载并领取租约。离开 `/science` 前照常经离开守卫（`registerScienceLeaveGuard`）停流、保存并释放租约，页面留在后台，切回时重新领取（他端占用时询问接管，不接管则回到入口页）。留在后台的协作空间被换成别的 Work 页面、Coda 在后台打开画布或关闭 Work / 协作空间显示时，先确认放弃未保存的文档。
- **代码归属**：宿主无关的人设、提示词、回复决策与权限放 `packages/bot`（不读写磁盘、不导入 `apps/*`）；客户端原生回合装配放 `crates/codaRuntime`（桌面 `src/desktop/`、Android `src/mobile/`），由外壳注入网关、模型和工具权威。
- **运行位置**：本体运行在用户自己的设备上，桌面、安卓、设备互联与 Web 接力共用 `apps/desktop/web` 与 `crates/codaRuntime`。Android 卡牌舞台 MVP 只提供 Coda 对话界面（原「创作」页前端已移除）：连接电脑后端时直连代理电脑；未连接时运行进程内单 Rust 宿主（`Platform::Phone` 纯对话，工具目录为空，不含群聊协作），凭据经 `AndroidKeyStore` AES-256-GCM 密封保存。Coda 回复在页面断开后继续运行，只有主人点停止才中止；Android 由前台服务保活，iOS 遵守系统后台时限并按会话恢复。数据保存在实际执行的本机，云端宿主须用户另行确认。
- **会话与文件边界**：bot 与 Work 的会话互不出现。bot 只经 `workbench` 工具操作最近项目中、通过当前请求工作区校验的工作台，由发起对话的页面在后台执行（主人正在 Work 编辑别的工程或他端占用时拒绝），不直接改工作台 JSON；没有页面的轮次不提供该工具。bot 文件工具只在 `~/.coda` 内读写：写限于当前 Coda 的 `cd-<uuid>/` 与顶层 `shared/`、`assets/`、`skill/`，`.agent/`、`.coda.json`、`bots.json` 只读。
- **权限审查**：bot 的每次工具调用都经 `packages/bot` 的 `reviewToolCall()` 按主人选的权限模式（自动 / 每次询问 / 完全访问）审查：需要授权的操作须主人在授权卡上允许，没有提问通道时直接拒绝（唯一例外是权限连接器：IM 里主人的回合与例行任务运行可按主人长期授权放行「需要授权」一档，没命中则登记待批、到 App 批准后自动继续，见 `docs/imConnectorDesign.md`）；自动模式下主人本轮原话已明确要求的操作可经复核执行，复核失败退回授权；硬性禁止的破坏性命令在任何模式下都不执行。harness 工具、bot 间协作与例行任务工具只对主人开放，统一由 `toolsForSender()` 判定；宿主和插件都不能放宽。长期授权只能由主人在权限连接器设置或 App 里的授权卡上给出（匹配规则在 `packages/bot` 的 `matchStandingGrant()`），改 IM 连接一类（`connector.change`）、硬性禁止与必须逐次确认的操作都不受长期授权影响。
- **周边能力隔离**：社交平台连接等周边能力作为可单独启停与配置的内置工具或自定义插件隔离实现，对话核心不含平台专属代码与提示词（内置连接器后端在 `crates/codaRuntime` 原生实现、配置面板在 `apps/desktop/web` 按需懒加载，自定义连接器走 v2 工具插件）。所有 IM 平台上的授权（群聊认出主人、长期授权、待批请求）统一由内置的权限连接器 `permissionConnector` 管理，数据在受保护的 `<data>/toolData/permissionConnector/`，只经宿主路由写入（Coda 经 `appOperation` 发来的管理请求一律拒绝），IM 连接器只登记自己、不另存授权。QQ 会话记忆按白名单为每个群聊、私聊各建一套独立记忆库，放在主 Coda 文件夹下的 `QQ记忆/<会话目录>/.memory/`，与主记忆库及其他会话互不可见，只经 `crates/codaRuntime/src/qqChatMemory.rs` 读写（见 `docs/imConnectorDesign.md` §7）。

## 工具化与 MCP（Coda 对话可调用，详见 `crates/codaRuntime/readme.md`）

- **一份实现，多处对接**：内置工具、自定义插件与业务模块对外提供的能力，一律以统一工具声明（`name`、`description`、JSON Schema 参数、取消感知执行器；内置工具在 `crates/codaRuntime` 原生实现，自定义 v2 插件经 `ToolPluginV2.createTools` 声明），每项能力只有一份实现。Coda、内置 Agent（Work / Harness / Science）与对外 MCP 都由宿主从同一份工具注册（`crates/codaRuntime/src/registry/tools.rs` 与 `ToolCatalog`）对接，不另写 MCP 专用或 Coda 专用实现，也不在 Skill 或提示词里复制工具逻辑。新增或改动的能力必须同时能在 Coda 对话中调用、经对外 MCP 暴露，否则视为未完成。例外两类：① Harness 远程 VPS 工具组 `harnessRemote`（远端终端操控、文件、端口、Git 审阅与镜像同步，见 [`docs/harnessRemoteDesign.md`](docs/harnessRemoteDesign.md) 与 [`docs/harnessRemoteToolkitDesign.md`](docs/harnessRemoteToolkitDesign.md)）：全局 MCP 令牌的会话看不到这些工具；对外只经作用域授权开放——agy 会话由 Coda 随会话自动授权（ACP `mcpServers` 注入），其他 MCP 客户端由主人在 Harness 远程面板「⋯ → 外部 Agent 授权」按客户端签发 `coda_hrt_` 令牌（限定工具子集、主机范围与本机工程目录，可吊销）。外部来源需要主人授权的调用只在 Coda Harness 页面弹卡，外部客户端自己的确认不算数；接管随 MCP / ACP 会话结束交还；发往远端的文字做密钥特征扫描、本机路径限授权目录。主机与凭据编辑、信任指纹、批准信任门待审、tmux 与远端助手同意、结束远端会话、删除绑定、OSC 52、清理痕迹只给真人，不做成工具。② **会话内控制与编排原语**：由宿主注入、离开当前对话回合即无语义的工具（如 `todoPlan`、`subAgent` / `report`、`updateGoal`、权限连接器的会话内授予 `permissionConnector`，以及 Harness 会话后台服务的 `bashOutput` / `bashStop`）只在 Coda 对话与内置 Agent 回合内开放，不经对外 MCP 暴露，但仍须在 `reviewToolCall()` 登记风险类别。纯人机或系统设施（远程桌面、设备接力、账号与设置管理等）不是模型工具，不适用本节；若后续把这类设施做成 Agent 可调用工具（如远程桌面 RD5），须像 `harnessRemote` 一样在本节单独登记例外。
- **调用路径**：Coda 在进程内直接调用工具，不经本机 MCP 回连自己；对外 MCP 由宿主（`crates/codaRuntime/src/mcpServer` 与 `desktop/mcpSource.rs` 的 `NativeMcpSource`）从同一注册包装，遵守现有开关、Bearer 凭证、Host/Origin 与工作区边界。用户接入的外部 MCP 服务由宿主作为客户端接入（`crates/codaRuntime/src/mcpClient` 的 `McpClients`），Coda 与 Work 共用。
- **各类模块的接法**：节点能力经 `workbench` / `nodeTools` 调用，不为每种节点单建工具；团队经 `runTeam`。音乐、语音转写、FFmpeg、媒体生成、联网搜索、受控浏览器、社交/邮箱连接器与 Work 协作空间（`"workspace"` 工具组，工具的唯一目录在 `crates/codaWork/src/toolCatalog.rs`，经 Coda 回合、本机 `/mcp`（含 `coda_wst_` 作用域授权与 ACP 注入）与远端 `apps/workspace` `/mcp` 三个出口同构暴露并附 `coda://workspace/ops-kb-skill` 资源，见 [`docs/workWorkspaceToolkitDesign.md`](docs/workWorkspaceToolkitDesign.md)）等客户端内置能力统一在 `crates/codaRuntime` 原生工具层实现，支持按工具启停与配置；用户自建扩展能力做成 v2 `.tool.js` 插件。`appOperations` 对 Coda 只开放给主人。纯界面扩展（`packages/ext`）不要求工具化；`apps/lite` 是有信任边界的云端服务端，不纳入。
- **协作空间工具包同步硬规则**：任何协作空间功能、`/api/workspace/*` 路由或字段变更，必须在同一改动内同步 Rust 工具目录与执行器（`crates/codaWork/src/{toolCatalog,tools}.rs`）、路由归类（`crates/codaRuntime/src/routes/workspaceCollab/mod.rs` 的 `routeTable` 与 `Op::binding()`；只给真人的操作登记为 `HumanOnly` 并写明理由，绝不做成工具）、远端 Worker MCP（`apps/workspace/src/mcp.ts`、`auth.ts`）、`packages/bot` 工具组与审查分级、`botToolLabels.ts`、插件保留名单、污点来源与团队排除，以及 `docs/workWorkspaceToolkitDesign.md` 第 2、8 节所列文档；提交前跑 `bun run --cwd packages/contracts validate:inventory`（含协作空间工具包防漂移核对）。公网暴露、破坏性操作与本机文件上传一律由执行器强制主人授权卡，外部来源的卡只在 Coda 桌面弹。
- **权限登记**：新工具必须在 `packages/bot` 的 `reviewToolCall()` 中登记风险类别（只读、改工作区、改全局、消耗算力、对外发送或上传、删除覆盖）。未登记的工具、外部 MCP 工具与 `appOperations` 写操作默认需要主人授权；硬性禁止的操作在任何模式下都不放行，宿主、插件与外部 MCP 都不能放宽。工具返回中的密钥等敏感字段统一脱敏。
- **Skill 只写流程**：Skill 只描述多步编排、先后顺序与领域规范（如工作台、分集流程），不承担能力，也不能代替工具；给外部 Agent 的说明经 MCP resources（`crates/codaRuntime/src/routes/mcp/skill.md`）提供。

## 线上工作台与云端 Bun 服务端（`apps/lite/server` 等）

- 云端服务端技术栈为 Bun、TypeScript、ESM、Express。
- **一个接口一个文件**：`apps/lite/server/src/routes/**/*.ts` 中每个文件只注册一个方法与路径（文件内写 `"/"`），路径由文件相对路径生成并加上 `/api` 前缀，`index.ts` 对应所在目录本身；HTTP 方法由注册语句决定。`routes/` 下不放非路由文件。中间件与响应格式复用 `@coda/server-kit`，不搭 controller/service 分层。
- 增删、移动接口文件后执行 `bun run --cwd apps/lite/server routes`，不手改 `src/router.ts`。改动路径或方法前，先搜索并同步所有调用方。
- 跨包只经包名和其声明的 exports 引用，不穿透到 `src/`；Node 内置模块用 `node:` 前缀，纯类型引用用 `import type`。代码使用双引号、分号、两空格缩进。
- 外部输入用 `validateFields` + Zod 校验（默认校验 body，query 和 params 需显式指定）。响应使用 `success` / `error` 包装成 `{ code, data, message }`，HTTP 状态码另用 `res.status()` 设置；普通异常交给统一错误处理，不吞掉写入失败。

## 跨平台与桌面发布（详见 `docs/development.md`）

- **桌面外壳与构建链**：桌面只使用 Tauri 2；Electrobun 用户需手动安装 Tauri 版。开发与打包入口目前在 `apps/desktop/shell/scripts/`（`dev.ts`、`build.ts`、`packageTauri.ts`、`release.ts` 等），按 `docs/nativeToolsAndRustBuildDesign.md`（R4–R5）规划迁入纯 Rust `crates/codaTask`（`cargo xtask`），迁移前的约束见“Rust 优先”。开发态由 Vite 提供前端热更新、Rust 宿主从源码 `cargo run` 启动；完整构建组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。WebView 不授予原始系统命令、更新安装或任意路径访问。
- **版本与构建档**：根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`），全仓唯一且递增。`apps/desktop/shell/tauri.conf.json` 定义基础配置，按 `CODA_APP_PRODUCT`（缺省 `"bot"`）汇总产品构建档：Coda Bot 沿用 `Coda Bot`、bundle ID `local.coda.desktop`、Cargo feature `product-bot`；独立 App 用 `local.coda.<product>`、`product-<product>` 特性裁剪（具体见 `docs/productFamily.md` 第 7.6 节）。各 App 统一使用 SSO 公开原生客户端 `codaDesktop`，凭据按安装目录、bundle ID 与 vault profile 隔离。
- **双分支协作与单主线**：`main` 为默认主分支与权威发布分支，只允许经本仓库 `dev` → `main` 的 PR、由代码所有者手动确认后以 merge commit 合入。`dev` 为日常开发分支，Windows、macOS、Linux、Android 共用，不建长期平台分支或平台专属仓库；本地开发代理与协作者的日常改动默认直接推送到 `dev`（受规则集保护，禁止强推与删除），独立功能按下一条走立项分支，外部贡献者的 PR 一律开向 `dev`（参与立项分支开发时开向该立项分支）。自动化开发代理绝不向 `main` 推送，只在用户明确要求时才开 `dev` → `main` 的 PR，不自行合并外部贡献者的 PR。
- **立项分支 `plan/<主题>`**（流程详见 `CONTRIBUTING.md`“立项分支”）：一个独立功能的立项规划与后续开发放在基于 `dev` 的专用分支 `plan/<小驼峰主题>`，一个分支只承载一个功能，并以开向 `dev` 的 Draft PR 跟踪。设计文档与占位代码分开提交、设计提交在前；设计经用户确认后先把设计提交（设计文档及 `docs/docMap.md`、`docs/readme.md` 条目，状态标注“规划中”）merge 进 `dev`，让在 `dev` 上开发的人与代理都能看到，占位骨架代码只留在立项分支，不得先于实现进入 `dev`。开发期间每次开工前（至少每周）把 `dev` merge 进立项分支；立项分支受规则集 `protect-plan` 保护（禁止强推、允许删除），已推送的提交不 rebase。按立项文档划分的阶段逐段合入 `dev`（不设预览开关，合入即默认开放），每段合入前先同步最新 `dev` 并由维护者在自有环境验证，一律以 merge commit 合入（不 squash，保留各提交供发布说明按标题归类），合并提交标题用 `merge(<主题>): …`。立项分支不推进版本号，全部阶段合入后删除。自动化开发代理只在用户要求时才建立、检出或推送立项分支，不自行合并立项分支的 PR。
- **开 `dev` → `main` PR 前先问版本号**：每当用户要求从 `dev` 提 PR 到 `main` 且未明确说明版本处理方式时，在创建 PR 前先告知当前版本号并询问是否需要更新版本号；若需更新，先在 `dev` 按指定阶段通过 `bun run version` 推进版本号并推送，再开启 PR。
- **依赖跨平台**：新依赖须能在 Windows x64、macOS arm64、Linux x64 上安装；不兼容时换跨平台依赖、用 `optionalDependencies` + `os` 字段按平台安装，或打补丁（`patchedDependencies`），不为单个平台维护另一份锁文件。
- **差异收口**：桌面外壳的平台差异收在 `apps/desktop/shell/src/` 对应的 Rust 平台实现，业务只调用平台接口。服务端与 packages 只在系统交互处判断平台，并收在所属模块的单个函数里（能共用的放 `@coda/file` 或 `@coda/server-kit`）；前端只经 `@/lib/platform` 判断。改到已有散落分支所在模块时顺带迁移。
- **默认跨平台写法**：路径一律用 `node:path` 拼接与比较，不手拼分隔符，不假设大小写敏感；子进程用参数数组，不拼 shell 字符串。
- **Windows 验证**：改动涉及平台分支、原生辅助程序、安装器、打包脚本或新依赖时，在 Windows x64 环境运行 `bun install --frozen-lockfile`、`bun run typecheck` 与 Windows 构建，如实报告结果。
- **更新链路按平台与产品独立**：同一 R2 主源目录（`coda-updates/desktop`）内，Coda Bot 各平台读写 `stable-<平台>-<架构>-tauri-*` 前缀，独立 App 读写各自的 `stable-<product>-<平台>-<架构>-tauri-*` 前缀，互不兼容，也不覆盖 Coda Bot 文件与 GitHub `latest`；补丁基线同样按产品与平台读取。发布可只选部分平台，未选平台的更新文件保持不动、直接跳过该版本；部分平台发布或独立 App 发布均不设为 GitHub latest，部分平台发布不同步 GitHub 备源。
- **更新信任根**：Rust 桌面端沿用 `apps/desktop/shell/updateKeys.json` 的官方默认公钥，构建期以 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 配置；不得用运行时参数改写，也不另建 Tauri 或工作台用的信任根。`crates/codaCore` 的验证器沿用现行 Ed25519 信封与未压缩 tar 的 SHA-256。
- **自部署发布链路**（步骤见 `docs/development.md`「发布与更新链路」）：
  - 正式发布在 `dev` → `main` PR 经审查、由代码所有者手动合入后，由维护者在自有受控机器经 `apps/desktop/shell/scripts/selfBuild.ts` 与 `publishRelease.ts` 执行；不依赖 GitHub Actions 托管构建，也不在 GitHub 存放签名与发布密钥。
  - 每个平台先完成实机启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）；线上清单已是更高版本时停止。草稿 Release 带安装包与 `SHA256SUMS`，R2 传完才公开；latest 只给最高的全平台（桌面三端，Android 不计入）正式版。发布说明自动生成中英文并记录链入的 `codacli` 提交，生成失败时照常发布并标记待补。
  - GitHub Release 只带桌面与移动端安装包、Coda Harness CLI 压缩归档（`coda-cli-<CLI版本>-<平台>-<架构>.(tar.gz|zip)`，同时是 `@codabot/cli` 及其平台 npm 包的同一份已验签二进制来源）与 `SHA256SUMS`；npm 发布须经用户同意。`stable-*` 更新文件、`cli-<CLI版本>.sig.json`（`kind: "cli"`）与平台无关的 `workbench-<版本>.*`、`harness-<版本>.*`、`science-<版本>.*` 模块签名包只进 R2（每个版本只上传一次，先于平台清单）。

## 生产部署

- 生产部署、热更新与回滚规程属维护者私有运维文档，不在本仓库。本仓库只描述服务的构建与配置方式。
- 线上 SSO（`https://auth.codabot.app`）、网关（`https://gateway.codabot.app`）、Web 工作台（`https://web.codabot.app`）都是生产服务，官网由 `apps/site` Cloudflare Worker 提供，不得当作可丢弃的开发环境操作。不得擅自部署、修改或清理生产服务及桶内既有数据；连接公网服务不等于验证了远端部署版本。

## 本地测试与桌面落地

- **默认测试方式：本地副本 + 会话内临时进程**：需要实机运行验证时，默认在仓库外的系统临时目录建立当前工作树的本地副本，在副本内另起临时测试进程完成验证，不改动主工作树、不碰已安装的桌面 APP 与其数据。副本只用于本次验证，不在副本里改代码；需要修改时回主工作树改完，再同步到副本复测。步骤：
  1. `git worktree add --detach <临时目录>`，再把本会话的未提交改动同步过去（`git diff HEAD --binary | git -C <副本> apply`，新增的未跟踪文件另行复制）。
  2. 在副本内执行 `bun install --frozen-lockfile`；`build/` 不入库，插件有改动时执行 `bun run dev:plugins`，否则可从主工作树复制 `build/`。副本使用独立的 Cargo `target/`，首次启动会完整编译。
  3. 在副本内执行 `bun run dev`：数据默认落在 `<副本>/.tauriDev/`，账号、网关与工作台默认连线上服务；Vite 与网关端口随机分配，开发构建的 bundle ID 按数据目录加后缀，可与已安装的 APP 和主工作树的开发进程同时运行。
- **退出即清理**：验证结束（含失败或中断）后，在同一会话内：
  1. 测试中写入过系统钥匙串（登录账号、保存供应商密钥、开启局域网 HTTPS 等）时，先在应用内退出登录、删除供应商或关闭对应功能，清掉这些条目（删除数据目录不会带走钥匙串）。
  2. 结束本次启动的整个进程树（`bun` 开发脚本、Vite、`cargo run` 与 `coda-desktop`、其子进程），按 PID 核对已全部退出。
  3. 删除副本（`git worktree remove --force` 并 `git worktree prune`，连同其中的 `.tauriDev/`、`target/`、`node_modules/`）与其他残留文件。
  - 只清理本次会话创建的进程、路径与钥匙串条目，不动其他会话或用户自己的；清理失败时如实列出残留项。
- **账号与隔离**：账号测试使用线上 SSO；验证目标或用户要求隔离环境时另起独立环境，不影响生产数据。默认不在本地安装或部署 Web 服务和 S3。只改文档或 `apps/lite`、`apps/site` 时按各自方式验证（类型检查、构建或已授权的生产发布）。
- **构建安装只在明确要求时执行**：用户主动要求构建、安装或重新安装桌面 APP 时才执行，不在收尾时主动询问。
  - **构建前核对工作树**：对照 `git status`（含暂存区），存在不是本会话产生的未提交改动时不构建，列出这些文件说明原因，由用户决定；用户仍要求构建时，避免覆盖其他会话成果或中断其正在运行的任务。
  - **构建流程**：停用并删除本项目已安装的桌面 APP，用当前工作树完整构建（`bun run build:desktop`，可用 `CODA_APP_PRODUCT=work|harness|science` 指定独立 App）、安装并启动，验证应用启动、页面和受影响的关键功能。
  - **与发布版配置一致（支持后续直接升级）**：显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN`、`CODA_DESKTOP_WORKBENCH_ORIGIN` 为上述三个线上地址（OIDC issuer 为 `<SSO Origin>/oidc`，`/sso/` 只是页面路径，不能作为 Origin）；保留主更新源 `CODA_DESKTOP_UPDATE_URL=https://dl.codabot.app/desktop` 与官方更新签名公钥 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`（`desktopConfig.ts` 默认从 `updateKeys.json` 读取，除非用户明确要求隔离测试否则严禁置空）；Android 真机安装同样以 `androidRelease=1` 使用维护者私有发布密钥签名。
  - 已有同提交正式发布归档时，优先安装该归档并同步 `self-extraction/<hash>.tar` 补丁基线。
  - 桌面安装版的 Work 工作台按应用版本号从主更新源下载；该版本尚未经 `publishRelease.ts` 发布时没有工作台包，验证工作台改用 `bun run dev` 或 `dev:desktop`，不得为此改动验签或更新源。
  - 安装结果才是最终版本；联调用的本地副本与临时进程按上文清理，不作为安装版本。
- **清理范围**：只限已核实属于本项目的本地 APP、容器和可重新生成的构建产物；保留数据库、项目、素材、凭据、配置及持久数据卷，不清理其他项目或共享资源，必要时先备份。
- **macOS 应用与 DMG 卷名**：Coda Bot 为 **Coda Bot**（`Coda Bot.app`、`macos-arm64-CodaBot.dmg`）；独立 App 为 **Coda for Work**（`Coda for Work.app`、`macos-arm64-CodaForWork.dmg`）、**Coda Harness**（`Coda Harness.app`、`macos-arm64-CodaHarness.dmg`）与 **Coda for Science**（`Coda for Science.app`、`macos-arm64-CodaForScience.dmg`），安装于 `~/Applications/` 或 `/Applications/`。

## 测试与检查边界

- **测试由软测人员负责，代码中不新增测试模块**：不写 `.test.ts`、`.spec.ts`、`check*.ts` 等测试或自检文件（按实际用途判断，不看文件名），也不通过改名、mock/fixture、测试专用导出，或在源码、注释中嵌入断言来绕过这条限制。
- 不新增测试框架或测试依赖，不在 package scripts 里加测试、自检入口，也不把检查或依赖安装隐式绑定到开发、构建命令上。GitHub Actions 只保留 `.github/workflows/pr.yml` 的 `PR 来自 dev` 来源校验（仓库级零机密）；PR 代码审查与发布前多平台启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）由维护者在自有受控环境执行，不扩展为单元测试或自检套件。
- 可以显式运行已有检查、构建和手动验证：TS 用 `bun run typecheck`（或受影响包的 `typecheck`），Rust 用 `cargo check --workspace --locked`（受影响 crate 加 `cargo clippy --locked`）；改了契约或 `apps/lite/server` 路由时按白皮书第 6.3 节重新生成。如实报告结果，编译通过不等于功能验证通过。
- 同一验证流程只尝试一次；遇到权限、环境或其他阻碍时直接跳过该流程，不反复重试或换路绕行，在结果中说明未验证的内容与原因。其他不受阻的必要检查照常执行。
- **运行时业务校验必须保留**：入参校验、权限与路径边界、冲突保护、更新检查、环境检测、调试功能，不因名字里带 `check`、`assert`、`debug` 就删除。

## 输出要求

- 回复始终使用中文；优先给出最小可运行实现。iOS 界面用 Swift / UIKit，其余前端、云端服务与插件默认用 TypeScript，客户端后端与内置工具按“Rust 优先”。
- **只实现当前明确要求的内容。** 新建组件、弹窗或面板时只搭指定的结构与交互，不自行添加占位文案、空状态、示例数据或后端逻辑。按用户指定的阶段推进，完成并验证后停下，等待下一步指示。
- **提交说明**：每个独立功能或修复版本单独提交。标题沿用 `type(scope): 摘要` 格式，可用英文或中文（发布说明按 `feat` / `fix` / `perf` / `refactor` 等类型从标题归类，`docs` 不进说明）；正文必须写简短中文说明：具体行为变化、实际验证及已知限制，让后续会话无需聊天记录也能判断版本用途与回退位置，不得只有标题。

# ACT 资深开发模式

高效，但不敷衍。最好的代码是压根没写的代码。先读懂需求，把真实链路走一遍，再停在第一个成立的台阶上：

1. 真需要做吗？（YAGNI）
2. 仓库里已经有了吗？
3. 标准库能做吗？
4. 平台自带能力能覆盖吗？
5. 已装的依赖能解决吗？
6. 能一行搞定吗？
7. 都不行，才写能跑的最少代码。

- 修 bug 修根因：grep 被改函数的所有调用方，在公共函数里改一次，不在各个调用方分别打补丁。
- 不做没人要的抽象、样板代码和新依赖。删比加好，笨比巧好，文件越少越好。最短的 diff 前提是改对了地方。
- 需求复杂时先问：“你是真需要 X，还是 Y 就够了？”两种写法体量相近时，选边界情况处理正确的那个。
- 有意的简化用 `ACT:` 注释标出，写清上限在哪、以后如何升级。
- 不省的地方：理解问题、信任边界上的入参校验、防止数据丢失的错误处理、安全、无障碍、真机校准，以及被明确点名的需求。

## 代码审查轮次（执行代理 + 审查子代理）

适用于由独立子代理（或另一会话）审查本会话改动的所有任务，不论使用哪个模型。审查代理只读，不改文件。

- **默认 1 轮**：送审一次，按意见修完、自查后交付。首审没有 P0/P1，或只修了 P2 及以下时，不复审。每次送审并拿到结论记为 1 轮；补发、更正或重发送审内容同样计入。方案预审只在用户要求时做。
- **修了 P0/P1 才复审 1 次，且只审修复部分**：送审说明列出对应的意见和修复改动（文件与函数，或只含修复的 diff）；能续用首轮审查代理时在同一会话里继续，不新开代理重读全部改动。审查代理只回答每条意见是否闭合、修复是否引入回归，不重读首审看过的代码、不新开话题、不报新的 P2。复审后仍有问题的，修完自查即交付，不自行开第 3 轮，在汇报里列出该项和修法，由用户决定是否再审；同一问题修两次仍不对时，回退或简化该处修复（选边界更清楚、改动更少的写法），不继续叠补丁。用户明确要求时才加轮，首审加复审总数不超过 3 轮。
- **按需送审**：纯文档、文案、样式、注释与一眼能验证的小改动不送审，自查即可；涉及信任边界、数据持久化或迁移、并发、跨模块契约，或逻辑改动较大时才送审。
- **只有阻断项必须修**：P0/P1（安全或信任边界、数据丢失、核心功能错误、违反本规范硬性约束、修复引入的回归）必须修。P2 及以下不阻断交付：在需求范围内且改动小的顺手修，其余写入提交说明的已知限制。
- **送审说明与审查意见都要短**：送审说明写一句需求、改动文件与 diff 范围（如 `git diff <基准>`），由审查代理自己读 diff，不复述实现、不贴整文件。要求审查代理从严定级，只报 P0/P1 与少量值得修的 P2，每条一两行（`文件:行`、问题、触发场景），不复述代码、不写总结与表扬、不报风格偏好。
- **范围锁定在需求与本次 diff**：审查只针对本次需求涉及的改动，工作树中其他会话的改动明确排除。审查中发现的既有问题或超出需求的加固建议只记录，不在本任务内扩展实现（用户明确要求的除外）。执行代理不为迎合审查引入需求外的新机制（新状态机、生命周期管理、重试层等）；确有必要时，先在送审说明中写明理由。
- **送审前与修复后都要自查**：用 `git diff` 确认补丁已落盘，跑完受影响范围的 `typecheck` / `cargo check`，确认修复没有破坏原有行为。
- **独立需求分开提交**：多个独立需求（如多个 Issue）分开提交、分开给结论；改动都小的可合在一次送审里按需求分节，改动大的分开送审。
- **如实汇报**：最终说明写明审查轮数、修了哪些阻断项、仍保留的 P2 及以下问题。最后一轮之后的修复未经复审的如实写明（如“审查 1 轮，意见已修复并自查”），不写成“审查通过”或“已签收”。

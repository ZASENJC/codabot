# 仓库、产品和客户端技术栈

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 应用与服务

- **核心应用与外部服务边界**：本仓库按 `apps/desktop/{shell,web,mobile,updateServer}`（客户端外壳、统一前端、Android 移动端与本地更新服务）、`apps/ios`（原生 iOS 与 iPadOS）、`apps/lite/server`（线上 Web 后端）及独立边缘 Cloudflare Workers（`apps/relay`、`apps/site`、`apps/workspace`、`apps/news`、`apps/feedback`、`apps/telemetry`）组织；顶层 `deploy/` 仅存放用户自部署标准基础设施模板（如 `deploy/selfHostedTurn/` 远程控制自建 coturn 模板），不含二进制产物、不入客户端安装包。
  在线 OIDC 身份认证服务与 `/v1` 模型网关是独立外部服务，与本仓客户端、`apps/lite/server` 及 `apps/relay` 只经标准 HTTP / OIDC 接口交互。仓库内各应用互不穿透源码；云端 Bun 服务端的路由生成、响应格式、校验中间件与多语言复用 `@coda/server-kit`，前后端共享契约与工程清单放 `@coda/contracts`，跨端音乐目录与歌词服务放 `@coda/music-server`。

## 产品组成与内核

- **产品系列**（详见 [`docs/productFamily.md`](../productFamily.md)，新代码归属按该文档第 5 节确定）：
  - **组成**：**Coda Bot**（全平台个人 Agent，产品主体，不可关闭或删除）；**Coda Harness**（面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；经 ACP 内核接入本机 DeepSeek Harness，旧 DSH 兼容层不恢复）；**Coda for Work**（工作台画布、工作管理与协作空间，仅桌面；画布协作先限定为单人跨设备，团队协作空间采用离线本地与自建 Cloudflare Worker `apps/workspace` 双形态）；**Coda for Science**（面向科研，仅桌面，在本仓库单独立项）；**Coda News**（面向 AI 编程间隙的科技/AI 资讯伴侣，N1 作为 Coda Bot 桌面内置模块，不进线上 Web、移动端与独立桌面 App）。
  - **产品 ID**：`bot`、`harness`、`work`、`science`、`news`，新代码、设置键、路由与签名包 `kind` 都用这组 ID（`cli` 只作终端程序发布产物的签名 `kind`；`news` 在 N1 为桌面内置模块，N2 补齐签名包 `kind: "news"`）。
    Work 前端包沿用 `@coda/workbench`、`kind: "workbench"` 与 `settings.workbench`，路由为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间）。
  - **两种安装形态**：Harness、Work、Science 都可作为独立桌面 App 安装，也可作为模块装进 Coda Bot；两者共用同一套外壳源码与 Rust 核心，按构建档组装，不为独立 App 另写宿主、账号、审查或更新实现；同机共存时工程占用须跨 App 生效。
  - **一级入口与模块启停**：Coda Bot 里一级入口依次为 Coda、Work、Harness、Science、News（模块已安装且启用才出现）。每个模块可单独关闭（只管界面）或删除（删除前端包，保留工程、会话与设置；News 在 N1 支持「设置 → 模块」开关隐藏）；模块的后端能力一律常驻宿主，不随模块删除。
  - **模块与签名**：模块包之间不互相导入，联动经宿主转接；下载的模块包与 Coda 同版本、用同一把更新密钥签名并以 `kind` 区分；独立 App 的更新用同一把密钥，签名须绑定 App 身份，不能互相冒用。
  - **codacli 内核**：codacli（上游仓库 `Waitforw1nd/codacli`，原名 NoHumanCode；当前 Cargo 依赖固定在上游的指定提交，见 `crates/codaKernel/readme.md`）是系列共用 Agent 内核，不单列为产品、没有一级入口；在 Coda Bot 与独立 App 里以进程内链接融合进宿主、接替 pi，不可关闭或删除。
    Tauri 桌面共用 `codacli`，开发者设置显示内核状态并提供旧会话转换；`settings.agent.kernel` 的旧值只作兼容。模型路由、工具注册与 `reviewToolCall()` 审查、会话存储与身份仍由宿主负责；内核能力只在 codacli 仓库实现，本仓库只写适配。
    它的终端程序即 Harness 的 CLI 形态，在终端直接调用，沿用统一发布链路分发并另发 npm 包。外部内核仅开放给[桌面主人与主工作机可信接力 Bot 单聊](./bot.md#单聊本地内核)与桌面端 Coda Harness 的可选本地内核接入（官方 `agy acp`、本机 DeepSeek Harness `dsh --profile acp` 与本机 Codex CLI `codex app-server --stdio`，详见[外部内核规则](./harness.md)、`docs/harnessAcpDesign.md` 与 `docs/harnessDshDesign.md`），其中 Harness 仅限本机桌面主人交互式编程会话（含按[可信接力规则](./harness.md)逐台批准的原生设备接管）使用，不得用于后台任务；`agy` 不接任何模型代理，`dsh` 经内嵌的「Coda 模型路由」插件与宿主本机模型桥使用 Coda 账号模型与自定义模型（凭据与协议转换只在 Rust，插件只做传输），`codex` 在保留自身原生登录/模型的同时可经宿主本机模型桥（OpenAI Responses `/codex/v1/responses`）使用 Coda 账号模型与自定义模型（凭据同样不出 Rust）。
  - **设备支持**：iOS / iPadOS 26 起使用 `apps/ios` 原生 UIKit 和单 Rust 宿主，本机支持独立对话、群聊与记忆，电脑 Bot 手动切换。四个模块入口只访问电脑，Work 限协作空间。Android 保持卡牌舞台与本机单聊。详见[原生 iOS 设计](../iosNativeDesign.md)。
  - **兼容标识**：前端 `appMode` 统一为 `"bot" | "work" | "harness" | "science" | "news"`（旧本地存储 `"harness"` 自动迁移为 `"work"`）；Coda 工具名 `openInHarness` 保留以兼容会话历史（职责是在 Work 中打开工程）；旧设置 `codaWork.harness` 仅作老用户升级维护 Harness 模块包的兼容线索，不再用于切换 harness。

## Rust 优先

- **Rust 优先**（详见 `docs/productFamily.md` 第 3.3 节、[`docs/developerWhitepaper.md`](../developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](../nativeToolsAndRustBuildDesign.md)）：
  - 客户端各产品（Tauri 桌面、Android 与原生 iOS）的后端、内核与**内置工具**统一用原生 Rust 实现；客户端遗留 Bun 后端（`apps/desktop/server`、`packages/mcp`、`packages/dshHarness` 及 v1 工具插件构建）与桌面 DSH 兼容层已退役，不得恢复。
    唯一的非 Rust 例外是随桌面内嵌的 `dsh` 插件「Coda 模型路由」（`crates/codaHarness/assets/dsh/codaModelRouter.mjs`）：它运行在用户自己的 `dsh` 进程里，只做与模型桥之间的传输，不含业务逻辑、模型协议代码与凭据，不读写磁盘；`dsh` 只认 JS 插件且 Rust 原生扩展须随 `dsh` 版本逐平台编译，理由见 `docs/harnessDshDesign.md` §5.2。
    新增客户端能力与内置工具的后端一律写在 Rust crate，严禁在 `packages/tools/*` 新建 TS 工具包；内置工具专属前端 `.vue` 卡片与配置面板放 `apps/desktop/web` 按需懒加载。
  - 宿主无关的纯策略 TS（`packages/bot`）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `crates/codaPluginHost` QuickJS 中运行。
  - 客户端运行时与独立 App 均不打包 Bun。去 Bun 路线见 `docs/nativeToolsAndRustBuildDesign.md`：R1–R3 已完成（`build.rs` 由纯 Rust `codaBundler` 转译打包，内置工具全量原生化）；R4–R5（新建 `crates/codaTask` 以 `cargo xtask` 接管客户端脚本）尚未落地，`apps/desktop/shell/scripts/` 等现有开发、构建与发版脚本仍由 Bun 运行。
    客户端代码、脚本与 `build.rs` 严禁新增 `Bun.*`、`bun:*`、`@coda/file/bun`、`@types/bun` 或调用 `bun`。
  - 云端服务端与边缘 Worker（`apps/lite`、`apps/relay`、`apps/site`、`apps/workspace`、`apps/news` 等）继续用 TypeScript / Worker 原生运行。
- **外部项目只作参考**：技术栈与仓库保持统一（客户端宿主、内置工具与构建发版工具链用 Rust，云端服务端用 Bun/TypeScript/Express，前端用 Vue，内核用宿主选定的内核）；外部项目按本规范重写，不搬运其目录、依赖与锁文件。

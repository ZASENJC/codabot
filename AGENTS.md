本规范适用于整个仓库，是全仓最高优先级的唯一总纲硬性约束；与其他文档冲突时一律以本文件为准。客户端 Rust 模块、跨语言契约与插件体系的唯一技术规范白皮书为 [`docs/developerWhitepaper.md`](docs/developerWhitepaper.md)。新对话与每次任务开始前必须先读 [`docs/docMap.md`](docs/docMap.md)，按任务类型确定必读文档。维护者的生产运维、发布机器与版本记录规则不在本仓库：本机存在同级目录 `../codaOps/` 时，开工前另读其中的 `AGENTS.md`。

# 开发规范

## 文档先行、实时同步与唯一性

- **变更前必先读文档**：进行任何功能新增、更新、重构或接口/契约变更前，必须先按 [`docs/docMap.md`](docs/docMap.md) 阅读本规范、目标主文件夹与模块的 `readme.md` 以及对应领域的唯一规范文档（如客户端 Rust 与插件读 [`docs/developerWhitepaper.md`](docs/developerWhitepaper.md)、身份与计费网关读 [`docs/cloudSso.md`](docs/cloudSso.md)、前端视觉读 [`docs/designSystem.md`](docs/designSystem.md)、产品归属读 [`docs/productFamily.md`](docs/productFamily.md)），核清模块边界与既有约束后再编码。
- **更改后实时更新文档**：完成功能更新、重构或行为/契约/目录变更后，必须在同一次改动中实时修改或补齐受影响的主文件夹 `readme.md`、子包/crate `readme.md`、领域规范与文档索引，严禁源码已改而文档滞后。
- **清理过期与保证规则唯一性**：同一领域的现行开发规则只允许保留唯一权威文档，各文件夹 `readme.md` 只说明本目录职责、公开入口、运行边界与常用命令并链接到对应唯一规范，不得复制维护第二份规则。每次变更顺手清理或更正过期表述；已被取代的旧版规范、阶段规划与一次性排查记录直接删除（维护者需要留存时移入私有运维仓库归档），严禁新旧两套规则文档并存。

## 公开仓库内容边界

- 本仓库公开：代码、注释、文档、提交说明与推送的标签说明都不写主机别名与 IP、本机或服务器路径、凭据与密钥标识（含 Access Key ID、账号 ID）、生产数据与运行记录、合作方私有源码位置与商务信息，也不署 agent 名称。这些内容只放维护者私有运维仓库。
- 维护者专用脚本需要的主机、目录与凭据一律经环境变量读取，不在源码里写死。

## 命名与代码风格

- 实现简洁直接：少嵌套、无冗余分支、无不必要抽象；函数小而聚焦，只在复用或可读性有明确收益时抽取。优先复用已有工具函数与 Store 方法。
- **一律小驼峰**：自有变量、函数、ref、计算属性、事件处理函数、常量（不用全大写）、DOM 类名与样式选择器（SCSS 按 DOM 结构嵌套）、**所有新建文件与文件夹**（含组件文件，如 `showBox.vue`、`editorPanel/`）。禁止短横线、蛇形、帕斯卡、全大写文件名；仓库中已有例外不作参考。
- **模板标签禁止大驼峰**：自有组件的本地绑定名与标签用小驼峰（`import showBox from "./showBox.vue"` → `<showBox />`）；第三方组件优先用短横线标签（`<el-button />`、`<vue-flow />`）。
- **组件属性一律小驼峰**（含第三方组件、静态属性、动态绑定和具名 `v-model` 参数）：`showArrow`、`:nodeTypes`、`v-model:snapEnabled`，不写 `:node-types`。只有 Vue 语法与 HTML 标准强制的名称保留原写法：`v-if`、`v-model`、`aria-label`、`data-*` 等。
- 第三方导入保留原始导出名（`import { ElButton } from "element-plus"`），不为改大小写加 `as` 别名，名称冲突时才用别名。类型名按 TS 习惯命名；自动生成的声明文件不手改。
- Rust 源文件优先用单个小写单词，如 `window.rs`；需要多个词时仍用小驼峰。目录用小驼峰（如 `crates/codaCore`），Cargo 包名按 Cargo 惯例（如 `coda-core`）。`Cargo.toml`、`Cargo.lock` 等工具约定的文件名保留原名。客户端 crate 在根 Cargo workspace 显式登记，共用根锁文件；已有 `packages/musicAudio` WASM 包继续独立构建和锁定依赖。
- `.vue` 顶层区块顺序固定为 `<template>` → `<script>` → `<style>`。

## 模块边界

- **四大核心**：应用按 `apps/desktop/{shell,web,mobile,updateServer}`（客户端外壳、统一前端、Android 移动端与本地更新服务）、`apps/sso/{server,web}`（统一身份与计费）、`apps/gateway`（模型网关，独立进程与容器）、`apps/lite/server`（线上 Web 后端）组织；跨端接力中继 `apps/relay`（Cloudflare Worker，只依赖 SSO）独立部署，不属于任何一个核心。各应用互不直接穿透源码；云端 Bun 服务端路由生成、响应格式、校验中间件与多语言统一复用 `@coda/server-kit`；前后端共享契约与工程清单统一放 `@coda/contracts`；计费规则放 `@coda/billing`；SSO 与网关共用的数据库连接、会话与访问令牌核验、积分账本放 `@coda/sso-data`；跨端音乐目录与歌词服务放 `@coda/music-server`。
- **产品系列**（详见 `docs/productFamily.md`）：Coda 是以 **Coda Bot**（全平台个人 Agent）为主体的产品系列，另有 **Coda Harness**（面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户，不再兼容 DeepSeek Harness）、**Coda for Work**（工作台画布、工作管理与协作空间，仅桌面，画布协作先限定为单人跨设备，团队协作空间采用离线本地与自建 Cloudflare Worker `apps/workspace` 双形态）与 **Coda for Science**（面向科研，仅桌面，在本仓库单独立项）。Agent 内核 **codacli**（仓库 `Waitforw1nd/NoHumanCode`）是系列共用内核，不单列为产品，它的终端程序是 Harness 的 CLI 形态。产品 ID 为 `bot`、`harness`、`work`、`science`，新代码、设置键、路由与签名包 `kind` 都用这组 ID（`cli` 只作终端程序发布产物的签名 `kind`）；Work 前端包沿用 `@coda/workbench`、`kind: "workbench"` 与 `settings.workbench`，路由已重构为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间）。Harness、Work、Science 都可作为独立桌面 App 安装，也可作为模块装进 Coda Bot：两种形态共用同一套外壳源码与 Rust 核心，按构建档组装，不为独立 App 另写宿主、账号、审查或更新实现；同机共存时工程占用须跨 App 生效。在 Coda Bot 里一级入口依次为 Coda、Work、Harness、Science（模块已安装且启用才出现），每个模块可单独关闭（只管界面）或删除（删除前端包，保留工程、会话与设置）；模块的后端能力一律常驻宿主，不随模块删除。codacli 没有一级入口：在 Coda Bot 与独立 App 里是底层内核，以进程内链接深度融合进宿主、接替 pi，不可关闭或删除；Tauri 桌面仅使用 `codacli`，开发者设置显示内核状态并提供旧会话转换；`settings.agent.kernel` 的旧值只作兼容。没有 Rust 宿主的设备暂不支持本机对话，Android 可连接电脑使用。模型路由、工具注册与 `reviewToolCall()` 审查、会话存储与身份仍由宿主负责，内核能力只在 NoHumanCode 仓库实现，本仓库只写适配。Harness 的 CLI 形态在终端直接调用，沿用统一发布链路分发，另发 npm 包。Coda Bot 本身不可关闭或删除。模块包之间不互相导入，联动经宿主转接；下载的模块包与 Coda 同版本，用同一把更新密钥签名，并以 `kind` 区分；独立 App 的更新用同一把密钥，签名须绑定 App 身份，不能互相冒用。新代码按该文档第 5 节确定归属。前端 `appMode` 已统一为 `"bot" | "work" | "harness" | "science"`（旧本地存储 `"harness"` 自动迁移为 `"work"`）；Coda 工具名 `openInHarness` 保留兼容会话历史（职责是在 Work 中打开工程），旧设置 `codaWork.harness` 仅作老用户升级维护 Harness 模块包的兼容线索，不再用于切换 harness。
- **Rust 优先**（详见 `docs/productFamily.md` 第 3.3 节、`docs/developerWhitepaper.md` 与 `docs/nativeToolsAndRustBuildDesign.md`）：客户端各产品（Tauri 桌面与 Android 移动）的后端、内核与**内置工具**统一用原生 Rust 实现，客户端遗留 Bun 后端（`apps/desktop/server`、`packages/mcp`、`packages/dshHarness` 及 v1 工具插件构建）与桌面 DSH 兼容层已全面退役移除。新增客户端能力与内置工具的后端一律写在 Rust crate（严禁再在 `packages/tools/*` 新建 TS 工具包），内置工具专属前端 `.vue` 卡片与配置面板放 `apps/desktop/web` 按需懒加载；宿主无关的纯策略 TS（`packages/bot`）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `crates/codaPluginHost` QuickJS 中运行。客户端运行时与独立 App 均不打包 Bun，客户端编译与打包发版链路按 `docs/nativeToolsAndRustBuildDesign.md`（R1–R5）全面去 Bun 化（纯 Rust `codaBundler` + `crates/codaTask` `cargo xtask`），客户端代码与脚本严禁新增 `Bun.*`、`bun:*`、`@coda/file/bun`、`@types/bun` 或 `build.rs` 外调 `bun`。云端服务端（`apps/sso`、`apps/gateway`、`apps/lite`、`apps/relay`、`apps/workspace`）继续用 TypeScript / Worker 原生运行。
- **工作台、Harness 与 Science 模块包**：Work 的前端（`/work` 首页、`/workbench` 画布工作台与文件面板、`/workspace` 协作空间与素材库）在 `packages/workbench`（`@coda/workbench`），Coda Harness 的前端（独立编程 Agent 页与工作区嵌入页）独立拆包在 `packages/harness`（`@coda/harness`），Coda for Science 的前端（论文工作区入口、三栏文献/圆桌/对照图表工作区）在 `packages/science`（`@coda/science`）；宿主 `apps/desktop/web` 只保留 Coda 与多方共用组件。Work、Harness 与 Science 的后端能力（`/api/agent/*`、插件、工作区文件、`/api/workspace/*`、`/api/science/*` 等）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随前端包下载或删除。宿主分别只经 `apps/desktop/web/src/lib/workbench.ts` 的 `loadWorkbench()`、`lib/harness.ts` 的 `loadHarness()` 与 `lib/science.ts` 的 `loadScience()` 加载各自公开入口，不导入内部文件；模块包互不导入且不导入 `apps/*`，共享能力只经加载前注入的 `WorkbenchHost` / `HarnessHost` / `ScienceHost` 取用（安装版全局桥 `moduleBundleInstalled.ts` 同时挂载 `codaWorkbenchHost`、`codaHarnessHost` 与 `codaScienceHost`），Work 顶部切换的 Harness 覆盖层经宿主 `embeddedHarness` 转接，契约变化两边同改。Coda 不依赖模块包内部实现，只经页面控制接口调用。桌面 Coda Bot 正式构建均不打包 `@coda/workbench`、`@coda/harness` 与 `@coda/science`（设置 `CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed`），按需从主更新源下载与 Coda 同版本的签名包（同一把更新密钥、`kind: "workbench"`、`"harness"` 与 `"science"`），开发模式仍直接打包，独立桌面 App 按 `CODA_APP_PRODUCT` 内嵌对应模块前端并停用他模块；线上 Web（`--mode web`）**绝不打包也不提供 `@coda/workbench`、`@coda/harness` 与 `@coda/science`**（只保留 Coda Cloud 与跨端接力入口）；不得为下载另建信任根或放宽验签。三模块均可在「设置 → 模块」下载、删除与关闭（`settings.workbench.enabled`、`settings.harness.enabled`、`settings.science.enabled`，缺省开启）。工作台后端 `isWorkbenchInstalled()` / `workbenchInstalled` 与前端 `workbenchAvailable` 语义沿用；开关只管 Work 界面（关闭前先按工作台离开守卫保存并释放占用；关闭后已下载的工作台仍供 Coda 后台操作，未下载或删除后不提供）；Harness 关闭或删除前先离开 `/harness`（若在工作区打开了嵌入 Harness 覆盖层则自动切回原面板），关闭或删除仅隐藏入口与保留工程/会话；Science 关闭或删除前先经 `registerScienceLeaveGuard` 保存状态并释放工程租约后离开 `/science`（已安装的 `"science"` 折叠工具组在关闭界面后仍保留后台数据能力，删除后完全停用），其他 Coda 与 Work 能力不受影响。
- **内置工具与插件**（详见 `docs/developerWhitepaper.md` 与 `docs/nativeToolsAndRustBuildDesign.md`）：
  - **内置工具原生化**：客户端内置工具统一由 `crates/codaRuntime` 原生 Rust 实现并管理启停（`.disabled`）、卸载（`.removed`）、配置（`<data>/toolData/<id>/config.json`）与系统钥匙串凭据（既有 `packages/tools/*` 15 个子包按 R1–R3 全量迁入 `codaRuntime::builtinTools` 后整目录退役，禁止新增 TS 内置工具包；原工作区文件工具已按 R3a 在 `codaRuntime::builtinTools::files` 改名为 `"files"` 并做一次性幂等启动迁移，腾出 `"workspace"` 标识给 Coda for Work 协作空间 12 工具原生组与折叠工具组）；内置工具的对话卡片与设置面板统一放在 `apps/desktop/web/src/components/builtinTools/` 经动态 `import()` 按需懒加载（含协作空间 `workspace/{cfDeployCard,openWorkspaceCard}.vue`），画布共享类型与 Schema 收口至 `@coda/contracts`。
  - **自定义工具插件与画布/文档扩展**：用户导入或经 `pluginBuilder` 构建的自定义/第三方工具插件统一使用 v2 单文件 ESM 格式（`<data>/toolsV2/<name>.tool.js`，在 `crates/codaPluginHost` QuickJS 中经 `@coda/host` C1 门禁运行，v1 工具插件已全面移除）；节点、扩展、团队专属的组件、提示词、预设和业务逻辑放在所属插件包内，跨节点共享的放 `packages/nodeShared`（`@coda/node-shared`），`packages/nodeScaffold` 只放通用节点能力、构建配置和宿主接口，节点、扩展、团队仍按 v1 清单契约运行。
- **文件操作**：自有代码读写磁盘统一用 `@coda/file`（Bun 文件对象用 `@coda/file/bun`）。只有 `packages/file` 内部可以直接调用 `fs`、`Bun.file`、`Bun.write`；例外是尚未安装依赖的 CI 准备步骤，以及不含源码和依赖的发布步骤。`file` 子包只提供文件原语、原子写入和按路径排队；路径授权、工作区边界和业务锁由各业务模块负责；HTTP 传输适配、SDK 持久化、安装回滚也留在所属模块。覆盖保存完整快照用 `writeAtomic` / `writeAtomicSync`；只允许新建时用 `exclusive` 或 `flag: "wx"`，不能用“先检查是否存在再覆盖”代替。

- **Rust 限定檔案**：`@coda/file` 仍為 TS 唯一檔案原語；Tauri 桌面建置已收斂為單 Rust 宿主（不再攜帶 Bun sidecar，舊 `/_control/*` 代理與 `storageProxy`/`OfflineProviderProxy`/`GenerationResources`/`x-coda-internal-auth` 已移除），預設由 `coda_core::storage::DataRoots::resolve` 統一注入資料目錄，由 `coda_core::lease::Leases` 擔任工作區占用單一權威（對含 `.coda.json` 的工程目錄同步透過 `.coda/lease.{lock,json}` 跨行程／跨獨立桌面 App 互斥），並由 `coda_core` 直接承擔四項憑證與網路能力：(1) `coda_core::offlineProviders::OfflineProviderStore` 與 `modelProxy` 將離線自訂供應商 API Key 遷入 OS 鑰匙串（支援 4096 B 透明分片，磁碟 `data/offlineProviders/vaultState.json` 僅留非機密 metadata 與 43 字元 opaque handle，舊加密檔 `state.json`/`key` 保留至使用者同意清理）並代發帶憑證出站請求；(2) `coda_core::desktopAccount` 將桌面帳號 SSO 憑證遷入 OS 鑰匙串（`data/account/vaultState<hash>.json` 僅留非機密 metadata 與 handle，舊 `data/account/state*.json`/`key` 備份保留至使用者同意清理），在行程內代發帶憑證出站請求；(3) `coda_core::desktopAccount::RelayAgent` 持有出站 `/__relay/agent` WebSocket 並交由行程內原生路由轉發；(4) `coda_core::lanTls` 將 `relay`／`direct` 雙設定檔自簽 EC P-256 憑證與私鑰遷入 OS 鑰匙串（`lanTlsVault.json`／`mobileLinkTlsVault.json` 僅留非機密 metadata 與 43 字元 opaque handle，舊 `lanTls.json`／`mobileLinkTls.json` 備份保留至使用者同意清理），承擔 `0.0.0.0` 本機 HTTPS 終結與串流反代。四者均不提供 `getToken`、明文憑證與私鑰絕不離開 Rust；Tauri 下鑰匙串或授權錯誤一律直接報錯（503/401/403/409 等）、絕不靜默降級回舊加密檔（行動端維持不變）。Tauri 桌面建置的檔案寫入佇列收斂至 Rust `coda_core::storage::WriteQueue` 單一權威（統一 `ScopedFiles` 與 v2 插件 `fs.*` 產品寫入）；原格式 pi JSONL 由宿主校驗並保留原件後轉換，Coda v2 的宿主與原生寫入由會話鎖串行，Rust `SessionStore` 附帶原檔 SHA-256 做 CAS；行動端維持原有本機佇列不變。Tauri 桌面建置由 `coda_core::supervisor`（`GatewayHost` 與跨平台進程群／Windows Job Object `processGroup`）與長駐 `coda_core::gateway` 擔任 WebView 唯一公開回環入口（正式版直連行程內原生路由與隨包靜態頁，開發建置可附掛 Vite 上游；桌面 runtime 為 Tauri）。

## 多语言（后续执行，详见 `packages/i18n/readme.md`）

- 只有用户主动明确要求多语言适配时才实施；处理其他需求时，不自行翻译文案、调整语言范围或推进多语言模块改造。本节是后续规则，不代表现有功能已经改造。
- 后续适配的目标仅为简体中文、繁体中文、英语、日语、韩语、俄语和法语（法语尚未接入，当前代码为前六种）；移除其他语言的选择入口、字典及语言专属适配，不再维护。增加目标范围以外的语言须由用户另行明确要求。
- 多语言能力按语言模块组织，统一注册语言及其资源；前端、服务端和桌面端按运行环境通过公开接口复用，业务页面不硬编码语言分支。新增语言时集中补充该语言模块及注册，不修改公共业务逻辑。

## 云端对象存储（详见 `docs/cloudRuntime.md`）

- 线上 Web 已移除工作台与浏览器本地文件夹（`localDirectory.ts`、`webRelay.ts` 及 `/api/cloud/assets/upload` 已下线），R2 仅承载线上 Coda Cloud 的生成结果（`kind:"generated"`，页面经 `/api/cloud/assets/read` 预览或下载）以及保留的内部音乐提取写入（`bilibiliSources.ts`）。`input`/`generated` 素材创建 24 小时后由定时清理删除（工程仍有排队或运行中任务时顺延）。

- 素材字节只经以下两个各自独立的单入口模块读写，其他代码与前端不得直接接触 S3，S3 操作也不放进 `file` 子包：(1) `apps/lite/server` 素材仅经 `apps/lite/server/src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()`；(2) 模型网关音乐直连来源中继仅经 `apps/gateway/src/utils/gateway/musicSourceStorage.ts` 的 `createMusicSourceStorage()`（网关内只有这一个文件可以创建 `Bun.S3Client`、拼对象键、生成签名和删除对象；使用独立私有桶，不设对象 ACL，任何请求不带 `acl` 参数或 `X-Amz-Acl` 头，不开公开域名或 `r2.dev`，预签名 GET 地址仅在服务端转交上游、不返回客户端也不落库或日志）。
- 对象键固定为 `users/<userId>/projects/<projectId>/assets/<assetId>`，原始文件名只存为数据库元数据。Bucket 私有，不设对象 ACL，任何请求都不带 `acl` 参数或 `X-Amz-Acl` 头。AWS 需要允许限定在 `users/` 前缀内的 `s3:ListBucket`，否则读不存在的键会得到 403；403 不能当作“对象不存在”。
- 内部写入限定大小与可识别媒体类型（同时限制单用户与进程内并发）；不新增浏览器或桌面直传 S3 的接口，也不为此放宽 Bucket 策略或 CORS。
- 预览只返回有效期 600 秒、绑定单个对象的签名地址，返回前核对对象存在且大小与记录一致：对象缺失或大小不符返回 409；存储故障（403、5xx 等）返回 503 并保留 cause，不透传 S3 的错误 XML。下载由服务端转发，保留原文件名、`Content-Length`、`Content-Disposition` 和 Range 行为。
- 旧本地素材迁移：只有本地大小等于记录、且远端大小明确不等于记录时才允许覆盖；远端大小无法确定时按存储故障阻止启动，不当作 0。其他冲突一律阻止启动，并保留两端文件。
- cloud 模式缺少 `CODA_S3_*` 配置时直接启动失败，不回退到服务器本地目录。文档中不得把未验证的平台或付费生成写成已通过。

## 三租户身份与 Cloud SSO（详见 `docs/cloudSso.md`）

- **职责与边界**：`apps/sso/server` 唯一负责注册、登录、2FA、OIDC 签发、积分计费、充值（EZpay 与支付宝、微信支付、Stripe 官方接口）、上游站点与音乐伙伴对接，以及数据库结构与密钥初始化。模型网关（`/v1`、`/v1beta`）由 `apps/gateway` 独立进程提供，经 `@coda/sso-data` 以最小权限角色 `codaGateway` 直连同一 PostgreSQL 实时核验与记账（对路由策略与站点声明表只读，不建表、不生成密钥，须在 SSO 初始化后启动）；站点 `OIDC` 客户端密钥仅由 SSO 持有，合作站点伙伴客户端密钥（`CODA_SITE_*_PARTNER_CLIENT_*`，缺省整对回退 `*_MUSIC_*`）由 SSO 与网关共同持有以对 `pts_` 会话做 S2S 签名派发。`apps/sso/web` 是纯前端，不做任何鉴权或计费信任决策。`apps/sso/server`、`apps/gateway`、`apps/lite/server` 与客户端宿主源码互不导入，只经 HTTP 交互。数据库只用 Bun 内置 `SQL`，密码、签名与加密只用 `Bun.password` 与 `node:crypto`，不引入 ORM 或第三方 OIDC 库。`apps/lite/server` 作为 OIDC 机密客户端（BFF）接入 SSO。
- **固定三租户与配置驱动**：只有 `coda`（SSO 自建账号）、`siteA`、`siteB` 三个租户，不新增。所有 Origin 由配置驱动（`CODA_SSO_ORIGIN`、`CODA_SITE_A_ORIGIN`、`CODA_SITE_B_ORIGIN`、可选 `CODA_GATEWAY_ORIGIN`），业务代码不硬编码域名，均过同一套 HTTPS 根地址校验，缺失或两站相同时在监听前退出；Host/Origin 校验直接比对配置，不信任未经验证的 `X-Forwarded-*`。默认值与变量清单见文档 §17.2。
- **用户隔离**：用户唯一约束为 `tenant + subject`，同一邮箱在三个租户是三个用户。**禁止合并账号**，禁止跨租户使用会话、令牌、积分或资源，不做跨租户迁移、额度共享或故障切换，也不建立站点账号与 `coda` 账号之间的关联。租户由服务端认证结果决定并写入令牌 `tenant` 声明；客户端只能传 `tenant_hint` 预选登录页，不能提交站点地址、issuer、用户 ID 或角色。SSO 作为 NewAPI 站点的 OIDC 登录源时只允许 `coda` 用户，令牌固定 `aud="oidcUserinfo"`，只能调用 `/oidc/userinfo`，不得调用 `/v1` 或工作台。
- **OIDC 与令牌**：授权码 + PKCE `S256`，强制 `state`（`openid` 时强制 `nonce`），`redirect_uri` 逐字匹配；只有公开原生客户端允许 `http://127.0.0.1:{端口}/oidc/callback`（单次回调后关闭）。JWT 锁定 `alg="ES256"` 与已知 `kid` 并逐项校验声明。刷新令牌轮换在单个事务内 `SELECT … FOR UPDATE` 完成；检测到重用时在同一事务撤销整个令牌族与 `sid`。桌面令牌在 移动端由本机服务按 issuer 加密保存，在 Tauri 桌面建置由 `coda_core::desktopAccount` 存于 OS 钥匙串并由本机 Rust 受信代理代发带凭据请求（不向 Bun 暴露明文令牌），均不进入页面、localStorage 或日志。
- **实时核验与计费网关**：**所有在线模型调用只能经过模型网关（`/v1`、`/v1beta`）**（Bearer、Anthropic `x-api-key`、Gemini `x-goog-api-key` / `?key=` 均只接受 `aud="codaGateway"` 且含 `coda.gateway` scope 的访问令牌），网关逐请求实时核验 `sid`、用户状态、模型权益与路由策略并预扣积分，不用缓存放行（仅非授权输入的站点分组端点声明允许进程内短缓存 60 秒）；桌面、Harness 与工作台不持有上游站点 Key 或站点会话，不直连站点。工作台只读请求可本地验签，写请求必须调用 `/oidc/introspect`。所有出站与上游下载禁止重定向、强制 HTTPS 白名单并阻断私网/loopback SSRF。
- **离线自定义供应商**：仅桌面本机 `/api/desktop/providers/*` 可访问。旧版桌面与 Android 将配置密封存于 `data/offlineProviders/{key,state.json}`；Tauri 桌面建置默认将 API Key 迁入 OS 钥匙串（`coda_core::offlineProviders`），`data/offlineProviders/vaultState.json` 仅保留非机密 metadata 与 43 字符 opaque handle，并经仅绑 `127.0.0.1` 的 Rust 本机受信代理代发带凭据请求（不提供 `getToken`，通道／钥匙串故障直接回 503 不降级），原有旧加密文件 `state.json`/`key` 备份留存且不升版覆写直至用户明确同意清理。页面不返回明文 Key，修改 Base URL 时须重新提供或清空 Key；任务恢复严格绑定原 `customProviderId`，在线网关异常不静默切换到同名自定义供应商。
- **工作台会话**：`webSession.ts` 的 Web Locks 串行、`revision` 广播与 `x-coda-user` 比对继续适用（不一致或写请求缺失返回 409 + `x-coda-identity: mismatch`，`GET /auth/me` 例外，该头只作拒绝条件）。普通 401 不清除 Cookie，只有显式退出才清除。
- **权益、充值与管理员**：`coda` 租户用 SSO 整数积分账本，充值走 EZpay 或支付宝、微信支付、Stripe 官方接口（凭据整体密封、下单时快照进订单）；余额变更与只追加账本在同一事务内锁钱包完成，不允许负余额；各渠道通知先验签，再在同一事务内锁订单、校验 `pending -> paid`、核对收款方、唯一流水号与精确金额后入账。首个管理员只由 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` 授予已验证邮箱的 `coda` 用户，且须启用 TOTP 后才能管理。`siteA`/`siteB` 只展示站点实时数据（`quota: null` 不是无限，`modelIds` 为空即无可用模型），管理与充值只跳转站点 `/console`、`/console/topup`，SSO 不为站点租户记账，站点账单由站点唯一负责。
- **模型能力登记**：定价同步收录的每个模型都要有显式能力登记，或经过核对确认通用声明可用，流程见 [`docs/modelRegistration.md`](docs/modelRegistration.md)。视频与音乐必须按精确模型 ID 登记：视频只能在代码里登记渠道适配器（`packages/providers/src/compat/videoChannels/`，唯一登记点 `registrations`，步骤见 [`docs/videoChannelRegistration.md`](docs/videoChannelRegistration.md)）；音乐在 `packages/music/src/catalog.ts` 的音乐档案或 SSO 后台「能力规格（JSON）」的 `music` 中二选一登记。文本、图片、语音在 SSO 后台「能力规格（JSON）」填写能力。所有登记都不按模型名前缀或同步结果自动匹配，旧 ID 只增不删；能力以上游说明或实测为准，不猜测。SSO 后台在打开与同步后弹窗提醒未登记或待核对的模型，并比对上游声明的视频分辨率，有变化时由管理员选择直接同步到后台声明或手动同步（不自动改声明）；站点租户（`siteA`/`siteB`）的模型能力声明与已声明模型白名单开关同样在 SSO 后台「模型与能力」「上游与分组」维护（`CODA_SITE_*_MODELS` 仅作首次启动种子）。
- **状态码语义**：会话失效 401，积分不足 402，权限不足或跨租户操作 403，跨用户或跨租户访问资源 404，真实状态冲突 409，请求过频 429，上游响应无法解析 502，上游不可达 503。5xx 对外文案统一为「服务暂时不可用，请稍后再试」。
- **SSO 前端**（详见 `docs/designSystem.md` 与 `docs/cloudSso.md` §11.1）：`apps/sso/web` 只用 Vue 3 与原生语义元素，不引入任何第三方 UI 组件库；与 `apps/desktop/web` 共用 `--ui*` 语义 token，组件样式不硬编码色值、圆角与阴影；交互控件具备 `:focus-visible`、禁用态、加载态 `aria-busy` 与无障碍标签。对话框、输入控件与移动端弹层的具体尺寸以设计规范为准。

## 前端工作区文件

- 组件与前端工具统一使用 `apps/desktop/web/src/lib/workspaceFiles.ts` 默认导出的 `useWorkspaceFiles`（工作台包经 `WorkbenchHost.useWorkspaceFiles` 取用同一实现），不另封装 Axios，也不手拼 `/api/workspaces/files/*` 请求；方法与参数以该源码为准。`path`、`target` 是工作区内的相对路径，目录参数是绝对路径。线上 Web 已移除本地文件夹与工作台，`useWorkspaceFiles` 仅在桌面、移动与跨端接力/设备互联下通过宿主接口使用。
- 不传目录时，每次操作读取 Pinia 中当前项目的目录，此时须在 Pinia 初始化后的 `setup` 中创建实例。传入字符串则固定目录；传入 ref 或 getter 则每次读取最新值，值为空时报错，不回退到当前项目。新建项目尚未写入 Pinia 时，显式传入目录，之后统一使用 `list()` 返回的规范化 `directory`。
- 防抖、保存队列和跨 `await` 的多步操作，必须在开始时取得目录快照，后续步骤都用这个固定目录的实例。自动保存由所属页面管理。
- 文件内容结构由调用方自行校验（`readJson<T>` 不做校验）；错误原样抛出，不吞掉写入失败，也不无条件重试。

## 工程清单与工程位置（详见 `docs/crossDeviceHandoff.md`）

- `.coda.json` 是工程的身份，目录只是存放位置。解析统一用 `@coda/contracts/projectManifest`，前端读写经 `apps/desktop/web/src/lib/projectManifest.ts`；账号状态、租户选择与联网生产前的清单校验经 `apps/desktop/web/src/lib/cloudClient.ts`。不另建同步服务、第二份 schema，也不弱化校验。
- **跨端接力是核心能力，不得下线**：工程文件夹始终留在桌面本机，不上传、不在云端保存副本。接力由独立的中继服务 `apps/relay` 承担，只依赖 SSO、不依赖线上 Web，Web 可随时独立下线：Tauri 桌面登录后由 Rust `coda_core::desktopAccount::RelayAgent` 带 SSO 工作台访问令牌与中继保持一条 WebSocket（注册、状态与请求都在这条连接上），在内存中直接交本机路由转发；中继直接向 SSO 核验令牌（本地验 ES256，注册、续验与每个写请求调 SSO 实时核验），按令牌里的 SSO 用户 ID 隔离账号，设备列表、开关与设备元数据都在中继。中继地址取自 SSO `/api/sso/account/relay` 的 `workerOrigin`。浏览器接力是线上 Web 的可选入口：只有它用 Web 签发的票据，写请求回 Web 实时核验；Web 下线时只有浏览器入口不可用。接力默认关闭，开启后线上 Web 与手机的页面与接口都交给桌面执行：同账号接力已逐请求核验本人账号，权限等同电脑本机主人，只有必须在电脑本机完成或会切断接力的操作（`routes/guard.rs` 的 `relayLocalOnly`：账号与供应商、设备配对、切换电脑自身连接、本机文件对话框、`/mcp`、`/a2a`）除外；离线自定义模型仍不可用，经接力保存的例行任务执行时也只用账号模型；未核验账号的本地配对设备按共享设备规则限权。同一项目同一时刻只在一个客户端编辑（占用记录在 `coda_core::lease::Leases`，他端接管须用户确认）。不得恢复云端工程副本、R2 工作区或另建云端工程存储。
- 清单严格校验，不做静默修正。`siteId` 与 `userId` 必须同时为空或同时有效，只用于提示租户或账号不匹配，不作为授权依据。生成素材的本地路径为 `assets/generated/<assetId>.<ext>`，其他素材为 `assets/<assetId>.<ext>`。
- 新建工程或首次导入旧目录时，分配新的本地 UUID 和 `origin:"desktop"`，不继承已有绑定，本地生成不绑定账号，支持切换账号或离线使用自定义供应商。已知工程缺少清单时报错；目录移动前后的 `projectId` 必须一致。下线前接手到本地的 `origin:"cloud"` 工程照常作为本地工程打开，清单不改写，联网生产仍核对清单绑定，换站或换用户只给提示，不静默改绑或新建。
- 模型请求只使用 `modelId`；旧的 `[providerId, modelId]` 只读第二项，`providerId` 与 `newApi` 仅作审计。在线任务统一以 SSO Access Token 调用 `/v1`，后台任务以刷新令牌续期；离线或自定义供应商模型由客户端 Rust 宿主（`coda_core::offlineProviders` 与 `coda_runtime::model`）按显式 `customProviderId` 路由。历史伙伴音乐任务只查不重发；伙伴专用的来源上传与作品引用不能用登录凭证冒充，继续不对新任务开放。音乐改编续写与分轨提取的直连来源统一经模型网关 `/v1/music/sources*`（`aud="codaGateway"`）与独立私有桶中继，见 `docs/musicDirectSourceDesign.md`。

## Bot 本体（详见 `docs/botMode.md`）

- bot（界面名 Coda）是产品本体，工作区在 `~/.coda`，每个 Coda 有专属文件夹 `cd-<uuid>`，顶层 `shared/` 共用；Work（Coda for Work）、Harness（Coda Harness）、Science（Coda for Science）等产品系列模块装进 Coda Bot 使用，不是与 Coda 并列的“两种模式”。Coda 与各已安装启用模块按路由与左侧垂直居中竖向一级入口胶囊切换（`appMode` 取值 `"bot" | "work" | "harness" | "science"`，Coda 为 `/coda`、Work 为 `/work`、`/workbench` 与 `/workspace`、Harness 为 `/harness`、Science 为 `/science`，保留 `/home`、`/canvas`、`/module/*` 重定向）；切换不得中断另一边进行中的工作（切到 `/coda` 或 `/harness` 时已打开的 `/workbench` 留在后台保活；进入 `/science` 前先经守卫释放后台 `/workbench` 与 `/workspace` 租约与状态，离开 `/science` 前先经 `registerScienceLeaveGuard` 保存并释放租约）。宿主无关的人设、提示词、回复决策与权限放 `packages/bot`（不读写磁盘、不导入 `apps/*`），客户端原生回合的装配放 `crates/codaRuntime`（桌面 `src/desktop/`、Android `src/mobile/`），由外壳注入网关、模型和工具权威。桌面与 Android 均已完成单 Rust 宿主切流且不再携带 Bun。
- 本体运行在用户自己的设备上，桌面、安卓、设备互联与 Web 接力共用 `apps/desktop/web` 与 `crates/codaRuntime`。Android 只提供 Coda：连接电脑后端时直连代理电脑，未连接时运行进程内单 Rust 宿主（`Platform::Phone` 纯对话，工具目录为空，不含群聊协作），凭据经 `AndroidKeyStore` AES-256-GCM 密封保存；另有「创作」页经 `/api/ai/media/*` 在 Coda 工作区提交图片、视频、音乐异步任务（不作为对话工具）。Coda 回复与媒体任务在页面断开后继续运行，只有主人点停止才中止；手机本机由前台服务保活 Rust 宿主。数据保存在实际执行的本机，云端宿主须用户另行确认。
- bot 与 Work 的会话互不出现。bot 只经 `workbench` 工具操作最近项目中、通过当前请求工作区校验的工作台，由发起对话的页面在后台执行（主人正在 Work 编辑别的工程或他端占用时拒绝），不直接改工作台 JSON；没有页面的轮次不提供该工具。bot 文件工具只在 `~/.coda` 内读写：写限于当前 Coda 的 `cd-<uuid>/` 与顶层 `shared/`、`assets/`、`skill/`，`.agent/`、`.coda.json`、`bots.json` 只读。
- bot 的每次工具调用都经 `packages/bot` 的 `reviewToolCall()` 按主人选的权限模式（自动 / 每次询问 / 完全访问）审查：需要授权的操作须主人在授权卡上允许，没有提问通道时直接拒绝；自动模式下主人本轮原话已明确要求的操作可经复核执行，复核失败退回授权；硬性禁止的破坏性命令在任何模式下都不执行。harness 工具、bot 间协作与例行任务工具只对主人开放，统一由 `toolsForSender()` 判定；宿主和插件都不能放宽。
- 社交平台连接等周边能力作为可单独启停与配置的内置工具或自定义插件隔离实现，对话核心不含平台专属代码与提示词（内置连接器后端在 `crates/codaRuntime` 原生实现、配置面板在 `apps/desktop/web` 按需懒加载，自定义连接器走 v2 工具插件）。技术栈与仓库统一（客户端宿主与内置工具及构建发版工具链 Rust、云端服务端 Bun/TypeScript/Express、前端 Vue、宿主选定的内核），外部项目只作参考并按本规范重写，不搬运其目录、依赖与锁文件。

## 工具化与 MCP（Coda 对话可调用，详见 `crates/codaRuntime/readme.md`）

- **一份实现，多处对接**：项目内所有内置工具、自定义插件与业务模块对外提供的能力，一律以统一工具声明（`name`、`description`、JSON Schema 参数、取消感知执行器；内置工具在 `crates/codaRuntime` 原生实现，自定义 v2 插件经 `ToolPluginV2.createTools` 声明），每项能力只有一份实现。Coda、内置 Agent（Work / Harness / Science）与对外 MCP 都由宿主从同一份工具注册（`crates/codaRuntime/src/registry/tools.rs` 与 `ToolCatalog`）对接，不另写 MCP 专用或 Coda 专用实现，也不在 Skill 或提示词里复制工具逻辑。新增或改动的能力必须同时能在 Coda 对话中调用、经对外 MCP 暴露，否则视为未完成。
- **调用路径**：Coda 在进程内直接调用工具，不经本机 MCP 回连自己；对外 MCP 由宿主（`crates/codaRuntime/src/mcpServer` 与 `registry/mcpSource.rs` 的 `NativeMcpSource`）从同一注册包装，遵守现有开关、Bearer 凭证、Host/Origin 与工作区边界。用户接入的外部 MCP 服务由宿主作为客户端接入（`crates/codaRuntime/src/mcpClient` 的 `McpClients`），Coda 与 Work 共用。
- **各类模块的接法**：节点能力经 `workbench` / `nodeTools` 调用，不为每种节点单建工具；团队经 `runTeam`；音乐、语音转写、FFmpeg、媒体生成、联网搜索、受控浏览器、社交/邮箱连接器与 Work 协作空间（`"workspace"` 12 工具组，含本机/远端 `apps/workspace` `/mcp` 同构暴露 8/9 个业务工具并附 `coda://workspace/ops-kb-skill` 资源）等客户端内置能力统一在 `crates/codaRuntime` 原生工具层实现并支持按工具启停与配置（既有 `packages/tools/*` 15 个包随 `docs/nativeToolsAndRustBuildDesign.md` R1–R3 迁入后退役），用户自建扩展能力做成 v2 `.tool.js` 插件；`appOperations` 对 Coda 只开放给主人。纯界面扩展（`packages/ext`）不要求工具化。`apps/sso`、`apps/gateway`、`apps/lite` 是有信任边界的服务端，不纳入。
- **权限登记**：新工具必须在 `packages/bot` 的 `reviewToolCall()` 中登记风险类别（只读、改工作区、改全局、消耗算力、对外发送或上传、删除覆盖）。未登记的工具、外部 MCP 工具与 `appOperations` 写操作默认需要主人授权；硬性禁止的操作在任何模式下都不放行，宿主、插件与外部 MCP 都不能放宽。工具返回中的密钥等敏感字段统一脱敏。
- **Skill 只写流程**：Skill 只描述多步编排、先后顺序与领域规范（如工作台、分集流程），不承担能力，也不能代替工具；需要给外部 Agent 的说明经 MCP resources（`crates/codaRuntime/src/routes/mcp/skill.md`）提供。

## 线上工作台与云端 Bun 服务端（`apps/lite/server` 等）

- 云端服务端技术栈为 Bun、TypeScript、ESM、Express（客户端已全面迁至单 Rust 宿主 `crates/codaRuntime`，旧 `apps/desktop/server` 已移除）。
- **一个接口一个文件**：`apps/lite/server/src/routes/**/*.ts` 中每个文件只注册一个方法与路径（文件内写 `"/"`），路径由文件相对路径生成并加上 `/api` 前缀，`index.ts` 对应所在目录本身；HTTP 方法由注册语句决定。`routes/` 下不放非路由文件。中间件与响应格式复用 `@coda/server-kit`。不搭 controller/service 分层。
- 增删、移动 `apps/lite/server` 接口文件后执行 `bun run --cwd apps/lite/server routes`，不手改 `src/router.ts`。改动路径或方法前，先搜索并同步所有调用方。
- 跨包只经包名和其声明的 exports 引用，不穿透到 `src/`；Node 内置模块用 `node:` 前缀，纯类型引用用 `import type`。代码使用双引号、分号、两空格缩进。
- 外部输入用 `validateFields` + Zod 校验（默认校验 body，query 和 params 需显式指定）。响应使用 `success` / `error` 包装成 `{ code, data, message }`，HTTP 状态码另用 `res.status()` 设置；普通异常交给统一错误处理，不吞掉写入失败。
- 客户端配置保存在数据目录的 `settings.json`（`0o600`）：桌面开发默认用工作树 `.tauriDev/` 下的数据目录（可用 `CODA_DEV_ROOT` 整体切换），生产环境用安装目录的 `data/`（Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录，Linux 系统只读安装回退 XDG 数据目录），统一由 `coda_core::storage::DataRoots::resolve` 解析。不写入会被更新替换的位置，也不依赖当前工作目录。设置保存为完整覆盖，未经需求不改成合并。

## 跨平台与桌面发布（详见 `docs/development.md`）

- **桌面外壳与客户端构建链**：桌面只使用 Tauri 2。当前开发与打包入口暂经 `apps/desktop/shell/scripts/`（`dev.ts`、`build.ts`、`release.ts` 等），并已立项按 `docs/nativeToolsAndRustBuildDesign.md`（R4–R5）全量迁入纯 Rust `crates/codaTask`（`cargo xtask`）以彻底解除客户端构建发版链对 Bun 的依赖——迁移期间严禁再新增依赖 Bun API 的客户端脚本。开发态由 Vite 提供前端热更新、Rust 宿主从源码 `cargo run` 启动（单 Rust 宿主，不再起 Bun sidecar）；完整构建组装当前平台的 Tauri 应用（macOS 同时生成 DMG）；打包命令生成本机安装包。根 `appVersion.ts`（R4 后由 `coda-task` 原生读取）解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义基础配置，按 `CODA_APP_PRODUCT`（缺省 `"bot"`，可选 `"bot" | "work" | "harness" | "science"`）汇总各产品构建档：Coda Bot 沿用名称 `Coda Bot`、bundle ID `local.coda.desktop`、Cargo feature `product-bot` 与更新前缀 `stable-<平台>-<架构>-tauri-*`；独立桌面 App 分别使用 `local.coda.<product>`（`local.coda.work`、`local.coda.harness`、`local.coda.science`）、对应 `product-<product>` 后端 crate/特性裁剪与 `stable-<product>-<平台>-<架构>-tauri-*` 前缀，并统一沿用 SSO 公开原生客户端 `codaDesktop`（凭据按各自安装目录、bundle ID 与独立 App vault profile 隔离）；Electrobun 用户需手动安装 Tauri 版。WebView 不授予原始系统命令、更新安装或任意路径访问。

- **双分支协作与单主线**：`main` 为默认主分支与权威发布分支，只允许经本仓库 `dev` → `main` 的 PR 并由代码所有者手动批准后以 merge commit 合入；合入 `main` 后若 `package.json` 版本号为新版本，自动在 GitHub 托管运行器执行四平台构建、签名与启动检查并在全部通过后自动发布（手动触发发布工作流仅限仓库所有者）。`dev` 为日常开发分支，Windows、macOS、Linux、Android 共用 `dev`，不建长期平台分支或平台专属仓库；本地开发代理与协作者默认直接推送到 `dev`（`dev` 受规则集保护，禁止强推与删除），外部贡献者的 PR 一律开向 `dev`。自动化开发代理绝不向 `main` 推送，仅在用户明确要求时才开 `dev` → `main` 的 PR，不自行合并外部贡献者的 PR。依赖不兼容时换跨平台依赖、用 `optionalDependencies` + `os` 字段按平台安装，或打补丁（`patchedDependencies`），不为单个平台维护另一份锁文件。
- **差异收口**：桌面外壳的平台差异收在 `apps/desktop/shell/src/` 对应的 Rust 平台实现，业务只调用平台接口。Server 与 packages 只在系统交互处判断平台，并收在所属模块的单个函数里（能共用的放 `@coda/file` 或 `@coda/server-kit`）；前端只经 `@/lib/platform` 判断。已有散落分支改到该模块时顺带迁移。
- **默认跨平台写法**：路径一律用 `node:path` 拼接与比较，不手拼分隔符，不假设大小写敏感；子进程用参数数组，不拼 shell 字符串；新依赖须能在 Windows x64、macOS arm64、Linux x64 上安装。
- **Windows 验证与 PR CI**：改动涉及平台分支、原生辅助程序、安装器、打包脚本或新依赖时，在 Windows x64 环境运行 `bun install --frozen-lockfile`、`bun run typecheck` 与 Windows 构建，如实报告结果。CI 允许运行 PR 构建、启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）与只读 diff 的 AI 审查（`.github/workflows/pr.yml`、`review.yml`），不扩展为单元测试或自检套件。
- **更新链路按平台与产品独立**：同一 R2 主源目录（`coda-updates/desktop`）内，Coda Bot 各平台读写前缀 `stable-<平台>-<架构>-tauri-*` 的清单、签名、完整包与补丁，独立 App 各读写自己产品前缀 `stable-<product>-<平台>-<架构>-tauri-*`（不互相兼容，也不覆盖 Coda Bot 文件与 GitHub `latest`），补丁基线也按产品与平台读取；发布可只选部分平台，未选平台的更新文件保持不动。版本号仍全仓唯一且递增，未参与的平台直接跳过该版本；部分平台的发布或独立 App 发布均不设为 GitHub latest，且部分平台不同步 GitHub 备源。
- **更新信任根**：Rust 桌面端沿用 `apps/desktop/shell/updateKeys.json` 的官方預設公鑰，建置期以 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 配置；不得用執行時參數改寫，也不另建 Tauri 或工作台用的信任根。`crates/codaCore` 的驗證器沿用現行 Ed25519 信封與未壓縮 tar 的 SHA-256。
- **托管 CI 发布链路**：正式发布统一在 GitHub 托管运行器执行（`.github/workflows/release.yml`）：`dev` → `main` PR 经代码所有者手动批准并合入 `main` 后自动触发（仅当 `package.json` 版本号尚无对应 `v*` 标签时运行，也可在 `main` 由仓库所有者手动 `workflow_dispatch`），在托管机完成四平台构建、签名与启动检查，全部通过后经 `publishRelease.ts` 发布，不另写发布逻辑：每个平台先启动检查；线上清单已是更高版本时停止；草稿 Release 带安装包与 `SHA256SUMS`，R2 传完才公开；latest 只给最高的全平台正式版；说明由 DeepSeek 写中英文，失败时照常发布、标记待补并在提醒 issue 留言。Release 只带桌面与移动端安装包、Coda Harness CLI 压缩归档（`coda-cli-<CLI版本>-<平台>-<架构>.(tar.gz|zip)`，同时作为 `@codabot/cli` 及平台可选依赖 npm 包的同一份已验签二进制来源；首次发布 npm 须经用户同意）及 `SHA256SUMS`；`stable-*` 更新文件、`cli-<CLI版本>.sig.json`（`kind: "cli"`）与平台无关的 `workbench-<版本>.*`、`harness-<版本>.*`、`science-<版本>.*` 模块签名包只进 R2（每个版本只上传一次，先于平台清单），版本说明自动记录所链入的 `codacli` 提交。步骤见 `docs/development.md`「托管 CI 发布链路」。

## 生产部署

- 生产部署、热更新与回滚规程属维护者私有运维文档，不在本仓库。本仓库只描述服务的构建与配置方式；不得擅自部署、修改或清理生产服务及桶内既有数据。

## 本地测试与桌面落地

- **何时构建**：任务全部完成、收尾时，若本次改动涉及 `apps/desktop/**`、`packages/**`、根 `package.json` / 锁文件或构建脚本，先询问用户是否构建安装，得到同意后再执行；一个任务只在结束时问一次，中途不反复构建。只改文档或 `apps/sso`、`apps/gateway`、`apps/lite`、`apps/site` 时不提桌面构建，按各自方式验证（类型检查、构建或已授权的生产发布）。用户主动要求本地测试、重新构建或重新安装时直接执行。
- **构建前核对工作树**：对照 `git status`（含暂存区），存在不是本会话产生的未提交改动时不构建，列出这些文件说明原因，由用户决定；用户仍要求构建时，避免覆盖其他会话成果或中断其正在运行的任务。
- **构建流程**：停用并删除本项目已安装的桌面 APP，用当前工作树完整构建、安装并启动桌面 APP，验证应用启动、页面和受影响的关键功能。
- **本地构建与发布版保持一致（支持后续直接升级）**：默认不在本地安装或部署 Web 服务和 S3。线上 SSO 为 `https://auth.codabot.app`（OIDC issuer `/oidc`，`/sso/` 只是页面路径，不能作为 Origin），网关为 `https://gateway.codabot.app`，Web 工作台为 `https://web.codabot.app`，都是线上生产服务，不得当作可丢弃的开发环境操作；官网由 `apps/site` Cloudflare Worker 提供。本地构建与安装客户端时必须与线上发布版保持同一套配置：显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN`、`CODA_DESKTOP_WORKBENCH_ORIGIN` 为上述三个地址，保留主更新源 `CODA_DESKTOP_UPDATE_URL=https://dl.codabot.app/desktop` 与官方更新签名公钥 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`（`desktopConfig.ts` 默认从 `updateKeys.json` 读取官方公钥，除非用户明确要求隔离测试否则严禁置空；Android 真机安装同样以 `androidRelease=1` 使用维护者私有发布密钥签名），确保本机安装版后续可直接通过应用内自动更新或覆盖安装无缝升级。已有同提交正式发布归档时，优先安装该发布归档并同步 `self-extraction/<hash>.tar` 补丁基线。桌面安装版的 Work 工作台按应用版本号从主更新源下载；该版本尚未经 `publishRelease.ts` 发布时没有工作台包，本地验证工作台改用 `bun run dev` 或 `dev:desktop`（开发窗口加载工作台），不得为此改动验签或更新源。连接公网服务不等于验证了远端部署版本；不得擅自部署、修改或清理生产服务及桶内既有数据。
- 构建落地过程中需要联调时，用开发入口 `bun run dev`（`CODA_DEV_ROOT` 指向临时目录）或仓库外临时检出联调，测完删除临时数据，不作为最终安装版本。账号测试用上述公网 SSO；验证目标或用户要求隔离环境时另起独立环境，不影响生产数据。
- 清理只限已核实属于本项目的本地 APP、容器和可重新生成的构建产物；保留数据库、项目、素材、凭据、配置及持久数据卷，不清理其他项目或共享资源，必要时先备份。
- macOS 应用与 DMG 卷名：Coda Bot 固定为 **Coda Bot**（`Coda Bot.app`、`macos-arm64-CodaBot.dmg`）；独立 App 分别为 **Coda for Work**（`Coda for Work.app`、`macos-arm64-CodaForWork.dmg`）、**Coda Harness**（`Coda Harness.app`、`macos-arm64-CodaHarness.dmg`）与 **Coda for Science**（`Coda for Science.app`、`macos-arm64-CodaForScience.dmg`），安装于 `~/Applications/` 或 `/Applications/`。完整构建使用 `bun run build:desktop`（可通过 `CODA_APP_PRODUCT=work|harness|science` 指定独立 App）。

## 输出要求

- 回复始终使用中文；默认使用 TypeScript；优先给出最小可运行实现。
- **只实现当前明确要求的内容。** 新建组件、弹窗或面板时只搭指定的结构与交互，不自行添加占位文案、空状态、示例数据或后端逻辑。按用户指定的阶段推进，完成并验证后停下，等待下一步指示。
- 每个独立功能或修复版本都写简短中文说明，保存于提交说明；说明具体行为变化、实际验证及已知限制，让后续会话无需聊天记录也能判断版本用途与回退位置。维护者的 checkpoint 标签与版本记录按私有运维仓库的规则登记，不覆盖旧标签。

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

## 测试与检查边界

- **测试由软测人员负责，代码中不新增测试模块**：不写 `.test.ts`、`.spec.ts`、`check*.ts` 等测试或自检文件（按实际用途判断，不看文件名），也不通过改名、mock/fixture、测试专用导出，或在源码、注释中嵌入断言来绕过这条限制。
- 不新增测试框架或测试依赖，不在 package scripts 里加测试、自检入口，也不把检查或依赖安装隐式绑定到开发、构建命令上；CI 允许运行 PR 构建、启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）与 AI diff 审查。
- 可以显式运行已有的 `typecheck`、构建和手动验证；如实报告结果，编译通过不等于功能验证通过。
- 同一验证流程只尝试一次；遇到权限、环境或其他阻碍时直接跳过该流程，不反复重试或换路绕行，在结果中说明未验证的内容与原因。其他不受阻的必要检查照常执行。
- **运行时业务校验必须保留**：入参校验、权限与路径边界、冲突保护、更新检查、环境检测、调试功能，不因名字里带 `check`、`assert`、`debug` 就删除。

## 代码审查轮次（执行代理 + 审查子代理）

适用于由独立子代理（或另一会话）审查本会话改动的所有任务，不论使用哪个模型。审查代理只读，不改文件。

- **最多 3 轮**：同一任务改动后的代码审查（首审加复审）最多 3 轮。方案预审可选，最多 1 次，不计入。每次送审并拿到结论记为 1 轮；补发、更正或重发送审内容同样计入。第 3 轮后仍有阻断项时停止修补，不自行开第 4 轮，在结果中如实列出未闭合项、已尝试的修复和建议，由用户决定；未签收的不写成“审查通过”。
- **只有阻断项卡签收**：P0/P1（安全或信任边界、数据丢失、核心功能错误、违反本规范硬性约束、本轮修复引入的回归）必须闭合。P2 及以下不阻断签收：在需求范围内且改动小的，可在已有轮次内顺手修；其余写入提交与 checkpoint 的已知限制，不为 P2 单独追加轮次。
- **范围锁定在需求与本次 diff**：审查只针对本次需求涉及的改动，工作树中其他会话的改动明确排除。审查中发现的既有问题或超出需求的加固建议只记录，不在本任务内扩展实现（用户明确要求的除外）。执行代理不为迎合审查引入需求外的新机制（新状态机、生命周期管理、重试层等）；确有必要时，先在送审说明中写明理由。
- **送审前自查**：用 `git diff` 确认补丁已落盘，跑完受影响范围的 `typecheck`，并自查本轮修复是否破坏原有行为后再送审。送审说明只列本轮改动文件及对应上一轮哪几条意见，不复述大段实现。
- **复审只看增量**：复审只核对上一轮意见是否闭合、本轮改动是否引入回归，不重新全量审查、不新开无关话题。同一问题连续两轮未闭合时，回退或简化该处修复（选边界更清楚、改动更少的写法），不继续叠补丁。
- **独立需求分开审**：多个独立需求（如多个 Issue）分开送审、分开签收、分开提交，不合并成一组大 diff。
- 最终说明写明审查轮数、最终结论和仍保留的 P2 及以下问题。

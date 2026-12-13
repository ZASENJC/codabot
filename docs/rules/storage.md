# 文件、凭据和工程接力

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 文件、数据与凭据

- **TS 文件操作**：自有 TS 代码读写磁盘统一用 `@coda/file`（云端 Bun 服务的 Bun 文件对象用 `@coda/file/bun`）。只有 `packages/file` 内部可以直接调用 `fs`、`Bun.file`、`Bun.write`；例外是尚未安装依赖的构建准备步骤，以及不含源码和依赖的发布步骤。
  `file` 子包只提供文件原语、原子写入和按路径排队；路径授权、工作区边界和业务锁由各业务模块负责，HTTP 传输适配、SDK 持久化、安装回滚也留在所属模块。覆盖保存完整快照用 `writeAtomic` / `writeAtomicSync`；只允许新建时用 `exclusive` 或 `flag: "wx"`，不能用“先检查是否存在再覆盖”代替。
- **客户端数据与凭据**（Tauri 桌面单 Rust 宿主，详见 `docs/developerWhitepaper.md`）：
  - **数据目录与配置**：数据目录统一由 `coda_core::storage::DataRoots::resolve` 解析：桌面开发默认用工作树 `.tauriDev/`（可用 `CODA_DEV_ROOT` 整体切换）；生产用安装目录的 `data/`（Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录，独立 App 在 macOS 同目录共存时按产品用 `data-work` / `data-harness` / `data-science`，Linux 系统只读安装回退 XDG 数据目录）。
    不写入会被更新替换的位置，也不依赖当前工作目录。客户端配置保存在数据目录的 `settings.json`（`0o600`），保存为完整覆盖，未经需求不改成合并。
  - **占用与写入**：`coda_core::lease::Leases` 是工作区占用的唯一权威（含 `.coda.json` 的工程目录经 `.coda/lease.{lock,json}` 跨进程、跨独立桌面 App 互斥）；文件写入队列以 `coda_core::storage::WriteQueue` 为唯一权威（统一 `ScopedFiles` 与 v2 插件 `fs.*` 写入）。
    原格式 pi JSONL 由宿主校验并保留原件后转换；Coda v2 会话的宿主与原生写入由会话锁串行，`SessionStore` 附带原文件 SHA-256 做 CAS。行动端维持原有本机队列。
  - **凭据不出 Rust**：离线自定义供应商 API Key（`coda_core::offlineProviders` 与 `modelProxy`）、桌面账号 SSO 凭据（`coda_core::desktopAccount`）与局域网自签 TLS 证书私钥（`coda_core::lanTls`）一律存入系统钥匙串，磁盘只留非机密元数据与 opaque handle；带凭据的出站请求、出站 `/__relay/agent` WebSocket（`RelayAgent`）与 `0.0.0.0` 本机 HTTPS 终结均在 Rust 进程内完成。
    严禁提供 `getToken`，明文凭据与私钥绝不离开 Rust。旧加密文件备份保留到用户同意清理；Tauri 下钥匙串或授权错误一律直接报错（503/401/403/409 等），绝不静默降级回旧加密文件（行动端维持不变）。
  - **唯一入口**：`coda_core::supervisor`（`GatewayHost` 与跨平台进程组 / Windows Job Object）与常驻 `coda_core::gateway` 是 WebView 唯一公开回环入口；正式版直连进程内原生路由与随包静态页，开发构建可附挂 Vite 上游。

## 前端工作区文件

- 组件与前端工具统一使用 `apps/desktop/web/src/lib/workspaceFiles.ts` 默认导出的 `useWorkspaceFiles`（工作台包经 `WorkbenchHost.useWorkspaceFiles` 取用同一实现），不另封装 Axios，也不手拼 `/api/workspaces/files/*` 请求；方法与参数以源码为准。
  `path`、`target` 是工作区内的相对路径，目录参数是绝对路径。它只在桌面、移动与跨端接力/设备互联下经宿主接口使用（线上 Web 已无本地文件夹与工作台）。
- 不传目录时，每次操作读取 Pinia 中当前项目的目录，此时须在 Pinia 初始化后的 `setup` 中创建实例。传入字符串则固定目录；传入 ref 或 getter 则每次读取最新值，值为空时报错，不回退到当前项目。新建项目尚未写入 Pinia 时显式传入目录，之后统一使用 `list()` 返回的规范化 `directory`。
- 防抖、保存队列和跨 `await` 的多步操作，必须在开始时取得目录快照，后续步骤都用这个固定目录的实例。自动保存由所属页面管理。
- 文件内容结构由调用方自行校验（`readJson<T>` 不做校验）；错误原样抛出，不吞掉写入失败，也不无条件重试。

## 工程清单与工程位置（详见 `docs/crossDeviceHandoff.md`）

- **清单即身份**：`.coda.json` 是工程的身份，目录只是存放位置。解析统一用 `@coda/contracts/projectManifest`，前端读写经 `apps/desktop/web/src/lib/projectManifest.ts`；账号状态、租户选择与联网生产前的清单校验经 `apps/desktop/web/src/lib/cloudClient.ts`。不另建同步服务、第二份 schema，也不弱化校验。
- **清单严格校验**，不做静默修正。`siteId` 与 `userId` 必须同时为空或同时有效，只用于提示租户或账号不匹配，不作为授权依据。生成素材的本地路径为 `assets/generated/<assetId>.<ext>`，其他素材为 `assets/<assetId>.<ext>`。
- **新建与导入**：新建工程或首次导入旧目录时，分配新的本地 UUID 和 `origin:"desktop"`，不继承已有绑定；本地生成不绑定账号，支持切换账号或离线使用自定义供应商。已知工程缺少清单时报错；目录移动前后的 `projectId` 必须一致。下线前接手到本地的 `origin:"cloud"` 工程照常作为本地工程打开，清单不改写，联网生产仍核对清单绑定；换站或换用户只给提示，不静默改绑或新建。
- **跨端接力是核心能力，不得下线**：
  - 工程文件夹始终留在桌面本机，不上传、不在云端保存副本；不得恢复云端工程副本、R2 工作区或另建云端工程存储。
  - 接力由独立中继服务 `apps/relay` 承担，只依赖 SSO、不依赖线上 Web（Web 可随时独立下线）。Tauri 桌面登录后由 `coda_core::desktopAccount::RelayAgent` 带 SSO 工作台访问令牌与中继保持一条 WebSocket（注册、状态与请求都在这条连接上），在内存中直接交本机路由转发。
    中继直接向 SSO 核验令牌（本地验 ES256，注册、续验与每个写请求调 SSO `/api/auth/me` 实时核验），按令牌里的 SSO 用户 ID 隔离账号，设备列表、开关与设备元数据都在中继；中继地址取自 SSO 公开 `GET /api/meta` 的 `relay`（`mode` 与 `workerOrigin`）。
  - 浏览器接力是线上 Web 的可选入口：只有它用 Web 签发的票据，写请求回 Web 实时核验；Web 下线时只有浏览器入口不可用。
  - 登录后的接力默认值、用户选择与主工作区例外见[跨端接力](../crossDeviceHandoff.md#4-跨端接力)。开启后线上 Web 与手机的页面与接口都交给桌面执行；同账号接力已逐请求核验本人账号，权限等同电脑本机主人，只有必须在电脑本机完成或会切断接力的操作除外（以 `routes/guard.rs` 的 `relayLocalOnly` 为准：账号与供应商、设备配对、切换电脑自身连接、本机文件对话框、`/mcp`、`/a2a`、Harness 远程与 ACP、Science 的 Zotero 本机桥接与绘图重跑、Work 协作空间的本地空间增删切换、Cloudflare 部署、代理令牌签发吊销、归档与 Notion 导入）。
    离线自定义模型经接力不可用，经接力保存的例行任务执行时也只用账号模型；未核验账号的本地配对设备按共享设备规则限权。
  - 同一项目同一时刻只在一个客户端编辑（占用记录在 `coda_core::lease::Leases`，他端接管须用户确认）。

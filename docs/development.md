# 开发与扩展指南

[返回 Coda Bot 首页](../README.md) · [文档目录](./readme.md) · [贡献指南](../CONTRIBUTING.md) · [开发规范](../AGENTS.md)

本文收录插件开发、源码运行、桌面打包和更新发布的详细说明。首次参与开发，可先阅读贡献指南。

## 🧩 插件与模型扩展

在线插件市场已关闭，客户端不再请求市场列表，也不提供网页版市场入口。设置侧栏的“插件模块”分组包含“插件管理”和“独立模块”：在“设置 → 插件管理”中通过本地文件安装，并启停、配置、导出或卸载已安装的节点、工具、文件扩展、技能与 Agent 团队，面板顶部保留 [开发者文档](https://qcn7xdsqgc4z.feishu.cn/docx/KNBNd9naqolsy6xjAOCcEAkqnRd)。完整的清单契约、文件头格式、运行环境过滤、安装版本校验、内置同步与开发流程详见 [插件清单与运行规范](./pluginSpecification.md)。

| 扩展类型 | 用途 | 开发入口 |
| --- | --- | --- |
| 节点 | 为工作台增加交互组件、输入输出端口与节点操作。 | [节点脚手架](../packages/nodeScaffold/readme.md) · [内置节点](../packages/nodes) |
| 工具 | 为 Agent 增加工作区操作、搜索、媒体生成等能力，可附带交互 UI。 | [工具脚手架](../packages/toolScaffold/readme.md) · [内置工具](../packages/tools) |
| 技能 | 用 `SKILL.md` 和附属资料描述创作流程、方法与操作约定。 | [内置技能](../packages/skills) |
| 文件扩展 | 为工作区增加可识别的文件格式与打开方式。 | [扩展脚手架](../packages/extScaffold/readme.md) · [内置扩展](../packages/ext) |
| 团队 | 组织多成员协作提示词、技能、知识与私有工具，支持 `runTeam` 与 A2A 调用。 | [团队脚手架](../packages/teamScaffold/readme.md) · [内置团队](../packages/teams) |

四类插件（`tool`、`node`、`ext`、`team`）统一使用 `@coda/contracts/pluginManifest` 的严格新格式清单（`schemaVersion: 1`、`type`、`apiVersion: 1`、严格 SemVer 2.0.0 `version`、无凭据 `https://` 的 `repository`、`license` 等）：单文件插件由脚手架在产物首行写入 `/*! codaTool:<JSON> */`、`/*! codaNode:<JSON> */` 或 `/*! codaExt:<JSON> */`，团队由包内 `team.json` 与 `readme.md` 声明，技能在 `SKILL.md` frontmatter 的 `metadata` 中声明 `version`、`displayName`、`author`、`repository` 与 `license`。旧 `github` 字段（含 `github:` 与技能 `metadata.github`）已移除、不兼容，系统也不再提供无文件头或旧版清单的自动兼容回退；旧格式、缺少文件头、头部损坏或 `schemaVersion` / `apiVersion` 高于宿主支持版本时直接加载失败（在已安装列表中显示 `loadError`）或拒绝安装并返回 HTTP `400`。

节点与文件扩展通过 `environments`（`"desktop"`、`"web"`，缺省 `["desktop"]`）声明运行环境，线上 Web 后端（`apps/lite/server`）只列出并只允许读取声明含 `"web"` 的内置节点与扩展；工具与团队固定只在桌面后端运行，不在清单中声明 `environments`。列表接口的内置身份 `builtin` 直接根据当前发行包内置目录的文件名集合（`req.app.locals.builtinPlugins`）判定，按 `author === "Coda Bot"` 判断内置的旧逻辑已移除、不兼容。桌面启动时，单文件内置插件经 `initializeBundled` 与 `data/<type>/bundled.json` 哈希同步（其中 `fishPet` 通过 `disabledOnFirstInstall` 仅在首次安装且无记录时默认写入 `fishPet.disabled`；已下线的旧内置插件如 `qqOnebot` 通过 `retiredBundled` 自动清理残留文件）；用户卸载插件时写入 `<name>.removed` 标记防止重启或升级自动恢复；不符合现行规范而无法解析的同名旧文件会先原样备份为 `<文件名>.<内容哈希>.invalid`，再替换为内置版本。

节点、工具与文件扩展的配置表单统一使用 `@form-create/element-ui` 的规则；有必填项未填写时，配置按钮会显示红点。工具只接收自身配置，宿主不向工具直接传递完整应用设置。配置规则中标记 `sensitive: true`、`props.type === "password"` 或键名匹配敏感凭据（含 `cookie`、`token`、`apiKey`、`password`、`secret` 等）的字段，在管理接口与 MCP 输出中统一由 `redactSecrets` 脱敏为 `"[REDACTED]"`。

媒体接口包含图片、视频和音频，实际能力由当前站点目录与权益共同决定。`packages/providers` 只包含服务端内部的 NewAPI 协议实现，不是可安装供应商体系；不接受用户手工 Key、自定义上游或第三方供应商插件。技能既可以全局安装，也可以放在当前工作区的 `skill/` 目录，同名时优先使用工作区版本。

需要从外部 Coding 工具操作 Coda Bot 时，在“设置 → MCP”开启服务并复制客户端配置，支持 HTTP 与 stdio 连接。工作台和节点等界面操作需要保持 Coda Bot 窗口或网页打开，详见 [MCP 接入说明](../packages/mcp/readme.md)。

<details>
<summary><strong>通过网页唤起桌面安装插件</strong></summary>

安装桌面客户端后，网页可通过 `coda://install` 请求安装插件。应用会先展示类型、文件名和下载地址，用户确认后再下载与安装。

```ts
const link = new URL("coda://install");
link.searchParams.set("type", "node");
link.searchParams.set("url", "https://example.com/plugins/exampleNode.umd.js");
window.location.href = link.href;
```

| `type` | 文件格式 | 安装位置 |
| --- | --- | --- |
| `node` | `.umd.js` | `data/nodes/` |
| `tool` | `.tool.js` | `data/tools/` |
| `skill` | `SKILL.md`、`.zip`、`.tar`、`.tar.gz`、`.tgz` | `data/skills/<name>/` |
| `ext` | `ext-*.umd.js` | `data/ext/` |
| `agent` | `.agent.zip` | `data/agents/<name>/` |

下载地址须为不含账号密码的 HTTP/HTTPS，文件名来自 URL 路径。同名节点、工具、文件扩展、技能和团队仅在待安装严格 SemVer 版本高于已安装版本时允许直接更新；同版本、降级、现有版本缺失/损坏，或团队存在本地修改/缺少 `.codaInstall.json` 安装记录时均返回 HTTP `409`，覆盖或降级需在开发者选项中使用强制安装。模型供应商不是可安装的插件类型。

普通插件、团队包与技能包最多 20 MB，解压后总大小也受此限制（最多 2000 个条目）。技能包支持 ZIP 和 TAR，须包含带有 `name`、`description`（及可选 `metadata.version`、`metadata.repository`、`metadata.license`）frontmatter 的 `SKILL.md`，附属资源放在其所在目录内。TAR 包使用普通 USTAR 格式，不包含链接及 PAX/GNU 扩展条目。

Windows 安装器负责注册协议；macOS 需要将应用放入 `/Applications` 或 `~/Applications`。普通浏览器开发模式不注册桌面协议。

</details>

---

## 🛠️ 开发与构建

前端、业务服务和桌面端在同一个 Bun Workspaces 仓库中维护。

| 层级 | 技术 |
| --- | --- |
| 运行时与包管理 | Bun 1.4.4（`packageManager`；桌面应用内置运行时为 Electrobun 2.0.1 自带的 1.4.0）、Bun Workspaces |
| 前端 | Vue 3、Vite、TypeScript、Pinia、Element Plus、Vue Flow |
| 服务端 | Bun、Express 5、Zod |
| Agent | Pi Agent SDK、工具插件、Markdown 技能与记忆 |
| 桌面 | Electrobun；Windows 使用 WebView2 和 NSIS 安装器 |
| 3D 与媒体 | Three.js、FFmpeg、内置站点模型协议 |

### 本地开发

先安装 Git 和项目指定版本的 [Bun](https://bun.sh/)，然后执行：

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install

# 首次开发或修改插件后，构建工具、节点、扩展与团队并同步到 data/
bun run dev:plugins

# 同时启动 Web 与业务 Server
bun run dev
```

打开 `http://localhost:5173`。独立 Server 默认只监听本机 `127.0.0.1:3000`（需要让其他机器直接访问时显式设置 `CODA_SERVER_HOST`），Web 开发服务会代理 API 请求。`dev` 不会自动构建或同步插件，因此首次启动需要上面的 `dev:plugins` 步骤。这组命令用于按需进行源码开发，不是本机测试版本的默认落地方式。

工作台顶部项目选择器通过 `Teleport defer` 挂入同一轮渲染创建的容器；必须等父页面挂载后再解析目标，否则首次进入项目会中断组件更新，导致节点菜单和上传入口停留在初始状态。

文件面板的「快速打开」支持按文件路径或节点名称过滤。结果数随关键词更新；匹配超过 100 项时显示总匹配数，列表展示前 100 项。

工作台、文件和嵌入式 Work 共用工作区顶栏：左侧为项目菜单与工作台选择器，中间为模式切换，右侧为 Agent 入口；选择器仅在画布激活时挂载。顶栏实际高度通过 `--workspaceHeaderHeight` 供文件面板、嵌入式 Work 与画布工具避让，窄窗口换行后同步更新。文件面板不另画顶部分隔线；Work 保留其左侧返回入口，独立打开时维持原布局。

Work 首页版式见[设计规范](./designSystem.md) §11.8：项目分排列（默认）与幻灯片两种展示，右上角切换。幻灯片在页面正中，卡片随可用宽度轻微堆叠，窄窗口压缩间距与卡宽；鼠标左右移动、滚轮、横向触控板连续滑动，方向键逐张切换，右侧「+」固定不动。排列为瀑布流，「+」在底部居中。零项目时显示名称条与工作区加号，工作区必选，名称留空取文件夹名称；创建或打开期间禁用切换。

工作台实时保存：改动后 500ms 写盘，窗口隐藏或关闭时立刻写出，退出项目不再确认。还有任务在运行时提醒一次，主人仍可退出：带 `requestId` 的媒体与音乐任务在服务端继续，重新打开节点时续查原任务；文本、局部重绘和 Agent 回复依赖页面，退出后中止。

工作台與新節點文本 AI 經 `WorkbenchHost.ai.run`／`NodeAiHost.run` 呼叫高層宿主能力，pi 與 SSE 留在 `apps/desktop/web/src/lib/workbenchAi.ts`；`workbenchHostVersion` 為 3（v3 起 Work 首頁與獨立模組頁也在工作台包內），Rust 與 TS 驗签檢查同步。已發布節點 UMD 的兩個 pi external/global 保留，`codaNodeHost.ai` 仍提供五個舊匯出，升級 SDK 時須同步。工作台工具的节点摘要包含 `serial`，支持用 `#4` 等画面编号精确查找；连线仍使用真实节点 ID 与端口方向。Coda 的工作台操作说明保留完整 JSON Schema（含 required）。

图片像素尺寸（如 `1024x1024`）已决定比例，节点只展示与当前尺寸相符的比例；服务端拒绝同时携带冲突尺寸和比例的请求。K 单位模型仍支持独立选比例。通用目录的图片默认比例与像素尺寸一致，明确的图片模型名称优先于视频或音乐计费分组，避免把图片模型送入视频接口。

音频转文本通过同一个服务端接口选择系统或 Whisper 引擎。在“设置 → 扩展 → 音频转写”可选择自动、系统、Whisper 并配置程序/模型路径。Windows/Linux 共用 whisper.cpp + 已配置 FFmpeg 的本地 CPU 后端，macOS 自动模式优先 `SpeechAnalyzer` / `SpeechTranscriber`，也可显式改选 Whisper。引擎和模型是单独准备的本地运行依赖，启动及构建不自动安装。程序/模型路径只允许本机配置；接力客户端只调用执行设备已配置的引擎。显式选择引擎后不静默切换到浏览器或付费服务，详见 `packages/asr/readme.md`。

macOS 系统助手随桌面包构建，构建机需提供 macOS 26+ Speech SDK；旧 macOS 仍可启动应用，并可配置 Whisper。系统语言模型在首次使用系统转写时安装。没有可用能力时入口禁用并说明原因，不录制麦克风替代音频文件。DuckDuckGo 上游限流以 429 标识，提示停止本轮重复检索及当前设置路径，不自动更换付费服务。

模式选择页与 Work 首页共用字符潮汐背景，固定使用内置默认参数，不设调参入口。阵风云层使用独立于字符亮度的平滑密度遮罩，沿现有风向与速度移动；云心完全遮住字符、涟漪和拖尾辉光，边缘柔和渐隐。遮罩通过场纹理的 alpha 通道传递，在字符最终透明度计算后生效。

### 本地测试与桌面落地

何时构建与构建流程按 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地)：任务结束时，改动涉及桌面安装包内容（`apps/desktop/**`、`packages/**`、根依赖或构建脚本）才询问是否构建安装，同意后移除本项目已安装的桌面 APP 与本次测试容器，再从当前工作树完整构建、安装、启动并验证；工作树里有非本会话的未提交改动时先不构建。线上 SSO 为 `https://auth.codabot.app`（账户中心页面 `/sso/`），网关为 `https://gateway.codabot.app`，Web 工作台为 `https://web.codabot.app`，均部署在开发机 Linux 构建机。本地不安装 Web 或 S3，也不把 Docker APP 作为最终安装版本。

落地过程中需要联调时可临时构建并运行 Docker APP，测试完成即停用并删除本次容器。执行前核实资源归属并保护持久数据。本地构建与安装客户端须与线上发布版本保持一致以支持后续应用内直接升级：显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app`、`CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app`、`CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app`（接力中继与素材上传等 `/api/cloud` 接口，未设置时与 SSO 同源），并保留默认主更新源 `https://dl.codabot.app/desktop` 与官方更新签名公钥 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`（已在 `electrobun.config.ts` 中默认内置，仅在显式置空或改走自定义更新源时关闭；Android 本地安装加载 `~/.<发布环境文件>` 使用 `androidRelease=1` 私有发布签名）。账户中心总览在 SSO 根路径，`/sso/` 是子页面路径，API 使用 `/api/sso/`，OIDC issuer 为 `<SSO Origin>/oidc`，不能将页面路径写入 Origin。

### 跨平台开发与 Windows 验证

硬性约定见[开发规范](../AGENTS.md)中的“跨平台与桌面发布”。日常开发在 macOS 上进行，Windows、Linux、Android 与之共用 `dev` 一条主线：差异写进平台适配层，由 Windows 测试机验证，不靠分支同步。

**整理路线**（按顺序推进，前一步完成再做下一步）：

| 步骤 | 内容 | 完成标准 |
| --- | --- | --- |
| 1. 准备测试机 | 在 `Windows 构建机` 安装 Git、Bun（版本同根 `package.json` 的 `packageManager`）、Rust 与 `wasm32-unknown-unknown`、wasm-bindgen-cli 0.2.105、NSIS、VS 2022 Build Tools（C++），克隆仓库 | 2026-11-09 已完成：该机 `bun install --frozen-lockfile`、`bun run typecheck` 与 `bun run build:desktop`（约 200 秒）通过 |
| 2. 统一行尾 | 新增 `.gitattributes`：`* text=auto eol=lf`，图片、字体、`.ico`/`.icns`、`.keystore`、`.pdf` 等标为 `binary` | Windows 克隆后 `git status` 干净，`.sh` 在 Linux/macOS 可直接执行 |
| 3. 差异清单 | 与 Windows 维护者逐条列出现有差异，归为“可抹平”“平台专属”“依赖不兼容”三类 | 每条差异有归类与处理方式 |
| 4. 外壳适配层 | 把 `apps/desktop/shell/src/index.ts` 的平台分支迁到 `src/platform/{win32,darwin,linux}.ts`（更新器、开机自启、协议注册、卸载、菜单与托盘、窗口样式）；`native/`、`installer/` 只被对应平台引用 | `index.ts` 不再直接判断 `process.platform` |
| 5. 业务侧收口 | 改到 `routes/workspaces/selectDirectory.ts`、`files/reveal.ts`、`utils/workspace/files.ts`、`agent/runtime/sessions.ts` 等模块时，把平台分支收进所属模块的单个函数，可共用的并入 `@coda/file` 或 `@coda/server-kit` | 同一判断不在多个调用方重复出现 |

**Windows 测试机**：`ssh Windows 构建机`，Windows Server 2025（10.0.26100），8 逻辑核、约 4 GB 内存，当前账户为管理员，SSH 默认进入 `cmd`（命令建议用 `powershell -NoProfile -Command` 包一层）。2026-11-09 已装好：

| 工具 | 版本或位置 |
| --- | --- |
| Git | 2.55，`C:\Program Files\Git\cmd` |
| Bun | 1.4.4（2026-11-12 由 1.3.14 升级），`C:\bun\bin` |
| NSIS | 3.12，`C:\Program Files (x86)\NSIS` |
| Rust | stable MSVC + `wasm32-unknown-unknown`，`%USERPROFILE%\.cargo\bin` |
| wasm-bindgen-cli | 0.2.105 |
| VS 2022 Build Tools | 仅 C++ 工具集与 Windows 11 SDK（Rust MSVC 链接器所需） |
| .NET Framework `csc.exe` | 系统自带，编译 `native/*.cs` |

前三项已写入系统 `Path`；Cargo 目录只在 Administrator 的用户 `Path` 中，非交互 SSH 会话需手动追加。仓库在 `<Windows 仓库目录>`（`core.autocrlf=false`），已执行过 `electrobun prepare`；自构建发布另用 `<Windows 发布目录>`（见“自构建链路发布”）。C 盘 2026-11-12 清理后剩余约 14.7 GB，`node_modules` 与 Rust 构建缓存较大，空间不足时先清 `target/` 与 `build/`。该机直连 GitHub 很慢（实测约 10 KB/s），升级 Bun 等大文件时在本机下载、核对官方 `SHA256SUMS` 后经 scp 传过去。断开 SSH 不会结束该机上的远端进程。

测试机没有 GitHub 凭据，代码通过本机 `git bundle` 传过去，不在该机推送：

```sh
git bundle create /tmp/coda.bundle dev
scp /tmp/coda.bundle Windows 构建机:<Windows 用户目录>/coda.bundle
ssh Windows 构建机 "git -C <Windows 仓库目录> pull <Windows 用户目录>\coda.bundle dev"
```

改动涉及平台分支、`native/`、`installer/`、打包脚本或新依赖时，在该机检出同一提交，依次运行：

```powershell
bun install --frozen-lockfile
bun run typecheck
bun run build:desktop
```

新克隆或 Electrobun 升级后，先运行一次 `bun apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs prepare`，否则 `typecheck` 会因缺少 `.hutch/devkit` 的类型而失败。构建时按 [本地测试与桌面落地](#本地测试与桌面落地) 设置三个 `CODA_DESKTOP_*_ORIGIN`。

需要验证安装包时再运行 `bun run package:desktop`。编译与打包通过不等于安装、启动和更新已验证；结果按实际情况报告。

**Tauri P1 並行入口**：`dev:desktop`、`build:desktop` 仍使用 Electrobun。內測直接安裝 Tauri，不發布 Electrobun 橋接版。新外殼的開發、打包、自身更新及已驗證範圍見 [桌面外殼說明](../apps/desktop/shell/readme.md#p1-tauri-入口)。Tauri 不依賴 Electrobun extractor；兩者共用更新公鑰、Origin 與工作台來源政策。未通過三平台驗收前，不切換預設入口。

### 常用命令

以下命令在仓库根目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run dev:web` | 单独启动桌面统一前端的 Web 开发服务。 |
| `bun run dev:server` | 单独启动本地业务 Server；线上 Web 工作台不使用此入口。 |
| `bun run dev:webWorkbench` | 启动线上 Web 工作台的 Vite 开发服务，默认地址为 `http://localhost:5173`。 |
| `bun run dev:liteServer` | 启动线上 Web 工作台的 Lite Server，默认监听 `3000`。 |
| `bun run dev:plugins` | 构建节点、工具、扩展和团队，并同步到开发数据目录。 |
| `bun run dev:desktop` | 同步开发插件、构建 Web，并启动桌面应用。 |
| `bun run build` | 构建节点、工具、扩展、Web 和 Server。 |
| `bun run build:server` | 构建本地独立部署所需的节点、工具、Web、Server、MCP 和技能，支持 Linux。 |
| `bun run build:webWorkbench` | 构建线上 Web 工作台到 `build/webWorkbench/`。 |
| `bun run build:liteServer` | 构建线上 Web 工作台后端到 `build/liteServer/`。 |
| `bun run build:nodes` | 构建节点到 `build/nodes/`，不写入 `data/nodes/`。 |
| `bun run build:tools` | 构建工具到 `build/tools/`，不写入 `data/tools/`。 |
| `bun run build:teams` | 构建团队到 `build/agents/`。 |
| `bun run start:server` | 运行 `build/server/` 中已构建的本地服务；线上工作台使用 `bun run --cwd apps/lite/server start`。 |
| `bun run build:desktop` | 构建当前平台的桌面应用及随包资源。 |
| `bun run package:desktop` | 生成当前平台安装包（Windows NSIS、macOS DMG、Linux DEB/RPM/Flatpak）；Android APK 见 [Android 说明](../apps/desktop/mobile/readme.md)。 |
| `bun run version [阶段\|版本] [--tag]` | 查看或推进四阶段版本号（`dev` / `alpha` / `beta` / `rc` / `stable` / `patch` / `minor` / `major`），可选创建 Git 标签。 |
| `bun run release:desktop <版本号> --auto` | 生成当前平台安装包、完整更新包，并在存在上一版时生成 patch。 |
| `bun run typecheck` | 单独执行各工作区的类型检查。 |
| `bun run --cwd packages/i18n extract` | 手动抽取中文源文案和来源索引，不生成其他语言的译文。 |

构建与类型检查分别执行。注意：Linux 上 Bun 的 `--filter` 遇到含大写字母的工作区目录（如 `apps/desktop/updateServer`）会报 `ENOENT`（1.3.14 与 1.4.4 均可复现），所以 `build:nodes`、`build:ext`、`build:tools`、`build:teams`、`typecheck` 等基于 `--filter` 的脚本目前只能在 macOS、Windows 上运行；Linux 容器内改用 `--cwd` 逐包执行，见根目录 `Dockerfile`（Linux 桌面构建 `apps/desktop/shell/scripts/build.ts` 同理）；逐包时只构建有 `package.json` 的目录，已删除插件被 Git 忽略的残留（如 `node_modules`）检出后仍在，不跳过会向上落到根 `build` 脚本而失败。`build:musicAudio` 需要 Rust 的 `wasm32-unknown-unknown` 目标与 wasm-bindgen-cli 0.2.105；`dev:plugins`、`build:nodes`、`build:server`、`build` 会先执行此构建，失败时停止。桌面构建通过 `build:nodes` 间接执行。音频工作台的 Worker 与 WASM 内联在音频节点插件中。日文歌词词典从源码的 `packages/music/assets/lyrics/` 或构建后的 `build/server/lyrics/` 加载；桌面宿主将 `CODA_LYRICS_ROOT` 指向随包的 `app/lyrics/`。词典加载失败可重试，依赖词典的处理需等资源就绪。

音频工具写回工作区前会校验文件签名，并使用 FFprobe 验证容器和音频流；FFmpeg/FFprobe 缺失时沿用安装引导，不自动安装或重试，工具不可用时不会写入结果。真实桌面 GUI 全流程仍需单独验收。新增、移动或删除业务接口后，在 `apps/desktop/server` 执行 `bun run routes` 生成路由。

### 多语言维护

语言字典与翻译运行时集中在 [`packages/i18n`](../packages/i18n/readme.md)。Web 的明确展示位置由 Vite 插件在编译时转换，业务源码可继续使用中文；动态文案使用 `t` / `msg` 标签模板。服务端使用请求语言上下文，避免并发请求之间串语言。

修改中文文案后，手动执行上面的 `extract` 命令，再补齐 `packages/i18n/src/locales/` 中各语言的同名键，保留占位符。开发启动和构建不会自动抽取，也不会自动生成译文。翻译仅用于显示，不改变用户数据、模型正文或业务判断值；内部模型协议、tools、nodes、节点脚手架子包及安装器不在翻译范围内。具体用法、语言回退规则和验证记录见[多语言维护说明](../packages/i18n/readme.md)。

<details>
<summary><strong>在本机运行构建后的 Web 与 Server</strong></summary>

首次从源码运行，完成依赖安装后执行：

```sh
bun run build:server
bun run start:server
```

然后打开 `http://localhost:3000`。这套命令使用仓库根目录的默认 `data/`；服务首次启动会从构建产物初始化内置节点、工具和技能，并不可逆清理明确的旧供应商设置与专用 `providers` 目录，不读取或打印其中的凭据。迁移到其他目录或机器时，需一并处理运行依赖、配置和工作区，不能只复制 `build/` 就视作完整安装。

独立 Server 采用单进程运行。桌面端复用同一个 `createApp`，在主进程监听系统分配的本机端口。目录选择、原生保存与桌面更新等接口仅由桌面宿主提供。

桌面与安卓的同源下载由 `apps/desktop/web/src/lib/saveFile.ts` 统一拦截。Blob URL 在点击捕获阶段立即开始读取，拿到 Blob 后再打开保存流程，兼容 Markdown 等生产者在 `click()` 返回后立即释放 URL；HTTP 内容仍在用户选址后读取。取消选址不写文件，读取或保存失败继续显示错误。

`createApp` 全局启用 `cors()`（`Access-Control-Allow-Origin: *`），桌面和安卓的本机入口会在外层拒绝跨源请求，独立 Server 没有这层入口。因此服务器工作区目录列表 `/api/workspaces/list` 和所有经 `resolveWorkspace` 的工作区接口（`/api/workspaces/*`、`/api/agent/*`、`/api/ai/media/*`、`/api/ai/music/*`、`/api/ai/generate` 等）统一经 `assertWorkspaceRequest` 要求本应用页面请求（`assertAppRequest`）：`Origin` 或 `Referer` 的主机须与 `Host` 一致，且带 `x-coda-workspace: 1`。设备互联与 Web 接力请求已凭设备凭据鉴权，不受此限。前端新增调用这些接口时须带该请求头；经反向代理部署时须保留原始 `Host`（设置等接口已有同样要求）。2026-11-04 用临时数据目录实测源码独立 Server（`NODE_ENV` 未设置与 `dev` 两种）及安卓本机服务：`Origin: https://evil.example` 的列目录、读文件、读会话与表单 POST 写入均返回 403 且未写入，无来源且无请求头的请求也返回 403；同源页面读写、设备互联（设备凭据）、MCP `appOperation` 以及安卓 WebView 同源读写均返回 200。

全局素材库 `/api/assets/*` 在 `createApp` 的公共挂载点统一经 `assertAssetRequest`：非设备互联请求的 `Origin` 或 `Referer` 主机须与 `Host` 一致。这里不要求 `x-coda-workspace`，因为图片和音视频标签带不了自定义头；2026-11-05 用 macOS WKWebView 实测 `<img>`、`<video>`、`<audio>` 及其 Range 请求都带同源 `Referer`。这些都是来源校验，不是身份认证：独立 Server 暴露到网络时，能伪造请求头的非浏览器客户端仍可访问，须由部署方限制网络可达范围。

</details>

<details>
<summary><strong>运行线上 Web 工作台（SSO + Lite Server）</strong></summary>

线上 Web 工作台与本地桌面开发互不影响：`bun run dev`、`bun run dev:desktop` 和本地工作区文件仍按原方式运行，不需要任何对象存储。线上后端是 `apps/lite/server`，前端由 `apps/desktop/web` 的 Web 模式提供；不要再使用旧 `apps/lite/web`、`dev:cloudWeb` / `build:cloudWeb`，也不要把本地 `dev:server` / `start:server` 当作云端部署入口。

线上工作台必须有可用的 S3 兼容私有 Bucket，仓库不内置 MinIO，也不自动创建 Bucket、账号或凭据。主要目标是 Cloudflare R2：创建默认私有的 Bucket 和限定该 Bucket 的 `Object Read & Write` API Token，设置 Endpoint 为 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`、`CODA_S3_REGION=auto`，保持默认 path-style；R2 不需要 Bucket Policy。AWS 兼容服务才需要开启 Block Public Access 并配置只允许服务密钥的 Bucket Policy。应用不设置对象级 ACL，不会替未配置为私有的 Bucket 兜底。完整配置与官方链接见 [多用户后端](cloudRuntime.md#cloudflare-r2主要目标)。

`CODA_CLOUD_SECRET` 与 R2 无关但同样必需：它必须是固定的 64 位十六进制密钥，可用 `openssl rand -hex 32` 生成一次并安全保管；不要复用 R2 密钥，也不要写进仓库、镜像或日志。`CODA_CLOUD_ORIGIN`、`CODA_SSO_ORIGIN` 和 `CODA_WORKBENCH_CLIENT_SECRET` 也必须配置；网关使用独立域名时另设 `CODA_GATEWAY_ORIGIN`。`CODA_SITE_A_ORIGIN` / `CODA_SITE_B_ORIGIN` 只在 SSO / 网关配置，不再传给工作台。`CODA_CLOUD_ORIGIN` 的取值按入口区分：开发模式填 `dev:webWorkbench` 的 Vite 实际地址（默认 `http://localhost:5173`），构建后由 Lite Server 提供网页时填其对外 Origin（本机默认 `http://127.0.0.1:3000`）。

```sh
# 开发：Lite Server 与统一前端 Web 模式分别启动
# CODA_CLOUD_ORIGIN 必须等于 dev:webWorkbench 的实际访问 Origin：
# Vite 代理保留原 Host（changeOrigin: false），assertHost 要求 Host 与 Origin 完全一致。
CODA_CLOUD_SECRET="<64 位十六进制密钥>" \
CODA_CLOUD_ORIGIN=http://localhost:5173 \
CODA_SSO_ORIGIN=http://127.0.0.1:3010 \
CODA_GATEWAY_ORIGIN=http://127.0.0.1:3020 \
CODA_WORKBENCH_CLIENT_SECRET="<至少 16 位且无首尾空白的客户端密钥>" \
CODA_S3_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com \
CODA_S3_BUCKET="<bucket>" \
CODA_S3_ACCESS_KEY_ID=<token-access-key-id> \
CODA_S3_SECRET_ACCESS_KEY=<token-secret-access-key> \
CODA_S3_REGION=auto \
bun run dev:liteServer
bun run dev:webWorkbench

# 构建后运行：build/webWorkbench 由 Lite Server 在 3000 提供
bun run build:webWorkbench
bun run build:liteServer
CODA_CLOUD_SECRET="<64 位十六进制密钥>" \
CODA_CLOUD_ORIGIN=http://127.0.0.1:3000 \
CODA_SSO_ORIGIN=http://127.0.0.1:3010 \
CODA_GATEWAY_ORIGIN=http://127.0.0.1:3020 \
CODA_WORKBENCH_CLIENT_SECRET="<至少 16 位且无首尾空白的客户端密钥>" \
CODA_S3_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com \
CODA_S3_BUCKET="<bucket>" \
CODA_S3_ACCESS_KEY_ID=<token-access-key-id> \
CODA_S3_SECRET_ACCESS_KEY=<token-secret-access-key> \
CODA_S3_REGION=auto \
bun run --cwd apps/lite/server start
```

自定义 `CODA_SERVER_PORT` 时，开发模式的 Lite Server 与 Vite 要使用相同值，以便代理到正确端口。完整部署还需 `build/nodes` 与 `build/ext`，Linux 按根目录 `Dockerfile` 逐包构建。`apps/lite/server` 始终初始化多用户工作台，不读取 `CODA_SERVER_MODE`；路由变更后在 `apps/lite/server` 执行 `bun run routes`。云端不初始化或监听本机 MCP 服务，也不提供本地工作区文件接口。

音乐伙伴连接由 SSO 管理站点客户端凭据与回调；配置步骤见 [音乐伙伴部署](cloudRuntime.md#音乐伙伴部署)。历史双站点直连验证不构成当前 SSO 链路的验收结论。

</details>

<details>
<summary><strong>桌面构建准备：Windows、macOS 与 Linux</strong></summary>

桌面脚本支持 Windows x64、macOS arm64、Linux x64/arm64，需要在对应系统与架构上构建。桌面构建、打包和发布入口须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN` 为自有 cloud 服务根地址；仅在明确不需要账号服务时设为空字符串。本机测试使用已确认的服务地址，生产使用 HTTPS。CI 通过仓库变量 `CODA_DESKTOP_ACCOUNT_ORIGIN` 配置，未配置时为空。网关地址 `CODA_DESKTOP_GATEWAY_ORIGIN` 与工作台地址 `CODA_DESKTOP_WORKBENCH_ORIGIN`（CI 均为同名仓库变量）可选，未设置时与 SSO 同源；模型目录校验令牌签发方始终使用 SSO 地址。请使用项目脚本而非直接调用 Electrobun 构建，否则主配置无法阻止遗漏账号地址。`electrobun.config.ts` 的 `app.name`、应用显示名称与 macOS DMG 卷名固定为 **Coda Bot**，磁盘应用包名固定为 `Coda Bot.app`（如 `~/Applications/Coda Bot.app` 或 `/Applications/Coda Bot.app`），不得改回 `coda` / `coda.app`。

**Linux（容器版与原生桌面安装版）**

提供交互式安装向导 `apps/desktop/shell/scripts/installLinux.sh`（或 `bun run install:linux`），安装时可选择三种模式：

1. **容器版 · 仅后端服务（远程连接版，`--headless`）**：基于 `apps/desktop/shell/scripts/linuxContainer.dockerfile`（`WITH_DESKTOP=0`）构建并运行，自动开启设备互联（默认 `43123` 端口，对局域网开放，终端打印地址为 `https://<IP>:43123`，凭设备令牌配对）与云端接力，并在终端直接输出连接地址与 12 位配对码；随时可执行 `bash apps/desktop/shell/scripts/installLinux.sh pair` 重新生成配对码。`3000` 端口的 Web 界面不含登录认证，默认仅绑定宿主机 `127.0.0.1`（`-p 127.0.0.1:3000:3000`）；确需在受控可信局域网或带鉴权的反向代理后访问时，显式设置 `CODA_BIND_ADDRESS`（如 `0.0.0.0` 或指定内网网卡 IP），脚本会打印醒目安全警告。
2. **容器版 · 完整桌面支持（`--desktop`）**：在容器内额外集成 `Xvfb`、`openbox`、`x11vnc`、`noVNC`（默认 `6080` 端口）与 Chromium 桌面窗口（`WITH_DESKTOP=1`），兼具远程桌面操作、内置浏览器工具和设备互联/云端接力能力。`6080` 端口同样默认只绑定宿主机 `127.0.0.1`（随 `CODA_BIND_ADDRESS` 控制）。容器桌面强制启用 VNC 密码，任何情况下不再使用 `x11vnc -nopw`：未设置 `CODA_VNC_PASSWORD` 时自动生成 16 位随机密码，安装时只打印一次，并以 `0600` 权限保存在数据目录 `$CODA_LINUX_DATA_ROOT/data/vncPassword`（默认 `~/.coda-container/data/vncPassword`），可通过 `bash apps/desktop/shell/scripts/installLinux.sh status` 查看密码文件路径。当前限制：容器内进程仍以 `root` 运行，并挂载宿主机的 `~/.coda`。
3. **原生 Linux 桌面安装版（`--native`）**：在 Debian/Ubuntu 系 Linux x64/arm64 构建机准备 `libgtk-3-dev`、`libwebkit2gtk-4.1-dev`、`libayatana-appindicator3-1`、`dpkg-dev`、`rpm`、`flatpak`、`zstd` 后执行 `bun run package:desktop`（包含应用构建），在 `build/desktop/artifacts/linuxX64/`（或 `linuxArm64/`）同时产出 `coda-<版本>-linux-<架构>.deb`、`.rpm`、`.flatpak` 和 `.tar.zst` 更新包。交互式安装向导仍只自动安装 DEB；其他格式从发布产物单独安装。

Linux 三种安装包复用同一次构建的应用和同一份 `stable-linux-<架构>-update.json`，不新增发布目标或更新频道。CI 与自构建链路均在准备阶段安装上述打包工具，打包脚本本身不安装系统依赖或 Flatpak 运行时；缺少任一工具、运行库或安装包时直接失败，不发布残缺的 Linux 版本。

- **DEB / RPM**：安装到 `/opt/codaBot`，入口 `/usr/bin/coda-bot`，不将用户数据打进安装包。RPM 用 `rpmbuild` 生成，预发布版本转换为 `~` 排序（`dev` 映射为 `~0.dev`，早于 alpha/beta/rc）；禁用打包后的二进制剥离与自动依赖/提供扫描（`AutoReqProv: no`），避免将 `/opt/codaBot` 内置扩展或私有库误推导为系统依赖（如裸 `libc.so()(64bit)`），保留 Bun/Electrobun 的内嵌内容。RPM 声明 GTK 3、WebKit2GTK 4.1、Ayatana AppIndicator 与 librsvg 运行库，具体发行版必须能满足依赖；尚未验证所有 RPM 发行版。安装示例：`sudo dnf install ./coda-<版本>-linux-x64.rpm`。
- **Flatpak**：单文件 bundle，应用 ID `app.codabot.Coda`，分支 `stable`，运行时固定 `org.gnome.Platform//49`；打包时附带 Ayatana/DBusMenu 运行库及版权声明，运行时由 bundle 内声明的 Flathub 地址在安装时获取，不包含在 bundle 中。导出时使用 `--disable-sandbox`，仅让可信仓库图标的校验器在现有构建容器内执行，应用运行时仍使用 Flatpak 沙箱。安装或覆盖升级用 `flatpak install --user --reinstall ./coda-<版本>-linux-x64.flatpak`，启动用 `flatpak run app.codabot.Coda`。不发布 Flatpak 仓库、不提交 Flathub，应用更新仍下载新版 bundle 后覆盖安装；桌面入口和 `coda://` 声明交由 Flatpak 导出，应用不在沙箱内另写原生桌面入口。
- **Flatpak 权限与数据**：允许网络、X11/Wayland、音频、GPU、主机文件访问及托盘/WebKit portal；文件访问用于现有本地工程与 `~/.coda` 工作区。配置默认位于 Flatpak 的 `XDG_DATA_HOME` 下（通常为 `~/.var/app/app.codabot.Coda/data/coda-bot/data`），不自动迁移 DEB/RPM 配置。命令和外部程序仍在 Flatpak 沙箱内执行，宿主工具、浏览器、设备互联与 portal 行为需分别实机验收。

当前新增 RPM/Flatpak 仅完成源码接线；原有 Linux 发布前启动检查仍是干净容器安装 DEB 后运行 `linuxSmoke.sh`，不能据此认定 RPM 安装或 Flatpak 沙箱运行已通过。

**Windows x64**

使用 Electrobun 2.0.1。打包需要 NSIS，默认查找 `C:/Program Files (x86)/NSIS/makensis.exe`，可通过 `NSIS_PATH` 指定路径。每次打包通过 Windows 自带的 `curl.exe` 下载微软 WebView2 引导程序，逐跳核对官方 HTTPS 域名，并保留 120 秒总时限、16 MiB 上限和微软签名校验，避免 Bun 1.4.0 原生 `fetch` 在微软 CDN 上断连。

开发、构建与两条发布链路统一使用根 `package.json` 的 `packageManager`（当前 Bun 1.4.4；服务镜像与安卓内置运行时也是 1.4.4）。桌面应用运行时是 Electrobun 2.0.1 内置的 Bun 1.4.0（已装应用 `Contents/MacOS/bun --version` 可核对），不随构建用的 Bun 变化；Electrobun 不提供逐项目运行时版本选项，不直接替换 SDK 缓存中的 Bun 文件，要统一它只能升级 Electrobun。只在桌面运行时出现的问题须在打包后的应用中复现，例如 Windows 1.4.0 的模型 SSE 断连由 `@coda/server-kit/ai` 的定向 HTTP 兼容分支处理，见该包说明。

```sh
bun run build:desktop
bun run package:desktop
```

安装包输出到 `build/desktop/artifacts/coda-<版本>-Setup.exe`。

在仓库根目录的 PowerShell 中运行 `. .\apps\desktop\shell\scripts\windowsServiceOrigins.ps1`，再执行打包命令，即可使用本分支的官方账号、网关和工作台地址。

Windows 安装包默认安装到 `%LOCALAPPDATA%\Programs\CodaBot`，安装时仍可选择其他目录；已有安装记录优先带出原目录。Windows 桌面助手工作区默认位于安装目录的 `data/coda/`，可通过 `CODA_BOT_HOME` 指定其他位置。该设置不迁移原 `~/Coda` 工作区；设置、插件和 WebView2 状态继续遵循安装目录的数据布局。构建时将 `TEMP`、`TMP`、`BUN_INSTALL_CACHE_DIR`、`HUTCH_HOME` 和 `CARGO_HOME` 指向非系统盘即可将这些工具的缓存与临时文件保存在对应磁盘。Windows 系统组件、注册表和系统快捷方式仍由操作系统管理。

**macOS**

先安装 Xcode Command Line Tools。macOS 仅支持 Apple Silicon（`arm64`），使用 Electrobun 2.0.1。

Rust 只用 rustup 工具链：`musicAudio` 需要 `wasm32-unknown-unknown` 目标（`rustup target add wasm32-unknown-unknown`），不要另装 Homebrew 的 `rust`，并确保 `~/.cargo/bin` 在 PATH 最前；否则会用到没有 wasm 目标的 rustc，报 `can't find crate for core`。

Apple Silicon 首次构建前，显式准备修复跨磁盘安装的安装器。脚本下载并校验固定版本的 Electrobun 源码与 Zig，产物保存在项目的 `.cottontail-tmp/macExtractor/`；构建命令不会自动下载：

```sh
bun apps/desktop/shell/scripts/prepareMacExtractor.ts
```

修复版安装器先把新包解到目标旁的 `<应用>.app.stage-<随机串>`（与目标同卷，避免跨卷 rename 报 `CrossDevice`），换位成功后立即删除该目录。不能把清理留到进程退出：安装器换位后会停在“安装完成”窗口，等用户点关闭才退出，此时被结束就会留下空目录。脚本每次都从校验过的归档重新解出源码再打补丁；构建命令只检查产物是否存在，所以补丁改动后，已准备过的机器要重新运行上面的脚本。

在 Apple Silicon Mac 上构建：

```sh
bun run build:desktop
bun run package:desktop
```

产物位于 `build/desktop/artifacts/macArm64/`。

本机默认生成未做 Developer ID 签名与公证的测试包；其中 Tauri 本机打包（`package:tauri`，未设 `macCodesign` 且非 CI）会自动改用本机已有的 `Developer ID Application` 或 `Apple Development` 证书固定签名（不公证），重装后签名要求不变，钥匙串的“始终允许”继续有效；临时签名（ad-hoc）每次编译都会换 CDHash，钥匙串会对每条凭据重新要求输入登录密码，详见 `apps/desktop/shell/readme.md`。GitHub Actions 的 macOS 包在配置 Apple 签名凭据后自动签名并公证，未配置时生成未公证包。对于自己构建且确认来源的测试应用，若被隔离属性拦截，可仅移除该应用的隔离属性，路径按实际位置调整：

```sh
xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"
```

**类型检查与 SDK**

若 Windows x64 或 Apple Silicon 在首次构建前单独进行类型检查，先准备 Electrobun SDK：

```sh
bun apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs prepare
bun run typecheck
```

类型检查不会隐式安装依赖或编译原生库。

</details>

<details>
<summary><strong>发布、更新与插件同步</strong></summary>

**四阶段版本流转与自动化管理**

全仓以根 `package.json` 的 `version` 为唯一版本源，通过 `bun run version` 自动管理四个研发阶段：

| 阶段 | 版本号格式 | 命令示例 | 发布与更新行为 |
| --- | --- | --- | --- |
| 开发版（Dev） | `X.Y.Z-dev.N` | `bun run version dev [--tag]` | 本机开发或内测构建，界面标识为“内测开发版”；推送标签时自动构建全平台、生成增量 `.patch`、签名更新清单，发布为 GitHub Pre-release 并推送到更新源。 |
| 内测 / 公测（Alpha / Beta） | `X.Y.Z-alpha.N`<br>`X.Y.Z-beta.N` | `bun run version alpha [--tag]`<br>`bun run version beta [--tag]` | 进入 Beta 即功能冻结；推送标签或运行工作流时构建全平台安装包与增量 `.patch`、签名更新清单，发布为 GitHub Pre-release 并推送到更新源。 |
| 候选版（RC） | `X.Y.Z-rc.N` | `bun run version rc --tag` | 候选定型版，自动设为 GitHub Pre-release（`make_latest: false`），生成增量 `.patch`、签名更新清单并推送到更新源。 |
| 正式版（Stable） | `X.Y.Z` | `bun run version stable --tag` | 去掉预发布后缀；CI 自动基于上一版生成增量 `.patch`、签名更新清单，设为 `latest` Release，并推送到主更新源和 GitHub 备源。 |

开启下一版本周期时，可执行 `bun run version patch`、`bun run version minor` 或 `bun run version major`（默认进入对应版本的 `-dev.1`，也可追加 `stable` 等阶段名如 `bun run version patch stable`）。

**两条发布链路**

Tauri 安裝後更新自己時，Rust 安裝助手由安裝位置辨識平臺，核對來源、簽名、版本及原始 tar，再於同卷準備新版。套用只交換 `.app`（macOS）或受管安裝根下的 `app`（Windows、Linux）；不換 `data`、使用者目錄或 WebView 資料。Linux 系統套件只給原格式手動覆蓋。私有管線的 `ready` 並非換包授權：先回應 apply、停妥本機服務，再送 `commit`，收到 `armed` 並核對同次批准才真正退出。若交接失敗，取消並在原進程恢復原服務；無法確認後代退出時不重啟第二份。只有新版首次可信主視窗的 `confirm ready` 成功後才清備份；新版早退或未確認時，先等待真正退出，再換回並啟動舊版。Windows 使用同卷暫存備份，不提供斷電自動復原。以下舊橋接預演介面保留供參考，不是內測安裝或驗收步驟。

Tauri 候選版與最後 Electrobun 橋接版共用原有信任公鑰與平面目錄，但不共用可變清單：舊端固定讀 `stable-<平台>-<架構>-update.json`；橋接／Tauri 讀 `stable-<平台>-<架構>-tauri-update.json`、同前綴的簽名、完整包與補丁。Rust 下載器逐項驗 Ed25519 宣告與本機身分，核對未壓縮 tar 摘要、內部 version.json 及 sidecar。Tauri 完整包的壓縮、未壓縮大小均不得超過 1 GiB；差分只用同平台原始 tar，最多八跳，舊檔超過 384 MiB 或差分無法還原時改取同一已簽目標的完整包。一般來源的轉址不得跨 origin，唯一例外是建置時明列的 GitHub `releases/latest/download` 備源交給 `https://release-assets.githubusercontent.com`。工作台不走 GitHub，舊 Electrobun 的 TRDIFF10 不改。這些原語不代表舊安裝換裝或正式發行已驗收。

不上傳的發布預演：先用 `selfBuild.ts <版本> <平台> --skipPublish`（只建置）或使用已保留的快照，再執行 `bun apps/desktop/shell/scripts/publishRelease.ts <版本> <平台> --dryRun <尚不存在的本機目錄>`。預演用一次性 Ed25519 金鑰，或用 `--previewKey <隔離測試私鑰檔>` 指定非官方測試金鑰；不需要發布憑據，不連 GitHub、R2、工作台更新源或說明服務。`desktop/` 可供本機 `apps/desktop/updateServer` 的 `createApp()` 讀取，`release/` 只有選定安裝包及 `SHA256SUMS`，`publicKey.txt` 是隔離用的公鑰。來源快照與其正式簽名不變。預演不驗證遠端版本閘門、簽名憑據或公開 Release，也不取代原生啟動檢查。 舊快照搭配的工作台重新從目前工作樹建構，不重現歷史工作台位元組。指定的預演私鑰不能對應內建公鑰或目前設定的發布公鑰（含輪替中的公鑰）。

候選打包須在建置與預演命令中都顯式設定 `CODA_DESKTOP_RUNTIME=bridge` 或 `tauri`，否則仍使用 Electrobun。兩種候選都禁止實發；自構建用 `--skipPublish`，預演用 `--dryRun`。新終端重建時須重新提供可信的建置公鑰與設定；測試不用正式私鑰。Tauri 預演的 `--bridgeAssets <已簽平面目錄> --bridgeVersion <最後橋接版>` 先凍結所選平台的橋接清單、簽名、歸檔與補丁，再核對測試簽名、原始 tar SHA 與助手。舊檔原樣保留在預演 `desktop/`，不放入安裝包 Release、不重簽；工作台仍僅在主／自訂源提供。正式 GitHub latest 不能先切到只有 Tauri 的備源。

| 链路 | 构建位置 | 怎么触发 |
| --- | --- | --- |
| CI 链路 | 全部在 GitHub 托管运行器：Windows/Android `windows-2025`、macOS `macos-15`、Linux `ubuntu-24.04` | 推送 `v*` 标签，或 **Actions → Release Coda Bot → Run workflow** |
| 自构建链路 | macOS ARM64 与 Android ARM64 在本机 维护者本机；Windows x64 在局域网虚拟机 `ssh Windows 构建机`；Linux x64 在开发机 `ssh Linux 构建机` 的原生 amd64 容器 | 本机运行 `bun --env-file ~/.<发布环境文件> apps/desktop/shell/scripts/selfBuild.ts <版本> [平台]` |

两条链路只是构建位置不同，发布都经 [`publishRelease.ts`](../apps/desktop/shell/scripts/publishRelease.ts)，规则完全一致：

1. **启动检查**：每个平台构建后先把应用真正启动一次（[`smokeLaunch.ts`](../apps/desktop/shell/scripts/smokeLaunch.ts)），用临时数据目录，要求应用内版本号与发布版本一致、本机服务返回首页、5 秒后进程仍在。Linux 在干净容器里只按 deb 的依赖声明安装后用虚拟显示启动（[`linuxSmoke.sh`](../apps/desktop/shell/scripts/linuxSmoke.sh)），依赖声明漏掉的运行库会在这里失败。任一平台失败都不发布。
2. **不回退更新源**：构建前、清单上传前各读一次线上 `stable-*-update.json`，线上已是更高版本时停止（同版本允许重传）。用旧版本号或旧分支误跑时，客户端不会被退回旧版。
3. **草稿先行**：先建草稿 Release 并上传安装包与 `SHA256SUMS`，R2 按“安装包、完整包、补丁与工作台包 → 签名 → 清单”上传完成后才公开；上传失败只留下草稿。工作台包（`workbench-<版本>.js`、`.css`、`.sig.json`）与平台无关，由 `packWorkbench.ts` 在发布时构建并用同一把更新密钥签名，线上已有同版本签名时跳过；桌面客户端按自己的版本号下载，所以每个发布版本都必须经 `publishRelease.ts` 上传工作台包，否则该版本的客户端没有 Work（详见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)）。
4. **latest 只给最高版本**：主仓库只有全平台正式版才设 latest，且仓库里不能已有更高的已发布正式版；公开后再核对一次，latest 必须落在最高的全平台正式版上（两次发布同时进行时会各自判断成最新）。重跑的旧版本晚发布也不会抢走 latest。GitHub 备源同理，但预发布版也参与，因为客户端经 `releases/latest/download` 读取。
5. **SHA256SUMS**：Release 附带一份 `SHA256SUMS`，覆盖本次所有安装包，可用 `shasum -a 256 -c SHA256SUMS`（Linux 为 `sha256sum -c`）核对下载。
6. **中英文发布说明**：先按提交类型整理出 Features / Bug Fixes，再交给 DeepSeek 一次写出英文与简体中文，正文为英文、`<!-- lang:zh -->` 标记后为中文，格式仍是 `## <版本>` + `### Features` / `### Bug Fixes`，无 emoji。DeepSeek 失败（未配置、余额不足、返回无法解析）时**照常发布**，正文退回提交标题并带 `<!-- notes:pending -->` 标记，同时在仓库唯一一个标题为“发布说明未生成中英文版本”的 issue 中留言写明原因；之后 [Release notes 工作流](../.github/workflows/releaseNotes.yml) 每小时补写，自构建链路可在本机运行 `bun apps/desktop/shell/scripts/releaseNotes.ts retry`。补写只改带待补标记的发布，DeepSeek 一失败就停，等下次再试；手写说明时删掉该标记即不再被改动。

**自构建链路发布**

用户要求“使用自构建链路构建并发布 xxx”时按此执行，不再询问。前提：工作树干净、HEAD 已打 `v<版本>` 标签（`bun run version <阶段> --tag`）、本机能免密 `ssh Windows 构建机` 与 `ssh Linux 构建机`、本机与 Windows 构建机 的 bun 等于根 `package.json` 的 `packageManager`（当前 `bun@1.4.4`，CI 经 `bun-version-file` 用同一版本，Linux 容器镜像也按它选取；升级 bun 时改这一处并同步两台机器）。

```sh
bun --env-file ~/.<发布环境文件> apps/desktop/shell/scripts/selfBuild.ts <版本> [macArm64,androidArm64,windowsX64,linuxX64]
```

凭据放在本机 `~/.<发布环境文件>`（权限 600，`export 名称=值` 或 `名称=值` 每行一项，路径写绝对路径），不要写在命令行里留进 shell 历史：`CODA_DESKTOP_UPDATE_PUBLIC_KEYS`、`CODA_UPDATE_SIGNING_KEY_FILE`、`CODA_UPDATE_S3_ACCESS_KEY_ID`、`CODA_UPDATE_S3_SECRET_ACCESS_KEY`、`CODA_ANDROID_KEYSTORE`、`CODA_ANDROID_KEYSTORE_PASSWORD`、`CODA_ANDROID_KEY_ALIAS`、`CODA_ANDROID_KEY_PASSWORD`、`CODA_WINDOWS_SIGNING_PFX`、`CODA_WINDOWS_SIGNING_PASSWORD`，可选 `DEEPSEEK_API_KEY` / `DEEPSEEK_MODEL`。`bun --env-file` 读入后子进程（含 `publishRelease.ts`）一并继承。

脚本先核对本机 bun 版本并取得本机锁（Git 共用目录下的 `codaSelfBuild.lock`，各工作树共用，同一时间本机只跑一次自构建；持锁进程已退出时自动接管）；要发布时（未加 `--skipPublish`）先把发布配置查完：签名私钥与公钥匹配、R2 凭据、`gh` 登录与 `rclone`、HEAD 提交已推送到 GitHub。再确认标签指向 HEAD、所选平台所需的签名配置齐全（含 `androidArm64` 时在构建开始前即校验 `CODA_ANDROID_KEYSTORE` 或 `CODA_ANDROID_KEYSTORE_BASE64`、`CODA_ANDROID_KEYSTORE_PASSWORD`、`CODA_ANDROID_KEY_ALIAS`、`CODA_ANDROID_KEY_PASSWORD`，缺失或指向仓库默认密钥时直接报错；含 `windowsX64` 时校验 `CODA_WINDOWS_SIGNING_PFX` 或 `CODA_WINDOWS_SIGNING_PFX_BASE64` 与 `CODA_WINDOWS_SIGNING_PASSWORD`，缺失即报错，见下文“Windows 代码签名”）、线上清单没有更高版本、两台远端连得上（Windows 构建机 的 bun 版本一致，Linux 构建机 的 Docker 可用）且剩余空间不少于 5 GB，再用 `git bundle` 把这个提交同步到两台远端的专用发布目录，三处并行构建（本机的 macOS 与 Android 依次进行）。远端的 `build/desktop/releases` 只作中转，每次开工前清空：

| 平台 | 机器 | 做法 |
| --- | --- | --- |
| macOS ARM64 | 本机 | `bun run release:desktop <版本> --auto`（首次缺 macOS 安装器时自动准备），再启动检查 |
| Android ARM64 | 本机 | `ANDROID_HOME` 默认 `/opt/homebrew/share/android-commandlinetools`，JDK 默认 Homebrew `openjdk@17`（可用 `JAVA_HOME_17` 覆盖）；`setup` 后以 `androidRelease=1` 使用私有发布密钥构建并校验 APK |
| Windows x64 | `Windows 构建机`（`<Windows 发布目录>`） | 上传 UTF-8 BOM 的 PowerShell 脚本：补 PATH、取全局互斥量 `Global\codaSelfBuild`（被占用即停）、首次使用时 `git init`、检出该提交、`bun install --frozen-lockfile`、`electrobun prepare`、`release:desktop`（带 Windows 签名）、启动检查。签名证书与口令经 ssh 标准输入传入脚本变量，不写入远端文件，`bun install` 之后才放进环境变量，`release:desktop` 结束即移除 |
| Linux x64 | `Linux 构建机`（`<服务器路径>`） | 先 `flock` 锁住 `codaRelease.lock`，并确认没有遗留的 `coda-linux` / `coda-linux-smoke` 容器（有则停下，不强删）；首次使用时 `git init`，一次性容器 `oven/bun:<packageManager 版本>` 运行 [`linuxRelease.sh`](../apps/desktop/shell/scripts/linuxRelease.sh)（缓存卷 `coda-linux-nm`、`coda-linux-cargo`、`coda-linux-rustup` 保留），再在另一个干净容器 `coda-linux-smoke` 运行 `linuxSmoke.sh` |

两台远端的发布目录只给自构建用：`<Windows 仓库目录>` 是 Windows 验证用仓库，`<服务器路径>` 是 Linux 构建机 上已退役的 SSO、网关与 Web 工作台部署源码，自构建不检出或清理它们。2026-11-15 起生产服务在 生产机，旧开发机 的旧 Coda 容器和部署入口已停用；本节的 Linux 自构建目录仍保留。生产热更新按 [`productionDeployment.md`](./productionDeployment.md) 执行。本机中断（Ctrl+C、断网）后远端构建可能仍在运行：Windows 断开 ssh 不会结束远端进程，Linux 容器也会继续。下一次自构建会在远端锁或遗留容器处停下；等它结束，或确认无人使用后 `ssh Linux 构建机 docker rm -f <容器名>`，再重新发布。

全部通过后产物归入本机 `build/desktop/releases/<平台>/<版本>/`，自动调用 `publishRelease.ts`。每个平台的构建与发布都打印用时。发布成功后，本机删掉这些平台更低版本的快照（它们在 GitHub Release 与更新源各有一份，补丁基线也取自线上），只留本次版本。某平台失败时不发布，并打印只重建失败平台再整体发布的两条命令；发布步骤失败时产物保留，按提示重跑 `publishRelease.ts` 即可（`gh` 调用遇断连、超时、5xx 会自动重试两次；新建 Release 不是幂等操作，不重试）。只想构建不发布时加 `--skipPublish`，之后单独运行 `bun --env-file ~/.<发布环境文件> apps/desktop/shell/scripts/publishRelease.ts <版本> <平台>`。首次发布某平台（更新源没有基线）加 `--initial`。Linux x64 不能在本机 Docker 经 Rosetta 构建（Electrobun 的 Hutch 二进制报 `rosetta error: bss_size overflow`）。某平台晚到时可先发其余平台，之后用同一版本号单独发该平台：同一提交上的草稿或部分平台 Release 会追加安装包并更新 `SHA256SUMS`，已公开的全平台 Release 不允许覆盖。

**通过版本标签自动发布（CI 链路）**

发布直接使用现有提交上的 `vX.Y.Z`（或预发布标签 `vX.Y.Z-(dev|alpha|beta|rc).N`）标签，无需 Git Flow 或 release 分支。

1. 提交要发布的代码，在 SourceTree 中选中该提交，点击 **标签**。
2. 填写完整标签名，例如 `v2.0.0`，确认标签指向要发布的提交。
3. 在左侧标签列表右键这个新标签，选择 **推送标签**，目标选择正式仓库 `origin`。只推送本次标签，不勾选“推送所有标签”。

推送标签会一并上传它所引用的提交，无需创建或推送发布分支。GitHub Actions 会自动运行 **Release Coda Bot v2.0.0**，构建并启动检查全部平台，全部成功后交给 `publishRelease.ts` 发布（只发部分平台改用手动运行并填写 `targets`）。Release 标题固定为 `Coda Bot v<版本号>`，正文格式见上文“中英文发布说明”，不附带下载表格、安装教程或自动生成的 Changelog 链接。GitHub Actions 账单异常时运行器不会启动（2026-11-09 起 dev.12 之后的发布即因此失败），改用自构建链路。

也可在仓库终端执行下面两条命令（将 `2.0.0` 换成本次版本）：

```sh
git tag -a v2.0.0 -m "Release v2.0.0"
git push --no-follow-tags origin refs/tags/v2.0.0:refs/tags/v2.0.0
```

版本格式为小写 `v` 加 `X.Y.Z`；轻量标签和附注标签均支持。使用新的版本号，不覆盖已有标签。构建失败时，在 Actions 中查看日志；代码不变可重跑任务，修改代码后使用新版本号。

**发版前检查：本机加密记录的结构兼容**

桌面端在 Electrobun 与独立 Server 下把登录凭据（`data/account/state*.json`）和离线供应商（`data/offlineProviders/state.json`）加密存在数据目录；Tauri 桌面建置默认将离线供应商 API Key 与桌面账号 SSO 凭据一并迁入 OS 钥匙串，并分别于独立指标文件 `data/offlineProviders/vaultState.json`、`data/account/vaultState<hash>.json` 仅存非机密 metadata 与 opaque handle（迁移前均先备份旧加密文件与 SHA-256 为 `.preVaultBackup.*`；离线供应商旧 `state.json`/`key` 保留不改写至用户明确同意清理；桌面账号在首次刷新令牌轮换、登出或覆盖登录后，会以原 `account/key` 将旧活动 `state<hash>.json` 重置为合法加密的 `{"version":1}` 以避免降回旧版重放已失效令牌，仅保留 `.preVaultBackup.*` 备份档不改写，重置失败时保留新刷新令牌并后续补偿重试）。更新不会替换数据目录，新版直接读旧版写下的记录。上次发版到本次发版之间，若改动了下面任一项，发版前必须处理：

- `apps/desktop/server/src/utils/desktop/accountSchemas.ts` 里 `stateSchema` 及其引用的结构（字段增删改名、收紧校验）。
- `clientId`、受众名、所需 scope、租户标识等写进记录的常量。
- `providers.ts` 里离线供应商的记录结构。

处理方式：递增对应的结构版本（`accountStateVersion` / `providerStateVersion`），在 `accountStateSteps` / `providerStateSteps` 里补上"旧版本 → 新版本"的转换；只新增可选字段则不需要。读到转不了的账号记录时，会把旧文件改名为 `state<哈希>.json.stale-<时间戳>` 并按未登录处理，用户重新登录即可；离线供应商记录含用户手填的 API Key，转不了时报错并保留原文件，不自动丢弃。记录来自更新版本（用户降级）时两者都报错且不改动文件。发版说明里写明是否需要重新登录。

**一次构建全部或部分平台**

在 GitHub 仓库打开 **Actions → Release Coda Bot → Run workflow**，选择要发布的可信分支，填写版本号（例如 `2.0.1`），将 `ref` 留空后运行。`targets` 默认 `all`，也可填 `windowsX64`、`macArm64`、`linuxX64`、`androidArm64` 中的一个或多个（英文逗号分隔），例如只发 Windows 填 `windowsX64`。推送 `vX.Y.Z` 标签始终发布全部平台。包含 ARM 的构建要求 `ref` 与触发工作流的分支或标签指向同一提交，不允许借此切换到其他提交；配置了 Windows 签名 Secret 时 Windows 构建同样要求同一提交，只有未配置签名时仅构建 Windows 才可指定其他 `ref`。

**各平台更新互不影响**：同一主源目录里，每个平台只读写自己前缀的文件（`stable-win-x64-*`、`stable-macos-arm64-*` 等），补丁也只基于该平台上一次发布的清单生成。只发 Windows 时，Mac 用户的清单、签名和补丁链都不会变动，反之亦然。版本号全仓唯一且递增，建议每个版本号只发布一次：例如 `0.0.2-dev.1` 只发 Windows，`0.0.2-dev.2` 只发 Mac，`0.0.2-dev.3` 再发 Windows（Windows 补丁基于 `dev.1`，跳过的版本不影响补丁链）。工作流允许在**同一提交**上用同一版本号补发另一个平台，但会覆盖该 Release 的说明且不设为 latest，因此不作为常规做法；标签已指向其他提交时直接中止。

只发部分平台时：GitHub Release 只附带所选平台的安装包，不设为 latest（正式版也一样）；发布说明从所选平台中最早的上一次发布算起；GitHub 备源不更新（备源经 `releases/latest/download` 只能指向一个发布）；只发 Android 时没有桌面更新清单，跳过签名与主源清单切换。

两条链路产出相同的文件：

| 平台 | GitHub Release 安装包 | R2 主更新源自动更新文件 |
| --- | --- | --- |
| Windows x64 | `coda-<版本号>-Setup.exe` | `stable-win-x64-*` |
| macOS Apple Silicon | `macos-arm64-CodaBot.dmg` | `stable-macos-arm64-*` |
| Linux x64 | `coda-<版本号>-linux-x64.deb`、`.rpm`、`.flatpak`（三种格式必须齐全，均加入 `SHA256SUMS`） | `stable-linux-x64-*`（三种格式共用） |
| Android ARM64 | `coda-<版本号>-android-arm64.apk` | — |

各平台包含完整更新包 `.tar.zst`、更新清单 `*-update.json`、更新签名 `*-update.sig.json`，以及**主更新源上一版 → 当前版本**的 `<平台前缀>-<旧 hash>.patch`。首次发布找不到该平台清单（HTTP 404）时只生成安装包和完整更新包；其他网络错误、无效清单或缺失 patch 会中止构建。版本号必须高于更新源中的上一版。

**更新源与签名**

Rust 核心 `crates/codaCore/src/update.rs` 提供 `verifyRelease` 與 `verifyWorkbench`，使用與 Electrobun 相同的建置期公鑰（官方預設只存一份，在 `apps/desktop/shell/updateKeys.json`）。前者與本機平台、架構、渠道與版本比對，再由 `verifyTar` 驗未壓縮 tar；後者要求 `kind:"workbench"`、相同版本與宿主介面，兩檔均通過 `verifyFiles` 才能啟用。這是驗證原語，不會自行下載或啟動安裝器；現行正式客戶端仍走原有更新路徑。

更新源是平铺的静态文件目录，客户端按 `<渠道>-<平台>-<架构>-update.json` 及其引用的文件名读取。为了能从任意源或镜像下载，只有签名声明 `*-update.sig.json` 决定装什么：它记录应用标识、渠道、平台、架构、版本、构建 hash 和未压缩 tar 的 SHA-256（完整包解压与补丁链得到同一个 tar），由 Ed25519 私钥签名。客户端检查更新时，先由 SDK 读取清单，再用构建时写入的公钥验签并逐项核对清单；下载完成后、重启安装前都核对待安装 tar 的 SHA-256，不一致时丢弃该包。验签或核对失败都不会安装。

构建时通过以下环境变量写入客户端（CI 使用同名仓库变量），未设置的源在客户端不可用：

| 变量 | 说明 |
| --- | --- |
| `CODA_DESKTOP_UPDATE_URL` | 主更新源目录，打包默认 `https://dl.codabot.app/desktop`；显式空字符串关闭内置更新源。仍需配置可信签名公钥后才能验证并安装更新，不降低签名校验。也是发布时读取上一版、生成补丁的基线。 |
| `CODA_DESKTOP_UPDATE_GITHUB_URL` | GitHub 备源，例如 `https://github.com/<公开发布仓库>/releases/latest/download`；其发布页也是“更新失败”提示里的下载页。 |
| `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` | 可信公钥（Ed25519 原始公钥的 Base64URL），多把用英文逗号分隔，用于轮换；使用默认主更新源 `https://dl.codabot.app/desktop` 时打包默认写入官方发布公钥，显式空字符串或切换自定义更新源时不带入默认公钥。 |

客户端在“设置 → 关于”选择更新源，默认“自动选择”：依次尝试主源和 GitHub 备源，取第一个清单可读、签名有效且不降级的源；首次归档 SHA-256 校验不一致时，清理待安装归档与 prepared 记录（macOS 与受管 Linux 同时删除本地补丁基线，Windows 标记跳过当前目标补丁链），随后在同源锁定原确认目标自动重下一次完整包，仍失败再切换到下一个签名完全一致的源重新下载整个更新，不混用各源文件；状态冲突返回 HTTP 409，上游异常返回 502/503。也可固定选择官方源或 GitHub。开发者选项可保存一个自定义更新文件目录地址，保存后出现在下拉框中，同样必须通过签名校验。

首次配置签名：

```sh
bun run sign:update --generate ~/codaUpdateSigning.pem
```

命令只新建私钥文件（权限 600）并打印公钥。私钥内容保存到仓库 Secret `CODA_UPDATE_SIGNING_KEY` 后离线备份；公钥写入仓库变量 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`。私钥泄露时，先在公钥列表中加入新公钥并发布一版，再用新私钥签名、移除旧公钥；已安装的旧客户端只认构建时的公钥，丢失全部私钥后只能通过完整安装包升级。签名只在 `publishRelease.ts` 中执行：CI 只把私钥注入发布任务，不进入各平台构建任务；自构建链路的私钥只在本机，不传到 Windows 构建机 或 Linux 构建机；签名脚本会确认私钥对应的公钥在 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 中。

**Windows 代码签名**

Windows 安装包与程序另用 Authenticode 签名，和上面的更新签名互不相关：自动更新只认 Ed25519 更新签名，加签或更换证书都不影响已安装客户端的更新。

- **证书**：当前是自签证书 `CN=codabot, O=codacode`（RSA 4096，有效期至 2036-11-10）。PFX 与公钥 `.cer` 只放在发布机本机，路径由 `CODA_WINDOWS_SIGNING_PFX` 指定，口令为 `CODA_WINDOWS_SIGNING_PASSWORD`。Windows 不信任自签证书：UAC 与 SmartScreen 仍显示“未知发布者”，codabot 只出现在文件属性的“数字签名”页，并提示证书链不受信任。
- **签名范围**：Electrobun 组装好应用目录、尚未打更新包时，`postBuild` 钩子 [`windowsSigning.ts`](../apps/desktop/shell/scripts/windowsSigning.ts) 签其中全部 `.exe`、`.dll`、`.node`，更新包与安装后的程序都带签名；已有签名的文件保持原样。`bun.exe` 例外不签：Electrobun 给它嵌入图标后，原 Bun 签名表残留在段数据里，Windows 拒绝重新签名，与此前发布一样保持原样。`packageWindows.ts` 先抽查更新包里的 `launcher.exe` 已签名（钩子没有生效时 Electrobun 不会报错，这里直接失败），再签安装器内的 `checkWebView2.exe`、`checkRunning.exe` 与最终的 `Setup.exe`。NSIS 安装时生成的卸载程序不签名。
- **未配置时**：本地构建与未配置 Secret 的 CI 照常生成未签名包；自构建发布含 `windowsX64` 时必须配置，缺失即在开工前报错。
- **CI**：在仓库 Secrets 配置 `CODA_WINDOWS_SIGNING_PFX_BASE64`（PFX 的 Base64）与 `CODA_WINDOWS_SIGNING_PASSWORD` 后，Windows 构建自动签名。证书只注入构建 Windows 的那一步，且与 macOS 签名构建一样只使用触发工作流的提交。
- **PFX 格式**：须为 Windows 兼容格式（3DES 加密、SHA1 校验并注明 CSP）。OpenSSL 3 起默认导出的 AES 格式在 Windows PowerShell 中导入后找不到密钥提供程序，签名会失败。可由现有 PFX 转换，证书与私钥不变：

```sh
umask 077
openssl pkcs12 -in old.pfx -noenc -out pair.pem   # pair.pem 含明文私钥，转换后立即删除
openssl pkcs12 -export -in pair.pem -name codabot -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 \
  -CSP "Microsoft Enhanced RSA and AES Cryptographic Provider" -out ~/codaWindowsSigning.pfx
rm pair.pem
```

- **私钥落点**：Windows 构建机 经 SSH 公钥登录，会话取不到用户的 DPAPI 主密钥，私钥写不进用户密钥库。签名时私钥临时导入计算机密钥库，签完即删除该密钥容器；签名进程被强制结束时，可能在 `C:\ProgramData\Microsoft\Crypto\RSA\MachineKeys` 留下密钥文件，按修改时间核对后删除。
- **换正规证书**：OV、EV 证书的私钥只能放在硬件令牌或云端签名服务中，届时把 `windowsSigning.ts` 换成对应的签名工具，并加时间戳服务器。

**推送到更新源**

`publishRelease.ts` 在签名后推送到两个源；任一必需配置缺失会在创建 Release 前中止。CI 用下表的仓库 Secret 与变量，自构建链路用同名环境变量（私钥也可用 `CODA_UPDATE_SIGNING_KEY_FILE` 指向文件，S3 端点与目标默认为当前 R2 主源）：

| 名称 | 类型 | 内容 |
| --- | --- | --- |
| `CODA_UPDATE_SIGNING_KEY` | Secret | Ed25519 私钥 PEM。 |
| `CODA_UPDATE_S3_ENDPOINT` | 变量 | 主源对象存储的 S3 接口，R2 为 `https://<账户 ID>.r2.cloudflarestorage.com`。 |
| `CODA_UPDATE_S3_TARGET` | 变量 | `s3://<桶>/<目录>`，公开访问地址须与 `CODA_DESKTOP_UPDATE_URL` 对应。 |
| `CODA_UPDATE_S3_ACCESS_KEY_ID`、`CODA_UPDATE_S3_SECRET_ACCESS_KEY` | Secret | 仅限该桶写入的 API 令牌。 |
| `CODA_UPDATE_GITHUB_REPOSITORY` | 变量，可选 | 公开发布仓库 `owner/name`，须至少有一个提交；未设置时跳过备源并给出警告。 |
| `CODA_UPDATE_GITHUB_TOKEN` | Secret | 对该仓库有 Contents 写权限的细粒度令牌。 |
| `DEEPSEEK_API_KEY` | Secret，可选 | 写中英文发布说明；未设置时按“说明写不成”处理，照常发布并留 issue 提醒。可用 `DEEPSEEK_MODEL` 改模型（默认 `deepseek-v4-pro`）。 |

主源使用独立的公开桶并绑定自定义域，不复用 Web 工作台的 `coda-r2`（该桶有定时清理）。当前部署（2026-11-06）：R2 桶 `coda-updates`（r2.dev 地址关闭），自定义域 `dl.codabot.app`（最低 TLS 1.2），桌面更新目录为 `desktop/`，即 `CODA_DESKTOP_UPDATE_URL=https://dl.codabot.app/desktop`、`CODA_UPDATE_S3_TARGET=s3://coda-updates/desktop`。已通过公网核对：缺失文件返回 404、根路径不列目录、`Cache-Control` 原样返回且不被 CDN 缓存、TLS 1.1 及以下被拒绝。写入令牌须在 **R2 → 管理 API 令牌** 中创建（对象读写、仅限该桶），Wrangler 的 OAuth 登录无权创建 API 令牌。开发机经代理上网时，本机 `dig` 可能被代理的 fake-ip DNS 劫持并缓存 NXDOMAIN（连指定权威服务器的查询也会被拦截），核对解析请改用 DNS over HTTPS，例如 `curl --doh-url https://cloudflare-dns.com/dns-query`。发布脚本先上传安装包、完整包和补丁，再上传签名，最后上传清单；旧补丁保留，使落后多个版本的客户端仍可按补丁链升级。Windows 更新器与 Electrobun 2.0 的清单、完整包请求都带随机参数（补丁按旧 hash 命名，请求不带参数；Intel 1.18.1 的请求方式尚未核实），CDN 默认按查询参数区分缓存，这些请求会回源；不要配置忽略查询参数的缓存规则，否则固定文件名的完整包可能取到旧版本。即使取到旧文件，安装前的 tar SHA-256 核对也会拦下。GitHub 备源先创建草稿上传全部文件，再公开；仓库里没有更高版本时才设为 latest；`latest` 只带最新一跳补丁，落后多个版本的客户端会改下完整包。只发部分平台的版本不同步备源，此时备源停在上一次全平台版本，客户端“自动选择”仍优先读主源。网盘分享链接需要登录、会过期且限速，不作为自动更新源，只适合放安装包供人工下载。

[Debug 工作流](../.github/workflows/debug.yml) 可单独选择平台或全部平台，产物保留 7 天，不创建 Release。默认只打完整包，勾选 `generatePatch` 可验证增量构建。各平台构建后都会做启动检查（见“两条发布链路”）；它验证应用能启动并提供本机服务，不等于验证了真实安装流程、窗口界面或 macOS Gatekeeper。

**ARM 自动签名与公证：首次配置**

在 GitHub 仓库的 **Settings → Secrets and variables → Actions → New repository secret** 添加：

| Secret | 内容 |
| --- | --- |
| `MACOS_CERTIFICATE_BASE64` | 包含一个有效 **Developer ID Application** 证书及其私钥的 `.p12` 文件，编码为 Base64。 |
| `MACOS_CERTIFICATE_PASSWORD` | 导出该 `.p12` 时设置的非空密码。 |
| `MACOS_NOTARIZATION_KEY_ID` | App Store Connect 团队 API 密钥的 Key ID。 |
| `MACOS_NOTARIZATION_ISSUER_ID` | 该团队 API 密钥的完整 Issuer ID，不是 Team ID。 |
| `MACOS_NOTARIZATION_KEY_BASE64` | 对应 API 密钥的 `.p8` 私钥文件，编码为 Base64。 |

在 Windows PowerShell 中执行以下命令，把路径替换为本机证书路径。命令只复制到剪贴板，不打印证书内容，也不生成文件；随后粘贴到 `MACOS_CERTIFICATE_BASE64` 的 Secret 输入框：

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes('C:\证书目录\signing.p12')) | Set-Clipboard
```

然后单独执行下面的命令，把 `.p8` 路径替换为本机文件路径，将剪贴板内容保存到 `MACOS_NOTARIZATION_KEY_BASE64`：

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes('C:\证书目录\AuthKey_你的KeyID.p8')) | Set-Clipboard
```

粘贴保存后可执行 `Set-Clipboard -Value ''` 清空剪贴板。密码直接填写到 `MACOS_CERTIFICATE_PASSWORD`，不写进命令、源码或聊天记录。Base64 只是编码，不是加密；P12、P8、Base64、密码均不得提交到公开仓库或上传为构建产物。

公证使用 App Store Connect **团队 API 密钥**，Key ID、Issuer ID 与 P8 必须对应同一把有权限的密钥。更换签名 P12 不要求同时更换仍有效且有权限的公证 API 密钥。这种认证方式不需要 Apple ID 密码或 Team ID；P12 及其密码用于代码签名。

配置后，Debug 与 Release 的 ARM 构建都会自动导入临时钥匙串，使用 Electrobun 签署应用内的原生代码、完整更新包中的应用、安装包装程序和 DMG，并分别提交 Apple 公证、等待通过、附加并验证公证票据。完整更新归档在应用公证后生成；上传前还会严格验证解压后的应用、DMG 及镜像内应用的签名和公证票据，并核对是否使用本次导入的 Developer ID 证书。

缺少 Secret、没有唯一有效的 Developer ID Application 身份、Apple 拒绝公证或验收失败都会中止构建，不回退为未签名或未公证包。临时 P12 在导入步骤结束后删除；P8 与钥匙串在构建成功、失败或取消后的清理步骤中删除，均放在运行器临时目录。证书 Base64、密码和 P8 Base64 只注入凭据准备步骤，公证 API 标识只额外传给 ARM 构建步骤。公证等待计入工作流现有的 90 分钟超时，超时不会发布。

公开仓库只从可信的手动操作或 `v*` 标签触发签名，不接入 `pull_request` / `pull_request_target`。请用 GitHub Rulesets 保护发布分支及 `v*` 标签，并限制仓库写权限；签名构建会执行所选提交的代码，有权修改发布代码或工作流的人也处于 Secrets 的信任边界内。证书导入方式参见 [GitHub 官方说明](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications)。

ARM 的 CI 构建强制同时签名与公证，本机构建默认不启用；Intel 的旧 SDK 重签限制保持不变。公证无需上架 App Store，首次打开仍可能出现确认打开互联网下载应用的提示。CI 验收不代替实际 Mac 上从浏览器下载、安装、启动及升级的验证，参见 [Apple 安全打开应用说明](https://support.apple.com/en-us/102445)。

若凭据准备步骤提示“未找到唯一有效的 Developer ID Application 身份”，查看该步骤后续输出的证书类别、有效期和系统诊断。`Apple Development`、`Apple Distribution`、`Developer ID Installer` 均不能替代当前所需的 `Developer ID Application`。若类别正确，仍需检查是否含匹配私钥、是否过期，以及证书信任链；成功导入 P12 不等于存在有效的代码签名身份。诊断不会打印私钥、密码或证书姓名。

**Android 发布签名：首次配置**

Android 的 `release` 构建（`androidRelease=1`、**Release Coda Bot** 工作流及 `selfBuild.ts`）强制使用私有发布密钥，禁止回退到仓库内的调试密钥 `apps/desktop/mobile/native/defaultSigning.keystore`。首次配置时使用 JDK `keytool` 生成私有发布密钥：

```sh
keytool -genkeypair -v \
  -keystore ~/codaAndroidRelease.jks \
  -storetype PKCS12 \
  -keyalg RSA -keysize 4096 -validity 10000 \
  -alias coda \
  -dname "CN=CodaBot Release, O=CodaBot, C=CN"
chmod 600 ~/codaAndroidRelease.jks
```

生成后必须将 `~/codaAndroidRelease.jks` 与口令离线安全备份，严禁提交到仓库或写入日志（丢失后已安装用户将无法直接覆盖升级）。在 GitHub 仓库的 **Settings → Secrets and variables → Actions → New repository secret** 添加：

| Secret | 内容 |
| --- | --- |
| `CODA_ANDROID_KEYSTORE_BASE64` | 私有发布 Keystore 文件的 Base64 编码（macOS 可执行 `base64 -i ~/codaAndroidRelease.jks \| pbcopy` 复制到剪贴板）。 |
| `CODA_ANDROID_KEYSTORE_PASSWORD` | Keystore 密码。 |
| `CODA_ANDROID_KEY_ALIAS` | 密钥别名（如 `coda`）。 |
| `CODA_ANDROID_KEY_PASSWORD` | 密钥密码（PKCS12 格式与 `CODA_ANDROID_KEYSTORE_PASSWORD` 相同）。 |

本机自构建（`selfBuild.ts`，凭据写在 `~/.<发布环境文件>`，见“自构建链路发布”）或手动执行 `androidRelease=1 bun run --cwd apps/desktop/mobile build` 时，在凭据环境中导出同名环境变量（Keystore 可直接设文件路径 `CODA_ANDROID_KEYSTORE`，或设 `CODA_ANDROID_KEYSTORE_BASE64`；写进 `~/.<发布环境文件>` 时用绝对路径，`bun --env-file` 不展开 `~`）。构建结束时通过 `apksigner verify --verbose --print-certs` 打印发布证书 SHA-256 指纹，若检测到仍为仓库默认调试密钥则立即报错失败。此前装过仓库默认密钥签名旧测试包的设备，首次升级到私有发布密钥签名的版本时须先卸载旧包再安装新包。

**本机打包与独立更新服务**

独立更新服务与业务 Server 分开运行，默认地址为 `http://127.0.0.1:8091`。其配置、部署与发布规则见 [更新服务说明](../apps/desktop/updateServer/readme.md)。

```sh
bun run start:updateServer

# 本机仅构建当前系统与架构；自动判断是否已有上一版
bun run release:desktop 2.0.0 --auto
CODA_UPDATE_SIGNING_KEY="$(cat ~/codaUpdateSigning.pem)" bun run sign:update build/desktop/releases/2.0.0
bun run publish:update build/desktop/releases/2.0.0

# 服务器保留上一版时，构建、签名并发布下一版本
bun run release:desktop 2.0.1
CODA_UPDATE_SIGNING_KEY="$(cat ~/codaUpdateSigning.pem)" bun run sign:update build/desktop/releases/2.0.1
bun run publish:update build/desktop/releases/2.0.1
```

本机联调时，构建前把 `CODA_DESKTOP_UPDATE_URL` 设为本机更新服务地址，并用测试密钥的公钥设置 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`；`publish:update` 要求目录内有签名文件。

Mac 发布目录增加 `macArm64/`，例如 `build/desktop/releases/macArm64/2.0.1`。所有 release 模式都会生成安装包；`--auto` 自动判断基线，不带选项要求已有上一版，`--initial` 跳过基线检查且不生成 patch。同一平台、架构和版本不能重复生成快照。普通 `build:desktop`、`package:desktop` 不访问更新服务器。

应用版本在关于页、更新说明和更新状态中标注为“内测开发版”；版本号和更新渠道仍用于构建识别及更新检查。桌面端启动就绪后静默检查一次更新，并在运行期间每 30 分钟及唤醒聚焦、网络恢复时按节流静默复查（已下载就绪待重启或手动更新模式已发现新版本时不重查）；用户也可在“设置 → 关于”手动检查更新、下载并重启应用。关于页的交流群为 QQ 交流群，行内附带群号 `1131025199` 的加群超链接，“展示二维码”弹层使用 `apps/desktop/web/src/assets/qqCommunity.png` 原图按比例完整显示；关于页不再加载或展示赞助商。Windows 更新交换程序目录，保留 `data/` 和 `WebView2/`；卸载时也默认保留这些数据，选择“同时删除用户数据”才会一并清理。Linux 下仅位于 Electrobun 受管目录（`<XDG_DATA_HOME 或 ~/.local/share>/local.coda.desktop/<channel>/`）的安装支持应用内原地更新；DEB/RPM 的 `/opt/codaBot` 和 Flatpak 的 `/app/codaBot` 安装由 `src/platform/linux.ts` 识别为手动更新：照常检查版本并校验签名，不尝试原地替换。更新胶囊与关于页的“下载新版安装包”按启动器的包格式打开官网最新 x64 安装包（`/download/linuxX64` 默认 DEB，RPM/Flatpak 分别使用 `?format=rpm` / `?format=flatpak`；需同步部署支持格式选择的官网）。其他架构仍转到 GitHub 发行页。覆盖安装命令见上文 Linux 章节；DEB/RPM 数据保留在 `~/.local/share/coda-bot/data`，Flatpak 使用自己的 `XDG_DATA_HOME`。

内置节点与工具按构建 hash 同步：升级或降级后首次启动会替换同名内置插件；Windows 同版本重装也会触发同步。普通重启不重复覆盖。技能按首次初始化规则处理，保留已有文件；第三方插件和用户素材不随内置节点、工具的同步被覆盖。旧专用 `providers` 目录只按不可逆迁移清理，不再初始化。

</details>

### 项目结构

```text
apps/
  desktop/
    web/               Vue 3 前端，桌面、Android、设备互联与线上 Web 共用
    server/            本机业务接口、Agent 运行时与 Bot 宿主
    shell/             Electrobun 桌面外壳、构建与发布脚本
    mobile/            Android 客户端
    updateServer/      独立更新文件服务器
  sso/{server,web}/    三租户统一身份与计费
  gateway/             独立的 /v1 模型与计费网关
  lite/
    server/            线上 Web 工作台后端（OIDC BFF）
  relay/               跨端接力中继服务（Cloudflare Worker，只依赖 SSO）
  site/                官网 Worker
packages/              共享包、插件、脚手架与 Bot 本体（见 docs/readme.md）
docs/                  开发文档，历史记录在 docs/archive/
build/                 构建产物
data/                  本机运行数据，不提交到仓库
```
---

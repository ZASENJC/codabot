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

节点与文件扩展通过 `environments`（`"desktop"`、`"web"`，缺省 `["desktop"]`）声明运行环境，线上 Web 后端（`apps/lite/server`）只列出并只允许读取声明含 `"web"` 的内置节点与扩展；工具与团队固定只在桌面后端运行，不在清单中声明 `environments`。列表接口的内置身份 `builtin` 直接根据当前发行包内置目录的文件名集合（`req.app.locals.builtinPlugins`）判定，按 `author === "Coda Bot"` 判断内置的旧逻辑已移除、不兼容。桌面启动时，单文件内置插件经 `initializeBundled` 与 `data/<type>/bundled.json` 哈希同步（其中 `fishPet` 通过 `disabledOnFirstInstall` 仅在首次安装且无记录时默认写入 `fishPet.disabled`）；用户卸载插件时写入 `<name>.removed` 标记防止重启或升级自动恢复；不符合现行规范而无法解析的同名旧文件会先原样备份为 `<文件名>.<内容哈希>.invalid`，再替换为内置版本。

节点、工具与文件扩展的配置表单统一使用 `@form-create/element-ui` 的规则；有必填项未填写时，配置按钮会显示红点。工具只接收自身配置，宿主不向工具直接传递完整应用设置。配置规则中标记 `sensitive: true`、`props.type === "password"` 或键名匹配敏感凭据（含 `cookie`、`token`、`apiKey`、`password`、`secret` 等）的字段，在管理接口与 MCP 输出中统一由 `redactSecrets` 脱敏为 `"[REDACTED]"`。

媒体接口包含图片、视频和音频，实际能力由当前站点目录与权益共同决定。`packages/providers` 只包含服务端内部的 NewAPI 协议实现，不是可安装供应商体系；不接受用户手工 Key、自定义上游或第三方供应商插件。技能既可以全局安装，也可以放在当前工作区的 `skill/` 目录，同名时优先使用工作区版本。

需要从外部 Coding 工具操作 Coda Bot 时，在“设置 → MCP”开启服务并复制客户端配置，支持 HTTP 与 stdio 连接。工作台和节点等界面操作需要保持 Coda Bot 窗口或网页打开，详见 [MCP 接入说明](../packages/mcp/README.md)。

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
| 运行时与包管理 | Bun 1.4.0、Bun Workspaces |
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

打开 `http://localhost:5173`。独立 Server 默认监听 `3000`，Web 开发服务会代理 API 请求。`dev` 不会自动构建或同步插件，因此首次启动需要上面的 `dev:plugins` 步骤。这组命令用于按需进行源码开发，不是本机测试版本的默认落地方式。

工作台顶部项目选择器通过 `Teleport defer` 挂入同一轮渲染创建的容器；必须等父页面挂载后再解析目标，否则首次进入项目会中断组件更新，导致节点菜单和上传入口停留在初始状态。

文件面板的「快速打开」支持按文件路径或节点名称过滤。结果数随关键词更新；匹配超过 100 项时显示总匹配数，列表展示前 100 项。

工作台、文件和嵌入式 Work 共用工作区顶栏：左侧为项目菜单与工作台选择器，中间为模式切换，右侧为 Agent 入口；选择器仅在画布激活时挂载。顶栏实际高度通过 `--workspaceHeaderHeight` 供文件面板、嵌入式 Work 与画布工具避让，窄窗口换行后同步更新。文件面板不另画顶部分隔线；Work 保留其左侧返回入口，独立打开时维持原布局。

Work 首页版式见[设计规范](./designSystem.md) §11.8：项目分排列（默认）与幻灯片两种展示，右上角切换。幻灯片在页面正中，卡片随可用宽度轻微堆叠，窄窗口压缩间距与卡宽；鼠标左右移动、滚轮、横向触控板连续滑动，方向键逐张切换，右侧「+」固定不动。排列为瀑布流，「+」在底部居中。零项目时显示名称条与工作区加号，工作区必选，名称留空取文件夹名称；创建或打开期间禁用切换。

工作台实时保存：改动后 500ms 写盘，窗口隐藏或关闭时立刻写出，退出项目不再确认。还有任务在运行时提醒一次，主人仍可退出：带 `requestId` 的媒体与音乐任务在服务端继续，重新打开节点时续查原任务；文本、局部重绘和 Agent 回复依赖页面，退出后中止。

节点 UMD 共用宿主的 pi SDK：`codaNodeHost.ai` 同时提供运行循环、消息流及 transcript 的系统提示词、工具和初始消息转换函数，升级 SDK 时须同步这些导出。工作台工具的节点摘要包含 `serial`，支持用 `#4` 等画面编号精确查找；连线仍使用真实节点 ID 与端口方向。Coda 的工作台操作说明保留完整 JSON Schema（含 required）。

旧内置文件扩展使用 `toneagentExt` 文件头时，只有文件内容仍匹配 `ext/bundled.json` 登记哈希、且随包版本不低于原版本，才会备份旧包并替换为当前 `codaExt` 包。市场安装、用户修改、删除标记和无法确认来源的文件不会被覆盖。

图片像素尺寸（如 `1024x1024`）已决定比例，节点只展示与当前尺寸相符的比例；服务端拒绝同时携带冲突尺寸和比例的请求。K 单位模型仍支持独立选比例。通用目录的图片默认比例与像素尺寸一致，明确的图片模型名称优先于视频或音乐计费分组，避免把图片模型送入视频接口。

音频转文本通过同一个服务端接口选择系统或 Whisper 引擎。在“设置 → 扩展 → 音频转写”可选择自动、系统、Whisper 并配置程序/模型路径。Windows/Linux 共用 whisper.cpp + 已配置 FFmpeg 的本地 CPU 后端，macOS 自动模式优先 `SpeechAnalyzer` / `SpeechTranscriber`，也可显式改选 Whisper。引擎和模型是单独准备的本地运行依赖，启动及构建不自动安装。程序/模型路径只允许本机配置；接力客户端只调用执行设备已配置的引擎。显式选择引擎后不静默切换到浏览器或付费服务，详见 `packages/asr/readme.md`。

macOS 系统助手随桌面包构建，构建机需提供 macOS 26+ Speech SDK；旧 macOS 仍可启动应用，并可配置 Whisper。系统语言模型在首次使用系统转写时安装。没有可用能力时入口禁用并说明原因，不录制麦克风替代音频文件。DuckDuckGo 上游限流以 429 标识，提示停止本轮重复检索及当前设置路径，不自动更换付费服务。

首页与欢迎页共用字符潮汐背景，参数在“设置 → 界面设置 → 字符潮汐”调整，不单独占用设置分类。阵风云层使用独立于字符亮度的平滑密度遮罩，沿现有风向与速度移动；云心完全遮住字符、涟漪和拖尾辉光，边缘柔和渐隐。遮罩通过场纹理的 alpha 通道传递，在字符最终透明度计算后生效。

### 本地测试与桌面落地

用户要求本地测试运行或重新构建、以及完成更改后，默认按 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地)处理：移除本项目旧桌面 APP 和本地 Docker 容器（包括本项目旧 Web、S3 测试容器），再从当前工作树完整构建、安装、启动并验证桌面 APP。线上 SSO 为 `https://auth.codabot.app`（账户中心页面 `/sso/`），网关为 `https://gateway.codabot.app`，Web 工作台为 `https://web.codabot.app`，均部署在开发机 Linux 构建机。本地不安装 Web 或 S3，也不把 Docker APP 作为最终安装版本。

落地过程中需要联调时可临时构建并运行 Docker APP，测试完成即停用并删除本次容器。执行前核实资源归属并保护持久数据；其他会话正在同一工作树实时修改时，默认暂不构建和更新。桌面构建时显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app`、`CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app`、`CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app`（接力中继与素材上传等 `/api/cloud` 接口，未设置时与 SSO 同源）；账户中心总览在 SSO 根路径，`/sso/` 是子页面路径，API 使用 `/api/sso/`，OIDC issuer 为 `<SSO Origin>/oidc`，不能将页面路径写入 Origin。

2026-10-31，按用户要求停用 beroDE 上旧的 `coda-web`，保留数据目录与配置。后续构建不再使用旧域名；需要旧工作台工程或素材 API 时，先确认可用部署，不自动恢复旧服务。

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
| Bun | 1.3.14，`C:\bun\bin` |
| NSIS | 3.12，`C:\Program Files (x86)\NSIS` |
| Rust | stable MSVC + `wasm32-unknown-unknown`，`%USERPROFILE%\.cargo\bin` |
| wasm-bindgen-cli | 0.2.105 |
| VS 2022 Build Tools | 仅 C++ 工具集与 Windows 11 SDK（Rust MSVC 链接器所需） |
| .NET Framework `csc.exe` | 系统自带，编译 `native/*.cs` |

前三项已写入系统 `Path`；Cargo 目录只在 Administrator 的用户 `Path` 中，非交互 SSH 会话需手动追加。仓库在 `<Windows 仓库目录>`（`core.autocrlf=false`），已执行过 `electrobun prepare`。装完后 C 盘剩余约 20 GB，`node_modules` 与 Rust 构建缓存较大，空间不足时先清 `target/` 与 `build/`。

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
| `bun run package:desktop` | 生成当前平台的 Windows NSIS 安装包或 macOS DMG。 |
| `bun run version [阶段\|版本] [--tag]` | 查看或推进四阶段版本号（`dev` / `alpha` / `beta` / `rc` / `stable` / `patch` / `minor` / `major`），可选创建 Git 标签。 |
| `bun run release:desktop <版本号> --auto` | 生成当前平台安装包、完整更新包，并在存在上一版时生成 patch。 |
| `bun run typecheck` | 单独执行各工作区的类型检查。 |
| `bun run --cwd packages/i18n extract` | 手动抽取中文源文案和来源索引，不生成其他语言的译文。 |

构建与类型检查分别执行。注意：Linux 上 Bun 的 `--filter` 遇到含大写字母的工作区目录（如 `apps/desktop/updateServer`）会报 `ENOENT`（1.3.14 与 1.4.4 均可复现），所以 `build:nodes`、`build:ext`、`build:tools`、`build:teams`、`typecheck` 等基于 `--filter` 的脚本目前只能在 macOS、Windows 上运行；Linux 容器内改用 `--cwd` 逐包执行，见根目录 `Dockerfile`。`build:musicAudio` 需要 Rust 的 `wasm32-unknown-unknown` 目标与 wasm-bindgen-cli 0.2.105；`dev:plugins`、`build:nodes`、`build:server`、`build` 会先执行此构建，失败时停止。桌面构建通过 `build:nodes` 间接执行。音频工作台的 Worker 与 WASM 内联在音频节点插件中。日文歌词词典从源码的 `packages/music/assets/lyrics/` 或构建后的 `build/server/lyrics/` 加载；桌面宿主将 `CODA_LYRICS_ROOT` 指向随包的 `app/lyrics/`。词典加载失败可重试，依赖词典的处理需等资源就绪。

音频工具写回工作区前会校验文件签名，并使用 FFprobe 验证容器和音频流；FFmpeg/FFprobe 缺失时沿用安装引导，不自动安装或重试，工具不可用时不会写入结果。真实桌面 GUI 全流程仍需单独验收。新增、移动或删除业务接口后，在 `apps/desktop/server` 执行 `bun run routes` 生成路由。

### 音乐整合验证记录（2026-10-28）

各评审的 Important 问题已闭合；这不等于音乐域完成验收。以下为 2026-10-28 的历史验证记录，其中 `build:cloudWeb` 是当时的旧命令，现已删除，不能作为当前操作指引。当时完整命令依次执行 routes、typecheck、build、build:cloudWeb、build:desktop 和 `git diff --check`，退出码均为 0；日志为本次会话的 `main/tasks/bash-9d0lqe9d/output.log`。本轮桌面只重打包，未混入主工作区未提交的安装器修改。

重新读取 macOS ARM 完整更新包 `.tar.zst`，确认 `app/lyrics/` 含 `jaHomophones.txt`（869242 字节）、`jaReadingsV1.txt`（16142335 字节）、`jaCostsV1.bin`（3463716 字节），三者 SHA-256 均与源文件一致，且包内含两个音频节点 UMD。七格式短音频的 WASM、MIME 和 FFprobe 内联验证通过；此前 Vite 实测过转换、增益、变速和频谱，不代表当前桌面 GUI 全流程通过。

真实 `build/server/index.js` 使用独立临时数据目录实测：`music/config` 默认的 `sifeng` 和 `netease` 均为 `false`、返回 200，显式启用后均为 `true`、返回 200；三个词典均返回 200，大小分别为 869242、16142335、3463716 字节；非法词典和路径穿越返回 400。未带 workspace 头的 `search`/`prepare` 返回 403，未调用上游。实际发送 134217728 字节请求体后进入权限校验并返回 403，134217729 字节返回 413；这只证明请求体大小边界，未证明有效音频写入成功。

macOS ARM 桌面包通过外壳 launcher 启动后完成解压和 untar，但安装阶段失败，最终日志为 `error: CrossDevice`。工作树所在的外置卷 `<本机外置卷>` 与 `~/Library` 不在同一卷，旧 extractor 使用跨卷 rename；本工作树尚未修复该安装器问题，桌面 GUI 未进入。启动日志见 `<本机路径>`。本次服务和 GUI 进程均已停止。

本轮使用真实隔离 上游站点 ARM64 与私有 S3，宿主真实登录后完成 OAuth start、上游 info/decision、callback 和 connected 状态；内置浏览器也实际完成宿主登录、点击连接、显式授权链接、上游登录、回调及返回音乐页刷新显示已连接。64044 字节、2 秒 WAV 从私有素材上传为 ready；同 requestId 重复 content，上游只有一次 PUT，status 和 delete 均已验证。断开后原 content 返回 409 而宿主 `/auth/me` 仍 200，重新授权后原 requestId 可继续到 ready；另一用户读取管理员工程和来源返回 404，未登录返回 401。详见本工作树 `.superpowers/sdd/toneMusicConnection/liveValidationReport.md`。

上游目录 models 为空，未伪造模型、渠道或结果；真实付费生成、作品复用生成端到端、真实 B站和网易云内容均未验证。来源领取与派发之间失败时保守只查；刷新响应丢失后上游无法恢复新 `pts`，须重新连接。断开后的远端撤销异步执行，未验证立即生效。Docker Hub 授权遇到 EOF；Windows、Intel 和 Android 未验证。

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

### 双站点配置与真实验证（历史）

> 以下是迁移到 Cloud SSO 之前的双站点直连记录，仅用于保留当时验证范围；其中旧端口、旧环境变量与 `cloudWeb` 命令均不是当前操作指引。

- 站点地址来自 `CODA_SITE_A_ORIGIN`（默认内置 `https://aitreez.com`）与 `CODA_SITE_B_ORIGIN`，显示名可用 `CODA_SITE_A_LABEL` / `CODA_SITE_B_LABEL` 覆盖（默认「AITREEZ」/「🍑Code」）；两项 Origin 必须不同，且都是 HTTPS 根地址，本机验收允许 `http://127.0.0.1:<port>` 这类 loopback 地址。缺项、相同或带路径/查询/凭据都会在监听前退出。
- 端口按入口区分：开发模式 cloudWeb 由 Vite 固定在 `http://127.0.0.1:5174`（`CODA_CLOUD_ORIGIN` 必须与之一致）；`build:server` 后由 server 自身在 `CODA_SERVER_PORT`（默认 `3000`）提供 cloudWeb，Origin 改为 `http://127.0.0.1:3000`。混用会让 `assertHost` 返回 403。
- 验证必须使用两个互相隔离的真实 NewAPI 实例（各自独立数据库与端口，本机可用两个容器或两个进程），分别注册/登录同名账号，然后核对：两站 `userId` 不同、A 的会话读不到 B 的项目/素材/任务/权益、切换站点必须重新登录、设备授权不能跨站批准或领取、权益页面展示的 `status`/`plan`/模型数量/剩余额度与两站真实数据一致、管理链接指向本站 `/console`、充值链接指向本站 `/console/topup`。不要用同一个 NewAPI 库改 Origin 冒充两站，也不要用 mock 响应替代。
- 涉及账号转换时另需在同一浏览器上下文（共享 Cookie）开两个标签页：在其中一个退出并登录另一站，确认另一个标签页同步失效旧身份；并用带旧预期身份的请求确认服务端返回 409。登录/2FA/退出的跨标签页串行依赖原生 Web Locks 与 BroadcastChannel，验证环境需支持这两项能力（生产 HTTPS 与现代浏览器均支持）。
- 设备生命周期验证可只调整隔离数据库中的挑战/设备会话到期时间（等价十分钟后），不要 mock 接口：把已确认授权记录的 `expiresAt` 改为过去后，由另一站发起真实 `device/start`，原设备 `me` 必须仍是 200。
- 新项目不读取、不迁移、不删除旧的单站点账号或工程数据；验证始终使用独立的 `CODA_DATA_DIR`，不触碰仓库 `data/` 和用户现有目录。

`CODA_CLOUD_ORIGIN` 必须等于用户实际访问的 Origin，且与请求 Host 完全一致：开发模式（`bun run dev:cloudWeb`，Vite 固定 `127.0.0.1:5174` 并保留原 Host 代理）填 `http://127.0.0.1:5174`；构建后由 server 在 3000 提供 cloudWeb 时填 `http://127.0.0.1:3000`。两者不能混用，否则 `assertHost` 会返回 403。`CODA_SITE_A_ORIGIN` 与 `CODA_SITE_B_ORIGIN` 分别指向隔离的站点实例，必须不同；`CODA_DATA_DIR` 指向独立目录。需要改走现有适配器的 `/api/user/login/verify` 时，按站点设置 `CODA_SITE_A_VERIFY_PATH` / `CODA_SITE_B_VERIFY_PATH`，默认使用官方 `/api/user/login/2fa`，两条路径不会在同一次登录中自动尝试。R2 Bucket 保持默认私有，不要启用 Public Development URL 或公开自定义域名；AWS 需开启 Block Public Access。预览先经服务端授权再 302 到签名地址，下载由服务端转发；需同时验证签名预览、Range 下载和跨用户 404，不能只看上传成功。预览是浏览器直接 GET 签名地址，因此该地址（含 R2 的 `r2.cloudflarestorage.com`）必须对终端浏览器可达；仅服务端可达的私网 S3 应改用 `download=1`。

`build:server` 的产物已包含 cloudWeb，cloud 只在 `/` 提供该轻量网页。入口只对已知的 `index.html` 放开 dotfiles，`/assets/*` 仍为 `deny`，所以仓库检出位于 `.worktrees/...` 这类含点号目录段的路径时也能直接打开首页，不需要把 `build/` 复制到其他目录。其他点号路径不会被静态服务暴露。

</details>

### 集中构建与真实接力记录（2026-10-26）

本次按要求只在仓库根目录执行一次标准组合：

```sh
npx --yes bun@1.3.14 run typecheck && npx --yes bun@1.3.14 run build:server && npx --yes bun@1.3.14 run build:desktop && git diff --check
```

原组合在 typecheck 阶段失败：`packages/nodeScaffold/src/nodeAi.ts` 的泛型客户端被 `ReturnType` 推成 `unknown`，后续构建与 diff 当时未执行。修复该类型实参后，只执行 `packages/nodeScaffold` 和 `apps/desktop/web` 聚焦类型检查，均通过；再将首次未到达的 `build:server`、`build:desktop`、`git diff --check` 各执行一次，均以退出码 0 完成。没有重复原组合。构建警告包括 `VITE_CONFIG_NATIVE_IGNORE_WARNING` 提示、Vite 大 chunk 提示及 macOS `hdiutil` 弃用提示；桌面构建产出 ARM DMG，不等于签名、公证或正式安装验收。

真实接力使用两个全新 NewAPI volume、真实 SeaweedFS S3、独立 cloud 数据目录和桌面 `createApp`，所有临时数据均在 `/tmp/cross-device-task6/`。完成登录/设备授权、cloud 接手与真实字节核对、本地画布、FFmpeg H.264 导出、显式上传与幂等配额、desktop 首次导出补建、线上只读、跨用户/跨站 404、当前站点模型目录、内部令牌生命周期及一次真实锁冲突取消；另用全新 Chrome profile 验证设置页无手工 Key/旧供应商入口。未执行付费生成，详细范围见[跨端工程交接](crossDeviceHandoff.md#2026-10-26-集中验收)。

接手和上传跨多个请求时，沿用 `files.list()` 返回的规范化 `directory`；macOS 下不要自行把 `/tmp` 与 `/private/tmp` 当作两个工作区。结束验收只停止当次进程和容器，保留卷不代表已完成备份恢复验证。

<details>
<summary><strong>桌面构建准备：Windows、macOS 与 Linux</strong></summary>

桌面脚本支持 Windows x64、macOS arm64、Linux x64/arm64，需要在对应系统与架构上构建。桌面构建、打包和发布入口须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN` 为自有 cloud 服务根地址；仅在明确不需要账号服务时设为空字符串。本机测试使用已确认的服务地址，生产使用 HTTPS。CI 通过仓库变量 `CODA_DESKTOP_ACCOUNT_ORIGIN` 配置，未配置时为空。网关地址 `CODA_DESKTOP_GATEWAY_ORIGIN` 与工作台地址 `CODA_DESKTOP_WORKBENCH_ORIGIN`（CI 均为同名仓库变量）可选，未设置时与 SSO 同源；模型目录校验令牌签发方始终使用 SSO 地址。请使用项目脚本而非直接调用 Electrobun 构建，否则主配置无法阻止遗漏账号地址。`electrobun.config.ts` 的 `app.name`、应用显示名称与 macOS DMG 卷名固定为 **Coda Bot**，磁盘应用包名固定为 `Coda Bot.app`（如 `~/Applications/Coda Bot.app` 或 `/Applications/Coda Bot.app`），不得改回 `coda` / `coda.app`。

**Linux（容器版与原生桌面安装版）**

提供交互式安装向导 `apps/desktop/shell/scripts/installLinux.sh`（或 `bun run install:linux`），安装时可选择三种模式：

1. **容器版 · 仅后端服务（远程连接版，`--headless`）**：基于 `apps/desktop/shell/scripts/linuxContainer.dockerfile`（`WITH_DESKTOP=0`）构建并运行，自动开启设备互联（默认 `43123` 端口）与云端接力，并在终端直接输出连接地址与 12 位配对码；随时可执行 `bash apps/desktop/shell/scripts/installLinux.sh pair` 重新生成配对码。
2. **容器版 · 完整桌面支持（`--desktop`）**：在容器内额外集成 `Xvfb`、`openbox`、`x11vnc`、`noVNC`（默认 `6080` 端口）与 Chromium 桌面窗口（`WITH_DESKTOP=1`），兼具远程桌面操作、内置浏览器工具和设备互联/云端接力能力。
3. **原生 Linux 桌面安装版（`--native`）**：在 Linux x64/arm64 桌面系统（需 `libgtk-3-dev`、`libwebkit2gtk-4.1-dev`、`dpkg-dev`、`zstd`）上执行 `bun run build:desktop` 与 `bun run package:desktop`，在 `build/desktop/artifacts/linuxX64/`（或 `linuxArm64/`）产出 `coda-<版本>-linux-<架构>.deb` 安装包与 `.tar.zst` 更新包。

**Windows x64**

使用 Electrobun 2.0.1。打包需要 NSIS，默认查找 `C:/Program Files (x86)/NSIS/makensis.exe`，可通过 `NSIS_PATH` 指定路径。每次打包通过 Windows 自带的 `curl.exe` 下载微软 WebView2 引导程序，逐跳核对官方 HTTPS 域名，并保留 120 秒总时限、16 MiB 上限和微软签名校验，避免 Bun 1.4.0 原生 `fetch` 在微软 CDN 上断连。

开发和构建统一使用 Bun 1.4.0，与 Electrobun 2.0.1 内置的运行时一致。Electrobun 不提供逐项目运行时版本选项，不直接替换 SDK 缓存中的 Bun 文件。Windows 1.4.0 的模型 SSE 断连由 `@coda/server-kit/ai` 的定向 HTTP 兼容分支处理，见该包说明。

```sh
bun run build:desktop
bun run package:desktop
```

安装包输出到 `build/desktop/artifacts/coda-<版本>-Setup.exe`。

在仓库根目录的 PowerShell 中运行 `. .\apps\desktop\shell\scripts\windowsServiceOrigins.ps1`，再执行打包命令，即可使用本分支的官方账号、网关和工作台地址。

本地 Windows 定制包默认安装到 `E:\Apps\CodaBot`，安装时仍可选择其他目录；已有安装记录可能优先带出原目录。Windows 桌面助手工作区默认位于安装目录的 `data/coda/`，可通过 `CODA_BOT_HOME` 指定其他位置。该设置不迁移原 `~/Coda` 工作区；设置、插件和 WebView2 状态继续遵循安装目录的数据布局。构建时将 `TEMP`、`TMP`、`BUN_INSTALL_CACHE_DIR`、`HUTCH_HOME` 和 `CARGO_HOME` 指向 E 盘即可将这些工具的缓存与临时文件保存在 E 盘。Windows 系统组件、注册表和系统快捷方式仍由操作系统管理。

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

本机默认生成未做 Developer ID 签名与公证的测试包；GitHub Actions 的 macOS 包在配置 Apple 签名凭据后自动签名并公证，未配置时生成未公证包。对于自己构建且确认来源的测试应用，若被隔离属性拦截，可仅移除该应用的隔离属性，路径按实际位置调整：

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

**通过版本标签自动发布**

发布直接使用现有提交上的 `vX.Y.Z`（或预发布标签 `vX.Y.Z-(dev|alpha|beta|rc).N`）标签，无需 Git Flow 或 release 分支。

1. 提交要发布的代码，在 SourceTree 中选中该提交，点击 **标签**。
2. 填写完整标签名，例如 `v2.0.0`，确认标签指向要发布的提交。
3. 在左侧标签列表右键这个新标签，选择 **推送标签**，目标选择正式仓库 `origin`。只推送本次标签，不勾选“推送所有标签”。

推送标签会一并上传它所引用的提交，无需创建或推送发布分支。GitHub Actions 会自动运行 **Release Coda Bot v2.0.0**，构建全部平台，全部成功后创建对应 GitHub Release（只发部分平台改用手动运行并填写 `targets`）。Release 标题固定为 `Coda Bot v<版本号>`，正文采用无任何 emoji 的精简格式（仅含 `## <版本号>` 及 `### Features`、`### Bug Fixes` 列表，不附带下载表格、安装教程或自动生成的 Changelog 链接）。

也可在仓库终端执行下面两条命令（将 `2.0.0` 换成本次版本）：

```sh
git tag -a v2.0.0 -m "Release v2.0.0"
git push --no-follow-tags origin refs/tags/v2.0.0:refs/tags/v2.0.0
```

版本格式为小写 `v` 加 `X.Y.Z`；轻量标签和附注标签均支持。使用新的版本号，不覆盖已有标签。构建失败时，在 Actions 中查看日志；代码不变可重跑任务，修改代码后使用新版本号。

**发版前检查：本机加密记录的结构兼容**

桌面端把登录凭据（`data/account/state*.json`）和离线供应商（`data/offlineProviders/state.json`）加密存在数据目录，更新不会替换它们，新版直接读旧版写下的记录。上次发版到本次发版之间，若改动了下面任一项，发版前必须处理：

- `apps/desktop/server/src/utils/desktop/accountSchemas.ts` 里 `stateSchema` 及其引用的结构（字段增删改名、收紧校验）。
- `clientId`、受众名、所需 scope、租户标识等写进记录的常量。
- `providers.ts` 里离线供应商的记录结构。

处理方式：递增对应的结构版本（`accountStateVersion` / `providerStateVersion`），在 `accountStateSteps` / `providerStateSteps` 里补上"旧版本 → 新版本"的转换；只新增可选字段则不需要。读到转不了的账号记录时，会把旧文件改名为 `state<哈希>.json.stale-<时间戳>` 并按未登录处理，用户重新登录即可；离线供应商记录含用户手填的 API Key，转不了时报错并保留原文件，不自动丢弃。记录来自更新版本（用户降级）时两者都报错且不改动文件。发版说明里写明是否需要重新登录。

**一次构建全部或部分平台**

在 GitHub 仓库打开 **Actions → Release Coda Bot → Run workflow**，选择要发布的可信分支，填写版本号（例如 `2.0.1`），将 `ref` 留空后运行。`targets` 默认 `all`，也可填 `windowsX64`、`macArm64`、`linuxX64`、`androidArm64` 中的一个或多个（英文逗号分隔），例如只发 Windows 填 `windowsX64`。推送 `vX.Y.Z` 标签始终发布全部平台。包含 ARM 的构建要求 `ref` 与触发工作流的分支或标签指向同一提交，不允许借此切换到其他提交；仅构建 Windows 时仍可指定其他 `ref`。

**各平台更新互不影响**：同一主源目录里，每个平台只读写自己前缀的文件（`stable-win-x64-*`、`stable-macos-arm64-*` 等），补丁也只基于该平台上一次发布的清单生成。只发 Windows 时，Mac 用户的清单、签名和补丁链都不会变动，反之亦然。版本号全仓唯一且递增，建议每个版本号只发布一次：例如 `0.0.2-dev.1` 只发 Windows，`0.0.2-dev.2` 只发 Mac，`0.0.2-dev.3` 再发 Windows（Windows 补丁基于 `dev.1`，跳过的版本不影响补丁链）。工作流允许在**同一提交**上用同一版本号补发另一个平台，但会覆盖该 Release 的说明且不设为 latest，因此不作为常规做法；标签已指向其他提交时直接中止。

只发部分平台时：GitHub Release 只附带所选平台的安装包，不设为 latest（正式版也一样）；发布说明从所选平台中最早的上一次发布算起；GitHub 备源不更新（备源经 `releases/latest/download` 只能指向一个发布）；只发 Android 时没有桌面更新清单，跳过签名与主源清单切换。

工作流在各平台运行器上构建所选平台，全部成功后统一上传安装包到对应 GitHub Release：

| 平台 | GitHub Release 安装包 | R2 主更新源自动更新文件 |
| --- | --- | --- |
| Windows x64 | `coda-<版本号>-Setup.exe` | `stable-win-x64-*` |
| macOS Apple Silicon | `macos-arm64-CodaBot.dmg` | `stable-macos-arm64-*` |
| Linux x64 | `coda-<版本号>-linux-x64.deb` | `stable-linux-x64-*` |
| Android ARM64 | `coda-<版本号>-android-arm64.apk` | — |

各平台包含完整更新包 `.tar.zst`、更新清单 `*-update.json`、更新签名 `*-update.sig.json`，以及**主更新源上一版 → 当前版本**的 `<平台前缀>-<旧 hash>.patch`。首次发布找不到该平台清单（HTTP 404）时只生成安装包和完整更新包；其他网络错误、无效清单或缺失 patch 会中止构建。版本号必须高于更新源中的上一版。

**更新源与签名**

更新源是平铺的静态文件目录，客户端按 `<渠道>-<平台>-<架构>-update.json` 及其引用的文件名读取。为了能从任意源或镜像下载，只有签名声明 `*-update.sig.json` 决定装什么：它记录应用标识、渠道、平台、架构、版本、构建 hash 和未压缩 tar 的 SHA-256（完整包解压与补丁链得到同一个 tar），由 Ed25519 私钥签名。客户端检查更新时，先由 SDK 读取清单，再用构建时写入的公钥验签并逐项核对清单；下载完成后、重启安装前都核对待安装 tar 的 SHA-256，不一致时丢弃该包。验签或核对失败都不会安装。

构建时通过以下环境变量写入客户端（CI 使用同名仓库变量），未设置的源在客户端不可用：

| 变量 | 说明 |
| --- | --- |
| `CODA_DESKTOP_UPDATE_URL` | 主更新源目录，打包默认 `https://dl.codabot.app/desktop`；显式空字符串关闭内置更新源。仍需配置可信签名公钥后才能验证并安装更新，不降低签名校验。也是发布时读取上一版、生成补丁的基线。 |
| `CODA_DESKTOP_UPDATE_GITHUB_URL` | GitHub 备源，例如 `https://github.com/<公开发布仓库>/releases/latest/download`；其发布页也是“更新失败”提示里的下载页。 |
| `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` | 可信公钥（Ed25519 原始公钥的 Base64URL），多把用英文逗号分隔，用于轮换。 |

客户端在“设置 → 关于”选择更新源，默认“自动选择”：依次尝试主源和 GitHub 备源，取第一个清单可读、签名有效且不降级的源；下载失败或包校验失败时，换到下一个签名完全一致的源重新下载整个更新，不混用各源文件。也可固定选择官方源或 GitHub。开发者选项可保存一个自定义更新文件目录地址，保存后出现在下拉框中，同样必须通过签名校验。

首次配置签名：

```sh
bun run sign:update --generate ~/codaUpdateSigning.pem
```

命令只新建私钥文件（权限 600）并打印公钥。私钥内容保存到仓库 Secret `CODA_UPDATE_SIGNING_KEY` 后离线备份；公钥写入仓库变量 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`。私钥泄露时，先在公钥列表中加入新公钥并发布一版，再用新私钥签名、移除旧公钥；已安装的旧客户端只认构建时的公钥，丢失全部私钥后只能通过完整安装包升级。签名在 Release 工作流中单独执行，私钥只注入签名步骤，不进入三个平台的构建任务；签名脚本会确认私钥对应的公钥在 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 中。

**推送到更新源**

Release 工作流在签名后推送到两个源；任一必需配置缺失会在创建 Release 前中止：

| 名称 | 类型 | 内容 |
| --- | --- | --- |
| `CODA_UPDATE_SIGNING_KEY` | Secret | Ed25519 私钥 PEM。 |
| `CODA_UPDATE_S3_ENDPOINT` | 变量 | 主源对象存储的 S3 接口，R2 为 `https://<账户 ID>.r2.cloudflarestorage.com`。 |
| `CODA_UPDATE_S3_TARGET` | 变量 | `s3://<桶>/<目录>`，公开访问地址须与 `CODA_DESKTOP_UPDATE_URL` 对应。 |
| `CODA_UPDATE_S3_ACCESS_KEY_ID`、`CODA_UPDATE_S3_SECRET_ACCESS_KEY` | Secret | 仅限该桶写入的 API 令牌。 |
| `CODA_UPDATE_GITHUB_REPOSITORY` | 变量，可选 | 公开发布仓库 `owner/name`，须至少有一个提交；未设置时跳过备源并给出警告。 |
| `CODA_UPDATE_GITHUB_TOKEN` | Secret | 对该仓库有 Contents 写权限的细粒度令牌。 |

主源使用独立的公开桶并绑定自定义域，不复用 Web 工作台的 `coda-r2`（该桶有定时清理）。当前部署（2026-11-06）：R2 桶 `coda-updates`（r2.dev 地址关闭），自定义域 `dl.codabot.app`（最低 TLS 1.2），桌面更新目录为 `desktop/`，即 `CODA_DESKTOP_UPDATE_URL=https://dl.codabot.app/desktop`、`CODA_UPDATE_S3_TARGET=s3://coda-updates/desktop`。已通过公网核对：缺失文件返回 404、根路径不列目录、`Cache-Control` 原样返回且不被 CDN 缓存、TLS 1.1 及以下被拒绝。写入令牌须在 **R2 → 管理 API 令牌** 中创建（对象读写、仅限该桶），Wrangler 的 OAuth 登录无权创建 API 令牌。开发机经代理上网时，本机 `dig` 可能被代理的 fake-ip DNS 劫持并缓存 NXDOMAIN（连指定权威服务器的查询也会被拦截），核对解析请改用 DNS over HTTPS，例如 `curl --doh-url https://cloudflare-dns.com/dns-query`。工作流先上传安装包、完整包和补丁，再上传签名，最后上传清单；旧补丁保留，使落后多个版本的客户端仍可按补丁链升级。Windows 更新器与 Electrobun 2.0 的清单、完整包请求都带随机参数（补丁按旧 hash 命名，请求不带参数；Intel 1.18.1 的请求方式尚未核实），CDN 默认按查询参数区分缓存，这些请求会回源；不要配置忽略查询参数的缓存规则，否则固定文件名的完整包可能取到旧版本。即使取到旧文件，安装前的 tar SHA-256 核对也会拦下。GitHub 备源先创建草稿上传全部文件，再一次性设为 latest；`latest` 只带最新一跳补丁，落后多个版本的客户端会改下完整包。只发部分平台的版本不同步备源，此时备源停在上一次全平台版本，客户端“自动选择”仍优先读主源。网盘分享链接需要登录、会过期且限速，不作为自动更新源，只适合放安装包供人工下载。

[Debug 工作流](../.github/workflows/debug.yml) 可单独选择平台或全部平台，产物保留 7 天，不创建 Release。默认只打完整包，勾选 `generatePatch` 可验证增量构建。CI 构建和归档检查不等于已验证真实安装、GUI 启动或 macOS Gatekeeper。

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

应用版本在关于页、更新说明和更新状态中标注为“内测开发版”；版本号和更新渠道仍用于构建识别及更新检查。桌面用户可在“设置 → 关于”检查更新、下载并重启应用。关于页的交流群为 QQ 交流群，“展示二维码”弹层使用 `apps/desktop/web/src/assets/qqCommunity.png` 原图按比例完整显示；关于页不再加载或展示赞助商。Windows 更新交换程序目录，保留 `data/` 和 `WebView2/`；卸载时也默认保留这些数据，选择“同时删除用户数据”才会一并清理。

内置节点与工具按构建 hash 同步：升级或降级后首次启动会替换同名内置插件；Windows 同版本重装也会触发同步。普通重启不重复覆盖。技能按首次初始化规则处理，保留已有文件；第三方插件和用户素材不随内置节点、工具的同步被覆盖。旧专用 `providers` 目录只按不可逆迁移清理，不再初始化。

</details>

### 项目结构

```text
apps/
  desktop/
    web/               Vue 前端，桌面、Android、设备互联与线上 Web 共用
    server/            本机业务接口、Agent 运行时与 Bot 宿主胶水
    shell/             Electrobun 桌面外壳、构建脚本与安装器
    mobile/            Android 客户端
    updateServer/      独立更新文件服务器与发布脚本
  lite/                线上 Web 工作台后端（server）、前端（web）与接力中继（relayWorker）
  sso/                 三租户统一身份与计费（server、web）
  gateway/             独立的 /v1 模型与计费网关
  site/                官网静态站点
packages/
  contracts/           前后端共用类型、插件清单与工具调用契约
  serverKit/           路由生成、响应、校验与插件清单解析
  bot/                 Bot 本体人设、工具登记与权限审查
  tools/ toolScaffold/ Agent 工具插件与脚手架
  nodes/ nodeScaffold/ nodeShared/   工作台节点、脚手架与共用组件
  ext/ extScaffold/    文档页文件扩展与脚手架
  teams/ teamScaffold/ 团队与脚手架
  skills/              内置技能
  providers/ media/    服务端内部模型协议与媒体编排
  mcp/                 MCP 服务与协议适配
  i18n/                多语言字典、运行时与文案抽取
  其余                  音乐、语音识别、FFmpeg、身份与计费等，见 docs/readme.md 的包列表
docs/                  开发文档、规范与版本记录（入口 docs/readme.md）
build/                 构建产物
data/                  本机运行数据，不提交到仓库
```
---

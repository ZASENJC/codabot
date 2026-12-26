# 开发与扩展指南

[返回 Coda Bot 首页](../README.md) · [文档目录](./readme.md) · [贡献指南](../CONTRIBUTING.md) · [开发规范](../AGENTS.md)

本文收录插件开发、源码运行、桌面打包和更新发布的详细说明。首次参与开发，可先阅读贡献指南。

## 🧩 插件与模型扩展

在线插件市场已关闭，客户端不再请求市场列表，也不提供网页版市场入口。设置侧栏中「模块」与「插件与 MCP」独立成栏：在「设置 → 模块」中管理 Coda for Work、Coda Harness 与 Coda for Science 等独立模块，并经模块卡片的「设置」按钮弹窗配置各模块专属设置（Coda for Work 的功能显示、画布与连线、节点菜单，画布快捷键与应用快捷键统一在「设置 → 通用 → 快捷键」；Coda for Science 的 OCR 与三审三校配置）；在「设置 → 插件与 MCP」中通过本地文件导入零能力工具与扩展产物、管理已安装节点/工具/文件扩展/技能/Agent 团队并统一接入外部或对外提供 MCP 服务（声明非空 `capabilities` 的自定义 v2 工具插件须经对话内 `pluginBuilder` 弹出主人能力授权卡确认安装，直接 HTTP 导入返回 `403`）；在「设置 → 设备与工具」中管理设备互联、FFmpeg 与音频转写（独立 Coda for Science 应用在无「模块」栏时仍于此处保留 OCR）。完整的清单契约、C1 宿主能力门禁、v2 工具插件构建、版本校验与宿主登记流程唯一详见 [开发者规则与架构白皮书](./developerWhitepaper.md)。

| 扩展类型 | 用途 | 开发入口 |
| --- | --- | --- |
| 节点 | 为工作台增加交互组件、输入输出端口与节点操作。 | [节点脚手架](../packages/nodeScaffold/readme.md) · [内置节点](../packages/nodes) |
| 工具 | 为 Agent 增加工作区操作、搜索、媒体生成、协作空间等能力（内置工具组在 `crates/codaRuntime/src/builtinTools/` 原生实现，含 R3a 改名后的 `files`（原 `workspace`）、协作空间 `workspace` 与仅 `harness` feature 编入的远程 VPS 工具组 `harnessRemote`；前端视图于 `apps/desktop/web/src/components/builtinTools/` 按需懒加载；自定义第三方插件运行于 v2 QuickJS 沙箱）。 | [工具脚手架](../packages/toolScaffold/readme.md) · [`codaRuntime`](../crates/codaRuntime/readme.md) |
| 技能 | 用 `SKILL.md` 和附属资料描述创作流程、方法与操作约定。 | [内置技能](../packages/skills) |
| 文件扩展 | 为工作区增加可识别的文件格式与打开方式。 | [扩展脚手架](../packages/extScaffold/readme.md) · [内置扩展](../packages/ext) |
| 团队 | 组织多成员协作提示词、技能、知识与私有工具，支持 `runTeam` 与 A2A 调用。 | [团队脚手架](../packages/teamScaffold/readme.md) · [内置团队](../packages/teams) |

插件清单统一由 `@coda/contracts/pluginManifest` 严格校验（桌面 v2 工具与受限模块使用 `schemaVersion: 2, apiVersion: 2, backend: "esm", capabilities`；节点、文件扩展与团队使用 `schemaVersion: 1, apiVersion: 1`；统一要求严格 SemVer 2.0.0 `version`、无凭据 `https://` `repository`、`license`）：单文件插件由脚手架在产物首行写入 `/*! codaTool:<JSON> */`、`/*! codaNode:<JSON> */` 或 `/*! codaExt:<JSON> */`，团队由包内 `team.json` 与 `readme.md` 声明，技能在 `SKILL.md` frontmatter 的 `metadata` 中声明 `version`、`displayName`、`author`、`repository` 与 `license`。旧 `github` 字段（含 `github:` 与技能 `metadata.github`）已移除、不兼容，系统也不再提供无文件头或旧版清单的自动兼容回退；旧格式、缺少文件头、头部损坏或 `schemaVersion` / `apiVersion` 高于宿主支持版本时直接加载失败（在已安装列表中显示 `loadError`）或拒绝安装并返回 HTTP `400`。

节点与文件扩展通过 `environments`（`"desktop"`、`"web"`，缺省 `["desktop"]`）声明运行环境，其中 `"web"` 仅为清单兼容保留（线上 Web 已移除工作台，节点与扩展当前只在桌面加载）；工具与团队固定只在客户端宿主运行，不在清单中声明 `environments`。列表接口的内置身份 `builtin` 直接根据宿主编译内置工具表及当前发行包内置节点/扩展目录的文件名集合判定，按 `author === "Coda Bot"` 判断内置的旧逻辑已移除、不兼容。桌面启动时，按产品编译特性装配 `codaRuntime::builtinTools` 原生目录（由 `migrateLegacyWorkspaceToolToFiles` 与 `reconcileStartup` 自动迁移旧 `workspace` 文件工具状态至 `files` 并清理 `data/toolsV2/` 中未改动的老版本内置 `.tool.js` 残留，`data/toolsV2/` 专供用户自定义 v2 工具插件），内置节点与扩展同步至 `data/{nodes,ext}/`（其中 `fishPet` 通过 `disabledOnFirstInstall` 仅在首次安装且无记录时默认写入 `fishPet.disabled`；已下线的旧内置插件如 `qqOnebot` 自动清理残留文件）；用户卸载插件时写入 `<name>.removed` 标记防止重启或升级自动恢复；不符合现行规范而无法解析的同名旧文件会先原样备份为 `<文件名>.<内容哈希>.invalid`，再替换为内置版本。

节点、工具与文件扩展的配置表单统一使用 `@form-create/element-ui` 的规则；有必填项未填写时，配置按钮会显示红点。工具只接收自身配置，宿主不向工具直接传递完整应用设置。真实外部凭据须经 C1 `secretStore.bind` 存入系统钥匙串而非写入普通配置；配置规则中标记 `sensitive: true`、`props.type === "password"` 或键名匹配敏感凭据（含 `cookie`、`token`、`apiKey`、`password`、`secret` 等）的字段，在对外 MCP、管理操作结果、审批预览与受限只读视图等输出路径中由 `redactSecrets` 脱敏为 `"[REDACTED]"`（本机桌面工作区页与已认证的同账号跨端接力工作区页调用 `GET /api/tools/get` 打开配置弹窗时仍会回填合并配置，仅本地配对受限设备等非主人调用方 `config` 固定返回 `{}`）。

媒体接口包含图片、视频和音频，实际能力由当前在线模型目录与权益共同决定。`packages/providers` 提供在线网关协议与多模态兼容层实现，不是可安装插件体系；桌面端离线自定义供应商在「设置 → 模型供应商」配置，不支持第三方供应商代码插件。技能既可以全局安装，也可以放在当前工作区的 `skill/` 目录，同名时优先使用工作区版本。

需要从外部 Coding 工具操作 Coda Bot 时，在「设置 → 插件与 MCP → MCP 服务」开启服务并复制客户端配置，支持 HTTP 与 stdio 连接。工作台和节点等界面操作需要保持 Coda Bot 窗口或网页打开，详见 [运行时与 MCP 说明](../crates/codaRuntime/readme.md)。

<details>
<summary><strong>通过网页唤起桌面安装插件</strong></summary>

安装桌面客户端后，网页可通过 `coda://install` 请求安装插件（若 `type=tool`，仅支持**零宿主机能力**的 v2 工具插件；声明了非空 `capabilities` 的工具插件会返回 HTTP `403`，须改经对话内 `pluginBuilder` 弹出主人能力授权卡确认安装）。应用会先展示类型、文件名和下载地址，用户确认后再下载与安装。

```ts
const link = new URL("coda://install");
link.searchParams.set("type", "node");
link.searchParams.set("url", "https://example.com/plugins/exampleNode.umd.js");
window.location.href = link.href;
```

| `type` | 文件格式 | 安装位置 |
| --- | --- | --- |
| `node` | `.umd.js` | `data/nodes/` |
| `tool` | `.tool.js` | `data/toolsV2/` |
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
| 运行时与包管理 | Bun 1.4.4、Bun Workspaces；桌面业务服务由 Rust 宿主监管。 |
| 前端 | Vue 3、Vite、TypeScript、Pinia、Element Plus、Vue Flow |
| 服务端 | Bun、Express 5、Zod |
| Agent | codacli 内核与宿主工具、工具插件、Markdown 技能与记忆 |
| 桌面 | Tauri 2、Rust、系统 WebView |
| 3D 与媒体 | Three.js、FFmpeg、内置站点模型协议 |

### 本地开发

先安装 Git 和项目指定版本的 [Bun](https://bun.sh/)，然后执行：

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install

# 首次开发或修改插件后，构建节点、扩展与团队
bun run dev:plugins

# 打开 Tauri 开发窗口
bun run dev
```

`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`：Vite 提供前端热更新，Rust 宿主经 `cargo run` 从源码启动（单 Rust 宿主）。

开发数据默认保存在当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 整体切换。内置节点、扩展与团队产物取自 `build/{nodes,ext,agents}/`，MCP 与技能从源码加载；自定义 v2 工具插件存于 `<data>/toolsV2/`。

工作台顶部项目选择器通过 `Teleport defer` 挂入同一轮渲染创建的容器；必须等父页面挂载后再解析目标，否则首次进入项目会中断组件更新，导致节点菜单和上传入口停留在初始状态。

文件面板的「快速打开」支持按文件路径或节点名称过滤。结果数随关键词更新；匹配超过 100 项时显示总匹配数，列表展示前 100 项。

工作台与文件面板共用工作区顶栏：左侧为项目菜单与工作台选择器，中间为「工作台 | 文件」切换，右侧为 Coda Bot 浮窗 Agent 入口；选择器仅在画布激活时挂载。顶栏实际高度通过 `--workspaceHeaderHeight` 供文件面板与画布工具避让，窄窗口换行后同步更新。文件面板不另画顶部分隔线。

Work 首页版式见[设计规范](./designSystem.md) §11.8：项目分排列（默认）与幻灯片两种展示，右上角切换。幻灯片在页面正中，卡片随可用宽度轻微堆叠，窄窗口压缩间距与卡宽；鼠标左右移动、滚轮、横向触控板连续滑动，方向键逐张切换，右侧「+」固定不动。排列为瀑布流，「+」在底部居中。零项目时显示名称条与工作区加号，工作区必选，名称留空取文件夹名称；创建或打开期间禁用切换。

工作台实时保存：改动后 500ms 写盘，窗口隐藏或关闭时立刻写出，退出项目不再确认。还有任务在运行时提醒一次，主人仍可退出：带 `requestId` 的媒体与音乐任务在服务端继续，重新打开节点时续查原任务；文本、局部重绘和 Agent 回复依赖页面，退出后中止。

工作台与节点文本生成经 `WorkbenchHost.ai.run`／`NodeAiHost.run` 调用宿主。浏览器端的 SSE 与节点工具循环在 `apps/desktop/web/src/lib/workbenchAi.ts`。TS 与 Rust 均核对宿主接口 v4，依赖旧 AI 全局的节点须改用 `useNode().ai.generate()` 并重建，见[节点脚手架说明](../packages/nodeScaffold/readme.md)。工作台工具的节点摘要包含 `serial`，支持用 `#4` 等画面编号精确查找；连线仍使用真实节点 ID 与端口方向。Coda 的工作台操作说明保留完整 JSON Schema（含 required）。

图片像素尺寸（如 `1024x1024`）已决定比例，节点只展示与当前尺寸相符的比例；服务端拒绝同时携带冲突尺寸和比例的请求。K 单位模型仍支持独立选比例。通用目录的图片默认比例与像素尺寸一致，明确的图片模型名称优先于视频或音乐计费分组，避免把图片模型送入视频接口。

音频转文本通过同一个服务端接口选择系统或 Whisper 引擎。在“设置 → 设备与工具 → 音频转写”可选择自动、系统、Whisper 并配置程序/模型路径。Windows/Linux 共用 whisper.cpp + 已配置 FFmpeg 的本地 CPU 后端，macOS 自动模式优先 `SpeechAnalyzer` / `SpeechTranscriber`，也可显式改选 Whisper。引擎和模型是单独准备的本地运行依赖，启动及构建不自动安装。程序/模型路径只允许本机配置；接力客户端只调用执行设备已配置的引擎。显式选择引擎后不静默切换到浏览器或付费服务，详见 `packages/asr/readme.md`。

macOS 系统助手随桌面包构建，构建机需提供 macOS 26+ Speech SDK；旧 macOS 仍可启动应用，并可配置 Whisper。系统语言模型在首次使用系统转写时安装。没有可用能力时入口禁用并说明原因，不录制麦克风替代音频文件。DuckDuckGo 上游限流以 429 标识，提示停止本轮重复检索及当前设置路径，不自动更换付费服务。

### 本地测试与桌面落地

测试、构建与安装一律按 [本地测试与桌面落地规则](../AGENTS.md#本地测试与桌面落地) 执行：默认在仓库外临时副本里 `bun run dev` 验证、结束即清理进程、钥匙串条目与副本；构建安装只在用户明确要求时执行，并须与发布版配置一致（三个线上 Origin、主更新源与官方更新公钥的取值见该节）。线上 SSO、网关与 Web 工作台均为生产服务。

### 跨平台开发与 Windows 验证

硬性约定见[开发规范](../AGENTS.md)中的“跨平台与桌面发布”。日常开发在 macOS 上进行，Windows、Linux、Android 和原生 iOS 与之共用 `dev` 一条主线：差异写进平台适配层，由 Windows 测试机验证，不靠分支同步。

改动涉及平台分支、`native/`、`installer/`、打包脚本或新依赖时，在 Windows 测试机检出同一提交，依次运行：

```powershell
bun install --frozen-lockfile
bun run typecheck
bun run build:desktop
```

构建时按[本地测试与桌面落地](#本地测试与桌面落地)设置三个 `CODA_DESKTOP_*_ORIGIN`。

需要验证安装包时再运行 `bun run package:desktop`。编译与打包通过不等于安装、启动和更新已验证；结果按实际情况报告。

根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义应用名与 bundle ID，`apps/desktop/shell/scripts/desktopConfig.ts` 汇总桌面构建配置。 沿用既有 Tauri 的 bundle ID `local.coda.desktop`、签名与安装位置。桌面更新只读写 `stable-<平台>-<架构>-tauri-*`（独立 App 为 `stable-<product>-<平台>-<架构>-tauri-*`）；Electrobun 用户需手动安装 Tauri 版。

### 原生 iOS 构建

原生工程位于 [apps/ios](../apps/ios/readme.md)。从仓库根目录运行，外置 Xcode 可用 `DEVELOPER_DIR` 指向其开发者目录。模拟器使用 Xcode 的本地签名，确保系统能识别应用的钥匙串身份。实际设备安装须使用合法的 Apple 签名和描述文件。

| 目标 | 入口与参数 |
| --- | --- |
| 本地产物 | `bun run build:ios` 或 `cargo run --locked -p coda-ios --bin iosRelease --`。缺省 `CODA_IOS_MODE=unsigned`，生成不可直接安装的真机应用 |
| 联合构建 | 在选择 `macArm64` 的 Coda Bot `selfBuild.ts` 命令中追加 `--ios` 或设置 `CODA_SELF_BUILD_IOS=1`。独立桌面产品不触发 iOS |
| 签名归档 | 设置 `CODA_IOS_MODE=archive`、`IOS_DEVELOPMENT_TEAM`，使用本机已有的证书和签名配置 |
| 本地导出 | 设置 `CODA_IOS_MODE=export` 并提供同一团队以及 `IOS_EXPORT_OPTIONS_PLIST`。仅接受本机导出，禁用上传符号和自动改版本 |

输出默认在 `build/ios/outputs/<version>/`。可通过 `CODA_IOS_BUILD_DIR` 选择独立的构建目录。已有同类产物不会覆盖。独立 Cargo 缓存可通过 `CARGO_TARGET_DIR` 指定，联合构建使用 `CODA_IOS_CARGO_TARGET_DIR`。

版本从根版本和统一的 `appVersion` 参数读取。完整版本写入 `codaVersion`，商店显示版本与构建号由它派生。设置中的本版更新从统一更新源读取当前版本说明。iOS 不进入桌面发布清单或上传任务。联合构建原有平台的发布行为仍遵守现有发布参数。

### 常用命令

以下命令在仓库根目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run map 文档保存` | 从操作名称查前后端入口与验证场景，更多用法见[功能地图](./featureMap.md)。 |
| `bun run map --tools`、`bun run map --routes /api/harness/acp` | 分别查插件注册位置和接口来源。清单包含可选能力，实际可用性取决于产品和运行环境。 |
| `bun run dev:web` | 单独启动桌面统一前端的 Web 开发服务。 |
| `bun run dev`、`bun run dev:server`、`bun run dev:desktop` | 启动 Vite 与源码运行的 Tauri 单 Rust 宿主。 |
| `bun run dev:webWorkbench` | 启动线上 Web 工作台的 Vite 开发服务，默认地址为 `http://localhost:5173`。 |
| `bun run dev:liteServer` | 启动线上 Web 工作台的 Lite Server，默认监听 `3000`。 |
| `bun run dev:plugins` | 构建节点、扩展、团队的开发产物。 |
| `bun run build`、`bun run build:desktop` | 组装当前平台的 Tauri 应用；macOS 同时生成 DMG。 |
| `bun run build:webWorkbench` | 构建线上 Web 工作台到 `build/webWorkbench/`。 |
| `bun run build:liteServer` | 构建线上 Web 工作台后端到 `build/liteServer/`。 |
| `bun run build:nodes` | 构建节点到 `build/nodes/`，不写入 `data/nodes/`。 |
| `bun run build:teams` | 构建团队到 `build/agents/`。 |
| `bun run package`、`bun run package:desktop` | 经桌面包 `scripts/release.ts --packageOnly` 生成当前平台安装包。 |
| `bun run version [阶段\|版本] [--tag]` | 查看或推进四阶段版本号（`dev` / `alpha` / `beta` / `rc` / `stable` / `patch` / `minor` / `major`），可选创建 Git 标签。 |
| `bun run release:desktop <版本号> --auto` | 生成当前平台安装包、完整更新包，并在存在上一版时生成 patch。 |
| `bun run typecheck` | 单独执行各工作区的类型检查。 |
| `bun run --cwd packages/i18n extract` | 手动抽取中文源文案和来源索引，不生成其他语言的译文。 |

构建与类型检查分别执行。注意：Linux 上 Bun 的 `--filter` 遇到含大写字母的工作区目录（如 `apps/desktop/updateServer`）会报 `ENOENT`（1.3.14 与 1.4.4 均可复现），所以 `build:nodes`、`build:ext`、`build:teams`、`typecheck` 等基于 `--filter` 的脚本目前只能在 macOS、Windows 上运行；Linux 容器内改用 `--cwd` 逐包执行，见 `apps/lite/Dockerfile`（Linux 桌面构建 `apps/desktop/shell/scripts/build.ts` 同理）；逐包时只构建有 `package.json` 的目录，已删除插件被 Git 忽略的残留（如 `node_modules`）检出后仍在，不跳过会向上落到根 `build` 脚本而失败。音频工作台前端采用标准 Vue 3 + Web Audio 实时试听，导出、变速变调与格式转换统一交由宿主 FFmpeg 执行，不再需要单独编译 WASM。日文歌词词典从源码的 `packages/music/assets/lyrics/` 加载；桌面宿主将 `CODA_LYRICS_ROOT` 指向随包的 `app/lyrics/`。词典加载失败可重试，依赖词典的处理需等资源就绪。

音频工具写回工作区前会校验文件签名，并使用 FFprobe 验证容器和音频流；FFmpeg/FFprobe 缺失时沿用安装引导，不自动安装或重试，工具不可用时不会写入结果。真实桌面 GUI 全流程仍需单独验收。新增或修改桌面原生路由按[开发者规则与架构白皮书](./developerWhitepaper.md)第 2.5 节在 `crates/codaRuntime/src/routes/mod.rs` 登记并同步 `packages/contracts/frontendApi.json`；`apps/lite/server` 路由变更后执行 `bun run --cwd apps/lite/server routes`。

### 多语言维护

语言字典与翻译运行时集中在 [`packages/i18n`](../packages/i18n/readme.md)。Web 的明确展示位置由 Vite 插件在编译时转换，业务源码可继续使用中文；动态文案使用 `t` / `msg` 标签模板。服务端使用请求语言上下文，避免并发请求之间串语言。

修改中文文案后，手动执行上面的 `extract` 命令，再补齐 `packages/i18n/src/locales/` 中各语言的同名键，保留占位符。开发启动和构建不会自动抽取，也不会自动生成译文。翻译仅用于显示，不改变用户数据、模型正文或业务判断值；内部模型协议、tools、nodes、节点脚手架子包及安装器不在翻译范围内。具体用法、语言回退规则和验证记录见[多语言维护说明](../packages/i18n/readme.md)。

桌面与 Android 的来源与工作区守卫统一在 `crates/codaRuntime/src/routes/guard.rs`（`guard::appRequest`、`guard::devicePolicy`）与 `routes/workspace.rs`（`resolveWorkspace`），页面请求须带 `x-coda-workspace: 1`；同源下载拦截见 `apps/desktop/web/src/lib/saveFile.ts`。

<details>
<summary><strong>运行线上 Web 工作台（SSO + Lite Server）</strong></summary>

线上 Web 工作台与本地桌面开发互不影响：`bun run dev`、`bun run dev:desktop` 和本地工作区文件仍按原方式运行，不需要任何对象存储。线上后端是 `apps/lite/server`，前端由 `apps/desktop/web` 的 Web 模式提供；不要再使用旧 `apps/lite/web`、`dev:cloudWeb` / `build:cloudWeb`，也不要把本地 `dev:server` 当作云端部署入口。

线上工作台必须有可用的 S3 兼容私有 Bucket，仓库不内置 MinIO，也不自动创建 Bucket、账号或凭据。主要目标是 Cloudflare R2：创建默认私有的 Bucket 和限定该 Bucket 的 `Object Read & Write` API Token，设置 Endpoint 为 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`、`CODA_S3_REGION=auto`，保持默认 path-style；R2 不需要 Bucket Policy。AWS 兼容服务才需要开启 Block Public Access 并配置只允许服务密钥的 Bucket Policy。应用不设置对象级 ACL，不会替未配置为私有的 Bucket 兜底。完整配置与官方链接见 [多用户后端](cloudRuntime.md#cloudflare-r2主要目标)。

`CODA_CLOUD_SECRET` 与 R2 无关但同样必需：它必须是固定的 64 位十六进制密钥，可用 `openssl rand -hex 32` 生成一次并安全保管；不要复用 R2 密钥，也不要写进仓库、镜像或日志。`CODA_CLOUD_ORIGIN`、`CODA_SSO_ORIGIN` 和 `CODA_WORKBENCH_CLIENT_SECRET` 也必须配置；网关使用独立域名时另设 `CODA_GATEWAY_ORIGIN`。`CODA_CLOUD_ORIGIN` 的取值按入口区分：开发模式填 `dev:webWorkbench` 的 Vite 实际地址（默认 `http://localhost:5173`），构建后由 Lite Server 提供网页时填其对外 Origin（本机默认 `http://127.0.0.1:3000`）。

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

自定义 `CODA_SERVER_PORT` 时，开发模式的 Lite Server 与 Vite 要使用相同值，以便代理到正确端口。完整部署还需 `build/nodes` 与 `build/ext`，Linux 按 `apps/lite/Dockerfile`（编排见 `apps/lite/compose.yaml`）逐包构建。Compose 显式使用项目名 `coda`；已有部署曾用 `-p` 时须沿用原项目名，以挂载原有 `codaData` 卷。`apps/lite/server` 始终初始化多用户工作台，不读取 `CODA_SERVER_MODE`；路由变更后在 `apps/lite/server` 执行 `bun run routes`。云端不初始化或监听本机 MCP 服务，也不提供本地工作区文件接口。

本服务仅通过当前已认证会话转发只读音乐辅助请求，不在本地配置上游站点密钥，说明见 [音乐辅助接口](cloudRuntime.md#音乐辅助接口)。

</details>

<details>
<summary><strong>桌面构建准备：Windows、macOS 与 Linux</strong></summary>

桌面构建目标为 Windows x64、macOS arm64、Linux x64。准备 Rust 工具链；Windows 使用 MSVC C++ 工具与 WebView2，macOS 系统音频助手需要 macOS 26 SDK，Linux 需要 GTK 与 WebKitGTK 4.1。在当前平台设置上文的桌面 Origin 后，从仓库根目录执行 `bun run build:desktop` 或 `bun run package`。

本机默认生成未做 Developer ID 签名与公证的测试包；其中 Tauri 本机打包（`package:tauri`，未设 `macCodesign`）会自动改用本机已有的 `Developer ID Application` 或 `Apple Development` 证书固定签名（不公证），重装后签名要求不变，钥匙串的“始终允许”继续有效；临时签名（ad-hoc）每次编译都会换 CDHash，钥匙串会对每条凭据重新要求输入登录密码，详见 `apps/desktop/shell/readme.md`。`releaseShared.ts` 的 `buildEnvironment()` 在 macOS 上默认按 `tauri.conf.json` 的 `minimumSystemVersion` 注入 `MACOSX_DEPLOYMENT_TARGET`（`13.0`），避免 `codaUpdate`、`tauri build`、`pack` 与 `packCli` 之间反复失效 Cargo 缓存；`build.ts` 并行构建原生 Swift 助手、内置插件与统一前端，`pack`（`crates/codaCore/src/bin/pack.rs`）并行执行完整包 zstd 压缩与上一版基线拉取验签。自部署发布链路（`selfBuild.ts`）在维护者环境设 `macCodesign=1` 并配置 Apple 签名凭据后签名并公证（见下文“macOS 签名与公证”），未设置时生成未公证包。对于自己构建且确认来源的测试应用，若被隔离属性拦截，可仅移除该应用的隔离属性，路径按实际位置调整：

```sh
xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"
```

类型检查单独执行 `bun run typecheck`。

</details>

<details>
<summary><strong>发布、更新与插件同步</strong></summary>

**四阶段版本流转与自动化管理**

根 `appVersion.ts` 默认使用根 `package.json` 的 `version`，通过 `bun run version` 自动管理四个研发阶段：

| 阶段 | 版本号格式 | 命令示例 | 发布与更新行为 |
| --- | --- | --- | --- |
| 开发版（Dev） | `0.Y.Z`（如 `0.1.0`、`0.1.1`）或 `X.Y.Z-dev.N` | `bun run version dev [--tag]` | 本机开发或内测构建，界面标识为“内测开发版”；`0.x.y` 迭代时 `bun run version dev` 直接递增末位（`0.1.0` → `0.1.1` → `0.1.2`）。发布时构建全平台、生成增量 `.patch`、签名更新清单与前端模块包，发布为 GitHub Pre-release（不设为正式版 `latest`）并推送到更新源。 |
| 内测 / 公测（Alpha / Beta） | `X.Y.Z-alpha.N`<br>`X.Y.Z-beta.N` | `bun run version alpha [--tag]`<br>`bun run version beta [--tag]` | 进入 Beta 即功能冻结；由自部署发布链路（`selfBuild.ts` → `publishRelease.ts`）构建全平台安装包与增量 `.patch`、签名更新清单，发布为 GitHub Pre-release 并推送到更新源。 |
| 候选版（RC） | `X.Y.Z-rc.N` | `bun run version rc --tag` | 候选定型版，自动设为 GitHub Pre-release（`make_latest: false`），生成增量 `.patch`、签名更新清单并推送到更新源。 |
| 正式版（Stable） | `X.Y.Z`（主版本号 `>= 1`） | `bun run version stable --tag` | 主版本号 `>= 1` 且无预发布后缀；由自部署发布链路自动基于上一版生成增量 `.patch`、签名更新清单，设为 `latest` Release，并推送到主更新源和 GitHub 备源。 |

开启下一版本周期时，可执行 `bun run version patch`、`bun run version minor` 或 `bun run version major`（`0.x.y` 周期默认直接递增无后缀的 `0.Y.Z` 开发版，进入 `1.0.0` 及以上默认进入 `-dev.1`，也可追加 `stable` 等阶段名如 `bun run version major stable`）。

**发布与更新链路**

Tauri 安装后更新自己时，Rust 安装助手由安装位置识别平台，核对来源、签名、版本及原始 tar，再于同卷准备新版。套用只交换 `.app`（macOS）或受管安装根下的 `app`（Windows、Linux）；不换 `data`、用户目录或 WebView 数据。Linux 系统软件包只给原格式手动覆盖。私有管道的 `ready` 并非换包授权：先响应 apply、停妥本机服务，再送 `commit`，收到 `armed` 并核对同一次批准才真正退出。若交接失败，取消并在原进程恢复原服务；无法确认后代退出时不重启第二份。只有新版首次可信主窗口的 `confirm ready` 成功后才清备份；新版早退或未确认时，先等待真正退出，再换回并启动旧版。Windows 使用同卷暂存备份，不提供断电自动恢复。

Tauri 沿用已有信任公钥与平面目录，只读写 `stable-<平台>-<架构>-tauri-update.json`、同前缀的签名、完整包与补丁。Rust 下载器逐项验 Ed25519 声明与本机身份，核对未压缩 tar 摘要、内部 version.json 及 sidecar。Tauri 完整包的压缩、未压缩大小均不得超过 1 GiB；差分只用同平台原始 tar，最多八跳，旧文件超过 384 MiB 或差分无法还原时改取同一已签目标的完整包。一般来源的重定向不得跨 origin，唯一例外是构建时明确列出的 GitHub `releases/latest/download` 备源交给 `https://release-assets.githubusercontent.com`。工作台不走 GitHub。这些原语不代表旧安装换装或正式发布已验收。

归档内 `version.json`、清单与布局 2 签名载荷共用 `layoutVersion`（缺省或 1 是旧版带 Bun 的 sidecar 布局，2 是单 Rust 宿主布局，显式 `null` 与其余值拒绝）决定必需文件。1 验非空的 `app/sidecar.js` 与更新助手；2 验真实宿主（macOS 为 `Contents/MacOS/coda-desktop`，其他平台为 `bin/launcher[.exe]`）、更新助手、`app/web/index.html`（macOS 另验 `Contents/Info.plist`），宿主与助手在 Unix 还须带可执行位，不能以空 JS 占位。内置策略编译进宿主可执行文件，不是独立文件，由 tar 摘要与平台签名覆盖。下载后的归档扫描（含差分重建后的完整 tar，并拒绝越界或非 Normal 路径与 Windows 大小写重复）与安装助手解包后的目录检查共用 `crates/codaCore/src/updateLayout.rs` 的同一份表，`signUpdate.ts`、`release.ts`、`smokeLaunch.ts` 经 `releaseShared.ts` 的 `layoutFiles` 对应（只验存在）。布局 2 签名载荷显式写入 `layoutVersion: 2`，跨布局在检查与安装期一律拦截且跳过跨布局差分补丁；发布切换到布局 2 时发布说明自动附上大版本破坏性更新、建议先卸载旧版再重装，以及 `pi` 切换至 `codacli` 内核与历史对话迁移（自动无损转换与「设置 → 关于 → 开发者选项 → 转换旧会话」一键批量转换）说明。现行打包脚本只产出布局 2（单 Rust 宿主，不含 Bun）。

不上传的发布预演：在本机执行 `selfBuild.ts <版本> <平台> --skipPublish`（或使用已保留的快照）后，执行 `bun apps/desktop/shell/scripts/publishRelease.ts <版本> <平台> --dryRun <尚不存在的本机目录>`。预演用一次性 Ed25519 密钥，或用 `--previewKey <隔离测试私钥文件>` 指定非官方测试密钥；不需要发布凭据，不连 GitHub、R2、工作台更新源或说明服务。`desktop/` 可供本机 `apps/desktop/updateServer` 的 `createApp()` 读取（含选用平台的 CLI 归档与 `cli-<CLI版本>.sig.json`），`release/` 包含选定安装包、CLI 归档及 `SHA256SUMS`，`npm/` 为待发布软件包目录，`publicKey.txt` 是隔离用的公钥。来源快照与其正式签名不变。预演不验证远端版本闸门、签名凭据或公开 Release，也不取代原生启动检查。旧快照搭配的工作台重新从目前工作树构建，不重现历史工作台字节；旧快照未带 CLI 归档时会略过 CLI 分发并打印警告（需强制要求时可加 `--requireCli`）。指定的预演私钥不能对应内置公钥或目前设置的发布公钥（含轮换中的公钥）。

GitHub 仓库本身不保存任何发布与签名密钥，GitHub Actions 仅保留 [PR checks](../.github/workflows/pr.yml)（校验开向 `main` 的 PR 必须来自本仓库 `dev` 分支）。PR 自动审查与多平台构建发布均由维护者在自有受控环境完成（编排配置经环境变量注入，不入公开仓库）：

1. **分支与审查**：日常开发推送到 `dev`，独立功能在立项分支 `plan/<主题>` 开发并分阶段以 merge commit 合入 `dev`（见 [`CONTRIBUTING.md`](../CONTRIBUTING.md#立项分支)）；PR 过来后由维护者自部署的只读审查服务拉取 diff 做自动代码审查并写回 PR 评论与状态（不执行 PR 中的任何代码）。
2. **确认合入 `main` 后构建发布**：`dev` → `main` PR 经审查并由代码所有者手动合入 `main`（仅限 merge commit）后，若 `package.json` 版本号尚无对应 `v*` 标签，自有编排服务优先使用已提前构建好的同内容产物（见下文「正式发布流程」），没有时自动检出干净的 `main` 提交，通过 [`selfBuild.ts`](../apps/desktop/shell/scripts/selfBuild.ts) 在各目标平台指定机器并行构建、签名并运行启动检查，默认跳过失败平台并自动将已通过启动检查的平台经 [`publishRelease.ts`](../apps/desktop/shell/scripts/publishRelease.ts) 发布（全部失败才中止，需强全量门禁时可传 `--strictAll`）。Android 与 macOS 在维护者本机同时构建（Android 用独立的 Cargo 目标目录 `build/mobile/cargoTarget` 与前端输出 `build/mobile/web`，编译并发取本机一半的核）。Android 目标能编译并打出 debug APK，但发布构建尚未在发布机上跑通，因此 `selfBuild.ts` 默认跳过 `androidArm64`（平台列表里写了也跳过），跑通后在发布环境设置 `CODA_SELF_BUILD_ANDROID=1` 再纳入。

所有正式发布均经 [`publishRelease.ts`](../apps/desktop/shell/scripts/publishRelease.ts)，规则如下：

1. **启动检查**：每个平台构建后先把应用真正启动一次（[`smokeLaunch.ts`](../apps/desktop/shell/scripts/smokeLaunch.ts)），使用临时数据目录并显式注入 `CODA_SMOKE_ISOLATED=1`（由桌面外壳在同时存在非空 `CODA_DATA_DIR` 时启用 `.smoke.<hash>` 隔离标识，跳过单实例锁插件、启动期 `staged` 自动换装检查，并隔离 WebView 存储），避免与构建机上正在运行的日常实例冲突；要求应用内版本号与发布版本一致、本机服务返回首页、5 秒后进程仍在。Linux 在干净容器里只按 deb 的依赖声明安装后用虚拟显示启动（[`linuxSmoke.sh`](../apps/desktop/shell/scripts/linuxSmoke.sh)），依赖声明漏掉的运行库会在这里失败；中文字体不影响启动，由 deb 的推荐依赖 `fonts-noto-cjk` 提供（启动检查不装推荐依赖，不覆盖这一项）。未通过启动检查的平台绝不发布；`selfBuild.ts` 默认仅跳过失败平台、照常发布已通过平台（加 `--strictAll` 时任一失败则整体中止）。
2. **不回退更新源**：构建前、清单上传前各读一次线上 `stable-<平台>-<架构>-tauri-update.json`，线上已是更高版本时停止（同版本允许重传）。用旧版本号或旧分支误跑时，客户端不会被退回旧版。
3. **草稿先行**：先建草稿 Release 并上传安装包、CLI 归档与 `SHA256SUMS`，R2 按“安装包、完整包、补丁、工作台/Harness/Science 模块包与 CLI 归档 → 签名（含 `cli-<CLI版本>.sig.json`） → 清单”上传完成后才公开；上传失败只留下草稿。工作台包（`workbench-<版本>.js`、`.css`、`.sig.json`）、Harness 包（`harness-<版本>.js`、`.css`、`.sig.json`）与 Science 包（`science-<版本>.js`、`.css`、`.sig.json`）均与平台无关且跟随主版本号，由 `packWorkbench.ts` / `packHarness.ts` / `packScience.ts`（共用 `packModule.ts`）构建并用同一把更新密钥签名，线上已有同版本签名时跳过；`selfBuild.ts` 要发布（或传入 `--skipPublish --prebuildModules`）时会在各平台构建的同时把这三个模块包与远端助手（`packHarnessAgent.ts`，默认写入独立 `target/harnessAgent` 目录，避免与并行桌面构建争抢 Cargo 锁）提前打进发布暂存目录 `build/desktop/publish/<版本>/`（每个模块先清空旧目录，成功后记下所用提交 `prebuiltCommit.txt`），`publishRelease.ts` 核对是本次提交打的、签名对得上本次私钥、版本与每个文件的大小和 SHA-256 后直接复用，不符或缺失时照旧现场构建；桌面客户端按自己的版本号下载（应用内更新下载安装包时会顺带预取新版本的模块包，重启后不必再下载），所以每个发布版本都必须经 `publishRelease.ts` 上传这些模块包（详见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)、[`packages/harness/readme.md`](../packages/harness/readme.md) 与 [`packages/science/readme.md`](../packages/science/readme.md)）。
4. **latest 只给最高版本**：「全平台」指桌面三端（Windows、macOS、Linux）都在本次发布中，Android 另行构建与补发、不计入。主仓库只有全平台正式版（主版本号 `>= 1` 且无预发布后缀）才设 latest，且仓库里不能已有更高的已发布正式版；公开后再核对一次，latest 必须落在最高的全平台正式版上（两次发布同时进行时会各自判断成最新）。重跑的旧版本晚发布也不会抢走 latest。GitHub 备源同理，但预发布版（含 `0.x.y` dev 版）也参与，因为客户端经 `releases/latest/download` 读取。
5. **SHA256SUMS**：Release 附带一份 `SHA256SUMS`，覆盖本次所有安装包与桌面 CLI 归档，可用 `shasum -a 256 -c SHA256SUMS`（Linux 为 `sha256sum -c`）核对下载。
6. **中英文发布说明**：先按提交类型整理出 Features / Bug Fixes，再交给 DeepSeek 一次写出英文与简体中文，正文为英文、`<!-- lang:zh -->` 标记后为中文，格式仍是 `## <版本>` + `### Features` / `### Bug Fixes`，并在各语言部分尾部附上本次链入的 `codacli` 版本与短提交号，无 emoji。DeepSeek 失败（未配置、余额不足、返回无法解析）时**照常发布**，正文退回提交标题并带 `<!-- notes:pending -->` 标记，同时在仓库唯一一个标题为“发布说明未生成中英文版本”的 issue 中留言写明原因；恢复后在维护者环境运行 `bun apps/desktop/shell/scripts/releaseNotes.ts retry` 补写（只改带待补标记的发布；手写说明时删掉该标记即不再被改动）。发布含桌面平台时，同一份说明（去掉手动重装提示与其他标记，保留 `<!-- lang:zh -->` 分段）另存为各平台共用的 `coda-<版本>-notes.md`（独立 App 为 `coda-<product>-<版本>-notes.md`），先于清单上传到 R2 主源，供桌面“更新已准备完成”弹窗按界面语言取英文或中文段（GitHub 备源不带说明，经备源检查成功时不显示说明；读不到时弹窗同样不显示说明）；之后补写只改 GitHub Release，不回写这份文件。

**Harness CLI 形态分发与 npm 包（`packCli.ts` / `cliRelease.ts`）**

`coda` 终端程序作为 **Coda Harness** 的 CLI 形态随桌面发布链路统一构建（Android 不含 CLI），版本号沿用 `crates/codaKernel/Cargo.toml` 与根 `Cargo.lock` 中锁定的 `codacli` SemVer 版本：

- **本机与各平台构建**：[`packCli.ts`](../apps/desktop/shell/scripts/packCli.ts) 的 `build` 子命令按 `Cargo.lock` 锁定的精确 40 位提交（优先复用本机 Cargo git 缓存，支持 `--offline` / `CARGO_NET_OFFLINE=true`）以 `cargo build --locked --release --bin coda --features standalone` 编译终端二进制并验证 `--version`（编译前先查主更新源：线上 `cli-<CLI版本>.sig.json` 经受信更新密钥验签、记录的内核提交与本次一致时，下载该平台归档并核对归档与二进制的 SHA-256、平台代码签名和 `--version` 后直接复用，省掉一次完整的内核编译；任一项不符或取不到即原生构建，`--noReuse` 强制原生构建），打包为 `coda-cli-<CLI版本>-macos-arm64.tar.gz`、`coda-cli-<CLI版本>-win-x64.zip`、`coda-cli-<CLI版本>-linux-x64.tar.gz`；在 `selfBuild.ts` 中随三大桌面平台同步产出（macOS 在 `release:desktop` 后与 `smokeLaunch.ts` 并行执行；Windows 配置签名证书时对 `coda.exe` 做 Authenticode 签名）。
- **单一信任根签名**：`publishRelease.ts` 调用 `packCli.ts pack` 使用同一把 Ed25519 私钥签名生成 `cli-<CLI版本>.sig.json`（payload 固定 `kind: "cli"`，包含 `version`、`commit`、`codaBotVersion` 及各平台的归档与二进制 `{ file, sha256, size }`，与桌面更新及 `workbench` 签名严格隔离）。部分平台发布或补发平台时，脚本会读取并验签线上同版本同提交的 `cli-<CLI版本>.sig.json`，合并未重构建平台的签名条目。
- **npm 包目录与首次发布**：`packCli.ts pack` 同时在 `<staging>/npm/` 生成主包 `@codabot/cli`（含轻量跨平台启动器 `bin/coda.mjs` 与 `optionalDependencies`）及三个平台包 `@codabot/cli-darwin-arm64`、`@codabot/cli-win32-x64`、`@codabot/cli-linux-x64`（内含与发布归档字节完全一致的 `bin/coda[.exe]`，可用 `CODA_CLI_NPM_SCOPE` / `CODA_CLI_NPM_NAME` 覆盖包名）。`publishRelease.ts` **绝不自动执行 `npm publish`**；首次或后续发布到 npm 须经用户明确同意后，在三平台产物齐全且验证通过的前提下显式执行（先发三个平台子包再发主包，或对 `packCli.ts pack` 传入 `--publishNpm`）：

```sh
# 1. 本地预演验证（不访问 GitHub/R2/npm）
bun apps/desktop/shell/scripts/publishRelease.ts <版本> <平台,...> --dryRun /tmp/codaPreview

# 2. 确认三平台归档齐全并取得用户同意后发布 npm 包
CODA_UPDATE_SIGNING_KEY="$(cat ~/codaUpdateSigning.pem)" \
  bun apps/desktop/shell/scripts/packCli.ts pack --outDir build/desktop/publish/<版本>/cli --npmDir build/desktop/publish/<版本>/npm --publishNpm \
  build/desktop/releases/macArm64/<版本> build/desktop/releases/windowsX64/<版本> build/desktop/releases/linuxX64/<版本>
```

**正式发布流程（`dev` → `main` → 自部署构建检查与发布）**

由 [`shipRelease.ts`](../apps/desktop/shell/scripts/shipRelease.ts)（`bun run release:ship`）串起来，中断后重跑同一命令会接着走：

1. **准备**：在干净的 `dev` 上运行 `bun run release:ship <版本号>`。它推进版本并推送 `dev`，开启 `dev` → `main` 的 PR，再在 PR 评论 `/release-build <完整提交>` 请求提前构建。上次合入 `main` 以来有他人的提交或推送时先列出并停下，看过后加 `--othersReviewed` 才继续：构建会在带签名证书与发布密钥的机器上运行这些代码，放行等于信任它。
2. **提前构建**：维护者自部署的编排服务只认仓库管理员发出且未被编辑的指令，推送到 `dev` 不会触发。三端并行构建并跑启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`），与审查同时进行，进度写在该提交的 `coda-ci/candidate` 状态；此时不公开任何内容，更新签名私钥与上传凭据也不传给构建进程（只防误用，不是隔离）。审查后有新提交时重跑第 1 步，按新提交重新构建。
3. **合并**：审查通过并经维护者确认后，运行 `bun run release:ship <版本号> --merge`，以 merge commit 合入 `main`；提前构建未全部通过时拒绝合并，`--allowPartial` 可放行。也可以在 PR 上手动合并。
4. **发布**：编排服务发现 `main` 上的新版本（尚无对应 `v*` 标签）后，若提前构建的提交与 `main` 文件树完全一致且已并入，就直接用现成产物运行 `publishRelease.ts`，`v*` 标签指向这个提交；否则现场构建 `main`。已就绪的平台先发布，其余完成后自动追加到同一个 Release，说明沿用首次发布的内容。进度写在合并提交的 `coda-ci/release` 状态，命令最后核对附件与更新清单。未递增版本号的合并不发布。
5. **重试**：非编译错误会自动重试一次；仍失败时运行 `bun run release:ship <版本号> --retry <平台|publish>`。

`v*` 标签受规则集保护，禁止删除和改指向，仅允许仓库管理员创建。

**发版前检查：本机加密记录的结构兼容**

桌面账号 SSO 凭据与离线供应商 API Key 存在 OS 钥匙串，数据目录只在 `data/account/vaultState<hash>.json`、`data/offlineProviders/vaultState.json` 保存非机密 metadata 与 opaque handle。旧版（Electrobun 与独立 Server）加密在 `data/account/state*.json`、`data/offlineProviders/state.json` 的记录由 `crates/codaCore/src/desktopAccount/migration.rs` 与 `crates/codaCore/src/offlineProviders.rs` 一次性迁入钥匙串（迁移前备份为 `.preVaultBackup.*`；离线供应商旧 `state.json` / `key` 保留至用户明确同意清理；桌面账号在首次刷新令牌轮换、登出或覆盖登录后，以原 `account/key` 把旧活动 `state<hash>.json` 重置为合法加密的 `{"version":1}`，防止降回旧版重放已失效令牌）。更新不会替换数据目录，新版直接读旧版写下的记录。上次发版到本次发版之间，若改动了下面任一项，发版前必须处理：

- `crates/codaCore/src/desktopAccount*` 与 `offlineProviders.rs`（Android 同一 Rust 实现，凭据经 `crates/codaMobile` `androidVault` 密封）中 `vaultState` 的持久化结构。
- `clientId`、受众名、所需 scope、租户标识等写进记录的常量。

两处的 `vaultStateVersion` 目前都是 `1`，读到版本不符的记录一律报错且不改动文件（账号为 `VAULT_STATE_INCOMPATIBLE`；离线供应商来自更新版本时为 `VAULT_STATE_VERSION_UNSUPPORTED`，其余为 `VAULT_STATE_INVALID`），没有自动的版本转换链。改动结构时须递增版本并在同一处补上“旧版本 → 新版本”的转换（只新增可选字段则不需要），发版说明里写明是否需要重新登录。

**一次构建全部或部分平台**

需要只发部分平台时，可在维护者环境执行 `bun --env-file <发布环境文件> apps/desktop/shell/scripts/selfBuild.ts <版本号> <平台,...>`（`windowsX64`、`macArm64`、`linuxX64`、`androidArm64` 中的一个或多个，英文逗号分隔；`androidArm64` 须同时设置 `CODA_SELF_BUILD_ANDROID=1`）。

**远端构建作业**：Windows 与 Linux 在构建机上以后台作业构建（[`remoteJob.ts`](../apps/desktop/shell/scripts/remoteJob.ts)）。发起发布的机器只上传代码包与构建脚本，之后每 15 秒用短连接查一次进度与增量日志，构建完按产物清单取回：

- 发起机断网、休眠或被中断都不影响远端构建；连不上时默认最多等 30 分钟（`CODA_SELF_BUILD_OFFLINE_MINUTES`）再判失败，远端照常构建。远端脚本自身报错（例如构建机上已有作业在跑）以及认证、主机密钥错误不重试，直接失败。
- 作业按“产品-版本-提交”命名，重跑同一命令时接上同名作业：仍在跑就继续等，已成功就直接取回产物，不重新构建。远端构建脚本写着环境变量（更新源、公钥、签名指纹）与构建方式；它与这次生成的不一致时不接上：仍在跑就报错，已成功就重新构建。
- 上传与取回都用 sftp 断点续传，逐个文件核对大小与 SHA-256。取回先放在 `build/desktop/selfBuildIncoming/`，全部核对后才出现在发布目录，中断后重跑接着取。
- 远端前置检查（bun 版本、剩余空间、Windows 签名证书）写在构建脚本开头，失败即作业失败。每台构建机同一时间只跑一个作业。作业目录（`<CODA_SELF_BUILD_WINDOWS_HOME>\codaSelfBuild\`、`<CODA_SELF_BUILD_LINUX_REPO>.jobs/`）保留完整日志，一周后由新作业清理。
- Windows 作业经计划任务 `CodaSelfBuild` 在构建账号的桌面会话里以正常优先级运行，因为启动检查要创建 WebView2 窗口；构建进程本身不显示窗口，避免被误关。构建机须保持该账号登录（断开远程桌面即可，不要注销）。Linux 作业经 `setsid` 脱离 SSH 会话。
- Linux 构建容器以构建机账号的 UID 运行（可用非 root 的 docker 组账号；工作树、`target` 与产物都归该账号），并限制内存 14 GB（`coda-runtime` 单个 rustc 可超过 8 GB；构建机需至少 16 GB 内存），构建机没有 Swap 时也不会因编译把整机内存吃光、误杀其他服务。Rust 工具链、Cargo 缓存与 `node_modules` 在具名卷 `coda-linux-rustup`、`coda-linux-cargo`、`coda-linux-nm`，启动检查下载的 deb 与软件源索引在 `coda-linux-smoke-apt`、`coda-linux-smoke-lists`，跨发布保留。
- 桌面外壳的编译与前端暂存同时进行（`packageTauri.ts`：`tauri.conf.json` 不读前端产物），Windows 的 `coda-forward` 与主程序同一次 cargo 调用编译；`coda_desktop_lib` 只声明 `rlib`，下游可流水线并行；Linux 的 deb、rpm、flatpak 同时打包（总时长约等于最慢的 flatpak）。

**各平台与多产品更新互不影响**：同一主源目录里，Coda Bot 每个平台读写自己前缀的文件（`stable-win-x64-tauri-*`、`stable-macos-arm64-tauri-*` 等），独立桌面 App（`CODA_APP_PRODUCT=work|harness|science`）则各自读写带产品段的独立前缀（`stable-<product>-win-x64-tauri-*`、`stable-<product>-macos-arm64-tauri-*` 等），补丁也只基于同产品同平台上一次发布的清单生成，且独立 App 的更新包因 `AppTarget` 校验绑定 `identifier` 而无法跨 App 安装。独立 App 发布使用 `<product>-v<版本号>` 标签，不上传 Coda Bot 专属的按需模块包与 CLI 归档，也不覆盖 Coda Bot 的 GitHub `latest`。只发 Windows 时，Mac 用户的清单、签名和补丁链都不会变动，反之亦然。版本号全仓唯一且递增，建议每个版本号只发布一次：例如 `0.0.2-dev.1` 只发 Windows，`0.0.2-dev.2` 只发 Mac，`0.0.2-dev.3` 再发 Windows（Windows 补丁基于 `dev.1`，跳过的版本不影响补丁链）。发布脚本允许在**同一提交**上用同一版本号补发另一个平台，但会覆盖该 Release 的说明且不设为 latest，因此不作为常规做法；标签已指向其他提交时直接中止。

只发部分平台（桌面三端不齐）时：GitHub Release 只附带所选平台的安装包，不设为 latest（正式版也一样）；发布说明从所选平台中最早的上一次发布算起；GitHub 备源不更新（备源经 `releases/latest/download` 只能指向一个发布）；只发 Android 时没有桌面更新清单，跳过签名与主源清单切换。

各平台发布产物：

| 平台 | GitHub Release 安装包与 CLI | R2 主更新源自动更新文件 |
| --- | --- | --- |
| Windows x64 | `coda-<版本号>-Setup.exe`、`coda-cli-<CLI版本>-win-x64.zip` | `stable-win-x64-tauri-*`、`coda-cli-<CLI版本>-win-x64.zip` |
| macOS Apple Silicon | `macos-arm64-CodaBot.dmg`、`coda-cli-<CLI版本>-macos-arm64.tar.gz` | `stable-macos-arm64-tauri-*`、`coda-cli-<CLI版本>-macos-arm64.tar.gz` |
| Linux x64 | `coda-<版本号>-linux-x64.deb`、`.rpm`、`.flatpak`（三种格式必须齐全）、`coda-cli-<CLI版本>-linux-x64.tar.gz`（均加入 `SHA256SUMS`） | `stable-linux-x64-tauri-*`（三种格式共用）、`coda-cli-<CLI版本>-linux-x64.tar.gz` |
| Android ARM64 | `coda-<版本号>-android-arm64.apk` | — |
| 跨平台签名包 | — | `workbench-<版本号>.{js,css,sig.json}`、`harness-<版本号>.{js,css,sig.json}`、`science-<版本号>.{js,css,sig.json}`、`cli-<CLI版本>.sig.json` |

首次切换官网 Worker 前，需先发布三个桌面平台各自的 Tauri 清单与安装包。尚缺新清单的平台不会出现在官网的下载列表中。

各平台包含完整更新包 `.tar.zst`、更新清单 `*-update.json`、更新签名 `*-update.sig.json`，以及**主更新源上一版 → 当前版本**的 `<平台前缀>-<旧 hash>.patch`。首次发布找不到该平台清单（HTTP 404）时只生成安装包和完整更新包；其他网络错误、无效清单或缺失 patch 会中止构建。版本号必须高于更新源中的上一版。

**更新源与签名**

Rust 核心 `crates/codaCore/src/update.rs` 提供 `verifyRelease` 与通用 `ModuleSpec::verify` / `verifyModule`，使用 `apps/desktop/shell/updateKeys.json` 的官方公钥。前者与本机平台、架构、渠道与版本比对，再由 `verifyTar` 验未压缩 tar；后者由各模块业务规格（如 `coda_work::workbenchSpec`、`coda_harness::harnessSpec`）提供 `kind` 与 `expectedHostVersion`，要求相同版本与宿主接口，两个文件均通过 `verifyFiles` 才能启用。这是验证原语，不会自行下载或启动安装器。

更新源是平铺的静态文件目录，客户端按 `stable-<平台>-<架构>-tauri-update.json` 及其引用的文件名读取。为了能从任意源或镜像下载，只有签名声明 `*-update.sig.json` 决定装什么：它记录应用标识、渠道、平台、架构、版本、构建 hash 和未压缩 tar 的 SHA-256（完整包解压与补丁链得到同一个 tar），由 Ed25519 私钥签名。客户端检查更新时，先由 SDK 读取清单，再用构建时写入的公钥验签并逐项核对清单；下载完成后、重启安装前都核对待安装 tar 的 SHA-256，不一致时丢弃该包。验签或核对失败都不会安装。

构建时通过以下环境变量写入客户端，未设置的源在客户端不可用：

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

命令只新建私钥文件（权限 600）并打印公钥。私钥仅保存在维护者本机的发布环境文件（权限 600，不入库、不存 GitHub）并离线备份；公钥写入构建环境变量 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`（与 `updateKeys.json` 对齐）。私钥泄露时，先在公钥列表中加入新公钥并发布一版，再用新私钥签名、移除旧公钥；已安装的旧客户端只认构建时的公钥，丢失全部私钥后只能通过完整安装包升级。签名只在 `publishRelease.ts` 中执行，私钥不传到远端构建机；签名脚本会确认私钥对应的公钥在 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 中。

**Windows 代码签名**

Windows 安装包与程序另用 Authenticode 签名，和上面的更新签名互不相关：自动更新只认 Ed25519 更新签名，加签或更换证书都不影响已安装客户端的更新。

- **证书**：当前是自签证书 `CN=codabot, O=codacode`（RSA 4096，有效期至 2036-11-10）。Windows 不信任自签证书：UAC 与 SmartScreen 仍显示“未知发布者”，codabot 只出现在文件属性的“数字签名”页，并提示证书链不受信任。
- **签名范围**：沿用 Tauri 安装包与更新树的代码签名流程，签名材料由构建环境提供。
- **未配置时**：本地测试构建照常生成未签名包；正式发布含 `windowsX64` 时必须配置签名凭据，缺失即在开工前报错。
- **构建机证书**：签名证书事先在 Windows 构建机上导入证书库，只导入一次，私钥不可导出。本机发布环境只写证书指纹 `CODA_WINDOWS_SIGNING_THUMBPRINT`，`selfBuild.ts` 不再向构建机传证书与口令。远端构建脚本开工前检查证书库里有该指纹且带私钥的证书，没有就失败。`windowsSigning.ts` 按指纹在当前用户与本机两处证书库里找证书；未配置指纹时，仍可用 `CODA_WINDOWS_SIGNING_PFX` / `CODA_WINDOWS_SIGNING_PFX_BASE64` 加 `CODA_WINDOWS_SIGNING_PASSWORD` 临时导入签名，供本地手动构建使用。导入方法见下方 PFX 格式之后。
- **PFX 格式**：须为 Windows 兼容格式（3DES 加密、SHA1 校验并注明 CSP）。OpenSSL 3 起默认导出的 AES 格式在 Windows PowerShell 中导入后找不到密钥提供程序，签名会失败。可由现有 PFX 转换，证书与私钥不变：

```sh
umask 077
openssl pkcs12 -in old.pfx -noenc -out pair.pem   # pair.pem 含明文私钥，转换后立即删除
openssl pkcs12 -export -in pair.pem -name codabot -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 \
  -CSP "Microsoft Enhanced RSA and AES Cryptographic Provider" -out ~/codaWindowsSigning.pfx
rm pair.pem
```

导入构建机证书库：以构建账号在管理员 PowerShell 中运行。不加 `-Exportable` 时私钥不可导出；输出里的 `Thumbprint` 就是 `CODA_WINDOWS_SIGNING_THUMBPRINT`。导入后删除构建机上的 PFX 副本。

```powershell
$password = Read-Host -AsSecureString 'PFX 口令'
Import-PfxCertificate -FilePath .\codaWindowsSigning.pfx -CertStoreLocation Cert:\LocalMachine\My -Password $password
Remove-Item .\codaWindowsSigning.pfx
```

- **私钥落点**：按指纹签名时私钥常驻构建机证书库且不可导出，换证书时在证书管理器里删除旧证书。用 PFX 签名时，私钥临时导入计算机密钥库，签完即删除该密钥容器；若签名进程被强制中断，可在 `C:\ProgramData\Microsoft\Crypto\RSA\MachineKeys` 按修改时间核对清理残留。
- **换正规证书**：OV、EV 证书的私钥只能放在硬件令牌或云端签名服务中，届时把 `windowsSigning.ts` 换成对应的签名工具，并加时间戳服务器。

**推送到更新源与环境变量**

GitHub 仓库与 Actions 不保存任何发布密钥，所有发布凭据与远端构建机地址一律留在维护者本机的发布环境文件（权限 600，不入库）中。`publishRelease.ts` 在签名后推送到主源与可选备源；任一必需配置缺失会在创建 Release 前中止：

| 名称 | 类型 | 内容 |
| --- | --- | --- |
| `CODA_UPDATE_SIGNING_KEY` / `CODA_UPDATE_SIGNING_KEY_FILE` | 机密 | Ed25519 私钥 PEM 或私钥文件路径。 |
| `CODA_UPDATE_S3_ENDPOINT` | 环境变量 | 主源对象存储的 S3 接口，R2 为 `https://<账户 ID>.r2.cloudflarestorage.com`。 |
| `CODA_UPDATE_S3_TARGET` | 环境变量 | `s3://<桶>/<目录>`，公开访问地址须与 `CODA_DESKTOP_UPDATE_URL` 对应。 |
| `CODA_UPDATE_S3_ACCESS_KEY_ID`、`CODA_UPDATE_S3_SECRET_ACCESS_KEY` | 机密 | 仅限该桶写入的 API 令牌。 |
| `CODA_UPDATE_GITHUB_REPOSITORY` | 环境变量，可选 | 公开发布仓库 `owner/name`，须至少有一个提交；未设置时跳过备源并给出警告。 |
| `CODA_UPDATE_GITHUB_TOKEN` | 机密，可选 | 对备源仓库有 Contents 写权限的细粒度令牌。 |
| `DEEPSEEK_API_KEY` | 机密，可选 | 写中英文发布说明；未设置时按“说明写不成”处理，照常发布并留 issue 提醒。可用 `DEEPSEEK_MODEL` 改模型（默认 `deepseek-flash`）。 |

主源使用独立的公开桶并绑定自定义域（`dl.codabot.app`），不复用 Web 工作台的私有桶；桶名与部署核验记录见维护者私有运维文档。写入令牌须在 **R2 → 管理 API 令牌** 中创建（对象读写、仅限该桶），Wrangler 的 OAuth 登录无权创建 API 令牌。发布脚本先上传安装包、完整包和补丁，再上传签名，最后上传清单。主源按版本保留策略维护：每个平台/轨道仅保留最近 5 个版本的安装包、更新说明、模块包、CLI 归档与差分补丁（版本号按 SemVer 数值比较，补丁按服务端上传时间排序）；更新清单、签名、清单引用的完整归档与版本及未带版本号的固定安装包始终保留，不设置按天过期的对象删除生命周期规则（仅保留未完成分片上传 7 天自动中止规则）；落后超过 5 个版本的客户端在差分补丁缺失时会自动回退下载同一已签目标的完整包，不影响升级。Rust 更新客户端（`crates/codaCore/src/download.rs`）除补丁外的请求都附带时间戳参数 `transaction`（补丁按旧 hash 命名，请求不带参数），CDN 默认按查询参数区分缓存，这些请求会回源；不要配置忽略查询参数的缓存规则，否则固定文件名的完整包可能取到旧版本。即使取到旧文件，安装前的 tar SHA-256 核对也会拦下。GitHub 备源先创建草稿上传全部文件，再公开；仓库里没有更高版本时才设为 latest；`latest` 只带最新一跳补丁，落后多个版本的客户端会改下完整包。只发部分平台的版本不同步备源，此时备源停在上一次全平台版本，客户端“自动选择”仍优先读主源。网盘分享链接需要登录、会过期且限速，不作为自动更新源，只适合放安装包供人工下载。

**macOS 签名与公证（可选）**

正式发布时在维护者本机发布环境文件中设置以下变量（由 `selfBuild.ts` 传给 Mac 构建，不存放在 GitHub）：

| 环境变量 | 内容 |
| --- | --- |
| `macCodesign` | 设为 `1` 时走正式签名与公证；下列任一项缺失即中止构建，不回退为未签名或未公证包。 |
| `APPLE_SIGNING_IDENTITY` | Mac 构建机钥匙串中的 **Developer ID Application** 签名身份。 |
| `APPLE_API_KEY` | App Store Connect 团队 API 密钥的 Key ID。 |
| `APPLE_API_ISSUER` | 该团队 API 密钥的 Issuer ID，不是 Team ID。 |
| `APPLE_API_KEY_PATH` | 对应 API 密钥的 `.p8` 私钥文件路径。 |

旧发布环境中的 `ELECTROBUN_DEVELOPER_ID`、`ELECTROBUN_APPLEAPIKEY`、`ELECTROBUN_APPLEAPIISSUER`、`ELECTROBUN_APPLEAPIKEYPATH` 仍作为上述变量的回退读取。

正式模式下，`packageTauri.ts` 先用该身份（Hardened Runtime 与时间戳）签署包内原生辅助程序（`codaUpdate`、`audioTranscriber`、`systemAudioTap`、`systemOcr` 及 `.node` / `.dylib`），再由 Tauri 签名并公证 `.app`，最终 DMG 另经 `notarytool` 提交公证、附加并验证票据；构建会清掉 `APPLE_ID` 等 Apple ID 变量，只走 API 密钥公证。Key ID、Issuer ID 与 P8 必须对应同一把有权限的密钥，更换签名证书不要求同时更换仍有效的公证密钥。P8、证书与密码均不得提交到公开仓库或上传为构建产物。未设 `macCodesign=1` 时按上文“桌面构建准备”做本机固定签名，不公证。

请保持 GitHub Rulesets `protect-main`、`protect-dev`、`protect-plan`（立项分支 `plan/*`，禁止强推、允许合入后删除）与 `v*` 标签保护开启并限制仓库写权限；自部署构建会执行所选提交的代码，本机构建默认不启用签名公证，公证通过后仍建议在实际 Mac 上核对下载、安装、启动及升级，参见 [Apple 安全打开应用说明](https://support.apple.com/en-us/102445)。

**Android 发布签名：首次配置**

Android 的 `release` 构建（`androidRelease=1` 与 `selfBuild.ts` 发布的 `androidArm64`）强制使用私有发布密钥，禁止回退到仓库内的调试密钥 `apps/desktop/mobile/native/defaultSigning.keystore`。首次配置时使用 JDK `keytool` 生成私有发布密钥：

```sh
keytool -genkeypair -v \
  -keystore ~/codaAndroidRelease.jks \
  -storetype PKCS12 \
  -keyalg RSA -keysize 4096 -validity 10000 \
  -alias coda \
  -dname "CN=CodaBot Release, O=CodaBot, C=CN"
chmod 600 ~/codaAndroidRelease.jks
```

生成后必须将 `~/codaAndroidRelease.jks` 与口令离线安全备份，严禁提交到仓库或写入日志（丢失后已安装用户将无法直接覆盖升级），并把下列变量写入维护者本机发布环境文件（不入库）：

| 环境变量 | 内容 |
| --- | --- |
| `CODA_ANDROID_KEYSTORE_BASE64` | 私有发布 Keystore 文件的 Base64 编码（macOS 可执行 `base64 -i ~/codaAndroidRelease.jks \| pbcopy` 复制到剪贴板）。 |
| `CODA_ANDROID_KEYSTORE_PASSWORD` | Keystore 密码。 |
| `CODA_ANDROID_KEY_ALIAS` | 密钥别名（如 `coda`）。 |
| `CODA_ANDROID_KEY_PASSWORD` | 密钥密码（PKCS12 格式与 `CODA_ANDROID_KEYSTORE_PASSWORD` 相同）。 |

本机手动执行 `androidRelease=1 bun run --cwd apps/desktop/mobile build` 时，在凭据环境中导出同名环境变量（Keystore 可直接设文件路径 `CODA_ANDROID_KEYSTORE`，或设 `CODA_ANDROID_KEYSTORE_BASE64`；写进环境文件时用绝对路径，`bun --env-file` 不展开 `~`）。构建结束时通过 `apksigner verify --verbose --print-certs` 打印发布证书 SHA-256 指纹，若检测到仍为仓库默认调试密钥则立即报错失败。此前装过仓库默认密钥签名旧测试包的设备，首次升级到私有发布密钥签名的版本时须先卸载旧包再安装新包。

**本机打包与独立更新服务**

独立更新服务与业务 Server 分开运行，默认地址为 `http://127.0.0.1:8091`。其配置、部署与发布规则见 [更新服务说明](../apps/desktop/updateServer/readme.md)。

```sh
bun run start:updateServer

# 以 macOS arm64 为例；自动判断是否已有上一版
bun run release:desktop 2.0.0 --auto
CODA_UPDATE_SIGNING_KEY="$(cat ~/codaUpdateSigning.pem)" bun run sign:update build/desktop/releases/macArm64/2.0.0
bun run publish:update build/desktop/releases/macArm64/2.0.0

# 服务器保留上一版时，构建、签名并发布下一版本
bun run release:desktop 2.0.1
CODA_UPDATE_SIGNING_KEY="$(cat ~/codaUpdateSigning.pem)" bun run sign:update build/desktop/releases/macArm64/2.0.1
bun run publish:update build/desktop/releases/macArm64/2.0.1
```

本机联调时，构建前把 `CODA_DESKTOP_UPDATE_URL` 设为本机更新服务地址，并用测试密钥的公钥设置 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`；`publish:update` 要求目录内有签名文件。

快照按平台与版本存放，例如 `build/desktop/releases/macArm64/2.0.1`。所有 release 模式都会生成安装包；`--auto` 自动判断基线，不带选项要求已有上一版，`--initial` 跳过基线检查且不生成 patch。同一平台、架构和版本不能重复生成快照。普通 `build:desktop`、`package:desktop` 不访问更新服务器。

应用版本在关于页、更新说明和更新状态中标注为“内测开发版”；版本号和更新渠道仍用于构建识别及更新检查。桌面端启动就绪后静默检查一次更新，并在运行期间每 30 分钟及唤醒聚焦、网络恢复时按节流静默复查；检查到可应用内更新的新版后在后台静默下载并校验（失败不提示，等下一轮复查再试），后端检查失败时保留已下载就绪待重启包及静默模式下的既有版本信息，避免断网冲掉就绪状态，同时允许跨版本继续拉取更新的远端发布。下载中（点击下载更新或后台自动下载进行中）更新弹窗底部主按钮切换为下载进度条（`codaUpdate` 通过 HTTP `Content-Length` 上报总字节，未知总量或解压校验阶段展示不定进度）；弹窗头部左上角提供手动刷新按钮，用户从左下角更新入口或「设置 → 关于」主动打开更新面板时也会主动向远端查询一次最新版（下载或安装进行中时改为展示实时进度）。下载就绪后，用户回到主页（Coda Bot 为 `/coda` 且后台没有工作台，独立 App 为自身主路由）、窗口可见且没有 Coda 在回复时，自动弹出一次“更新已准备完成”（同一构建每次运行只弹一次），展示该版本的更新说明，并说明对话记录、工程和设置会原样保留、暂不重启时完全退出后再次打开通常会自动完成更新；可选“稍后”或“重启并更新”，Coda 正在回复时暂不能重启（重启会停止进行中的回复）。暂不重启就完全退出的，下次启动时外壳在单实例确立后、原生服务启动前，经更新助手 `staged` 离线找出已下载、验签有效且版本高于本机的最高构建，再以 `launch` 直接交接换装，由新版确认就绪（失败照旧回滚到原版本）；每个构建只在启动时自动尝试一次（助手在更新缓存写入 `tauri-<hash>.launch` 标记；页面发起的更新换装或新版确认失败回滚时同样写入），之后改由页面提示，同版本重建与经 `coda://` 链接打开的那次启动不自动换装。macOS 换装期间保持启动字标，Windows、Linux 暂无进度提示。用户也可在“设置 → 关于”查看更新提示（有新版本时仅提示「有新版本」，不锁定为「更新已就绪」），手动点击打开弹窗主动拉取远端最新版、下载并重启应用。关于页的交流群为 QQ 交流群，行内附带群号 `1131025199` 的加群超链接，“展示二维码”弹层使用 `apps/desktop/web/src/assets/qqCommunity.png` 原图按比例完整显示。Windows 更新交换程序目录，保留 `data/` 和 `WebView2/`；卸载时也默认保留这些数据，选择“同时删除用户数据”才会一并清理。Linux 系统包使用原格式手动覆盖。历史 Linux 验证仅覆盖当时 DEB 的启动检查，RPM 安装与 Flatpak 沙箱运行仍待实测。DEB/RPM 数据保留在 `~/.local/share/coda-bot/data`，Flatpak 使用自己的 `XDG_DATA_HOME`。

内置节点与扩展按构建 hash 同步：升级或降级后首次启动会替换同名内置插件；Windows 同版本重装也会触发同步。普通重启不重复覆盖。技能按首次初始化规则处理，保留已有文件；第三方插件和用户素材不随内置节点、扩展的同步被覆盖。旧专用 `providers` 目录只按不可逆迁移清理，不再初始化。

</details>

### 项目结构

```text
apps/
  desktop/
    web/               Vue 3 前端，桌面、Android、设备互联与线上 Web 共用
    shell/             Tauri Rust 桌面外壳、构建与发布脚本
    mobile/            Android 客户端
    updateServer/      独立更新文件服务器
  ios/                 Swift / UIKit 客户端与 coda-ios 静态库，复用根 Cargo workspace
  lite/
    server/            线上 Web 工作台后端（OIDC BFF）
  relay/               跨端接力中继服务（Cloudflare Worker）
  site/                官网 Worker
  workspace/           用户自建协作空间模板（Cloudflare Worker，D1 / R2）
  news/                科技/AI 资讯聚合（Cloudflare Worker，D1 + Cron）
  feedback/            问题反馈收集（Cloudflare Worker）
  telemetry/           匿名使用统计（Cloudflare Worker）
crates/                客户端原生 Rust 核心模块（见 crates/readme.md）
packages/              共享包、插件、脚手架与 Bot 本体（见 packages/readme.md）
docs/                  开发文档与白皮书
build/                 构建产物
.tauriDev/             桌面开发数据目录（可用 CODA_DEV_ROOT 切换），不提交到仓库
```
---

# Contributing · 贡献指南

欢迎参与 Coda Bot。无论是反馈问题、改进文档、开发插件，还是修复代码，都可以帮助创作者更顺畅地完成作品。

参与讨论和协作前，请阅读 [社区行为准则](./CODE_OF_CONDUCT.md)。项目介绍和使用方法见 [README](./README.md)，完整开发说明见 [开发与扩展指南](./docs/development.md)，代码修改以 [开发规范](./AGENTS.md) 为准。

## 从哪里开始

- **报告问题**：在 [GitHub Issues](https://github.com/ZASENJC/codabot/issues) 搜索已有记录，再补充信息或提交新问题。
- **提出建议**：说明创作场景、遇到的限制和期望结果；较大的功能或架构调整建议先讨论范围与影响。
- **改进文档**：修正错误、补全步骤，或提供能够复现的操作说明。
- **开发扩展**：参考 [节点脚手架](./packages/nodeScaffold/readme.md)、[工具脚手架](./packages/toolScaffold/readme.md) 和现有实现。
- **贡献代码**：选择一个明确的问题，提交范围集中的 Pull Request（PR）。

不必等到能修改代码才参与。清晰的复现步骤、经过脱敏的截图和实际使用反馈同样有价值。

## 提交 Issue

一个 Issue 尽量只描述一个问题，标题直接说明出错位置或期望行为。请提供：

1. Coda Bot 版本；从源码运行时附上相关提交或分支信息。
2. 操作系统、处理器架构，以及桌面端或浏览器运行方式。
3. 从初始状态开始的最短复现步骤，注明是否每次都出现。
4. 期望结果与实际结果，必要时附截图或短视频。
5. 与问题有关的错误日志，保留错误上下文并删除无关内容。
6. 涉及插件或模型时，注明插件版本、提供方与模型名称。

请先删去 API Key、访问令牌、账号信息和个人路径。不要上传完整 `data/`、真实用户配置、私有工作区或未经授权的素材；需要示例时，使用最小的脱敏内容。

涉及安全漏洞或不宜公开的敏感信息时，按 [安全策略](./SECURITY.md) 私下报告，避免在公开 Issue 中披露可被利用的细节。

## 准备开发环境

本仓库使用 Bun Workspaces，Web 前端、云端服务端与桌面端（单 Rust 宿主）在同一个仓库中开发，无需另行克隆前端仓库。

- 安装 Git 和根目录 `package.json` 中指定的 **Bun 1.4.4**，使用 `bun --version` 确认版本。
- 使用 Bun 安装依赖、运行脚本，不混用 npm、Yarn 或 pnpm 的安装流程。
- 除特别说明外，下面的命令都在仓库根目录执行。桌面端另有平台要求，见下方说明。

需要提交 PR 时，可以先 Fork 仓库，再克隆自己的 Fork；下面演示从项目仓库开始：

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install
```

### 桌面开发

首次开发或修改插件后，执行 `bun run dev:plugins`。从仓库根目录执行 `bun run dev` 打开 Tauri 窗口。`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`：单 Rust 宿主从源码 `cargo run` 启动（不再携带 Bun sidecar），Vite 提供前端热更新。

安装 Rust 工具链与平台依赖。Windows x64 需要 MSVC C++ 工具与 WebView2；macOS arm64 需要 Xcode 工具；Linux x64 需要 GTK 与 WebKitGTK 4.1。插件中的音频 WASM 需要 `wasm32-unknown-unknown` 和 wasm-bindgen-cli 0.2.105。账号服务与发布包的 Origin 配置见[开发指南](./docs/development.md)。

线上 Web 工作台单独使用 `bun run dev:webWorkbench` 与 `bun run dev:liteServer`。更新服务按需使用 `bun run dev:updateServer`。

## 定位代码与开发扩展

| 改动范围 | 主要入口 |
| --- | --- |
| 页面、画布、设置与前端状态 | `apps/desktop/web/src/`、`packages/workbench/` |
| 客户端原生路由、Agent 回合、插件宿主与 MCP | `crates/codaRuntime/`、`crates/codaCore/`、`crates/codaHost/`、`crates/codaPluginHost/`、`crates/codaKernel/` |
| 桌面外壳、窗口、安装与更新 | `apps/desktop/shell/` |
| Android 客户端壳与原生桥接 | `apps/desktop/mobile/`、`crates/codaMobile/`、`crates/codaRuntime/src/mobile/` |
| 画布节点 | `packages/nodes/`、[节点脚手架](./packages/nodeScaffold/readme.md) |
| 文档页文件扩展 | `packages/ext/`、[扩展脚手架](./packages/extScaffold/readme.md) |
| 团队 | `packages/teams/`、[团队脚手架](./packages/teamScaffold/readme.md) |
| 内置原生工具与交互组件 | `crates/codaRuntime/src/builtinTools/`、`apps/desktop/web/src/components/builtinTools/` |
| 自定义工具插件（v2） | [工具脚手架](./packages/toolScaffold/readme.md) |
| 内部站点模型协议与技能 | `packages/providers/src/`、`packages/skills/` |

修改画布节点、文档扩展或团队插件时，编辑 `packages/` 中的源码，再运行 `bun run dev:plugins`。开发窗口读取 `build/` 下的构建产物（节点与扩展取自 `build/{nodes,ext}/`）。该命令不清理旧产物，改名或删除插件后需检查开发目录中的残留文件。

`bun run build:nodes`、`build:ext`、`build:teams` 只构建到 `build/`，不同步到 `data/`；前两者会先清空对应子目录。不要把生产构建当作开发插件同步。Rust 模块边界、契约重生成、插件清单规则与宿主登记见 [开发者规则与架构白皮书](./docs/developerWhitepaper.md)。

## 数据与工作区边界

- 开发数据默认保存在当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 整体切换。内置节点、扩展与团队产物取自 `build/{nodes,ext,agents}/`，技能从源码加载；自定义第三方 v2 工具插件位于 `data/toolsV2/`。
- 前端工作区文件操作统一复用 `apps/desktop/web/src/lib/workspaceFiles.ts` 默认导出的 `useWorkspaceFiles`，不要重复封装 Axios 或拼接文件接口。文件 `path`、`target` 使用工作区内相对路径，目录参数使用绝对路径。
- 防抖、保存队列或跨 `await` 的多步操作先获取目录字符串快照，再使用固定目录实例，避免切换项目后写错目录。`readJson<T>` 不校验业务结构，调用方仍须检查文件标记与内容。
- 全局设置继续使用设置接口（`apps/desktop/web/src/stores/settings.ts`），不重复创建配置实例；未经需求不要把完整覆盖保存改成部分合并。项目列表由 Pinia 持久化，移除列表项不等于删除工作区文件。写入失败必须向调用方反馈，不能吞掉异常后返回成功。

## 保持修改集中

开始前先按 [文档地图](./docs/docMap.md) 阅读 [AGENTS.md](./AGENTS.md) 与目标目录 `readme.md`：命名、Vue 组件、模块边界与文件操作的硬性约定都以 `AGENTS.md` 为准；完成修改后必须在同一次提交中同步更新相关文档并清理过期描述。贡献时额外注意：

- 一次 PR 解决一个明确问题，避免夹带无关重构、格式化或依赖升级；修复共享逻辑中的根因，优先复用已有工具、Store 和依赖。
- 只实现已经讨论清楚的范围，不擅自添加占位内容或扩展功能；有意的简化用 `ACT:` 注释写清上限与升级方向。
- 修改模型提供方时，以实际接口文档和请求、响应为依据；涉及持久化、工作区文件或插件安装时，保留现有的数据边界与失败处理。
- 不提交密钥、个人配置、运行数据、工作区素材或无关构建产物。

## 验证你的改动

根据改动选择已有命令和必要的手动验证，环境准备、类型检查和构建分别执行，不隐式绑定到其他命令。

### 按改动选择命令

以下命令均从仓库根目录执行：

| 命令 | 适用情况 |
| --- | --- |
| `cargo check --workspace --locked` | 检查全部客户端 Rust crate 与 Tauri 宿主类型与编译。 |
| `bun run --cwd apps/desktop/web typecheck` | 检查 Web 的 TypeScript 与 Vue 类型。 |
| `bun run typecheck` | 完成对应环境准备后，检查各工作区类型；适合共享接口或跨包改动。 |
| `bun run --cwd apps/desktop/web build` | 验证 Web 构建，输出到 `build/web/`。 |
| `bun run build`、`bun run build:desktop` | 组装当前平台的 Tauri 应用，macOS 同时生成 DMG。 |
| `bun run package`、`bun run package:desktop` | 通过 `scripts/release.ts --packageOnly` 生成当前平台安装包。 |

仅改文档时，检查内容、命令、链接和 Markdown 展示即可。代码改动按受影响范围进行类型检查、构建或实际操作验证，不要求每次都执行全部命令。

**仓库禁止编写或新增任何测试文件，包括以其他名称或后缀替代的测试文件；默认不新增测试框架或自动检查入口。** 请遵循已有开发规范，通过必要的命令和手动步骤验证改动。

记录真实的检查结果和未验证部分：类型检查与构建通过，不代表真实模型调用、媒体生成、桌面安装、升级或数据持久化已经验证。遇到未改动文件中的已有错误时，注明位置及其对本次验证的影响。

## 提交 Pull Request

`main` 为默认主分支与权威发布分支，`dev` 为日常开发分支。请基于 `dev` 创建自己的工作分支，并将 PR 的目标分支设为 **`dev`**（开向 `main` 的 PR 仅用于维护者将 `dev` 合入发布）。推送前检查 diff，确认没有混入本机数据和无关文件。

PR 标题直接说明解决的问题，正文建议包含：

- **问题与关联**：原有行为、影响的使用场景，以及相关 Issue。
- **改动结果**：用户会看到什么变化，涉及哪些范围。
- **验证方式**：实际执行的命令、复现步骤和结果；界面改动附上必要截图。
- **验证边界**：未运行的环境、未调用的模型服务，以及尚未验证的安装或升级行为。
- **兼容性影响**：需要用户迁移配置或调整现有流程时，说明具体影响。

根据评审意见继续更新同一个 PR。讨论中有不明确的地方，可以补充背景或解释取舍；提交 PR 不代表改动一定会被合并。

### 立项分支

规模较大、需要先规划再交给协作者开发的独立功能，使用立项分支 `plan/<主题>`（主题用小驼峰，如 `plan/remoteDesktop`）。一个立项分支只承载一个功能，从立项到全部合入的流程如下：

1. **立项**：基于最新 `dev` 建立 `plan/<主题>`，开一个目标为 `dev` 的 **Draft PR** 跟踪全程。设计文档（含 `docs/docMap.md`、`docs/readme.md` 的索引条目）与占位骨架代码分开提交，设计提交在前，不要把两者放进同一个提交。
2. **设计先进 `dev`**：维护者确认设计后，把分支上的设计提交 merge 进 `dev`，并在 `docs/docMap.md` 条目中标注“规划中”，让在 `dev` 上开发的人和代理都能看到这项规划，避免改到同一模块或契约。占位骨架代码只留在立项分支，等实现完成后随实现一起合入。
3. **开发与同步**：协作者在立项分支上开发，每次开工前（至少每周）把最新 `dev` merge 进来，合并提交标题用 `merge(<主题>): …`。立项分支受仓库规则集保护，禁止强推（允许删除），因此不要 rebase 已推送的提交，同步一律用 merge。没有仓库写权限的贡献者，请 Fork 后把 PR 开向对应的立项分支。
4. **分阶段合入**：按立项文档划分的阶段逐段合入 `dev`，不要等全部完成后一次性合并；尚未完成验收的功能入口用预览开关隐藏。每段合入前先同步最新 `dev`，在 PR 中按上文写明验证方式与验证边界，由维护者在自有环境验证（涉及平台差异时含 Windows 验证）后，以 **merge commit** 合入（不要 squash，以保留各提交供发布说明按标题归类）。
5. **收尾**：全部阶段合入后删除立项分支，并把 `docs/docMap.md` 中的状态更新为实际进度。立项分支上不要推进版本号，版本号只在 `dev` 上推进。

## 许可与素材

Coda Bot 采用 [MIT 许可证](./LICENSE)。提交代码、文档、图片、字体或其他素材前，请确认你有权将其用于本项目，并保留需要保留的版权与许可证声明。

第三方依赖和素材遵循各自的许可。请勿提交来源不明、未经授权或含有个人敏感信息的内容。

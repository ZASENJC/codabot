# Coda Bot

全平台的个人 Agent，也是 Coda 产品系列的主体。在桌面、手机和浏览器里与 Coda 对话；产品系列里的其他产品作为模块装进 Coda Bot，在同一个应用里使用。

## 产品系列

| 产品 | 定位 | 现状 |
| --- | --- | --- |
| **Coda Bot** | 全平台个人 Agent，本仓库的主应用。本体 Coda 在自己的工作区里直接回答问题、动手做事；遇到消耗算力、改动全局技能或素材库、操作浏览器等重要操作时，先弹出授权卡，由你确认后才执行。 | 桌面、Android 与线上 Web（Coda Cloud 与跨端接力入口） |
| **Coda for Work** | 工作台画布、工作管理与团队协作空间（Workspace）。用画布节点串起文本、图片、视频和音频生成，并在协作空间提供 TODO 便签、在线文档、运维知识库与对外调研表。 | 仅桌面：以模块提供（`/work`、`/workbench`、`/workspace`），在「设置 → 模块」下载、关闭或删除，已退出线上 Web（已上线生产）；协作空间离线本地与本地 `wrangler dev` 闭环已完成本地实测（真实公网 Cloudflare 账号一键部署待实测验收）；独立桌面 App 待单独立项开发（共用构建档与 `coda-work` 底座已就绪） |
| **Coda Harness** | 面向专业开发者的编程 Agent，同时照顾 vibe coding 用户；另有终端 CLI 形态 | 已独立拆包（`@coda/harness`），可在「设置 → 模块」下载、关闭或删除，并已移除 DSH 兼容；CLI 分发与 `@codabot/cli` 包构建已接入统一发布链路（首次发布 npm 暂缓）；独立桌面 App 待单独立项开发（共用构建档与 `coda-harness` 底座已就绪） |
| **Coda for Science** | 面向科研工作者：异构多模型圆桌讨论、本地知识库、文献入库与论文独立工作区 | 已完成立项设计（S0）与首期 MVP（S1）：`@coda/science` 模块包、`coda-science` 可选原生后端、9 工具/MCP 审查闭环与 macOS arm64 独立桌面 App 本机共存验证已落地；线上付费多模态模型生成与 Windows/Linux 独立安装包编译验收待推进（三平台独立 App 对外发布归属 S3） |

除 Coda Bot 外，各产品只做桌面版，既可以作为模块装进 Coda Bot，也将提供独立桌面 App。在 Coda Bot 里，Coda 与已装模块之间来回切换，不会中断另一边正在进行的工作。所有产品共用自研 Agent 内核 codacli。产品划分、安装形态与路线见 [`docs/productFamily.md`](./docs/productFamily.md)。

## 主要特点

- **工程在你自己的设备上**：工程文件夹始终留在本机，云端不保存工程副本。线上 Web 仅保留 Coda Cloud 轻量会话与跨端接力入口，用对象存储短暂保存 Coda Cloud 生成结果（24 小时后清理）。
- **跨设备接力**：在线上 Web（含手机浏览器）选择你的电脑，即可操作电脑上的工程与工作台。接力默认关闭，按电脑单独开启；同一工程同一时刻只在一个客户端编辑，换端时需确认接管。局域网内也可在设置里开启「设备互联」，用二维码连接另一台设备。
- **灵活的模型来源**：在线模型统一经模型网关调用，按积分计费；桌面端还可在离线模式下使用自己配置的供应商，配置只保存在本机。
- **独立的账号体系**：支持 Coda 账号（使用积分，可在线充值）和合作站点账号登录。不同账号体系的积分与数据互相独立，不合并、不迁移。
- **个人使用为主**：协作目前限于同一账号跨设备，多人协作另行立项；也不是作品发布平台。

## 获取与平台

从官网 [codabot.app](https://codabot.app/#download) 下载（始终指向更新源里的最新版本），或在 [Releases](../../releases) 页面获取：

- **Windows**：64 位安装包。
- **Mac**：仅 M 系列芯片（Apple Silicon）。
- **Linux**：64 位 deb 安装包。
- **Android**：ARM64，Android 8 及以上，详见 [Android 说明](./apps/desktop/mobile/readme.md)。
- **线上 Web**：使用浏览器访问，登录后使用 Coda Cloud 轻量会话或通过跨端接力连接已登录的桌面电脑。

目前主要在 macOS（Apple Silicon）上开发和验证；Windows、Linux、Android 与正式签名安装包尚未完成验收，真实付费生成和未列出的平台同样不视为已通过。

## 开发

需要 Git、Rust 和 Bun 1.4.4（与根目录 `package.json` 的 `packageManager` 一致）：

```sh
bun install --frozen-lockfile
bun run dev:plugins   # 首次或修改插件后执行
bun run dev           # 打开 Tauri 开发窗口，Vite 提供热更新
```

`dev:server` 和 `dev:desktop` 与 `dev` 使用同一入口，从源码启动单个 Rust 宿主（客户端桌面与 Android 均不再打包或运行 Bun；Bun 仅用于构建脚本与云端服务端）。类型检查用 `bun run typecheck`。`bun run build` 与 `bun run build:desktop` 组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。`bun run package` 与 `bun run package:desktop` 经桌面包的 `scripts/release.ts --packageOnly` 生成本机安装包。旧 Electrobun 用户请手动安装 Tauri 版。

- [文档目录](./docs/readme.md)：架构、身份与计费、Bot 本体、各应用与包的说明。
- [开发者规则与架构白皮书](./docs/developerWhitepaper.md)：客户端 Rust 宿主模块、跨语言契约与插件体系唯一技术规范。
- [开发与扩展指南](./docs/development.md)：源码运行、插件扩展、桌面打包和更新发布。
- [开发规范](./AGENTS.md)与[贡献指南](./CONTRIBUTING.md)。

## 许可证

[MIT](./LICENSE)。第三方依赖和素材遵循各自许可与版权声明。

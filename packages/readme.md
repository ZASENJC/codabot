# 共享包与插件生态主目录（`packages`）

多端客户端调用入口与数据结构从 [contracts](./contracts/readme.md) 导出，像素等待状态来自 [tokens](./tokens/readme.md)。Vue 与 [原生 iOS](../apps/ios/readme.md) 分别呈现同一执行宿主的能力。

本目录存放前后端共享契约、领域与基础设施库、Bot 纯策略核心、Work 工作台独立前端包，以及五类可扩展能力（工具、节点、文件扩展、团队、技能）的脚手架与内置实现。全仓硬性约束见 [`AGENTS.md`](../AGENTS.md)，插件与跨语言契约规范唯一以 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md) 为准。

## 包分类索引

| 分区 | 子目录与说明文档 |
| --- | --- |
| **契约与基础层** | [`contracts`](./contracts/readme.md)（前后端共享类型与 C1–C4 契约源）、[`file`](./file/readme.md)（TS 唯一文件读写原语）、[`serverKit`](./serverKit/readme.md)（Bun 后端路由生成、校验与响应）、[`identity`](./identity/readme.md)（通用会话、浏览器客户端与 OIDC 工具） |
| **Bot、内核契约与宿主接口** | [`bot`](./bot/readme.md)（宿主无关人设、`workPrompt`、`operationSpecs` 与 `reviewToolCall` 权限策略，构建期内嵌进 Rust）、[`host`](./host/readme.md)（C1 v2 插件唯一宿主调用声明 `@coda/host`）、[`agentKernel`](./agentKernel/readme.md)（C3 v2 内核类型声明） |
| **插件脚手架与内置集合** | 工具（自定义 v2）：[`toolScaffold`](./toolScaffold/readme.md)（内置工具已全量原生化，现有 18 个内置工具组在 `crates/codaRuntime/src/builtinTools/`，原 `packages/tools` 已退役）<br>节点：[`nodeScaffold`](./nodeScaffold/readme.md) · [`nodeShared`](./nodeShared/readme.md) · [`nodes`](./nodes/readme.md)（9 个内置画布节点）<br>文档扩展：[`extScaffold`](./extScaffold/readme.md) · [`ext`](./ext/readme.md)（9 个内置扩展，含 `ext-pdf`/`ext-word`/`ext-excel`/`ext-ppt`）<br>团队与技能：[`teamScaffold`](./teamScaffold/readme.md) · [`teams`](./teams/readme.md) · [`skills`](./skills/readme.md) |
| **媒体、音频与模型兼容** | [`media`](./media/readme.md)（生成编排与轮询）、[`providers`](./providers/readme.md)（模型协议与视频/音频兼容层）、[`music`](./music/readme.md) · [`musicServer`](./musicServer/readme.md)、[`ffmpeg`](./ffmpeg/readme.md)、[`asr`](./asr/readme.md) |
| **界面模块与多语言** | [`tokens`](./tokens/readme.md)（v3.0「辉光」设计语义 Token 单一真值包 `@coda/tokens`）、[`docEditors`](./docEditors/readme.md)（通用原生文档引擎共享前端包 `@coda/doc-editors`，仅桌面，线上 Web 严格不打包）、[`workbench`](./workbench/readme.md)（Work 工作台独立前端包）、[`harness`](./harness/readme.md)（Coda Harness 独立前端包）、[`science`](./science/readme.md)（Coda for Science 三栏科研工作区独立前端包）、[`news`](./news/readme.md)（Coda News 双形态科技资讯伴侣独立前端包）、[`i18n`](./i18n/readme.md)（多语言字典与抽取）、[`modelIcons`](./modelIcons/readme.md)（模型厂商图标组件） |

## 模块边界摘要

- **只走公开导出**：跨包一律按 `package.json` 的 `exports` 导入包名，严禁穿透引用 `../<pkg>/src/*`，严禁从 `packages/*` 反向导入 `apps/*`。
- **唯一文件原语**：TS 侧读写磁盘统一经 `@coda/file`（及 `@coda/file/bun`），其他子包不得直接调用 `node:fs`、`Bun.file` 或 `Bun.write`。
- **新增或改动插件**：必须阅读 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md) 第 4–6 章，补齐 7 章节子包 `readme.md` 与双端宿主登记，并在修改后实时更新对应文档。

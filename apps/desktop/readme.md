# 客户端应用组（`apps/desktop`）

本目录汇总桌面端、全端共用前端、Android 移动端与本地更新服务。总纲约束见 [`AGENTS.md`](../../AGENTS.md)，客户端 Rust 与插件规范见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

| 子目录 | 包名 | 职责与当前边界 | 说明文档 |
| --- | --- | --- | --- |
| `shell/` | `@coda/desktop`（`coda-desktop`） | Tauri 2 桌面外壳与单 Rust 宿主组合根、平台构建打包与更新发布脚本 | [shell/readme.md](./shell/readme.md) |
| `web/` | `@coda/web` | 桌面、Android、设备互联与线上 Web 共用的 Vue 3 前端（Work 工作台经 `@coda/workbench` 按需加载） | [web/readme.md](./web/readme.md) |
| `mobile/` | `@coda/mobile` | Android ARM64 客户端（Kotlin 前台服务 + 本机 Bun） | [mobile/readme.md](./mobile/readme.md) |
| `server/` | `@coda/server` | Bun + Express 后端，**桌面端已停用，当前仅保留给 Android 运行**（待 N1-H/N5-C 迁入 Rust 后移除；`src/utils/mcp/operationSpecs.ts` 仍为桌面编译期输入） | [server/readme.md](./server/readme.md) |
| `updateServer/` | `@coda/update-server` | 本机隔离验证更新链路用的独立静态更新服务器 | [updateServer/readme.md](./updateServer/readme.md) |

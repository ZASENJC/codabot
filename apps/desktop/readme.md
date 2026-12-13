# 客户端应用组（`apps/desktop`）

原生 iOS 客户端在同级 [apps/ios](../ios/readme.md)。这里维护电脑上的接力宿主、设备审批界面、共用 Vue 前端和统一构建入口。

本目录汇总桌面端、全端共用前端、Android 移动端与本地更新服务。总纲约束见 [`AGENTS.md`](../../AGENTS.md)，客户端 Rust 与插件规范见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

| 子目录 | 包名 | 职责与当前边界 | 说明文档 |
| --- | --- | --- | --- |
| `shell/` | `@coda/desktop`（`coda-desktop`） | Tauri 2 桌面外壳与单 Rust 宿主组合根、平台构建打包与更新发布脚本 | [shell/readme.md](./shell/readme.md) |
| `web/` | `@coda/web` | 桌面、Android、设备互联与线上 Web 共用的 Vue 3 前端（Work、Harness、Science 前端包按需下载加载，News 在桌面内置打包） | [web/readme.md](./web/readme.md) |
| `mobile/` | `@coda/mobile` | Android ARM64 客户端（Kotlin 前台服务 + 进程内单 Rust 宿主，Android Keystore AES-256-GCM 凭据密封） | [mobile/readme.md](./mobile/readme.md) |
| `updateServer/` | `@coda/updateServer` | 本机隔离验证更新链路用的独立静态更新服务器 | [updateServer/readme.md](./updateServer/readme.md) |

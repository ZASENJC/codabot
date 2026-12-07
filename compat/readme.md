# 实验平台兼容目录（`compat`）

本目录存放主线四平台（Windows、macOS、Linux、Android）之外的独立实验平台兼容构建工程，不向主线业务包注入平台分支。

| 子目录 | 目标平台 | 当前状态与说明 |
| --- | --- | --- |
| [`ohos/`](./ohos/readme.md) | OpenHarmony / HarmonyOS NEXT（ARM64 HAP） | 当前无法打包（2026-12-07）：旧构建依赖的 Bun 客户端后端已退役，待改为对接 `crates/codaMobile` / `crates/codaRuntime` |

# 实验平台兼容目录（`compat`）

本目录存放主线四平台（Windows、macOS、Linux、Android）之外的独立实验平台兼容构建工程，不向主线业务包注入平台分支。

| 子目录 | 目标平台 | 当前状态与说明 |
| --- | --- | --- |
| [`ohos/`](./ohos/readme.md) | OpenHarmony / HarmonyOS NEXT（ARM64 HAP） | 原设计复用已退役的 `apps/desktop/mobile/src/server.ts` 与嵌入式 Node 共享库运行；去 Bun 后当前无法打包，待对接 `crates/codaMobile` / `codaRuntime` |

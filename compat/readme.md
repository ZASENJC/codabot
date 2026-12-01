# 实验平台兼容目录（`compat`）

本目录存放主线四平台（Windows、macOS、Linux、Android）之外的独立实验平台兼容构建工程，不向主线业务包注入平台分支。

| 子目录 | 目标平台 | 当前状态与说明 |
| --- | --- | --- |
| [`ohos/`](./ohos/readme.md) | OpenHarmony / HarmonyOS NEXT（ARM64 HAP） | 复用 `apps/desktop/mobile/src/server.ts` 与嵌入式 Node 共享库运行；去 pi 后部分构建期传递依赖（`@babel/*`、`semver`、`mime-types`、`which`、`node-fetch`）待补齐显式声明并在 DevEco 验证（详见 [`docs/bunFreeHandoff.md` 第 6 节](../docs/bunFreeHandoff.md)） |

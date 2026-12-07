# Coda Bot OHOS

> **当前状态（2026-12-07）**：无法打包。本目录的构建脚本仍引用已随客户端去 Bun 删除的 `apps/desktop/mobile/src/server.ts`、`apps/desktop/server`、`packages/mcp` 与 `@earendil-works/pi-*`，需改为对接原生 Rust 宿主（`crates/codaMobile` / `crates/codaRuntime`）后才能恢复；旧脚本的归档或移除按 [`docs/nativeToolsAndRustBuildDesign.md`](../../docs/nativeToolsAndRustBuildDesign.md) R5 处理。重新接入前不要按旧流程构建或发布。

独立的 OpenHarmony / HarmonyOS NEXT（ARM64 HAP）实验兼容构建，不向主线业务包注入平台分支。原设计由 ArkTS UIAbility / ArkWeb 加载应用内服务在随机 localhost 端口提供的页面，服务经 C++ 桥嵌入 Node 共享库运行（该运行时路线随 `server.ts` 退役一并失效）。

## 目录内容

| 路径 | 内容 |
| --- | --- |
| `prepare.ts`、`build.ts`、`nodeBuildPlugin.ts` | 旧 Node 共享库运行时的下载校验、服务打包与 Hvigor 工程生成（当前失效） |
| `bootstrap.ts`、`runtime.ts`、`browserCompatibility.ts` | Node 运行时引导、Bun 接口在 OHOS 上的替代实现与 ArkWeb 页面能力补齐 |
| `native/` | ArkTS 入口（`ets/`）与 C++ 原生桥（`nodeHost.cpp`、`runtime.cpp`、`imageNative.cpp`） |

`package.json` 保留 `setup`、`build`、`typecheck` 脚本；`build` 的入口与依赖解析指向已删除的模块，当前必然失败。

## 重新接入时沿用的约束

- 签名证书、密码与 profile 不提交；命令行签名配置放在被忽略的 `build/ohos/signingConfig.json`，经 `ohosSigningConfig` 环境变量传入。
- 沿用移动端随机端口、一次性启动令牌与 HttpOnly Cookie 鉴权；原生桥只接受本机同源请求，外部网页在系统浏览器打开。
- 程序资源与用户数据分开存放，覆盖安装不覆盖设置和工作区。
- 外部 CLI、FFmpeg 与 MCP stdio 受手机应用执行权限限制；`CODA_PLATFORM=ohos` 用于区分鸿蒙与 Linux 的功能支持。
- 历史实验只在 OpenHarmony API 17 ARM64 上验证过安装、本地服务启动、画布渲染、文件原子写入与基础图像缩放；去 Bun 后的原生 Rust 接入未验证。

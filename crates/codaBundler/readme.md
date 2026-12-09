# `coda-bundler`（`crates/codaBundler`）

客户端纯 Rust 编译期构建辅助库（仅作为 `[build-dependencies]` 由 `coda-runtime` 与 `coda-work` 的 `build.rs`，以及 `coda-plugin-host` 使用的 `packages/bot/buildPolicy.rs` 调用），基于 `oxc` 在进程内完成 TS 去类型转译与白名单受限多文件 ESM 打包，使 `cargo check` / `cargo clippy` / `cargo build` 在无 `bun` / `node` 的纯 Rust 环境下直接通过。开发规范与内嵌清单见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

## 公开接口

| 函数 | 用途 | 调用方 |
| --- | --- | --- |
| `transpileTsModule(source, relPath)` | 对单文件 TS/JS ESM 模块去类型并保留 `export` | `crates/codaRuntime/build.rs`（将 `projectManifest.ts`、`nodeMenu.ts` 转为 `manifest.js`、`nodeMenu.js`） |
| `extractBrowserProbe(source, relPath)` | 对 `browserCapabilities.ts` 去类型并提取无前导 `export`、无尾分号的 `getMissingBrowserFeatures` 函数表达式 | `crates/codaRuntime/build.rs`（产出 `browserProbe.js`，供移动端以 `({probe})()` 立即执行） |
| `bundleBotPolicy(botRoot)` | 校验并打包 `policyAdapter.js` 与白名单内 7 个 `packages/bot/src/*.ts` 源码为单文件 ESM（仅导出 `policyVersion` 与 `callBot`） | `packages/bot/buildPolicy.rs`（产出 `botPolicy.js`，内嵌进 `coda-plugin-host`） |
| `bundleWorkerEsm(workerRoot, entryRel)` | 递归解析 `workerRoot/src` 内相对静态导入的 `.ts`/`.mts`/`.js`/`.mjs` 模块并打包为单文件标准 ESM（保留 `export default` 与具名导出并经 `oxc` 二次校验） | `crates/codaWork/build.rs`（将 `apps/workspace/src/worker.ts` 编译为 `workspaceWorker.mjs` 内嵌用于 CF 一键部署） |

## 依赖与边界

- 仅依赖根 `Cargo.lock` 已锁定的 `oxc`（`ast_visit`、`codegen`、`semantic`、`transformer`）与 `serde_json`。
- `bundleBotPolicy` 严格限制只允许相对静态导入白名单文件（`src/{index,characterCard,intent,intro,linkReview,memory,shell}.ts`），拒绝动态 `import()`、`import.meta`、`import = require()` 与包外路径。
- `bundleWorkerEsm` 严格限制导入边界在 `workerRoot/src` 内（校验 `canonicalize` 防符号链接逃逸），拒绝外部 npm 包导入、绝对路径、动态 `import()`、`import.meta` 与 `import = require()`。

## 常用命令

```sh
cargo check -p coda-bundler --locked
cargo clippy -p coda-bundler --locked -- -D warnings
```

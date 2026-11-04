# FFmpeg 运行时与远程桥接（`@coda/ffmpeg`）

`@coda/ffmpeg` 封装 `ffmpeg` 与 `ffprobe` 的下载校验、版本检测、限定工作区路径边界的原生命令工厂，以及浏览器端到服务端的链式调用与 SSE 事件流桥接。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/ffmpeg` | `src/index.ts` | 导出平台标识 `target`、预编译版本与下载源清单 `build` / `downloadSources`（来自 `src/catalog.ts`）、可执行程序检测 `getToolStatus`、带 SHA-256 校验与原子替换回滚的安装函数 `installFfmpeg`，并重导出 `createFfmpeg`、`executeRemoteFfmpeg` 及类型 |
| `@coda/ffmpeg/types` | `src/types.ts` | 导出 `@renmu/fluent-ffmpeg` 的 `FfmpegFactory`、`FfmpegCommand`、`FfmpegCommandOptions`、`FfprobeData`、`FilterSpecification`、`ScreenshotsConfig` 类型 |
| `@coda/ffmpeg/runtime` | `src/runtime.ts` | `createFfmpeg(directory)`：基于 `@renmu/fluent-ffmpeg` 创建绑定工作区根目录的原生工厂，拦截输入、输出、截图、拼接与预设路径，使用 `realpathSync` 与 `lstatSync` 阻止越界访问与悬空符号链接 |
| `@coda/ffmpeg/browser` | `src/browser.ts` | `createBrowserFfmpeg(directory, signal?)`：浏览器端 Proxy 工厂，将链式配置与执行操作序列化发送到 `POST /api/ffmpeg/execute`，通过 `eventsource-parser` 解析 SSE 事件流并协调显式取消请求 |
| `@coda/ffmpeg/remote` | `src/remote.ts` | `executeRemoteFfmpeg` 及白名单方法列表（`chainMethods`、`queryMethods`、`runMethods`，定义于 `src/browserTypes.ts`），在服务端校验并还原浏览器链式调用，推送执行进度与结果事件 |

## 职责与边界

- **内部依赖**：`@coda/file`、`@coda/i18n`（及 `@renmu/fluent-ffmpeg`、`eventsource-parser`）。
- **使用方**：`apps/desktop/server`、`apps/lite/server`、`@coda/providers`、`@coda/nodes-scaffold`、`@coda/tools-scaffold`、`@coda/tool-ffmpeg`、`@coda/node-audio`、`@coda/node-video`。
- **明确不做**：
  - 不修改 `@renmu/fluent-ffmpeg` 的全局原型；每个 `createFfmpeg(directory)` 实例通过独立原型链绑定各自的工作区根目录。
  - 文件操作统一经 `@coda/file` 与 `@coda/file/bun` 执行；安装流程在 `ffmpeg` 与 `ffprobe` 均通过 SHA-256 及 `-version` 校验后才整体替换目录。
  - 浏览器端 `src/browser.ts` 仅传输可序列化的调用描述与工作区相对路径，不在浏览器内运行 FFmpeg，也不传输流对象或媒体字节。
  - `src/runtime.ts` 仅校验显式文件入口（输入、输出、截图、拼接、预设）不越出工作区，不是操作系统级进程沙箱。

## 常用命令

```bash
bun --cwd packages/ffmpeg run typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [双端模块边界](../../docs/moduleBoundaries.md)

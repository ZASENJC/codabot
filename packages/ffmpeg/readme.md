# FFmpeg 运行时与远程桥接（`@coda/ffmpeg`）

`@coda/ffmpeg` 封装 `ffmpeg` 与 `ffprobe` 的下载校验、版本检测、限定工作区路径边界的原生命令工厂，以及浏览器端到服务端的链式调用与 SSE 事件流桥接。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/ffmpeg` | `src/index.ts` | 导出平台标识 `target`、预编译版本与下载源清单 `build` / `downloadSources`（来自 `src/catalog.ts`）、可执行程序检测 `getToolStatus`、带 SHA-256 校验与原子替换回滚的安装函数 `installFfmpeg`，并重导出 `createFfmpeg`、`executeRemoteFfmpeg` 及类型 |
| `@coda/ffmpeg/types` | `src/types.ts` | 导出 `@renmu/fluent-ffmpeg` 的 `FfmpegFactory`、`FfmpegCommand`、`FfmpegCommandOptions`、`FfprobeData`、`FilterSpecification`、`ScreenshotsConfig` 类型 |
| `@coda/ffmpeg/runtime` | `src/runtime.ts` | `createFfmpeg(directory)`：创建绑定工作区根目录的原生工厂，用 `realpathSync` / `lstatSync` 校验文件路径；`src/arguments.ts` 校验最终参数，`src/filters.ts` 校验滤镜图，`src/probe.ts` 保护独立的 FFprobe 查询入口 |
| `@coda/ffmpeg/browser` | `src/browser.ts` | `createBrowserFfmpeg(directory, signal?)`：浏览器端 Proxy 工厂，将链式配置与执行操作序列化发送到 `POST /api/ffmpeg/execute`，通过 `eventsource-parser` 解析 SSE 事件流并协调显式取消请求 |
| `@coda/ffmpeg/remote` | `src/remote.ts` | `executeRemoteFfmpeg` 及白名单方法列表（`chainMethods`、`queryMethods`、`runMethods`，定义于 `src/browserTypes.ts`），在服务端校验并还原浏览器链式调用，推送执行进度与结果事件 |

## 职责与边界

- **内部依赖**：`@coda/file`、`@coda/i18n`（及 `@renmu/fluent-ffmpeg`、`eventsource-parser`）。
- **使用方**：`apps/lite/server`（仅 `getToolStatus` / `target`）、`@coda/providers`、`@coda/nodes-scaffold`、`@coda/tools-scaffold`、`@coda/node-audio`、`@coda/node-video`。桌面 `POST /api/ffmpeg/execute` 由 Rust 宿主 `crates/codaRuntime/src/routes/ffmpeg/` 与 `executors/ffmpeg/` 实现，原生 `ffmpeg` 内置工具在 `crates/codaRuntime/src/builtinTools/ffmpeg.rs`，宿主白名单预检在 `crates/codaHost/src/ffmpeg.rs`；改白名单须与 `src/browserTypes.ts`、`src/arguments.ts`、`src/filters.ts` 同步。
- **明确不做**：
  - 不修改 `@renmu/fluent-ffmpeg` 的全局原型；每个 `createFfmpeg(directory)` 实例通过独立原型链绑定各自的工作区根目录。
  - 文件操作统一经 `@coda/file` 与 `@coda/file/bun` 执行；安装流程在 `ffmpeg` 与 `ffprobe` 均通过 SHA-256 及 `-version` 校验后才整体替换目录。
  - 浏览器端 `src/browser.ts` 仅传输可序列化的调用描述与工作区相对路径，不在浏览器内运行 FFmpeg，也不传输流对象或媒体字节。
  - `src/runtime.ts` 在启动前校验最终 `_getArguments()`，所有 fluent 方法、别名、原始选项及远程桥接共用边界；校验失败通过命令的 `error` 事件返回，异步探测后启动的拼接和截图也会结束请求并清理。FFprobe 的数组、索引和配置对象重载也统一校验。子进程不继承会写日志的 `FFREPORT`。

## 媒体命令安全边界

- 选项、滤镜名称及滤镜参数均采用白名单，未登记即拒绝，不根据值中是否含 `/` 判断危险性。因此 `-r 30000/1001`、`scale=iw/2:-2`、标签复杂滤镜、`-map`、`-c copy`、`-movflags +faststart`、`-ss` / `-t` 均可使用。普通滤镜表达式不改写，仅将已登记文件参数解析为工作区路径。
- 输入输出只能经 `input()` / `output()` 等显式入口添加；拒绝原始选项新增 `-i`、额外输出位置参数、`-/选项`、滤镜脚本、附件、进度/统计/两遍日志、`-report`、自定义协议白名单及未登记的 HLS/分片清单选项。输出封装格式须已登记，未显式设置时由已登记扩展名确定。
- `drawtext` 只接受命名参数；`textfile` 经工作区 realpath 校验。系统字体请用 `font=字体名称`，一律拒绝 `fontfile`，避免为任意外部文件或符号链接开例外。`subtitles` / `ass` 的字幕路径也经相同校验；字幕仅支持不超过 16 MB、具有有效文件头的 `.srt`、`.ass`、`.ssa`、`.vtt` 文件，不能指定 `fontsdir`。滤镜文件路径不能含需要转义的字符。
- 拒绝滤镜图中的引号、反斜线转义及不确定语法；拒绝 `movie` / `amovie`、文件 LUT/模型/命令/元数据滤镜、`ladspa` / `lv2` / `frei0r`、`zmq` / `azmq` 及其他未登记滤镜。`font=` 允许字体系统正常读取其字体与配置。
- 输入固定协议与安全解封装格式白名单，拒绝 Avisynth、VapourSynth、concat 清单、HLS/DASH 等脚本或间接输入；即使清单伪装成普通媒体也不能通过格式白名单。拼接用 fluent `concat` / `mergeToFile` 或 `concat` 滤镜，不读取文件清单。文件型可执行 preset 禁用，宿主函数型 preset 保留。
- 截图与文件名中的 `%d` / `%0Nd` 数字序列保留；检查所有已有匹配文件的 realpath，拒绝 glob、目录占位符与 strftime。`segment` 仅允许显式指定已登记的 `segment_format`，拉片节点的 `rawvideo` 分片可用；不允许分片清单或嵌套分片格式。
- FFprobe 仅接受单个工作区文件和白名单只读选项，输出固定为 JSON 对象；不支持文件序列、流输入、其他输出 writer、写文件或重新指定输入。
- 限制：这是保守的参数与路径边界，不是操作系统级进程沙箱；不抵御校验后其他进程替换符号链接、同用户创建的硬链接指向工作区外、恶意 FFmpeg 二进制或解码库漏洞。升级 FFmpeg 或扩充白名单时必须重新核对隐式 I/O 行为。

## 常用命令

```bash
bun --cwd packages/ffmpeg run typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [双端模块边界](../../docs/moduleBoundaries.md)

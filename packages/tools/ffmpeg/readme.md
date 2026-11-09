# FFmpeg 媒体处理（`@coda/tool-ffmpeg`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"ffmpeg"` |
| 包名 | `@coda/tool-ffmpeg` |
| `displayName` | `"FFmpeg 媒体处理"` |
| `version` | `"2.0.0"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/ffmpeg.tool.js` / `data/tools/ffmpeg.tool.js` |

## 功能职责

使用本机 FFmpeg 处理工作区音视频与图片，通过 FFprobe 查询媒体流信息，并提供工作区音频转文字能力（`transcribeAudio`）。

## 接口与能力

`createTools(context)` 注册 3 个工具：

1. **`ffprobe`（查询媒体信息）**：
   - 参数：`path`（工作区媒体文件路径）、可选 `options`（仅允许 `-show_*`、`-select_streams`、`-count_frames`、`-of` 等白名单只读探测选项，拒绝 `-o`、`-report`、`-i`、`-f` 等写文件或另指输入的选项）。
2. **`ffmpeg`（处理媒体，`executionMode: "sequential"`）**：
   - 复用 `@coda/ffmpeg/remote` 的 `executeRemoteFfmpeg`。
   - 参数：可选 `options`（`source`、`cwd`、`niceness`、`priority`、`stdoutLines`、`timeout`）、`steps`（按顺序调用 `chainMethods` 的 `{ method, args, undefinedArgs? }` 数组）、`operation`（默认 `{ method: "run", args: [] }`，支持 `save`、`screenshots`、`concat` 以及 `availableEncoders`、`availableCodecs`、`availableFormats`、`availableFilters` 能力查询）。
3. **`transcribeAudio`（音频转文字，`executionMode: "sequential"`）**：
   - 参数（`asrRequestSchema`）：`path`（工作区相对路径，禁止绝对路径或 `..`，不超过 `100 MB`）、可选 `lang`（默认 `"zh-CN"`）。
   - 调用 `context.asr.transcribe(path, { lang, signal })`，优先使用本机系统转写或 Whisper 引擎。

## 配置规则

- `configRules: []`：本插件无独立配置项，`validateConfig` 使用 `z.strictObject({})` 校验空配置。FFmpeg 可执行文件与语音转写引擎在宿主设置中统一管理。

## 运行环境与边界

- 仅在桌面后端运行，绑定当前 `context.cwd` 工作区目录。
- 显式文件入口经过宿主工作区路径与符号链接检查；原始 FFmpeg 滤镜或参数中的间接访问不属于文件系统沙箱，仅供可信代码使用。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/ffmpeg typecheck
bun run --cwd packages/tools/ffmpeg build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/ffmpeg.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

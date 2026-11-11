# FFmpeg 媒体处理（`@coda/tool-ffmpeg`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"ffmpeg"` |
| 包名 | `@coda/tool-ffmpeg` |
| `displayName` | `"FFmpeg 媒体处理"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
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
   - 参数：`path`（工作区媒体文件路径）、可选 `options`（仅允许 `-show_*`、`-select_streams`、`-count_frames` 等白名单只读探测选项；`-of` 等 writer 选项仅支持 `json`，拒绝 `-o`、`-report`、`-i`、`-f` 等写文件或另指输入的选项）。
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
- Coda、Work、画布、设备互联、接力与 MCP 共用 `@coda/ffmpeg` 的最终参数校验。所有输入输出及已登记的滤镜文件参数都经工作区 realpath 校验，未知选项或滤镜启动前拒绝；分数帧率、标签复杂滤镜、映射、转码、截图、fluent 拼接与数字序列保留。
- 拒绝原始选项新增输入或输出、`-/选项`、滤镜脚本、附件、日志/统计文件、HLS 与分片清单选项、脚本或播放列表输入、代码/网络/未登记的文件滤镜。分片只支持显式安全 `segment_format`，不支持 glob 或 strftime；拼接用 `concat` 方法或滤镜，不用 concat 清单。
- `drawtext` 使用命名参数，系统字体使用 `font=字体名称`，一律不接受 `fontfile`；`textfile` 必须在工作区内。`subtitles` / `ass` 只读工作区内不超过 16 MB 且文件头有效的 ASS、SSA、SRT、WebVTT 字幕，不开放 `fontsdir`。滤镜图不支持引号或转义，文件路径不能含需要转义的字符。
- FFprobe 的所有调用形式只接受只读白名单选项，writer 固定为 JSON；不支持媒体序列或流输入。子进程移除 `FFREPORT`，避免继承隐式日志文件。
- 完整规则见 [FFmpeg 运行时](../../ffmpeg/readme.md#媒体命令安全边界)。这不是操作系统沙箱，不能防止其他进程在校验后替换链接、同用户创建的硬链接指向工作区外或解码库漏洞；新增格式、选项、滤镜须重新审查。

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

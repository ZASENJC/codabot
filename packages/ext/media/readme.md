# 音视频预览扩展（`@coda/ext-media`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"ext"` |
| `id` | `"ext-media"` |
| 包名 | `@coda/ext-media` |
| `displayName` | `"音视频"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| `resourceKind` / `extensions` | `"file"` / `["mp4", "mp3", "wav", "pcm", "opus"]` |
| 全局导出与构建产物 | `window.codaExts["ext-media"]` / `build/ext/ext-media.umd.js`（开发同步至 `data/ext/`） |

## 功能职责

在文档页中预览播放 MP4、MP3、WAV、Opus 音视频文件，并提供原始 PCM 音频的采样率（默认 `24000 Hz`）、声道数（单/双声道）、位深与编码（8 位无符号、16/24/32 位整数、32 位浮点）及大小端内存转换播放。

## 接口与能力

- `resourceKind: "file"`，关联后缀 `["mp4", "mp3", "wav", "pcm", "opus"]`。
- 普通音视频通过 `context.files.acquireUrl` 获取媒体地址播放；`.pcm` 文件通过 `context.files.read` 读取字节并在内存中转换为 16 位 WAV 播放；监听 `context.active` 在标签隐藏时自动暂停播放，并在卸载时释放 URL。

## 配置规则

- `configRules: []`（未声明配置项；PCM 采样参数直接在预览工具栏内实时选择）。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- PCM 转换仅在浏览器内存中执行，不改写工作区内的原始文件。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/ext/media typecheck
bun run --cwd packages/ext/media build
```

执行 `bun run --cwd packages/ext/media dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/ext/ext-media.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

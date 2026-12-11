# 工作台节点插件集合（`packages/nodes`）

本目录是工作台（Canvas）节点插件的容器目录，下辖 10 个基于 [`@coda/nodes-scaffold`](../nodeScaffold/readme.md) 与 [`@coda/node-shared`](../nodeShared/readme.md) 构建的独立节点子包。所有节点均遵循 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 清单规范（`schemaVersion: 1`、`type: "node"`、`apiVersion: 1`、严格 SemVer `version`、`repository`、`license`、`environments`），构建输出为 `build/nodes/<name>.umd.js`。`environments` 含 `"web"` 仅为清单兼容保留；线上 Web 已移除工作台，节点当前只在桌面加载。

| 子目录 (`name`) | 包名 | 版本 | 运行环境 (`environments`) | 职责 | 文档 |
| --- | --- | --- | --- | --- | --- |
| `audioGenerationNode` | `@coda/node-audio-generation` | `0.0.1` | `["desktop"]` | 语音合成与音乐创作节点，支持文本与参考素材输入、模型参数配置、配乐视觉分析及模板创作 | [readme.md](./audioGenerationNode/readme.md) |
| `audioNode` | `@coda/node-audio` | `0.0.1` | `["desktop", "web"]` | 音频素材节点，用于试听音频、执行音频编辑/转换/变速变调/频谱查看/转文本并提供音频参考输出 | [readme.md](./audioNode/readme.md) |
| `director3dNode` | `@coda/node-director3d` | `0.0.1` | `["desktop", "web"]` | 3D 导演台节点，用文字生成三维场景、关节人偶动画与运镜，并通过三维取景导出关键帧图片或视频节点 | [readme.md](./director3dNode/readme.md) |
| `fileNode` | `@coda/node-file` | `0.0.1` | `["desktop"]` | 文档文件节点，展示 Word、Excel、PDF、PPT、ODF、RTF、EPUB、CSV 等文档元数据并提供 `FILE` 参考输出，双击在 Work 文件面板或系统默认应用中打开 | [readme.md](./fileNode/readme.md) |
| `frameAnalysisNode` | `@coda/node-frame-analysis` | `0.0.1` | `["desktop"]` | 逐帧拉片节点，通过本机 FFmpeg 按镜头切点提取关键帧、分镜视频和原音轨，可选开启 AI 辅助拉片分析 | [readme.md](./frameAnalysisNode/readme.md) |
| `imageGenerationNode` | `@coda/node-image-generation` | `0.0.1` | `["desktop", "web"]` | 图片生成节点，根据提示词及参考图片/文本调用图像模型生成角色、场景或分镜图 | [readme.md](./imageGenerationNode/readme.md) |
| `imageNode` | `@coda/node-image` | `0.0.1` | `["desktop", "web"]` | 图片素材节点，在工作台中展示、编辑、宫格切分、局部重绘、打光、多角度或全景截取图片并作为参考输出 | [readme.md](./imageNode/readme.md) |
| `textNode` | `@coda/node-text` | `0.0.1` | `["desktop", "web"]` | 文本节点，使用 Markdown 编写、保存和调用模型生成剧本、分镜说明或素材分析 | [readme.md](./textNode/readme.md) |
| `videoGenerationNode` | `@coda/node-video-generation` | `0.0.1` | `["desktop", "web"]` | 视频生成节点，根据提示词和参考素材执行文生视频、单图、首尾帧或混合参考视频生成 | [readme.md](./videoGenerationNode/readme.md) |
| `videoNode` | `@coda/node-video` | `0.0.1` | `["desktop", "web"]` | 视频素材节点，用于导入、播放视频素材并将视频或截取的画面提供给下游节点 | [readme.md](./videoNode/readme.md) |

# Agent 工具插件集合（`packages/tools`）

本目录是内置 Agent 工具插件的容器目录，下辖各个基于 `@coda/tools-scaffold` 构建的独立工具子包。

| 子目录 | 包名 | 职责 | 文档 |
| --- | --- | --- | --- |
| `askUser` | `@coda/tool-ask-user` | 提问器工具，让 Agent 在需要补充信息或作出选择时在对话中展示可填写的提问卡片 | [readme.md](./askUser/readme.md) |
| `assetOperator` | `@coda/tool-asset-operator` | 全局资产管理工具，供 Agent 查询、读取和维护全局素材库，或将素材导入当前工作区与归档入库 | [readme.md](./assetOperator/readme.md) |
| `browser` | `@coda/tool-browser` | 浏览器工具，让 Agent 操作本机 Chrome 或 Edge 并在工作区中实时查看正在操作的页面 | [readme.md](./browser/readme.md) |
| `canvas` | `@coda/tool-canvas` | 工作台操作工具，让 Agent 直接操作当前项目打开的工作台以搭建和整理节点流程 | [readme.md](./canvas/readme.md) |
| `ffmpeg` | `@coda/tool-ffmpeg` | FFmpeg 媒体处理工具，为 Agent 提供工作区内的 `ffmpeg` 和 `ffprobe` 媒体探测与处理能力 | [readme.md](./ffmpeg/readme.md) |
| `mediaGeneration` | `@coda/tool-media-generation` | 媒体生成工具，让 Agent 查询可用媒体模型并生成图片、视频或音频保存到当前工作区 | [readme.md](./mediaGeneration/readme.md) |
| `skillOperator` | `@coda/tool-skill-operator` | Skill 操作器工具，供 Agent 统一查询、读取、新建和修改技能文件 | [readme.md](./skillOperator/readme.md) |
| `webFetch` | `@coda/tool-web-fetch` | 网页读取工具，让 Agent 读取指定公开网址的正文、文本或 JSON | [readme.md](./webFetch/readme.md) |
| `webSearch` | `@coda/tool-web-search` | 联网搜索工具，搜索公开网页并为 Agent 提供标题、来源链接和摘要 | [readme.md](./webSearch/readme.md) |
| `workspace` | `@coda/tool-workspace` | 工作区文件工具，让 Agent 阅读、列出和编辑当前项目工作区内的文件并下载远程图片 | [readme.md](./workspace/readme.md) |

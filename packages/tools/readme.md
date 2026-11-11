# Agent 工具插件集合（`packages/tools`）

本目录是内置 Agent 工具插件的容器目录，下辖 14 个基于 [`@coda/tools-scaffold`](../toolScaffold/readme.md) 构建的独立工具子包。所有工具子包均遵循 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md) 新格式清单规范（`schemaVersion: 1`、`type: "tool"`、`apiVersion: 1`、严格 SemVer `version`、`repository`、`license`），仅在桌面后端运行（固定 `environments: ["desktop"]`，源码不声明 `environments`），构建输出为 `build/tools/<name>.tool.js`。

| 子目录 (`name`) | 包名 | 版本 | 许可 | 职责 | 文档 |
| --- | --- | --- | --- | --- | --- |
| `askUser` | `@coda/tool-ask-user` | `0.0.1` | `MIT` | 提问器工具，一次向用户提出一个或多个问题（支持单选、多选与默认值），支持回答或跳过本次提问 | [readme.md](./askUser/readme.md) |
| `assetOperator` | `@coda/tool-asset-operator` | `0.0.1` | `MIT` | 全局资产管理工具，查询、读取和维护全局素材库，将素材导入工作区或将生成结果归档入库 | [readme.md](./assetOperator/readme.md) |
| `biliEyes` | `@coda/tool-bili-eyes` | `0.0.1` | `MIT` | B 站冲浪工具，支持首页个性化推荐流、热门与分区排行榜、WBI 搜索、视频详情、弹幕热力分析、字幕提取、关键帧截帧、评论读取与 UP 主投稿查询 | [readme.md](./biliEyes/readme.md) |
| `browser` | `@coda/tool-browser` | `0.0.1` | `MIT` | 网页浏览器工具，在本机独立 Chrome 或 Edge 中搜索、浏览和操作网页，并在对话卡片中实时查看画面 | [readme.md](./browser/readme.md) |
| `canvas` | `@coda/tool-canvas` | `0.0.1` | `MIT` | 工作台操作工具，新增、切换、重命名和自动整理工作台，操作节点、连线和视口，并调用节点注册的函数 | [readme.md](./canvas/readme.md) |
| `ffmpeg` | `@coda/tool-ffmpeg` | `0.0.1` | `MIT` | FFmpeg 媒体处理工具，使用本机 FFmpeg 处理工作区音视频与图片，通过 FFprobe 查询媒体信息，并支持 `transcribeAudio` 音频转文字 | [readme.md](./ffmpeg/readme.md) |
| `fishPet` | `@coda/tool-fish-pet` | `0.0.1` | 代码 `MIT`（角色视觉素材为社区二创非商用，不适用 `MIT`） | 大肥鱼桌宠工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片与本地悬浮伴侣窗口 | [readme.md](./fishPet/readme.md) |
| `mediaGeneration` | `@coda/tool-media-generation` | `0.0.1` | `MIT` | 媒体生成工具，查询已配置的媒体模型，生成图片、视频、音频或音乐并保存到工作区 | [readme.md](./mediaGeneration/readme.md) |
| `qqOnebot` | `@coda/tool-qq-onebot` | `0.0.1` | `MIT` | QQ三方连接器（OneBot v11）工具（默认不自动安装，仅在插件列表中按需安装），支持正向/反向 WebSocket 与托管扫码连接 QQ、刷群与私聊、展开合并转发、收发图文、贴表情、戳一戳与被@回复/主动搭话评估 | [readme.md](./qqOnebot/readme.md) |
| `qqOfficial` | `@coda/tool-qq-official` | `0.0.1` | `MIT` | QQ 官方机器人工具，支持手机 QQ 扫码登录授权或填写 AppID + AppSecret，通过官方 WebSocket 网关与 API v2 收发 QQ 群聊、单聊与频道消息 | [readme.md](./qqOfficial/readme.md) |
| `skillOperator` | `@coda/tool-skill-operator` | `0.0.1` | `MIT` | Skill 操作器工具，统一列出、读取、新建和修改工作区及全局技能 | [readme.md](./skillOperator/readme.md) |
| `webFetch` | `@coda/tool-web-fetch` | `0.0.1` | `MIT` | 读取网页工具，读取公开网页、文本和 JSON，自动提取静态正文 | [readme.md](./webFetch/readme.md) |
| `webSearch` | `@coda/tool-web-search` | `0.0.1` | `MIT` | 联网搜索工具，默认免密钥调用 DuckDuckGo 搜索网页，可切换 DeepSeek 或 Tavily，返回标题、链接和摘要 | [readme.md](./webSearch/readme.md) |
| `workspace` | `@coda/tool-workspace` | `0.0.1` | `MIT` | 工作区文件工具，读取、列出和编辑当前工作区内的文件，并下载远程图片到工作区 | [readme.md](./workspace/readme.md) |

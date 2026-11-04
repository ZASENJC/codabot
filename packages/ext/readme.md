# 文档扩展子包目录（`packages/ext`）

本目录存放文档页（Dockview）的内置文件编辑器、预览器与工作台节点展示扩展子包，统一基于 `@coda/ext-scaffold`（[../extScaffold/readme.md](../extScaffold/readme.md)）构建为 `build/ext/*.umd.js` 产物。

| 子目录 | 包名 | 职责 | 文档 |
| --- | --- | --- | --- |
| `canvasNode` | `@coda/ext-canvas-node` | 在文档标签页中显示原工作台节点的上槽位、内容和下槽位，复用节点运行实例与生成状态 | [readme.md](./canvasNode/readme.md) |
| `image` | `@coda/ext-image` | 支持 JPG、JPEG、PNG、WebP、GIF、BMP、SVG、AVIF 与 ICO 图片预览及窗口自适应缩放 | [readme.md](./image/readme.md) |
| `md` | `@coda/ext-md` | 基于 Tiptap 3.31.3 的 Markdown 富文本与原文双模式编辑器，复用宿主共享编辑依赖 | [readme.md](./md/readme.md) |
| `media` | `@coda/ext-media` | 支持 MP4、MP3、WAV、Opus 音视频预览，以及原始 PCM 采样参数转换与内存播放 | [readme.md](./media/readme.md) |
| `txt` | `@coda/ext-txt` | 纯文本文件编辑器，支持字号与自动换行设置并复用宿主保存队列 | [readme.md](./txt/readme.md) |

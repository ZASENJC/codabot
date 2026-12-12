# 文档扩展子包目录（`packages/ext`）

本目录存放文档页（Dockview）的内置文件编辑器、预览器与工作台节点展示扩展子包，统一基于 [`@coda/ext-scaffold`](../extScaffold/readme.md) 构建为 `build/ext/<id>.umd.js` 产物，并遵循 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md) 清单规范（`schemaVersion: 1`、`type: "ext"`、`apiVersion: 1`、严格 SemVer `version`、`repository`、`license`、`environments`）。

| 子目录 | 扩展 ID (`id`) | 包名 | 版本 | 运行环境 (`environments`) | 职责 | 文档 |
| --- | --- | --- | --- | --- | --- | --- |
| `canvasNode` | `ext-canvasNode` | `@coda/ext-canvas-node` | `0.0.1` | `["desktop", "web"]` | 在文档标签页中显示原工作台节点的上槽位、内容和下槽位，复用节点运行实例与生成状态 | [readme.md](./canvasNode/readme.md) |
| `excel` | `ext-excel` | `@coda/ext-excel` | `0.1.0` | `["desktop"]` | 基于 `@coda/doc-editors/excel` 的原生 HiDPI Canvas 表格编辑器扩展，支持 `.xlsx`/`.xlsm`/`.xltx` 按行局部写回、公式增量重算、`.csv`/`.tsv` 双视图与 `.xls`/`.xlsb`/`.ods` 只读升级 | [readme.md](./excel/readme.md) |
| `image` | `ext-image` | `@coda/ext-image` | `0.0.1` | `["desktop", "web"]` | 支持 JPG、JPEG、PNG、WebP、GIF、BMP、SVG、AVIF 与 ICO 图片预览及窗口自适应缩放 | [readme.md](./image/readme.md) |
| `md` | `ext-md` | `@coda/ext-md` | `0.0.1` | `["desktop", "web"]` | 基于 Tiptap 3.31.3 的 Markdown 富文本与原文双模式编辑器，复用宿主共享编辑依赖 | [readme.md](./md/readme.md) |
| `media` | `ext-media` | `@coda/ext-media` | `0.0.1` | `["desktop", "web"]` | 支持 MP4、MP3、WAV、Opus 音视频预览，以及原始 PCM 采样参数转换与内存播放 | [readme.md](./media/readme.md) |
| `pdf` | `ext-pdf` | `@coda/ext-pdf` | `0.1.0` | `["desktop"]` | 基于 `@coda/doc-editors/pdf` 的原生 PDF 查看与编辑扩展，支持分片光栅化、文本层选中与批注绘制、AcroForm 填表/展平、水印叠加、页面旋转/重排/删除/提取/拆分/合并、大纲与元数据编辑及增量追加保存 | [readme.md](./pdf/readme.md) |
| `ppt` | `ext-ppt` | `@coda/ext-ppt` | `0.1.0` | `["desktop"]` | 基于 `@coda/doc-editors/ppt` 的原生 PPT 演示编辑器扩展，支持 187 种预设形状交互编辑、缩略图排序、演讲者备注、全屏激光笔放映、导出 PDF、局部写回保留原生动画/SmartArt 及旧版 `.ppt`/`.odp` 只读升级 | [readme.md](./ppt/readme.md) |
| `txt` | `ext-txt` | `@coda/ext-txt` | `0.0.1` | `["desktop", "web"]` | 纯文本文件编辑器，支持查找替换、字号与自动换行设置并复用宿主保存队列 | [readme.md](./txt/readme.md) |
| `word` | `ext-word` | `@coda/ext-word` | `0.1.0` | `["desktop"]` | 基于 `@coda/doc-editors/word` 的原生 Word 编辑器扩展，支持 `.docx`/`.docm` 局部写回、修订追踪、嵌套批注及 `.doc`/`.rtf`/`.odt` 兼容预览与升级导出 | [readme.md](./word/readme.md) |

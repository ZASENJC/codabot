# `ext-pdf`（PDF 文档扩展）

## 清单与标识

- 扩展 ID：`ext-pdf`
- 工作区包名：`@coda/ext-pdf`
- 资源类型：`file`
- 关联后缀：`pdf`
- 构建产物：`build/ext/ext-pdf.umd.js`

## 功能职责

作为 Coda for Work 文件面板（Dockview）的薄扩展壳，挂载 `@coda/doc-editors/pdf` 提供的原生 PDF 编辑器（加载失败时优雅降级至 `@coda/doc-editors/viewer`），支持分片 Tile 渲染、透明文本层划词复制、全文/正则检索、10 类标准批注、AcroForm 表单填写与拍平、页面缩略图拖拽重排/旋转/删除/提取/拆分/合并、文字与图片水印（明确提示非脱敏）、书签与元数据编辑、数字签名与 DocMDP 提示、加密 PDF 内存态解锁与增量保存。

## 接口与能力

- 仅接收宿主注入的 `ExtContext`，不直接访问文件系统或导入 `apps/*`。
- 通过宿主暴露的 `@coda/doc-editors`（`window.codaDocEditorsHost`）按需加载 `loadDocPdf().pdfEditor`，传输层复用宿主的 `DocHost`（`/api/docs/*`）。

## 配置规则

- `defaultSidebarOpen`（开关，默认 `true`）：打开 PDF 文档时默认展开左侧页面管理、大纲、批注与属性侧栏。

## 运行环境与边界

- `environments: ["desktop"]`（仅桌面端运行，不打包进线上 Web）。
- 矩形/椭圆/印章与水印仅作视觉遮盖，不删除底层文字与图像，不提供脱敏（Redaction）。

## 构建与开发

```sh
bun run --cwd packages/ext/pdf typecheck
bun run --cwd packages/ext/pdf build
```

## 仓库与许可

- 仓库：`https://github.com/ZASENJC/codabot`
- 许可：MIT

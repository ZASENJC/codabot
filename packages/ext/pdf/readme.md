# `ext-pdf`（PDF 文档扩展）

## 清单与标识

- 扩展 ID：`ext-pdf`
- 工作区包名：`@coda/ext-pdf`
- 资源类型：`file`
- 关联后缀：`pdf`
- 构建产物：`build/ext/ext-pdf.umd.js`

## 功能职责

作为 Coda for Work 文件面板（Dockview）的薄扩展壳，挂载宿主共享包 `@coda/doc-editors/viewer` 提供的原生 PDF 查看器，支持分片 Tile 渲染、透明文本层划词复制、全文/正则检索、缩略图与大纲跳转、已有批注与表单只读展示以及加密 PDF 内存态密码解锁。

## 接口与能力

- 仅接收宿主注入的 `ExtContext`，不直接访问文件系统或导入 `apps/*`。
- 通过宿主暴露的 `@coda/doc-editors`（`window.codaDocEditorsHost`）按需加载 `pdfViewer`，传输层复用宿主的 `DocHost`（`/api/docs/*`）。

## 配置规则

- `defaultSidebarOpen`（开关，默认 `false`）：打开 PDF 文档时默认展开左侧缩略图与大纲侧栏。

## 运行环境与边界

- `environments: ["desktop"]`（仅桌面端运行，不打包进线上 Web）。
- D1 阶段为只读查看；PDF 批注、填表与页面增量编辑将在 D4 阶段接入。

## 构建与开发

```sh
bun run --cwd packages/ext/pdf typecheck
bun run --cwd packages/ext/pdf build
```

## 仓库与许可

- 仓库：`https://github.com/ZASENJC/codabot`
- 许可：MIT

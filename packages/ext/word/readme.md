# `ext-word`（Word 文档扩展）

## 清单与标识

- 扩展 ID：`ext-word`
- 工作区包名：`@coda/ext-word`
- 资源类型：`file`
- 关联后缀：`docx`、`docm`、`dotx`、`doc`、`rtf`、`odt`
- 构建产物：`build/ext/ext-word.umd.js`

## 功能职责

作为 Coda for Work 文件面板（Dockview）的薄扩展壳，挂载宿主共享包 `@coda/doc-editors/word` 提供的原生 Word 编辑器，支持 `.docx`/`.docm` 字节级局部写回（原样保留未改动段落、样式、SmartArt/OMML/Chart 等复杂对象）、原生 Word 修订追踪与嵌套批注审阅，以及 `.dotx`/`.doc`/`.rtf`/`.odt` 只读预览与升级导出标准 `.docx`。

## 接口与能力

- 仅接收宿主注入的 `ExtContext`，不直接访问文件系统或导入 `apps/*`。
- 通过宿主暴露的 `@coda/doc-editors`（`window.codaDocEditorsHost`）按需加载 `wordEditor`，底层会话经宿主的 `DocHost`（`/api/docs/*`）与 TipTap 3 供应函数运行。

## 配置规则

- `defaultPaperMode`（开关，默认 `true`）：打开 Word 文档时默认使用页面纸张宽幅视图，关闭后切换为全宽流式排版视图。
- `defaultSidebarOpen`（开关，默认 `false`）：打开 Word 文档时默认展开大纲、修订与批注审阅侧栏。

## 运行环境与边界

- `environments: ["desktop"]`（仅桌面端运行，不打包进线上 Web）。
- 撤销/重做由 Rust 会话操作日志权威掌控，`.docm` 导出 `.docx` 时自动剥离 VBA 宏。

## 构建与开发

```sh
bun run --cwd packages/ext/word typecheck
bun run --cwd packages/ext/word build
```

## 仓库与许可

- 仓库：`https://github.com/ZASENJC/codabot`
- 许可：MIT

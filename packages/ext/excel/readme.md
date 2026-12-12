# `ext-excel`（Excel 与 CSV 电子表格扩展）

## 清单与标识

- 扩展 ID：`ext-excel`
- 工作区包名：`@coda/ext-excel`
- 资源类型：`file`
- 关联后缀：`xlsx`、`xlsm`、`xltx`、`xlsb`、`xls`、`ods`、`csv`、`tsv`
- 构建产物：`build/ext/ext-excel.umd.js`

## 功能职责

作为 Coda for Work 文件面板（Dockview）的薄扩展壳，挂载宿主共享包 `@coda/doc-editors/excel` 提供的原生 HiDPI Canvas 表格编辑器：支持 `EXVP` 视口二进制帧流式渲染、冻结窗格四象限绘制、合并单元格、公式栏与 100 个 P0 Excel 函数增量重算、`.xlsx`/`.xlsm`/`.xltx` 按行局部写回（保留图表/透视表/宏/未支持公式缓存值）、`.csv`/`.tsv` 表格与纯文本双视图切换以及 `.xls`/`.xlsb`/`.ods` 只读预览与另存为 `.xlsx`。

## 接口与能力

- 仅接收宿主注入的 `ExtContext`，不直接访问文件系统或导入 `apps/*`。
- 通过宿主暴露的 `@coda/doc-editors`（`window.codaDocEditorsHost`）按需加载 `excelEditor`，底层会话经宿主的 `DocHost`（`/api/docs/*`）运行。

## 配置规则

- 暂无用户配置项。

## 运行环境与边界

- `environments: ["desktop"]`（仅桌面端运行，不打包进线上 Web）。
- 撤销/重做统一走 Rust 会话操作日志，CSV 导出默认启用防公式注入转义。

## 构建与开发

```sh
bun run --cwd packages/ext/excel typecheck
bun run --cwd packages/ext/excel build
```

## 仓库与许可

- 仓库：`https://github.com/ZASENJC/codabot`
- 许可：MIT

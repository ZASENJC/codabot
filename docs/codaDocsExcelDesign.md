# Coda 原生 Excel 表格与公式引擎（D3：`codaDocs::excel` + `formula`）设计

> 状态（2026-12-12）：**D3 原生 Excel 表格与公式引擎已实施**（`codaDocs::excel` + `formula` 16 字节 NaN-boxed 紧凑网格、100 个 P0 函数增量依赖图公式引擎、`calamine 0.40` 旧格式只读、`rust_xlsxwriter 0.105` 流式写出、按行局部写回、`EXVP` 视口二进制帧、`/api/docs/{readRange,patch,export,create}` 与 Agent `documents` Excel/CSV 读写建表、`@coda/doc-editors/{excel,viewer/excel}` HiDPI Canvas 编辑器与只读预览、`ext-excel` 及 Work 协作空间调研 `.xlsx` 导入导出；待三端实机 GUI 验收）。前置 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) 的 D0c。
> 权威边界：全局架构、依赖与许可、分期与性能预算服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；会话、局部写回、安全写回与二进制帧服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 范围与核心决策

目标：百万单元格首屏 ≤ 500 ms、滚动 60–120 fps、单格修改增量重算 ≤ 16 ms、局部保存不损图表与样式（时限见总纲 §7.3）。

### 1.1 支持格式

| 层级 | 格式 | 能力 |
| --- | --- | --- |
| **原生直编** | `.xlsx`、`.xlsm`、`.xltx` | 流式读取；样式、合并、冻结、筛选、公式编辑与增量重算；按行局部写回（保留图表、透视表、条件格式、数据验证、VBA 宏）；新建 `.xlsx`；打开 `.xltx` 默认「按模板新建 `.xlsx`」 |
| **纯文本表格** | `.csv`、`.tsv` | 编码嗅探（UTF-8 / UTF-16 / GB18030）与分隔符识别、流式读写、表格视图直编、另存为 `.xlsx` |
| **只读 + 升级** | `.xlsb`、`.xls`、`.ods` | 只读预览全部 Sheet 的值、公式文本与基础样式，可另存为 `.xlsx` 副本后编辑 |

### 1.2 关键决策（`CDE-D1` ～ `CDE-D10`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDE-D1` | 公式后端 | 会话与引擎之间以 `FormulaBackend` 隔离；**D3 Spike 结论**：核查 `ironcalc_base 0.9.1` 后排除采用（其每次编辑全工作簿全量重算、缺少增量依赖图；采用多层 `HashMap` 单元格存储，内存开销高于 16 字节紧凑块；缺少中文 `[DBNum1..3]` 与 1904 日期兼容；且会在重算时覆盖未支持公式的缓存 `<v>`，违背 `CDE-D5`）。据此按 §2.2 与 §3 自研 16 字节 NaN-boxed 紧凑网格与 100 个 P0 函数增量公式引擎，并引入纯 Rust 零 C 依赖的 `calamine 0.40`（MIT，旧格式只读）与 `rust_xlsxwriter 0.105`（MIT / Apache-2.0，`constant_memory` 流式新建/导出） |
| `CDE-D2` | 紧凑网格 | 不用二维稠密数组；单元格为 16 字节紧凑记录（NaN-boxing 值 + 样式 ID + 可空公式 ID），稀疏 / 稠密自适应分块，分块形状按表的宽窄选择；字符串池与样式表去重 |
| `CDE-D3` | 按行局部写回 | 已有 `.xlsx` / `.xlsm` 只替换改过的 `<row>` 字节区间，未改的 Sheet、行、图表、透视表与宏原样拷贝；新字符串写成 `inlineStr`，不重写 `sharedStrings.xml`；新建与导出走流式写出（先评估 `rust_xlsxwriter`） |
| `CDE-D4` | 重算标记 | 改过公式或公式的输入时删除 `xl/calcChain.xml`（含对应关系与内容类型），并在 `workbook.xml` 的 `calcPr` 置 `fullCalcOnLoad="1"`，由 Excel 打开时重建与重算 |
| `CDE-D5` | 不覆盖算不了的值 | 用到未支持函数、外部链接或联网函数的公式保留文件中的缓存值，标记「未重算」；依赖它们的单元格标记「可能过期」；写回时这些单元格的 `<v>` 原样保留 |
| `CDE-D6` | Excel 兼容语义 | 共享公式、数组公式与动态数组、易变函数、`_xlfn.` / `_xlws.` 前缀、1900 / 1904 日期系统、循环引用与迭代计算设置按 §3.2 处理；不发明 Excel 没有的错误值 |
| `CDE-D7` | 视口二进制帧 | Excel 视口切片统一走紧凑二进制帧（§4.1），Agent 工具读取用 JSON |
| `CDE-D8` | 前端 Canvas 网格 | `@coda/doc-editors/excel` 用 2D Canvas 绘制网格、文字、合并区、边框、选区、冻结窗格与填充柄，只激活一个悬浮输入框与公式栏 |
| `CDE-D9` | 数字格式 | Rust 端实现 Excel 数字格式（千分位、百分比、日期时间、货币、科学计数、分数、四段条件），含中文格式 `[DBNum1]` / `[DBNum2]` / `[DBNum3]`、区域代码 `[$-804]`、星期 `aaa` / `aaaa`；前端直接绘制格式化后的文本 |
| `CDE-D10` | 数据安全与集成 | CSV 导出默认防公式注入转义；外部链接与 `WEBSERVICE` 等函数不联网；协作空间调研导入 / 导出 `.xlsx`；Agent 用通用文档工具读写区域并取回重算结果 |

---

## 2. `codaDocs::excel` 存储与编解码

### 2.1 目录

```text
crates/codaDocs/src/
├── excel/
│   ├── mod.rs            # WorkbookSession（实现 DocSession）、视口查询
│   ├── grid.rs           # 紧凑网格、分块、字符串池、合并区索引
│   ├── style.rs          # 字体 / 填充 / 边框 / 对齐 / 数字格式去重表
│   ├── numFmt.rs         # 数字格式解析与格式化（1900 / 1904 日期系统、中文格式）
│   ├── xlsxReader.rs     # 流式读取 workbook / sheets / sharedStrings / styles，按 Sheet 懒加载
│   ├── xlsxPatcher.rs    # 按行局部写回、inlineStr、calcChain 删除与 fullCalcOnLoad
│   ├── xlsxWriter.rs     # 新建与导出（先评估 rust_xlsxwriter）
│   ├── legacyReader.rs   # .xls / .xlsb / .ods 只读（先评估 calamine）
│   ├── csv.rs            # .csv / .tsv 编码嗅探与流式读写
│   └── wireFrame.rs      # 视口二进制帧
└── formula/
    ├── mod.rs            # FormulaBackend trait 与门面
    ├── lexer.rs          # 词法（跨表引用、带引号 Sheet 名、结构化引用、_xlfn. 前缀）
    ├── parser.rs         # Pratt 解析 → 紧凑 AST / 字节码
    ├── graph.rs          # 依赖图、区域依赖索引、易变集合、环检测
    ├── eval.rs           # 求值与 Excel 类型转换、错误传播
    └── functions/        # math、stat、logic、text、date、lookup、info
```

`formula/` 下的自研文件只在 spike 结论为自研时建立；采用 `IronCalc` 时 `formula/` 只保留 `FormulaBackend` 适配。

### 2.2 紧凑内存模型（`grid.rs`）

```rust
pub type StyleId = u32;
pub type FormulaId = core::num::NonZeroU32;

/// 16 字节：值用 NaN-boxing 放进 u64——普通 f64 直接存位模式，
/// 其余类型（空、布尔、字符串 ID、错误码）编码在 quiet NaN 的负载位里。
#[derive(Clone, Copy)]
pub struct PackedCell {
    pub bits: u64,
    pub style: StyleId,                  // 0 为默认样式
    pub formula: Option<FormulaId>,      // 借助 NonZero 的空位优化，仍为 4 字节
}

pub enum CellChunk {
    Sparse(Vec<(u16, PackedCell)>),      // 按块内序号排序，每项 24 字节
    Dense(Box<[PackedCell]>),            // 填充率 > 45% 时升级
}
```

- **内存**：rustc 实测原设计的 `CellRecord`（`CellValue` 16 字节 + 样式 + `Option<u32>`）为 32 字节；改为 `PackedCell` 后 10 万行 × 20 列约 46 MiB（原设计约 76 MiB）。
- **自适应分块**：默认 64 行 × 64 列；列数 ≤ 32 的窄表用 256 行 × 16 列，使更多块达到稠密阈值（稠密块每格 16 字节，稀疏块每格 24 字节）；块形状按 Sheet 的使用范围在打开时确定。
- **进一步压缩（仓库外基准验证后决定）**：稠密块按列存值、样式按游程存储。
- **按 Sheet 懒加载**：先解析 `workbook.xml`、`styles.xml`、`sharedStrings.xml` 与激活的 Sheet，其余 Sheet 在切换或被公式跨表引用时再解析。
- **合并区索引**：每个 Sheet 的合并区建网格桶索引，视口渲染与命中查询 O(1)。
- **排序与筛选**：会话内先以行映射表生效（不搬移块）；保存时排序按 Excel 语义物理重排行，自动筛选写回 `autoFilter` 与隐藏行。

### 2.3 局部写回与新建导出

- **按行局部写回**（`xlsxPatcher.rs`，基于 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §3.2）：
  - 未改的 Sheet 部件经原样拷贝写出；
  - 改过的 Sheet 只替换脏 `<row>` 的字节区间；插入或删除行时其后各行的 `r` 属性与单元格引用随之改写；同步更新 `<dimension>`、`<mergeCells>`、`<cols>`；`<conditionalFormatting>`、`<dataValidations>`、`<drawing>`、`<tableParts>`、`<autoFilter>`、`<pageSetup>`、`<extLst>` 未触碰时原样保留，引用区域因增删行列需要平移时按规则改写；
  - 新字符串写成 `t="inlineStr"`，不改 `sharedStrings.xml`（Excel 下次保存时自行归并）；新样式追加到 `styles.xml` 的 `cellXfs` 等表尾，未知元素原样保留；
  - 删除 `calcChain.xml` 并置 `fullCalcOnLoad="1"`（`CDE-D4`）；
  - `xl/charts/*`、`xl/pivotTables/*`、`xl/media/*` 与 `xl/vbaProject.bin` 原样保留；
  - 大 Sheet 部件经 `container` 分块并行压缩。
- **新建与导出**（`xlsxWriter.rs`）：流式写 XML 进 ZIP，百万行写出内存峰值恒定；先评估 `rust_xlsxwriter`（其常量内存模式）。

---

## 3. 公式引擎（`codaDocs::formula`）

以下是 `FormulaBackend` 必须满足的行为；采用 `IronCalc` 时逐条核对，缺的在适配层或上游补丁中补齐。

### 3.1 依赖图与增量重算

```mermaid
flowchart LR
  edit["单元格编辑<br/>setCell(B2, 120)"] --> dirty["沿依赖图标脏<br/>（直接依赖 + 区域依赖索引 + 易变集合）"]
  dirty --> cycle{"环检测"}
  cycle -- "有环" --> circ["循环引用：保留缓存值并提示<br/>（工作簿开启迭代计算时按其设置迭代）"]
  cycle -- "无环" --> topo["按拓扑层分组"]
  topo --> eval["同层并行求值（会话子进程内）"]
  eval --> push["回写值 → recalculated 事件推送受影响的可视格"]
```

- **区域依赖索引**：`SUM(A1:A100000)` 不展开成 10 万条边；改写 `(r, c)` 时先查直接依赖，再查覆盖 `(r, c)` 的区域区间，依赖图规模保持 O(公式数)。
- **易变函数**：`OFFSET`、`INDIRECT`、`RAND`、`RANDBETWEEN`、`TODAY`、`NOW` 所在单元格每次重算都参与；`OFFSET` / `INDIRECT` 的引用在求值时动态解析，不进静态依赖图。

### 3.2 Excel 兼容语义

- **引用**：相对、绝对、混合、整行 / 整列、跨表（`'2026 Q4'!B2:D10`）、定义名称与表格结构化引用；增删行列时重写引用，越界转为 `#REF!`。
- **共享公式**（`t="shared"`）：读取时由主单元格公式按相对偏移展开；组内任一单元格被编辑时解散整组，组内单元格改写为独立公式（涉及的行标脏）。
- **数组公式**（`t="array"`）与动态数组：数组区域只能整体编辑；P0 求值单值结果，溢出（`#SPILL!`）与动态数组函数属 P1；不支持的数组公式保留缓存值（`CDE-D5`）。
- **函数前缀**：文件中较新的函数带 `_xlfn.`（如 `_xlfn.XLOOKUP`、`_xlfn.IFS`、`_xlfn.CONCAT`、`_xlfn.STDEV.S`），动态数组函数另带 `_xlws.`（如 `_xlfn._xlws.FILTER`）；解析与显示时去掉前缀，写回时按函数表加回。
- **日期系统**：支持 1900（含 1900-02-29 兼容偏移）与 1904（`workbookPr date1904="1"`）；空单元格、文本、布尔的隐式转换按 Excel 规则。
- **错误值**：只用 Excel 已有的 `#DIV/0!`、`#VALUE!`、`#REF!`、`#NAME?`、`#NUM!`、`#N/A`、`#NULL!`、`#SPILL!`、`#CALC!`；循环引用不产生新错误值。
- **联网函数**：`WEBSERVICE`、`STOCKHISTORY`、`RTD` 等不发请求，保留缓存值并标记「未重算」。

### 3.3 函数清单

| 批次 | 分类 | 函数 |
| --- | --- | --- |
| **P0（19）** | 数学与三角 | `SUM`、`SUMIF`、`SUMIFS`、`SUMPRODUCT`、`ROUND`、`ROUNDUP`、`ROUNDDOWN`、`INT`、`ABS`、`MOD`、`POWER`、`SQRT`、`CEILING`、`FLOOR`、`MAX`、`MIN`、`RAND`、`RANDBETWEEN`、`SUBTOTAL` |
| **P0（16）** | 统计 | `AVERAGE`、`AVERAGEIF`、`AVERAGEIFS`、`COUNT`、`COUNTA`、`COUNTBLANK`、`COUNTIF`、`COUNTIFS`、`MEDIAN`、`STDEV.S`、`STDEV.P`、`VAR.S`、`RANK`、`LARGE`、`SMALL`、`PERCENTILE` |
| **P0（17）** | 逻辑与信息 | `IF`、`IFS`、`IFERROR`、`IFNA`、`AND`、`OR`、`NOT`、`XOR`、`SWITCH`、`TRUE`、`FALSE`、`ISBLANK`、`ISERROR`、`ISNA`、`ISNUMBER`、`ISTEXT`、`ISFORMULA` |
| **P0（14）** | 查找与引用 | `VLOOKUP`、`HLOOKUP`、`XLOOKUP`、`INDEX`、`MATCH`、`XMATCH`、`OFFSET`、`INDIRECT`、`ROW`、`COLUMN`、`ROWS`、`COLUMNS`、`CHOOSE`、`HYPERLINK` |
| **P0（18）** | 文本 | `CONCAT`、`CONCATENATE`、`TEXTJOIN`、`LEFT`、`RIGHT`、`MID`、`LEN`、`FIND`、`SEARCH`、`REPLACE`、`SUBSTITUTE`、`TRIM`、`CLEAN`、`UPPER`、`LOWER`、`PROPER`、`TEXT`、`VALUE` |
| **P0（16）** | 日期与时间 | `TODAY`、`NOW`、`DATE`、`TIME`、`YEAR`、`MONTH`、`DAY`、`HOUR`、`MINUTE`、`SECOND`、`WEEKDAY`、`DATEDIF`、`EDATE`、`EOMONTH`、`NETWORKDAYS`、`WORKDAY` |
| **P1（14）** | 财务与动态数组 | `PMT`、`PV`、`FV`、`NPV`、`IRR`、`XIRR`、`RATE`、`FILTER`、`SORT`、`UNIQUE`、`SEQUENCE`、`TEXTSPLIT`、`LET`、`LAMBDA` |

P0 合计 100 个，P1 合计 14 个。

---

## 4. 视口二进制帧与编辑协议

### 4.1 视口二进制帧（`POST /api/docs/readRange`）

请求：`{ sessionId, kind: "excelViewport", sheetId, rowStart, rowEnd, colStart, colEnd }`，`Accept: application/octet-stream`。

响应布局（小端）：
1. **定长头部**：魔数 `EXVP`、版本、行列范围、非空单元格数 `N`、合并区数 `M`、字符串表字节数；
2. **行高 / 列宽**：`rowHeights: [f32]`、`colWidths: [f32]`；
3. **合并区**：`M × (r0, c0, r1, c1)`（`u32`）；
4. **局部字符串表**：本视口出现的格式化显示文本（UTF-8 连续拼接 + 偏移表）；
5. **非空单元格**：`(relRow: u16, relCol: u16, flags: u8, styleId: u32, displayStrIdx: u32, rawValType: u8)`，`flags` 含「未重算」「可能过期」「有批注」等标记。

样式表用 `kind: "excelStyles"` 在打开后取一次并缓存，新增样式经事件更新。60 行 × 25 列视口约 10–30 KB，前端 `DataView` 解码 < 0.5 ms。

### 4.2 编辑操作（`POST /api/docs/patch`）

请求形态与 `sessionVersion` 规则见 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §6.3；重算结果经 `recalculated` 事件推送。

| `op` | 参数 | 说明 |
| --- | --- | --- |
| `excel.setCells` | `sheetId`、`edits: [{ row, col, input }]` | 批量写入字面值或 `=` 公式，触发增量重算 |
| `excel.setStyle` | `sheetId`、`ranges`、`stylePatch` | 字体、字号、加粗 / 斜体、颜色、背景、对齐、换行、边框、数字格式 |
| `excel.merge` / `excel.unmerge` | `sheetId`、`range` | 合并或取消合并 |
| `excel.insertRows` / `excel.deleteRows` | `sheetId`、`index`、`count` | 增删行，改写公式引用、合并区与条件格式区域 |
| `excel.insertCols` / `excel.deleteCols` | `sheetId`、`index`、`count` | 增删列，同上 |
| `excel.resize` | `sheetId`、`axis: "row" \| "col"`、`index`、`sizePx` | 行高或列宽 |
| `excel.sheetManage` | `action: "add" \| "rename" \| "delete" \| "reorder" \| "freeze"` | 管理工作表与冻结窗格 |
| `excel.sortFilter` | `sheetId`、`range`、`sortSpecs` / `filterPredicates` | 排序与筛选（保存语义见 §2.2） |

---

## 5. 前端 Canvas 表格编辑器（`packages/docEditors/src/excel/`）

- `gridCanvas.ts`：2D Canvas 渲染（独立 `requestAnimationFrame` 脏重绘）：冻结窗格四象限分别裁剪绘制；网格线、填充、合并区、文字溢出 / 换行 / 省略、边框优先级、活动单元格外框、选区高亮与填充柄；文本宽度缓存，按 `devicePixelRatio` 保证 HiDPI 清晰；「未重算」「可能过期」单元格角标提示。
- 编辑与只读网格在主题切换时复用当前视口重绘。深色下无填充单元格的低对比字色仅在绘制时提亮，默认黑字跟随界面正文色。显式填充沿用表格配色，不修改工作簿或导出样式。
- `excelEditor.vue`：名称框 + `fx` 公式栏（引用高亮）、Canvas 主视口、唯一悬浮编辑框、底部 Sheet 标签栏与状态栏（选区计数 / 求和 / 平均值）。
- **键盘**：方向键、`Tab` / `Enter`、`Ctrl/Cmd+方向` 跳边缘、`Shift` 扩选；输入法组合期间方向键、`Tab`、`Enter` 不跳格（[`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) §7.3）。
- **剪贴板**：`Ctrl/Cmd+C/V/X` 与 Excel / WPS / Numbers 经 TSV + HTML 互通。
- **撤销**：`Ctrl/Cmd+Z/Y` 走 Rust 会话的操作日志。
- 只读查看（聊天附件、协作空间附件）用 `viewer` 里的只读网格。
- **薄扩展**：`packages/ext/excel`（扩展 ID `ext-excel`，后缀 `["xlsx", "xlsm", "xltx", "xlsb", "xls", "ods", "csv", "tsv"]`）；`.csv` 可在表格视图与纯文本视图间切换。

---

## 6. 全仓集成

1. **Work 文件面板**：预览与编辑电子表格与 CSV。
2. **Work 协作空间**：[`surveyView.vue`](../packages/workbench/src/collab/surveyView.vue) 在 CSV 之外新增「导入 `.xlsx`」与「导出 `.xlsx`」（「原始样本」Sheet + 带汇总公式的「统计概览」Sheet）；Excel 附件弹窗内联浏览。
3. **Coda Bot 对话**：`.xlsx` / `.csv` 链接与附件卡片呼出只读预览，可「在 Work 中编辑」或用系统默认应用打开。单元格详情随选格切换取消旧请求，获取新详情前清空旧公式和待选引用。引用方式见[总纲 §5.1](./codaDocsDesign.md#51-在-bot-预览中提问)。
4. **Agent 工具**：`docInspect`（Sheet 名、行列规模、表头预览、合并区与公式数、未重算单元格数）、`docRead`（按 Sheet 与区域读取格式化值与公式文本）、`docEdit`（批量写单元格 / 公式、设样式、增删行列，返回重算后的受影响值与未能重算的单元格）、`docCreate`（生成带表头样式、冻结首行、列宽自适应与汇总公式的 `.xlsx`）。

---

## 7. 验证与性能

### 7.1 仓库外基准与兼容性集

样本、驱动与基准放在维护者受控环境（总纲 §10）：
- **性能**：百万单元格首屏、10 万行含 `SUMIFS` / `VLOOKUP` 工作簿的单格增量重算、含 10 个图表的工作簿单格修改保存，按总纲 §7.3 的测量条件执行；紧凑存储的内存实测写回 §2.2；
- **公式兼容**：P0 全部函数的边界用例（空值、错误传播、文本转数字、闰年、1904 日期、循环引用、增删行列引用偏移、跨表引用、共享公式解散、`_xlfn.` 往返）；
- **往返**：保存后在 Microsoft Excel 中打开无修复提示，图表、条件格式、数据验证与宏保留，重算结果与 Excel 一致；含未支持函数的单元格缓存值不变。

### 7.2 后续优化

- 图表只读渲染（解析 `xl/charts/chartN.xml`，经 `render` 输出柱状 / 折线 / 饼图）；
- 条件格式可视化（色阶、数据条、公式规则）；
- P1 函数与动态数组溢出；
- 超大 CSV（> 500 MB）以行偏移索引只读浏览，不整表入内存。

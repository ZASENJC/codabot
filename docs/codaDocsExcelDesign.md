# Coda 原生 Excel 表格与公式引擎（D2：`codaDocs::excel` + `formula`）设计

> 状态（2026-12-11）：立项设计定稿，尚未开始实施（D2 规划中，前置依赖 [`codaDocsCoreDesign.md`](./codaDocsCoreDesign.md) D0）。本文档定义纯 Rust 高性能稀疏表格存储、多格式编解码、自研增量公式引擎、2D Canvas 虚拟视口前端编辑器与全仓集成方案。
> 权威边界：全局架构、自研与五端性能红线服从 [`docs/codaDocsDesign.md`](./codaDocsDesign.md)；通用底座（ZIP 直通写回、OOXML 壳层补丁、安全写回与二进制帧）服从 [`docs/codaDocsCoreDesign.md`](./codaDocsCoreDesign.md)；全仓规范服从 [`AGENTS.md`](../AGENTS.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. D2 目标范围与核心决策

电子表格是最能发挥纯 Rust 内存紧凑度与计算性能优势的文档形态。D2 的目标是做到 **「百万单元格秒开、60/120fps 流畅滚动、公式毫秒级增量重算、壳层保存不损图表样式、五端触控键鼠一致」**。

### 1.1 支持格式分层矩阵

| 层级 | 格式 | D2 支持能力 |
| --- | --- | --- |
| **一级原生直编** | `.xlsx`、`.xlsm` | 流式读取、完整样式/合并/冻结/筛选/公式编辑、实时增量重算、**OOXML 壳层增量写回**（保留原图表/透视表/条件格式/VBA 宏）、纯 Rust 高速生成新 `.xlsx` |
| **一级纯文本表格** | `.csv`、`.tsv` | 编码自动嗅探（UTF-8 / UTF-16 / GB18030）与分隔符识别、流式分块读写、支持在表格视图直编并一键另存为 `.xlsx` |
| **二级只读预览 + 一键升级** | `.xlsb`（BIFF12）、`.xls`（CFBF + BIFF8）、`.ods` | 纯 Rust 流式只读解析全部 Sheet、值、公式文本与基础样式，支持一键另存为 `.xlsx` 副本进入完整编辑 |

### 1.2 D2 关键决策（`CDE-D1` ～ `CDE-D8`）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `CDE-D1` | 64×64 分块稀疏网格存储 | 严禁使用二维稠密数组；所有工作表采用 `HashMap<(u32, u32), CellChunk>`（每块 64 行 × 64 列稀疏索引）+ 全局字符串驻留池 `StringPool` + 样式 ID 去重表，实现极低内存占用与 O(1) 视口切片 |
| `CDE-D2` | 纯 Rust 自研增量公式引擎 | 在 `crates/codaDocs/src/formula/` 自研 Pratt 解析器、紧凑字节码求值器、依赖图（DAG）与**脏单元格局部重算引擎**（架构参考 MIT/Apache-2.0 `IronCalc` 思路），支持循环引用检测与无依赖分支并行计算 |
| `CDE-D3` | OOXML 壳层增量补丁 + 高速新建分离 | 修改已有 `.xlsx`/`.xlsm` 走壳层增量写回（仅更新 dirty `sheetN.xml`、`sharedStrings.xml`、`styles.xml`、`calcChain.xml`，未改工作表、图表、透视表、宏直通保留）；从零新建/导出报表走流式 `xlsxWriter`（极致写入吞吐） |
| `CDE-D4` | 视口紧凑二进制切片协议 | 超过 256 单元格的视口请求直接走紧凑列式二进制帧（`application/octet-stream`），避免 WebView 构造数万个临时 JS 字符串与嵌套 JSON 对象 |
| `CDE-D5` | 前端 2D Canvas 虚拟视口网格 | `@coda/doc-editors/excel` 采用纯 2D Canvas 绘制网格、文字、合并区、边框、选区、冻结窗格四象限与填充柄，仅激活单个悬浮 `<input>` / 公式栏用于输入，稳定维持桌面 60–120fps / 移动 60fps |
| `CDE-D6` | 数字格式与本地化纯 Rust 实现 | 在 Rust 端自研 Excel Number Format（`#,##0.00`、`0.0%`、`yyyy-mm-dd`、`¥#,##0`、科学计数、分数、四段条件格式）格式化器，前端直接绘制格式化后的显示文本，保证导出与渲染口径一致 |
| `CDE-D7` | 数据安全与防公式注入 | CSV 导出默认开启可选防公式注入转义；解析 Excel 外部链接（`externalLinks`）与 `WEBSERVICE` 函数一律禁用自动联网，防止打开外部表格触发 SSRF / 数据外泄 |
| `CDE-D8` | 协作空间调研与 Agent 表格工具 | Work 协作空间调研模块新增「导入 `.xlsx`」与「导出 `.xlsx`」（含多 Sheet：原始样本 + 统计汇总）；原生 `docExcel*` 工具支持 Agent 精准读写区域、写入公式并拿重算结果、一键生成格式化 `.xlsx` 报表 |

---

## 2. 纯 Rust `codaDocs::excel` 存储与编解码架构

### 2.1 目录划分

```text
crates/codaDocs/src/
├── excel/
│   ├── mod.rs            # WorkbookSession 实现 DocSession、视口查询与撤销栈
│   ├── grid.rs           # 64×64 分块稀疏网格（ChunkGrid）、StringPool、合并区间索引
│   ├── style.rs          # 字体/填充/边框/对齐/数字格式去重表（StyleTable）
│   ├── numFmt.rs         # Excel 自定义数字格式解析与高速格式化器（含 1900 日期系统）
│   ├── xlsxReader.rs     # 流式读取 workbook/sheets/sharedStrings/styles（支持按 Sheet 懒加载）
│   ├── xlsxPatcher.rs    # 壳层增量写回（仅更新 dirty Sheet，保留图表/透视表/绘图/宏）
│   ├── xlsxWriter.rs     # 流式高性能新建/导出 .xlsx
│   ├── biffReader.rs     # 只读解析 .xls（CFBF + BIFF8）与 .xlsb（BIFF12 二进制流）
│   ├── odsCsv.rs         # .ods 只读解析与 .csv/.tsv 编码嗅探流式读写
│   └── wireFrame.rs      # 视口紧凑二进制帧编解码器
└── formula/
    ├── mod.rs            # FormulaEngine 门面：解析、依赖图维护、增量重算
    ├── lexer.rs          # 公式词法分析（支持跨表引用、转义 Sheet 名、结构化引用）
    ├── parser.rs         # Pratt 运算符优先级解析器 → 紧凑 AST / 字节码
    ├── graph.rs          # 单元格与区域依赖图（DAG、区间索引、脏传播、拓扑排序、环检测）
    ├── eval.rs           # 栈式求值器、Excel 类型强转与错误传播语义
    └── functions/        # 分域函数库（math、stat、logic、text、date、lookup、info）
```

### 2.2 极致紧凑内存模型（`grid.rs`）

为在桌面轻松承载 100 万+ 单元格、在移动端（≤ 96 MiB）流畅打开十万行报表，采用以下数据结构：

```rust
pub type StringId = u32;
pub type StyleId = u32;
pub type FormulaId = u32;

/// 紧凑单元格存储（16 字节对齐，无额外堆分配）
#[derive(Clone, Copy)]
pub enum CellValue {
    Empty,
    Number(f64),
    Bool(bool),
    SharedStr(StringId),       // 指向全局去重 StringPool（复用 sharedStrings）
    Error(CellError),          // #DIV/0!, #VALUE!, #REF!, #NAME?, #NUM!, #N/A, #NULL!, #CALC!
}

pub struct CellRecord {
    pub value: CellValue,              // 当前值或公式缓存值
    pub styleId: StyleId,              // 0 表示默认样式
    pub formulaId: Option<FormulaId>,  // 有公式时指向 FormulaStore
}

/// 64 × 64 稀疏分块：块内使用紧凑 Vec<(u16, CellRecord)>（按 localIdx = (r%64)*64 + (c%64) 排序）
/// 当块内填充率 > 45% 时自动升级为定长 Box<[CellRecord; 4096]> 消除二分查找开销。
pub enum CellChunk {
    Sparse(Vec<(u16, CellRecord)>),
    Dense(Box<[CellRecord; 4096]>),
}
```

关键性能设计：
- **按 Sheet 懒加载**：打开含 20 个工作簿的大 `.xlsx` 时，先只解析 `workbook.xml`、`styles.xml`、`sharedStrings.xml` 与当前激活的第一个 `sheet1.xml`，其余工作表在用户切换 Tab 或公式跨表引用时按需解压解析；
- **合并单元格区间索引**：每个 Sheet 的 `mergedCells` 建轻量空间网格桶索引，视口渲染与鼠标命中查询复杂度 O(1)；
- **筛选与排序视图映射**：排序与自动筛选（AutoFilter）在 `SheetView` 层维护 `visibleRows: Vec<u32>` 逻辑行号映射表，不物理搬移稀疏块，秒级响应十万行筛选与排序。

### 2.3 OOXML 壳层增量写回与新建导出

- **已有 `.xlsx`/`.xlsm` 增量写回（`xlsxPatcher.rs`）**：
  - 未修改过的 Sheet 对应 XML 文件由 `ZipPassthroughWriter` 原样直通拷贝；
  - 仅修改过的 Sheet 重建 `<sheetData>`、`<mergeCells>`、`<cols>` 与受影响的 `<dimension>`，同时**原样保留**该 Sheet XML 中未触碰的 `<conditionalFormatting>`、`<dataValidations>`、`<drawing>`、`<tableParts>`、`<autoFilter>`、`<pageSetup>` 与 `<extLst>`；
  - 同步增量追加 `xl/sharedStrings.xml` 新增字符串与 `xl/styles.xml` 新增样式，并在公式变更后正确标记或更新 `xl/calcChain.xml`；
  - 完整保留 `xl/charts/*`、`xl/pivotTables/*`、`xl/media/*` 与 `.xlsm` 的 `xl/vbaProject.bin`。
- **新建/导出 `.xlsx`（`xlsxWriter.rs`）**：直接流式写 XML 进 `ZipWriter`，支持批量写入百万行而不拼装巨型内存字符串（内存峰值恒定 < 16 MiB）。

---

## 3. 纯 Rust 自研公式引擎（`codaDocs::formula`）

### 3.1 解析、依赖图与增量重算流程

```mermaid
flowchart LR
  edit["单元格编辑<br/>setCell(B2, 120)"] --> dirty["标脏集合 DirtySet<br/>沿依赖 DAG 正向 BFS"]
  dirty --> cycle{"环检测<br/>Tarjan / 入度检查"}
  cycle -- "存在环" --> err["标记 #CYCLE! 或按迭代上限求值"]
  cycle -- "无环" --> topo["按拓扑层级分组<br/>Level 0 · Level 1 · ..."]
  topo --> eval["同层无依赖单元格并行求值<br/>(桌面多线程 / 移动单线程)"]
  eval --> patch["回写缓存值 & 推送受影响可视格增量"]
```

- **区域依赖索引（防 O(N) 爆炸）**：类似 `SUM(A1:A100000)` 的大区域公式**严禁逐单元格展开 10 万条依赖边**，改用「区域依赖表（Range Dependency Index）」，改写单元格 `(r, c)` 时先查直接依赖边，再查命中 `(r, c)` 的区域区间集合，使依赖图内存与构建耗时保持 O(公式数)。
- **Excel 兼容语义**：
  - 支持相对（`A1`）、绝对（`$A$1`）、混合（`$A1`、`A$1`）、整行/整列（`A:A`、`1:1`）与跨表（`'2026 Q4'!B2:D10`）引用；
  - 插入/删除行列时自动执行公式引用偏移重写（越界引用转为 `#REF!`）；
  - 精确兼容 Excel 1900 日期系统（含历史上 1900-02-29 偏移）与空单元格/文本/布尔隐式转换规则；
  - **外网函数隔离**：`WEBSERVICE`、`STOCKHISTORY`、`RTD` 等需外网或 COM 的函数返回明确错误提示，绝不发网络请求。

### 3.2 分批函数实现清单

| 批次 | 分类 | 核心函数清单（首期目标 ~160 个高频函数） |
| --- | --- | --- |
| **P0（D2 必达）** | 数学与三角 | `SUM`、`SUMIF`、`SUMIFS`、`SUMPRODUCT`、`ROUND`、`ROUNDUP`、`ROUNDDOWN`、`INT`、`ABS`、`MOD`、`POWER`、`SQRT`、`CEILING`、`FLOOR`、`MAX`、`MIN`、`RAND`、`RANDBETWEEN`、`SUBTOTAL` |
| **P0（D2 必达）** | 统计 | `AVERAGE`、`AVERAGEIF`、`AVERAGEIFS`、`COUNT`、`COUNTA`、`COUNTBLANK`、`COUNTIF`、`COUNTIFS`、`MEDIAN`、`STDEV.S`、`STDEV.P`、`VAR.S`、`RANK`、`LARGE`、`SMALL`、`PERCENTILE` |
| **P0（D2 必达）** | 逻辑与信息 | `IF`、`IFS`、`IFERROR`、`IFNA`、`AND`、`OR`、`NOT`、`XOR`、`SWITCH`、`TRUE`、`FALSE`、`ISBLANK`、`ISERROR`、`ISNA`、`ISNUMBER`、`ISTEXT`、`ISFORMULA` |
| **P0（D2 必达）** | 查找与引用 | `VLOOKUP`、`HLOOKUP`、`XLOOKUP`、`INDEX`、`MATCH`、`XMATCH`、`OFFSET`、`INDIRECT`、`ROW`、`COLUMN`、`ROWS`、`COLUMNS`、`CHOOSE`、`HYPERLINK` |
| **P0（D2 必达）** | 文本 | `CONCAT`、`CONCATENATE`、`TEXTJOIN`、`LEFT`、`RIGHT`、`MID`、`LEN`、`FIND`、`SEARCH`、`REPLACE`、`SUBSTITUTE`、`TRIM`、`CLEAN`、`UPPER`、`LOWER`、`PROPER`、`TEXT`、`VALUE`、`SPLIT` |
| **P0（D2 必达）** | 日期与时间 | `TODAY`、`NOW`、`DATE`、`TIME`、`YEAR`、`MONTH`、`DAY`、`HOUR`、`MINUTE`、`SECOND`、`WEEKDAY`、`DATEDIF`、`EDATE`、`EOMONTH`、`NETWORKDAYS`、`WORKDAY` |
| **P1（D2 后续优化）** | 财务与动态数组 | `PMT`、`PV`、`FV`、`NPV`、`IRR`、`XIRR`、`RATE`、`FILTER`、`SORT`、`UNIQUE`、`SEQUENCE`、`LET`、`LAMBDA` |

---

## 4. 高性能视口二进制切片与 Patch 协议

### 4.1 视口二进制帧（`POST /api/docs/readRange`）

请求：`{ sessionId, kind: "excelViewport", sheetId, rowStart, rowEnd, colStart, colEnd }`。

紧凑二进制响应布局（Little-Endian）：
1. **Header（24 B）**：魔数 `EXVP`、版本号、行范围、列范围、非空单元格数 `N`、合并区数 `M`、本地字符串表大小；
2. **行高/列宽段**：`rowHeights: [f32]`、`colWidths: [f32]`；
3. **合并区段**：`M × (r0: u32, c0: u32, r1: u32, c1: u32)`；
4. **局部去重字符串表**：本视口实际出现的格式化显示文本（UTF-8 连续拼接 + 偏移表）；
5. **非空单元格数组（列式/紧凑记录）**：`(relRow: u16, relCol: u16, flags: u8, styleId: u32, displayStrIdx: u32, rawValType: u8)`。

典型 60 行 × 25 列视口（1500 格）二进制帧仅 **10–30 KB**，前端 `DataView` 解码耗时 **< 0.5 ms**。

### 4.2 Excel Patch 操作清单（`POST /api/docs/patch`）

| `op` 类型 | 参数 | 说明 |
| --- | --- | --- |
| `excel.setCells` | `sheetId`、`edits: [{ row, col, input }]` | 批量写入字面值或 `=` 公式；触发增量重算并返回受影响可视格新值 |
| `excel.setStyle` | `sheetId`、`ranges`、`stylePatch` | 设置字体、字号、加粗/斜体、文字色、背景色、对齐、换行、边框、数字格式 |
| `excel.merge` / `excel.unmerge` | `sheetId`、`range` | 合并或取消合并单元格 |
| `excel.insertRows` / `deleteRows` | `sheetId`、`index`、`count` | 增删行并自动更新公式引用与合并区 |
| `excel.insertCols` / `deleteCols` | `sheetId`、`index`、`count` | 增删列并自动更新公式引用与合并区 |
| `excel.resize` | `sheetId`、`axis: "row" \| "col"`、`index`、`sizePx` | 调整行高或列宽 |
| `excel.sheetManage` | `action: "add" \| "rename" \| "delete" \| "reorder" \| "freeze"` | 管理工作表与冻结窗格 |
| `excel.sortFilter` | `sheetId`、`range`、`sortSpecs` / `filterPredicates` | 排序与筛选视图 |

---

## 5. 前端 2D Canvas 虚拟表格编辑器与五端适配

### 5.1 架构（`packages/docEditors/src/excel/`）

- `gridCanvas.ts`：核心纯 2D Canvas 渲染引擎（独立 `requestAnimationFrame` 脏重绘循环）：
  - **四象限冻结窗格绘制**：左上固定角、顶部冻结行、左侧冻结列、右下主滚动区分别裁剪绘制；
  - 精确绘制网格线、背景填充、合并单元格、文字溢出/自动换行/缩略省略、边框优先级、活动单元格外框、拖选高亮区与右下角拖拽填充柄（AutoFill）；
  - 文本测量宽度本地缓存，配合 `devicePixelRatio` 确保 HiDPI 视网膜屏文字锐利。
- `excelEditor.vue`：组合公式栏（名称框 `A1` + `fx` 输入框 + 公式引用高亮）、Canvas 网格主视口、唯一悬浮编辑框（双击或键入字符原地定位到单元格坐标）、底部多 Sheet 标签栏与状态栏（选区实时显示计数/求和/平均值）；
- **桌面交互**：完整键盘导航（方向键、`Tab`/`Enter`、`Cmd/Ctrl+方向` 跳边缘、`Shift` 扩选）、`Cmd/Ctrl+C/V/X`（支持与系统 Excel / WPS / Numbers 经 TSV + HTML 剪贴板互通）、`Cmd/Ctrl+Z/Y`（由 Rust 会话维护权威撤销重做栈）；
- **移动端触控适配（Android / iOS）**：
  - 单指惯性滚动、双指捏合缩放表格比例、点击选中单元格显示四角蓝色圆点拖动手柄扩选区域；
  - 双击或点击底部公式输入条呼出软键盘编辑（带快捷符号栏 `=` `+` `-` `*` `/` `(` `)` `:` `$`）；
  - 底部 Sheet 切换栏与抽屉式格式面板，热区 ≥ 44px。

### 5.2 薄扩展注册（`packages/ext/excel/`）

- 扩展 ID：`ext-excel`，声明支持后缀：`["xlsx", "xlsm", "xlsb", "xls", "ods", "csv"]`（`.csv` 在默认打开方式中支持用户在 `ext-excel` 表格视图与 `ext-txt` 纯文本视图间切换）。

---

## 6. 全仓集成清单

1. **Work 文件面板（`/workbench`）**：直接预览与编辑全部电子表格与 CSV；
2. **Work 协作空间（`/workspace`）**：
   - [`surveyView.vue`](../packages/workbench/src/collab/surveyView.vue) 在保留 CSV 的基础上新增「导入 `.xlsx`」与「导出 `.xlsx`」（含「原始样本」Sheet + 自动公式汇总的「统计概览」Sheet）；
   - 协作空间文档与调研中的 Excel 附件点击可直接在弹窗内联浏览；
3. **Coda Bot 对话（桌面 + 移动）**：点击对话里的 `.xlsx`/`.csv` 文件链接或附件卡片直接呼出 `@coda/doc-editors/excel` 预览与编辑；
4. **原生 Agent 工具（`documents` 工具组）**：
   - `docExcelInspect`（列出全部 Sheet 名、行列规模、表头行预览、合并区与公式数）；
   - `docExcelRead`（按 Sheet 与行列范围读取格式化值与公式文本）；
   - `docExcelEdit`（批量写入单元格/公式、设样式、增删行列，返回公式重算后的受影响值）；
   - `docExcelCreate`（直接生成带表头样式、冻结首行、自适应列宽、汇总公式的规范 `.xlsx`）。

---

## 7. 性能基准、测试集与后续优化路线

### 7.1 基准与回归测试

- **性能硬基准（`benches/excelBench.rs`）**：
  - 100 万单元格 `.xlsx` 首屏视口可见 ≤ 500 ms（桌面）/ ≤ 1000 ms（移动）；
  - 10 万行含 `SUMIFS`/`VLOOKUP` 工作簿单格修改增量重算 ≤ 16 ms（桌面）/ ≤ 32 ms（移动）；
  - 修改含 10 个原生图表的工作簿单个单元格并保存：写盘耗时 ≤ 80 ms，打开 Microsoft Excel 验证图表与格式零丢失、零报错。
- **公式兼容性测试集**：覆盖 P0 全部 ~160 个函数的边界用例（空值、错误传播、文本转数字、闰年日期、循环引用、插入行列引用偏移、跨表引用）。

### 7.2 后续专项优化方向

- **图表只读渲染**：解析 `xl/charts/chartN.xml` 经 `codaDocs::render` 输出柱状/折线/饼图原生预览层；
- **条件格式可视化**：支持色阶、数据条与基于公式的高亮规则渲染；
- **P1 公式扩展**：补齐动态数组溢出（Spill `#SPILL!`）、`LET`/`LAMBDA` 与财务/工程函数集；
- **超大规模 CSV 流式外存索引**：支持 > 500 MB 超大日志/数据 CSV 通过行偏移索引只读浏览而不整表入内存。

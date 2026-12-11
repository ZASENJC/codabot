//! 紧凑电子表格网格模型（`docs/codaDocsExcelDesign.md` §2.2，`CDE-D2`）。
//!
//! - `PackedCell` 严格 16 字节（编译期静态断言）：64 位 NaN-boxing 存值 + 32 位样式 ID + 32 位 `Option<NonZeroU32>` 公式 ID；
//! - 自适应分块：`64×64`（默认）或 `256×16`（窄表 ≤ 32 列），每块 4096 格，填充率 > 45% 自动从 `Sparse` 升级 `Dense`；
//! - 合并区网格桶索引（16×16 桶），命中与视口查询 O(1)；
//! - 字符串去重池与公式元数据表（含 `uncalculated` / `possiblyStale` / 原始缓存值，遵循 `CDE-D5`）。

use super::style::StyleTable;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    num::NonZeroU32,
    sync::Arc,
};

pub type StyleId = u32;
pub type FormulaId = NonZeroU32;
pub type StringId = u32;

/// 仅限 Excel 原生错误集合（`CDE-D6`），不发明 Excel 不存在的错误值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ExcelError {
    Div0 = 0,
    Value = 1,
    Ref = 2,
    Name = 3,
    Num = 4,
    Na = 5,
    Null = 6,
    Spill = 7,
    Calc = 8,
}

impl ExcelError {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Na => "#N/A",
            Self::Null => "#NULL!",
            Self::Spill => "#SPILL!",
            Self::Calc => "#CALC!",
        }
    }

    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "#DIV/0!" => Some(Self::Div0),
            "#VALUE!" => Some(Self::Value),
            "#REF!" => Some(Self::Ref),
            "#NAME?" => Some(Self::Name),
            "#NUM!" => Some(Self::Num),
            "#N/A" | "#N/A!" => Some(Self::Na),
            "#NULL!" => Some(Self::Null),
            "#SPILL!" => Some(Self::Spill),
            "#CALC!" => Some(Self::Calc),
            _ => None,
        }
    }

    pub fn fromCode(code: u8) -> Self {
        match code {
            0 => Self::Div0,
            1 => Self::Value,
            2 => Self::Ref,
            3 => Self::Name,
            4 => Self::Num,
            5 => Self::Na,
            6 => Self::Null,
            7 => Self::Spill,
            8 => Self::Calc,
            _ => Self::Value,
        }
    }
}

// IEEE-754 负 quiet NaN 高 16 位标签（0xFFF9..=0xFFFC），永不与合法有限 f64 或 ±Inf 碰撞。
const qnanTagMask: u64 = 0xFFFF_0000_0000_0000;
const tagEmpty: u64 = 0xFFF9_0000_0000_0000;
const tagBool: u64 = 0xFFFA_0000_0000_0000;
const tagStr: u64 = 0xFFFB_0000_0000_0000;
const tagErr: u64 = 0xFFFC_0000_0000_0000;

/// 严格 16 字节紧凑单元格记录（`CDE-D2`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedCell {
    pub bits: u64,
    pub style: StyleId,
    pub formula: Option<FormulaId>,
}

const _: () = assert!(core::mem::size_of::<PackedCell>() == 16);

impl Default for PackedCell {
    fn default() -> Self {
        Self::empty()
    }
}

impl PackedCell {
    pub const fn empty() -> Self {
        Self {
            bits: tagEmpty,
            style: 0,
            formula: None,
        }
    }

    pub const fn emptyWithStyle(style: StyleId) -> Self {
        Self {
            bits: tagEmpty,
            style,
            formula: None,
        }
    }

    pub fn number(val: f64, style: StyleId, formula: Option<FormulaId>) -> Self {
        if !val.is_finite() {
            return Self::error(ExcelError::Num, style, formula);
        }
        let clean = if val == 0.0 { 0.0 } else { val };
        Self {
            bits: clean.to_bits(),
            style,
            formula,
        }
    }

    pub const fn boolean(val: bool, style: StyleId, formula: Option<FormulaId>) -> Self {
        Self {
            bits: tagBool | (val as u64),
            style,
            formula,
        }
    }

    pub const fn stringId(id: StringId, style: StyleId, formula: Option<FormulaId>) -> Self {
        Self {
            bits: tagStr | (id as u64),
            style,
            formula,
        }
    }

    pub const fn error(err: ExcelError, style: StyleId, formula: Option<FormulaId>) -> Self {
        Self {
            bits: tagErr | (err as u64),
            style,
            formula,
        }
    }

    pub const fn isEmpty(self) -> bool {
        self.bits == tagEmpty
    }

    pub const fn isTriviallyEmpty(self) -> bool {
        self.bits == tagEmpty && self.style == 0 && self.formula.is_none()
    }

    pub fn kind(self) -> RawValType {
        match self.bits & qnanTagMask {
            tagEmpty => RawValType::Empty,
            tagBool => RawValType::Bool,
            tagStr => RawValType::String,
            tagErr => RawValType::Error,
            _ => RawValType::Number,
        }
    }

    pub fn asNumber(self) -> Option<f64> {
        if matches!(
            self.bits & qnanTagMask,
            tagEmpty | tagBool | tagStr | tagErr
        ) {
            None
        } else {
            Some(f64::from_bits(self.bits))
        }
    }

    pub fn asBool(self) -> Option<bool> {
        if (self.bits & qnanTagMask) == tagBool {
            Some((self.bits & 1) != 0)
        } else {
            None
        }
    }

    pub fn asStringId(self) -> Option<StringId> {
        if (self.bits & qnanTagMask) == tagStr {
            Some(self.bits as u32)
        } else {
            None
        }
    }

    pub fn asError(self) -> Option<ExcelError> {
        if (self.bits & qnanTagMask) == tagErr {
            Some(ExcelError::fromCode(self.bits as u8))
        } else {
            None
        }
    }

    pub fn withValueBits(mut self, other: Self) -> Self {
        self.bits = other.bits;
        self
    }

    pub fn unpack(self, pool: &StringPool) -> CellValue {
        match self.bits & qnanTagMask {
            tagEmpty => CellValue::Empty,
            tagBool => CellValue::Bool((self.bits & 1) != 0),
            tagStr => CellValue::Text(pool.get(self.bits as u32).to_owned()),
            tagErr => CellValue::Error(ExcelError::fromCode(self.bits as u8)),
            _ => CellValue::Number(f64::from_bits(self.bits)),
        }
    }
}

/// 供视口二进制帧（`EXVP`）使用的单元格值类型标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RawValType {
    Empty = 0,
    Number = 1,
    String = 2,
    Bool = 3,
    Error = 4,
}

/// 解包后的单元格值，供公式引擎与 JSON 序列化使用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum CellValue {
    Empty,
    Number(f64),
    Bool(bool),
    Text(String),
    Error(ExcelError),
}

impl CellValue {
    pub fn pack(&self, pool: &mut StringPool, style: StyleId, formula: Option<FormulaId>) -> PackedCell {
        match self {
            Self::Empty => PackedCell {
                bits: tagEmpty,
                style,
                formula,
            },
            Self::Number(n) => PackedCell::number(*n, style, formula),
            Self::Bool(b) => PackedCell::boolean(*b, style, formula),
            Self::Text(s) => PackedCell::stringId(pool.intern(s), style, formula),
            Self::Error(e) => PackedCell::error(*e, style, formula),
        }
    }

    pub fn asDisplayFallback(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
            Self::Text(s) => s.clone(),
            Self::Error(e) => e.asStr().to_owned(),
        }
    }
}

/// 字符串去重池（索引 0 恒为空串）。
#[derive(Debug, Clone)]
pub struct StringPool {
    items: Vec<Arc<str>>,
    index: HashMap<Arc<str>, StringId>,
}

impl Default for StringPool {
    fn default() -> Self {
        let empty: Arc<str> = Arc::from("");
        let mut index = HashMap::new();
        index.insert(Arc::clone(&empty), 0);
        Self {
            items: vec![empty],
            index,
        }
    }
}

impl StringPool {
    pub fn intern(&mut self, s: &str) -> StringId {
        if s.is_empty() {
            return 0;
        }
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = self.items.len() as StringId;
        let arc: Arc<str> = Arc::from(s);
        self.items.push(Arc::clone(&arc));
        self.index.insert(arc, id);
        id
    }

    pub fn get(&self, id: StringId) -> &str {
        self.items.get(id as usize).map(Arc::as_ref).unwrap_or("")
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn isEmpty(&self) -> bool {
        self.items.len() <= 1
    }
}

/// 矩形区域（0 基闭区间 `[r0..=r1] × [c0..=c1]`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellRange {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}

impl CellRange {
    pub fn normalized(r0: u32, c0: u32, r1: u32, c1: u32) -> Self {
        Self {
            r0: r0.min(r1),
            c0: c0.min(c1),
            r1: r0.max(r1),
            c1: c0.max(c1),
        }
    }

    pub fn contains(self, r: u32, c: u32) -> bool {
        r >= self.r0 && r <= self.r1 && c >= self.c0 && c <= self.c1
    }

    pub fn intersects(self, other: Self) -> bool {
        self.r0 <= other.r1 && self.r1 >= other.r0 && self.c0 <= other.c1 && self.c1 >= other.c0
    }

    pub fn toA1(self) -> String {
        if self.r0 == self.r1 && self.c0 == self.c1 {
            formatCellRef(self.r0, self.c0)
        } else {
            format!(
                "{}:{}",
                formatCellRef(self.r0, self.c0),
                formatCellRef(self.r1, self.c1)
            )
        }
    }
}

/// 原样保留的原始 XML 缓存值（用于 `CDE-D5` 未支持公式写回时不覆盖 `<v>`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedXmlValue {
    pub cellTypeAttr: Option<String>,
    pub rawV: Option<String>,
}

/// 公式表条目。
#[derive(Debug, Clone)]
pub struct FormulaEntry {
    /// 展示与求值用公式文本（不含前导 `=`，已剥离 `_xlfn.` / `_xlws.` 前缀）。
    pub source: String,
    /// 是否是数组公式（`t="array"`）。
    pub isArray: bool,
    /// 数组公式覆盖区域。
    pub arrayRef: Option<CellRange>,
    /// 所属共享公式组编号（解散后置 `None`）。
    pub sharedGroup: Option<u32>,
    /// `CDE-D5`：用到未支持函数 / 外部链接 / 联网函数时为 `true`，保留原缓存值。
    pub uncalculated: bool,
    /// `CDE-D5`：直接或间接依赖 `uncalculated` 单元格时为 `true`。
    pub possiblyStale: bool,
    /// 参与循环引用时为 `true`（`CDE-D6` 不发明新错误值，仅标记提示）。
    pub circular: bool,
    /// 来自磁盘 XML 的原始 `<v>` 与 `t` 属性，写回未重算单元格时原样输出。
    pub cachedRawValue: Option<CachedXmlValue>,
    /// 是否已在会话中被编辑（影响是否需要按公式表加回 `_xlfn.` 并重写 `<f>`）。
    pub modified: bool,
}

/// 1 基索引的公式表（`FormulaId = NonZeroU32`）。
#[derive(Debug, Clone, Default)]
pub struct FormulaTable {
    entries: Vec<FormulaEntry>,
}

impl FormulaTable {
    pub fn insert(&mut self, entry: FormulaEntry) -> FormulaId {
        self.entries.push(entry);
        NonZeroU32::new(self.entries.len() as u32).expect("formula id nonzero")
    }

    pub fn get(&self, id: FormulaId) -> Option<&FormulaEntry> {
        self.entries.get(id.get() as usize - 1)
    }

    pub fn getMut(&mut self, id: FormulaId) -> Option<&mut FormulaEntry> {
        self.entries.get_mut(id.get() as usize - 1)
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn isEmpty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 共享公式组记录（用于在任一成员编辑时解散整组，`CDE-D6`）。
#[derive(Debug, Clone)]
pub struct SharedFormulaGroup {
    pub si: u32,
    pub masterRow: u32,
    pub masterCol: u32,
    pub masterFormula: String,
    pub range: Option<CellRange>,
    pub members: Vec<(u32, u32)>,
}

/// 自适应分块形状（每块 4096 格，`CDE-D2`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkShape {
    /// 默认宽表：`64 × 64`。
    Square64,
    /// 窄表（列数 ≤ 32）：`256 × 16`，提高稠密块占比。
    Narrow256x16,
}

impl ChunkShape {
    pub const chunkCells: usize = 4096;
    /// 稠密升级阈值：填充率 > 45%（1843 格）。
    pub const denseThreshold: usize = 1843;

    pub const fn rows(self) -> u32 {
        match self {
            Self::Square64 => 64,
            Self::Narrow256x16 => 256,
        }
    }

    pub const fn cols(self) -> u32 {
        match self {
            Self::Square64 => 64,
            Self::Narrow256x16 => 16,
        }
    }

    pub const fn chunkKey(self, r: u32, c: u32) -> (u32, u32) {
        (r / self.rows(), c / self.cols())
    }

    pub const fn localIndex(self, r: u32, c: u32) -> u16 {
        let lr = r % self.rows();
        let lc = c % self.cols();
        (lr * self.cols() + lc) as u16
    }

    pub const fn globalCoords(self, chunkRow: u32, chunkCol: u32, local: u16) -> (u32, u32) {
        let cols = self.cols();
        let lr = (local as u32) / cols;
        let lc = (local as u32) % cols;
        (chunkRow * self.rows() + lr, chunkCol * cols + lc)
    }
}

/// 稀疏 / 稠密自适应分块。
#[derive(Debug, Clone)]
pub enum CellChunk {
    Sparse(Vec<(u16, PackedCell)>),
    Dense(Box<[PackedCell]>),
}

impl Default for CellChunk {
    fn default() -> Self {
        Self::Sparse(Vec::new())
    }
}

impl CellChunk {
    pub fn get(&self, local: u16) -> PackedCell {
        match self {
            Self::Sparse(vec) => vec
                .binary_search_by_key(&local, |&(idx, _)| idx)
                .map(|pos| vec[pos].1)
                .unwrap_or_else(|_| PackedCell::empty()),
            Self::Dense(slice) => slice[local as usize],
        }
    }

    pub fn set(&mut self, local: u16, cell: PackedCell) {
        match self {
            Self::Sparse(vec) => match vec.binary_search_by_key(&local, |&(idx, _)| idx) {
                Ok(pos) => {
                    if cell.isTriviallyEmpty() {
                        vec.remove(pos);
                    } else {
                        vec[pos].1 = cell;
                    }
                }
                Err(pos) => {
                    if cell.isTriviallyEmpty() {
                        return;
                    }
                    vec.insert(pos, (local, cell));
                    if vec.len() > ChunkShape::denseThreshold {
                        let mut dense = vec![PackedCell::empty(); ChunkShape::chunkCells]
                            .into_boxed_slice();
                        for &(idx, c) in vec.iter() {
                            dense[idx as usize] = c;
                        }
                        *self = Self::Dense(dense);
                    }
                }
            },
            Self::Dense(slice) => {
                slice[local as usize] = cell;
            }
        }
    }

    pub fn isEmpty(&self) -> bool {
        match self {
            Self::Sparse(vec) => vec.is_empty(),
            Self::Dense(slice) => slice.iter().all(|c| c.isTriviallyEmpty()),
        }
    }

    pub fn iterNonEmpty(&self, mut f: impl FnMut(u16, PackedCell)) {
        match self {
            Self::Sparse(vec) => {
                for &(idx, cell) in vec {
                    if !cell.isTriviallyEmpty() {
                        f(idx, cell);
                    }
                }
            }
            Self::Dense(slice) => {
                for (idx, &cell) in slice.iter().enumerate() {
                    if !cell.isTriviallyEmpty() {
                        f(idx as u16, cell);
                    }
                }
            }
        }
    }
}

/// 合并单元格网格桶索引（16×16 桶），命中与视口查询 O(1)。
#[derive(Debug, Clone, Default)]
pub struct MergeIndex {
    ranges: Vec<CellRange>,
    buckets: HashMap<(u32, u32), Vec<usize>>,
}

impl MergeIndex {
    const bucketSize: u32 = 16;

    pub fn ranges(&self) -> &[CellRange] {
        &self.ranges
    }

    pub fn add(&mut self, range: CellRange) {
        let norm = CellRange::normalized(range.r0, range.c0, range.r1, range.c1);
        if norm.r0 == norm.r1 && norm.c0 == norm.c1 {
            return;
        }
        // 移除与之重叠的旧合并区，防止产生冲突合并
        if self.ranges.iter().any(|existing| existing.intersects(norm)) {
            self.ranges.retain(|existing| !existing.intersects(norm));
            self.ranges.push(norm);
            self.rebuildBuckets();
            return;
        }
        let idx = self.ranges.len();
        self.ranges.push(norm);
        self.indexRange(idx, norm);
    }

    pub fn removeIntersecting(&mut self, range: CellRange) -> bool {
        let before = self.ranges.len();
        self.ranges.retain(|r| !r.intersects(range));
        if self.ranges.len() != before {
            self.rebuildBuckets();
            true
        } else {
            false
        }
    }

    pub fn setAll(&mut self, ranges: Vec<CellRange>) {
        self.ranges = ranges;
        self.rebuildBuckets();
    }

    pub fn hit(&self, r: u32, c: u32) -> Option<CellRange> {
        let key = (r / Self::bucketSize, c / Self::bucketSize);
        let indices = self.buckets.get(&key)?;
        for &idx in indices {
            if let Some(&rng) = self.ranges.get(idx)
                && rng.contains(r, c)
            {
                return Some(rng);
            }
        }
        None
    }

    pub fn inViewport(&self, viewport: CellRange) -> Vec<CellRange> {
        let br0 = viewport.r0 / Self::bucketSize;
        let br1 = viewport.r1 / Self::bucketSize;
        let bc0 = viewport.c0 / Self::bucketSize;
        let bc1 = viewport.c1 / Self::bucketSize;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for br in br0..=br1 {
            for bc in bc0..=bc1 {
                if let Some(indices) = self.buckets.get(&(br, bc)) {
                    for &idx in indices {
                        if seen.insert(idx)
                            && let Some(&rng) = self.ranges.get(idx)
                            && rng.intersects(viewport)
                        {
                            out.push(rng);
                        }
                    }
                }
            }
        }
        out
    }

    fn indexRange(&mut self, idx: usize, rng: CellRange) {
        let br0 = rng.r0 / Self::bucketSize;
        let br1 = rng.r1 / Self::bucketSize;
        let bc0 = rng.c0 / Self::bucketSize;
        let bc1 = rng.c1 / Self::bucketSize;
        for br in br0..=br1 {
            for bc in bc0..=bc1 {
                self.buckets.entry((br, bc)).or_default().push(idx);
            }
        }
    }

    fn rebuildBuckets(&mut self) {
        self.buckets.clear();
        for idx in 0..self.ranges.len() {
            let rng = self.ranges[idx];
            self.indexRange(idx, rng);
        }
    }
}

/// 自动筛选状态。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoFilterState {
    pub range: CellRange,
    pub predicates: Vec<FilterPredicate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterPredicate {
    pub colOffset: u32,
    #[serde(default)]
    pub allowedValues: Vec<String>,
    #[serde(default)]
    pub contains: Option<String>,
}

/// 排序规则。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortSpec {
    pub colOffset: u32,
    #[serde(default)]
    pub descending: bool,
}

/// Excel 结构化表格定义（`xl/tables/tableN.xml`），支持 `TableName[ColumnName]` 结构化引用。
#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub sheetIndex: usize,
    pub range: CellRange,
    pub headerRows: u32,
    pub totalsRows: u32,
    pub columns: Vec<String>,
}

/// 单个工作表状态。
#[derive(Debug, Clone)]
pub struct SheetGrid {
    pub id: String,
    pub name: String,
    pub sheetIdNum: u32,
    pub relId: Option<String>,
    pub partPath: Option<String>,
    pub hidden: bool,
    pub loaded: bool,
    pub shape: ChunkShape,
    pub chunks: HashMap<(u32, u32), CellChunk>,
    /// 已使用的最大行号（0 基，无单元格时为 0）。
    pub maxRow: u32,
    /// 已使用的最大列号（0 基，无单元格时为 0）。
    pub maxCol: u32,
    pub hasAnyCell: bool,
    /// 行高（单位：pt）。
    pub rowHeights: BTreeMap<u32, f32>,
    /// 列宽（单位：px，打开时由 Excel 字符宽度换算，写回时再换回）。
    pub colWidthsPx: BTreeMap<u32, f32>,
    pub defaultRowHeightPt: f32,
    pub defaultColWidthPx: f32,
    pub hiddenRows: BTreeSet<u32>,
    pub hiddenCols: BTreeSet<u32>,
    pub freezeRows: u32,
    pub freezeCols: u32,
    pub merges: MergeIndex,
    pub comments: HashMap<(u32, u32), String>,
    /// 原 `sheetN.xml` 中各行（0 基行号）的 `<row>...</row>` 字节区间，供按行局部写回。
    pub rowSpans: BTreeMap<u32, (usize, usize)>,
    /// 会话内被动过的 0 基行号集合。
    pub dirtyRows: BTreeSet<u32>,
    /// 是否发生了影响结构（合并区、冻结窗格、行列增删、排序、筛选、行高列宽）的修改。
    pub structuralDirty: bool,
    /// 共享公式组表。
    pub sharedGroups: HashMap<u32, SharedFormulaGroup>,
    pub autoFilter: Option<AutoFilterState>,
    /// 会话内视图行映射（排序后视图行 → 物理行），保存时按 Excel 语义物理重排。
    pub viewRowMap: Option<Vec<u32>>,
}

impl SheetGrid {
    pub fn new(id: String, name: String, sheetIdNum: u32, shape: ChunkShape) -> Self {
        Self {
            id,
            name,
            sheetIdNum,
            relId: None,
            partPath: None,
            hidden: false,
            loaded: true,
            shape,
            chunks: HashMap::new(),
            maxRow: 0,
            maxCol: 0,
            hasAnyCell: false,
            rowHeights: BTreeMap::new(),
            colWidthsPx: BTreeMap::new(),
            defaultRowHeightPt: 18.0,
            defaultColWidthPx: 88.0,
            hiddenRows: BTreeSet::new(),
            hiddenCols: BTreeSet::new(),
            freezeRows: 0,
            freezeCols: 0,
            merges: MergeIndex::default(),
            comments: HashMap::new(),
            rowSpans: BTreeMap::new(),
            dirtyRows: BTreeSet::new(),
            structuralDirty: false,
            sharedGroups: HashMap::new(),
            autoFilter: None,
            viewRowMap: None,
        }
    }

    pub fn getCell(&self, r: u32, c: u32) -> PackedCell {
        let key = self.shape.chunkKey(r, c);
        let Some(chunk) = self.chunks.get(&key) else {
            return PackedCell::empty();
        };
        chunk.get(self.shape.localIndex(r, c))
    }

    pub fn setCell(&mut self, r: u32, c: u32, cell: PackedCell) {
        let key = self.shape.chunkKey(r, c);
        let local = self.shape.localIndex(r, c);
        if cell.isTriviallyEmpty() {
            if let Some(chunk) = self.chunks.get_mut(&key) {
                chunk.set(local, cell);
                if chunk.isEmpty() {
                    self.chunks.remove(&key);
                }
            }
            return;
        }
        let chunk = self.chunks.entry(key).or_default();
        chunk.set(local, cell);
        if !self.hasAnyCell {
            self.hasAnyCell = true;
            self.maxRow = r;
            self.maxCol = c;
        } else {
            if r > self.maxRow {
                self.maxRow = r;
            }
            if c > self.maxCol {
                self.maxCol = c;
            }
        }
    }

    pub fn rowCount(&self) -> u32 {
        if self.hasAnyCell { self.maxRow + 1 } else { 0 }
    }

    pub fn colCount(&self) -> u32 {
        if self.hasAnyCell { self.maxCol + 1 } else { 0 }
    }

    pub fn rowHeightPx(&self, r: u32) -> f32 {
        if self.hiddenRows.contains(&r) {
            return 0.0;
        }
        let pt = self
            .rowHeights
            .get(&r)
            .copied()
            .unwrap_or(self.defaultRowHeightPt);
        (pt * (96.0 / 72.0)).max(16.0)
    }

    pub fn colWidthPx(&self, c: u32) -> f32 {
        if self.hiddenCols.contains(&c) {
            return 0.0;
        }
        self.colWidthsPx
            .get(&c)
            .copied()
            .unwrap_or(self.defaultColWidthPx)
            .max(24.0)
    }

    pub fn physicalRow(&self, viewRow: u32) -> u32 {
        if let Some(map) = &self.viewRowMap
            && let Some(&phys) = map.get(viewRow as usize)
        {
            return phys;
        }
        viewRow
    }

    /// 迭代指定视口矩形内的全部非空单元格（按物理坐标）。
    pub fn iterRangeNonEmpty(
        &self,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        mut f: impl FnMut(u32, u32, PackedCell),
    ) {
        if r0 > r1 || c0 > c1 || self.chunks.is_empty() {
            return;
        }
        let (cr0, cc0) = self.shape.chunkKey(r0, c0);
        let (cr1, cc1) = self.shape.chunkKey(r1, c1);
        for cr in cr0..=cr1 {
            for cc in cc0..=cc1 {
                if let Some(chunk) = self.chunks.get(&(cr, cc)) {
                    chunk.iterNonEmpty(|local, cell| {
                        let (r, c) = self.shape.globalCoords(cr, cc, local);
                        if r >= r0 && r <= r1 && c >= c0 && c <= c1 {
                            f(r, c, cell);
                        }
                    });
                }
            }
        }
    }

    /// 迭代整张表全部非空单元格（用于建图、搜索与写出）。
    pub fn iterAllNonEmpty(&self, mut f: impl FnMut(u32, u32, PackedCell)) {
        for (&(cr, cc), chunk) in &self.chunks {
            chunk.iterNonEmpty(|local, cell| {
                let (r, c) = self.shape.globalCoords(cr, cc, local);
                f(r, c, cell);
            });
        }
    }

    /// 收集指定行上的全部非空单元格（按列升序），供按行局部写回。
    pub fn collectRowCells(&self, r: u32) -> Vec<(u32, PackedCell)> {
        if !self.hasAnyCell || r > self.maxRow {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.iterRangeNonEmpty(r, r, 0, self.maxCol, |_, c, cell| {
            out.push((c, cell));
        });
        out.sort_unstable_by_key(|&(c, _)| c);
        out
    }

    /// 统计当前工作表单元格总数与公式数。
    pub fn stats(&self, formulas: &FormulaTable) -> SheetStats {
        let mut cellCount = 0usize;
        let mut formulaCount = 0usize;
        let mut uncalculatedCount = 0usize;
        self.iterAllNonEmpty(|_, _, cell| {
            if !cell.isEmpty() || cell.formula.is_some() {
                cellCount += 1;
            }
            if let Some(fid) = cell.formula {
                formulaCount += 1;
                if formulas.get(fid).is_some_and(|e| e.uncalculated) {
                    uncalculatedCount += 1;
                }
            }
        });
        SheetStats {
            cellCount,
            formulaCount,
            uncalculatedCount,
        }
    }

    /// 重建 `maxRow` / `maxCol` / `hasAnyCell`（删行删列后调用）。
    pub fn recomputeBounds(&mut self) {
        let mut has = false;
        let mut mr = 0u32;
        let mut mc = 0u32;
        self.iterAllNonEmpty(|r, c, _| {
            has = true;
            if r > mr {
                mr = r;
            }
            if c > mc {
                mc = c;
            }
        });
        self.hasAnyCell = has;
        self.maxRow = mr;
        self.maxCol = mc;
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SheetStats {
    pub cellCount: usize,
    pub formulaCount: usize,
    pub uncalculatedCount: usize,
}

/// 工作簿内存总模型。
#[derive(Debug, Clone)]
pub struct WorkbookModel {
    pub sheets: Vec<SheetGrid>,
    pub activeSheet: usize,
    pub strings: StringPool,
    pub styles: StyleTable,
    pub formulas: FormulaTable,
    pub definedNames: BTreeMap<String, String>,
    pub tables: Vec<TableDef>,
    pub date1904: bool,
    pub iterativeCalc: bool,
    pub iterativeMaxCount: u32,
    pub iterativeMaxChange: f64,
    pub sourceFormat: String,
    pub readOnly: bool,
    pub readOnlyReason: Option<String>,
    /// 原始磁盘字节（供次级 Sheet 懒加载与按行局部写回使用）。
    pub originalBytes: Option<Vec<u8>>,
    /// 原 `sharedStrings.xml` 的索引映射表（供次级 Sheet 懒加载使用）。
    pub sharedStringsRaw: Vec<String>,
    pub csvDelimiter: char,
    pub csvEncoding: String,
    /// 是否修改过公式或公式输入，写回时触发删除 `calcChain.xml` 并置 `fullCalcOnLoad="1"`（`CDE-D4`）。
    pub formulaTouched: bool,
    /// 工作表增删改名/重排标志，写回时需同步 `workbook.xml`。
    pub workbookMetaDirty: bool,
    /// 是否包含 VBA 宏（`.xlsm`）。
    pub hasVbaProject: bool,
}

impl Default for WorkbookModel {
    fn default() -> Self {
        Self {
            sheets: vec![SheetGrid::new(
                "sheet1".to_owned(),
                "Sheet1".to_owned(),
                1,
                ChunkShape::Narrow256x16,
            )],
            activeSheet: 0,
            strings: StringPool::default(),
            styles: StyleTable::default(),
            formulas: FormulaTable::default(),
            definedNames: BTreeMap::new(),
            tables: Vec::new(),
            date1904: false,
            iterativeCalc: false,
            iterativeMaxCount: 100,
            iterativeMaxChange: 0.001,
            sourceFormat: "xlsx".to_owned(),
            readOnly: false,
            readOnlyReason: None,
            originalBytes: None,
            sharedStringsRaw: Vec::new(),
            csvDelimiter: ',',
            csvEncoding: "utf-8".to_owned(),
            formulaTouched: false,
            workbookMetaDirty: false,
            hasVbaProject: false,
        }
    }
}

impl WorkbookModel {
    pub fn findSheetIndex(&self, sheetIdOrName: &str) -> Option<usize> {
        self.sheets
            .iter()
            .position(|s| s.id == sheetIdOrName)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|s| s.name.eq_ignore_ascii_case(sheetIdOrName))
            })
    }

    pub fn nextSheetIdNum(&self) -> u32 {
        self.sheets
            .iter()
            .map(|s| s.sheetIdNum)
            .max()
            .unwrap_or(0)
            + 1
    }
}

// ---------------------------------------------------------------------------
// A1 坐标换算工具
// ---------------------------------------------------------------------------

/// 0 基列号转 Excel 列字母（0 → `"A"`, 25 → `"Z"`, 26 → `"AA"`）。
pub fn colIndexToLetters(mut col: u32) -> String {
    let mut chars = Vec::with_capacity(4);
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.reverse();
    chars.into_iter().collect()
}

/// Excel 列字母转 0 基列号（`"A"` → `0`, `"XFD"` → `16383`）。
pub fn lettersToColIndex(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut acc = 0u32;
    for b in letters.bytes() {
        let up = b.to_ascii_uppercase();
        if !up.is_ascii_uppercase() {
            return None;
        }
        acc = acc * 26 + u32::from(up - b'A' + 1);
    }
    let col = acc.checked_sub(1)?;
    if col > 16_383 {
        return None;
    }
    Some(col)
}

/// 0 基 `(row, col)` 转 A1 引用字符串（如 `(0, 0)` → `"A1"`）。
pub fn formatCellRef(row: u32, col: u32) -> String {
    format!("{}{}", colIndexToLetters(col), row + 1)
}

/// 解析 A1 引用（允许可选 `$` 绝对标志），返回 `(row, col, absRow, absCol)`（均 0 基）。
pub fn parseCellRefDetailed(raw: &str) -> Option<(u32, u32, bool, bool)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    let absCol = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let colStart = i;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    if i == colStart {
        return None;
    }
    let col = lettersToColIndex(&s[colStart..i])?;
    let absRow = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let rowStart = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == rowStart || i != bytes.len() {
        return None;
    }
    let row1: u32 = s[rowStart..i].parse().ok()?;
    if row1 == 0 || row1 > 1_048_576 {
        return None;
    }
    Some((row1 - 1, col, absRow, absCol))
}

/// 解析 A1 单元格引用，返回 0 基 `(row, col)`。
pub fn parseCellRef(raw: &str) -> Option<(u32, u32)> {
    parseCellRefDetailed(raw).map(|(r, c, _, _)| (r, c))
}

/// 解析 A1 区域引用（如 `"A1:D10"` 或单格 `"B2"`）。
pub fn parseRangeRef(raw: &str) -> Option<CellRange> {
    let trimmed = raw.trim();
    if let Some((a, b)) = trimmed.split_once(':') {
        let (r0, c0) = parseCellRef(a)?;
        let (r1, c1) = parseCellRef(b)?;
        Some(CellRange::normalized(r0, c0, r1, c1))
    } else {
        let (r, c) = parseCellRef(trimmed)?;
        Some(CellRange {
            r0: r,
            c0: c,
            r1: r,
            c1: c,
        })
    }
}

/// 将共享公式主单元格文本按 `(dRow, dCol)` 平移所有非绝对 A1 引用。
pub fn shiftFormulaRelative(formula: &str, dRow: i64, dCol: i64) -> String {
    if dRow == 0 && dCol == 0 {
        return formula.to_owned();
    }
    shiftFormulaReferences(formula, |r, c, absR, absC| {
        let nr = if absR { r as i64 } else { r as i64 + dRow };
        let nc = if absC { c as i64 } else { c as i64 + dCol };
        if !(0..=1_048_575).contains(&nr) || !(0..=16_383).contains(&nc) {
            None
        } else {
            Some((nr as u32, nc as u32))
        }
    })
}

/// 通用公式 A1 引用重写器（跳过字符串字面量、引号工作表名与外部工作簿引用）。
pub fn shiftFormulaReferences(
    formula: &str,
    mut mapper: impl FnMut(u32, u32, bool, bool) -> Option<(u32, u32)>,
) -> String {
    shiftFormulaReferencesWithSheet(formula, |_sheet, r, c, absR, absC| {
        mapper(r, c, absR, absC)
    })
}

/// 带工作表上下文的公式 A1 引用重写器：`sheetOpt == None` 表示本表引用，`Some(name)` 表示跨表引用；外部工作簿引用 `[book]Sheet!A1` 原样保留。
pub fn shiftFormulaReferencesWithSheet(
    formula: &str,
    mut mapper: impl FnMut(Option<&str>, u32, u32, bool, bool) -> Option<(u32, u32)>,
) -> String {
    enum RefSheetScope {
        Named(String),
        External,
    }

    let bytes = formula.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 8);
    let mut i = 0;
    let mut activeSheet: Option<RefSheetScope> = None;

    while i < len {
        let b = bytes[i];
        // 跳过双引号字符串（按完整 UTF-8 字符步进）
        if b == b'"' {
            activeSheet = None;
            out.push('"');
            i += 1;
            while i < len {
                let ch = formula[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '"' {
                    if i < len && bytes[i] == b'"' {
                        out.push('"');
                        i += 1;
                        continue;
                    }
                    break;
                }
            }
            continue;
        }
        // 单引号工作表名：`'Sheet 2'!A1:B5` 或 `'[book.xlsx]Sheet1'!A1`
        if b == b'\'' {
            out.push('\'');
            i += 1;
            let mut decodedName = String::new();
            while i < len {
                let ch = formula[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '\'' {
                    if i < len && bytes[i] == b'\'' {
                        out.push('\'');
                        decodedName.push('\'');
                        i += 1;
                        continue;
                    }
                    break;
                }
                decodedName.push(ch);
            }
            if i < len && bytes[i] == b'!' {
                out.push('!');
                i += 1;
                if decodedName.contains('[') && decodedName.contains(']') {
                    activeSheet = Some(RefSheetScope::External);
                } else {
                    activeSheet = Some(RefSheetScope::Named(decodedName));
                }
            } else {
                activeSheet = None;
            }
            continue;
        }

        // 检查非引号工作表名前缀：`Sheet2!A1` / `汇总!A1` / `[1]Sheet1!A1`
        let prevIsIdent = i > 0
            && (bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'_'
                || bytes[i - 1] == b'.'
                || !bytes[i - 1].is_ascii());
        let ch0 = formula[i..].chars().next().unwrap();
        if !prevIsIdent && (ch0.is_alphabetic() || ch0 == '_') {
            let mut endSheet = i;
            while endSheet < len {
                let c = formula[endSheet..].chars().next().unwrap();
                if c.is_alphanumeric() || c == '_' || c == '.' {
                    endSheet += c.len_utf8();
                } else {
                    break;
                }
            }
            if endSheet < len && bytes[endSheet] == b'!' {
                let sheetIdent = &formula[i..endSheet];
                let precededByExtBracket = i > 0 && bytes[i - 1] == b']';
                out.push_str(sheetIdent);
                out.push('!');
                i = endSheet + 1;
                if precededByExtBracket {
                    activeSheet = Some(RefSheetScope::External);
                } else {
                    activeSheet = Some(RefSheetScope::Named(sheetIdent.to_owned()));
                }
                continue;
            }
        }

        // 检查是否是可能的 A1 引用起点：前一个字符不能是字母/数字/下划线/小数点
        if !prevIsIdent && (b == b'$' || b.is_ascii_alphabetic()) {
            let start = i;
            let mut j = i;
            if bytes[j] == b'$' {
                j += 1;
            }
            let colStart = j;
            while j < len && bytes[j].is_ascii_alphabetic() && j - colStart <= 3 {
                j += 1;
            }
            let colLen = j - colStart;
            if (1..=3).contains(&colLen) && j < len {
                let mut k = j;
                if bytes[k] == b'$' {
                    k += 1;
                }
                let rowStart = k;
                while k < len && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                let nextChar = bytes.get(k).copied();
                // 不能紧跟 '('（函数名如 LOG10(）或字母/下划线/'.'/'!'（表名如 Sheet1!）
                let followedByIdentOrCall = matches!(
                    nextChar,
                    Some(b'(' | b'_' | b'.' | b'!')
                ) || nextChar.is_some_and(|c| c.is_ascii_alphabetic());
                if k > rowStart
                    && !followedByIdentOrCall
                    && let Some((r, c, absR, absC)) = parseCellRefDetailed(&formula[start..k])
                {
                    match activeSheet.as_ref() {
                        Some(RefSheetScope::External) => {
                            out.push_str(&formula[start..k]);
                        }
                        other => {
                            let sheetOpt = match other {
                                Some(RefSheetScope::Named(s)) => Some(s.as_str()),
                                _ => None,
                            };
                            match mapper(sheetOpt, r, c, absR, absC) {
                                Some((nr, nc)) => {
                                    if absC {
                                        out.push('$');
                                    }
                                    out.push_str(&colIndexToLetters(nc));
                                    if absR {
                                        out.push('$');
                                    }
                                    out.push_str(&(nr + 1).to_string());
                                }
                                None => out.push_str("#REF!"),
                            }
                        }
                    }
                    // 仅当紧跟 `:`（区域引用如 `Sheet2!A1:B5`）时延续当前表作用域
                    if nextChar != Some(b':') {
                        activeSheet = None;
                    }
                    i = k;
                    continue;
                }
            }
        }

        if ch0 != ':' {
            activeSheet = None;
        }
        out.push(ch0);
        i += ch0.len_utf8();
    }
    out
}

/// 辅助：将 Excel 字符列宽换算为像素宽（与 Excel 96 DPI Calibri 11pt 度量对齐）。
pub fn excelCharsToPx(chars: f32) -> f32 {
    if chars <= 0.0 {
        return 0.0;
    }
    (chars * 7.5 + 8.0).clamp(20.0, 960.0)
}

/// 辅助：像素宽换算回 Excel 字符列宽。
pub fn pxToExcelChars(px: f32) -> f32 {
    ((px - 8.0).max(4.0) / 7.5).clamp(1.0, 255.0)
}

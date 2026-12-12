//! 原生 Excel 公式引擎（D3：`codaDocs::formula`，`docs/codaDocsExcelDesign.md` §3）。
//!
//! 经 `CDE-D1` 评估（`ironcalc_base 0.9.1` 采用全表重算、双层 HashMap 存储、无中文 `[DBNum1..3]`/1904 日期且覆写未支持函数缓存值），
//! 本引擎按 `docs/codaDocsExcelDesign.md` §3 自研，经 `FormulaBackend` trait 与工作簿会话隔离：
//! - 支持 O(公式数) 依赖图与区域依赖索引，单格改动仅重算受影响拓扑子图；
//! - 完整实现 §3.3 全部 100 个 P0 Excel 函数、1900 伪闰日 / 1904 日期系统与 `_xlfn.` 规范化；
//! - 严格遵循 `CDE-D5`：未支持函数、外部链接与联网函数绝不覆盖磁盘缓存值 `<v>`，标记 `uncalculated` 并将下游标为 `possiblyStale`；
//! - 遵循 `CDE-D6`：循环引用不产生新错误值（开启迭代计算时按工作簿迭代参数收敛）。

pub mod eval;
pub mod functions;
pub mod graph;
pub mod lexer;
pub mod parser;

use crate::excel::grid::{
    CellRange, CellValue, FormulaId, PackedCell, WorkbookModel, shiftFormulaReferencesWithSheet,
};
use eval::{EvalContext, evalExpr};
use functions::isSupportedFunction;
use graph::{CellCoord, DependencyGraph};
use parser::{Expr, analyzeFormula, parseFormula};
use std::collections::{HashMap, HashSet};

/// 一次增量重算的汇总报告（供 `recalculated` 事件与 Agent `docEdit` 返回受影响单元格）。
#[derive(Debug, Clone, Default)]
pub struct RecalcReport {
    pub recalculated: Vec<CellCoord>,
    pub uncalculatedCells: Vec<CellCoord>,
    pub possiblyStaleCells: Vec<CellCoord>,
    pub circularCells: Vec<CellCoord>,
}

/// 公式引擎隔离接口（`CDE-D1`）。
pub trait FormulaBackend: Send + Sync {
    /// 打开工作簿或加载新 Sheet 后全量构建/同步依赖图与未支持标记（不破坏磁盘已有缓存值）。
    fn rebuildGraph(&mut self, workbook: &mut WorkbookModel);
    /// 编辑一批单元格（或增删行列后）执行增量重算。
    fn recalculateChanged(
        &mut self,
        workbook: &mut WorkbookModel,
        changed: &[CellCoord],
    ) -> RecalcReport;
    /// 全表强制重算（新建工作簿或显式请求重算时调用）。
    fn recalculateAll(&mut self, workbook: &mut WorkbookModel) -> RecalcReport;
}

/// Coda 自研增量公式引擎。
#[derive(Debug, Default)]
pub struct NativeFormulaEngine {
    graph: DependencyGraph,
    /// 已解析公式 AST 缓存，按 `FormulaId` 索引，避免热路径反复词法/语法解析。
    astCache: HashMap<FormulaId, Result<Expr, crate::excel::grid::ExcelError>>,
    /// 已知被标记为 `uncalculated` 的公式格集合。
    uncalculatedSet: HashSet<CellCoord>,
}

impl NativeFormulaEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn graph(&self) -> &DependencyGraph {
        &self.graph
    }

    /// 增量登记或刷新单个单元格在依赖图中的边。
    pub fn syncCellFormula(&mut self, workbook: &mut WorkbookModel, coord: CellCoord) {
        let (sheetIdx, r, c) = coord;
        let Some(sheet) = workbook.sheets.get(sheetIdx) else {
            return;
        };
        let cell = sheet.getCell(r, c);
        let Some(fid) = cell.formula else {
            self.graph.removeFormula(coord);
            self.uncalculatedSet.remove(&coord);
            return;
        };
        let Some(entry) = workbook.formulas.get(fid).cloned() else {
            return;
        };

        let parsed = parseFormula(&entry.source);
        let mut directCells = Vec::new();
        let mut ranges = Vec::new();
        let mut isVolatile = false;
        let mut isUncalc = false;

        match &parsed {
            Ok(ast) => {
                let info = analyzeFormula(ast, &isSupportedFunction);
                isVolatile = info.isVolatile;
                if info.hasExternalRef || info.hasNetworkFunc {
                    isUncalc = true;
                } else if !info.unknownFunctions.is_empty()
                    && !entry.modified
                    && entry.cachedRawValue.is_some()
                {
                    // CDE-D5：磁盘带缓存值的未支持函数保留原值不覆盖
                    isUncalc = true;
                }
                for (sheetOpt, dr, dc) in info.directCells {
                    let targetSheet = resolveSheetByOpt(workbook, sheetIdx, sheetOpt.as_deref());
                    if let Some(ts) = targetSheet {
                        directCells.push((ts, dr, dc));
                    }
                }
                for (sheetOpt, rng) in info.ranges {
                    let targetSheet = resolveSheetByOpt(workbook, sheetIdx, sheetOpt.as_deref());
                    if let Some(ts) = targetSheet {
                        ranges.push((ts, rng));
                    }
                }
                // 展开定义名称（definedNames）引用到的单元格与区域依赖
                if !info.definedNames.is_empty() {
                    let mut visitedNames = HashSet::new();
                    let mut queue = info.definedNames;
                    while let Some(nameKey) = queue.pop() {
                        if visitedNames.len() >= 16 || !visitedNames.insert(nameKey.clone()) {
                            continue;
                        }
                        if let Some(defFormula) = workbook.definedNames.get(&nameKey)
                            && let Ok(defAst) = parseFormula(defFormula)
                        {
                            let defInfo = analyzeFormula(&defAst, &isSupportedFunction);
                            if defInfo.isVolatile {
                                isVolatile = true;
                            }
                            if defInfo.hasExternalRef || defInfo.hasNetworkFunc {
                                isUncalc = true;
                            }
                            for (sheetOpt, dr, dc) in defInfo.directCells {
                                if let Some(ts) =
                                    resolveSheetByOpt(workbook, sheetIdx, sheetOpt.as_deref())
                                {
                                    directCells.push((ts, dr, dc));
                                }
                            }
                            for (sheetOpt, rng) in defInfo.ranges {
                                if let Some(ts) =
                                    resolveSheetByOpt(workbook, sheetIdx, sheetOpt.as_deref())
                                {
                                    ranges.push((ts, rng));
                                }
                            }
                            queue.extend(defInfo.definedNames);
                        }
                    }
                }
            }
            Err(_) => {
                if !entry.modified && entry.cachedRawValue.is_some() {
                    isUncalc = true;
                }
            }
        }

        if let Some(e) = workbook.formulas.getMut(fid) {
            e.uncalculated = isUncalc;
            e.possiblyStale = false;
        }
        if isUncalc {
            self.uncalculatedSet.insert(coord);
        } else {
            self.uncalculatedSet.remove(&coord);
        }

        self.astCache.insert(fid, parsed);
        self.graph.setFormulaDeps(coord, directCells, ranges, isVolatile);
    }

    fn evaluateOne(&mut self, workbook: &mut WorkbookModel, coord: CellCoord) -> EvalOutcome {
        let (sheetIdx, r, c) = coord;
        let Some(sheet) = workbook.sheets.get(sheetIdx) else {
            return EvalOutcome::Unchanged;
        };
        let cell = sheet.getCell(r, c);
        let Some(fid) = cell.formula else {
            return EvalOutcome::Unchanged;
        };
        let Some(entry) = workbook.formulas.get(fid).cloned() else {
            return EvalOutcome::Unchanged;
        };

        // CDE-D5：已判定为 uncalculated 且有磁盘缓存值时，绝不覆盖原值
        if entry.uncalculated && !entry.modified && entry.cachedRawValue.is_some() {
            return EvalOutcome::UncalculatedPreserved;
        }

        let astRes = self
            .astCache
            .entry(fid)
            .or_insert_with(|| parseFormula(&entry.source))
            .clone();

        let ast = match astRes {
            Ok(a) => a,
            Err(err) => {
                if !entry.modified && entry.cachedRawValue.is_some() {
                    if let Some(e) = workbook.formulas.getMut(fid) {
                        e.uncalculated = true;
                    }
                    self.uncalculatedSet.insert(coord);
                    return EvalOutcome::UncalculatedPreserved;
                }
                let nextCell = PackedCell::error(err, cell.style, Some(fid));
                let changed = nextCell.bits != cell.bits;
                if let Some(s) = workbook.sheets.get_mut(sheetIdx) {
                    s.setCell(r, c, nextCell);
                }
                return if changed {
                    EvalOutcome::Updated
                } else {
                    EvalOutcome::Unchanged
                };
            }
        };

        let ctx = EvalContext::new(workbook, sheetIdx, r, c);
        let rawVal = evalExpr(&ast, &ctx);
        let scalar = ctx.toScalar(rawVal);
        let hitUncalc = ctx.hitUncalculated.get();

        if hitUncalc {
            if let Some(e) = workbook.formulas.getMut(fid) {
                e.uncalculated = true;
            }
            self.uncalculatedSet.insert(coord);
            if !entry.modified && entry.cachedRawValue.is_some() {
                // 保持原值不动
                return EvalOutcome::UncalculatedPreserved;
            }
        } else {
            if let Some(e) = workbook.formulas.getMut(fid) {
                e.uncalculated = false;
            }
            self.uncalculatedSet.remove(&coord);
        }

        let packedNext = scalar.pack(&mut workbook.strings, cell.style, Some(fid));
        let changed = packedNext.bits != cell.bits;
        if let Some(s) = workbook.sheets.get_mut(sheetIdx) {
            s.setCell(r, c, packedNext);
        }
        if hitUncalc {
            EvalOutcome::UncalculatedPreserved
        } else if changed {
            EvalOutcome::Updated
        } else {
            EvalOutcome::Unchanged
        }
    }

    fn propagatePossiblyStale(&self, workbook: &mut WorkbookModel) -> Vec<CellCoord> {
        let seeds: Vec<CellCoord> = self.uncalculatedSet.iter().copied().collect();
        let staleSet = if seeds.is_empty() {
            HashSet::new()
        } else {
            self.graph.collectDownstreamOnly(&seeds)
        };

        let mut staleList = Vec::new();
        for coord in self.graph.allFormulaCells() {
            let isStale = staleSet.contains(&coord) && !self.uncalculatedSet.contains(&coord);
            if let Some(sheet) = workbook.sheets.get(coord.0)
                && let Some(fid) = sheet.getCell(coord.1, coord.2).formula
                && let Some(entry) = workbook.formulas.getMut(fid)
            {
                entry.possiblyStale = isStale;
                if isStale {
                    staleList.push(coord);
                }
            }
        }
        staleList.sort_unstable();
        staleList
    }

    fn evalDirtySubset(
        &mut self,
        workbook: &mut WorkbookModel,
        dirty: &HashSet<CellCoord>,
    ) -> RecalcReport {
        let mut report = RecalcReport::default();
        if dirty.is_empty() {
            report.uncalculatedCells = self.uncalculatedSet.iter().copied().collect();
            report.uncalculatedCells.sort_unstable();
            return report;
        }

        let (levels, cycleNodes) = self.graph.topoSortLevels(dirty);

        // 先按拓扑层逐层求值
        for layer in levels {
            for coord in layer {
                if let Some(sheet) = workbook.sheets.get(coord.0)
                    && let Some(fid) = sheet.getCell(coord.1, coord.2).formula
                    && let Some(entry) = workbook.formulas.getMut(fid)
                {
                    entry.circular = false;
                }
                match self.evaluateOne(workbook, coord) {
                    EvalOutcome::Updated => report.recalculated.push(coord),
                    EvalOutcome::UncalculatedPreserved | EvalOutcome::Unchanged => {}
                }
            }
        }

        // 处理循环引用（`CDE-D6`：默认保留缓存值并标记 circular；若开启迭代计算则按上限迭代）
        if !cycleNodes.is_empty() {
            for &coord in &cycleNodes {
                if let Some(sheet) = workbook.sheets.get(coord.0)
                    && let Some(fid) = sheet.getCell(coord.1, coord.2).formula
                    && let Some(entry) = workbook.formulas.getMut(fid)
                {
                    entry.circular = true;
                }
            }
            if workbook.iterativeCalc {
                let maxIter = workbook.iterativeMaxCount.clamp(1, 500);
                let tol = workbook.iterativeMaxChange.max(1e-9);
                for _ in 0..maxIter {
                    let mut maxDelta = 0.0f64;
                    for &coord in &cycleNodes {
                        let prevNum = workbook
                            .sheets
                            .get(coord.0)
                            .and_then(|s| s.getCell(coord.1, coord.2).asNumber())
                            .unwrap_or(0.0);
                        let outcome = self.evaluateOne(workbook, coord);
                        if matches!(outcome, EvalOutcome::Updated) {
                            let nextNum = workbook
                                .sheets
                                .get(coord.0)
                                .and_then(|s| s.getCell(coord.1, coord.2).asNumber())
                                .unwrap_or(0.0);
                            let d = (nextNum - prevNum).abs();
                            if d > maxDelta {
                                maxDelta = d;
                            }
                            if !report.recalculated.contains(&coord) {
                                report.recalculated.push(coord);
                            }
                        }
                    }
                    if maxDelta <= tol {
                        break;
                    }
                }
            }
            report.circularCells = cycleNodes;
        }

        report.possiblyStaleCells = self.propagatePossiblyStale(workbook);
        report.uncalculatedCells = self.uncalculatedSet.iter().copied().collect();
        report.uncalculatedCells.sort_unstable();
        report
    }
}

enum EvalOutcome {
    Updated,
    Unchanged,
    UncalculatedPreserved,
}

impl FormulaBackend for NativeFormulaEngine {
    fn rebuildGraph(&mut self, workbook: &mut WorkbookModel) {
        self.graph.clear();
        self.astCache.clear();
        self.uncalculatedSet.clear();

        let mut coords = Vec::new();
        for (sheetIdx, sheet) in workbook.sheets.iter().enumerate() {
            if !sheet.loaded {
                continue;
            }
            sheet.iterAllNonEmpty(|r, c, cell| {
                if cell.formula.is_some() {
                    coords.push((sheetIdx, r, c));
                }
            });
        }
        for coord in coords {
            self.syncCellFormula(workbook, coord);
        }
        let _ = self.propagatePossiblyStale(workbook);
    }

    fn recalculateChanged(
        &mut self,
        workbook: &mut WorkbookModel,
        changed: &[CellCoord],
    ) -> RecalcReport {
        for &coord in changed {
            self.syncCellFormula(workbook, coord);
        }
        let dirty = self.graph.collectDirtySet(changed);
        self.evalDirtySubset(workbook, &dirty)
    }

    fn recalculateAll(&mut self, workbook: &mut WorkbookModel) -> RecalcReport {
        self.rebuildGraph(workbook);
        let all: HashSet<CellCoord> = self.graph.allFormulaCells().into_iter().collect();
        self.evalDirtySubset(workbook, &all)
    }
}

fn resolveSheetByOpt(
    workbook: &WorkbookModel,
    currentSheet: usize,
    sheetOpt: Option<&str>,
) -> Option<usize> {
    match sheetOpt {
        None => Some(currentSheet),
        Some(name) => workbook
            .sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name)),
    }
}

/// 增删行或列时重写全工作簿指向 `targetSheetIdx` 的公式引用（跳过指向其他工作表与外部工作簿的引用），越界或落入被删除区间时转为 `#REF!`（`CDE-D6`）。
pub fn rewriteFormulasForAxisEdit(
    workbook: &mut WorkbookModel,
    targetSheetIdx: usize,
    isRow: bool,
    index: u32,
    delta: i64,
) {
    let Some(targetSheetName) = workbook.sheets.get(targetSheetIdx).map(|s| s.name.clone()) else {
        return;
    };
    let mut formulaUpdates: Vec<(usize, u32, u32, FormulaId, String)> = Vec::new();

    for (sheetIdx, sheet) in workbook.sheets.iter().enumerate() {
        if !sheet.loaded {
            continue;
        }
        sheet.iterAllNonEmpty(|r, c, cell| {
            if let Some(fid) = cell.formula
                && let Some(entry) = workbook.formulas.get(fid)
            {
                let rewritten =
                    shiftFormulaReferencesWithSheet(&entry.source, |sheetOpt, refR, refC, _, _| {
                        let targetsEditedSheet = match sheetOpt {
                            None => sheetIdx == targetSheetIdx,
                            Some(name) => name.eq_ignore_ascii_case(&targetSheetName),
                        };
                        if !targetsEditedSheet {
                            return Some((refR, refC));
                        }
                        if isRow {
                            if delta > 0 {
                                if refR >= index {
                                    let nr = refR as i64 + delta;
                                    if nr > 1_048_575 {
                                        None
                                    } else {
                                        Some((nr as u32, refC))
                                    }
                                } else {
                                    Some((refR, refC))
                                }
                            } else {
                                let delCount = (-delta) as u32;
                                if refR >= index && refR < index.saturating_add(delCount) {
                                    None
                                } else if refR >= index.saturating_add(delCount) {
                                    Some((refR - delCount, refC))
                                } else {
                                    Some((refR, refC))
                                }
                            }
                        } else if delta > 0 {
                            if refC >= index {
                                let nc = refC as i64 + delta;
                                if nc > 16_383 {
                                    None
                                } else {
                                    Some((refR, nc as u32))
                                }
                            } else {
                                Some((refR, refC))
                            }
                        } else {
                            let delCount = (-delta) as u32;
                            if refC >= index && refC < index.saturating_add(delCount) {
                                None
                            } else if refC >= index.saturating_add(delCount) {
                                Some((refR, refC - delCount))
                            } else {
                                Some((refR, refC))
                            }
                        }
                    });
                if rewritten != entry.source {
                    formulaUpdates.push((sheetIdx, r, c, fid, rewritten));
                }
            }
        });
    }

    for (sheetIdx, r, _c, fid, rewritten) in formulaUpdates {
        if let Some(entry) = workbook.formulas.getMut(fid) {
            entry.source = rewritten;
            entry.modified = true;
            entry.sharedGroup = None;
        }
        if let Some(sheet) = workbook.sheets.get_mut(sheetIdx) {
            sheet.dirtyRows.insert(r);
        }
    }
}

/// 辅助：合并区域在增删行列时的平移/裁剪。
pub fn shiftRangeForAxisEdit(
    range: CellRange,
    isRow: bool,
    index: u32,
    delta: i64,
) -> Option<CellRange> {
    let shiftPoint = |coord: u32, isEnd: bool| -> Option<u32> {
        if delta > 0 {
            if coord >= index {
                Some((coord as i64 + delta) as u32)
            } else {
                Some(coord)
            }
        } else {
            let del = (-delta) as u32;
            let delEnd = index.saturating_add(del);
            if coord < index {
                Some(coord)
            } else if coord >= delEnd {
                Some(coord - del)
            } else if isEnd {
                index.checked_sub(1)
            } else {
                Some(index)
            }
        }
    };

    if isRow {
        let nr0 = shiftPoint(range.r0, false)?;
        let nr1 = shiftPoint(range.r1, true)?;
        if nr0 > nr1 || (nr0 == nr1 && range.c0 == range.c1) {
            None
        } else {
            Some(CellRange {
                r0: nr0,
                c0: range.c0,
                r1: nr1,
                c1: range.c1,
            })
        }
    } else {
        let nc0 = shiftPoint(range.c0, false)?;
        let nc1 = shiftPoint(range.c1, true)?;
        if nc0 > nc1 || (range.r0 == range.r1 && nc0 == nc1) {
            None
        } else {
            Some(CellRange {
                r0: range.r0,
                c0: nc0,
                r1: range.r1,
                c1: nc1,
            })
        }
    }
}

/// 解析用户或 Agent 输入的单元格文本（字面量数字/布尔/文本 或以 `=` 开头的公式）。
pub fn parseUserCellInput(raw: &str) -> UserCellInput {
    let trimmed = raw.trim();
    if let Some(formulaBody) = trimmed.strip_prefix('=') {
        let cleaned = crate::excel::xlsxReader::stripXlfnPrefixes(formulaBody.trim());
        return UserCellInput::Formula(cleaned);
    }
    if raw.is_empty() {
        return UserCellInput::Value(CellValue::Empty);
    }
    // 前导单引号强制作为纯文本（去掉前导单引号）
    if let Some(forcedText) = raw.strip_prefix('\'') {
        return UserCellInput::Value(CellValue::Text(forcedText.to_owned()));
    }
    if trimmed.eq_ignore_ascii_case("TRUE") {
        return UserCellInput::Value(CellValue::Bool(true));
    }
    if trimmed.eq_ignore_ascii_case("FALSE") {
        return UserCellInput::Value(CellValue::Bool(false));
    }
    if let Some(err) = crate::excel::grid::ExcelError::fromStr(trimmed) {
        return UserCellInput::Value(CellValue::Error(err));
    }
    // 带前导零的编码保留文本
    let looksLikeZeroId = trimmed.len() > 1
        && trimmed.starts_with('0')
        && !trimmed.starts_with("0.")
        && trimmed.bytes().all(|b| b.is_ascii_digit());
    if !looksLikeZeroId
        && let Some(num) = eval::parseExcelNumberText(trimmed)
    {
        return UserCellInput::Value(CellValue::Number(num));
    }
    UserCellInput::Value(CellValue::Text(raw.to_owned()))
}

#[derive(Debug, Clone)]
pub enum UserCellInput {
    Value(CellValue),
    Formula(String),
}

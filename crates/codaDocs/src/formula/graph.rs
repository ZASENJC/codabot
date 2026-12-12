//! 公式依赖图、区域依赖索引、易变集合与环检测（`docs/codaDocsExcelDesign.md` §3.1）。
//!
//! - 直接依赖（单格）与区域依赖（`SUM(A1:A100000)` 存为 1 条区间而非 10 万条边）分离，保持图规模 O(公式数)；
//! - 改写单元格时沿直接依赖、命中的区域依赖与易变集合收集受影响子图；
//! - 拓扑分层 + 环检测：有环单元格保留缓存值并标记 `circular`（若工作簿开启迭代计算则由求值层按设置迭代）；
//! - 传递传播 `CDE-D5`：`uncalculated` 节点的全部下游自动标记 `possiblyStale`。

use crate::excel::grid::CellRange;
use std::collections::{HashMap, HashSet, VecDeque};

/// 工作簿内的唯一单元格坐标键 `(sheetIndex, row, col)`。
pub type CellCoord = (usize, u32, u32);

/// 公式依赖图。
#[derive(Debug, Clone, Default)]
pub struct DependencyGraph {
    /// 单格反向依赖：被引用的格 → 依赖它的公式格集合。
    directDependents: HashMap<CellCoord, HashSet<CellCoord>>,
    /// 区域反向依赖（按工作表分桶）：`(range, dependentFormulaCoord)`，不展开为逐格边。
    rangeDependents: HashMap<usize, Vec<(CellRange, CellCoord)>>,
    /// 正向依赖（仅用于删除旧公式节点时的快速清理和拓扑遍历）。
    forwardCells: HashMap<CellCoord, Vec<CellCoord>>,
    forwardRanges: HashMap<CellCoord, Vec<(usize, CellRange)>>,
    /// 易变函数单元格集合（`TODAY`/`NOW`/`RAND`/`RANDBETWEEN`/`OFFSET`/`INDIRECT`）。
    volatileCells: HashSet<CellCoord>,
    /// 所有已知公式单元格集合。
    formulaCells: HashSet<CellCoord>,
}

impl DependencyGraph {
    pub fn clear(&mut self) {
        self.directDependents.clear();
        self.rangeDependents.clear();
        self.forwardCells.clear();
        self.forwardRanges.clear();
        self.volatileCells.clear();
        self.formulaCells.clear();
    }

    pub fn removeFormula(&mut self, coord: CellCoord) {
        self.formulaCells.remove(&coord);
        self.volatileCells.remove(&coord);
        if let Some(prevCells) = self.forwardCells.remove(&coord) {
            for dep in prevCells {
                if let Some(set) = self.directDependents.get_mut(&dep) {
                    set.remove(&coord);
                    if set.is_empty() {
                        self.directDependents.remove(&dep);
                    }
                }
            }
        }
        if let Some(prevRanges) = self.forwardRanges.remove(&coord) {
            let touchedSheets: HashSet<usize> = prevRanges.into_iter().map(|(s, _)| s).collect();
            for s in touchedSheets {
                if let Some(list) = self.rangeDependents.get_mut(&s) {
                    list.retain(|&(_, owner)| owner != coord);
                }
            }
        }
    }

    pub fn setFormulaDeps(
        &mut self,
        coord: CellCoord,
        directCells: Vec<CellCoord>,
        ranges: Vec<(usize, CellRange)>,
        isVolatile: bool,
    ) {
        self.removeFormula(coord);
        self.formulaCells.insert(coord);
        if isVolatile {
            self.volatileCells.insert(coord);
        }
        for &dep in &directCells {
            self.directDependents.entry(dep).or_default().insert(coord);
        }
        for &(sheetIdx, rng) in &ranges {
            self.rangeDependents
                .entry(sheetIdx)
                .or_default()
                .push((rng, coord));
        }
        if !directCells.is_empty() {
            self.forwardCells.insert(coord, directCells);
        }
        if !ranges.is_empty() {
            self.forwardRanges.insert(coord, ranges);
        }
    }

    pub fn allFormulaCells(&self) -> Vec<CellCoord> {
        self.formulaCells.iter().copied().collect()
    }

    /// 收集因 `changedCells` 变动而需要重算的全部受影响公式格（含直接依赖、区域依赖与易变集合）。
    pub fn collectDirtySet(&self, changedCells: &[CellCoord]) -> HashSet<CellCoord> {
        let mut dirty = HashSet::new();
        let mut queue = VecDeque::new();

        for &c in changedCells {
            if self.formulaCells.contains(&c) && dirty.insert(c) {
                queue.push_back(c);
            }
            self.enqueueDirectAndRangeDependents(c, &mut dirty, &mut queue);
        }

        // 易变公式每次重算都参与
        for &v in &self.volatileCells {
            if dirty.insert(v) {
                queue.push_back(v);
            }
        }

        while let Some(cur) = queue.pop_front() {
            self.enqueueDirectAndRangeDependents(cur, &mut dirty, &mut queue);
        }

        dirty
    }

    /// 仅追踪 `seeds` 的严格下游依赖（不含易变函数），用于 `CDE-D5` 传播 `possiblyStale`。
    pub fn collectDownstreamOnly(&self, seeds: &[CellCoord]) -> HashSet<CellCoord> {
        let mut out = HashSet::new();
        let mut queue = VecDeque::new();
        for &s in seeds {
            self.enqueueDirectAndRangeDependents(s, &mut out, &mut queue);
        }
        while let Some(cur) = queue.pop_front() {
            self.enqueueDirectAndRangeDependents(cur, &mut out, &mut queue);
        }
        out
    }

    fn enqueueDirectAndRangeDependents(
        &self,
        target: CellCoord,
        visited: &mut HashSet<CellCoord>,
        queue: &mut VecDeque<CellCoord>,
    ) {
        if let Some(deps) = self.directDependents.get(&target) {
            for &dep in deps {
                if visited.insert(dep) {
                    queue.push_back(dep);
                }
            }
        }
        if let Some(ranges) = self.rangeDependents.get(&target.0) {
            let (_, r, c) = target;
            for &(rng, owner) in ranges {
                if rng.contains(r, c) && visited.insert(owner) {
                    queue.push_back(owner);
                }
            }
        }
    }

    /// 对给定脏集合做 Kahn 拓扑分层，返回 `(拓扑层序列, 环内单元格集合)`。
    pub fn topoSortLevels(&self, dirty: &HashSet<CellCoord>) -> (Vec<Vec<CellCoord>>, Vec<CellCoord>) {
        if dirty.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let mut inDegree: HashMap<CellCoord, usize> = HashMap::with_capacity(dirty.len());
        let mut edges: HashMap<CellCoord, Vec<CellCoord>> = HashMap::with_capacity(dirty.len());
        for &node in dirty {
            inDegree.insert(node, 0);
        }

        // 只在 dirty 子图内部连边
        for &node in dirty {
            let mut depSet = HashSet::new();
            if let Some(cells) = self.forwardCells.get(&node) {
                for &src in cells {
                    if dirty.contains(&src) && depSet.insert(src) {
                        edges.entry(src).or_default().push(node);
                    }
                }
            }
            if let Some(ranges) = self.forwardRanges.get(&node) {
                for &(s, rng) in ranges {
                    // dirty 子图一般远小于整表，反向检查 dirty 中哪些节点落入 rng 保持 O(|dirty|)
                    for &cand in dirty {
                        if cand != node
                            && cand.0 == s
                            && rng.contains(cand.1, cand.2)
                            && depSet.insert(cand)
                        {
                            edges.entry(cand).or_default().push(node);
                        }
                    }
                }
            }
            *inDegree.get_mut(&node).unwrap() = depSet.len();
        }

        let mut levels = Vec::new();
        let mut currentLayer: Vec<CellCoord> = inDegree
            .iter()
            .filter_map(|(&node, &deg)| (deg == 0).then_some(node))
            .collect();
        currentLayer.sort_unstable();

        let mut processed = 0usize;
        while !currentLayer.is_empty() {
            processed += currentLayer.len();
            let mut nextLayer = Vec::new();
            for &node in &currentLayer {
                if let Some(neighbors) = edges.get(&node) {
                    for &nb in neighbors {
                        if let Some(deg) = inDegree.get_mut(&nb) {
                            *deg = deg.saturating_sub(1);
                            if *deg == 0 {
                                nextLayer.push(nb);
                            }
                        }
                    }
                }
            }
            levels.push(currentLayer);
            nextLayer.sort_unstable();
            currentLayer = nextLayer;
        }

        let mut cycleNodes = Vec::new();
        if processed < dirty.len() {
            for (&node, &deg) in &inDegree {
                if deg > 0 {
                    cycleNodes.push(node);
                }
            }
            cycleNodes.sort_unstable();
        }

        (levels, cycleNodes)
    }
}

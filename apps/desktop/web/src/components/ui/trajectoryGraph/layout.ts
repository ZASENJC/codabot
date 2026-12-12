import type { TrajectoryLane, TrajectoryStep } from "./types";

/** 严格按内容样式分道的固定顺序（方案 B）：始终按此顺序压缩排布实际出现的列道。 */
export const canonicalLaneOrder: readonly TrajectoryLane[] = [
  "thinking",
  "explore",
  "search",
  "edit",
  "execute",
  "delegate",
];

/**
 * 轨道色彩映射至 Coda v3.0 语义 / 12 色节点色板（自动适配浅色与深色石墨双模式，并隔离危险红）：
 * - thinking：冷中性主脊，活跃态切品牌 Coda Blue
 * - explore（文件与文献阅读）：琥珀 `--uiNode0Mid`
 * - search（代码/网页/学术检索）：青 `--uiNode6Mid`
 * - edit（文件编辑与知识沉淀）：翠绿 `--uiNode4Mid`
 * - execute（终端命令与实验脚本）：靛 `--uiNode9Mid`
 * - delegate（子代理与外部工具）：紫 `--uiNode10Mid`
 */
export const laneColorTokens: Record<TrajectoryLane, string> = {
  thinking: "var(--uiTextTertiary)",
  explore: "var(--uiNode0Mid)",
  search: "var(--uiNode6Mid)",
  edit: "var(--uiNode4Mid)",
  execute: "var(--uiNode9Mid)",
  delegate: "var(--uiNode10Mid)",
};

export const laneLabels: Record<TrajectoryLane, string> = {
  thinking: "思考",
  explore: "阅读",
  search: "检索",
  edit: "编辑",
  execute: "执行",
  delegate: "委派",
};

export type TrajectoryNodeGeom = {
  index: number;
  key: string;
  lane: TrajectoryLane;
  col: number;
  x: number;
  y: number;
  /** 该行文字与内容区的起始 X（紧贴本节点图标右侧；若本行右侧确有并行线穿过则自动退让至穿过线右侧，保证绝不压字）。 */
  textLeft: number;
  /** 本行展开详情面板的起始 X（对齐文字起始位并避开下方继续延伸的并行轨）。 */
  detailLeft: number;
  /** 是否需要在节点图标与文字之间绘制微弱连线（仅右侧有并行线穿过该行时为 true）。 */
  hasLeader: boolean;
  shape: "ring" | "dot" | "double";
  color: string;
  active: boolean;
  failed: boolean;
};

export type TrajectoryEdgeGeom = {
  id: string;
  fromIndex: number;
  toIndex: number;
  fromCol: number;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  d: string;
  color: string;
  /** 起点色与终点色不同时，渲染层可用 SVG 线性渐变自然交接汇流/分流颜色。 */
  fromColor: string;
  toColor: string;
  failed: boolean;
  active: boolean;
};

export type TrajectoryLayout = {
  lanes: TrajectoryLane[];
  maxCol: number;
  railWidth: number;
  totalHeight: number;
  backbone?: { x: number; y1: number; y2: number };
  nodes: TrajectoryNodeGeom[];
  edges: TrajectoryEdgeGeom[];
};

/** 裸图标半宽（14px 图标占 7px），用于计算节点到文字的间距。 */
export const nodeIconHalf = 7;
/** SVG 流线在每个裸图标周围留出的负空间避让半径（小于 laneGap - 2px，避免咬缺相邻并行线）。 */
export const nodeCutoutRadius = 10.5;
const padLeft = 10;
const padRight = 10;
/** 精密列距 14px，使并行流线紧致规整。 */
const laneGap = 14;
const textGap = 7;
const defaultRowHeight = 34;
/** 所有汇入同一目标节点的轨道在目标上方固定中线处直角并轨，末端完全重合。 */
const mergeMidOffset = defaultRowHeight / 2;
const overlapToleranceMs = 15;
const maxActiveToolCol = 3;

export function laneColorOf(lane: TrajectoryLane, status: TrajectoryStep["status"]): string {
  if (status === "error") return "var(--uiDangerIcon)";
  if (lane === "thinking" && status === "running") return "var(--uiBrand)";
  return laneColorTokens[lane];
}

/**
 * 直角折线汇流/分流构造器（末端重合）：
 * - 先沿起点列竖直下行至目标行上方中线 `midY = y2 - mergeMidOffset`，直角水平折向目标列后再竖直入轨；
 * - 多条并行轨汇入同一节点时共用同一水平汇流线与末端竖直段，利落对齐、绝不散叉。
 */
function buildFlowPath(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
): string {
  const dy = y2 - y1;
  const dx = x2 - x1;
  if (Math.abs(dx) < 0.5 || dy <= 0) {
    return `M ${x1} ${y1} L ${x2} ${y2}`;
  }
  const midY = Math.max(y1, Math.min(y2, y2 - mergeMidOffset));
  return `M ${x1} ${y1} L ${x1} ${midY} L ${x2} ${midY} L ${x2} ${y2}`;
}

function stepsTrulyOverlap(a: TrajectoryStep, b: TrajectoryStep): boolean {
  if (a.lane === b.lane) return false;
  if (a.status === "running" && b.status === "running") return true;
  if (
    typeof a.startedAt === "number" && a.startedAt > 0
    && typeof b.startedAt === "number" && b.startedAt > 0
  ) {
    const aEnd = typeof a.endedAt === "number" && a.endedAt >= a.startedAt
      ? a.endedAt
      : a.status === "running"
        ? Number.POSITIVE_INFINITY
        : a.startedAt;
    const bEnd = typeof b.endedAt === "number" && b.endedAt >= b.startedAt
      ? b.endedAt
      : b.status === "running"
        ? Number.POSITIVE_INFINITY
        : b.startedAt;
    return Math.max(a.startedAt, b.startedAt) + overlapToleranceMs < Math.min(aEnd, bEnd);
  }
  return false;
}

type ParallelBatch = { start: number; end: number };

/** 识别真实的跨轨道并行批次（仅当不同轨道的步骤同时运行或后端真实时间区间重叠时触发分叉合流）。 */
function detectParallelBatches(steps: readonly TrajectoryStep[]): ParallelBatch[] {
  const batches: ParallelBatch[] = [];
  let i = 0;
  while (i < steps.length) {
    let end = i;
    let j = i + 1;
    while (j < steps.length) {
      let overlapsGroup = false;
      for (let k = i; k <= end; k++) {
        if (stepsTrulyOverlap(steps[k]!, steps[j]!)) {
          overlapsGroup = true;
          break;
        }
      }
      if (!overlapsGroup) break;
      end = j;
      j += 1;
    }
    if (end > i) {
      const uniqueLanes = new Set<TrajectoryLane>();
      for (let k = i; k <= end; k++) uniqueLanes.add(steps[k]!.lane);
      if (uniqueLanes.size >= 2) {
        batches.push({ start: i, end });
      }
    }
    i = end + 1;
  }
  return batches;
}

/**
 * 为每一步分配紧凑列号（保留方案 B 真实语义分流与色彩，同时按思考段复用已汇合的空闲列）：
 * - 存在思考节点时，`thinking` 固定占第 0 列主脊；两段思考之间的工具类按首次出现顺序依次占 1、2、3… 列，
 *   一旦回到思考主脊合流则释放空闲列，既保证并行轨先小后大（绝不向右穿字），又防止多类工具把整图推成宽空槽。
 * - 不含思考节点时，首个工具类别直接占第 0 列，后续新类别依次展开，非并行长序列超过 3 列时平滑回拢，保持紧凑。
 */
function assignCompactCols(steps: readonly TrajectoryStep[], batches: readonly ParallelBatch[]): number[] {
  const hasThinking = steps.some(step => step.lane === "thinking");
  const inBatch = new Set<number>();
  for (const batch of batches) {
    for (let k = batch.start; k <= batch.end; k++) inBatch.add(k);
  }

  const cols: number[] = [];
  const segmentLaneToCol = new Map<TrajectoryLane, number>();
  let nextCol = hasThinking ? 1 : 0;

  for (let i = 0; i < steps.length; i++) {
    const lane = steps[i]!.lane;
    if (lane === "thinking") {
      cols.push(0);
      segmentLaneToCol.clear();
      nextCol = 1;
      continue;
    }
    let assigned = segmentLaneToCol.get(lane);
    if (assigned === undefined) {
      if (!hasThinking && !inBatch.has(i) && nextCol > maxActiveToolCol) {
        segmentLaneToCol.clear();
        nextCol = 0;
      }
      assigned = nextCol;
      segmentLaneToCol.set(lane, assigned);
      nextCol += 1;
    }
    cols.push(assigned);
  }
  return cols;
}

/** 计算给定步骤与实测行坐标的完整 SVG 轨迹图几何。 */
export function computeTrajectoryLayout(
  steps: readonly TrajectoryStep[],
  measuredCenters?: readonly number[],
  measuredTotalHeight?: number,
): TrajectoryLayout {
  if (!steps.length) {
    return { lanes: [], maxCol: 0, railWidth: padLeft + padRight, totalHeight: 0, nodes: [], edges: [] };
  }

  const present = new Set<TrajectoryLane>();
  for (const step of steps) present.add(step.lane);
  const lanes = canonicalLaneOrder.filter(lane => present.has(lane));

  const batches = detectParallelBatches(steps);
  const batchByStart = new Map<number, ParallelBatch>();
  for (const b of batches) batchByStart.set(b.start, b);

  const cols = assignCompactCols(steps, batches);
  const maxCol = cols.reduce((acc, col) => Math.max(acc, col), 0);
  const railWidth = padLeft + maxCol * laneGap + padRight;
  const colX = (col: number) => padLeft + col * laneGap;

  const nodes: TrajectoryNodeGeom[] = steps.map((step, index) => {
    const col = cols[index] ?? 0;
    const x = colX(col);
    const y = measuredCenters && typeof measuredCenters[index] === "number" && measuredCenters[index]! > 0
      ? measuredCenters[index]!
      : index * defaultRowHeight + defaultRowHeight / 2;
    const failed = step.status === "error";
    const active = step.status === "running" || step.status === "pending";
    const shape: TrajectoryNodeGeom["shape"] = step.kind === "thinking"
      ? "ring"
      : step.lane === "delegate"
        ? "double"
        : "dot";
    const defaultTextLeft = x + nodeIconHalf + textGap;
    return {
      index,
      key: step.key,
      lane: step.lane,
      col,
      x,
      y,
      textLeft: defaultTextLeft,
      detailLeft: defaultTextLeft,
      hasLeader: false,
      shape,
      color: laneColorOf(step.lane, step.status),
      active,
      failed,
    };
  });

  const lastY = nodes[nodes.length - 1]!.y;
  const totalHeight = Math.max(
    measuredTotalHeight ?? 0,
    lastY + defaultRowHeight / 2,
  );

  // 不绘制贯穿全长的冗余主脊线，避免线条靠近或穿透中间裸图标；所有父子分叉与合流已由真实边完整承接。
  const backbone = undefined;

  const edges: TrajectoryEdgeGeom[] = [];
  let cursor = 0;

  // 若首步正在执行且前面无边，补一小段引导线承载运行脉冲。
  if (nodes[0]!.active) {
    const n0 = nodes[0]!;
    const leadStartY = Math.max(2, n0.y - 14);
    edges.push({
      id: `lead:${n0.key}`,
      fromIndex: 0,
      toIndex: 0,
      fromCol: n0.col,
      x1: n0.x,
      y1: leadStartY,
      x2: n0.x,
      y2: n0.y,
      d: `M ${n0.x} ${leadStartY} L ${n0.x} ${n0.y}`,
      color: n0.color,
      fromColor: n0.color,
      toColor: n0.color,
      failed: n0.failed,
      active: true,
    });
  }

  while (cursor < nodes.length) {
    const batch = batchByStart.get(cursor);
    if (batch) {
      const anchor = batch.start > 0 ? nodes[batch.start - 1]! : undefined;
      const nextAfter = batch.end + 1 < nodes.length ? nodes[batch.end + 1]! : undefined;

      // 按轨道分组，各轨道独立从 anchor 分叉，并在批末向 nextAfter 合流。
      const laneGroups = new Map<TrajectoryLane, TrajectoryNodeGeom[]>();
      for (let k = batch.start; k <= batch.end; k++) {
        const node = nodes[k]!;
        const list = laneGroups.get(node.lane) ?? [];
        list.push(node);
        laneGroups.set(node.lane, list);
      }

      for (const [, group] of laneGroups) {
        const first = group[0]!;
        if (anchor) {
          const targetColor = first.failed ? "var(--uiDangerIcon)" : laneColorTokens[first.lane];
          edges.push({
            id: `fork:${anchor.key}->${first.key}`,
            fromIndex: anchor.index,
            toIndex: first.index,
            fromCol: anchor.col,
            x1: anchor.x,
            y1: anchor.y,
            x2: first.x,
            y2: first.y,
            d: buildFlowPath(anchor.x, anchor.y, first.x, first.y),
            color: targetColor,
            fromColor: anchor.lane === "thinking" ? anchor.color : targetColor,
            toColor: targetColor,
            failed: first.failed,
            active: first.active,
          });
        }
        for (let m = 0; m + 1 < group.length; m++) {
          const from = group[m]!;
          const to = group[m + 1]!;
          const fromCol = from.failed ? "var(--uiDangerIcon)" : laneColorTokens[from.lane];
          const toCol = to.failed ? "var(--uiDangerIcon)" : laneColorTokens[to.lane];
          edges.push({
            id: `par:${from.key}->${to.key}`,
            fromIndex: from.index,
            toIndex: to.index,
            fromCol: from.col,
            x1: from.x,
            y1: from.y,
            x2: to.x,
            y2: to.y,
            d: buildFlowPath(from.x, from.y, to.x, to.y),
            color: toCol,
            fromColor: fromCol,
            toColor: toCol,
            failed: to.failed,
            active: to.active,
          });
        }
        const last = group[group.length - 1]!;
        if (nextAfter) {
          const fromCol = last.failed ? "var(--uiDangerIcon)" : laneColorTokens[last.lane];
          const toCol = nextAfter.lane === "thinking"
            ? nextAfter.color
            : nextAfter.failed
              ? "var(--uiDangerIcon)"
              : laneColorTokens[nextAfter.lane];
          edges.push({
            id: `merge:${last.key}->${nextAfter.key}`,
            fromIndex: last.index,
            toIndex: nextAfter.index,
            fromCol: last.col,
            x1: last.x,
            y1: last.y,
            x2: nextAfter.x,
            y2: nextAfter.y,
            d: buildFlowPath(last.x, last.y, nextAfter.x, nextAfter.y),
            color: fromCol,
            fromColor: fromCol,
            toColor: toCol,
            failed: last.failed || nextAfter.failed,
            active: nextAfter.active || last.active,
          });
        }
      }

      cursor = batch.end + 1;
      continue;
    }

    if (cursor > 0 && !batches.some(b => b.end === cursor - 1)) {
      const prev = nodes[cursor - 1]!;
      const curr = nodes[cursor]!;
      const fromCol = prev.lane === "thinking"
        ? prev.color
        : prev.failed
          ? "var(--uiDangerIcon)"
          : laneColorTokens[prev.lane];
      const toCol = curr.lane === "thinking"
        ? curr.color
        : curr.failed
          ? "var(--uiDangerIcon)"
          : laneColorTokens[curr.lane];
      edges.push({
        id: `seq:${prev.key}->${curr.key}`,
        fromIndex: prev.index,
        toIndex: curr.index,
        fromCol: prev.col,
        x1: prev.x,
        y1: prev.y,
        x2: curr.x,
        y2: curr.y,
        d: buildFlowPath(prev.x, prev.y, curr.x, curr.y),
        color: curr.lane === "thinking" ? fromCol : toCol,
        fromColor: fromCol,
        toColor: toCol,
        failed: curr.failed,
        active: curr.active,
      });
    }
    cursor += 1;
  }

  // 依据每条边的实际垂线段，为每一行精确计算文字起止位与展开详情避让位，保证任何并行线绝不压字或穿卡片。
  for (let i = 0; i < nodes.length; i++) {
    const node = nodes[i]!;
    let rowRightCol = node.col;
    let detailRightCol = node.col;
    for (const edge of edges) {
      if (edge.fromIndex < i && edge.toIndex > i && edge.fromCol > rowRightCol) {
        rowRightCol = edge.fromCol;
      }
      if (edge.fromIndex <= i && edge.toIndex > i && edge.fromCol > detailRightCol) {
        detailRightCol = edge.fromCol;
      }
    }
    const textClearX = colX(rowRightCol);
    const detailClearX = colX(Math.max(rowRightCol, detailRightCol));
    node.textLeft = textClearX + nodeIconHalf + textGap;
    node.detailLeft = detailClearX + nodeIconHalf + textGap;
    node.hasLeader = rowRightCol > node.col;
  }

  return { lanes, maxCol, railWidth, totalHeight, backbone, nodes, edges };
}

export type CausalLineage = {
  nodeIndices: Set<number>;
  edgeIds: Set<string>;
};

/**
 * 追踪某一步骤的完整因果分支链路（供悬停/展开高亮联动使用）：
 * - 工具步骤：向上追至触发它的思考节点，向下追至汇入的下游思考节点，只点亮本支路；
 * - 思考步骤：向下展开它所触发的整批并行工具与汇合终点，一眼看清本次思考派发了哪些行动。
 */
export function traceCausalLineage(layout: TrajectoryLayout, focusIndex: number): CausalLineage {
  const nodeIndices = new Set<number>();
  const edgeIds = new Set<string>();
  const focusNode = layout.nodes[focusIndex];
  if (!focusNode) return { nodeIndices, edgeIds };

  nodeIndices.add(focusIndex);

  if (focusNode.lane === "thinking") {
    const queue: number[] = [focusIndex];
    while (queue.length) {
      const cur = queue.shift()!;
      for (const edge of layout.edges) {
        if (edge.fromIndex !== cur || edge.toIndex === cur) continue;
        edgeIds.add(edge.id);
        const target = layout.nodes[edge.toIndex];
        if (!target) continue;
        if (!nodeIndices.has(edge.toIndex)) {
          nodeIndices.add(edge.toIndex);
          if (target.lane !== "thinking") queue.push(edge.toIndex);
        }
      }
    }
    return { nodeIndices, edgeIds };
  }

  // 向上回溯至上游思考锚点（不跨过思考锚点）
  const upQueue: number[] = [focusIndex];
  const upVisited = new Set<number>([focusIndex]);
  while (upQueue.length) {
    const cur = upQueue.shift()!;
    for (const edge of layout.edges) {
      if (edge.toIndex !== cur || edge.fromIndex === cur) continue;
      edgeIds.add(edge.id);
      const src = layout.nodes[edge.fromIndex];
      if (!src) continue;
      nodeIndices.add(edge.fromIndex);
      if (src.lane !== "thinking" && !upVisited.has(edge.fromIndex)) {
        upVisited.add(edge.fromIndex);
        upQueue.push(edge.fromIndex);
      }
    }
  }

  // 向下延伸至下游思考合流锚点（不跨过思考锚点）
  const downQueue: number[] = [focusIndex];
  const downVisited = new Set<number>([focusIndex]);
  while (downQueue.length) {
    const cur = downQueue.shift()!;
    for (const edge of layout.edges) {
      if (edge.fromIndex !== cur || edge.toIndex === cur) continue;
      edgeIds.add(edge.id);
      const dst = layout.nodes[edge.toIndex];
      if (!dst) continue;
      nodeIndices.add(edge.toIndex);
      if (dst.lane !== "thinking" && !downVisited.has(edge.toIndex)) {
        downVisited.add(edge.toIndex);
        downQueue.push(edge.toIndex);
      }
    }
  }

  return { nodeIndices, edgeIds };
}

/** 获取单步真实耗时（ms），优先使用数值 durationMs，其次由时间差或展示文案解析。 */
export function parseStepDurationMs(step: TrajectoryStep): number {
  if (typeof step.durationMs === "number" && Number.isFinite(step.durationMs) && step.durationMs > 0) {
    return step.durationMs;
  }
  if (
    typeof step.startedAt === "number"
    && typeof step.endedAt === "number"
    && step.endedAt > step.startedAt
  ) {
    return step.endedAt - step.startedAt;
  }
  const raw = step.duration?.trim();
  if (!raw) return 0;
  const msMatch = /^(\d+(?:\.\d+)?)\s*(?:ms|毫秒)$/i.exec(raw);
  if (msMatch) return Math.round(Number(msMatch[1]));
  const secMatch = /^(\d+(?:\.\d+)?)\s*(?:s|秒)$/i.exec(raw);
  if (secMatch) return Math.round(Number(secMatch[1]) * 1000);
  const minSecMatch = /^(\d+)\s*(?:m|分)\s*(\d+(?:\.\d+)?)\s*(?:s|秒)?$/i.exec(raw);
  if (minSecMatch) return Math.round((Number(minSecMatch[1]) * 60 + Number(minSecMatch[2])) * 1000);
  return 0;
}

export type FingerprintDot = {
  key: string;
  color: string;
  error: boolean;
  thinking: boolean;
};

/** 生成折叠态标题栏的微型轨道指纹点串（最多 10 点，优先保留错误点与轨道多样性）。 */
export function buildFingerprintDots(steps: readonly TrajectoryStep[], maxDots = 10): FingerprintDot[] {
  if (steps.length < 2) return [];
  const toDot = (step: TrajectoryStep): FingerprintDot => ({
    key: step.key,
    color: laneColorOf(step.lane, step.status),
    error: step.status === "error",
    thinking: step.lane === "thinking",
  });
  if (steps.length <= maxDots) {
    return steps.map(toDot);
  }
  const picked = new Set<number>([0, steps.length - 1]);
  for (let i = 0; i < steps.length && picked.size < maxDots; i++) {
    if (steps[i]!.status === "error") picked.add(i);
  }
  const stepStride = (steps.length - 1) / Math.max(1, maxDots - 1);
  for (let k = 0; k < maxDots && picked.size < maxDots; k++) {
    picked.add(Math.min(steps.length - 1, Math.round(k * stepStride)));
  }
  return Array.from(picked)
    .sort((a, b) => a - b)
    .slice(0, maxDots)
    .map(idx => toDot(steps[idx]!));
}

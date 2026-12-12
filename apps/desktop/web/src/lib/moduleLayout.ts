import { computed, ref, shallowRef, watch } from "vue";
import { isPrimaryEntryId } from "@coda/contracts/productModules";
import type { AppMode } from "@/lib/appMode";

// 模块分屏（docs/moduleSplitDesign.md）：主窗口的布局是一棵二叉分割树，叶子是一个一级入口模块的分区，内部节点是方向与比例。
// 不分屏时为 null，界面与原来完全一致。每个模块在树里最多出现一次，所以「活动分区」就是当前路由所在的模块（appMode），不另存。
// 本文件只放状态与纯函数；分屏、关闭分区等需要导航的操作在 modeRoute.ts / moduleSplit.ts。

export type PaneModule = AppMode;
export type SplitDirection = "row" | "column";
export type PaneSide = "left" | "right" | "top" | "bottom";
export type PaneNode = { kind: "pane"; module: PaneModule };
export type SplitNode = { kind: "split"; id: string; direction: SplitDirection; ratio: number; first: LayoutNode; second: LayoutNode };
export type LayoutNode = PaneNode | SplitNode;
export type PaneRect = { left: number; top: number; width: number; height: number };
export type PaneFrame = PaneRect & { edges: { left: boolean; top: boolean; right: boolean; bottom: boolean } };
export type DividerFrame = { id: string; direction: SplitDirection; rect: PaneRect; span: PaneRect; ratio: number; min: number; max: number };

export const maxPanes = 4;
// 分区之间露出窗口底色的间隙，间隙本身就是分隔条（不画线）。
export const paneGap = 6;
// 分区最小尺寸：默认 360×280，按 MS1 模块审计细分（Work 含画布工作台、Science 与 Harness 三栏收成单栏加抽屉后的下限）。
export const paneMinWidth = 360;
export const paneMinHeight = 280;
const paneMinSizes: Record<PaneModule, { width: number; height: number }> = {
  bot: { width: 360, height: 400 },
  work: { width: 520, height: 400 },
  harness: { width: 400, height: 360 },
  science: { width: 400, height: 420 },
  news: { width: 360, height: 320 },
};
export function paneMinSize(module: PaneModule) {
  return paneMinSizes[module] ?? { width: paneMinWidth, height: paneMinHeight };
}

const storageKey = "coda.moduleLayout";
const storageVersion = 1;

let splitSeq = 0;
function nextSplitId() {
  splitSeq += 1;
  return `split${Date.now().toString(36)}${splitSeq}`;
}

function clampRatio(value: number) {
  return Number.isFinite(value) ? Math.min(0.9, Math.max(0.1, value)) : 0.5;
}

function parseNode(value: unknown, seen: Set<PaneModule>): LayoutNode | undefined {
  if (!value || typeof value !== "object") return undefined;
  const node = value as Record<string, unknown>;
  if (node.kind === "pane") {
    if (!isPrimaryEntryId(node.module) || seen.has(node.module)) return undefined;
    seen.add(node.module);
    return { kind: "pane", module: node.module };
  }
  if (node.kind === "split" && (node.direction === "row" || node.direction === "column")) {
    const first = parseNode(node.first, seen);
    const second = parseNode(node.second, seen);
    if (!first || !second) return first ?? second;
    return { kind: "split", id: nextSplitId(), direction: node.direction, ratio: clampRatio(Number(node.ratio)), first, second };
  }
  return undefined;
}

function loadLayout(): LayoutNode | null {
  try {
    const raw = localStorage.getItem(storageKey);
    if (!raw) return null;
    const saved = JSON.parse(raw) as { version?: unknown; root?: unknown };
    if (saved?.version !== storageVersion) return null;
    const root = parseNode(saved.root, new Set());
    return root?.kind === "split" && paneCount(root) <= maxPanes ? root : null;
  } catch {
    return null;
  }
}

// 恢复上次的分屏布局：首次导航完成后由 moduleSplit.ts 校验（模块不可用时剔除）再启用。
export const savedLayout = loadLayout();

export const splitLayout = shallowRef<LayoutNode | null>(null);
// 更新中只忽略临时布局，不用 watch.pause/resume，避免取消时补写最后一次收缩。
let preparingUpdate = false;
export function setLayoutUpdating(value: boolean) {
  preparingUpdate = value;
}
watch(splitLayout, root => {
  if (preparingUpdate) return;
  try {
    if (root?.kind === "split") localStorage.setItem(storageKey, JSON.stringify({ version: storageVersion, root }));
    else localStorage.removeItem(storageKey);
  } catch { /* 只在本次会话生效 */ }
}, { flush: "sync" });

export const isSplit = computed(() => splitLayout.value?.kind === "split");
export const paneModules = computed<PaneModule[]>(() => collectModules(splitLayout.value));

// 正在加入的分区：导航到新模块完成时在 target 所在分区的 side 一侧切出新分区；导航失败或取消时清除。
export type PendingPane = { module: PaneModule; target: PaneModule; side: PaneSide };
export const pendingPane = shallowRef<PendingPane | undefined>();
// 正在关闭的分区：从它导航离开完成时才去掉，导航期间布局不变，避免画布等后台页面的保留条件在守卫跑完前就翻转。
export const pendingClose = shallowRef<PaneModule | undefined>();

export function collectModules(node: LayoutNode | null | undefined): PaneModule[] {
  if (!node) return [];
  return node.kind === "pane" ? [node.module] : [...collectModules(node.first), ...collectModules(node.second)];
}

export function paneCount(node: LayoutNode | null | undefined) {
  return collectModules(node).length;
}

export function isOnPane(module: PaneModule) {
  return isSplit.value && paneModules.value.includes(module);
}

// 一次导航前后 from 与 to 两个模块是否同在屏上（分区之间切换活动分区，或把 to 作为新分区加入 from 旁边）：
// 两边都不算离开，模块的离开守卫与后台卸载规则一律跳过。
export function sharesScreen(from: PaneModule | undefined, to: PaneModule | undefined) {
  if (!from || !to || from === to) return false;
  return screenAfter(from, to).has(from);
}

// 从 from 导航到 to 完成后屏上有哪些模块：单屏时只有 to；加入新分区时在原布局上加 to；关闭 from 分区时去掉 from；
// 切到不在屏上的模块时 to 替换 from 所在分区。路由守卫按这个结果决定页面留在屏上、留在后台还是卸下。
export function screenAfter(from: PaneModule | undefined, to: PaneModule | undefined): Set<PaneModule> {
  const result = new Set<PaneModule>();
  if (!to) return result;
  const pending = pendingPane.value;
  const current = collectModules(splitLayout.value);
  if (pending && pending.module === to) {
    for (const module of current.length ? current : [pending.target]) result.add(module);
    result.add(to);
    return result;
  }
  if (!isSplit.value) return result.add(to);
  for (const module of current) result.add(module);
  if (from && pendingClose.value === from) {
    result.delete(from);
    if (result.size <= 1) return new Set([to]);
  } else if (!result.has(to)) {
    if (from) result.delete(from);
  }
  return result.add(to);
}

function sideDirection(side: PaneSide): SplitDirection {
  return side === "left" || side === "right" ? "row" : "column";
}

// 在 target 分区的 side 一侧切出 module 分区；单屏时 target 就是整个窗口。
export function insertPane(root: LayoutNode | null, target: PaneModule, module: PaneModule, side: PaneSide): LayoutNode {
  const fresh: PaneNode = { kind: "pane", module };
  const wrap = (node: LayoutNode): LayoutNode => {
    const before = side === "left" || side === "top";
    return { kind: "split", id: nextSplitId(), direction: sideDirection(side), ratio: 0.5, first: before ? fresh : node, second: before ? node : fresh };
  };
  if (!root) return wrap({ kind: "pane", module: target });
  const visit = (node: LayoutNode): LayoutNode => {
    if (node.kind === "pane") return node.module === target ? wrap(node) : node;
    return { ...node, first: visit(node.first), second: visit(node.second) };
  };
  return visit(root);
}

// 去掉 module 分区，兄弟分区补满；只剩一个分区时退出分屏（返回 null）。
export function removePane(root: LayoutNode | null, module: PaneModule): LayoutNode | null {
  if (!root) return null;
  const visit = (node: LayoutNode): LayoutNode | undefined => {
    if (node.kind === "pane") return node.module === module ? undefined : node;
    const first = visit(node.first);
    const second = visit(node.second);
    if (!first || !second) return first ?? second;
    return first === node.first && second === node.second ? node : { ...node, first, second };
  };
  const next = visit(root);
  return next?.kind === "split" ? next : null;
}

export function replacePane(root: LayoutNode | null, from: PaneModule, to: PaneModule): LayoutNode | null {
  if (!root) return null;
  const visit = (node: LayoutNode): LayoutNode => {
    if (node.kind === "pane") return node.module === from ? { kind: "pane", module: to } : node;
    return { ...node, first: visit(node.first), second: visit(node.second) };
  };
  return visit(root);
}

export function setSplitRatio(root: LayoutNode | null, id: string, ratio: number): LayoutNode | null {
  if (!root) return null;
  const visit = (node: LayoutNode): LayoutNode => {
    if (node.kind === "pane") return node;
    if (node.id === id) return { ...node, ratio: clampRatio(ratio) };
    return { ...node, first: visit(node.first), second: visit(node.second) };
  };
  return visit(root);
}

// 把已在分区里的 module 移到 target 分区的 side 一侧（拖动分区把手或入口到另一个落点）：原分区去掉、兄弟补满，再在 target 旁切出。
export function movePane(root: LayoutNode | null, module: PaneModule, target: PaneModule, side: PaneSide): LayoutNode | null {
  if (!root || module === target) return root;
  const rest = removePane(root, module);
  return insertPane(rest, target, module, side);
}

// 交换两个分区的模块（拖到另一个分区的中间落点，或分区菜单「交换位置」）：两边都还在屏上，谁也不离开。
export function swapPanes(root: LayoutNode | null, a: PaneModule, b: PaneModule): LayoutNode | null {
  if (!root || a === b) return root;
  const visit = (node: LayoutNode): LayoutNode => {
    if (node.kind === "pane") {
      if (node.module === a) return { kind: "pane", module: b };
      if (node.module === b) return { kind: "pane", module: a };
      return node;
    }
    return { ...node, first: visit(node.first), second: visit(node.second) };
  };
  return visit(root);
}

// 与 module 相邻、交换位置时的默认对象：兄弟子树里的第一个分区。
export function swapPartner(root: LayoutNode | null, module: PaneModule) {
  return siblingModule(root, module);
}

// 整棵树在 direction 方向上至少需要的像素；窗口放不下时自动收起分区。
export function layoutMinExtent(root: LayoutNode, direction: SplitDirection) {
  return minExtent(root, direction);
}

// 关闭 module 分区后接手活动分区的模块：取兄弟子树里的第一个分区。
export function siblingModule(root: LayoutNode | null, module: PaneModule): PaneModule | undefined {
  if (!root || root.kind === "pane") return undefined;
  const firstHas = collectModules(root.first).includes(module);
  const secondHas = collectModules(root.second).includes(module);
  if (!firstHas && !secondHas) return undefined;
  const own = firstHas ? root.first : root.second;
  const other = firstHas ? root.second : root.first;
  if (own.kind === "pane") return collectModules(other)[0];
  return siblingModule(own, module) ?? collectModules(other)[0];
}

// 子树在某个方向上至少需要的像素（按分区最小尺寸累加，含间隙）。
function minExtent(node: LayoutNode, direction: SplitDirection): number {
  if (node.kind === "pane") return direction === "row" ? paneMinSize(node.module).width : paneMinSize(node.module).height;
  const first = minExtent(node.first, direction);
  const second = minExtent(node.second, direction);
  return node.direction === direction ? first + second + paneGap : Math.max(first, second);
}

// 按窗口尺寸计算每个分区与分隔条的位置；窗口放不下最小尺寸时按比例压缩（比例限制在可行范围内，范围为空时取中点）。
export function layoutFrames(root: LayoutNode, bounds: PaneRect) {
  const panes = new Map<PaneModule, PaneFrame>();
  const dividers: DividerFrame[] = [];
  const visit = (node: LayoutNode, rect: PaneRect) => {
    if (node.kind === "pane") {
      panes.set(node.module, {
        ...rect,
        edges: {
          left: rect.left <= bounds.left,
          top: rect.top <= bounds.top,
          right: rect.left + rect.width >= bounds.left + bounds.width,
          bottom: rect.top + rect.height >= bounds.top + bounds.height,
        },
      });
      return;
    }
    const row = node.direction === "row";
    const total = Math.max(0, (row ? rect.width : rect.height) - paneGap);
    const minRatio = total > 0 ? minExtent(node.first, node.direction) / total : 0.5;
    const maxRatio = total > 0 ? 1 - minExtent(node.second, node.direction) / total : 0.5;
    const ratio = minRatio <= maxRatio ? Math.min(maxRatio, Math.max(minRatio, node.ratio)) : (minRatio + maxRatio) / 2;
    const firstSize = Math.round(total * ratio);
    const secondSize = total - firstSize;
    const firstRect = row
      ? { left: rect.left, top: rect.top, width: firstSize, height: rect.height }
      : { left: rect.left, top: rect.top, width: rect.width, height: firstSize };
    const secondRect = row
      ? { left: rect.left + firstSize + paneGap, top: rect.top, width: secondSize, height: rect.height }
      : { left: rect.left, top: rect.top + firstSize + paneGap, width: rect.width, height: secondSize };
    dividers.push({
      id: node.id,
      direction: node.direction,
      rect: row
        ? { left: rect.left + firstSize, top: rect.top, width: paneGap, height: rect.height }
        : { left: rect.left, top: rect.top + firstSize, width: rect.width, height: paneGap },
      span: rect,
      ratio,
      min: Math.min(minRatio, maxRatio),
      max: Math.max(minRatio, maxRatio),
    });
    visit(node.first, firstRect);
    visit(node.second, secondRect);
  };
  visit(root, bounds);
  return { panes, dividers };
}

// 视口尺寸：分区按它计算，窗口缩放时随之重排。
export const viewportSize = ref({ width: window.innerWidth, height: window.innerHeight });
window.addEventListener("resize", () => {
  viewportSize.value = { width: window.innerWidth, height: window.innerHeight };
});

// 最大化的分区：暂时只显示它（铺满分屏区域），其余分区隐藏但仍在布局里、页面照常保活；再点「还原」或切到别的分区即恢复。不持久化。
export const maximizedPane = shallowRef<PaneModule | undefined>();

// 一级入口导航轨占的左侧列宽（导航轨右缘 + 12，与单屏时页面让出的 --modeSwitchRailOffset 一致）；没有导航轨时为 0。
// 分屏时分区从这一列右边开始排，导航轨单独占一竖列，不压在分区上（modeSwitch.vue 测量后写入）。
export const railInset = ref(0);
// 分屏且导航轨单独占列：左下角用户按钮也挪到导航轨这一列（App.vue），分区里的用户按钮隐藏。
export const splitRail = computed(() => isSplit.value && railInset.value > 0);

export const layoutGeometry = computed(() => {
  const root = splitLayout.value;
  if (root?.kind !== "split") return undefined;
  const { width, height } = viewportSize.value;
  const left = Math.min(railInset.value, Math.max(0, width - paneMinWidth));
  const bounds = { left, top: 0, width: width - left, height };
  const maximized = maximizedPane.value;
  if (maximized && collectModules(root).includes(maximized)) {
    return { panes: new Map<PaneModule, PaneFrame>([[maximized, { ...bounds, edges: { left: true, top: true, right: true, bottom: true } }]]), dividers: [] as DividerFrame[] };
  }
  return layoutFrames(root, bounds);
});

// 分屏可用区域（导航轨列右侧到窗口右下角）：拖动落点预览在不分屏时用它当作唯一的分区。
export const splitBounds = computed<PaneRect>(() => {
  const { width, height } = viewportSize.value;
  const left = Math.min(railInset.value, Math.max(0, width - paneMinWidth));
  return { left, top: 0, width: width - left, height };
});

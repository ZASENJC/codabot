import { shallowRef } from "vue";
import { toast } from "@/components/ui/toast";
import { modeLabel } from "@/lib/modeRoute";
import { isSplit, layoutGeometry, railInset, splitBounds, type PaneModule, type PaneRect } from "@/lib/moduleLayout";
import { dropModule, type DropZone } from "@/lib/moduleSplit";
import { moduleWindowsSupported, openInWindow, recallToMain } from "@/lib/moduleWindows";
import { appMode } from "@/lib/appMode";
import { inWindow } from "@/lib/windowHandoff";

// 模块拖动（docs/moduleSplitDesign.md §2.1、§2.2、MS-D5）：从导航轨入口或分区把手按住拖动。
// 用指针事件 + 指针捕获自实现，不用 HTML5 拖放（Windows 上外壳的原生拖放会吞掉 drop）。
// 按下后移动超过 6px 才进入拖动，之前松手仍是普通点击；拖动结束后吞掉紧随的那次 click。

export type DragSource = "rail" | "pane";
export type DropTarget =
  | { kind: "pane"; module: PaneModule; zone: DropZone; rect: PaneRect; preview: PaneRect }
  | { kind: "window" }
  | { kind: "none" };
export type ModuleDragState = { module: PaneModule; source: DragSource; x: number; y: number; drop: DropTarget };

export const moduleDrag = shallowRef<ModuleDragState>();

const dragThreshold = 6;
const edgeFraction = 0.25;

// 指针所在位置的落点：窗口外是「在新窗口打开」（Coda 不行），导航轨那一列是取消，其余按所在分区分五块（左右上下各 25%，其余为中间）。
function dropAt(module: PaneModule, x: number, y: number): DropTarget {
  const outside = x < 0 || y < 0 || x > window.innerWidth || y > window.innerHeight;
  if (outside) return module !== "bot" && moduleWindowsSupported ? { kind: "window" } : { kind: "none" };
  if (railInset.value > 0 && x < railInset.value) return { kind: "none" };
  let target: PaneModule | undefined;
  let rect: PaneRect | undefined;
  const panes = layoutGeometry.value?.panes;
  if (isSplit.value && panes?.size) {
    for (const [paneModule, frame] of panes) {
      if (x >= frame.left && x <= frame.left + frame.width && y >= frame.top && y <= frame.top + frame.height) {
        target = paneModule;
        rect = frame;
        break;
      }
    }
  } else {
    target = appMode.value;
    rect = splitBounds.value;
  }
  if (!target || !rect) return { kind: "none" };
  const fx = (x - rect.left) / rect.width;
  const fy = (y - rect.top) / rect.height;
  // 离哪条边最近且落在边缘带里就是那一侧，否则是中间。
  const edges: [DropZone, number][] = [["left", fx], ["right", 1 - fx], ["top", fy], ["bottom", 1 - fy]];
  const [nearest, distance] = edges.reduce((best, item) => (item[1] < best[1] ? item : best));
  const zone: DropZone = distance <= edgeFraction ? nearest : "center";
  // 拖到自己所在分区的中间没有意义（四边可以：把自己挪到同一分区的另一侧等于什么也不做，也不显示）。
  if (target === module) return { kind: "none" };
  const half = { width: rect.width / 2, height: rect.height / 2 };
  const preview: PaneRect =
    zone === "left" ? { left: rect.left, top: rect.top, width: half.width, height: rect.height }
    : zone === "right" ? { left: rect.left + half.width, top: rect.top, width: half.width, height: rect.height }
    : zone === "top" ? { left: rect.left, top: rect.top, width: rect.width, height: half.height }
    : zone === "bottom" ? { left: rect.left, top: rect.top + half.height, width: rect.width, height: half.height }
    : rect;
  return { kind: "pane", module: target, zone, rect, preview };
}

let suppressClickUntil = 0;
// 拖动刚结束时的 click 不当作点击入口。
export function consumeDragClick() {
  return performance.now() < suppressClickUntil;
}

async function finishDrop(state: ModuleDragState, screen: { x: number; y: number }) {
  const { module, drop } = state;
  try {
    if (drop.kind === "window") {
      await openInWindow(module as Exclude<PaneModule, "bot">, screen);
      return;
    }
    if (drop.kind !== "pane") return;
    // 拖回主窗口的模块正在独立窗口里：先收回（窗口走完离开流程后关闭），再放进分区。
    if (module !== "bot" && inWindow(module) && !(await recallToMain(module))) return;
    await dropModule(module, drop.module, drop.zone);
  } catch (error) {
    toast.error(error instanceof Error && error.message.trim() ? error.message.trim() : `移动 ${modeLabel(module)} 未完成，请重试`);
  }
}

// 在 element 上按下指针时调用；未超过阈值就松手时什么也不做，交给原来的点击。
export function beginModuleDrag(event: PointerEvent, module: PaneModule, source: DragSource) {
  if (event.button !== 0 || event.pointerType === "touch" || moduleDrag.value) return;
  const element = event.currentTarget as HTMLElement | null;
  if (!element) return;
  const startX = event.clientX;
  const startY = event.clientY;
  const pointerId = event.pointerId;
  let dragging = false;
  const root = document.documentElement;

  const onMove = (move: PointerEvent) => {
    if (move.pointerId !== pointerId) return;
    if (!dragging) {
      if (Math.hypot(move.clientX - startX, move.clientY - startY) < dragThreshold) return;
      dragging = true;
      try { element.setPointerCapture(pointerId); } catch { /* 指针已抬起 */ }
      root.classList.add("moduleDragging");
      // 起拖后让出焦点：按 Esc 取消属于键盘输入，入口若仍有焦点会以 :focus-visible 亮出提示胶囊。
      if (element.contains(document.activeElement)) (document.activeElement as HTMLElement | null)?.blur();
    }
    move.preventDefault();
    moduleDrag.value = { module, source, x: move.clientX, y: move.clientY, drop: dropAt(module, move.clientX, move.clientY) };
  };
  const cleanup = () => {
    element.removeEventListener("lostpointercapture", onCancel);
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    window.removeEventListener("keydown", onKeydown, true);
    root.classList.remove("moduleDragging");
    try { if (element.hasPointerCapture(pointerId)) element.releasePointerCapture(pointerId); } catch { /* 已释放 */ }
    moduleDrag.value = undefined;
  };
  const onUp = (up: PointerEvent) => {
    if (up.pointerId !== pointerId) return;
    const state = moduleDrag.value;
    const wasDragging = dragging;
    cleanup();
    if (!wasDragging || !state) return;
    suppressClickUntil = performance.now() + 400;
    const drop = dropAt(module, up.clientX, up.clientY);
    void finishDrop({ ...state, drop }, { x: up.screenX, y: up.screenY });
  };
  const onCancel = () => {
    if (dragging) suppressClickUntil = performance.now() + 400;
    cleanup();
  };
  const onKeydown = (key: KeyboardEvent) => {
    if (key.key !== "Escape") return;
    key.preventDefault();
    key.stopPropagation();
    onCancel();
  };
  // 在 window 上听移动与抬起：超过阈值后由 element 捕获指针（指针移出窗口仍能收到），事件冒泡到 window。
  element.addEventListener("lostpointercapture", onCancel);
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onCancel);
  window.addEventListener("keydown", onKeydown, true);
}

import { computed, onBeforeUnmount, onMounted, shallowRef } from "vue";

// 高亮真实界面里的元素：每帧读取目标位置（模式切换的揭开动画、卡牌浮起都会让它移动），位置、圆角或窗口尺寸变了才更新。
// 左侧目标（如左侧垂直居中 modeSwitch）在右侧宽度充足时优先将引导窗放在右侧并垂直居中，避免遮挡；否则放在上方或下方空间更大的一侧，放不下时铺满窗口。
export type GuideSpot = { left: number; top: number; width: number; height: number; radius: string };
export type GuideRegionSide = "full" | "above" | "below" | "right";
export type GuideRegion = { left: number; top: number; width: number; height: number; side: GuideRegionSide };

const spotPadding = 8;
const edge = 24;
const gap = 20;
const minRegion = 360;
const minRightWidth = 380;
const compactBelow = 640;

function sameSpot(left: GuideSpot | undefined, right: GuideSpot | undefined) {
  return left?.left === right?.left && left?.top === right?.top && left?.width === right?.width
    && left?.height === right?.height && left?.radius === right?.radius;
}

export function useGuideSpotlight(selector: () => string | undefined, insetTop: () => number) {
  const spot = shallowRef<GuideSpot>();
  const viewport = shallowRef({ width: innerWidth, height: innerHeight });
  let frame = 0;
  let element: HTMLElement | null = null;
  let radius = "0px";

  function read() {
    frame = requestAnimationFrame(read);
    if (viewport.value.width !== innerWidth || viewport.value.height !== innerHeight) viewport.value = { width: innerWidth, height: innerHeight };
    const target = selector();
    const found = target ? document.querySelector<HTMLElement>(target) : null;
    if (found !== element) {
      element = found;
      radius = found ? getComputedStyle(found).borderTopLeftRadius : "0px";
    }
    const rect = element?.getBoundingClientRect();
    let next: GuideSpot | undefined;
    if (rect && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.top < innerHeight) {
      const rawLeft = rect.left - spotPadding;
      const rawTop = rect.top - spotPadding;
      const clampedLeft = Math.max(6, rawLeft);
      const clampedTop = Math.max(6, rawTop);
      const maxWidth = Math.max(0, innerWidth - 6 - clampedLeft);
      const maxHeight = Math.max(0, innerHeight - 6 - clampedTop);
      next = {
        left: clampedLeft,
        top: clampedTop,
        width: Math.min(rect.width + spotPadding * 2 - (clampedLeft - rawLeft), maxWidth),
        height: Math.min(rect.height + spotPadding * 2 - (clampedTop - rawTop), maxHeight),
        radius,
      };
    }
    if (!sameSpot(next, spot.value)) spot.value = next;
  }

  const region = computed<GuideRegion>(() => {
    const vw = viewport.value.width;
    const vh = viewport.value.height;
    const top = insetTop() + edge;
    const fullHeight = Math.max(vh - edge - top, 0);
    const full: GuideRegion = { left: 0, top, width: vw, height: fullHeight, side: "full" };
    const rect = spot.value;
    if (!rect) return full;

    const spotRight = rect.left + rect.width;
    const rightLeft = Math.round(spotRight + gap);
    const rightAvailable = vw - rightLeft - edge;
    const isLeftAnchored = spotRight <= vw * 0.35;
    const blocksVerticalCenter = rect.top < vh * 0.65 && rect.top + rect.height > vh * 0.35;
    const right: GuideRegion = { left: rightLeft, top, width: Math.max(vw - rightLeft, 0), height: fullHeight, side: "right" };
    if (isLeftAnchored && rightAvailable >= minRightWidth && blocksVerticalCenter) {
      return right;
    }

    const above: GuideRegion = { left: 0, top, width: vw, height: rect.top - gap - top, side: "above" };
    const belowTop = rect.top + rect.height + gap;
    const below: GuideRegion = { left: 0, top: belowTop, width: vw, height: vh - edge - belowTop, side: "below" };
    const best = above.height >= below.height ? above : below;
    if (best.height >= minRegion) return best;
    if (isLeftAnchored && rightAvailable >= minRightWidth) return right;
    return full;
  });
  // 空间不够时收起顶部场景，正文在引导窗里滚动。
  const compact = computed(() => region.value.height < compactBelow);

  onMounted(read);
  onBeforeUnmount(() => cancelAnimationFrame(frame));
  return { spot, region, compact, spotPadding };
}

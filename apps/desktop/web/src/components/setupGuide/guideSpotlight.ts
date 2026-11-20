import { computed, onBeforeUnmount, onMounted, shallowRef } from "vue";

// 高亮真实界面里的元素：每帧读取目标位置（模式切换的揭开动画、卡牌浮起都会让它移动），位置、圆角或窗口尺寸变了才更新。
// 引导窗放在目标上方或下方空间更大的一侧；那一侧放不下时铺满整个窗口、盖住目标。
export type GuideSpot = { left: number; top: number; width: number; height: number; radius: string };
export type GuideRegion = { top: number; height: number };

const spotPadding = 8;
const edge = 24;
const gap = 20;
const minRegion = 360;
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
    // display: none（如未显示的模式开关）或移出窗口时不高亮。
    const next = rect && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.top < innerHeight
      ? { left: rect.left - spotPadding, top: rect.top - spotPadding, width: rect.width + spotPadding * 2, height: rect.height + spotPadding * 2, radius }
      : undefined;
    if (!sameSpot(next, spot.value)) spot.value = next;
  }

  const region = computed<GuideRegion>(() => {
    const top = insetTop() + edge;
    const full = { top, height: Math.max(viewport.value.height - edge - top, 0) };
    const rect = spot.value;
    if (!rect) return full;
    const above = { top, height: rect.top - gap - top };
    const belowTop = rect.top + rect.height + gap;
    const below = { top: belowTop, height: viewport.value.height - edge - belowTop };
    const best = above.height >= below.height ? above : below;
    return best.height >= minRegion ? best : full;
  });
  // 空间不够时收起顶部场景，正文在引导窗里滚动。
  const compact = computed(() => region.value.height < compactBelow);

  onMounted(read);
  onBeforeUnmount(() => cancelAnimationFrame(frame));
  return { spot, region, compact, spotPadding };
}

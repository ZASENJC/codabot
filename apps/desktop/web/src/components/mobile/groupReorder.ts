import { onBeforeUnmount, ref, type Ref } from "vue";
import { haptic } from "@/lib/haptics";

// 长按与「关于」页一致：按住 480ms 且没有明显移动才开始，移动超过阈值视为滚动。
const pressDelay = 480;
const moveTolerance = 10;
// 拖到列表上下边缘时自动滚动。
const edgeSize = 56;
const maxScrollSpeed = 14;

type Slot = { id: string; top: number; height: number };

// 手机首页长按分组标题后上下拖动调整分组先后。可排序的分组区块带 data-sort-id；松手时按新顺序交给 onDrop。
export function useGroupReorder(options: {
  scroller: Ref<HTMLElement | undefined>;
  enabled: () => boolean;
  onDrop: (ids: string[]) => Promise<void> | void;
}) {
  const draggingId = ref<string>();
  const dragOffset = ref(0);
  // 拖动中的分组将插到哪个分组之前；"end" 表示放到最后。
  const dropBefore = ref<string>();
  let pointerId: number | undefined;
  let pressTimer: ReturnType<typeof setTimeout> | undefined;
  let origin = { x: 0, y: 0 };
  let startContentY = 0;
  let lastClientY = 0;
  let slots: Slot[] = [];
  let frame = 0;
  let ignoreClick = false;

  const contentY = (clientY: number) => {
    const scroller = options.scroller.value;
    return scroller ? clientY - scroller.getBoundingClientRect().top + scroller.scrollTop : clientY;
  };

  function measure(id: string) {
    const scroller = options.scroller.value;
    if (!scroller) return false;
    const top = scroller.getBoundingClientRect().top - scroller.scrollTop;
    slots = [...scroller.querySelectorAll<HTMLElement>("[data-sort-id]")].map(element => {
      const rect = element.getBoundingClientRect();
      return { id: element.dataset.sortId ?? "", top: rect.top - top, height: rect.height };
    });
    return slots.length > 1 && slots.some(slot => slot.id === id);
  }

  function update(clientY: number) {
    lastClientY = clientY;
    const y = contentY(clientY);
    dragOffset.value = y - startContentY;
    const target = slots.find(slot => slot.id !== draggingId.value && slot.top + slot.height / 2 > y);
    dropBefore.value = target?.id ?? "end";
  }

  function autoScroll() {
    frame = 0;
    const scroller = options.scroller.value;
    if (!draggingId.value || !scroller) return;
    const rect = scroller.getBoundingClientRect();
    const speed = lastClientY < rect.top + edgeSize
      ? -maxScrollSpeed * (1 - Math.max(0, lastClientY - rect.top) / edgeSize)
      : lastClientY > rect.bottom - edgeSize
        ? maxScrollSpeed * (1 - Math.max(0, rect.bottom - lastClientY) / edgeSize)
        : 0;
    if (speed) {
      scroller.scrollTop += speed;
      update(lastClientY);
    }
    frame = requestAnimationFrame(autoScroll);
  }

  // 拖动开始后阻止触摸滚动；尚未开始时照常滚动列表。
  function blockTouchScroll(event: TouchEvent) {
    if (draggingId.value && event.cancelable) event.preventDefault();
  }

  function cleanup() {
    clearTimeout(pressTimer);
    pressTimer = undefined;
    pointerId = undefined;
    cancelAnimationFrame(frame);
    frame = 0;
    draggingId.value = undefined;
    dropBefore.value = undefined;
    dragOffset.value = 0;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    document.removeEventListener("touchmove", blockTouchScroll);
  }

  function press(event: PointerEvent, id: string) {
    ignoreClick = false;
    if (pointerId !== undefined || !event.isPrimary || event.button !== 0 || !options.enabled()) return;
    pointerId = event.pointerId;
    origin = { x: event.clientX, y: event.clientY };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    document.addEventListener("touchmove", blockTouchScroll, { passive: false });
    pressTimer = setTimeout(() => {
      pressTimer = undefined;
      if (!options.enabled() || !measure(id)) return cleanup();
      ignoreClick = true;
      draggingId.value = id;
      startContentY = contentY(origin.y);
      update(origin.y);
      haptic("long");
      frame = requestAnimationFrame(autoScroll);
    }, pressDelay);
  }

  function onMove(event: PointerEvent) {
    if (event.pointerId !== pointerId) return;
    if (pressTimer) {
      if (Math.hypot(event.clientX - origin.x, event.clientY - origin.y) > moveTolerance) cleanup();
      return;
    }
    if (draggingId.value) update(event.clientY);
  }

  function onUp(event: PointerEvent) {
    if (event.pointerId !== pointerId) return;
    const id = draggingId.value;
    const before = dropBefore.value;
    const order = slots.map(slot => slot.id);
    cleanup();
    if (!id || !before) return;
    const rest = order.filter(item => item !== id);
    const index = before === "end" ? rest.length : rest.indexOf(before);
    const next = [...rest.slice(0, index), id, ...rest.slice(index)];
    if (next.every((item, position) => item === order[position])) return;
    haptic("tap");
    void options.onDrop(next);
  }

  // 系统接管手势（来电、切后台等）时放弃本次拖动，不保存。
  function onCancel(event: PointerEvent) {
    if (event.pointerId === pointerId) cleanup();
  }

  // 长按或拖动结束后浏览器仍会补发一次 click，不能顺带折叠分组。
  function consumeClick() {
    const ignored = ignoreClick;
    ignoreClick = false;
    return ignored;
  }

  onBeforeUnmount(cleanup);
  return { draggingId, dragOffset, dropBefore, press, consumeClick };
}

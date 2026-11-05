import { shallowRef, watch, type ComputedRef, type Ref } from "vue";
import type { Virtualizer } from "@tanstack/vue-virtual";
import type { AgentMessage } from "../types";

// 离底部这么近仍算“停在最新消息”，内容增长时继续贴底。
const followGap = 48;
// 新行首帧可能还没挂载（远处跳到底部时），最多再等这么多帧。
const mountFrames = 10;

function token(name: string) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

function springTiming() {
  return { duration: Number.parseFloat(token("--uiDurationSpring")) || 0, easing: token("--uiEaseSpring") || "ease-out" };
}

function translateY(element: Element) {
  const transform = getComputedStyle(element).transform;
  return transform && transform !== "none" ? new DOMMatrixReadOnly(transform).m42 : 0;
}

// 消息列表的滚动跟随与动效：
// - 贴底时内容变高：本帧内直接把滚动设到底（不等虚拟列表下一帧再调，避免先下移再拉回），
//   再给整块内容一个从原位置滑到新位置的位移动画（FLIP），看起来是被平滑顶上去；
// - 本页发出的消息一律滚到底，并从输入框弹出飞到气泡位置；
// - 其他新到的消息、回复中的每段内容各自入场（CSS 类，见 messageList.vue）。
// 是否算新消息按条数增长判断：回复结束换成服务端 ID、打开对话、滚动重新挂载都不播放。
export function useMessageMotion(options: {
  list: Ref<HTMLDivElement | undefined>;
  track: Ref<HTMLDivElement | undefined>;
  virtualizer: Ref<Virtualizer<HTMLDivElement, HTMLDivElement>>;
  messages: ComputedRef<AgentMessage[]>;
  active: () => boolean;
  animated: () => boolean;
}) {
  const enteringIds = shallowRef(new Set<string>());
  const flyingIds = shallowRef(new Set<string>());
  let following = true;
  let lastTop = 0;
  let push: Animation | undefined;

  // 贴底只在往上滚离底部时解除：跳到底部途中虚拟列表先按估算高度滚动、还没到底，这时向下的滚动不算离开。
  watch(options.list, (element, _previous, onCleanup) => {
    if (!element) return;
    const onScroll = () => {
      const atEnd = element.scrollTop + element.clientHeight >= element.scrollHeight - followGap;
      following = atEnd || (following && element.scrollTop >= lastTop);
      lastTop = element.scrollTop;
    };
    element.addEventListener("scroll", onScroll, { passive: true });
    onCleanup(() => element.removeEventListener("scroll", onScroll));
  }, { immediate: true });

  function pushUp(distance: number) {
    const track = options.track.value;
    const { duration } = springTiming();
    if (!track || !duration) return;
    // 上一段还没走完时从当前位置接着走，连续流式输出时是一条平滑的上移。
    const from = (push?.playState === "running" ? translateY(track) : 0) + distance;
    push?.cancel();
    push = track.animate([{ transform: `translateY(${from}px)` }, { transform: "none" }], { duration, easing: token("--uiEaseOutExpo") || "ease-out" });
  }

  watch(() => options.virtualizer.value.getTotalSize(), (size, previous) => {
    const element = options.list.value;
    if (!element || !options.active() || !element.clientHeight) return;
    if (!following) { lastTop = element.scrollTop; return; }
    const target = Math.max(element.scrollHeight - element.clientHeight, 0);
    const moved = target - lastTop;
    if (Math.abs(element.scrollTop - target) > 0.5) element.scrollTop = target;
    lastTop = target;
    // 从很远处跳到底部时不做位移动画，只在一屏以内的增长上平滑过渡。
    if (size > previous && moved > 0 && moved < element.clientHeight && options.animated()) pushUp(moved);
  }, { flush: "post" });

  function flyFromInput(id: string, frame = 0) {
    const list = options.list.value;
    const entry = list?.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(id)}"] > .chatEntry`);
    if (!entry && frame < mountFrames) { requestAnimationFrame(() => flyFromInput(id, frame + 1)); return; }
    flyingIds.value = new Set();
    const input = list?.closest(".agentConversation")?.querySelector(".messageInput");
    const { duration, easing } = springTiming();
    if (!entry || !input || !duration) return;
    const from = Math.max(input.getBoundingClientRect().top - entry.getBoundingClientRect().top, 0);
    entry.animate([
      { transform: `translateY(${from}px) scale(0.86)`, opacity: 0 },
      { opacity: 1, offset: 0.18 },
      { transform: "none", opacity: 1 },
    ], { duration, easing });
  }

  watch(() => options.messages.value.length, (count, previous) => {
    if (count <= previous) return;
    const added = options.messages.value.slice(previous);
    const sent = added.find(item => item.role === "user" && !item.entryId && !item.relay);
    // 直接滚到底，随后各行测量出真实高度时由上面的贴底逻辑逐帧校正，不用虚拟列表按估算高度的多帧对齐。
    const list = options.list.value;
    if (sent && list && !following) {
      following = true;
      list.scrollTop = list.scrollHeight;
    }
    if (!options.animated()) return;
    enteringIds.value = new Set(added.filter(item => !item.streaming && item !== sent).map(item => item.id));
    if (!sent) return;
    flyingIds.value = new Set([sent.id]);
    requestAnimationFrame(() => flyFromInput(sent.id));
  });

  return { enteringIds, flyingIds, settle: () => { enteringIds.value = new Set(); } };
}

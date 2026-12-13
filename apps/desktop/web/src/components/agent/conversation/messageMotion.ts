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
  return { duration: Number.parseFloat(token("--uiDurationSpringGentle")) || 0, easing: token("--uiSpringGentle") || "ease-out" };
}

// cubic-bezier(0.3333, 1, 0.6667, 1) 的横轴满足 x(t) === t，纵轴精确等于 1 - (1 - t)^3，保证续接计算与 WAAPI 曲线完全一致。
function streamTiming() {
  return { duration: Number.parseFloat(token("--uiDurationBase")) || 0, easing: "cubic-bezier(0.3333, 1, 0.6667, 1)" };
}

function easeOutCubic(progress: number) {
  const clamped = Math.min(Math.max(progress, 0), 1);
  return 1 - (1 - clamped) ** 3;
}

// 消息列表的滚动跟随与动效：
// - 贴底时内容变高：本帧内直接同步容器高度并把滚动设到底（不等虚拟列表下一帧再调，避免先下移再拉回），
//   再给整块内容一个从原位置滑到新位置的位移动画（FLIP），看起来是被平滑顶上去；
// - 流式输出时气泡宽高增长：用同曲线的圆角 clip-path 平滑展开气泡边界，既不拉伸文字也不影响行高测量；
// - 本页发出的消息一律滚到底，并从输入框弹出飞到气泡位置；
// - 其他新到的消息、回复中的每段内容各自入场（CSS 类，见 messageList.vue）。
// 是否算新消息按条数增长判断：回复结束换成服务端 ID、打开对话、滚动重新挂载都不播放。
export function useMessageMotion(options: {
  list: Ref<HTMLDivElement | undefined>;
  track: Ref<HTMLDivElement | undefined>;
  virtualizer: Ref<Virtualizer<HTMLDivElement, HTMLDivElement>>;
  messages: ComputedRef<AgentMessage[]>;
  atLatestMessage: Ref<boolean>;
  active: () => boolean;
  animated: () => boolean;
}) {
  const enteringIds = shallowRef(new Set<string>());
  const flyingIds = shallowRef(new Set<string>());
  const { atLatestMessage } = options;
  let lastTop = 0;
  let lastHeight = 0;
  let push: Animation | undefined;
  let pushFrom = 0;
  let pushStart = 0;
  let pushDuration = 0;
  let activeBubble: HTMLElement | undefined;
  let bubbleAnim: Animation | undefined;
  let bubbleFromW = 0;
  let bubbleFromH = 0;
  let bubbleToW = 0;
  let bubbleToH = 0;
  let bubbleStart = 0;
  let bubbleDuration = 0;

  function syncBottom(rectHeight?: number) {
    const element = options.list.value;
    if (!element || !options.active()) return false;
    const height = rectHeight ?? element.clientHeight;
    if (!height) return false;
    const instance = options.virtualizer.value;
    const totalSize = instance.getTotalSize();
    const space = options.track.value?.parentElement;
    if (space) space.style.height = `${totalSize}px`;
    // 空会话的推荐在消息轨道之外。输入框或附件增高时保持开场阅读位置。
    const intro = !options.messages.value.length && element.querySelector(".botIntro");
    const target = intro ? element.scrollTop : Math.max(Math.max(element.scrollHeight, totalSize) - height, 0);
    if (Math.abs(element.scrollTop - target) > 0.5) element.scrollTop = target;
    instance.scrollOffset = element.scrollTop;
    lastTop = element.scrollTop;
    lastHeight = element.clientHeight || height;
    return true;
  }

  function syncViewportHeight() {
    const element = options.list.value;
    if (!element || !options.active()) return false;
    const nextHeight = element.clientHeight;
    if (nextHeight <= 0) {
      lastHeight = 0;
      return false;
    }
    const prevHeight = lastHeight;
    lastHeight = nextHeight;
    if (prevHeight <= 0 || Math.abs(nextHeight - prevHeight) < 0.5) return false;
    if (atLatestMessage.value || !options.messages.value.length && element.querySelector(".botIntro")) {
      return syncBottom(nextHeight);
    }
    const instance = options.virtualizer.value;
    const totalSize = instance.getTotalSize();
    const space = options.track.value?.parentElement;
    if (space) space.style.height = `${totalSize}px`;
    const maxTop = Math.max(Math.max(element.scrollHeight, totalSize) - nextHeight, 0);
    const target = Math.max(0, Math.min(maxTop, lastTop + (prevHeight - nextHeight)));
    if (Math.abs(element.scrollTop - target) > 0.5) element.scrollTop = target;
    instance.scrollOffset = element.scrollTop;
    lastTop = element.scrollTop;
    return true;
  }

  function restoreOffset(offset: number) {
    const element = options.list.value;
    if (!element) return;
    const instance = options.virtualizer.value;
    const totalSize = instance.getTotalSize();
    const space = options.track.value?.parentElement;
    if (space) space.style.height = `${totalSize}px`;
    element.scrollTop = offset;
    instance.scrollOffset = element.scrollTop;
    lastTop = element.scrollTop;
    lastHeight = element.clientHeight;
  }

  function scrollToBottom() {
    atLatestMessage.value = true;
    syncBottom();
  }

  watch(options.active, active => {
    if (!active) lastHeight = 0;
  }, { flush: "sync" });

  // 贴底只在往上滚时解除：跳到底部途中虚拟列表先按估算高度滚动、还没到底，这时向下的滚动不算离开；
  // 输入框长文增高或软键盘压缩视口时，同步保持底缘紧贴输入区顶部上移（回落时同步回退），贴底态直接对齐最底。
  // 往上滚哪怕一点也解除（在底部 48px 以内也算），否则触控板慢慢上滑时会被流式增长一次次拽回底部；
  // 内容变矮时贴底逻辑先同步高度再定位，回弹停在最底部，不算往上滚。往下滚回底部附近恢复贴底。
  watch(options.list, (element, _previous, onCleanup) => {
    if (!element) {
      lastHeight = 0;
      return;
    }
    lastTop = element.scrollTop;
    lastHeight = element.clientHeight;
    const onScroll = () => {
      if (!options.active() || !element.clientHeight) return;
      if (syncViewportHeight()) return;
      if (Math.abs(element.scrollTop - lastTop) < 0.5) return;
      const gap = element.scrollHeight - element.clientHeight - element.scrollTop;
      if (element.scrollTop < lastTop - 0.5 && gap > 1) {
        atLatestMessage.value = false;
        lastTop = element.scrollTop;
      } else if (gap <= followGap) {
        atLatestMessage.value = true;
        lastTop = element.scrollTop;
      } else if (element.scrollTop > lastTop + 0.5) {
        lastTop = element.scrollTop;
      }
    };
    const onViewportResize = () => {
      if (!options.active()) return;
      if (!syncViewportHeight() && atLatestMessage.value) syncBottom();
    };
    let lastWidth = 0;
    const resizeObserver = typeof ResizeObserver !== "undefined"
      ? new ResizeObserver(entries => {
          const entry = entries[0];
          const nextHeight = entry?.contentBoxSize?.[0]?.blockSize ?? entry?.contentRect.height;
          const nextWidth = entry?.contentBoxSize?.[0]?.inlineSize ?? entry?.contentRect.width;
          const widthChanged = nextWidth !== undefined && lastWidth > 0 && Math.abs(nextWidth - lastWidth) >= 0.5;
          if (nextWidth !== undefined) lastWidth = nextWidth;
          if (nextHeight !== undefined && lastHeight > 0 && Math.abs(nextHeight - lastHeight) < 0.5) {
            // 只变宽窄（分屏时拖动分隔条不发 coda:viewport-resize）：内容重排后，贴底的对话仍贴住底部。
            if (widthChanged) onViewportResize();
            return;
          }
          syncViewportHeight();
        })
      : undefined;
    resizeObserver?.observe(element);
    element.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("coda:viewport-resize", onViewportResize);
    onCleanup(() => {
      resizeObserver?.disconnect();
      element.removeEventListener("scroll", onScroll);
      window.removeEventListener("coda:viewport-resize", onViewportResize);
    });
  }, { immediate: true });

  function pushUp(distance: number) {
    const track = options.track.value;
    const { duration, easing } = streamTiming();
    if (!track || !duration) return;
    // 上一段还没走完时按同曲线进度接着走，不读取 getComputedStyle 避免同步强制布局。
    const now = performance.now();
    const progress = push?.playState === "running" && pushDuration > 0 ? (now - pushStart) / pushDuration : 1;
    const current = progress < 1 ? pushFrom * (1 - easeOutCubic(progress)) : 0;
    pushFrom = current + distance;
    pushStart = now;
    pushDuration = duration;
    push?.cancel();
    push = track.animate([{ transform: `translateY(${pushFrom.toFixed(1)}px)` }, { transform: "none" }], { duration, easing });
  }

  function adaptBubble(row: HTMLDivElement) {
    if (!options.animated() || !row.classList.contains("streamingMessage")) return;
    const bubble = row.querySelector<HTMLElement>(":scope > .chatEntry.assistant > .chatDetail > .messageContent > .messageMarkdown[data-streaming-bubble]")
      ?? row.querySelector<HTMLElement>(":scope > .chatEntry.assistant > .chatDetail > .messageContent > .messageMarkdown:last-of-type")
      ?? undefined;
    if (!bubble) return;
    const width = bubble.offsetWidth;
    const height = bubble.offsetHeight;
    if (!width || !height) return;
    if (bubble !== activeBubble) {
      bubbleAnim?.cancel();
      activeBubble = bubble;
      bubbleFromW = width;
      bubbleFromH = height;
      bubbleToW = width;
      bubbleToH = height;
      bubbleStart = 0;
      return;
    }
    const { duration, easing } = streamTiming();
    if (!duration) return;
    const now = performance.now();
    const running = bubbleAnim?.playState === "running" && bubbleDuration > 0;
    const eased = running ? easeOutCubic((now - bubbleStart) / bubbleDuration) : 1;
    const shownW = running ? bubbleFromW + (bubbleToW - bubbleFromW) * eased : bubbleToW;
    const shownH = running ? bubbleFromH + (bubbleToH - bubbleFromH) * eased : bubbleToH;
    const nextFromW = Math.min(shownW, width);
    const nextFromH = Math.min(shownH, height);
    const dw = Math.max(0, width - nextFromW);
    const dh = Math.max(0, height - nextFromH);
    bubbleFromW = nextFromW;
    bubbleFromH = nextFromH;
    bubbleToW = width;
    bubbleToH = height;
    if (dw < 0.5 && dh < 0.5) return;
    bubbleStart = now;
    bubbleDuration = duration;
    bubbleAnim?.cancel();
    bubbleAnim = bubble.animate([
      { clipPath: `inset(0 ${dw.toFixed(1)}px ${dh.toFixed(1)}px 0 round var(--uiRadiusMd))` },
      { clipPath: "inset(0 0 0 0 round var(--uiRadiusMd))" },
    ], { duration, easing });
  }

  watch(() => options.virtualizer.value.getTotalSize(), (size, previous) => {
    const element = options.list.value;
    if (!element || !options.active() || !element.clientHeight) return;
    const space = options.track.value?.parentElement;
    if (space) space.style.height = `${size}px`;
    if (!atLatestMessage.value) {
      if (!syncViewportHeight()) {
        lastTop = element.scrollTop;
        lastHeight = element.clientHeight;
      }
      return;
    }
    const previousTop = lastTop;
    syncBottom();
    const moved = lastTop - previousTop;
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

  let knownIds = new Set(options.messages.value.map(item => item.id));
  watch(() => options.messages.value.map(item => item.id), ids => {
    const added = options.messages.value.filter(item => !knownIds.has(item.id));
    knownIds = new Set(ids);
    if (!added.length) return;
    const sent = added.find(item => item.role === "user" && !item.entryId && !item.relay && !item.link && !item.goalRound);
    // 直接滚到底，随后各行测量出真实高度时由上面的贴底逻辑逐帧校正，不用虚拟列表按估算高度的多帧对齐。
    if (sent) scrollToBottom();
    if (!options.animated()) return;
    enteringIds.value = new Set(added.filter(item => !item.streaming && item !== sent).map(item => item.id));
    if (!sent) return;
    flyingIds.value = new Set([sent.id]);
    requestAnimationFrame(() => flyFromInput(sent.id));
  });

  return { enteringIds, flyingIds, adaptBubble, syncBottom, syncViewportHeight, restoreOffset, scrollToBottom, settle: () => { enteringIds.value = new Set(); } };
}

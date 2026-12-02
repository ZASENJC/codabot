<template>
  <nav
    ref="nav"
    class="chatLocator"
    :class="{ expanded, ready, settled, pulsing: pulsing && !expanded }"
    :style="{ '--tickPitch': `${tickPitch}px`, '--peekSpan': `${peekCount * tickPitch}px`, bottom: inputGap === undefined ? undefined : `${inputGap}px` }"
    aria-label="对话定位"
    @focusin="onFocusIn"
    @focusout="onFocusOut"
    @keydown="onKeydown"
    @pointermove="onPointerMove"
    @pointerleave="onPointerLeave">
    <!-- 鼠标感应区：比刻度宽、比露出的窗口高，按高度对应同一行的刻度；键盘仍用刻度按钮。 -->
    <div class="locatorHotspot" aria-hidden="true" @click="selectAt" @wheel.passive="scrollBy" />
    <ol
      ref="track"
      class="locatorTrack"
      :style="{ '--lift': `${lift}px`, '--rise': `${rise}px` }"
      @scroll.passive="placeCard">
      <li v-for="(item, index) in items" :key="item.id">
        <button
          type="button"
          class="locatorTick"
          :class="{ active: item.id === activeId, hovered: index === hoverIndex }"
          :data-id="item.id"
          :style="{ '--pulse': `var(--pulse${index % 8}, 0)`, '--hump': humpOf(index) }"
          :tabindex="item.id === rovingId ? 0 : -1"
          :aria-label="`跳到第 ${index + 1} 条消息：${item.text.slice(0, 40)}`"
          :aria-current="item.id === activeId ? 'location' : undefined"
          :aria-describedby="card.visible && card.id === item.id ? cardId : undefined"
          @focus="show(item.id)"
          @click="emit('select', item.id)"><i /></button>
      </li>
    </ol>
    <div
      :id="cardId"
      ref="cardEl"
      class="locatorCard"
      :class="{ visible: card.visible, gliding: card.gliding }"
      role="tooltip"
      :style="{ '--cardY': `${card.y}px` }">
      <p class="cardTitle" :class="{ alone: !card.reply }">{{ card.text }}</p>
      <p v-if="card.reply" class="cardReply">{{ card.reply }}</p>
    </div>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, useId, watch } from "vue";
import { hostCapabilities } from "@/lib/host";
import { uiSettings } from "@/stores/settings";
import { useMusicPulse } from "./musicPulse";

// text 是主人的消息，作气泡标题；reply 是 Coda 随后的回复摘要，作气泡正文，还没有回复时省略。
export type LocatorItem = { id: string; text: string; reply?: string };

const { items, activeId } = defineProps<{ items: LocatorItem[]; activeId?: string }>();
const emit = defineEmits<{ select: [id: string] }>();

// 刻度行高与收起时最多露出的条数：8 × 12 = 96px；CSS 经 --tickPitch 读同一个值。
const tickPitch = 12;
const peekCount = 8;
// 标题与正文各只取前 120 字，其余交给行数省略；指针离开后稍等再收起，掠过边缘时不来回开合。
const previewLength = 120;
const collapseDelay = 160;
const edgeGap = 4;

const cardId = useId();
const nav = ref<HTMLElement>();
const track = ref<HTMLOListElement>();
const cardEl = ref<HTMLDivElement>();
const ready = ref(false);
const pointerInside = ref(false);
const keyboardInside = ref(false);
const focusId = ref<string>();
const expanded = computed(() => pointerInside.value || keyboardInside.value);
// 只有一个刻度可 Tab 进入，其余用方向键移动。
const rovingId = computed(() => items.some(item => item.id === focusId.value) ? focusId.value : activeId ?? items[0]?.id);
const card = reactive({ id: "", text: "", reply: "", y: 0, visible: false, gliding: false });
// 正在预览的刻度序号；没有预览时为 -1。
const hoverIndex = computed(() => card.visible ? items.findIndex(item => item.id === card.id) : -1);
// 悬停驼峰：正在预览的刻度伸到最长（1），上下各 3 条按距离逐渐变短，再往外与平时一样（0）。
const humpRadius = 4;
const humpOf = (index: number) => hoverIndex.value < 0 ? 0 : Math.max(0, 1 - Math.abs(index - hoverIndex.value) / humpRadius) ** 1.3;
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
let collapseTimer = 0;
let cardToken = 0;
let resizeObserver: ResizeObserver | undefined;
let lastHeight = -1;
const inputGap = ref<number>();
// 定位条可见（Coda 页切走时高度为 0）且页面在前台时才连接律动流；减弱动效时不连接。
const shown = ref(false);
const pageVisible = ref(document.visibilityState === "visible");
const syncPageVisible = () => { pageVisible.value = document.visibilityState === "visible"; };
document.addEventListener("visibilitychange", syncPageVisible);
const motionReduced = ref(reducedMotion.matches);
const syncMotion = () => { motionReduced.value = reducedMotion.matches; };
reducedMotion.addEventListener("change", syncMotion);
// 收起时 8 条刻度按序号轮流对应 8 段频带；展开预览时停住律动，不干扰阅读。
const { playing: pulsing } = useMusicPulse(nav, () => hostCapabilities.musicPulse && uiSettings.value.musicPulse && shown.value && pageVisible.value && !motionReduced.value);
// 收起时刻度整体下移的距离（当前项太靠前、滚到顶也进不了底部窗口时）与进入动画的上滑距离；settled 为真时位移带过渡。
const lift = ref(0);
const rise = ref(0);
const settled = ref(false);

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), Math.max(min, max));
const tickOf = (id: string) => track.value?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) ?? undefined;

// 轨道没有额外空白：刻度少时贴底排列，刻度多时正常滚动，滚到顶就停，展开时铺满右侧。
// 收起态露出的窗口贴在定位条底部，当前项尽量落在窗口中间、靠近最新消息时末条贴底；
// 当前项太靠前时先滚到顶，剩下的距离用整体下移补上，展开时下移归零，刻度上滑铺满。
function layoutWindow(element: HTMLElement) {
  const view = element.clientHeight;
  const span = Math.min(peekCount * tickPitch, view);
  const content = items.length * tickPitch;
  const index = Math.max(items.findIndex(item => item.id === activeId), 0);
  const center = Math.max(view - content, 0) + index * tickPitch + tickPitch / 2;
  const want = view - span / 2;
  const scrollTop = clamp(center - want, 0, content - view);
  return { scrollTop, lift: Math.max(want - (center - scrollTop), 0) };
}

function syncWindow(smooth: boolean) {
  const element = track.value;
  if (!element || !element.clientHeight || expanded.value) return;
  const next = layoutWindow(element);
  lift.value = next.lift;
  if (Math.abs(element.scrollTop - next.scrollTop) >= 1) element.scrollTo({ top: next.scrollTop, behavior: smooth && !reducedMotion.matches ? "smooth" : "auto" });
}

// 进入对话（定位条首次显示或对话页从隐藏切回）：先就位，再让刻度从一个窗口高度以下往上滑入，减速收尾。
// 刚进入时消息行高还在测量，当前项会变；这段时间内变化就从头重放上滑，不长距离滚动。
const enterWindow = 600;
let enterUntil = 0;

function enter() {
  enterUntil = performance.now() + enterWindow;
  // 先关掉位移过渡再就位，下移量的变化不带动画。
  settled.value = false;
  syncWindow(false);
  if (reducedMotion.matches) return;
  rise.value = peekCount * tickPitch;
  // 等无过渡的起点画出来后再打开过渡、归零，否则浏览器会直接跳到终点。
  requestAnimationFrame(() => requestAnimationFrame(() => {
    settled.value = true;
    rise.value = 0;
  }));
}

// ACT: 输入框属于对话组件，这里在挂载点内按类名找到它量出顶边；找不到时沿用样式里的默认底边。
function inputOf() {
  return nav.value?.parentElement?.querySelector<HTMLElement>(".composerDock .messageInput") ?? undefined;
}

function measureGap() {
  const host = nav.value?.parentElement;
  const input = inputOf();
  if (!host || !input?.offsetHeight) return;
  inputGap.value = Math.round(host.getBoundingClientRect().bottom - input.getBoundingClientRect().top);
}

// 指针所在高度上的刻度：取轨道中线与该高度交点处的刻度；收起时被裁掉的刻度不参与命中。
function tickAt(clientY: number) {
  const rect = track.value?.getBoundingClientRect();
  if (!rect) return undefined;
  return document.elementsFromPoint(rect.left + rect.width / 2, clientY).find((element): element is HTMLElement => element instanceof HTMLElement && element.classList.contains("locatorTick"));
}

// 悬停委托在整个定位条上（刻度与感应区）：在同一行任意位置都对应那条刻度，换行时气泡直接滑到新位置。
function onPointerMove(event: PointerEvent) {
  clearTimeout(collapseTimer);
  pointerInside.value = true;
  const id = tickAt(event.clientY)?.dataset.id;
  if (id && (id !== card.id || !card.visible)) void show(id);
}

function selectAt(event: MouseEvent) {
  const id = tickAt(event.clientY)?.dataset.id;
  if (id) emit("select", id);
}

// 感应区不是滚动容器，滚轮转给轨道。
function scrollBy(event: WheelEvent) {
  track.value?.scrollBy({ top: event.deltaY });
}

function onPointerLeave() {
  if (!keyboardInside.value) hide();
  clearTimeout(collapseTimer);
  collapseTimer = window.setTimeout(() => { pointerInside.value = false; }, collapseDelay);
}

// 只有键盘聚焦才展开；点击按钮也会聚焦，否则指针离开后仍停在展开态。
function onFocusIn(event: FocusEvent) {
  const target = event.target as HTMLElement;
  focusId.value = target.dataset.id;
  if (target.matches(":focus-visible")) keyboardInside.value = true;
}

function onFocusOut(event: FocusEvent) {
  if (nav.value?.contains(event.relatedTarget as Node | null)) return;
  keyboardInside.value = false;
  if (!pointerInside.value) hide();
}

const moves: Record<string, (index: number) => number> = { ArrowUp: index => index - 1, ArrowDown: index => index + 1, Home: () => 0, End: () => items.length - 1 };
function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") return hide();
  const move = moves[event.key];
  const index = items.findIndex(item => item.id === (event.target as HTMLElement).dataset.id);
  if (!move || index < 0) return;
  event.preventDefault();
  const next = items[clamp(move(index), 0, items.length - 1)];
  if (next) tickOf(next.id)?.focus();
}

async function show(id: string) {
  const item = items.find(entry => entry.id === id);
  if (!item) return;
  const token = ++cardToken;
  card.gliding = card.visible;
  card.id = id;
  card.text = item.text.replace(/\s+/g, " ").slice(0, previewLength);
  card.reply = item.reply?.slice(0, previewLength) ?? "";
  // 等新文字排版后再量高度；气泡始终在 DOM 里（visibility 隐藏），可以直接测量。
  await nextTick();
  if (token !== cardToken) return;
  card.visible = true;
  placeCard();
}

function hide() {
  cardToken++;
  card.visible = false;
  card.gliding = false;
}

// 气泡中心对齐刻度；靠近定位条上下端时收在定位条内。
function placeCard() {
  if (!card.visible) return;
  const tick = tickOf(card.id);
  if (!nav.value || !tick || !cardEl.value) return;
  const box = nav.value.getBoundingClientRect();
  const rect = tick.getBoundingClientRect();
  const tickY = rect.top + rect.height / 2 - box.top;
  const half = cardEl.value.offsetHeight / 2;
  card.y = clamp(tickY, half + edgeGap, box.height - half - edgeGap);
}

const follow = () => performance.now() < enterUntil ? enter() : syncWindow(true);
watch(() => activeId, follow);
// 展开时下移与上滑都由样式归零；收起时把当前项滑回窗口。
watch(expanded, value => { if (!value) syncWindow(true); });
watch(() => items.length, () => nextTick(follow));

onMounted(() => {
  // 首帧定好窗口后再开过渡，避免挂载时从全量收拢一次。
  requestAnimationFrame(() => { ready.value = true; });
  // 对话页用 v-show 切换：轨道高度从 0 变为可见时算一次进入，播放上滑动画；其余尺寸变化只校正位置。
  resizeObserver = new ResizeObserver(() => {
    measureGap();
    const height = track.value?.clientHeight ?? 0;
    const appeared = lastHeight <= 0 && height > 0;
    lastHeight = height;
    shown.value = height > 0;
    if (appeared) enter();
    else syncWindow(false);
    placeCard();
  });
  if (track.value) resizeObserver.observe(track.value);
  const input = inputOf();
  if (input) resizeObserver.observe(input);
});

onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", syncPageVisible);
  reducedMotion.removeEventListener("change", syncMotion);
  clearTimeout(collapseTimer);
  resizeObserver?.disconnect();
});
</script>

<style lang="scss" scoped>
// 挂在 Coda 对话页右缘（窗口右侧），上方让开用量胶囊，下方让开输入区；只在桌面且指针可悬停时出现。
.chatLocator {
  position: absolute;
  top: var(--chatLocatorTop, var(--uiSpace12));
  right: var(--chatLocatorRight, var(--uiSpace12));
  bottom: calc(var(--bottomInset, 0px) + 64px);
  z-index: 1;
  display: flex;
  align-items: center;
  pointer-events: none;
  transition: right var(--uiDurationSlow) var(--uiEaseOutExpo);

  // 感应区：刻度本身已加宽到 56，这里只在收起时往上多出 32，展开后覆盖整列；压在刻度下面，刻度按钮仍可直接点。
  .locatorHotspot {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 100%;
    height: calc(var(--peekSpan) + var(--uiSpace32));
    cursor: pointer;
    pointer-events: auto;
  }

  &.expanded .locatorHotspot { height: 100%; }

  .locatorTrack {
    position: relative;
    z-index: 1;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    height: 100%;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
    // 收起：只露出定位条底部的一段（底边与输入框顶部齐平）；被裁掉的部分同时不响应指针。
    clip-path: inset(calc(100% - var(--peekSpan)) 0 0 0);
    pointer-events: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }

    // 刻度少时贴底排列；用自动外边距而不是 flex-end，刻度多时仍能滚到第一条。
    > li {
      flex-shrink: 0;
      translate: 0 calc(var(--lift, 0px) + var(--rise, 0px));
    }
    > li:first-child { margin-top: auto; }
  }

  // 收起用对称缓入缓出，展开用指数减速跟手；时长取 token，减弱动效时归零。展开时不加底板，只放开裁切。
  &.ready .locatorTrack {
    transition: clip-path var(--uiDurationFold) var(--uiEaseInOut);
  }

  // 刻度整体位移（进入时上滑、展开时补满）只动 translate。
  &.settled .locatorTrack > li {
    transition: translate var(--uiDurationSpringGentle) var(--uiSpringGentle);
  }

  &.expanded .locatorTrack {
    clip-path: inset(0 0 0 0);
    transition-duration: var(--uiDurationSlow);
    transition-timing-function: var(--uiEaseOutExpo);

    > li { translate: 0 0; }
  }

  .locatorTick {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    box-sizing: border-box;
    // 整行都是触发区：刻度靠右，悬停的那条向左伸长到接近气泡。
    width: 56px;
    height: var(--tickPitch);
    padding: 0 var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    cursor: pointer;

    // 刻度按最长 40px 画，平时一律缩到 10px，当前项只靠颜色区分（--uiTickIdle / --uiTickActive）；悬停时按驼峰（--hump，0–1）伸长。只动 transform，自右端伸缩。
    i {
      width: 40px;
      height: 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTickIdle);
      transform: scaleX(calc(0.25 + 0.75 * var(--hump, 0)));
      transform-origin: right center;
      transition: transform var(--uiDurationBase) var(--uiEaseOutExpo), background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.active i { background: var(--uiTickActive); }
    &.hovered i { background: var(--uiTextPrimary); }
    &:focus { outline: none; }
    &:focus-visible { background: var(--uiBrandTintStrong); }
  }

  // 音乐律动：刻度按所对应频段的强度（--pulse，0–1）在平时长度上向左伸长，节拍到来时整体提亮一下；
  // 逐帧数值约 30 帧/秒，用短线性过渡衔接。只在收起时生效，减弱动效时不律动。
  @media (prefers-reduced-motion: no-preference) {
    &.pulsing .locatorTick {
      i {
        transform: scaleX(calc(0.25 + var(--pulse, 0) * 0.6));
        background: color-mix(in oklch, var(--uiTextPrimary) calc(var(--pulseGlow, 0) * 100%), var(--uiTickIdle));
        transition: transform var(--uiDurationInstant) linear, background-color var(--uiDurationInstant) linear;
      }

      &.active i { background: var(--uiTickActive); }
    }
  }

  // 预览气泡：按 §11.3 浮层规格（bgElevated 实色、无描边、圆角 lg 18、阴影 e2、宽 320）；标题一行是主人的消息，正文最多三行是 Coda 的回复。
  // 在刻度左侧，垂直中心对齐刻度；不响应指针，不挡感应区。
  .locatorCard {
    position: absolute;
    top: var(--cardY, 0px);
    // 贴在伸长后的刻度左端：刻度左端距定位条左缘 12px，留 6px 与触发器间距。
    right: calc(100% - var(--uiSpace6));
    z-index: 2;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    width: 320px;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
    opacity: 0;
    visibility: hidden;
    translate: var(--uiSpace4) -50%;
    pointer-events: none;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard), translate var(--uiDurationBase) var(--uiEaseOutExpo), visibility 0s linear var(--uiDurationFast);

    &.visible {
      opacity: 1;
      visibility: visible;
      translate: 0 -50%;
      transition-delay: 0s;
    }

    // 已显示时换刻度：气泡沿刻度滑过去，不重新淡入。
    &.visible.gliding {
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard), translate var(--uiDurationBase) var(--uiEaseOutExpo), top var(--uiDurationFast) var(--uiEaseStandard);
    }

    p {
      display: -webkit-box;
      margin: 0;
      overflow: hidden;
      overflow-wrap: anywhere;
      -webkit-box-orient: vertical;
    }

    // 标题单行省略；还没有回复时只有标题，放宽到三行。
    .cardTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
      -webkit-line-clamp: 1;

      &.alone { -webkit-line-clamp: 3; }
    }

    .cardReply {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      -webkit-line-clamp: 3;
    }
  }
}
</style>

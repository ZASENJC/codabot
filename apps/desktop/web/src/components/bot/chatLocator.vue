<template>
  <nav
    ref="nav"
    class="chatLocator"
    :class="{ expanded, ready }"
    :style="{ '--tickPitch': `${tickPitch}px` }"
    aria-label="对话定位"
    @focusin="onFocusIn"
    @focusout="onFocusOut"
    @keydown="onKeydown">
    <ol
      ref="track"
      class="locatorTrack"
      :style="{ '--clipTop': `${clip.top}px`, '--clipBottom': `${clip.bottom}px` }"
      @pointerover="onPointerOver"
      @pointerleave="onPointerLeave"
      @scroll.passive="placeCard">
      <li v-for="(item, index) in items" :key="item.id">
        <button
          type="button"
          class="locatorTick"
          :class="{ active: item.id === activeId }"
          :data-id="item.id"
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
      :style="{ '--cardY': `${card.y}px`, '--tailY': `${card.tailY}px` }">
      <p class="cardText">{{ card.text }}</p>
    </div>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, useId, watch } from "vue";

export type LocatorItem = { id: string; text: string };

const { items, activeId } = defineProps<{ items: LocatorItem[]; activeId?: string }>();
const emit = defineEmits<{ select: [id: string] }>();

// 刻度行高与收起时露出的条数：12 × 18 = 216px；CSS 经 --tickPitch 读同一个值。
const tickPitch = 18;
const peekCount = 12;
// 气泡只取前 120 字，其余交给三行省略；指针离开后稍等再收起，掠过边缘时不来回开合。
const previewLength = 120;
const collapseDelay = 160;
const edgeGap = 4;
const tailInset = 12;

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
const clip = reactive({ top: 0, bottom: 0 });
const card = reactive({ id: "", text: "", y: 0, tailY: 0, visible: false, gliding: false });
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
let collapseTimer = 0;
let cardToken = 0;
let resizeObserver: ResizeObserver | undefined;

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), Math.max(min, max));
const tickOf = (id: string) => track.value?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) ?? undefined;

// 收起态：当前项滚到轨道中间，只露出以它为中心的 peekCount 条；靠近两端时窗口贴边。展开时不动滚动位置。
function syncWindow(smooth: boolean) {
  const element = track.value;
  if (!element || expanded.value) return;
  const view = element.clientHeight;
  const span = Math.min(peekCount * tickPitch, view);
  const index = Math.max(items.findIndex(item => item.id === activeId), 0);
  const center = index * tickPitch + tickPitch / 2;
  const scrollTop = clamp(center - view / 2, 0, element.scrollHeight - view);
  const top = clamp(center - scrollTop - span / 2, 0, view - span);
  clip.top = top;
  clip.bottom = view - span - top;
  if (Math.abs(element.scrollTop - scrollTop) >= 1) element.scrollTo({ top: scrollTop, behavior: smooth && !reducedMotion.matches ? "smooth" : "auto" });
}

// 悬停委托在轨道上：刻度之间移动时气泡不卸载，直接滑到新位置。
function onPointerOver(event: PointerEvent) {
  clearTimeout(collapseTimer);
  pointerInside.value = true;
  const id = (event.target as HTMLElement).closest<HTMLElement>(".locatorTick")?.dataset.id;
  if (id) void show(id);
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

// 气泡中心对齐刻度；靠近定位条上下端时收在定位条内，尾巴仍指向刻度。
function placeCard() {
  if (!card.visible) return;
  const tick = tickOf(card.id);
  if (!nav.value || !tick || !cardEl.value) return;
  const box = nav.value.getBoundingClientRect();
  const rect = tick.getBoundingClientRect();
  const tickY = rect.top + rect.height / 2 - box.top;
  const half = cardEl.value.offsetHeight / 2;
  card.y = clamp(tickY, half + edgeGap, box.height - half - edgeGap);
  card.tailY = clamp(tickY - card.y + half, tailInset, half * 2 - tailInset);
}

watch(() => activeId, () => syncWindow(true));
watch(expanded, value => { if (!value) syncWindow(true); });
watch(() => items.length, () => nextTick(() => syncWindow(false)));

onMounted(() => {
  syncWindow(false);
  // 首帧定好窗口后再开过渡，避免挂载时从全量收拢一次。
  requestAnimationFrame(() => { ready.value = true; });
  resizeObserver = new ResizeObserver(() => { syncWindow(false); placeCard(); });
  if (track.value) resizeObserver.observe(track.value);
});

onBeforeUnmount(() => {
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

  .locatorTrack {
    max-height: 100%;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
    border-radius: var(--uiRadiusMd);
    // 收起：只露出以当前项为中心的一段；被裁掉的部分同时不响应指针。
    clip-path: inset(var(--clipTop, 0px) 0 var(--clipBottom, 0px) 0 round var(--uiRadiusMd));
    pointer-events: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }
  }

  // 收起用对称缓入缓出，展开用指数减速跟手；时长取 token，减弱动效时归零。
  &.ready .locatorTrack {
    transition: clip-path var(--uiDurationFold) var(--uiEaseInOut), background-color var(--uiDurationBase) var(--uiEaseStandard);
  }

  &.expanded .locatorTrack {
    clip-path: inset(0 0 0 0 round var(--uiRadiusMd));
    background: var(--uiFillSubtle);
    transition-duration: var(--uiDurationSlow);
    transition-timing-function: var(--uiEaseOutExpo);
  }

  .locatorTick {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    box-sizing: border-box;
    width: 24px;
    height: var(--tickPitch);
    padding: 0 var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    cursor: pointer;

    i {
      width: 10px;
      height: 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      transition: width var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover i { width: 14px; background: var(--uiTextSecondary); }
    &.active i { width: 16px; background: var(--uiTextPrimary); }
    &:focus { outline: none; }
    &:focus-visible { background: var(--uiBrandTintStrong); }
  }

  // 预览气泡：固定宽度、最多三行；在刻度左侧，垂直中心对齐刻度，尾巴指向刻度。
  .locatorCard {
    position: absolute;
    top: var(--cardY, 0px);
    right: calc(100% + var(--uiSpace8));
    z-index: 2;
    box-sizing: border-box;
    width: 240px;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowMenu);
    color: var(--uiTextPrimary);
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

    &::after {
      content: "";
      position: absolute;
      top: var(--tailY, 50%);
      right: calc(var(--uiSpace4) * -1);
      width: var(--uiSpace8);
      height: var(--uiSpace8);
      background: inherit;
      translate: 0 -50%;
      rotate: 45deg;
    }

    .cardText {
      display: -webkit-box;
      margin: 0;
      overflow: hidden;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      overflow-wrap: anywhere;
      -webkit-box-orient: vertical;
      -webkit-line-clamp: 3;
    }
  }
}
</style>

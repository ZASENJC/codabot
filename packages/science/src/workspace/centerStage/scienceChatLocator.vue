<template>
  <nav
    v-if="items.length"
    ref="navRef"
    class="scienceChatLocator"
    :class="{ expanded }"
    :style="{ '--tickPitch': `${tickPitch}px` }"
    aria-label="对话定位刻度"
    @focusin="onFocusIn"
    @focusout="onFocusOut"
    @keydown="onKeydown"
    @pointermove="onPointerMove"
    @pointerleave="onPointerLeave">
    <div class="locatorHotspot" aria-hidden="true" @click="selectAt" @wheel.passive="scrollBy" />
    <ol ref="trackRef" class="locatorTrack" @scroll.passive="placeCard">
      <li v-for="(item, index) in items" :key="item.id">
        <button
          type="button"
          class="locatorTick"
          :class="{ active: item.id === activeId, hovered: index === hoverIndex }"
          :data-id="item.id"
          :style="{ '--hump': humpOf(index) }"
          :tabindex="item.id === rovingId ? 0 : -1"
          :aria-label="`跳到第 ${index + 1} 轮对话：${item.text.slice(0, 40)}`"
          :aria-current="item.id === activeId ? 'location' : undefined"
          :aria-describedby="card.visible && card.id === item.id ? cardId : undefined"
          @focus="show(item.id)"
          @click="emit('select', item.id)">
          <i />
        </button>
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
import { computed, nextTick, onBeforeUnmount, reactive, ref, useId, watch } from "vue";

export type ScienceLocatorItem = {
  id: string;
  text: string;
  reply?: string;
};

const { items, activeId } = defineProps<{
  items: readonly ScienceLocatorItem[];
  activeId?: string;
}>();

const emit = defineEmits<{
  select: [id: string];
}>();

const tickPitch = 12;
const previewLength = 120;
const collapseDelay = 160;
const edgeGap = 6;
const humpRadius = 4;

const cardId = useId();
const navRef = ref<HTMLElement>();
const trackRef = ref<HTMLOListElement>();
const cardEl = ref<HTMLDivElement>();
const pointerInside = ref(false);
const keyboardInside = ref(false);
const focusId = ref<string>();
const expanded = computed(() => pointerInside.value || keyboardInside.value);
const rovingId = computed(() =>
  items.some(item => item.id === focusId.value) ? focusId.value : activeId ?? items[0]?.id,
);

const card = reactive({
  id: "",
  text: "",
  reply: "",
  y: 0,
  visible: false,
  gliding: false,
});

const hoverIndex = computed(() => (card.visible ? items.findIndex(item => item.id === card.id) : -1));
const humpOf = (index: number) =>
  hoverIndex.value < 0 ? 0 : Math.max(0, 1 - Math.abs(index - hoverIndex.value) / humpRadius) ** 1.3;

let collapseTimer = 0;
let cardToken = 0;

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), Math.max(min, max));
const tickOf = (id: string) => trackRef.value?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) ?? undefined;

function tickAt(clientY: number) {
  const rect = trackRef.value?.getBoundingClientRect();
  if (!rect) return undefined;
  return document
    .elementsFromPoint(rect.left + rect.width / 2, clientY)
    .find((element): element is HTMLElement => element instanceof HTMLElement && element.classList.contains("locatorTick"));
}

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

function scrollBy(event: WheelEvent) {
  trackRef.value?.scrollBy({ top: event.deltaY });
}

function onPointerLeave() {
  if (!keyboardInside.value) hide();
  clearTimeout(collapseTimer);
  collapseTimer = window.setTimeout(() => {
    pointerInside.value = false;
  }, collapseDelay);
}

function onFocusIn(event: FocusEvent) {
  const target = event.target as HTMLElement;
  focusId.value = target.dataset.id;
  if (target.matches(":focus-visible")) keyboardInside.value = true;
}

function onFocusOut(event: FocusEvent) {
  if (navRef.value?.contains(event.relatedTarget as Node | null)) return;
  keyboardInside.value = false;
  if (!pointerInside.value) hide();
}

const moves: Record<string, (index: number) => number> = {
  ArrowUp: index => index - 1,
  ArrowDown: index => index + 1,
  Home: () => 0,
  End: () => items.length - 1,
};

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
  card.text = item.text.replace(/\s+/g, " ").trim().slice(0, previewLength);
  card.reply = item.reply?.replace(/\s+/g, " ").trim().slice(0, previewLength) ?? "";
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

function placeCard() {
  if (!card.visible) return;
  const tick = tickOf(card.id);
  if (!navRef.value || !tick || !cardEl.value) return;
  const box = navRef.value.getBoundingClientRect();
  const rect = tick.getBoundingClientRect();
  const tickY = rect.top + rect.height / 2 - box.top;
  const half = cardEl.value.offsetHeight / 2;
  const maxY = Math.max(half + edgeGap, box.height - half - edgeGap);
  card.y = clamp(tickY, Math.min(half + edgeGap, maxY), maxY);
}

watch(
  () => activeId,
  id => {
    if (!id || expanded.value) return;
    tickOf(id)?.scrollIntoView({ block: "nearest" });
  },
);

onBeforeUnmount(() => {
  clearTimeout(collapseTimer);
});
</script>

<style scoped lang="scss">
// 对话左侧垂直居中刻度条（沿用 Bot chatLocator 视觉语言，自左端向右伸长并在右侧展开预览卡片）。
.scienceChatLocator {
  position: absolute;
  top: 50%;
  left: var(--uiSpace4);
  z-index: var(--uiZSticky);
  display: flex;
  align-items: center;
  max-height: min(62%, 360px);
  transform: translateY(-50%);
  pointer-events: none;

  .locatorHotspot {
    position: absolute;
    inset: calc(-1 * var(--uiSpace12)) 0;
    cursor: pointer;
    pointer-events: auto;
  }

  .locatorTrack {
    position: relative;
    z-index: 1;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    max-height: inherit;
    margin: 0;
    padding: var(--uiSpace4) 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
    pointer-events: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }

    > li {
      flex-shrink: 0;
    }
  }

  .locatorTick {
    display: flex;
    justify-content: flex-start;
    align-items: center;
    box-sizing: border-box;
    width: 44px;
    height: var(--tickPitch);
    padding: 0 var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    cursor: pointer;

    // 刻度按最长 32px 绘制，平时缩至 10px，悬停时按驼峰自左端向右伸长。
    i {
      width: 32px;
      height: 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTickIdle);
      transform: scaleX(calc(0.32 + 0.68 * var(--hump, 0)));
      transform-origin: left center;
      transition:
        transform var(--uiDurationBase) var(--uiEaseOutExpo),
        background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.active i {
      background: var(--uiTickActive);
      transform: scaleX(calc(0.5 + 0.5 * var(--hump, 0)));
    }

    &.hovered i {
      background: var(--uiTextPrimary);
    }

    &:focus { outline: none; }
    &:focus-visible { background: var(--uiFocusPlate); }
  }

  .locatorCard {
    position: absolute;
    top: var(--cardY, 50%);
    left: calc(100% + var(--uiSpace4));
    z-index: 2;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    width: min(300px, 52cqw);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);
    opacity: 0;
    visibility: hidden;
    translate: calc(-1 * var(--uiSpace4)) -50%;
    pointer-events: none;
    transition:
      opacity var(--uiDurationFast) var(--uiEaseStandard),
      translate var(--uiDurationBase) var(--uiEaseOutExpo),
      visibility 0s linear var(--uiDurationFast);

    &.visible {
      opacity: 1;
      visibility: visible;
      translate: 0 -50%;
      transition-delay: 0s;
    }

    &.visible.gliding {
      transition:
        opacity var(--uiDurationFast) var(--uiEaseStandard),
        translate var(--uiDurationBase) var(--uiEaseOutExpo),
        top var(--uiDurationFast) var(--uiEaseStandard);
    }

    p {
      display: -webkit-box;
      margin: 0;
      overflow: hidden;
      overflow-wrap: anywhere;
      -webkit-box-orient: vertical;
    }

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

// 窄宽度：不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）；无悬停设备照旧按媒体查询。
@media (max-width: 640px) {
  :where(:root:not(.moduleSplit)) .scienceChatLocator {
    display: none;
  }
}

@container codaPane (max-width: 640px) {
  .scienceChatLocator {
    display: none;
  }
}

@media (hover: none) {
  .scienceChatLocator {
    display: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .scienceChatLocator .locatorTick i,
  .scienceChatLocator .locatorCard {
    transition: none;
  }
}
</style>

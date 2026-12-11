<template>
  <section
    ref="carousel"
    class="projectCarousel"
    :style="layout.style"
    aria-roledescription="carousel"
    aria-label="项目"
    @keydown="handleKeydown"
    @wheel="handleWheel"
    @pointerdown="press"
    @pointermove="handlePointer"
    @pointerup="release"
    @pointercancel="release">
    <div class="track">
      <div
        v-for="(project, index) in projects"
        v-show="index - active >= -layout.leftReach && index - active <= layout.rightReach"
        :key="project.directory"
        class="slide"
        :class="{ active: index === active }"
        :data-index="index"
        role="group"
        aria-roledescription="slide"
        :aria-label="`${index + 1} / ${projects.length}`">
        <projectCard
          :project="project"
          :disabled="disabled"
          :tabbable="index === active"
          @open="openCard(index, project)"
          @rename="emit('rename', project)"
          @remove="emit('remove', project)"
          @menu="emit('menu', $event, project)" />
      </div>
    </div>
    <button class="createButton floatButton" type="button" :disabled="disabled" :aria-busy="busy" aria-label="新建项目" title="选择空文件夹新建，或打开已有项目" @click="emit('create')">
      <component :is="spinnerIcon" v-if="busy" class="isLoading" :size="20" />
      <icon-plus v-else :size="20" aria-hidden="true" />
    </button>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useHost, type WorkbenchProject } from "../host";
import projectCard from "./projectCard.vue";

const { createEasedFollow, components: { spinnerIcon } } = useHost();

const props = defineProps<{ projects: WorkbenchProject[]; disabled?: boolean; busy?: boolean }>();
const emit = defineEmits<{ open: [project: WorkbenchProject]; create: []; rename: [project: WorkbenchProject]; remove: [project: WorkbenchProject]; menu: [event: MouseEvent, project: WorkbenchProject] }>();
const carousel = ref<HTMLElement>();
// 最接近正中的项目；位置本身是小数，每帧直接写进 CSS 变量，不触发组件重渲染。
const active = ref(0);
const rowWidth = ref(0);
// 「+」按钮 44px 加 8px 间距，固定在行右侧，不计入卡片格位。
const createSpace = 52;

// ACT: 留白 5%（≥12px）；右侧邻卡放不下时先把步距从 0.92 压到 0.6 倍卡宽，再缩卡，保证至少两张可见。
const layout = computed(() => {
  const width = rowWidth.value;
  if (!width) return { stride: 276, leftReach: 2, rightReach: 2, style: undefined };
  const margin = Math.max(12, width * 0.05);
  const right = width / 2 - margin - createSpace;
  let card = Math.min(300, Math.max(220, width * 0.24));
  let ratio = Math.min(0.92, right / card - 0.45);
  if (ratio < 0.6) {
    ratio = 0.6;
    card = Math.max(80, right / 1.05);
  }
  const stride = card * ratio;
  // 多留一张，它在两端的渐隐里露出，滑动时不会突然出现。
  const reachWithin = (limit: number) => Math.max(1, Math.floor((limit - card * 0.45) / stride)) + 1;
  return {
    stride,
    leftReach: reachWithin(right + createSpace),
    rightReach: reachWithin(right),
    style: { "--cardWidth": `${card}px`, "--cardStride": `${stride}px`, "--rowMargin": `${margin}px`, "--createSpace": `${createSpace}px` },
  };
});

const lastIndex = computed(() => Math.max(0, props.projects.length - 1));
const clamp = (value: number) => Math.max(0, Math.min(lastIndex.value, value));

// 卡片以当前位置为基准排成一行：只改 transform 与 opacity；层级只用 0 / 1 / 2（正中、相邻、其余）。
let position = 0;
function place(value: number) {
  position = value;
  active.value = Math.round(value);
  for (const slide of carousel.value?.querySelectorAll<HTMLElement>(".slide") ?? []) {
    const offset = Number(slide.dataset.index) - value;
    const distance = Math.abs(offset);
    slide.style.setProperty("--offset", offset.toFixed(3));
    slide.style.setProperty("--near", Math.min(distance, 1).toFixed(3));
    slide.style.zIndex = distance < 0.5 ? "2" : distance < 1.5 ? "1" : "0";
  }
}
const follow = createEasedFollow({ read: () => position, apply: place, settle: 0.002 });

const resizeObserver = new ResizeObserver(([entry]) => { rowWidth.value = entry?.contentRect.width ?? 0; });
onMounted(() => {
  if (carousel.value) resizeObserver.observe(carousel.value);
  place(0);
});
onBeforeUnmount(() => {
  resizeObserver.disconnect();
  follow.stop();
});
// 项目增删后新卡片还没有位置变量，按当前位置重排一次。
watch(() => props.projects.length, () => {
  follow.stop();
  place(clamp(position));
}, { flush: "post" });

// 鼠标在这一行上左右移动即滑动：指针在两端留白处对应首尾两张，中间按比例换算，与 Coda 卡牌栏一致。
const pointerMargin = 0.12;
let drag: { x: number; from: number } | undefined;
let dragged = false;
let touching = false;

function press(event: PointerEvent) {
  touching = event.pointerType !== "mouse";
  dragged = false;
  if (touching) drag = { x: event.clientX, from: position };
}

function handlePointer(event: PointerEvent) {
  if (props.disabled || !lastIndex.value) return;
  if (event.pointerType === "mouse") {
    const rect = event.currentTarget instanceof HTMLElement ? event.currentTarget.getBoundingClientRect() : undefined;
    if (!rect?.width) return;
    const inset = rect.width * pointerMargin;
    follow.to(Math.min(1, Math.max(0, (event.clientX - rect.left - inset) / (rect.width - inset * 2))) * lastIndex.value);
    return;
  }
  if (!drag) return;
  const moved = event.clientX - drag.x;
  if (Math.abs(moved) > 6) dragged = true;
  if (dragged) follow.to(clamp(drag.from - moved / layout.value.stride));
}

// 触屏手指横滑后停到最近的一张。
function release() {
  if (drag && dragged) follow.to(clamp(Math.round(follow.target)));
  drag = undefined;
}

// 鼠标点哪张开哪张；触屏先把点到的卡片滑到正中，再点才打开；横滑结束时的点击不算。
function openCard(index: number, project: WorkbenchProject) {
  if (dragged) return;
  if (touching && index !== active.value) return follow.to(index);
  emit("open", project);
}

// 左右方向键切换居中卡片，焦点跟随新的居中卡片。
function handleKeydown(event: KeyboardEvent) {
  if (props.disabled) return;
  const next = { ArrowLeft: active.value - 1, ArrowRight: active.value + 1, Home: 0, End: lastIndex.value }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  const target = clamp(next);
  follow.to(target);
  active.value = target;
  void nextTick(() => carousel.value?.querySelector<HTMLElement>(`.slide[data-index="${target}"] .cardFace`)?.focus({ preventScroll: true }));
}

// 滚轮与触控板在这一行上连续滑动。
function handleWheel(event: WheelEvent) {
  if (props.disabled || event.ctrlKey || !lastIndex.value) return;
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rowWidth.value || 800 : 1;
  const delta = (Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY) * unit;
  event.preventDefault();
  follow.to(clamp(follow.target + delta / layout.value.stride));
}
</script>

<style lang="scss" scoped>
.projectCarousel {
  --cardWidth: clamp(220px, 24cqw, 300px);
  --cardStride: calc(var(--cardWidth) * 0.92);
  --rowMargin: 24px;
  --createSpace: 52px;
  // 上下留出卡片上浮和阴影的位置，两端的渐隐不会把它们裁掉。
  --trackPad: var(--uiSpace32);
  position: relative;
  isolation: isolate;
  width: 100%;
  touch-action: pan-y;

  .track {
    position: relative;
    width: 100%;
    height: calc(var(--cardWidth) * 0.75 + 56px + var(--trackPad) * 2);
    mask-image: linear-gradient(to right, transparent, #000 var(--rowMargin), #000 calc(100% - var(--rowMargin) - var(--createSpace)), transparent calc(100% - var(--createSpace)));
  }

  // 非居中卡片略小、略淡，距离由 place() 写入，滑动时连续变化。
  .slide {
    position: absolute;
    top: var(--trackPad);
    left: 50%;
    width: var(--cardWidth);
    opacity: calc(1 - var(--near, 0) * 0.25);
    transform: translateX(calc(-50% + var(--offset, 0) * var(--cardStride))) scale(calc(1 - var(--near, 0) * 0.1));

    @media (hover: none), (any-pointer: coarse) {
      &:not(.active) :deep(.cardActions) { display: none; }
    }
  }

  .createButton {
    position: absolute;
    top: 50%;
    right: var(--rowMargin);
    z-index: 2;
    margin-top: -22px;

    .isLoading { animation: createSpin 1.5s linear infinite; }
  }

  @media (prefers-reduced-motion: reduce) {
    .createButton .isLoading { animation: none; }
  }
}

@keyframes createSpin {
  to { transform: rotate(360deg); }
}
</style>

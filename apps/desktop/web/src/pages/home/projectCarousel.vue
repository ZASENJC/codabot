<template>
  <section ref="carousel" class="projectCarousel" :style="layout.style" aria-roledescription="carousel" aria-label="最近项目" @keydown="handleKeydown" @wheel="handleWheel">
    <div class="track">
      <div
        v-for="(project, index) in projects"
        v-show="index - active >= -layout.leftReach && index - active <= layout.rightReach"
        :key="project.directory"
        class="slide"
        :class="{ active: index === active }"
        :style="{ '--offset': index - active, '--distance': Math.abs(index - active) }"
        role="group"
        aria-roledescription="slide"
        :aria-label="`${index + 1} / ${projects.length}`">
        <button
          class="projectCard"
          type="button"
          :disabled="disabled"
          :tabindex="index === active ? 0 : -1"
          :aria-label="index === active ? `打开项目 ${project.name}` : `查看项目 ${project.name}`"
          :title="project.directory"
          @click="index === active ? emit('open', project) : (active = index)"
          @pointermove="tilt"
          @pointerleave="resetTilt"
          @contextmenu.prevent.stop="emit('menu', $event, project)">
          <projectCover :directory="project.directory" />
          <span class="projectInfo">
            <span class="projectName">{{ project.name }}</span>
            <span class="projectTime">最近打开 {{ new Date(project.lastOpenedAt).toLocaleString(locale, { hour12: false }) }}</span>
          </span>
        </button>
        <div v-if="index === active" class="cardActions">
          <button class="cardAction" type="button" :disabled="disabled" :aria-label="`重命名项目 ${project.name}`" title="重命名" @click="emit('rename', project)">
            <icon-edit :size="16" aria-hidden="true" />
          </button>
          <button class="cardAction danger" type="button" :disabled="disabled" :aria-label="`移除项目 ${project.name}`" title="从列表移除，不删除文件" @click="emit('remove', project)">
            <icon-trash :size="16" aria-hidden="true" />
          </button>
        </div>
      </div>
    </div>
    <button class="createButton" :class="{ alone: !projects.length }" type="button" :disabled="disabled" :aria-busy="busy" aria-label="新建项目" title="选择空文件夹新建，或打开已有项目" @click="emit('create')">
      <icon-loader-2 v-if="busy" class="isLoading" :size="22" aria-hidden="true" />
      <icon-plus v-else :size="22" aria-hidden="true" />
    </button>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { locale } from "@coda/i18n/vue";
import { IconEdit, IconTrash } from "@tabler/icons-vue";
import type { Project } from "@/stores/workspace";
import projectCover from "./projectCover.vue";

const props = defineProps<{ projects: Project[]; disabled?: boolean; busy?: boolean }>();
const emit = defineEmits<{ open: [project: Project]; create: []; rename: [project: Project]; remove: [project: Project]; menu: [event: MouseEvent, project: Project] }>();
const carousel = ref<HTMLElement>();
const active = ref(0);
const rowWidth = ref(0);
// 「+」按钮 44px 加 8px 间距，只占行右侧，不计入卡片格位。
const createSpace = 52;

// ACT: 留白 5%（≥12px）；右侧邻卡放不下时先把步距从 0.92 压到 0.6 倍卡宽，再缩卡，保证至少两张可见。
const layout = computed(() => {
  const width = rowWidth.value;
  if (!width) return { leftReach: 1, rightReach: 1, style: undefined };
  const margin = Math.max(12, width * 0.05);
  const right = width / 2 - margin - createSpace;
  let card = Math.min(300, Math.max(220, width * 0.24));
  let ratio = Math.min(0.92, right / card - 0.45);
  if (ratio < 0.6) {
    ratio = 0.6;
    card = Math.max(80, right / 1.05);
  }
  const stride = card * ratio;
  const reachWithin = (limit: number) => Math.max(1, Math.floor((limit - card * 0.45) / stride));
  return {
    leftReach: reachWithin(right + createSpace),
    rightReach: reachWithin(right),
    style: { "--cardWidth": `${card}px`, "--cardStride": `${stride}px`, "--rowMargin": `${margin}px` },
  };
});

const resizeObserver = new ResizeObserver(([entry]) => { rowWidth.value = entry?.contentRect.width ?? 0; });
onMounted(() => { if (carousel.value) resizeObserver.observe(carousel.value); });
onBeforeUnmount(() => resizeObserver.disconnect());

watch(() => props.projects.length, length => { if (active.value >= length) active.value = Math.max(0, length - 1); });

function move(step: number) {
  active.value = Math.max(0, Math.min(props.projects.length - 1, active.value + step));
}

// 鼠标悬停时卡片朝指针方向倾斜，高光跟随指针；只写 CSS 变量，不触发组件重渲染。
const maxTilt = 8;
function tilt(event: PointerEvent) {
  if (event.pointerType !== "mouse" || props.disabled) return;
  const card = event.currentTarget as HTMLElement;
  const rect = card.getBoundingClientRect();
  const x = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
  const y = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
  card.classList.add("tilting");
  card.style.setProperty("--tiltX", `${(0.5 - y) * maxTilt * 2}deg`);
  card.style.setProperty("--tiltY", `${(x - 0.5) * maxTilt * 2}deg`);
  card.style.setProperty("--glareX", `${x * 100}%`);
  card.style.setProperty("--glareY", `${y * 100}%`);
}

function resetTilt(event: PointerEvent) {
  const card = event.currentTarget as HTMLElement;
  card.classList.remove("tilting");
  for (const name of ["--tiltX", "--tiltY"]) card.style.removeProperty(name);
}

// 左右方向键切换居中卡片，焦点跟随新的居中卡片。
function handleKeydown(event: KeyboardEvent) {
  if (props.disabled) return;
  const next = { ArrowLeft: active.value - 1, ArrowRight: active.value + 1, Home: 0, End: props.projects.length - 1 }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  move(next - active.value);
  void nextTick(() => carousel.value?.querySelector<HTMLElement>(".slide.active .projectCard")?.focus());
}

// 同一手势翻页后忽略衰减的惯性、过小余量和 300ms 内的事件，避免一次滑动跳过多个项目。
const wheelStep = 60;
let wheelTotal = 0;
let lastWheelAt = -Infinity;
let lastWheelSize = 0;
let lastMoveAt = -Infinity;
let gestureMoved = false;
function handleWheel(event: WheelEvent) {
  if (props.disabled || event.ctrlKey || props.projects.length < 2) return;
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rowWidth.value || 800 : 1;
  const delta = (Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY) * unit;
  const step = Math.sign(delta);
  const target = active.value + step;
  if (!step || target < 0 || target >= props.projects.length) return;
  event.preventDefault();
  const size = Math.abs(delta);
  if (event.timeStamp - lastWheelAt > 160) {
    gestureMoved = false;
    wheelTotal = 0;
  }
  const decaying = size < lastWheelSize;
  lastWheelAt = event.timeStamp;
  lastWheelSize = size;
  if (gestureMoved && (decaying || size < wheelStep / 4 || event.timeStamp - lastMoveAt < 300)) return;
  if (Math.sign(wheelTotal) !== step) wheelTotal = 0;
  wheelTotal += delta;
  if (Math.abs(wheelTotal) < wheelStep) return;
  wheelTotal = 0;
  gestureMoved = true;
  lastMoveAt = event.timeStamp;
  move(step);
}
</script>

<style lang="scss" scoped>
.projectCarousel {
  --cardWidth: clamp(220px, 24vw, 300px);
  --cardStride: calc(var(--cardWidth) * 0.92);
  --rowMargin: 24px;
  position: relative;
  width: 100%;

  .track {
    position: relative;
    width: 100%;
    height: calc(var(--cardWidth) * 0.75 + 64px);
  }

  // 卡片以居中项为基准排成一行、轻微重叠；非居中卡片略小、略淡。
  // 不用 filter：WebKit 会把带 filter 的元素栅格成方形图层，圆角卡片的阴影在边角露出方形底板。
  .slide {
    position: absolute;
    top: 0;
    left: 50%;
    z-index: calc(10 - var(--distance));
    width: var(--cardWidth);
    perspective: 900px;
    opacity: calc(1 - min(var(--distance), 1) * 0.25);
    transform: translateX(calc(-50% + var(--offset) * var(--cardStride))) scale(calc(1 - min(var(--distance), 1) * 0.1));
    transition:
      transform var(--uiDurationSlow) var(--uiEaseStandard),
      opacity var(--uiDurationSlow) var(--uiEaseStandard);

    .projectCard {
      position: relative;
      display: flex;
      flex-direction: column;
      width: 100%;
      padding: 0;
      overflow: hidden;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowNode);
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: start;
      cursor: pointer;
      transform: rotateX(var(--tiltX, 0deg)) rotateY(var(--tiltY, 0deg));
      transition: transform var(--uiDurationSlow) var(--uiEaseStandard), box-shadow var(--uiDurationSlow) var(--uiEaseStandard);

      // 跟随指针的柔和高光，叠在封面与文字之上，不拦截点击。
      &::after {
        content: "";
        position: absolute;
        inset: 0;
        z-index: 1;
        border-radius: inherit;
        background: radial-gradient(circle at var(--glareX, 50%) var(--glareY, 0%), rgb(255 255 255 / 32%), rgb(255 255 255 / 0%) 60%);
        opacity: 0;
        pointer-events: none;
        transition: opacity var(--uiDurationSlow) var(--uiEaseStandard);
      }

      &.tilting {
        box-shadow: var(--uiShadowFloat);
        transition: transform 90ms linear, box-shadow var(--uiDurationFast) var(--uiEaseStandard);

        &::after { opacity: 1; transition-duration: var(--uiDurationFast); }
      }

      .projectInfo {
        display: flex;
        flex-direction: column;
        justify-content: center;
        gap: 4px;
        height: 64px;
        padding: 0 14px;
        box-sizing: border-box;

        .projectName { overflow: hidden; font-size: 14px; font-weight: 600; line-height: 20px; text-overflow: ellipsis; white-space: nowrap; }
        .projectTime { color: var(--uiTextSecondary); font-size: 12px; line-height: 16px; }
      }

      &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 3px; }
      &:disabled { cursor: wait; opacity: 0.6; }
    }

    &.active .projectCard { box-shadow: var(--uiShadowFloat); }

    // 居中卡片右上角的操作按钮：重命名、从列表移除；与卡片按钮同级，避免嵌套按钮。
    .cardActions {
      position: absolute;
      top: 10px;
      right: 10px;
      display: flex;
      gap: 6px;

      .cardAction {
        display: grid;
        place-items: center;
        width: 30px;
        height: 30px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiMaterialGlass);
        backdrop-filter: blur(8px);
        box-shadow: var(--uiShadowNode);
        color: var(--uiTextSecondary);
        cursor: pointer;
        transition: color var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) { color: var(--uiTextPrimary); background: var(--uiBgElevated); }
        &.danger:hover:not(:disabled) { color: var(--uiDangerIcon); }
        &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
        &:disabled { cursor: wait; opacity: 0.6; }
      }
    }
  }

  // 独立的小号图标按钮，位于行右侧留白内；没有项目时居中。
  .createButton {
    position: absolute;
    top: 50%;
    right: var(--rowMargin);
    z-index: 20;
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    cursor: pointer;
    transform: translateY(-50%);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &.alone { right: 50%; transform: translate(50%, -50%); }
    &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
    &:disabled { cursor: wait; opacity: 0.6; }

    .isLoading { animation: createSpin 1.5s linear infinite; }
  }

  @media (prefers-reduced-motion: reduce) {
    .slide, .createButton, .cardAction { transition: none; }
    .slide .projectCard { transform: none; transition: none; }
    .createButton .isLoading { animation: none; }
  }
}
@keyframes createSpin {
  to { transform: rotate(360deg); }
}
</style>

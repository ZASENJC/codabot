<template>
  <section class="projectGrid" aria-label="全部项目">
    <div class="gridScroll">
      <div ref="columnsElement" class="gridColumns">
        <ul v-for="(column, columnIndex) in columns" :key="columnIndex" class="gridColumn">
          <li v-for="item in column" :key="item.project.directory" class="gridItem" :style="{ '--index': item.index }">
            <projectCard
              :project="item.project"
              :disabled="disabled"
              :style="{ '--coverAspect': `1 / ${item.ratio}` }"
              @open="emit('open', item.project)"
              @rename="emit('rename', item.project)"
              @remove="emit('remove', item.project)"
              @menu="emit('menu', $event, item.project)" />
          </li>
        </ul>
      </div>
    </div>
    <button class="createButton floatButton" type="button" :disabled="disabled" :aria-busy="busy" aria-label="新建项目" title="选择空文件夹新建，或打开已有项目" @click="emit('create')">
      <component :is="spinnerIcon" v-if="busy" class="isLoading" :size="20" />
      <icon-plus v-else :size="20" aria-hidden="true" />
    </button>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useHost, type WorkbenchProject } from "../host";
import projectCard from "./projectCard.vue";

const { components: { spinnerIcon } } = useHost();

const props = defineProps<{ projects: WorkbenchProject[]; disabled?: boolean; busy?: boolean }>();
const emit = defineEmits<{ open: [project: WorkbenchProject]; create: []; rename: [project: WorkbenchProject]; remove: [project: WorkbenchProject]; menu: [event: MouseEvent, project: WorkbenchProject] }>();

const minCardWidth = 180;
const columnGap = 16;
const maxColumns = 6;
const columnsElement = ref<HTMLElement>();
const columnCount = ref(4);
const resizeObserver = new ResizeObserver(([entry]) => {
  const width = entry?.contentRect.width ?? 0;
  columnCount.value = Math.min(maxColumns, Math.max(1, Math.floor((width + columnGap) / (minCardWidth + columnGap))));
});
onMounted(() => { if (columnsElement.value) resizeObserver.observe(columnsElement.value); });
onBeforeUnmount(() => resizeObserver.disconnect());

// ACT: 封面高宽比按目录名固定取一档，不随图片变化，图片加载时版面不跳；封面超出部分裁切。需要按图片比例时再改为读取图片尺寸。
const coverRatios = [1.1, 1.3, 1.5];
function coverRatio(directory: string) {
  let hash = 0;
  for (const char of directory) hash = (hash * 31 + char.codePointAt(0)!) >>> 0;
  return coverRatios[hash % coverRatios.length]!;
}

// 瀑布流：按最近打开的顺序，每张放进当前最矮的一列。
const columns = computed(() => {
  const count = columnCount.value;
  const result = Array.from({ length: count }, () => [] as { project: WorkbenchProject; ratio: number; index: number }[]);
  const heights = new Array<number>(count).fill(0);
  props.projects.forEach((project, index) => {
    const ratio = coverRatio(project.directory);
    const shortest = heights.indexOf(Math.min(...heights));
    result[shortest]!.push({ project, ratio, index });
    heights[shortest]! += ratio;
  });
  return result;
});
</script>

<style lang="scss" scoped>
.projectGrid {
  // 左右让开两侧 44 的悬浮按钮与各 16 的留白；上下留白不小于渐隐区，第一行和最后一行静止时完整可见。
  --sideSpace: 76px;
  --fadeSize: var(--uiSpace48);
  position: absolute;
  inset: 0;

  .gridScroll {
    display: flex;
    justify-content: center;
    box-sizing: border-box;
    height: 100%;
    padding: calc(var(--windowInsetTop) + var(--uiSpace64)) var(--sideSpace) calc(var(--uiSpace64) + var(--uiSpace32) + env(safe-area-inset-bottom)) max(var(--sideSpace), var(--modeSwitchRailOffset, 0px));
    overflow: hidden auto;
    overscroll-behavior: contain;
    scrollbar-width: none;
    -webkit-mask-image: linear-gradient(to bottom, transparent, #000 calc(var(--windowInsetTop) + var(--fadeSize)), #000 calc(100% - var(--fadeSize) - var(--uiSpace32)), transparent calc(100% - var(--uiSpace8)));
    mask-image: linear-gradient(to bottom, transparent, #000 calc(var(--windowInsetTop) + var(--fadeSize)), #000 calc(100% - var(--fadeSize) - var(--uiSpace32)), transparent calc(100% - var(--uiSpace8)));

    &::-webkit-scrollbar { display: none; }
  }

  .gridColumns {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace16);
    width: min(100%, 1200px);
    height: max-content;
  }

  .gridColumn {
    display: flex;
    flex: 1 1 0;
    flex-direction: column;
    gap: var(--uiSpace16);
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  // 主体错峰淡入，最多错峰 10 项（规范 §9.3）；排列切换是整体出现，不用弹簧。
  .gridItem {
    animation: gridItemIn var(--uiDurationSlow) var(--uiEaseOutExpo) backwards;
    animation-delay: calc(min(var(--index), 10) * 40ms);
  }

  // 与两侧悬浮按钮在同一行。
  .createButton {
    position: fixed;
    bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
    left: calc(50% - 22px);
    z-index: 2;

    .isLoading { animation: gridSpin 1.5s linear infinite; }
  }

  // 不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）。
  @media (max-width: 640px) {
    :where(:root:not(.moduleSplit)) & { --sideSpace: var(--uiSpace12); }
  }
  @container codaPane (max-width: 640px) {
    --sideSpace: var(--uiSpace12);
  }

  @media (prefers-reduced-motion: reduce) {
    .gridItem, .createButton .isLoading { animation: none; }
  }
}

@keyframes gridItemIn {
  from { opacity: 0; transform: translateY(12px); }
}

@keyframes gridSpin {
  to { transform: rotate(360deg); }
}
</style>

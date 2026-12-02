<template>
  <article class="projectCard">
    <button
      class="cardFace"
      type="button"
      :disabled="disabled"
      :tabindex="tabbable === false ? -1 : 0"
      :aria-label="`打开项目 ${project.name}`"
      :title="project.directory"
      @click="emit('open')"
      @contextmenu.prevent.stop="emit('menu', $event)">
      <projectCover :directory="project.directory" />
      <span class="cardInfo">
        <span class="cardName">{{ project.name }}</span>
        <span class="cardTime">最近打开 {{ new Date(project.lastOpenedAt).toLocaleString(locale, { hour12: false }) }}</span>
      </span>
    </button>
    <!-- 幻灯片跟随指针滑动；指针移到操作按钮上时不再滑动，按钮才点得到。 -->
    <div class="cardActions" @pointermove.stop>
      <button class="cardAction" type="button" :disabled="disabled" :tabindex="tabbable === false ? -1 : 0" :aria-label="`重命名项目 ${project.name}`" title="重命名" @click="emit('rename')">
        <icon-edit :size="16" aria-hidden="true" />
      </button>
      <button class="cardAction danger" type="button" :disabled="disabled" :tabindex="tabbable === false ? -1 : 0" :aria-label="`移除项目 ${project.name}`" title="从列表移除，不删除文件" @click="emit('remove')">
        <icon-trash :size="16" aria-hidden="true" />
      </button>
    </div>
  </article>
</template>

<script setup lang="ts">
import { locale } from "@coda/i18n/vue";
import { IconEdit, IconTrash } from "@tabler/icons-vue";
import type { WorkbenchProject } from "../host";
import projectCover from "./projectCover.vue";

// 幻灯片与排列共用的竖向项目卡片；封面比例由父级经 --coverAspect 决定。
defineProps<{ project: WorkbenchProject; disabled?: boolean; tabbable?: boolean }>();
const emit = defineEmits<{ open: []; rename: []; remove: []; menu: [event: MouseEvent] }>();
</script>

<style scoped lang="scss">
.projectCard {
  position: relative;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);

  // 卡片是可拿起的实体：悬停上浮时在下方补上等高的感应区，指针停在底边也不会来回抖动。
  &:hover {
    transform: translateY(-6px);

    &::after {
      content: "";
      position: absolute;
      inset: 100% 0 -6px;
    }
  }

  .cardFace {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    width: 100%;
    padding: var(--uiSpace4) var(--uiSpace4) var(--uiSpace12);
    border: 0;
    border-radius: inherit;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: start;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:active:not(:disabled) { transform: scale(0.97); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .cardInfo {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
    padding: 0 var(--uiSpace8);
  }

  .cardName {
    overflow: hidden;
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    line-height: var(--uiLineTitleSm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cardTime {
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    font-variant-numeric: tabular-nums;
    line-height: var(--uiLineLabel);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cardActions {
    position: absolute;
    top: var(--uiSpace12);
    inset-inline-end: var(--uiSpace12);
    display: flex;
    gap: var(--uiSpace4);
    opacity: 0;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
  }

  &:hover .cardActions, &:focus-within .cardActions { opacity: 1; }

  .cardAction {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    @media (prefers-reduced-transparency: reduce) {
      background: var(--uiBgElevated);
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
    }

    &:hover:not(:disabled) { background: var(--uiBgElevated); color: var(--uiTextPrimary); }
    &.danger { color: var(--uiDangerIcon); }
    &.danger:hover:not(:disabled) { background: var(--uiDangerTint); color: var(--uiDangerText); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  @media (hover: none), (any-pointer: coarse) {
    &:hover { transform: none; }
    .cardActions { opacity: 1; }
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}
</style>

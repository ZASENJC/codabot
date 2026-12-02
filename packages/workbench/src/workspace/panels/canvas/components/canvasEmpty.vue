<template>
  <div class="canvasEmpty">
    <div class="emptyHint">
      <icon-click :size="24" aria-hidden="true" />
      <span>双击工作台 自由生成节点</span>
    </div>
    <div class="emptyActions">
      <button
        v-for="item in actions"
        :key="item.type"
        class="emptyAction"
        type="button"
        :disabled="!availableNodes.some(node => node.type === item.type)"
        @pointerdown.stop
        @dblclick.stop
        @click.stop="emit('create', item.type)">
        <span class="actionIcon"><component :is="getNodeIcon(item.type) ?? IconBox" :size="22" aria-hidden="true" /></span>
        <span>{{ item.label }}</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { IconBox, IconClick } from "@tabler/icons-vue";
import { getNodeIcon } from "../loadNodeComponent";

defineProps<{ availableNodes: { type: string }[] }>();
const emit = defineEmits<{ create: [type: string] }>();
const actions = [
  { type: "remote-imageGenerationNode", label: "图片生成" },
  { type: "remote-videoGenerationNode", label: "视频生成" },
  { type: "remote-audioGenerationNode", label: "音频生成" },
];
</script>

<style scoped lang="scss">
.canvasEmpty {
  position: absolute;
  inset: 0;
  z-index: 4;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 32px;
  padding: var(--uiSpace24) max(var(--uiSpace24), var(--modeSwitchRailOffset, 0px));
  pointer-events: none;
  user-select: none;

  .emptyHint {
    display: flex;
    align-items: center;
    gap: 12px;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    font-weight: 500;
  }

  .emptyActions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--uiSpace12);
    max-width: 100%;

    .emptyAction {
      display: flex;
      align-items: center;
      gap: 16px;
      width: 200px;
      max-width: 100%;
      min-height: 56px;
      padding: 6px 8px;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBody);
      font-weight: 600;
      text-align: left;
      cursor: pointer;
      pointer-events: auto;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
      }

      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }

      .actionIcon {
        display: flex;
        align-items: center;
        justify-content: center;
        flex: 0 0 40px;
        height: 40px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
      }
    }
  }
}
</style>

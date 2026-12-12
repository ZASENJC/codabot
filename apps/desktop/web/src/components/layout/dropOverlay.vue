<template>
  <div v-if="moduleDrag" class="dropOverlay" aria-hidden="true">
    <div v-if="moduleDrag.drop.kind === 'pane'" class="dropPreview" :style="rectStyle(moduleDrag.drop.preview)" />
    <div class="dragGhost" :style="{ left: `${moduleDrag.x}px`, top: `${moduleDrag.y}px` }">
      <moduleMark :module="moduleDrag.module" :size="18" />
      <span>{{ ghostLabel }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { modeLabel } from "@/lib/modeRoute";
import { moduleDrag } from "@/lib/moduleDrag";
import type { PaneRect } from "@/lib/moduleLayout";
import moduleMark from "./moduleMark.vue";

// 拖动模块时的跟手胶囊与落点预览（docs/moduleSplitDesign.md §2.1、§2.2、MS-D12）：
// 预览是品牌淡蓝半透明面，无描边、无阴影；胶囊用导航轨同款玻璃材质。不接收指针，只跟随。
const ghostLabel = computed(() => {
  const state = moduleDrag.value;
  if (!state) return "";
  const label = modeLabel(state.module);
  if (state.drop.kind === "window") return `在新窗口打开 ${label}`;
  if (state.drop.kind === "none") return label;
  const zone = state.drop.zone;
  if (zone === "center") return `${label} 替换此分区`;
  return `${label} 放到${zone === "left" ? "左侧" : zone === "right" ? "右侧" : zone === "top" ? "上方" : "下方"}`;
});

function rectStyle(rect: PaneRect) {
  return { left: `${rect.left}px`, top: `${rect.top}px`, width: `${rect.width}px`, height: `${rect.height}px` };
}
</script>

<style scoped lang="scss">
.dropOverlay {
  position: fixed;
  inset: 0;
  z-index: var(--uiZDrag);
  pointer-events: none;
}

.dropPreview {
  position: fixed;
  border-radius: var(--uiRadiusControl);
  background: var(--uiBrandTint);
  transition: left var(--uiDurationFast) var(--uiEaseStandard), top var(--uiDurationFast) var(--uiEaseStandard),
    width var(--uiDurationFast) var(--uiEaseStandard), height var(--uiDurationFast) var(--uiEaseStandard);
}

.dragGhost {
  position: fixed;
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  height: var(--uiControlMd);
  padding: 0 var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontBody);
  white-space: nowrap;
  transform: translate(12px, 12px);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    background: var(--uiBgElevated);
  }
}

@media (prefers-reduced-motion: reduce) {
  .dropPreview {
    transition: none;
  }
}
</style>

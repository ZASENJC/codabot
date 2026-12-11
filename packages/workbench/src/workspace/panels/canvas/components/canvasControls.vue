<template>
  <mini-map
    v-if="showMap"
    class="canvasMiniMap"
    position="bottom-right"
    :width="160"
    :height="112"
    :pannable="true"
    :zoomable="true"
    :nodeBorderRadius="2"
    :nodeColor="getMiniMapNodeColor"
    nodeStrokeColor="transparent"
    :nodeStrokeWidth="0"
    maskColor="color-mix(in oklch, var(--uiBgCanvas) 60%, transparent)" />
  <panel class="canvasControlsPanel" :class="{ collapsedMode: collapsible }" position="bottom-left">
    <transition name="controlsFold" @after-leave="onCapsulesHidden">
      <div v-show="!collapsible || toolsExpanded" class="canvasControlsCapsules" :class="{ floatingCapsules: floatingUp, foldingInPlace: collapsible && !floatingUp }">
        <el-card class="canvasControlsCard" shadow="never" :bodyStyle="{ padding: '4px' }">
          <div class="canvasControls">
            <!-- trigger 用 contextmenu 是为了让整理按钮只由 arrangeNodes 控制显隐，同时仍保留点击外部自动关闭 -->
            <el-tooltip :showArrow="false" content="整理工作台" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]" :disabled="undoPopoverVisible">
              <span class="toolTrigger">
                <el-popover trigger="contextmenu" placement="top-start" :width="180" v-model:visible="undoPopoverVisible">
                  <template #reference>
                    <el-button class="toolButton" text :disabled="!canArrange" aria-label="整理工作台" @click="arrangeNodes">
                      <icon-sitemap :size="18" />
                    </el-button>
                  </template>
                  <div class="zoomMenu">
                    <el-button class="zoomAction" style="width: 100%" text @click="undoArrange">撤销整理</el-button>
                  </div>
                </el-popover>
              </span>
            </el-tooltip>
            <el-tooltip :showArrow="false" :content="showMap ? '隐藏地图' : '显示地图'" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button
                class="toolButton"
                :class="{ activeTool: showMap }"
                text
                :aria-pressed="showMap"
                aria-label="显示或隐藏地图"
                @click="showMap = !showMap">
                <icon-map :size="18" />
              </el-button>
            </el-tooltip>
            <el-tooltip :showArrow="false" :content="snapEnabled ? '关闭网格吸附' : '开启网格吸附'" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button
                class="toolButton"
                :class="{ activeTool: snapEnabled }"
                text
                :aria-pressed="snapEnabled"
                aria-label="网格吸附"
                @click="snapEnabled = !snapEnabled">
                <icon-magnet :size="18" />
              </el-button>
            </el-tooltip>
            <el-tooltip :showArrow="false" :content="showEdges ? '隐藏连线' : '显示连线'" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button
                class="toolButton"
                :class="{ activeTool: showEdges }"
                text
                :aria-pressed="showEdges"
                aria-label="显示或隐藏连线"
                @click="showEdges = !showEdges">
                <icon-arrow-guide :size="18" />
              </el-button>
            </el-tooltip>
            <el-tooltip :showArrow="false" content="适应视图" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button class="toolButton" text aria-label="适应视图" @click="fitView()">
                <icon-focus-centered :size="18" />
              </el-button>
            </el-tooltip>
          </div>
        </el-card>
        <el-card class="canvasControlsCard zoomCapsule" shadow="never" :bodyStyle="{ padding: '4px' }">
          <div class="canvasControls">
            <el-tooltip :showArrow="false" content="缩小" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button class="toolButton" text aria-label="缩小" @click="zoomOut()">
                <icon-minus :size="16" />
              </el-button>
            </el-tooltip>
            <el-tooltip
              :showArrow="false"
              content="缩放菜单（滚轮调整缩放）"
              placement="top"
              :hideAfter="0"
              :enterable="false"
              :triggerKeys="[]"
              :disabled="zoomMenuVisible">
              <span class="toolTrigger">
                <el-popover v-model:visible="zoomMenuVisible" trigger="click" placement="top" :width="216">
                  <template #reference>
                    <el-button
                      class="toolButton zoomPercentButton"
                      :class="{ activeTool: zoomMenuVisible }"
                      text
                      aria-label="缩放菜单"
                      @wheel.stop.prevent="$event.deltaY && applyZoom(Math.min(800, Math.max(20, zoomPercent - Math.sign($event.deltaY))))">
                      {{ zoomPercent }}%
                    </el-button>
                  </template>
                  <div class="zoomMenu">
                    <el-input-number
                      class="zoomInput"
                      :modelValue="zoomPercent"
                      :min="20"
                      :max="800"
                      :controls="false"
                      aria-label="缩放百分比"
                      @change="applyZoom">
                      <template #suffix>%</template>
                    </el-input-number>
                    <el-button class="zoomAction" text @click="zoomIn()">放大</el-button>
                    <el-button class="zoomAction" text @click="zoomOut()">缩小</el-button>
                    <el-button class="zoomAction" text @click="fitView()">适合屏幕</el-button>
                  </div>
                </el-popover>
              </span>
            </el-tooltip>
            <el-tooltip :showArrow="false" content="放大" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button class="toolButton" text aria-label="放大" @click="zoomIn()">
                <icon-plus :size="16" />
              </el-button>
            </el-tooltip>
          </div>
        </el-card>
      </div>
    </transition>
    <!-- 窄画布原位折叠成一颗圆钮，点击在原位上方缩放弹出工具胶囊；宽画布常显。 -->
    <el-tooltip v-if="collapsible" :showArrow="false" content="工作台工具" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]" :disabled="toolsExpanded">
      <button
        type="button"
        class="toolsToggle floatButton"
        :class="{ activeToggle: toolsExpanded }"
        :aria-expanded="toolsExpanded"
        :aria-label="toolsExpanded ? '收起工作台工具' : '展开工作台工具'"
        @click="toolsExpanded = !toolsExpanded">
        <icon-x v-if="toolsExpanded" :size="18" aria-hidden="true" />
        <icon-adjustments-horizontal v-else :size="18" aria-hidden="true" />
      </button>
    </el-tooltip>
  </panel>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Panel, useVueFlow, type GraphNode, type XYPosition } from "@vue-flow/core";
import { MiniMap } from "@vue-flow/minimap";
import { IconAdjustmentsHorizontal, IconArrowGuide, IconFocusCentered, IconMagnet, IconMap, IconMinus, IconPlus, IconSitemap, IconX } from "@tabler/icons-vue";
import { ElMessage } from "element-plus";
import { arrangeCanvas } from "../arrangeCanvas";
import { useHost } from "../../../../host";

const props = defineProps<{
  canvasId: string;
  directory: string | undefined;
  batchHistory: (action: () => Promise<void>) => Promise<void>;
}>();
const snapEnabled = defineModel<boolean>("snapEnabled", { required: true });
const showEdges = defineModel<boolean>("showEdges", { required: true });
const showMap = ref(false);
const zoomMenuVisible = ref(false);
const flow = useVueFlow();
const { viewport, dimensions, zoomTo, zoomIn, zoomOut, fitView, getNodes, updateNode } = flow;
// 画布实际宽度（含窗口缩窄或右侧停靠 Agent 挤压）≤940px 时，不往上挤，直接在原位折叠成一颗圆钮（兼容独立应用 68px 左边距不与居中底部胶囊碰撞）。
// 画布尚未测出尺寸时按可用区域（分屏时是所在分区）估计。
const { pane } = useHost();
const collapsible = computed(() => (dimensions.value.width || (pane?.size().width ?? window.innerWidth)) <= 940);
const toolsExpanded = ref(false);
const floatingUp = ref(false);
function onCapsulesHidden() {
  if (!toolsExpanded.value) floatingUp.value = false;
}
watch(collapsible, value => {
  if (!value) {
    toolsExpanded.value = false;
    floatingUp.value = false;
  }
});
function onOutsidePointerDown(event: PointerEvent) {
  const target = event.target instanceof Element ? event.target : null;
  if (target?.closest(".canvasControlsPanel, .el-popper")) return;
  toolsExpanded.value = false;
}
function onEscapeKey(event: KeyboardEvent) {
  if (event.key === "Escape") toolsExpanded.value = false;
}
watch(toolsExpanded, expanded => {
  if (expanded) {
    floatingUp.value = true;
    window.addEventListener("pointerdown", onOutsidePointerDown, true);
    window.addEventListener("keydown", onEscapeKey);
  } else {
    window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    window.removeEventListener("keydown", onEscapeKey);
  }
});
const zoomPercent = computed(() => Math.round(viewport.value.zoom * 100));
const layoutSnapshot = ref<{ id: string; position: XYPosition }[]>();
const undoPopoverVisible = ref(false);
const arranging = ref(false);
let arrangeController: AbortController | undefined;
const canArrange = computed(() => {
  const nodes = getNodes.value.filter((node) => !node.parentNode);
  return (
    !!props.canvasId &&
    !!props.directory &&
    !arranging.value &&
    nodes.length > 0 &&
    nodes.every((node) => node.dimensions.width > 0 && node.dimensions.height > 0)
  );
});
defineExpose({ arrangeNodes });

function getMiniMapNodeColor(node: GraphNode) {
  if (node.type === "canvasGroup") return "var(--uiFillDefault)";
  const rawNode = node as GraphNode & { serial?: unknown; colorIndex?: unknown };
  const colorIndex = typeof rawNode.colorIndex === "number" && Number.isInteger(rawNode.colorIndex) && rawNode.colorIndex >= 0 && rawNode.colorIndex <= 11
    ? rawNode.colorIndex
    : undefined;
  const serial = typeof rawNode.serial === "number" && Number.isInteger(rawNode.serial) && rawNode.serial >= 1
    ? rawNode.serial
    : 1;
  const idx = colorIndex ?? (((serial - 1) * 5) % 12);
  return `var(--uiNode${idx}Mid)`;
}

watch(
  () => [props.canvasId, props.directory],
  () => {
    arrangeController?.abort();
    layoutSnapshot.value = undefined;
    undoPopoverVisible.value = false;
  },
  { flush: "sync" }
);
onBeforeUnmount(() => {
  arrangeController?.abort();
  window.removeEventListener("pointerdown", onOutsidePointerDown, true);
  window.removeEventListener("keydown", onEscapeKey);
});

function applyZoom(value: number | undefined) {
  if (value !== undefined && Number.isFinite(value)) void zoomTo(value / 100);
}

async function arrangeNodes() {
  if (!canArrange.value) return;
  const controller = new AbortController();
  arrangeController = controller;
  arranging.value = true;
  try {
    await props.batchHistory(async () => {
      const { snapshot, arrangedNodeIds } = await arrangeCanvas(flow, controller.signal);
      controller.signal.throwIfAborted();
      if (!arrangedNodeIds.length) return;
      layoutSnapshot.value = snapshot;
      undoPopoverVisible.value = true;
    });
  } catch (error) {
    if (!controller.signal.aborted) ElMessage.error(error instanceof Error ? error.message : "整理工作台失败");
  } finally {
    arrangeController = undefined;
    arranging.value = false;
  }
}

async function undoArrange() {
  const snapshot = layoutSnapshot.value;
  if (!snapshot) return;
  try {
    await props.batchHistory(async () => {
      const nodeIds = new Set(getNodes.value.map((node) => node.id));
      snapshot.forEach(({ id, position }) => {
        if (nodeIds.has(id)) updateNode(id, { position });
      });
      layoutSnapshot.value = undefined;
      undoPopoverVisible.value = false;
    });
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "撤销整理失败");
  }
}
</script>

<style lang="scss" scoped>
// 左下角在独立应用下让开 44px 用户菜单按钮，在 Coda Bot 专用左侧切换轨模式下由宿主将 --userMenuCanvasOffset 设为 16px。
.canvasControlsPanel.vue-flow__panel {
  position: absolute;
  display: flex;
  align-items: center;
  margin: 16px 16px max(var(--uiSpace16), env(safe-area-inset-bottom)) var(--userMenuCanvasOffset, calc(max(var(--uiSpace16), env(safe-area-inset-left)) + 44px + var(--uiSpace8)));
}

.canvasMiniMap.vue-flow__minimap {
  width: 160px;
  height: 112px;
  margin: 16px;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);
  overflow: hidden;

  :deep(svg) {
    display: block;
  }

  :deep(.vue-flow__minimap-mask) {
    stroke: none;
    stroke-width: 0;
  }
}

// 折叠态圆钮固定在原位（与底部居中工具胶囊齐平），展开时上方胶囊以左下角为原点缩放弹出。
.toolsToggle {
  width: 40px;
  height: 40px;
  margin: 0;
  flex-shrink: 0;
  font: inherit;

  &.activeToggle {
    background: var(--uiFillStrong);
  }
}

.canvasControlsCapsules {
  display: flex;
  align-items: center;
  gap: 8px;
  transform-origin: left center;

  &.foldingInPlace {
    position: absolute;
    left: 0;
    bottom: 0;
    width: max-content;
    pointer-events: none;
  }

  &.floatingCapsules {
    position: absolute;
    left: 0;
    bottom: calc(100% + var(--uiSpace8));
    flex-wrap: wrap;
    width: max-content;
    max-width: calc(100cqw - 44px - 40px);
    transform-origin: left bottom;
  }
}

.controlsFold-enter-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationBase) var(--uiEaseOutExpo);
}
.controlsFold-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit);
}
.controlsFold-enter-from,
.controlsFold-leave-to {
  opacity: 0;
  transform: scale(0.86);
}

.canvasControlsCard {
  height: 40px;
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);
}

.canvasControls {
  display: flex;
  align-items: center;
  gap: 4px;
  height: 32px;

  .toolTrigger {
    display: inline-flex;
  }

  .toolButton {
    width: 32px;
    height: 32px;
    flex-shrink: 0;
    margin: 0;
    padding: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextPrimary);
    font-size: 12px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &.activeTool {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &.zoomPercentButton {
      width: auto;
      min-width: 48px;
      padding: 0 6px;
    }
  }
}

.zoomMenu {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .zoomInput {
    width: 100%;
    margin-bottom: 4px;
  }

  .zoomAction {
    justify-content: flex-start;
    margin-left: 0;
  }
}

@container canvasWorkspace (max-width: 640px) {
  .toolsToggle {
    width: 44px;
    height: 44px;
  }
  .canvasControlsCard { height: 48px; }
  .canvasControls {
    height: 40px;
    .toolButton { width: 40px; height: 40px; }
  }
  .canvasMiniMap.vue-flow__minimap { bottom: calc(76px + env(safe-area-inset-bottom)); margin: 12px; }
}
</style>

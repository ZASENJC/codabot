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
    maskColor="color-mix(in srgb, var(--uiBgCanvas) 60%, transparent)" />
  <panel class="canvasControlsPanel" position="bottom-left">
    <div class="canvasControlsCapsules">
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
  </panel>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Panel, useVueFlow, type GraphNode, type XYPosition } from "@vue-flow/core";
import { MiniMap } from "@vue-flow/minimap";
import { IconMap, IconMagnet, IconFocusCentered, IconMinus, IconPlus, IconSitemap, IconArrowGuide } from "@tabler/icons-vue";
import { ElMessage } from "element-plus";
import { arrangeCanvas } from "../arrangeCanvas";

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
const { viewport, zoomTo, zoomIn, zoomOut, fitView, getNodes, updateNode } = flow;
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
onBeforeUnmount(() => arrangeController?.abort());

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
// 左下角是全局的模式切换按钮（44px），工具栏排在它右边，留 8px 间距。
.canvasControlsPanel.vue-flow__panel {
  margin: 16px 16px 16px calc(max(var(--uiSpace16), env(safe-area-inset-left)) + 52px);
}

.canvasMiniMap.vue-flow__minimap {
  width: 160px;
  height: 112px;
  margin: 16px;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  backdrop-filter: blur(16px) saturate(140%);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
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

// 窄屏时工具栏上移一层，已经在切换按钮上方，不用再让位。
@container canvasWorkspace (max-width: 1040px) {
  .canvasControlsPanel.vue-flow__panel { bottom: 56px; margin-left: 16px; }
}

.canvasControlsCapsules {
  display: flex;
  align-items: center;
  gap: 8px;
}

.canvasControlsCard {
  height: 40px;
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  backdrop-filter: blur(16px) saturate(140%);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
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
  gap: 2px;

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
  .canvasControlsPanel.vue-flow__panel {
    bottom: calc(56px + env(safe-area-inset-bottom));
    margin: 12px;
  }
  .canvasControlsCapsules { flex-direction: column; align-items: flex-start; }
  .canvasControlsCard { height: 48px; }
  .canvasControls {
    height: 40px;
    .toolButton { width: 40px; height: 40px; }
  }
  .canvasMiniMap.vue-flow__minimap { bottom: calc(176px + env(safe-area-inset-bottom)); margin: 12px; }
}
</style>

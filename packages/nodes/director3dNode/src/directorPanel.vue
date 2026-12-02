<template>
  <section class="directorPanel" aria-label="动画">
    <header class="chatHeader">
      <icon-sparkles :size="16" aria-hidden="true" />
      <span>方案 <small>{{ plans.length }}</small></span>
    </header>
    <div class="planContent">
      <div v-if="plans.length || tasks.length" class="itemList" aria-label="动画列表">
        <button v-for="plan in plans" :key="plan.id" type="button" class="planItem" :class="{ selected: plan.id === selectedPlanId }" :aria-pressed="plan.id === selectedPlanId" @click="emit('selectPlan', plan.id)">
          <icon-movie :size="18" aria-hidden="true" />
          <div class="itemContent">
            <strong>{{ plan.name }}</strong>
            <span>{{ plan.duration }} 秒 · {{ plan.tracks.length }} 条模型动画</span>
            <template v-if="plan.id === selectedPlanId">
              <span>输入提示词</span>
              <p class="planInstruction">{{ plan.instruction || '此旧方案未保存输入提示词' }}</p>
            </template>
          </div>
          <icon-check v-if="plan.id === selectedPlanId" :size="16" aria-hidden="true" />
        </button>
        <div v-for="task in tasks" :key="task.id" class="planItem taskItem" :aria-busy="!task.error">
          <icon-alert-circle v-if="task.error" :size="18" aria-hidden="true" /><icon-loader-2 v-else class="loadingIcon" :size="18" aria-hidden="true" />
          <div class="itemContent"><strong>{{ task.instruction }}</strong><span v-if="task.error" class="generationError" role="alert">{{ task.error }}</span><span v-else role="status">后台生成中…</span></div>
          <el-button v-if="task.error" text :icon="IconArrowBackUp" aria-label="重新编辑指令" @click="emit('editInstruction', task.instruction)" />
        </div>
      </div>
      <template v-else>
        <p>描述模型动作和运镜要求</p>
      </template>
    </div>
    <p class="instructionHint">{{ referenceCount ? `使用 ${referenceCount} 个关键帧生成运镜` : result ? `参考：${result.name}` : '模型动画与运镜同步生成' }}</p>
    <footer class="chatFooter">
      <div class="inputContent"><slot name="input" /></div>
      <div class="inputActions">
        <modelSelect v-model="model" :models="models" size="small" :loading="modelsLoading" placeholder="选择模型" ariaLabel="生成模型" @visibleChange="$event && emit('loadModels')" />
        <el-button class="sendButton" type="primary" round :disabled="initializing || !prompt.trim() || !selectedModel" aria-label="生成动画" @click="sendInstruction">
          <icon-sparkles :size="14" /><span>生成方案</span>
        </el-button>
      </div>
    </footer>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { ElButton } from "element-plus";
import { IconLoader2, IconSparkles, IconMovie, IconCheck, IconAlertCircle, IconArrowBackUp } from "@tabler/icons-vue";
import type { NodeAiModel } from "@coda/nodes-scaffold/runtime";
import { readNodeModelId } from "@coda/node-shared/groupNodeModels";
import modelSelect from "@coda/node-shared/modelSelect";

import type { DirectorPlan, DirectorPlanItem, DirectorGeneration } from "./sceneAnimation";

const props = defineProps<{ result?: DirectorPlan; referenceCount: number; initializing: boolean; plans: DirectorPlanItem[]; selectedPlanId: string; tasks: DirectorGeneration[]; models: NodeAiModel[]; modelsLoading: boolean }>();
const emit = defineEmits<{ editInstruction: [value: string]; selectPlan: [id: string]; send: []; loadModels: [] }>();
const prompt = defineModel<string>("prompt", { default: "" });
const model = defineModel<string>("model", { default: "" });
const selectedModel = computed(() => props.models.find(item => item.modelId === readNodeModelId(model.value)));
function sendInstruction() {
  if (props.initializing || !prompt.value.trim() || !selectedModel.value) return;
  emit("send");
}

</script>

<style scoped lang="scss">
.directorPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  height: 100%;
  color: var(--uiTextPrimary);

  .chatHeader {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace16);
    font-size: var(--uiFontBody);
    font-weight: 500;
    small { color: var(--uiTextSecondary); font-weight: 400; font-variant-numeric: tabular-nums; }
  }

  .planContent {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: 1.7;

    .itemList {
      display: flex; flex-direction: column; gap: var(--uiSpace2);
      .planItem {
        display: flex; align-items: center; gap: var(--uiSpace10); width: 100%; padding: var(--uiSpace12);
        border: 0; border-radius: var(--uiRadiusMd);
        background: transparent; color: var(--uiTextPrimary); text-align: left; font: inherit;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
        &:is(button) { cursor: pointer; }
        &:is(button):hover { background: var(--uiFillDefault); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        &.selected { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        > svg { flex-shrink: 0; }
        .itemContent { flex: 1; min-width: 0;
          strong { display: block; font-size: var(--uiFontBodySm); font-weight: 500; overflow-wrap: anywhere; }
          span { display: block; margin-top: 3px; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
          .planInstruction { margin: var(--uiSpace4) 0 0; white-space: pre-wrap; overflow-wrap: anywhere; font-size: var(--uiFontLabel); user-select: text; }
          .generationError { color: var(--uiDangerText); overflow-wrap: anywhere; }
        }
      }
    }
    h3 { margin: var(--uiSpace8) 0; color: var(--uiTextPrimary); font-size: var(--uiFontTitle); font-weight: 500; overflow-wrap: anywhere; }
    p { margin: var(--uiSpace16) 0; }
    .loadingIcon { animation: directorLoading 1.2s linear infinite; }
  }

  .instructionHint { flex-shrink: 0; margin: var(--uiSpace12); font-size: var(--uiFontCaption); line-height: var(--uiLineCaption); color: var(--uiTextSecondary); overflow-wrap: anywhere; }

  .chatFooter {
    flex-shrink: 0;
    margin: 0 var(--uiSpace8) var(--uiSpace4);
    padding: var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &:focus-within { background: var(--uiBgElevated); }

    .inputContent {
      padding: var(--uiSpace8);
      min-width: 0;
      :deep(.referenceList) { margin-bottom: var(--uiSpace8); }
    }

    .inputActions {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: var(--uiSpace4);

      .modelSelect {
        flex: 1;
        min-width: 0;
        max-width: calc(100% - 112px);

        :deep(.el-select__wrapper) {
          background: transparent;
          box-shadow: none;
          border-radius: var(--uiRadiusControl);

          &:hover:not(.is-disabled) { background: var(--uiFillDefault); }
          &.is-focused { background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); }
        }

        :deep(.el-select__selected-item) { color: var(--uiTextPrimary); }
      }

      .sendButton {
        flex-shrink: 0;
        padding: 0 12px;
        height: 32px;
        margin: 0;
        border-radius: var(--uiRadiusFull);
      }
    }
  }
}

@keyframes directorLoading { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) {
  .directorPanel .planContent .loadingIcon { animation: none; }
}
</style>

<template>
  <collabModal
    :modelValue="modelValue"
    title="文档版本冲突对比合并"
    width="920px"
    wide
    :closeOnBackdrop="false"
    @update:modelValue="emit('update:modelValue', $event)">
    <div class="conflictBody">
      <div class="conflictBanner" role="alert">
        <icon-alert-triangle :size="18" aria-hidden="true" />
        <div class="bannerText">
          <strong>远端已更新至 v{{ latest.revision }}（由 {{ latest.updatedBy || "团队成员" }} 修改）</strong>
          <span>你的本地草稿已完整保留，未发生丢数。请对比差异后选择合并保存、另存副本或放弃本地修改。</span>
        </div>
      </div>

      <div class="diffGrid">
        <section class="diffColumn">
          <header class="diffColHeader">
            <span>远端最新版本 (v{{ latest.revision }})</span>
            <button type="button" class="miniBtn" @click="useRemoteText">全部填入合并区</button>
          </header>
          <div class="diffLines">
            <div
              v-for="(line, idx) in diffLines"
              :key="`rem-${idx}`"
              class="diffRow"
              :class="line.kind">
              <span class="lineNo">{{ line.oldLine ?? "" }}</span>
              <span class="linePrefix">{{ line.kind === "del" ? "-" : line.kind === "add" ? "+" : " " }}</span>
              <code class="lineCode">{{ line.text }}</code>
            </div>
          </div>
        </section>

        <section class="diffColumn">
          <header class="diffColHeader">
            <span>我的本地草稿（可直接在下方合并编辑）</span>
            <button type="button" class="miniBtn" @click="useLocalText">重置为我的草稿</button>
          </header>
          <div class="mergeInputs">
            <input
              v-model="mergedTitle"
              type="text"
              class="titleInput"
              aria-label="合并后的文档标题"
              placeholder="文档标题" />
            <textarea
              v-model="mergedMd"
              class="mergeTextarea"
              rows="12"
              aria-label="合并后的 Markdown 正文" />
          </div>
        </section>
      </div>
    </div>

    <template #footer>
      <button
        type="button"
        class="secBtn"
        :disabled="busy"
        @click="emit('resolve', { action: 'loadRemote' })">
        放弃本地并加载远端
      </button>
      <button
        type="button"
        class="secBtn"
        :disabled="busy"
        @click="emit('resolve', { action: 'saveCopy', title: localTitle, contentMd: localMd })">
        <icon-copy :size="15" aria-hidden="true" />
        <span>另存为新文档副本</span>
      </button>
      <button
        type="button"
        class="inkBtn"
        :disabled="busy || !mergedTitle.trim()"
        @click="emit('resolve', { action: 'merge', title: mergedTitle.trim(), contentMd: mergedMd })">
        <icon-git-merge :size="15" aria-hidden="true" />
        <span>合并编辑后保存（基于 v{{ latest.revision }}）</span>
      </button>
    </template>
  </collabModal>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconAlertTriangle, IconCopy, IconGitMerge } from "@tabler/icons-vue";
import collabModal from "./collabModal.vue";
import { computeLineDiff } from "./diffUtils";
import type { WorkspaceDocument } from "./api";

const props = defineProps<{
  modelValue: boolean;
  latest: WorkspaceDocument;
  localTitle: string;
  localMd: string;
  busy?: boolean;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  resolve: [payload: { action: "merge" | "saveCopy" | "loadRemote"; title?: string; contentMd?: string }];
}>();

const mergedTitle = ref(props.localTitle);
const mergedMd = ref(props.localMd);

watch(
  () => [props.modelValue, props.localTitle, props.localMd, props.latest.revision],
  () => {
    mergedTitle.value = props.localTitle;
    mergedMd.value = props.localMd;
  },
  { immediate: true },
);

const diffLines = computed(() => computeLineDiff(props.latest.contentMd || "", props.localMd || ""));

function useRemoteText() {
  mergedTitle.value = props.latest.title;
  mergedMd.value = props.latest.contentMd;
}

function useLocalText() {
  mergedTitle.value = props.localTitle;
  mergedMd.value = props.localMd;
}
</script>

<style scoped lang="scss">
.conflictBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.conflictBanner {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);

  svg {
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--uiWarningIcon);
  }
}

.bannerText {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.diffGrid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.diffColumn {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
}

.diffColHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
}

.miniBtn {
  height: 24px;
  padding: 0 var(--uiSpace10, 10px);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover {
    background: var(--uiFillStrong);
  }
}

.diffLines {
  max-height: 320px;
  overflow: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  line-height: 1.55;
}

.diffRow {
  display: grid;
  grid-template-columns: 34px 16px 1fr;
  padding: 1px var(--uiSpace8);

  &.add {
    background: var(--uiDiffAddTint, var(--uiSuccessTint));
    color: var(--uiDiffAddText, var(--uiSuccessText));
  }

  &.del {
    background: var(--uiDiffDelTint, var(--uiDangerTint));
    color: var(--uiDiffDelText, var(--uiDangerText));
  }
}

.lineNo {
  color: var(--uiTextTertiary);
  font-variant-numeric: tabular-nums;
  user-select: none;
}

.linePrefix {
  user-select: none;
}

.lineCode {
  white-space: pre-wrap;
  word-break: break-word;
}

.mergeInputs {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.titleInput,
.mergeTextarea {
  box-sizing: border-box;
  width: 100%;
  border: 0;
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  }
}

.titleInput {
  height: 32px;
  padding: 0 var(--uiSpace12);
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 600;
}

.mergeTextarea {
  min-height: 278px;
  padding: var(--uiSpace10, 10px) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize, var(--uiFontLabel));
  line-height: 1.6;
  resize: vertical;
}

.inkBtn,
.secBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace14, 14px);
  border: 0;
  border-radius: var(--uiRadiusFull);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  cursor: pointer;

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.inkBtn {
  background: var(--uiInkFill, var(--uiTextPrimary));
  color: var(--uiTextOnInk, var(--uiBgCanvas));
}

.secBtn {
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
  }
}

@media (max-width: 780px) {
  .diffGrid {
    grid-template-columns: 1fr;
  }
}
</style>

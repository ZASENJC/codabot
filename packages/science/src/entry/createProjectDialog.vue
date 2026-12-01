<template>
  <modalDialog
    v-model="visible"
    width="520px"
    alignCenter
    :closeOnClickModal="!creating"
    :closeOnPressEscape="!creating"
    :showClose="!creating"
    @open="resetForm">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-flask aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">新建论文工作区</span>
      <span class="dialogSubtitle">一论文一独立本地工作区，Markdown 原文即真相</span>
    </template>

    <form class="createProjectForm" @submit.prevent="submitCreate">
      <div class="fieldGroup">
        <label class="fieldLabel" for="scienceProjectTitle">论文 / 课题标题</label>
        <textInput
          id="scienceProjectTitle"
          v-model="title"
          maxlength="120"
          placeholder="例如：城市热岛效应与基层治理响应机制研究"
          :disabled="creating" />
      </div>

      <div class="fieldGroup">
        <span class="fieldLabel">工作区目录</span>
        <div class="directoryRow">
          <div class="directoryPreview" :title="resolvedDirectory || '尚未选择本地文件夹'">
            <icon-folder :size="16" class="folderIcon" aria-hidden="true" />
            <span v-if="resolvedDirectory" class="pathText">{{ resolvedDirectory }}</span>
            <span v-else class="pathPlaceholder">请选择父文件夹或空文件夹…</span>
          </div>
          <actionButton
            variant="secondary"
            size="medium"
            compactTouch
            :disabled="creating || pickingDir"
            :loading="pickingDir"
            @click="pickDirectory">
            选择文件夹
          </actionButton>
        </div>
        <label class="checkboxRow">
          <input v-model="createSubfolder" type="checkbox" class="nativeCheck" :disabled="creating" />
          <span class="checkVisual" aria-hidden="true">
            <icon-check v-if="createSubfolder" :size="12" aria-hidden="true" />
          </span>
          <span class="checkLabel">在所选父文件夹下自动创建独立子文件夹（推荐）</span>
        </label>
      </div>

      <div class="fieldGroup">
        <label class="fieldLabel" for="scienceTopicSeed">
          初始选题方向 <span class="optionalTag">可选，自动生成 knowledge/topicSeed.md</span>
        </label>
        <textInput
          id="scienceTopicSeed"
          v-model="topicSeed"
          type="textarea"
          :rows="3"
          :autosize="{ minRows: 3, maxRows: 6 }"
          placeholder="简要描述核心研究问题、方法设想或待检索关键词…"
          :disabled="creating" />
      </div>

      <div v-if="errorMessage" class="formError" role="alert">
        <icon-alert-circle :size="14" aria-hidden="true" />
        <span>{{ errorMessage }}</span>
      </div>
    </form>

    <template #footer>
      <actionButton variant="primary" size="medium" compactTouch :loading="creating" :disabled="!canSubmit" @click="submitCreate">
        创建并进入工作区
      </actionButton>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="creating" @click="visible = false">
        取消
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconAlertCircle, IconCheck, IconFlask, IconFolder } from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type ScienceProjectSummary } from "../api";
import { joinWorkspacePath, sanitizeFolderSlug } from "../format";
import { useScienceHost } from "../host";

const {
  selectDirectory,
  toast,
  components: { actionButton, modalDialog, textInput },
} = useScienceHost();

const visible = defineModel<boolean>({ default: false });
const emit = defineEmits<{ created: [project: ScienceProjectSummary] }>();

const title = ref("");
const selectedPath = ref("");
const createSubfolder = ref(true);
const topicSeed = ref("");
const pickingDir = ref(false);
const creating = ref(false);
const errorMessage = ref("");

const resolvedDirectory = computed(() => {
  if (!selectedPath.value) return "";
  if (!createSubfolder.value) return selectedPath.value;
  return joinWorkspacePath(selectedPath.value, sanitizeFolderSlug(title.value));
});

const canSubmit = computed(() => Boolean(title.value.trim() && resolvedDirectory.value && !creating.value));

function resetForm() {
  title.value = "";
  selectedPath.value = "";
  createSubfolder.value = true;
  topicSeed.value = "";
  errorMessage.value = "";
}

async function pickDirectory() {
  if (pickingDir.value || creating.value) return;
  pickingDir.value = true;
  errorMessage.value = "";
  try {
    const dir = await selectDirectory();
    if (dir) selectedPath.value = dir;
  } catch (error) {
    errorMessage.value = scienceErrorMessage(error, "选择文件夹失败，请重试");
  } finally {
    pickingDir.value = false;
  }
}

async function submitCreate() {
  if (!canSubmit.value) return;
  creating.value = true;
  errorMessage.value = "";
  try {
    const project = await scienceApi.createProject({
      directory: resolvedDirectory.value,
      parentDirectory: createSubfolder.value ? selectedPath.value : undefined,
      title: title.value.trim(),
      topicSeed: topicSeed.value.trim() || undefined,
    });
    toast.success("论文工作区已初始化");
    visible.value = false;
    emit("created", project);
  } catch (error) {
    errorMessage.value = scienceErrorMessage(error, "初始化论文工作区失败，请检查目录是否为空或有写入权限");
  } finally {
    creating.value = false;
  }
}
</script>

<style scoped lang="scss">
.createProjectForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  text-align: left;

  .fieldGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
  }

  .fieldLabel {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    font-weight: 500;

    .optionalTag {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 400;
    }
  }

  .directoryRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    .directoryPreview {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex: 1;
      min-width: 0;
      height: 32px;
      padding: 0 var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .folderIcon {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      .pathText {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        font-family: var(--uiFontMono);
      }

      .pathPlaceholder {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        color: var(--uiTextTertiary);
      }
    }
  }

  .checkboxRow {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace2);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    cursor: pointer;
    user-select: none;

    .nativeCheck {
      position: absolute;
      width: 1px;
      height: 1px;
      margin: -1px;
      padding: 0;
      overflow: hidden;
      clip: rect(0 0 0 0);
      white-space: nowrap;
      border: 0;

      &:focus-visible + .checkVisual {
        background: var(--uiBrandTintStrong);
      }

      &:checked + .checkVisual {
        background: var(--uiBrand);
        box-shadow: none;
        color: var(--uiTextOnBrand);
      }
    }

    .checkVisual {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      border-radius: 4px;
      background: transparent;
      box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
      transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);
    }
  }

  .formError {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}
</style>

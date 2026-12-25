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
        <label class="fieldLabel" for="scienceProjectDirectory">工作区目录</label>
        <div class="directoryRow">
          <textInput
            id="scienceProjectDirectory"
            v-model="selectedPath"
            class="directoryInput"
            placeholder="选择或粘贴本地文件夹路径（如 /Users/.../Papers）"
            :disabled="creating" />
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
        <p v-if="opensExisting" class="folderHint">此文件夹已是论文工作区，将直接打开</p>
        <p v-else-if="folderHasContent && !createSubfolder" class="folderHint">直接在此文件夹建立工作区，原有文件不会改动</p>
        <div v-if="resolvedDirectory" class="resolvedPreview" :title="resolvedDirectory">
          <icon-folder :size="14" class="folderIcon" aria-hidden="true" />
          <span class="pathText">{{ resolvedDirectory }}</span>
        </div>
        <label class="checkboxRow">
          <input v-model="createSubfolder" type="checkbox" class="nativeCheck" :disabled="creating" @change="subfolderTouched = true" />
          <span class="checkVisual" aria-hidden="true">
            <icon-check v-if="createSubfolder" :size="12" aria-hidden="true" />
          </span>
          <span class="checkLabel">在所选文件夹下新建子文件夹</span>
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
      <actionButton variant="ink" size="medium" compactTouch :loading="creating" :disabled="!canSubmit" @click="submitCreate">
        {{ opensExisting ? "打开工作区" : "创建并进入工作区" }}
      </actionButton>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="creating" @click="visible = false">
        取消
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconAlertCircle, IconCheck, IconFlask, IconFolder } from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type ScienceProjectSummary } from "../api";
import { joinWorkspacePath, sanitizeFolderSlug, stripPathQuotes } from "../format";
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
const subfolderTouched = ref(false);
const folderHasContent = ref(false);
const folderIsWorkspace = ref(false);
const inspecting = ref(false);
const topicSeed = ref("");
const pickingDir = ref(false);
const creating = ref(false);
const errorMessage = ref("");

const resolvedDirectory = computed(() => {
  const base = stripPathQuotes(selectedPath.value);
  if (!base) return "";
  if (!createSubfolder.value) return base;
  return joinWorkspacePath(base, sanitizeFolderSlug(title.value));
});

const opensExisting = computed(() => folderIsWorkspace.value && !createSubfolder.value);
const canSubmit = computed(() => Boolean((title.value.trim() || opensExisting.value) && resolvedDirectory.value && !creating.value && !inspecting.value));

function resetForm() {
  title.value = "";
  selectedPath.value = "";
  createSubfolder.value = true;
  subfolderTouched.value = false;
  topicSeed.value = "";
  errorMessage.value = "";
}

let inspectTimer: ReturnType<typeof setTimeout> | undefined;
let inspectController: AbortController | undefined;

function cancelInspect() {
  clearTimeout(inspectTimer);
  inspectController?.abort();
}

// 已有内容的文件夹默认直接用作工作区；其下已放着其他工作区时视为父文件夹，仍默认新建子文件夹。用户改过勾选后不再代为切换。
watch(selectedPath, raw => {
  cancelInspect();
  folderHasContent.value = false;
  folderIsWorkspace.value = false;
  const directory = stripPathQuotes(raw);
  inspecting.value = Boolean(directory);
  if (!directory) return;
  const current = new AbortController();
  inspectController = current;
  inspectTimer = setTimeout(async () => {
    try {
      const info = await scienceApi.inspectDirectory(directory, current.signal);
      if (current.signal.aborted) return;
      folderHasContent.value = info.hasContent;
      folderIsWorkspace.value = info.isWorkspace;
      if (!subfolderTouched.value) {
        createSubfolder.value = !info.isWorkspace && (!info.hasContent || info.hasWorkspaces);
      }
    } catch {
      // 文件夹尚不存在或无法读取：按新建处理，具体错误由创建时返回。
      if (!current.signal.aborted && !subfolderTouched.value) createSubfolder.value = true;
    } finally {
      if (!current.signal.aborted) inspecting.value = false;
    }
  }, 250);
});

onBeforeUnmount(cancelInspect);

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
    // 已有工作区只打开，不用新标题覆盖原名称。
    if (opensExisting.value) {
      const opened = await scienceApi.openProject(resolvedDirectory.value);
      visible.value = false;
      emit("created", opened);
      return;
    }
    const project = await scienceApi.createProject({
      directory: resolvedDirectory.value,
      parentDirectory: createSubfolder.value ? stripPathQuotes(selectedPath.value) : undefined,
      title: title.value.trim(),
      topicSeed: topicSeed.value.trim() || undefined,
    });
    toast.success("论文工作区已初始化");
    visible.value = false;
    emit("created", project);
  } catch (error) {
    errorMessage.value = scienceErrorMessage(error, "初始化论文工作区失败，请检查目录是否有写入权限");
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

    .directoryInput {
      flex: 1;
      min-width: 0;
    }
  }

  .resolvedPreview {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    .folderIcon {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }

    .pathText {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-family: var(--uiFontMono);
      font-variant-numeric: tabular-nums slashed-zero;
    }
  }

  .folderHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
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
        background: var(--uiFocusPlate);
      }

      &:checked + .checkVisual {
        background: var(--uiAccent);
        box-shadow: none;
        color: var(--uiOnAccent);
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

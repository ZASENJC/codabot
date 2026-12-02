<template>
  <modalDialog v-model="visible" class="workDialog" width="640px" alignCenter :beforeClose="close" @closed="emit('closed')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-sparkles-2 aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">Agent · {{ agent.displayName }}</span>
    </template>
    <inlineAlert v-if="error" :title="error" type="error" showIcon />
    <div class="agentEditor" :aria-busy="loading">
      <loadingMask :loading="loading" />
      <nav class="fileList" aria-label="Agent 文件">
        <button
          v-if="readme"
          class="fileTab"
          type="button"
          :aria-pressed="selectedPath === ''"
          @click="selectFile('')">
          <icon-book :size="16" aria-hidden="true" />
          <span>说明</span>
        </button>
        <button
          v-for="file in files"
          :key="file.path"
          class="fileTab"
          type="button"
          :disabled="saving"
          :aria-pressed="selectedPath === file.path"
          @click="selectFile(file.path)">
          <icon-file :size="16" aria-hidden="true" />
          <span class="fileName">{{ file.path }}</span>
          <span v-if="file.content !== file.original" class="dirtyMark" aria-hidden="true" />
        </button>
      </nav>
      <div class="fileContent">
        <messageMarkdown v-if="!selectedPath" :content="readme" />
        <textInput v-else-if="selectedFile" v-model="selectedFile.content" class="sourceInput" type="textarea" :rows="16" resize="none" :readonly="!canManage" :disabled="saving" :spellcheck="false" :aria-label="selectedPath" />
      </div>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="saving || confirming" @click="close()">关闭</actionButton>
      <actionButton v-if="canManage" variant="ink" size="medium" compactTouch :loading="saving" :disabled="loading || !selectedFile || selectedFile.content === selectedFile.original" @click="save">保存当前文件</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { IconBook, IconFile, IconSparkles2 } from "@tabler/icons-vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import type { Plugin } from "./types";

const { agent, canManage } = defineProps<{ agent: Plugin; canManage: boolean }>();
const emit = defineEmits<{ saved: []; closed: [] }>();
const visible = ref(true);
const loading = ref(true);
const saving = ref(false);
const confirming = ref(false);
const error = ref("");
const readme = ref("");
const files = ref<{ path: string; content: string; original: string }[]>([]);
const selectedPath = ref("");
const selectedFile = computed(() => files.value.find(file => file.path === selectedPath.value));
const headers = { "x-coda-workspace": "1" };
const controller = new AbortController();
onBeforeUnmount(() => controller.abort());
onMounted(async () => {
  try {
    const { data } = await axios.get("/api/agents/read", { params: { name: agent.name }, headers, signal: controller.signal });
    if (data.code !== 200 || !Array.isArray(data.data?.files) || !data.data.files.every((file: { path?: unknown; content?: unknown }) => typeof file.path === "string" && typeof file.content === "string")) {
      throw new Error(data.message || "Agent 文件列表无效");
    }
    files.value = data.data.files.map((file: { path: string; content: string }) => ({ ...file, original: file.content }));
    readme.value = typeof data.data.readme === "string" ? data.data.readme : agent.readme ?? "";
    if (!readme.value) selectedPath.value = files.value[0]?.path ?? "";
  } catch (cause) {
    if (!controller.signal.aborted) error.value = errorMessage(cause);
  } finally { loading.value = false; }
});

function errorMessage(cause: unknown) {
  return axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败";
}

function selectFile(path: string) {
  if (!saving.value) selectedPath.value = path;
}

async function close(done?: () => void) {
  if (saving.value || confirming.value) return;
  if (files.value.some(file => file.content !== file.original)) {
    confirming.value = true;
    try { await confirmDialog.confirm("修改尚未保存，确定放弃修改并关闭吗？", "未保存的修改", { confirmButtonText: "放弃修改", cancelButtonText: "继续编辑", type: "warning" }); }
    catch { return; }
    finally { confirming.value = false; }
  }
  if (done) done();
  else visible.value = false;
}

async function save() {
  const file = selectedFile.value;
  if (!file || !canManage || saving.value || file.content === file.original) return;
  saving.value = true;
  error.value = "";
  const content = file.content;
  try {
    const { data } = await axios.put("/api/agents/save", { name: agent.name, path: file.path, content }, { headers });
    if (data.code !== 200) throw new Error(data.message || "保存失败");
    file.original = content;
    emit("saved");
    toast.success("已保存");
  } catch (cause) { error.value = errorMessage(cause); }
  finally { saving.value = false; }
}
</script>

<style scoped lang="scss">
.agentEditor {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-height: 220px;

  .fileList {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillDefault);
    overflow-x: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }

    .fileTab {
      display: inline-flex;
      align-items: center;
      flex-shrink: 0;
      gap: var(--uiSpace6);
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      white-space: nowrap;
      cursor: pointer;

      .fileName {
        max-width: 200px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .dirtyMark {
        flex-shrink: 0;
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiWarningIcon);
      }

      svg {
        flex-shrink: 0;
      }

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
      }

      &[aria-pressed="true"] {
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-weight: 500;
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }

  .fileContent {
    min-width: 0;

    .sourceInput {
      :deep(textarea) {
        font-family: var(--uiFontMono);
        line-height: 1.6;
        tab-size: 2;
      }
    }
  }
}

:global(html.dark) .agentEditor .fileList .fileTab[aria-pressed="true"] {
  background: var(--uiFillStrong);
  box-shadow: var(--uiSurfaceRim);
}
</style>

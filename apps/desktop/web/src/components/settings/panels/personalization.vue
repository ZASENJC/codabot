<template>
  <div class="personalization">
    <section v-for="editor in editors" :key="editor.name" class="editorSection" :aria-labelledby="`${editor.name}Title`">
      <div class="editorHeader">
        <div :id="`${editor.name}Title`" class="settingRowTitle">{{ editor.title }}</div>
        <div v-if="editor.hint" class="settingRowDesc">{{ editor.hint }}</div>
      </div>
      <inlineAlert v-if="editor.state.error" :title="getDocumentError(editor.state)" type="error" showIcon />
      <textInput
        v-model="editor.state.content"
        type="textarea"
        :autosize="{ minRows: 4, maxRows: 8 }"
        :maxlength="maxLength"
        :disabled="!editor.state.loaded || editor.state.loading"
        resize="none"
        :aria-label="`${editor.title}内容`" />
      <div class="editorFooter">
        <span class="settingRowDesc editorStatus">
          <span v-if="editor.state.loading">正在读取…</span>
          <span v-else-if="isDirty(editor.state)">有未保存的修改</span>
          <span>{{ editor.state.content.length }} / {{ maxLength }}</span>
        </span>
        <div class="settingRowControl">
          <actionButton
            variant="secondary"
            size="medium"
            compactTouch
            :loading="editor.state.loading"
            :disabled="editor.state.saving"
            :aria-label="`重新加载${editor.title}`"
            @click="reloadDocument(editor.state, editor.name)">
            <icon-refresh v-if="!editor.state.loading" :size="16" aria-hidden="true" />
            <span>{{ editor.state.loaded ? "重新加载" : "重试" }}</span>
          </actionButton>
          <actionButton
            :variant="canSave(editor.state) || editor.state.saving ? 'ink' : 'secondary'"
            size="medium"
            compactTouch
            :loading="editor.state.saving"
            :disabled="!canSave(editor.state)"
            :aria-label="`保存${editor.title}`"
            @click="saveDocument(editor.state, editor.name)">
            <icon-device-floppy v-if="!editor.state.saving" :size="16" aria-hidden="true" />
            <span>保存</span>
          </actionButton>
        </div>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { msg, translate } from "@coda/i18n/vue";
import { onActivated, reactive, watch } from "vue";
import axios from "axios";
import { IconDeviceFloppy, IconRefresh } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";

type DocumentContent = { content: string; revision: string };
type DocumentState = DocumentContent & {
  savedContent: string;
  loaded: boolean;
  loading: boolean;
  saving: boolean;
  conflict: boolean;
  error: string;
};
type DocumentResponse = { code: number; data: DocumentContent; message?: string };
type DocumentName = "agents" | "persona";
const documentLabels: Record<DocumentName, string> = { agents: "Coda Bot 说明", persona: "Coda 人设" };

const props = defineProps<{ visible: boolean }>();
const maxLength = 20000;
const headers = { "x-coda-workspace": "1" };
const conflictMessage = msg`文件已被其他操作修改。当前草稿已保留，请先复制需要保留的内容，再重新加载最新版本。`;
const document = reactive<DocumentState>({
  content: "",
  revision: "",
  savedContent: "",
  loaded: false,
  loading: false,
  saving: false,
  conflict: false,
  error: "",
});
const personaDocument = reactive<DocumentState>({
  content: "",
  revision: "",
  savedContent: "",
  loaded: false,
  loading: false,
  saving: false,
  conflict: false,
  error: "",
});
const editors: { name: DocumentName; title: string; hint?: string; state: DocumentState }[] = [
  { name: "agents", title: documentLabels.agents, state: document },
  {
    name: "persona",
    title: documentLabels.persona,
    hint: "Coda 模式中个人 Agent 的身份、性格和语气；留空时使用内置人设。",
    state: personaDocument,
  },
];

function isDirty(doc: DocumentState) {
  return doc.content !== doc.savedContent;
}

function canSave(doc: DocumentState) {
  return (
    doc.loaded
    && !doc.loading
    && !doc.saving
    && !doc.conflict
    && isDirty(doc)
    && doc.content.length <= maxLength
  );
}

function getDocumentError(doc: DocumentState) {
  return doc.error === conflictMessage.id ? translate(conflictMessage) : doc.error;
}

function errorMessage(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error)
    ? error.response?.data?.message || error.message
    : error instanceof Error
      ? error.message
      : "请求失败";
}

async function loadDocument(doc: DocumentState, name: DocumentName, discardChanges = false) {
  if (doc.loading || doc.saving || (!discardChanges && isDirty(doc))) return;
  const content = doc.content;
  doc.loading = true;
  doc.error = "";
  try {
    const { data } = await axios.get<DocumentResponse>(clientApi.settingsPersonalizationGet.path, {
      params: { document: name },
      headers,
    });
    if (data.code !== 200) throw new Error(data.message || "读取失败，请重试");
    if (doc.content !== content) return;
    doc.content = data.data.content;
    doc.savedContent = data.data.content;
    doc.revision = data.data.revision;
    doc.loaded = true;
    doc.conflict = false;
  } catch (error) {
    doc.error = errorMessage(error);
  } finally {
    doc.loading = false;
  }
}

async function reloadDocument(doc: DocumentState, name: DocumentName) {
  if (isDirty(doc)) {
    try {
      await confirmDialog.confirm("重新加载将放弃当前文档未保存的修改，读取最新内容。", "重新加载", {
        confirmButtonText: "放弃修改并加载",
        cancelButtonText: "继续编辑",
        type: "warning",
      });
    } catch {
      return;
    }
  }
  await loadDocument(doc, name, true);
}

async function saveDocument(doc: DocumentState, name: DocumentName) {
  if (!doc.loaded || doc.loading || doc.saving || doc.conflict || !isDirty(doc)) return;
  const content = doc.content;
  if (content.length > maxLength) {
    toast.error(`内容不能超过 ${maxLength} 个字符`);
    return;
  }
  doc.saving = true;
  doc.error = "";
  try {
    const { data } = await axios.put<DocumentResponse>(
      clientApi.settingsPersonalizationSave.path,
      { document: name, content, revision: doc.revision },
      { headers },
    );
    if (data.code === 409) {
      doc.conflict = true;
      throw new Error(conflictMessage.id);
    }
    if (data.code !== 200) throw new Error(data.message || "保存失败，请重试");
    doc.savedContent = data.data.content;
    doc.revision = data.data.revision;
    if (doc.content === content) doc.content = data.data.content;
    toast.success(`${documentLabels[name]}已保存`);
    return true;
  } catch (error) {
    if (axios.isAxiosError(error) && error.response?.status === 409) doc.conflict = true;
    doc.error = doc.conflict ? conflictMessage.id : errorMessage(error);
    toast.error(getDocumentError(doc));
  } finally {
    doc.saving = false;
  }
}

function refreshVisible() {
  for (const editor of editors) void loadDocument(editor.state, editor.name);
}

watch(
  () => props.visible,
  visible => {
    if (visible) refreshVisible();
  },
  { immediate: true },
);

onActivated(() => {
  if (props.visible) refreshVisible();
});
</script>

<style lang="scss" scoped>
.personalization {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .editorSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
    padding: var(--uiSpace12) 0;

    &:first-child {
      padding-top: 0;
    }

    & + .editorSection {
      border-top: 1px solid var(--uiBorderSubtle);
    }

    .editorHeader {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;
    }

    .editorFooter {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8) var(--uiSpace16);

      .editorStatus {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        font-variant-numeric: tabular-nums;
      }
    }
  }
}
</style>

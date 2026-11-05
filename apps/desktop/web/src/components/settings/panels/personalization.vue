<template>
  <div class="personalization">
    <section v-for="editor in editors" :key="editor.name" class="settingSection" :aria-labelledby="`${editor.name}Title`">
      <div class="settingInfo">
        <h3 :id="`${editor.name}Title`">{{ editor.title }}</h3>
        <p v-if="editor.hint" class="settingHint">{{ editor.hint }}</p>
      </div>
      <el-alert v-if="editor.state.error" :title="getDocumentError(editor.state)" type="error" :closable="false" showIcon />
      <el-input
        v-model="editor.state.content"
        type="textarea"
        :autosize="{ minRows: 4, maxRows: 8 }"
        :maxlength="maxLength"
        :disabled="!editor.state.loaded || editor.state.loading"
        resize="none"
        :aria-label="`${editor.title}内容`" />
      <div class="editorFooter">
        <span class="editorStatus">
          {{ editor.state.loading ? "正在读取…" : isDirty(editor.state) ? "有未保存的修改" : "" }}
          <span>{{ editor.state.content.length }} / {{ maxLength }}</span>
        </span>
        <div class="editorActions">
          <el-button
            :icon="IconRefresh"
            :loading="editor.state.loading"
            :disabled="editor.state.saving"
            :aria-label="`重新加载${editor.title}`"
            @click="reloadDocument(editor.state, editor.name)">
            {{ editor.state.loaded ? "重新加载" : "重试" }}
          </el-button>
          <el-button
            type="primary"
            :icon="IconDeviceFloppy"
            :loading="editor.state.saving"
            :disabled="!editor.state.loaded || editor.state.loading || editor.state.conflict || !isDirty(editor.state) || editor.state.content.length > maxLength"
            :aria-label="`保存${editor.title}`"
            @click="saveDocument(editor.state, editor.name)">
            保存
          </el-button>
        </div>
      </div>
    </section>
    <section class="settingSection">
      <div class="memoryOptions">
        <div class="settingHeader">
          <div class="settingInfo">
            <h4>启用本地记忆</h4>
          </div>
          <el-switch
            :modelValue="memoryEnabled"
            :loading="savingMemorySetting"
            aria-label="启用本地记忆"
            @change="(value) => setMemoryEnabled(value === true)" />
        </div>
        <div class="settingHeader">
          <div class="settingInfo">
            <h4>向量检索</h4>
            <p class="settingHint">{{ embeddingHint }}</p>
          </div>
          <el-select
            :modelValue="embeddingSelection"
            class="embeddingSelect"
            placeholder="不使用，只按关键词"
            :loading="embeddingLoading"
            :disabled="savingEmbedding || !memoryEnabled"
            aria-label="记忆检索的向量模型"
            @visibleChange="(open: boolean) => open && loadEmbeddingModels()"
            @change="(value: string) => setEmbeddingModel(value)">
            <el-option label="不使用，只按关键词" value="" />
            <el-option v-for="model in embeddingOptions" :key="model.modelId" :label="`${model.label} · ${model.providerLabel}`" :value="model.modelId" />
          </el-select>
        </div>
        <div class="settingHeader">
          <div class="settingInfo">
            <h4>删除本地记忆</h4>
          </div>
          <el-button
            :icon="IconTrash"
            :loading="memoryAction === 'delete'"
            :disabled="!!memoryAction || memoryDocument.loading || memoryDocument.saving"
            aria-label="删除本地记忆"
            @click="deleteMemory">
            删除
          </el-button>
        </div>
        <div class="settingHeader">
          <div class="settingInfo">
            <h4>查看本地记忆</h4>
          </div>
          <el-button :icon="IconEye" :loading="memoryAction === 'view'" :disabled="!!memoryAction || memoryDocument.loading || memoryDocument.saving" aria-label="查看本地记忆" @click="viewMemory">
            查看
          </el-button>
        </div>
      </div>
    </section>
    <el-dialog v-model="memoryVisible" title="Coda Bot 记忆" width="min(760px, calc(100vw - 32px))" alignCenter appendToBody>
      <div class="memoryContent">
        <el-alert v-if="memoryDocument.error" :title="getDocumentError(memoryDocument)" type="error" :closable="false" showIcon />
        <el-input
          v-if="memoryEditing"
          v-model="memoryDocument.content"
          type="textarea"
          :autosize="{ minRows: 10, maxRows: 18 }"
          :maxlength="maxLength"
          :disabled="memoryDocument.loading"
          resize="none"
          aria-label="本地记忆内容" />
        <messageMarkdown v-else-if="memoryDocument.content.trim()" :content="memoryDocument.content" />
        <el-empty v-else description="暂无本地记忆" :imageSize="80" />
      </div>
      <template #footer>
        <div class="memoryFooter">
          <span class="editorStatus">
            {{ isDirty(memoryDocument) ? "有未保存的修改 · " : "" }}{{ memoryDocument.content.length }} / {{ maxLength }}
          </span>
          <div class="editorActions">
            <el-button
              :icon="IconRefresh"
              :loading="memoryDocument.loading"
              :disabled="memoryDocument.saving"
              aria-label="重新加载本地记忆"
              @click="reloadDocument(memoryDocument, 'memory')">
              重新加载
            </el-button>
            <el-button
              v-if="memoryEditing"
              type="primary"
              :icon="IconDeviceFloppy"
              :loading="memoryDocument.saving"
              :disabled="memoryDocument.loading || memoryDocument.conflict || !isDirty(memoryDocument) || memoryDocument.content.length > maxLength"
              aria-label="保存本地记忆"
              @click="saveMemory">
              保存
            </el-button>
            <el-button v-else type="primary" :icon="IconEdit" :disabled="memoryDocument.loading" aria-label="编辑本地记忆" @click="memoryEditing = true">
              编辑
            </el-button>
          </div>
        </div>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { msg, translate } from "@coda/i18n/vue";
import { computed, onActivated, reactive, ref, watch } from "vue";
import axios from "axios";
import { ElMessage, ElMessageBox } from "element-plus";
import { IconDeviceFloppy, IconEdit, IconEye, IconRefresh, IconTrash } from "@tabler/icons-vue";
import { displayModelId } from "@coda/contracts/customModel";
import { saveSettings, settings } from "@/stores/settings";
import messageMarkdown from "@/components/messageMarkdown.vue";

// entries：读取记忆时另带的记忆库条目数（Coda 用 memory 工具记下、可检索的部分，含已失效的历史）。
type DocumentContent = { content: string; revision: string; entries?: number };
type DocumentState = DocumentContent & {
  savedContent: string;
  loaded: boolean;
  loading: boolean;
  saving: boolean;
  conflict: boolean;
  error: string;
};
type DocumentResponse = { code: number; data: DocumentContent; message?: string };
type DocumentName = "agents" | "memory" | "persona";
const documentLabels: Record<DocumentName, string> = { agents: "Coda Bot 说明", memory: "本地记忆", persona: "Coda 人设" };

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
  content: "", revision: "", savedContent: "", loaded: false, loading: false, saving: false, conflict: false, error: "",
});
const editors: { name: DocumentName; title: string; hint?: string; state: DocumentState }[] = [
  { name: "agents", title: documentLabels.agents, state: document },
  { name: "persona", title: documentLabels.persona, hint: "Coda 模式中个人 Agent 的身份、性格和语气；留空时使用内置人设。", state: personaDocument },
];
const memoryEnabled = computed(() => {
  const value = settings.value.personalization;
  return !value || typeof value !== "object" || Array.isArray(value) || (value as Record<string, unknown>).memoryEnabled !== false;
});
const savingMemorySetting = ref(false);
// 记忆检索的向量模型：账号模型或自定义供应商里类型为“向量”的模型；选中的模型已不在列表里（停用、断网）时仍显示，标为已不可用。
type EmbeddingModel = { modelId: string; label: string; providerLabel: string };
type EmbeddingStatus = { models: EmbeddingModel[]; selected: string | null; indexed?: number; total?: number; gatewayError?: string };
const embeddingStatus = ref<EmbeddingStatus>({ models: [], selected: null });
const embeddingLoading = ref(false);
const savingEmbedding = ref(false);
const embeddingSelection = computed(() => {
  const value = settings.value.personalization;
  const id = value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>).embeddingModelId : undefined;
  return typeof id === "string" ? id : "";
});
const embeddingOptions = computed(() => {
  const { models } = embeddingStatus.value;
  const selected = embeddingSelection.value;
  return !selected || models.some(model => model.modelId === selected)
    ? models
    : [...models, { modelId: selected, label: displayModelId(selected), providerLabel: "已不可用" }];
});
const embeddingHint = computed(() => {
  if (!embeddingSelection.value) return "选一个向量模型后，Coda 检索记忆时还会按意思匹配。";
  const { indexed, total, gatewayError } = embeddingStatus.value;
  return [
    "记忆条目会发给所选模型生成向量。",
    total !== undefined ? `已为 ${indexed ?? 0} / ${total} 条记忆生成向量。` : "",
    gatewayError ? `账号模型读取失败：${gatewayError}` : "",
  ].join("");
});
const memoryAction = ref<"view" | "delete" | "">("");
const memoryVisible = ref(false);
const memoryEditing = ref(false);
const memoryDocument = reactive<DocumentState>({
  content: "", revision: "", savedContent: "", loaded: false, loading: false, saving: false, conflict: false, error: "",
});

function isDirty(document: DocumentState) {
  return document.content !== document.savedContent;
}

function getDocumentError(document: DocumentState) {
  return document.error === conflictMessage.id ? translate(conflictMessage) : document.error;
}

function errorMessage(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error)
    ? error.response?.data?.message || error.message
    : error instanceof Error
    ? error.message
    : "操作失败，请重试";
}

async function loadDocument(document: DocumentState, name: DocumentName, discardChanges = false) {
  if (document.loading || document.saving || (!discardChanges && isDirty(document))) return;
  const content = document.content;
  document.loading = true;
  document.error = "";
  try {
    const { data } = await axios.get<DocumentResponse>("/api/settings/personalization/get", { params: { document: name }, headers });
    if (data.code !== 200) throw new Error(data.message || "读取失败，请重试");
    if (document.content !== content) return;
    document.content = data.data.content;
    document.savedContent = data.data.content;
    document.revision = data.data.revision;
    document.loaded = true;
    document.conflict = false;
  } catch (error) {
    document.error = errorMessage(error);
  } finally {
    document.loading = false;
  }
}

async function reloadDocument(document: DocumentState, name: DocumentName) {
  if (isDirty(document)) {
    try {
      await ElMessageBox.confirm("重新加载将放弃当前文档未保存的修改，读取最新内容。", "重新加载", {
        confirmButtonText: "放弃修改并加载",
        cancelButtonText: "继续编辑",
        type: "warning",
      });
    } catch {
      return;
    }
  }
  await loadDocument(document, name, true);
}

async function saveDocument(document: DocumentState, name: DocumentName) {
  if (!document.loaded || document.loading || document.saving || document.conflict || !isDirty(document)) return;
  const content = document.content;
  if (content.length > maxLength) {
    ElMessage.error(`内容不能超过 ${maxLength} 个字符`);
    return;
  }
  document.saving = true;
  document.error = "";
  try {
    const { data } = await axios.put<DocumentResponse>(
      "/api/settings/personalization/save",
      { document: name, content, revision: document.revision },
      { headers }
    );
    if (data.code === 409) {
      document.conflict = true;
      throw new Error(conflictMessage.id);
    }
    if (data.code !== 200) throw new Error(data.message || "保存失败，请重试");
    document.savedContent = data.data.content;
    document.revision = data.data.revision;
    if (document.content === content) document.content = data.data.content;
    ElMessage.success(`${documentLabels[name]}已保存`);
    return true;
  } catch (error) {
    if (axios.isAxiosError(error) && error.response?.status === 409) document.conflict = true;
    document.error = document.conflict ? conflictMessage.id : errorMessage(error);
    ElMessage.error(getDocumentError(document));
  } finally {
    document.saving = false;
  }
}

async function setMemoryEnabled(memoryEnabled: boolean) {
  if (savingMemorySetting.value) return;
  savingMemorySetting.value = true;
  try {
    await saveSettings((current) => {
      const value = current.personalization;
      return { personalization: { ...(value && typeof value === "object" && !Array.isArray(value) ? value : {}), memoryEnabled } };
    });
  } catch (error) {
    ElMessage.error(errorMessage(error));
  } finally {
    savingMemorySetting.value = false;
  }
}

async function readMemory() {
  const { data } = await axios.get<DocumentResponse>("/api/settings/personalization/get", { params: { document: "memory" }, headers });
  if (data.code !== 200) throw new Error(data.message || "读取本地记忆失败，请重试");
  return data.data;
}

async function viewMemory() {
  if (memoryAction.value || memoryDocument.loading || memoryDocument.saving) return;
  memoryAction.value = "view";
  try {
    await loadDocument(memoryDocument, "memory");
    if (memoryDocument.loaded) memoryVisible.value = true;
    else ElMessage.error(getDocumentError(memoryDocument));
  } catch (error) {
    ElMessage.error(errorMessage(error));
  } finally {
    memoryAction.value = "";
  }
}

async function saveMemory() {
  if (await saveDocument(memoryDocument, "memory")) memoryEditing.value = isDirty(memoryDocument);
}

async function deleteMemory() {
  if (memoryAction.value || memoryDocument.loading || memoryDocument.saving) return;
  memoryAction.value = "delete";
  try {
    const memory = await readMemory();
    if (!memory.content && !memory.entries && !isDirty(memoryDocument)) {
      ElMessage.info("暂无本地记忆");
      return;
    }
    try {
      await ElMessageBox.confirm("将删除所有工作区共用的本地记忆（含各个 Coda 记下的记忆库条目）及未保存的记忆修改，此操作无法撤销。Coda Bot 说明会保留。", "删除本地记忆", {
        confirmButtonText: "删除",
        cancelButtonText: "取消",
        type: "warning",
      });
    } catch {
      return;
    }
    // 服务端先核对版本再清空置顶与记忆库，版本不符时什么都不删。
    const { data } = await axios.post<DocumentResponse>("/api/settings/personalization/clearMemories", { revision: memory.revision }, { headers });
    if (data.code === 409) throw new Error("本地记忆已更新，未删除任何内容。请重新查看后重试。");
    if (data.code !== 200) throw new Error(data.message || "删除本地记忆失败，请重试");
    Object.assign(memoryDocument, data.data, { savedContent: data.data.content, loaded: true, conflict: false, error: "" });
    memoryEditing.value = false;
    ElMessage.success("本地记忆已删除");
  } catch (error) {
    ElMessage.error(
      axios.isAxiosError(error) && error.response?.status === 409 ? "本地记忆已更新，未删除任何内容。请重新查看后重试。" : errorMessage(error)
    );
  } finally {
    memoryAction.value = "";
  }
}

async function loadEmbeddingModels() {
  if (embeddingLoading.value) return;
  embeddingLoading.value = true;
  try {
    const { data } = await axios.get<{ code: number; data: EmbeddingStatus; message?: string }>("/api/settings/personalization/embeddingModels", { headers });
    if (data.code !== 200) throw new Error(data.message || "读取向量模型失败，请重试");
    embeddingStatus.value = data.data;
  } catch (error) {
    ElMessage.error(errorMessage(error));
  } finally {
    embeddingLoading.value = false;
  }
}

async function setEmbeddingModel(embeddingModelId: string) {
  if (savingEmbedding.value || embeddingModelId === embeddingSelection.value) return;
  savingEmbedding.value = true;
  try {
    await saveSettings((current) => {
      const value = current.personalization;
      const personalization = { ...(value && typeof value === "object" && !Array.isArray(value) ? value : {}) } as Record<string, unknown>;
      if (embeddingModelId) personalization.embeddingModelId = embeddingModelId;
      else delete personalization.embeddingModelId;
      return { personalization };
    });
    await loadEmbeddingModels();
  } catch (error) {
    ElMessage.error(errorMessage(error));
  } finally {
    savingEmbedding.value = false;
  }
}

function refreshDocument() {
  if (!props.visible) return;
  for (const editor of editors) void loadDocument(editor.state, editor.name);
  void loadEmbeddingModels();
}

watch(() => props.visible, refreshDocument, { immediate: true });
onActivated(refreshDocument);
</script>

<style lang="scss" scoped>
.personalization {
  display: flex;
  flex-direction: column;
  gap: 20px;
  padding: 0 4px 8px;

  .settingSection {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: 12px;

    h3,
    h4 {
      margin: 0;
      color: var(--el-text-color-primary);
      font-size: 14px;
      font-weight: 600;
    }

    .settingInfo {
      min-width: 0;

      .settingHint {
        margin: 4px 0 0;
        color: var(--el-text-color-secondary);
        font-size: 12px;
      }
    }

    .memoryOptions {
      display: flex;
      flex-direction: column;
      gap: 20px;

      .settingHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 24px;

        > .el-button,
        > .el-switch {
          flex-shrink: 0;
        }

        > .embeddingSelect {
          flex-shrink: 0;
          width: 260px;
        }
      }
    }

    .editorFooter {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 12px;

      .editorStatus {
        display: flex;
        flex-wrap: wrap;
        gap: 8px;
        color: var(--el-text-color-secondary);
        font-size: 12px;
      }

      .editorActions {
        display: flex;
        gap: 8px;
        margin-left: auto;

        .el-button {
          margin-left: 0;
        }
      }
    }
  }
}

.memoryContent {
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-height: 60vh;
  overflow: auto;
}

.memoryFooter {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 12px;

  .editorStatus {
    color: var(--el-text-color-secondary);
    font-size: 12px;
  }

  .editorActions {
    display: flex;
    gap: 8px;
    margin-left: auto;

    .el-button { margin-left: 0; }
  }
}
</style>

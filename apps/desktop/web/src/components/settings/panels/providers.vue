<template>
  <div class="providersPanel" :aria-busy="loading">
    <div v-if="!isMobile" class="settingRow">
      <div class="settingRowText">
        <div class="rowTitleGroup">
          <span class="settingRowTitle">用 Magpie 统一管理供应商</span>
          <span class="settingTag">推荐</span>
        </div>
        <span class="settingRowDesc">在 Magpie 里集中配置各家供应商与订阅，用 Coda Bot 插件连接后，模型自动同步到 Coda</span>
      </div>
      <div class="settingRowControl">
        <button type="button" class="secondaryBtn" @click="openMagpieSite">
          <icon-external-link :size="16" aria-hidden="true" />
          <span>下载 Magpie</span>
        </button>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">自定义供应商</span>
        <span class="settingRowDesc">直接填写接口地址与 Key，离线时也可以使用</span>
      </div>
      <div class="settingRowControl">
        <button type="button" class="primaryBtn" :disabled="busyAction" @click="openCreateEditor">
          <icon-plus :size="16" aria-hidden="true" />
          <span>添加供应商</span>
        </button>
      </div>
    </div>

    <div v-if="errorMessage" class="alertBanner errorBanner" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ errorMessage }}</span>
      <button type="button" class="iconBtn" aria-label="关闭错误提示" @click="errorMessage = ''">
        <icon-x :size="16" aria-hidden="true" />
      </button>
    </div>

    <div v-if="loading" class="loadingState" role="status" aria-live="polite">
      <span>正在加载供应商配置…</span>
    </div>

    <p v-else-if="providers.length === 0" class="emptyState">尚未配置自定义供应商</p>

    <div v-else class="providerList" role="list" aria-label="自定义供应商列表">
      <div
        v-for="item in providers"
        :key="item.id"
        class="settingRow providerRow"
        :class="{ providerDisabled: !item.enabled }"
        role="listitem"
      >
        <div class="settingRowText">
          <div class="rowTitleGroup">
            <span class="settingRowTitle">{{ item.name }}</span>
            <span class="settingTag">{{ item.hasApiKey ? `Key: ${item.apiKeyMasked}` : "免密 / 未设 Key" }}</span>
          </div>
          <span class="settingRowDesc">{{ formatProviderProtocol(item.protocol) }} · {{ item.baseUrl }}</span>
        </div>

        <div class="settingRowControl">
          <button
            type="button"
            role="switch"
            class="switchBtn"
            :class="{ switchOn: item.enabled }"
            :aria-checked="item.enabled"
            :aria-label="`启用供应商 ${item.name}`"
            :disabled="isProviderBusy(item.id)"
            @click="handleToggleEnabled(item)"
          >
            <span class="switchThumb" />
          </button>

          <button
            type="button"
            class="iconBtn"
            :disabled="isProviderBusy(item.id)"
            :aria-label="`编辑供应商 ${item.name}`"
            @click="openEditEditor(item)"
          >
            <icon-edit :size="16" aria-hidden="true" />
          </button>

          <template v-if="confirmingRemoveId === item.id">
            <button
              type="button"
              class="dangerBtn"
              :disabled="isProviderBusy(item.id)"
              :aria-busy="removingId === item.id"
              :aria-label="`确认删除供应商 ${item.name}`"
              @click="handleConfirmRemove(item.id)"
            >
              <icon-trash :size="16" aria-hidden="true" />
              <span>{{ removingId === item.id ? "删除中…" : "确认删除" }}</span>
            </button>
            <button
              type="button"
              class="ghostBtn"
              :disabled="isProviderBusy(item.id)"
              :aria-label="`取消删除供应商 ${item.name}`"
              @click="confirmingRemoveId = ''"
            >
              取消
            </button>
          </template>
          <button
            v-else
            type="button"
            class="dangerIconBtn"
            :disabled="isProviderBusy(item.id)"
            :aria-label="`删除供应商 ${item.name}`"
            @click="confirmingRemoveId = item.id"
          >
            <icon-trash :size="16" aria-hidden="true" />
          </button>
        </div>

        <div class="providerModels">
          <template v-if="item.models && item.models.length > 0">
            {{ item.models.slice(0, previewModelCount).map(m => `${m.label || m.id}（${formatModelType(m.type)}）`).join("，") }}
            <template v-if="item.models.length > previewModelCount">等 {{ item.models.length }} 个</template>
          </template>
          <template v-else>未配置模型</template>
        </div>
      </div>
    </div>

    <modalDialog
      v-model="editorVisible"
      width="520px"
      alignCenter
      :closeOnClickModal="false"
      :closeOnPressEscape="!busyAction"
      :showClose="!busyAction"
      :beforeClose="handleBeforeClose"
      @opened="nameInputRef?.focus()"
      @closed="handleEditorClosed"
    >
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" :data-tone="editingId ? undefined : 'brand'"><icon-server-2 aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ editingId ? "编辑供应商" : "添加供应商" }}</span>
        <span v-if="editingName" class="dialogSubtitle">{{ editingName }}</span>
      </template>

      <div class="providerEditor">
        <div class="sectionHeader">
          <h3 class="sectionTitle">连接</h3>
        </div>

        <div class="fieldGrid">
          <div class="fieldItem">
            <label class="fieldLabel" for="providerNameInput">名称</label>
            <input
              id="providerNameInput"
              ref="nameInputRef"
              v-model.trim="formName"
              type="text"
              class="textInput"
              placeholder="例如：DeepSeek、本地 Ollama"
              autocomplete="off"
            />
          </div>

          <div class="fieldItem">
            <label class="fieldLabel" for="providerProtocolSelect">接口协议</label>
            <select
              id="providerProtocolSelect"
              v-model="formProtocol"
              class="selectInput"
              aria-describedby="providerProtocolHint"
            >
              <option v-for="option in protocolOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
            </select>
            <span id="providerProtocolHint" class="fieldHint">{{ protocolHint }}</span>
          </div>

          <div class="fieldItem fieldWide">
            <label class="fieldLabel" for="providerBaseUrlInput">Base URL</label>
            <input
              id="providerBaseUrlInput"
              v-model.trim="formBaseUrl"
              type="url"
              class="textInput"
              dir="ltr"
              :placeholder="formProtocol === 'anthropic' ? '例如：https://api.anthropic.com' : '例如：https://api.openai.com/v1 或 http://127.0.0.1:11434/v1'"
              autocomplete="off"
            />
          </div>

          <div class="fieldItem fieldWide">
            <label class="fieldLabel" for="providerApiKeyInput">API Key</label>
            <div class="passwordInputWrap">
              <input
                id="providerApiKeyInput"
                v-model="formApiKey"
                :type="showApiKey ? 'text' : 'password'"
                class="textInput withTrailingBtn"
                dir="ltr"
                :disabled="formClearApiKey"
                :placeholder="apiKeyPlaceholder"
                autocomplete="new-password"
              />
              <button
                type="button"
                class="iconBtn trailingIconBtn"
                :aria-label="showApiKey ? '隐藏 API Key' : '显示 API Key'"
                :disabled="formClearApiKey"
                @click="showApiKey = !showApiKey"
              >
                <icon-eye-off v-if="showApiKey" :size="16" aria-hidden="true" />
                <icon-eye v-else :size="16" aria-hidden="true" />
              </button>
            </div>
            <div v-if="editingHasKey" class="fieldFoot">
              <span class="fieldHint">{{ formClearApiKey ? "保存后会清空已存的 Key" : `已保存 ${editingKeyMasked}，留空则保持不变` }}</span>
              <button type="button" class="dangerBtn" :aria-pressed="formClearApiKey" @click="toggleClearApiKey">
                <icon-trash :size="16" aria-hidden="true" />
                <span>{{ formClearApiKey ? "撤销清空" : "清空已存 Key" }}</span>
              </button>
            </div>
          </div>
        </div>

        <div class="sectionHeader">
          <h3 class="sectionTitle">模型</h3>
          <span class="settingTag">{{ modelCountText }}</span>
          <button
            type="button"
            class="ghostBtn sectionAction"
            :disabled="fetchingRemote || !formBaseUrl.trim()"
            :aria-busy="fetchingRemote"
            @click="handleFetchRemoteModels"
          >
            <icon-refresh :size="16" :class="{ spinIcon: fetchingRemote }" aria-hidden="true" />
            <span>{{ fetchingRemote ? "正在获取…" : "从接口获取" }}</span>
          </button>
        </div>

        <div class="manualAddRow">
          <input
            v-model.trim="newModelId"
            type="text"
            class="textInput modelIdInput"
            dir="ltr"
            placeholder="模型 ID，如 deepseek-chat"
            aria-label="模型 ID"
            autocomplete="off"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <input
            v-model.trim="newModelLabel"
            type="text"
            class="textInput modelLabelInput"
            placeholder="显示名称（可选）"
            aria-label="模型显示名称"
            autocomplete="off"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <select v-if="!textOnlyProtocol" v-model="newModelType" class="selectInput modelTypeSelect" aria-label="模型类型">
            <option v-for="option in modelTypeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
          </select>
          <button type="button" class="secondaryBtn" :disabled="!newModelId.trim()" @click="handleAddManualModel">
            <icon-plus :size="16" aria-hidden="true" />
            <span>添加</span>
          </button>
        </div>

        <div v-if="remoteFetchError" class="alertBanner warningBanner" role="alert">
          <icon-alert-triangle :size="16" aria-hidden="true" />
          <span>{{ remoteFetchError }}</span>
        </div>

        <div v-if="showModelTools" class="modelTools">
          <div class="searchWrap">
            <icon-search class="searchIcon" :size="16" aria-hidden="true" />
            <input
              v-model.trim="modelFilterKeyword"
              type="search"
              class="textInput searchInput"
              placeholder="筛选模型"
              aria-label="筛选模型"
              autocomplete="off"
            />
          </div>
          <button type="button" class="ghostBtn" :disabled="!visibleModelRows.length" @click="toggleAllVisible">
            {{ allVisibleSelected ? "取消全选" : "全选" }}
          </button>
          <button v-if="hasUnselectedRows" type="button" class="ghostBtn" @click="remoteModels = []">只留已选</button>
        </div>

        <div v-if="visibleModelRows.length" class="modelList" role="list" aria-label="模型列表">
          <div
            v-for="row in visibleModelRows"
            :key="row.id"
            class="modelRow"
            :class="{ modelRowSelected: row.selected }"
            role="listitem"
          >
            <button
              type="button"
              class="modelToggle"
              :aria-pressed="row.selected"
              :title="row.selected ? '点击移除' : '点击添加'"
              @click="toggleModelRow(row)"
            >
              <icon-circle-check-filled v-if="row.selected" class="modelCheck" :size="16" aria-hidden="true" />
              <icon-circle v-else class="modelCheck" :size="16" aria-hidden="true" />
              <span class="modelName">{{ row.label }}</span>
              <span v-if="row.label !== row.id" class="modelId">{{ row.id }}</span>
            </button>
            <select
              v-if="row.selected && !textOnlyProtocol"
              :value="row.type"
              class="selectInput modelTypeSelect"
              :aria-label="`模型 ${row.id} 的类型`"
              @change="handleModelTypeChange(row.id, ($event.target as HTMLSelectElement).value)"
            >
              <option v-for="option in modelTypeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
            </select>
            <span v-else class="settingTag">{{ formatModelType(row.type) }}</span>
          </div>
        </div>
        <p v-else-if="modelRows.length" class="emptyHint">没有匹配的模型</p>
        <p v-else class="emptyHint">还没有模型：从接口获取，或手动输入模型 ID 添加</p>

        <div v-if="editorError" ref="editorErrorRef" class="alertBanner errorBanner" role="alert">
          <icon-alert-circle :size="16" aria-hidden="true" />
          <span>{{ editorError }}</span>
        </div>
      </div>

      <template #footer>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="busyAction" @click="closeEditor">取消</actionButton>
        <actionButton
          variant="ink"
          size="medium"
          compactTouch
          :loading="saving"
          :disabled="busyAction || !formName.trim() || !formBaseUrl.trim()"
          @click="handleSaveProvider"
        >
          {{ editingId ? "保存" : "添加" }}
        </actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconCircle,
  IconCircleCheckFilled,
  IconEdit,
  IconExternalLink,
  IconEye,
  IconEyeOff,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconServer2,
  IconTrash,
  IconX,
} from "@tabler/icons-vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { invalidateNodeModels } from "@coda/nodes-scaffold/nodeAi";
import { refreshAiModels } from "@/stores/settings";
import { isMobile } from "@/lib/platform";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";

type ModelType = "text" | "image" | "video" | "audio" | "embedding";
type ProviderProtocol = "openai" | "openaiCompletions" | "openaiResponses" | "anthropic";

const protocolOptions: { value: ProviderProtocol; label: string; hint: string }[] = [
  { value: "openai", label: "OpenAI 自适应", hint: "自动在 Chat Completions 与 Responses 之间探测并回退" },
  { value: "openaiResponses", label: "OpenAI Responses", hint: "只用 Responses 接口，仅支持文本模型" },
  { value: "openaiCompletions", label: "OpenAI Chat Completions", hint: "只用 Chat Completions 接口" },
  { value: "anthropic", label: "Anthropic Messages", hint: "Anthropic Messages 接口，仅支持文本模型" },
];

const modelTypeOptions: { value: ModelType; label: string }[] = [
  { value: "text", label: "文本" },
  { value: "image", label: "图片" },
  { value: "video", label: "视频" },
  { value: "audio", label: "音频" },
  { value: "embedding", label: "向量" },
];

// Magpie 官网的下载区，按系统列出安装包；在系统浏览器中打开。
const magpieSiteUrl = "https://usemagpie.ai/#get";

function formatProviderProtocol(protocol: ProviderProtocol): string {
  if (protocol === "anthropic") return "Anthropic";
  if (protocol === "openaiResponses") return "OpenAI Responses";
  if (protocol === "openaiCompletions") return "OpenAI Chat";
  return "OpenAI 自适应";
}

function formatModelType(type: ModelType): string {
  return modelTypeOptions.find(option => option.value === type)?.label ?? "文本";
}

interface ProviderModelItem {
  id: string;
  label: string;
  type: ModelType;
  streaming?: boolean;
  toolCalls?: boolean;
  contextWindow?: number;
  maxOutputTokens?: number;
  reasoningLevels?: ThinkingLevel[];
}

interface OfflineProviderView {
  id: string;
  name: string;
  protocol: ProviderProtocol;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: ProviderModelItem[];
  createdAt: number;
  updatedAt: number;
}

// 弹窗里的模型列表：已选的模型与接口返回但未选的模型合在一张表里，勾选即添加、取消即移除。
interface ModelRow {
  id: string;
  label: string;
  type: ModelType;
  selected: boolean;
}

const desktopHeaders: Record<string, string> = {
  "Content-Type": "application/json",
  "x-coda-desktop": "1",
  "x-coda-workspace": "1",
};

const loading = ref(false);
const saving = ref(false);
const fetchingRemote = ref(false);
const errorMessage = ref("");
const editorError = ref("");
const editorErrorRef = ref<HTMLElement | null>(null);
const remoteFetchError = ref("");

const providers = ref<OfflineProviderView[]>([]);
// 卡片外只列前三个模型，完整列表在编辑弹窗里。
const previewModelCount = 3;
const togglingId = ref("");
const confirmingRemoveId = ref("");
const removingId = ref("");

const editorVisible = ref(false);
const editingId = ref("");
const editingName = ref("");
const editingHasKey = ref(false);
const editingKeyMasked = ref("");

const nameInputRef = ref<HTMLInputElement | null>(null);
const formName = ref("");
const formProtocol = ref<ProviderProtocol>("openai");
const textOnlyProtocol = computed(() => formProtocol.value === "anthropic" || formProtocol.value === "openaiResponses");
const formBaseUrl = ref("");
const formApiKey = ref("");
const formClearApiKey = ref(false);
const showApiKey = ref(false);
const formModels = ref<ProviderModelItem[]>([]);

const newModelId = ref("");
const newModelLabel = ref("");
const newModelType = ref<ModelType>("text");

const remoteModels = ref<ProviderModelItem[]>([]);
const modelFilterKeyword = ref("");
let editorSessionId = 0;
let fetchAbortController: AbortController | null = null;

const protocolHint = computed(() => protocolOptions.find(option => option.value === formProtocol.value)?.hint ?? "");

const apiKeyPlaceholder = computed(() => {
  if (formClearApiKey.value) return "保存后将清空已存的 API Key";
  if (editingId.value && editingHasKey.value) return "留空保持不变";
  return "输入 API Key（本地免密服务可留空）";
});

// 接口返回过模型时按接口顺序列出（勾选不挪位置），只在本地手动添加的排在最前。
const modelRows = computed<ModelRow[]>(() => {
  const picked = new Map(formModels.value.map(m => [m.id, m]));
  const remoteIds = new Set(remoteModels.value.map(m => m.id));
  const manualRows = formModels.value
    .filter(m => !remoteIds.has(m.id))
    .map(m => ({ id: m.id, label: m.label || m.id, type: m.type, selected: true }));
  const remoteRows = remoteModels.value.map(rm => {
    const chosen = picked.get(rm.id);
    return chosen
      ? { id: chosen.id, label: chosen.label || chosen.id, type: chosen.type, selected: true }
      : { id: rm.id, label: rm.label || rm.id, type: rm.type || "text", selected: false };
  });
  return [...manualRows, ...remoteRows];
});

const visibleModelRows = computed(() => {
  const keyword = modelFilterKeyword.value.toLowerCase();
  if (!keyword) return modelRows.value;
  return modelRows.value.filter(row => row.id.toLowerCase().includes(keyword) || row.label.toLowerCase().includes(keyword));
});

const allVisibleSelected = computed(() => visibleModelRows.value.length > 0 && visibleModelRows.value.every(row => row.selected));
const hasUnselectedRows = computed(() => modelRows.value.some(row => !row.selected));
// ACT: 模型少于这个数时不显示筛选与全选，列表一眼能看完；以后按实际使用再调。
const modelToolsThreshold = 8;
const showModelTools = computed(() => remoteModels.value.length > 0 || formModels.value.length > modelToolsThreshold);
const modelCountText = computed(() =>
  remoteModels.value.length ? `已选 ${formModels.value.length} / ${modelRows.value.length}` : `${formModels.value.length} 个`,
);

const busyAction = computed(() => saving.value || Boolean(togglingId.value) || Boolean(removingId.value));

const isProviderBusy = (_id: string): boolean => busyAction.value;

const notifyProvidersChanged = async () => {
  invalidateNodeModels("language");
  invalidateNodeModels("media");
  await refreshAiModels().catch(() => {});
  window.dispatchEvent(new CustomEvent("coda:providers-updated"));
};

const openMagpieSite = () => {
  window.open(magpieSiteUrl, "_blank", "noopener,noreferrer");
};

const loadProviders = async () => {
  loading.value = true;
  errorMessage.value = "";
  try {
    const res = await fetch("/api/desktop/providers/list", {
      method: "GET",
      headers: desktopHeaders,
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "加载供应商列表失败");
    }
    providers.value = Array.isArray(json.data) ? json.data : [];
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "加载供应商列表失败";
  } finally {
    loading.value = false;
  }
};

const stopRemoteFetch = () => {
  fetchAbortController?.abort();
  fetchAbortController = null;
  fetchingRemote.value = false;
};

const resetEditorState = () => {
  editorSessionId += 1;
  stopRemoteFetch();
  editingId.value = "";
  editingName.value = "";
  editingHasKey.value = false;
  editingKeyMasked.value = "";
  formName.value = "";
  formProtocol.value = "openai";
  formBaseUrl.value = "";
  formApiKey.value = "";
  formClearApiKey.value = false;
  showApiKey.value = false;
  formModels.value = [];
  newModelId.value = "";
  newModelLabel.value = "";
  newModelType.value = "text";
  remoteModels.value = [];
  modelFilterKeyword.value = "";
  remoteFetchError.value = "";
  editorError.value = "";
};

const showEditorError = async (message: string) => {
  editorError.value = message;
  await nextTick();
  editorErrorRef.value?.scrollIntoView({ block: "nearest" });
};

const openCreateEditor = () => {
  if (busyAction.value) return;
  resetEditorState();
  editorVisible.value = true;
};

const openEditEditor = (item: OfflineProviderView) => {
  if (busyAction.value) return;
  resetEditorState();
  editingId.value = item.id;
  editingName.value = item.name;
  editingHasKey.value = item.hasApiKey;
  editingKeyMasked.value = item.apiKeyMasked;
  formName.value = item.name;
  formProtocol.value = item.protocol ?? "openai";
  formBaseUrl.value = item.baseUrl;
  formModels.value = (item.models || []).map(m => ({
    id: m.id,
    label: m.label || m.id,
    type: m.type || "text",
    ...(m.streaming !== undefined ? { streaming: m.streaming } : {}),
    ...(m.toolCalls !== undefined ? { toolCalls: m.toolCalls } : {}),
    ...(m.contextWindow !== undefined ? { contextWindow: m.contextWindow } : {}),
    ...(m.maxOutputTokens !== undefined ? { maxOutputTokens: m.maxOutputTokens } : {}),
    ...(m.reasoningLevels?.length ? { reasoningLevels: m.reasoningLevels } : {}),
  }));
  editorVisible.value = true;
};

// 关闭时先停掉拉取；表单等关闭动画结束再清空，避免内容在动画里闪掉。
const forceCloseEditor = () => {
  stopRemoteFetch();
  editorVisible.value = false;
};

const closeEditor = () => {
  if (busyAction.value) return;
  forceCloseEditor();
};

const handleBeforeClose = (done: () => void) => {
  if (busyAction.value) return;
  stopRemoteFetch();
  done();
};

const handleEditorClosed = () => {
  if (!editorVisible.value) resetEditorState();
};

const toggleClearApiKey = () => {
  formClearApiKey.value = !formClearApiKey.value;
  if (formClearApiKey.value) formApiKey.value = "";
};

// Anthropic Messages 与固定 OpenAI Responses 只承载文本，切换后已选模型统一按文本处理。
watch(formProtocol, protocol => {
  if (protocol !== "anthropic" && protocol !== "openaiResponses") return;
  newModelType.value = "text";
  formModels.value = formModels.value.map(m => ({ ...m, type: "text" }));
});

watch([formBaseUrl, formProtocol], () => {
  stopRemoteFetch();
  remoteModels.value = [];
  remoteFetchError.value = "";
});

const addModels = (rows: ModelRow[]) => {
  const chosen = new Set(formModels.value.map(m => m.id));
  const additions = rows
    .filter(row => !chosen.has(row.id))
    .map(row => ({ id: row.id, label: row.label || row.id, type: textOnlyProtocol.value ? "text" as const : row.type }));
  formModels.value = [...formModels.value, ...additions];
};

const removeModels = (ids: string[]) => {
  const removing = new Set(ids);
  formModels.value = formModels.value.filter(m => !removing.has(m.id));
};

const toggleModelRow = (row: ModelRow) => {
  if (row.selected) removeModels([row.id]);
  else addModels([row]);
};

const toggleAllVisible = () => {
  if (allVisibleSelected.value) removeModels(visibleModelRows.value.map(row => row.id));
  else addModels(visibleModelRows.value.filter(row => !row.selected));
};

const handleAddManualModel = (): boolean => {
  const id = newModelId.value.trim();
  if (!id) return true;
  if (/[\s,]/.test(id)) {
    void showEditorError("模型 ID 不能包含空格或逗号");
    return false;
  }
  const label = newModelLabel.value.trim() || id;
  const type: ModelType = textOnlyProtocol.value ? "text" : newModelType.value;
  formModels.value = formModels.value.some(m => m.id === id)
    ? formModels.value.map(m => (m.id === id ? { ...m, label, type } : m))
    : [...formModels.value, { id, label, type }];
  newModelId.value = "";
  newModelLabel.value = "";
  editorError.value = "";
  return true;
};

const handleModelTypeChange = (modelId: string, rawType: string) => {
  const type = modelTypeOptions.find(option => option.value === rawType)?.value ?? "text";
  formModels.value = formModels.value.map(m => (m.id === modelId ? { ...m, type } : m));
};

const handleFetchRemoteModels = async () => {
  const baseUrl = formBaseUrl.value.trim();
  if (!baseUrl) return;
  const currentSession = editorSessionId;
  fetchAbortController?.abort();
  const controller = new AbortController();
  fetchAbortController = controller;
  fetchingRemote.value = true;
  remoteFetchError.value = "";
  try {
    const payload: Record<string, unknown> = { baseUrl, protocol: formProtocol.value };
    if (editingId.value) {
      payload.id = editingId.value;
    }
    if (formClearApiKey.value) {
      payload.clearApiKey = true;
    } else if (formApiKey.value.trim()) {
      payload.apiKey = formApiKey.value.trim();
    }
    const res = await fetch("/api/desktop/providers/fetchModels", {
      method: "POST",
      headers: desktopHeaders,
      body: JSON.stringify(payload),
      signal: controller.signal,
    });
    if (currentSession !== editorSessionId) return;
    const json = await res.json().catch(() => null);
    if (currentSession !== editorSessionId) return;
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "从接口获取模型失败，请检查 Base URL 或 API Key");
    }
    const list: ProviderModelItem[] = Array.isArray(json.data) ? json.data : [];
    remoteModels.value = list;
    if (list.length === 0) {
      remoteFetchError.value = "接口未返回任何模型，请手动输入模型 ID 添加。";
    }
  } catch (err) {
    if (controller.signal.aborted || currentSession !== editorSessionId) return;
    remoteFetchError.value = err instanceof Error ? err.message : "从接口获取模型失败，请检查网络或配置";
  } finally {
    if (fetchAbortController === controller) {
      fetchAbortController = null;
      fetchingRemote.value = false;
    }
  }
};

const handleSaveProvider = async () => {
  if (busyAction.value) return;
  const name = formName.value.trim();
  const baseUrl = formBaseUrl.value.trim();
  if (!name || !baseUrl) {
    void showEditorError("请填写名称与 Base URL");
    return;
  }
  if (newModelId.value.trim() && !handleAddManualModel()) return;

  const currentSession = editorSessionId;
  saving.value = true;
  editorError.value = "";
  try {
    const payload: Record<string, unknown> = {
      name,
      protocol: formProtocol.value,
      baseUrl,
      ...(editingId.value ? {} : { enabled: true }),
      models: formModels.value.map(m => ({
        id: m.id,
        label: m.label || m.id,
        type: m.type,
        ...(m.streaming !== undefined ? { streaming: m.streaming } : {}),
        ...(m.toolCalls !== undefined ? { toolCalls: m.toolCalls } : {}),
        ...(m.contextWindow !== undefined ? { contextWindow: m.contextWindow } : {}),
        ...(m.maxOutputTokens !== undefined ? { maxOutputTokens: m.maxOutputTokens } : {}),
        ...(m.reasoningLevels?.length ? { reasoningLevels: m.reasoningLevels } : {}),
      })),
    };
    if (editingId.value) {
      payload.id = editingId.value;
    }
    if (formClearApiKey.value) {
      payload.clearApiKey = true;
    } else if (formApiKey.value.trim()) {
      payload.apiKey = formApiKey.value.trim();
    }

    const res = await fetch("/api/desktop/providers/save", {
      method: "POST",
      headers: desktopHeaders,
      body: JSON.stringify(payload),
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "保存供应商失败");
    }

    if (currentSession === editorSessionId) {
      forceCloseEditor();
    }
    await loadProviders();
    await notifyProvidersChanged();
  } catch (err) {
    if (currentSession === editorSessionId) {
      void showEditorError(err instanceof Error ? err.message : "保存供应商失败");
    }
  } finally {
    saving.value = false;
  }
};

const handleToggleEnabled = async (item: OfflineProviderView) => {
  if (isProviderBusy(item.id)) return;
  togglingId.value = item.id;
  errorMessage.value = "";
  const nextEnabled = !item.enabled;
  try {
    const res = await fetch("/api/desktop/providers/save", {
      method: "POST",
      headers: desktopHeaders,
      body: JSON.stringify({
        id: item.id,
        enabled: nextEnabled,
      }),
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "更新启用状态失败");
    }
    item.enabled = nextEnabled;
    await notifyProvidersChanged();
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "更新启用状态失败";
  } finally {
    togglingId.value = "";
  }
};

const handleConfirmRemove = async (id: string) => {
  if (isProviderBusy(id)) return;
  removingId.value = id;
  errorMessage.value = "";
  try {
    const res = await fetch("/api/desktop/providers/remove", {
      method: "POST",
      headers: desktopHeaders,
      body: JSON.stringify({ id }),
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "删除供应商失败");
    }
    if (editingId.value === id) {
      forceCloseEditor();
    }
    confirmingRemoveId.value = "";
    await loadProviders();
    await notifyProvidersChanged();
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "删除供应商失败";
  } finally {
    removingId.value = "";
  }
};

onMounted(() => {
  void loadProviders();
});

onBeforeUnmount(() => {
  stopRemoteFetch();
});
</script>

<style lang="scss" scoped>
// 编辑弹窗挂到 body 下，不在 .providersPanel 里；两处共用的控件样式写在一起。
.providersPanel,
.providerEditor {
  .alertBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    span {
      flex: 1;
      min-width: 0;
      overflow-wrap: anywhere;
    }

    &.errorBanner {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &.warningBanner {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
  }

  .rowTitleGroup {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .textInput,
  .selectInput {
    width: 100%;
    min-width: 0;
    min-height: var(--uiSpace32);
    padding: var(--uiSpace6) var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    caret-color: var(--uiBrand);
    font: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus,
    &:focus-visible {
      outline: none;
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .primaryBtn,
  .secondaryBtn,
  .dangerBtn,
  .ghostBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    gap: var(--uiSpace6);
    min-height: var(--uiSpace32);
    padding: var(--uiSpace6) var(--uiSpace16);
    border: 0;
    border-radius: var(--uiRadiusFull);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    white-space: nowrap;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:active:not(:disabled) {
      transform: scale(0.97);
    }

    &:focus-visible {
      outline: none;
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .primaryBtn {
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);

    &:hover:not(:disabled) {
      background: var(--uiInkFillHover);
    }

    &:active:not(:disabled),
    &:focus-visible:not(:disabled) {
      background: var(--uiInkFillPressed);
    }
  }

  .secondaryBtn {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiBrandTintStrong);
    }
  }

  .dangerBtn {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    svg {
      color: var(--uiDangerIcon);
    }

    &:hover:not(:disabled),
    &:focus-visible:not(:disabled) {
      background: var(--uiDangerTintHover);
    }
  }

  .ghostBtn {
    background: transparent;
    color: var(--uiTextSecondary);

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .iconBtn,
  .dangerIconBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: var(--uiSpace32);
    aspect-ratio: 1;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:focus-visible {
      outline: none;
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .iconBtn {
    background: transparent;
    color: var(--uiTextSecondary);

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .dangerIconBtn {
    background: var(--uiDangerTint);
    color: var(--uiDangerIcon);

    &:hover:not(:disabled),
    &:focus-visible:not(:disabled) {
      background: var(--uiDangerTintHover);
    }
  }

  .spinIcon {
    animation: providerSpin 1s linear infinite;
  }
}

.providersPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  width: 100%;
  min-width: 0;
  color: var(--uiTextPrimary);

  .loadingState,
  .emptyState {
    margin: 0;
    padding: var(--uiSpace8) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  // 自定义供应商各自一张 fillSubtle 底板卡片，统一 12px 圆角与 12px 间距（§5、§11.7）。
  .providerList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    min-width: 0;
    padding-top: var(--uiSpace8);

    .providerRow {
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: var(--uiSurfaceRim);

      & + .providerRow { border-top: 0; }

      // 卡片底已是 fillSubtle，卡内按钮悬停要深一档才看得出。
      .iconBtn,
      .ghostBtn {
        &:hover:not(:disabled) { background: var(--uiFillDefault); }
      }

      &.providerDisabled {
        .settingRowText,
        .providerModels {
          opacity: 0.5;
        }
      }

      .settingRowDesc {
        font-family: var(--uiFontMono);
      }

      .providerModels {
        flex: 0 0 100%;
        min-width: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        overflow-wrap: anywhere;
      }
    }
  }

  .switchBtn {
    position: relative;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    width: 36px;
    padding: var(--uiSpace2);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      box-shadow var(--uiDurationFast) var(--uiEaseStandard);

    .switchThumb {
      width: var(--uiSpace16);
      aspect-ratio: 1;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBorderControl);
      transform: scale(0.75);
      transition: transform var(--uiDurationInstant) var(--uiEaseStandard),
        background-color var(--uiDurationInstant) var(--uiEaseStandard);
    }

    &.switchOn {
      background: var(--uiBrand);
      box-shadow: none;

      .switchThumb {
        background: var(--uiTextOnBrand);
        transform: translateX(var(--uiSpace16));
      }

      &:focus-visible:not(:disabled) {
        background: var(--uiBrandFillPressed);
      }
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }
}

// 编辑弹窗正文：「连接」两列表单，「模型」一张可勾选的列表，只有弹窗正文滚动。
.providerEditor {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  color: var(--uiTextPrimary);

  .sectionHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
    margin-top: var(--uiSpace12);

    &:first-child { margin-top: 0; }

    .sectionTitle {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      line-height: var(--uiLineLabel);
    }

    .sectionAction {
      margin-left: auto;
    }
  }

  .fieldGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    align-items: start;
    gap: var(--uiSpace12);
    min-width: 0;

    .fieldWide { grid-column: 1 / -1; }
  }

  .fieldItem {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    min-width: 0;
  }

  .fieldLabel {
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 500;
    color: var(--uiTextSecondary);
  }

  .fieldHint {
    min-width: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .fieldFoot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .passwordInputWrap {
    position: relative;
    display: flex;
    align-items: center;
    min-width: 0;

    .withTrailingBtn {
      padding-right: var(--uiSpace40);
    }

    .trailingIconBtn {
      position: absolute;
      right: var(--uiSpace2);
    }
  }

  .modelTypeSelect {
    flex: 0 0 auto;
    width: auto;
  }

  .manualAddRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .modelIdInput { flex: 2 1 160px; }
    .modelLabelInput { flex: 1 1 120px; }
  }

  .modelTools {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .searchWrap {
      position: relative;
      display: flex;
      align-items: center;
      flex: 1 1 180px;
      min-width: 0;

      .searchIcon {
        position: absolute;
        left: var(--uiSpace12);
        color: var(--uiTextTertiary);
        pointer-events: none;
      }

      .searchInput {
        padding-left: calc(var(--uiSpace12) + var(--uiSpace16) + var(--uiSpace6));
      }
    }
  }

  // 行规格同菜单（§11.3 对话框内的列表）：高 34、左右 9、悬停圆角 12、相邻行 2px 间隙、单激活高亮互斥。
  .modelList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;

    &:has(.modelRow:hover) .modelRow:focus-within:not(:hover) {
      background: transparent;
    }

    .modelRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      padding: 0 var(--uiMenuItemPaddingX);
      border-radius: var(--uiRadiusMd);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-within {
        background: var(--uiFillDefault);
      }

      .modelToggle {
        display: flex;
        align-items: center;
        flex: 1;
        gap: var(--uiSpace8);
        min-width: 0;
        min-height: 34px;
        padding: 0;
        border: 0;
        background: none;
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        text-align: left;
        cursor: pointer;

        &:focus-visible { outline: none; }
      }

      .modelCheck {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
      }

      .modelName {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .modelId {
        flex: 1 1 0;
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      // 行内的类型下拉做成无底的文字下拉，悬停才显底，不和输入框抢视线。
      .modelTypeSelect {
        min-height: 28px;
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        &:hover:not(:disabled) { background: var(--uiFillStrong); }
      }

      &.modelRowSelected {
        .modelToggle { color: var(--uiTextPrimary); }
        .modelCheck { color: var(--uiBrand); }
      }
    }
  }

  .emptyHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

@media (max-width: 640px) {
  .providerEditor {
    .fieldGrid { grid-template-columns: minmax(0, 1fr); }

    .modelList .modelRow .modelToggle { min-height: 44px; }
  }
}

@keyframes providerSpin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .providersPanel .spinIcon,
  .providerEditor .spinIcon {
    animation: none;
  }
}
</style>

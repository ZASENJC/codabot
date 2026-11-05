<template>
  <div class="providersPanel" :aria-busy="loading">
    <div class="panelHeader">
      <button
        type="button"
        class="primaryBtn"
        :disabled="saving || (editorVisible && !editingId)"
        @click="openCreateEditor"
      >
        <icon-plus :size="16" aria-hidden="true" />
        <span>添加供应商</span>
      </button>
    </div>

    <div v-if="errorMessage" class="alertBanner errorBanner" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ errorMessage }}</span>
      <button
        type="button"
        class="iconBtn"
        aria-label="关闭错误提示"
        @click="errorMessage = ''"
      >
        <icon-x :size="14" aria-hidden="true" />
      </button>
    </div>

    <section v-if="editorVisible" class="editorCard" aria-label="编辑供应商">
      <div class="editorHeader">
        <h3 class="editorTitle">{{ editingId ? "编辑供应商" : "新建供应商" }}</h3>
        <button
          type="button"
          class="iconBtn"
          :disabled="saving"
          aria-label="关闭编辑表单"
          @click="closeEditor"
        >
          <icon-x :size="16" aria-hidden="true" />
        </button>
      </div>

      <section v-if="!editingId" class="magpieRecommend" aria-labelledby="magpieRecommendTitle">
        <div class="magpieRecommendText">
          <h4 id="magpieRecommendTitle" class="magpieRecommendTitle">
            <span>推荐：Magpie 本地代理</span>
            <span class="recommendTag">推荐</span>
          </h4>
          <p class="magpieRecommendDesc">接入本机地址即可使用 Magpie 中的全部模型。</p>
        </div>
        <button
          type="button"
          class="primaryBtn"
          :disabled="busyAction || fetchingRemote"
          :aria-busy="connectingMagpie"
          @click="connectMagpie"
        >
          <icon-plug-connected :size="16" aria-hidden="true" />
          <span>{{ connectingMagpie ? "正在连接 Magpie…" : "一键接入 Magpie" }}</span>
        </button>
      </section>

      <div class="formGrid">
        <div class="fieldItem">
          <label class="fieldLabel" for="providerNameInput">供应商名称</label>
          <input
            id="providerNameInput"
            ref="nameInputRef"
            v-model.trim="formName"
            type="text"
            class="textInput"
            placeholder="例如：DeepSeek、OpenAI、本地 Ollama"
            autocomplete="off"
          />
        </div>

        <div class="fieldItem">
          <label class="fieldLabel" for="providerProtocolSelect">接口协议</label>
          <select id="providerProtocolSelect" v-model="formProtocol" class="selectInput">
            <option value="openai">OpenAI 兼容</option>
            <option value="anthropic">Anthropic Messages（仅文本）</option>
          </select>
        </div>

        <div class="fieldItem">
          <label class="fieldLabel" for="providerBaseUrlInput">Base URL</label>
          <input
            id="providerBaseUrlInput"
            v-model.trim="formBaseUrl"
            type="url"
            class="textInput"
            :placeholder="formProtocol === 'anthropic' ? '例如：https://api.anthropic.com' : '例如：https://api.openai.com/v1 或 http://127.0.0.1:11434/v1'"
            autocomplete="off"
          />
        </div>

        <div class="fieldItem fullWidth">
          <div class="fieldLabelRow">
            <label class="fieldLabel" for="providerApiKeyInput">API Key</label>
            <button
              v-if="editingHasKey"
              type="button"
              class="clearKeyToggle"
              :class="{ clearKeyActive: formClearApiKey }"
              @click="toggleClearApiKey"
            >
              <icon-trash :size="13" aria-hidden="true" />
              <span>{{ formClearApiKey ? "将清空已存 Key（点击取消）" : "清空已存 Key" }}</span>
            </button>
          </div>
          <div class="passwordInputWrap">
            <input
              id="providerApiKeyInput"
              v-model="formApiKey"
              :type="showApiKey ? 'text' : 'password'"
              class="textInput withTrailingBtn"
              :disabled="formClearApiKey"
              :placeholder="apiKeyPlaceholder"
              autocomplete="new-password"
            />
            <button
              type="button"
              class="trailingIconBtn"
              :aria-label="showApiKey ? '隐藏 API Key' : '显示 API Key'"
              :disabled="formClearApiKey"
              @click="showApiKey = !showApiKey"
            >
              <icon-eye-off v-if="showApiKey" :size="16" aria-hidden="true" />
              <icon-eye v-else :size="16" aria-hidden="true" />
            </button>
          </div>
        </div>
      </div>

      <div class="modelsSection">
        <div class="modelsSectionHeader">
          <div class="modelsTitleWrap">
            <span class="fieldLabel">可用模型配置</span>
            <span class="modelCountTag">{{ formModels.length }} 个</span>
          </div>
          <button
            type="button"
            class="secondaryBtn"
            :disabled="fetchingRemote || !formBaseUrl.trim()"
            :aria-busy="fetchingRemote"
            @click="handleFetchRemoteModels"
          >
            <icon-refresh :size="15" :class="{ spinIcon: fetchingRemote }" aria-hidden="true" />
            <span>{{ fetchingRemote ? "正在获取…" : "从接口获取模型" }}</span>
          </button>
        </div>

        <div class="manualAddRow">
          <input
            v-model.trim="newModelId"
            type="text"
            class="textInput modelIdInput"
            placeholder="模型 ID（如 gpt-4o、deepseek-chat）"
            aria-label="模型 ID"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <input
            v-model.trim="newModelLabel"
            type="text"
            class="textInput modelLabelInput"
            placeholder="显示名称（可选，默认同 ID）"
            aria-label="模型显示名称"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <select v-model="newModelType" class="selectInput modelTypeSelect" aria-label="模型类型" :disabled="formProtocol === 'anthropic'">
            <option value="text">文本</option>
            <option value="image">图片</option>
            <option value="video">视频</option>
            <option value="audio">音频</option>
            <option value="embedding">向量</option>
          </select>
          <button
            type="button"
            class="secondaryBtn"
            :disabled="!newModelId.trim()"
            @click="handleAddManualModel"
          >
            <icon-plus :size="15" aria-hidden="true" />
            <span>添加模型</span>
          </button>
        </div>

        <div v-if="remoteFetchError" class="alertBanner warningBanner" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ remoteFetchError }}</span>
        </div>

        <div v-if="remoteModels.length > 0" class="remoteModelsBox">
          <div class="remoteBoxHeader">
            <span class="remoteTitle">接口返回的模型（点击添加/移除，共 {{ filteredRemoteModels.length }} 个）</span>
            <div class="remoteActions">
              <input
                v-model.trim="remoteFilterKeyword"
                type="text"
                class="textInput compactInput"
                placeholder="筛选远端模型…"
                aria-label="筛选远端模型"
              />
              <button
                type="button"
                class="ghostBtn compactBtn"
                @click="addAllFilteredRemoteModels"
              >
                全选添加
              </button>
              <button
                type="button"
                class="iconBtn"
                aria-label="收起远端模型列表"
                @click="remoteModels = []"
              >
                <icon-x :size="14" aria-hidden="true" />
              </button>
            </div>
          </div>
          <div class="remoteChipsList">
            <button
              v-for="rm in filteredRemoteModels"
              :key="rm.id"
              type="button"
              class="remoteModelChip"
              :class="{ chipSelected: isModelSelected(rm.id) }"
              @click="toggleRemoteModel(rm)"
            >
              <icon-check v-if="isModelSelected(rm.id)" :size="13" aria-hidden="true" />
              <icon-plus v-else :size="13" aria-hidden="true" />
              <span class="chipId">{{ rm.id }}</span>
              <span class="chipType">{{ formatModelType(rm.type) }}</span>
            </button>
          </div>
        </div>

        <div v-if="formModels.length > 0" class="configuredModelsList">
          <div
            v-for="item in formModels"
            :key="item.id"
            class="configuredModelItem"
          >
            <div class="modelItemMain">
              <span class="modelItemLabel">{{ item.label || item.id }}</span>
              <span v-if="item.label && item.label !== item.id" class="modelItemId">{{ item.id }}</span>
              <span class="modelTypeBadge">{{ formatModelType(item.type) }}</span>
            </div>
            <div class="modelItemActions">
              <select
                :value="item.type"
                class="selectInput miniSelect"
                :disabled="formProtocol === 'anthropic'"
                :aria-label="`修改模型 ${item.id} 的类型`"
                @change="handleModelTypeChange(item.id, ($event.target as HTMLSelectElement).value)"
              >
                <option value="text">文本</option>
                <option value="image">图片</option>
                <option value="video">视频</option>
                <option value="audio">音频</option>
                <option value="embedding">向量</option>
              </select>
              <button
                type="button"
                class="dangerBtn compactIconBtn"
                :aria-label="`移除模型 ${item.id}`"
                @click="removeConfiguredModel(item.id)"
              >
                <icon-trash :size="13" aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
        <div v-else class="emptyModelsHint">
          暂未添加模型
        </div>
      </div>

      <div class="editorFooter">
        <button
          type="button"
          class="secondaryBtn"
          :disabled="busyAction"
          @click="closeEditor"
        >
          取消
        </button>
        <button
          type="button"
          class="primaryBtn"
          :disabled="busyAction || !formName.trim() || !formBaseUrl.trim()"
          :aria-busy="saving"
          @click="handleSaveProvider"
        >
          <icon-check :size="16" aria-hidden="true" />
          <span>{{ saving ? "保存中…" : "保存供应商" }}</span>
        </button>
      </div>
    </section>

    <div v-if="loading" class="loadingState" role="status" aria-live="polite">
      <span>正在加载供应商配置…</span>
    </div>

    <div v-else-if="providers.length === 0 && !editorVisible" class="emptyState">
      <div class="emptyIconWrap">
        <icon-server :size="26" aria-hidden="true" />
      </div>
      <p class="emptyTitle">尚未配置自定义供应商</p>
      <button type="button" class="primaryBtn" @click="openCreateEditor">
        <icon-plus :size="16" aria-hidden="true" />
        <span>立即添加</span>
      </button>
    </div>

    <div v-else class="providerCardsList" role="list" aria-label="自定义供应商列表">
      <article
        v-for="item in providers"
        :key="item.id"
        class="providerCard"
        :class="{ cardDisabled: !item.enabled }"
        role="listitem"
      >
        <div class="cardTopRow">
          <div class="cardTitleGroup">
            <h3 class="providerName">{{ item.name }}</h3>
            <span class="keyStatusBadge" :class="{ hasKeyBadge: item.hasApiKey }">
              {{ item.hasApiKey ? `Key: ${item.apiKeyMasked}` : "免密 / 未设 Key" }}
            </span>
          </div>

          <div class="cardControls">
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
              class="secondaryBtn compactBtn"
              :disabled="isProviderBusy(item.id)"
              :aria-label="`编辑供应商 ${item.name}`"
              @click="openEditEditor(item)"
            >
              <icon-edit :size="14" aria-hidden="true" />
              <span>编辑</span>
            </button>

            <template v-if="confirmingRemoveId === item.id">
              <button
                type="button"
                class="dangerBtn compactBtn"
                :disabled="isProviderBusy(item.id)"
                :aria-busy="removingId === item.id"
                @click="handleConfirmRemove(item.id)"
              >
                <icon-trash :size="14" aria-hidden="true" />
                <span>{{ removingId === item.id ? "删除中…" : "确认删除" }}</span>
              </button>
              <button
                type="button"
                class="ghostBtn compactBtn"
                :disabled="isProviderBusy(item.id)"
                @click="confirmingRemoveId = ''"
              >
                取消
              </button>
            </template>
            <button
              v-else
              type="button"
              class="dangerBtn compactBtn"
              :disabled="isProviderBusy(item.id)"
              :aria-label="`删除供应商 ${item.name}`"
              @click="confirmingRemoveId = item.id"
            >
              <icon-trash :size="14" aria-hidden="true" />
              <span>删除</span>
            </button>
          </div>
        </div>

        <div class="cardMetaRow">
          <span class="protocolBadge">{{ item.protocol === "anthropic" ? "Anthropic" : "OpenAI 兼容" }}</span>
          <span class="baseUrlText">{{ item.baseUrl }}</span>
        </div>

        <div class="cardModelsRow">
          <template v-if="item.models && item.models.length > 0">
            <span
              v-for="m in item.models"
              :key="m.id"
              class="modelBadge"
              :title="`${m.label} (${m.id})`"
            >
              <span class="badgeName">{{ m.label || m.id }}</span>
              <span class="badgeType">{{ formatModelType(m.type) }}</span>
            </span>
          </template>
          <span v-else class="noModelsText">未配置模型</span>
        </div>
      </article>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconCheck,
  IconEdit,
  IconEye,
  IconEyeOff,
  IconPlugConnected,
  IconPlus,
  IconRefresh,
  IconServer,
  IconTrash,
  IconX,
} from "@tabler/icons-vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { invalidateNodeModels } from "@coda/nodes-scaffold/nodeAi";
import { refreshAiModels } from "@/stores/settings";

type ModelType = "text" | "image" | "video" | "audio" | "embedding";
type ProviderProtocol = "openai" | "anthropic";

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

const desktopHeaders: Record<string, string> = {
  "Content-Type": "application/json",
  "x-coda-desktop": "1",
  "x-coda-workspace": "1",
};

const loading = ref(false);
const saving = ref(false);
const fetchingRemote = ref(false);
const errorMessage = ref("");
const remoteFetchError = ref("");

const providers = ref<OfflineProviderView[]>([]);
const togglingId = ref("");
const confirmingRemoveId = ref("");
const removingId = ref("");

const editorVisible = ref(false);
const editingId = ref("");
const editingHasKey = ref(false);
const editingKeyMasked = ref("");
const editingEnabled = ref(true);

const nameInputRef = ref<HTMLInputElement | null>(null);
const formName = ref("");
const formProtocol = ref<ProviderProtocol>("openai");
const formBaseUrl = ref("");
const formApiKey = ref("");
const formClearApiKey = ref(false);
const showApiKey = ref(false);
const formModels = ref<ProviderModelItem[]>([]);

const newModelId = ref("");
const newModelLabel = ref("");
const newModelType = ref<ModelType>("text");

const remoteModels = ref<ProviderModelItem[]>([]);
const remoteFilterKeyword = ref("");
const connectingMagpie = ref(false);
// Magpie 默认在本机 3425 端口提供 OpenAI 兼容接口（对话、图片、视频、语音），本机调用无需 Key。
const magpieBaseUrl = "http://127.0.0.1:3425/v1";
let editorSessionId = 0;
let fetchAbortController: AbortController | null = null;

const apiKeyPlaceholder = computed(() => {
  if (formClearApiKey.value) {
    return "保存后将清空已存的 API Key";
  }
  if (editingId.value && editingHasKey.value) {
    return `已保存（${editingKeyMasked.value}），留空保持不变`;
  }
  return "输入 API Key（本地免密服务可留空）";
});

const filteredRemoteModels = computed(() => {
  const kw = remoteFilterKeyword.value.trim().toLowerCase();
  if (!kw) return remoteModels.value;
  return remoteModels.value.filter(
    m => m.id.toLowerCase().includes(kw) || m.label.toLowerCase().includes(kw),
  );
});

const formatModelType = (type: ModelType): string => {
  if (type === "image") return "图片";
  if (type === "video") return "视频";
  if (type === "audio") return "音频";
  if (type === "embedding") return "向量";
  return "文本";
};

const notifyProvidersChanged = async () => {
  invalidateNodeModels("language");
  invalidateNodeModels("media");
  await refreshAiModels().catch(() => {});
  window.dispatchEvent(new CustomEvent("coda:providers-updated"));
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

const resetEditorState = () => {
  editorSessionId += 1;
  fetchAbortController?.abort();
  fetchAbortController = null;
  fetchingRemote.value = false;
  editingId.value = "";
  editingHasKey.value = false;
  editingKeyMasked.value = "";
  editingEnabled.value = true;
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
  remoteFilterKeyword.value = "";
  remoteFetchError.value = "";
};

const openCreateEditor = async () => {
  if (busyAction.value) return;
  resetEditorState();
  editorVisible.value = true;
  await nextTick();
  nameInputRef.value?.focus();
};

const openEditEditor = async (item: OfflineProviderView) => {
  if (busyAction.value) return;
  resetEditorState();
  editingId.value = item.id;
  editingHasKey.value = item.hasApiKey;
  editingKeyMasked.value = item.apiKeyMasked;
  editingEnabled.value = item.enabled;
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
  await nextTick();
  nameInputRef.value?.focus();
};

const forceCloseEditor = () => {
  editorVisible.value = false;
  resetEditorState();
};

const closeEditor = () => {
  if (busyAction.value) return;
  forceCloseEditor();
};

const toggleClearApiKey = () => {
  formClearApiKey.value = !formClearApiKey.value;
  if (formClearApiKey.value) {
    formApiKey.value = "";
  }
};

const busyAction = computed(() => {
  return saving.value || Boolean(togglingId.value) || Boolean(removingId.value);
});

const isProviderBusy = (_id: string): boolean => {
  return busyAction.value;
};

// Anthropic Messages 只承载文本，切换后已选模型统一按文本处理。
watch(formProtocol, protocol => {
  if (protocol !== "anthropic") return;
  newModelType.value = "text";
  formModels.value = formModels.value.map(m => ({ ...m, type: "text" }));
});

watch([formBaseUrl, formProtocol], () => {
  fetchAbortController?.abort();
  fetchAbortController = null;
  fetchingRemote.value = false;
  remoteModels.value = [];
  remoteFetchError.value = "";
});

const isModelSelected = (modelId: string): boolean => {
  return formModels.value.some(m => m.id === modelId);
};

const handleAddManualModel = (): boolean => {
  const id = newModelId.value.trim();
  if (!id) return true;
  if (/[\s,]/.test(id)) {
    errorMessage.value = "模型 ID 不能包含空格或逗号";
    return false;
  }
  const label = newModelLabel.value.trim() || id;
  const type = newModelType.value;

  const existingIdx = formModels.value.findIndex(m => m.id === id);
  if (existingIdx >= 0) {
    const previous = formModels.value[existingIdx]!;
    formModels.value[existingIdx] = { ...previous, id, label, type };
  } else {
    formModels.value.push({ id, label, type });
  }
  newModelId.value = "";
  newModelLabel.value = "";
  return true;
};

const removeConfiguredModel = (modelId: string) => {
  formModels.value = formModels.value.filter(m => m.id !== modelId);
};

const handleModelTypeChange = (modelId: string, rawType: string) => {
  const validType: ModelType =
    rawType === "image" || rawType === "video" || rawType === "audio" || rawType === "embedding" ? rawType : "text";
  const target = formModels.value.find(m => m.id === modelId);
  if (target) {
    target.type = validType;
  }
};

const toggleRemoteModel = (rm: ProviderModelItem) => {
  if (isModelSelected(rm.id)) {
    removeConfiguredModel(rm.id);
  } else {
    formModels.value.push({
      id: rm.id,
      label: rm.label || rm.id,
      type: rm.type || "text",
    });
  }
};

const addAllFilteredRemoteModels = () => {
  for (const rm of filteredRemoteModels.value) {
    if (!isModelSelected(rm.id)) {
      formModels.value.push({
        id: rm.id,
        label: rm.label || rm.id,
        type: rm.type || "text",
      });
    }
  }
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
    remoteFetchError.value =
      err instanceof Error ? err.message : "从接口获取模型失败，请检查网络或配置";
  } finally {
    if (fetchAbortController === controller) {
      fetchAbortController = null;
      fetchingRemote.value = false;
    }
  }
};

// 预填 Magpie 本机地址并拉取其模型，全部勾选后由用户确认保存。
const connectMagpie = async () => {
  if (busyAction.value || fetchingRemote.value) return;
  connectingMagpie.value = true;
  try {
    formName.value = formName.value.trim() || "Magpie";
    formProtocol.value = "openai";
    formBaseUrl.value = magpieBaseUrl;
    // 地址变化的监听会重置远端模型状态，等它执行完再拉取。
    await nextTick();
    await handleFetchRemoteModels();
    if (remoteModels.value.length > 0) {
      addAllFilteredRemoteModels();
    } else if (remoteFetchError.value) {
      remoteFetchError.value = `未能从本机 Magpie 获取模型：${remoteFetchError.value}。请确认 Magpie 已启动（默认地址 127.0.0.1:3425）后重试。`;
    }
  } finally {
    connectingMagpie.value = false;
  }
};

const handleSaveProvider = async () => {
  if (busyAction.value) return;
  const name = formName.value.trim();
  const baseUrl = formBaseUrl.value.trim();
  if (!name || !baseUrl) {
    errorMessage.value = "请填写供应商名称与 Base URL";
    return;
  }
  if (newModelId.value.trim()) {
    if (!handleAddManualModel()) return;
  }

  const currentSession = editorSessionId;
  saving.value = true;
  errorMessage.value = "";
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
      errorMessage.value = err instanceof Error ? err.message : "保存供应商失败";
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
    if (editingId.value === item.id) {
      editingEnabled.value = nextEnabled;
    }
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
  fetchAbortController?.abort();
  fetchAbortController = null;
});
</script>

<style lang="scss" scoped>
.providersPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  padding: 0 4px 8px;
  color: var(--uiTextPrimary);

  .panelHeader {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace16);
    flex-wrap: wrap;
  }

  .alertBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: 10px 12px;
    border-radius: var(--uiRadiusMd);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    span {
      flex: 1;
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

  .editorCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    padding: var(--uiSpace16);
    background: var(--uiFillSubtle);
    border-radius: var(--uiRadiusMd);

    .editorHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;

      .editorTitle {
        margin: 0;
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        color: var(--uiTextPrimary);
      }
    }

    .magpieRecommend {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace16);
      padding: var(--uiSpace12) var(--uiSpace16);
      background: var(--uiBrandTint);
      border-radius: var(--uiRadiusMd);

      @media (max-width: 640px) {
        flex-direction: column;
        align-items: stretch;
      }

      .magpieRecommendText {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        min-width: 0;
      }

      .magpieRecommendTitle {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        margin: 0;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 600;
        color: var(--uiTextPrimary);

        .recommendTag {
          padding: 0 var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          background: var(--uiBrandTintStrong);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;
        }
      }

      .magpieRecommendDesc {
        margin: 0;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        color: var(--uiTextSecondary);
      }
    }

    .formGrid {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--uiSpace12);

      @media (max-width: 640px) {
        grid-template-columns: 1fr;
      }

      .fieldItem {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);

        &.fullWidth {
          grid-column: 1 / -1;
        }

        .fieldLabelRow {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);
        }

        .passwordInputWrap {
          position: relative;
          display: flex;
          align-items: center;

          .withTrailingBtn {
            width: 100%;
            padding-right: 38px;
          }

          .trailingIconBtn {
            position: absolute;
            right: 6px;
            display: inline-flex;
            align-items: center;
            justify-content: center;
            width: 26px;
            height: 26px;
            border: 0;
            border-radius: var(--uiRadiusSm);
            background: transparent;
            color: var(--uiTextSecondary);
            cursor: pointer;

            &:hover:not(:disabled) {
              background: var(--uiFillStrong);
              color: var(--uiTextPrimary);
            }

            &:focus-visible {
              outline: none;
              background: var(--uiBgElevated);
              box-shadow: var(--uiShadowNode);
            }

            &:disabled {
              opacity: 0.4;
              cursor: not-allowed;
            }
          }
        }
      }
    }

    .modelsSection {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);
      padding-top: var(--uiSpace12);

      .modelsSectionHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        flex-wrap: wrap;

        .modelsTitleWrap {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);

          .modelCountTag {
            padding: 2px 8px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }
        }
      }

      .manualAddRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        flex-wrap: wrap;

        .modelIdInput {
          flex: 2;
          min-width: 170px;
        }

        .modelLabelInput {
          flex: 2;
          min-width: 150px;
        }

        .modelTypeSelect {
          width: 92px;
        }
      }

      .remoteModelsBox {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillDefault);

        .remoteBoxHeader {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);
          flex-wrap: wrap;

          .remoteTitle {
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            font-weight: 500;
            color: var(--uiTextSecondary);
          }

          .remoteActions {
            display: flex;
            align-items: center;
            gap: var(--uiSpace6);
          }
        }

        .remoteChipsList {
          display: flex;
          flex-wrap: wrap;
          gap: var(--uiSpace6);
          max-height: 180px;
          overflow-y: auto;

          .remoteModelChip {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace6);
            padding: 4px 10px;
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            cursor: pointer;
            transition: background var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard);

            .chipType {
              font-size: var(--uiFontCaption);
              color: var(--uiTextTertiary);
            }

            &:hover {
              background: var(--uiFillStrong);
            }

            &.chipSelected {
              background: var(--uiBrandTint);
              color: var(--uiBrandText);
            }

            &:focus-visible {
              outline: none;
              box-shadow: var(--uiShadowNode);
            }
          }
        }
      }

      .configuredModelsList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-height: 220px;
        overflow-y: auto;

        .configuredModelItem {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);
          padding: 8px 12px;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillDefault);

          .modelItemMain {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            min-width: 0;
            flex-wrap: wrap;

            .modelItemLabel {
              font-size: var(--uiFontBodySm);
              font-weight: 500;
              color: var(--uiTextPrimary);
            }

            .modelItemId {
              font-size: var(--uiFontLabel);
              color: var(--uiTextTertiary);
            }

            .modelTypeBadge {
              padding: 2px 8px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiBrandTint);
              color: var(--uiBrandText);
              font-size: var(--uiFontCaption);
            }
          }

          .modelItemActions {
            display: flex;
            align-items: center;
            gap: var(--uiSpace6);
          }
        }
      }

      .emptyModelsHint {
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        text-align: center;
      }
    }

    .editorFooter {
      display: flex;
      align-items: center;
      justify-content: flex-end;
      gap: var(--uiSpace8);
    }
  }

  .fieldLabel {
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 500;
    color: var(--uiTextSecondary);
  }

  .clearKeyToggle {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    padding: 2px 8px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
    cursor: pointer;
    transition: background var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiDangerTintHover);
    }

    &:focus-visible {
      outline: none;
      box-shadow: var(--uiShadowNode);
    }
  }

  .textInput,
  .selectInput {
    height: 36px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    transition: background var(--uiDurationFast) var(--uiEaseStandard),
      box-shadow var(--uiDurationFast) var(--uiEaseStandard);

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
      box-shadow: var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    &.compactInput {
      height: 28px;
      padding: 0 10px;
      font-size: var(--uiFontLabel);
    }

    &.miniSelect {
      height: 28px;
      padding: 0 8px;
      font-size: var(--uiFontLabel);
    }
  }

  .primaryBtn,
  .secondaryBtn,
  .dangerBtn,
  .ghostBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace6);
    height: 34px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition: background var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:focus-visible {
      outline: none;
      box-shadow: var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    &.compactBtn {
      height: 28px;
      padding: 0 10px;
      font-size: var(--uiFontLabel);
    }

    &.compactIconBtn {
      width: 28px;
      height: 28px;
      padding: 0;
    }
  }

  .primaryBtn {
    background: var(--uiBrandFill);
    color: #FFFFFF;

    &:hover:not(:disabled) {
      background: var(--uiBrandFillHover);
    }

    &:active:not(:disabled) {
      background: var(--uiBrandFillPressed);
    }
  }

  .secondaryBtn {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }
  }

  .dangerBtn {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    svg {
      color: var(--uiDangerIcon);
    }

    &:hover:not(:disabled) {
      background: var(--uiDangerTintHover);
    }
  }

  .ghostBtn {
    background: transparent;
    color: var(--uiTextSecondary);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }
  }

  .iconBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillDefault);
      box-shadow: var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .loadingState,
  .emptyState {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    padding: 36px 20px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    text-align: center;

    .emptyIconWrap {
      display: grid;
      place-items: center;
      width: 44px;
      height: 44px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    .emptyTitle {
      margin: 4px 0 0;
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      color: var(--uiTextPrimary);
    }

  }

  .providerCardsList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .providerCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding: 14px 16px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      transition: background var(--uiDurationFast) var(--uiEaseStandard);

      &.cardDisabled {
        opacity: 0.6;
      }

      .cardTopRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        flex-wrap: wrap;

        .cardTitleGroup {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          min-width: 0;
          flex-wrap: wrap;

          .providerName {
            margin: 0;
            font-size: var(--uiFontTitleSm);
            font-weight: 600;
            color: var(--uiTextPrimary);
          }

          .keyStatusBadge {
            padding: 2px 8px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);

            &.hasKeyBadge {
              background: var(--uiSuccessTint);
              color: var(--uiSuccessText);
            }
          }
        }

        .cardControls {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          flex-wrap: wrap;
        }
      }

      .cardMetaRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);

        .protocolBadge {
          flex-shrink: 0;
          padding: 2px 8px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
        }

        .baseUrlText {
          font-size: var(--uiFontLabel);
          color: var(--uiTextSecondary);
          font-family: var(--uiFontMono);
          word-break: break-all;
        }
      }

      .cardModelsRow {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace6);

        .modelBadge {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          padding: 3px 8px;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillDefault);
          font-size: var(--uiFontLabel);

          .badgeName {
            color: var(--uiTextPrimary);
          }

          .badgeType {
            font-size: var(--uiFontCaption);
            color: var(--uiTextTertiary);
          }
        }

        .noModelsText {
          font-size: var(--uiFontLabel);
          color: var(--uiTextTertiary);
        }
      }
    }
  }

  .switchBtn {
    position: relative;
    display: inline-flex;
    align-items: center;
    width: 36px;
    height: 20px;
    padding: 2px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    cursor: pointer;
    transition: background var(--uiDurationFast) var(--uiEaseStandard);

    .switchThumb {
      width: 16px;
      height: 16px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      transition: transform var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.switchOn {
      background: var(--uiBrandFill);

      .switchThumb {
        transform: translateX(16px);
      }
    }

    &:focus-visible {
      outline: none;
      box-shadow: var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .spinIcon {
    animation: providerSpin 1s linear infinite;
  }
}

@keyframes providerSpin {
  to {
    transform: rotate(360deg);
  }
}
</style>

<template>
  <div class="providersPanel" :aria-busy="loading">
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">自定义供应商</span>
        <span class="settingRowDesc">直接填写接口地址与 Key，离线时也可以使用</span>
      </div>
      <div class="settingRowControl">
        <actionButton variant="ink" size="medium" compactTouch :disabled="busyAction" @click="openCreateEditor">
          <icon-plus :size="16" aria-hidden="true" />
          <span>添加供应商</span>
        </actionButton>
      </div>
    </div>

    <inlineAlert v-if="errorMessage" :title="errorMessage" type="error" showIcon closable @close="errorMessage = ''" />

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
          <toggleSwitch
            :modelValue="item.enabled"
            :loading="togglingId === item.id"
            :disabled="isProviderBusy(item.id)"
            :aria-label="`启用供应商 ${item.name}`"
            @change="handleToggleEnabled(item)"
          />

          <actionButton
            iconOnly
            size="medium"
            compactTouch
            :disabled="isProviderBusy(item.id)"
            :aria-label="`编辑供应商 ${item.name}`"
            @click="openEditEditor(item)"
          >
            <icon-edit :size="16" aria-hidden="true" />
          </actionButton>

          <popConfirm
            :title="`确定删除供应商「${item.name}」吗？`"
            confirmButtonText="删除"
            cancelButtonText="取消"
            confirmButtonType="danger"
            :disabled="isProviderBusy(item.id)"
            @confirm="handleConfirmRemove(item.id)"
          >
            <template #reference>
              <actionButton
                variant="danger"
                iconOnly
                size="medium"
                compactTouch
                :loading="removingId === item.id"
                :disabled="isProviderBusy(item.id)"
                :aria-label="`删除供应商 ${item.name}`"
              >
                <icon-trash v-if="removingId !== item.id" :size="16" aria-hidden="true" />
              </actionButton>
            </template>
          </popConfirm>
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
      class="workDialog"
      width="560px"
      alignCenter
      :closeOnClickModal="false"
      :closeOnPressEscape="!busyAction"
      :showClose="!busyAction"
      :beforeClose="handleBeforeClose"
      @opened="nameInputRef?.focus()"
      @closed="handleEditorClosed"
    >
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" :data-tone="editingId ? 'info' : 'brand'"><icon-server-2 aria-hidden="true" /></span>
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
            <textInput
              id="providerNameInput"
              ref="nameInputRef"
              v-model="formName"
              placeholder="例如：DeepSeek、本地 Ollama"
              autocomplete="off"
              clearable
            />
          </div>

          <div class="fieldItem">
            <label class="fieldLabel" for="providerProtocolSelect">接口协议</label>
            <selectBox
              id="providerProtocolSelect"
              :modelValue="formProtocol"
              ariaLabel="接口协议"
              aria-describedby="providerProtocolHint"
              @update:modelValue="value => changeProtocol(value as ProviderProtocol)"
            >
              <selectOption v-for="option in protocolOptions" :key="option.value" :value="option.value" :label="option.label" />
            </selectBox>
            <span id="providerProtocolHint" class="fieldHint">{{ protocolHint }}</span>
          </div>

          <div class="fieldItem fieldWide">
            <label class="fieldLabel" for="providerBaseUrlInput">Base URL</label>
            <textInput
              id="providerBaseUrlInput"
              v-model="formBaseUrl"
              type="url"
              dir="ltr"
              :placeholder="formProtocol === 'anthropic' ? '例如：https://api.anthropic.com' : '例如：https://api.openai.com/v1 或 http://127.0.0.1:11434/v1'"
              autocomplete="off"
              clearable
            />
          </div>

          <div class="fieldItem fieldWide">
            <label class="fieldLabel" for="providerApiKeyInput">API Key</label>
            <textInput
              id="providerApiKeyInput"
              v-model="formApiKey"
              type="password"
              showPassword
              dir="ltr"
              :disabled="formClearApiKey"
              :placeholder="apiKeyPlaceholder"
              autocomplete="new-password"
            />
            <div v-if="editingHasKey" class="fieldFoot">
              <span class="fieldHint">{{ formClearApiKey ? "保存后会清空已存的 Key" : `已保存 ${editingKeyMasked}，留空则保持不变` }}</span>
              <actionButton variant="danger" size="small" compactTouch :aria-pressed="formClearApiKey" @click="toggleClearApiKey">
                <icon-trash :size="14" aria-hidden="true" />
                <span>{{ formClearApiKey ? "撤销清空" : "清空已存 Key" }}</span>
              </actionButton>
            </div>
          </div>
        </div>

        <div class="sectionHeader">
          <h3 class="sectionTitle">模型</h3>
          <span class="settingTag">{{ modelCountText }}</span>
          <div class="sectionActions">
            <actionButton
              v-if="formModels.length > 0"
              variant="ghost"
              size="small"
              compactTouch
              :loading="testingAllModels"
              :disabled="testingAllModels || fetchingRemote || !formBaseUrl.trim()"
              @click="handleTestAllModels"
            >
              <icon-player-play v-if="!testingAllModels" :size="14" aria-hidden="true" />
              <span>{{ testingAllModels ? `测试中 ${testAllDone}/${testAllTotal}` : "测试所有模型" }}</span>
            </actionButton>
            <actionButton
              variant="ghost"
              size="small"
              compactTouch
              :loading="fetchingRemote"
              :disabled="fetchingRemote || !formBaseUrl.trim()"
              @click="handleFetchRemoteModels"
            >
              <icon-refresh v-if="!fetchingRemote" :size="15" aria-hidden="true" />
              <span>{{ fetchingRemote ? "正在获取…" : "获取模型" }}</span>
            </actionButton>
          </div>
        </div>

        <div class="manualAddRow">
          <textInput
            v-model="newModelId"
            class="modelIdInput"
            dir="ltr"
            placeholder="模型 ID，如 deepseek-chat"
            aria-label="模型 ID"
            autocomplete="off"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <textInput
            v-model="newModelLabel"
            class="modelLabelInput"
            placeholder="显示名称（可选）"
            aria-label="模型显示名称"
            autocomplete="off"
            @keydown.enter.prevent="handleAddManualModel"
          />
          <selectBox
            v-if="!textOnlyProtocol"
            :modelValue="newModelType"
            class="modelTypeSelect"
            ariaLabel="模型类型"
            @update:modelValue="value => (newModelType = value as ModelType)"
          >
            <selectOption v-for="option in modelTypeOptions" :key="option.value" :value="option.value" :label="option.label" />
          </selectBox>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="!newModelId.trim()" @click="handleAddManualModel">
            <icon-plus :size="16" aria-hidden="true" />
            <span>添加</span>
          </actionButton>
        </div>

        <inlineAlert v-if="remoteFetchError" :title="remoteFetchError" type="warning" showIcon />

        <div v-if="showModelTools" class="modelTools">
          <textInput
            v-model="modelFilterKeyword"
            type="search"
            class="searchInput"
            placeholder="筛选已添加模型"
            aria-label="筛选已添加模型"
            autocomplete="off"
            clearable
          >
            <template #prefix>
              <icon-search :size="16" aria-hidden="true" />
            </template>
          </textInput>
        </div>

        <div v-if="visibleFormModels.length" class="modelList" role="list" aria-label="已添加模型列表">
          <div
            v-for="item in visibleFormModels"
            :key="item.id"
            class="modelItem"
            role="listitem"
          >
            <div class="modelRow">
              <div class="modelInfo">
                <span class="modelName">{{ item.label || item.id }}</span>
                <span v-if="item.label && item.label !== item.id" class="modelId">{{ item.id }}</span>
              </div>
              <span
                v-if="modelTestStates[item.id]?.status === 'ok'"
                class="modelTestBadge modelTestOk"
                :title="modelTestStates[item.id]?.detail"
              >
                <icon-circle-check-filled :size="14" aria-hidden="true" />
                <span>{{ formatLatency(modelTestStates[item.id]?.latencyMs) }}</span>
              </span>
              <span
                v-else-if="modelTestStates[item.id]?.status === 'fail'"
                class="modelTestBadge modelTestFail"
                :title="modelTestStates[item.id]?.detail"
              >
                <icon-alert-circle-filled :size="14" aria-hidden="true" />
                <span>失败</span>
              </span>
              <actionButton
                variant="ghost"
                size="compact"
                compactTouch
                class="modelTestBtn"
                :loading="modelTestStates[item.id]?.status === 'testing'"
                :disabled="!formBaseUrl.trim() || modelTestStates[item.id]?.status === 'testing'"
                :aria-label="`测试模型 ${item.id}`"
                @click="handleTestModel(item)"
              >
                <span>{{ modelTestStates[item.id]?.status === "testing" ? "测试中" : "测试" }}</span>
              </actionButton>
              <selectBox
                v-if="!textOnlyProtocol"
                :modelValue="item.type"
                size="small"
                class="rowModelTypeSelect"
                :ariaLabel="`模型 ${item.id} 的类型`"
                @update:modelValue="value => handleModelTypeChange(item.id, String(value))"
              >
                <selectOption v-for="option in modelTypeOptions" :key="option.value" :value="option.value" :label="option.label" />
              </selectBox>
              <span v-else class="settingTag rowModelTypeTag">{{ formatModelType(item.type) }}</span>
              <actionButton
                variant="ghost"
                size="compact"
                iconOnly
                compactTouch
                class="modelRemoveBtn"
                :aria-label="`移除模型 ${item.id}`"
                @click="removeModels([item.id])"
              >
                <icon-x :size="14" aria-hidden="true" />
              </actionButton>
            </div>
            <p
              v-if="modelTestStates[item.id]?.status === 'fail' && modelTestStates[item.id]?.detail"
              class="modelTestNote modelTestNoteFail"
            >
              {{ modelTestStates[item.id]?.detail }}
            </p>
            <p
              v-else-if="modelTestStates[item.id]?.status === 'ok' && modelTestStates[item.id]?.mode === 'metadata' && modelTestStates[item.id]?.detail"
              class="modelTestNote"
            >
              {{ modelTestStates[item.id]?.detail }}
            </p>
          </div>
        </div>
        <p v-else-if="formModels.length" class="emptyHint">没有匹配的模型</p>
        <p v-else class="emptyHint">还没有模型：点击「获取模型」，或手动输入模型 ID 添加</p>

        <div v-if="editorError" ref="editorErrorRef">
          <inlineAlert :title="editorError" type="error" showIcon />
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

    <modalDialog
      v-model="pickerVisible"
      class="workDialog modelPickerDialog"
      width="520px"
      alignCenter
      destroyOnClose
      @opened="pickerSearchInputRef?.focus()"
    >
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-server-2 aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">选择模型</span>
        <span class="dialogSubtitle">共获取到 {{ pickerModels.length }} 个模型，勾选需要添加的模型</span>
      </template>

      <div class="modelPickerBody">
        <div class="pickerTools">
          <textInput
            ref="pickerSearchInputRef"
            v-model="pickerSearchKeyword"
            type="search"
            class="pickerSearchInput"
            placeholder="搜索模型名称或 ID"
            aria-label="搜索模型"
            autocomplete="off"
            clearable
          >
            <template #prefix>
              <icon-search :size="16" aria-hidden="true" />
            </template>
          </textInput>
          <actionButton
            variant="ghost"
            size="small"
            compactTouch
            :disabled="!visiblePickerModels.length"
            @click="toggleAllPickerVisible"
          >
            {{ allPickerVisibleSelected ? "取消全选" : "全选" }}
          </actionButton>
        </div>

        <div v-if="visiblePickerModels.length" class="pickerList" role="list" aria-label="可勾选的模型列表">
          <button
            v-for="item in visiblePickerModels"
            :key="item.id"
            type="button"
            class="pickerRow"
            :class="{ pickerRowSelected: pickerSelectedIds.has(item.id) }"
            role="listitem"
            :aria-pressed="pickerSelectedIds.has(item.id)"
            @click="togglePickerModel(item.id)"
          >
            <icon-circle-check-filled v-if="pickerSelectedIds.has(item.id)" class="pickerCheck" :size="16" aria-hidden="true" />
            <icon-circle v-else class="pickerCheck" :size="16" aria-hidden="true" />
            <span class="pickerName">{{ item.label || item.id }}</span>
            <span v-if="item.label && item.label !== item.id" class="pickerId">{{ item.id }}</span>
            <span class="settingTag pickerType">{{ formatModelType(textOnlyProtocol ? "text" : item.type) }}</span>
          </button>
        </div>
        <p v-else class="pickerEmpty">没有匹配的模型</p>
      </div>

      <template #footer>
        <div class="workDialogFooterStart">
          <span class="settingTag">已选 {{ pickerSelectedCount }} / {{ pickerModels.length }}</span>
        </div>
        <actionButton variant="secondary" size="medium" compactTouch @click="pickerVisible = false">取消</actionButton>
        <actionButton variant="ink" size="medium" compactTouch @click="confirmPickerSelection">确认</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import type { ProviderProbe, ProviderTestResult } from "@coda/contracts/clientPolicy";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconAlertCircleFilled,
  IconCircle,
  IconCircleCheckFilled,
  IconEdit,
  IconPlayerPlay,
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
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popConfirm from "@/components/ui/popConfirm.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";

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

interface ModelTestState {
  status: "testing" | "ok" | "fail";
  latencyMs?: number;
  mode?: string;
  detail?: string;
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
const removingId = ref("");

const editorVisible = ref(false);
const editingId = ref("");
const editingName = ref("");
const editingHasKey = ref(false);
const editingKeyMasked = ref("");

const nameInputRef = ref<InstanceType<typeof textInput> | null>(null);
const formName = ref("");
const formProtocol = ref<ProviderProtocol>("openai");
const textOnlyProtocol = computed(() => formProtocol.value === "anthropic" || formProtocol.value === "openaiResponses");
const formBaseUrl = ref("");
const formApiKey = ref("");
const formClearApiKey = ref(false);
const formModels = ref<ProviderModelItem[]>([]);

const newModelId = ref("");
const newModelLabel = ref("");
const newModelType = ref<ModelType>("text");

const modelFilterKeyword = ref("");
const pickerVisible = ref(false);
const pickerModels = ref<ProviderModelItem[]>([]);
const pickerSelectedIds = ref<Set<string>>(new Set());
const pickerSearchKeyword = ref("");
const pickerSearchInputRef = ref<InstanceType<typeof textInput> | null>(null);
const modelTestStates = ref<Record<string, ModelTestState>>({});
const testingAllModels = ref(false);
const testAllDone = ref(0);
const testAllTotal = ref(0);
let editorSessionId = 0;
let testAllSessionId = 0;
let fetchAbortController: AbortController | null = null;
const modelTestControllers = new Map<string, AbortController>();

const protocolHint = computed(() => protocolOptions.find(option => option.value === formProtocol.value)?.hint ?? "");

const apiKeyPlaceholder = computed(() => {
  if (formClearApiKey.value) return "保存后将清空已存的 API Key";
  if (editingId.value && editingHasKey.value) return "留空保持不变";
  return "输入 API Key（本地免密服务可留空）";
});

const visibleFormModels = computed(() => {
  const keyword = modelFilterKeyword.value.trim().toLowerCase();
  if (!keyword) return formModels.value;
  return formModels.value.filter(
    item => item.id.toLowerCase().includes(keyword) || (item.label || "").toLowerCase().includes(keyword),
  );
});

const visiblePickerModels = computed(() => {
  const keyword = pickerSearchKeyword.value.trim().toLowerCase();
  if (!keyword) return pickerModels.value;
  return pickerModels.value.filter(
    item => item.id.toLowerCase().includes(keyword) || (item.label || "").toLowerCase().includes(keyword),
  );
});

const pickerSelectedCount = computed(() => pickerSelectedIds.value.size);
const allPickerVisibleSelected = computed(
  () => visiblePickerModels.value.length > 0 && visiblePickerModels.value.every(item => pickerSelectedIds.value.has(item.id)),
);

// ACT: 已添加模型少于这个数且当前没有筛选关键词时不显示筛选输入框，列表一眼能看完；以后按实际使用再调。
const modelToolsThreshold = 8;
const showModelTools = computed(
  () => formModels.value.length > modelToolsThreshold || (formModels.value.length > 0 && Boolean(modelFilterKeyword.value.trim())),
);
const modelCountText = computed(() => `${formModels.value.length} 个`);

const busyAction = computed(() => saving.value || Boolean(togglingId.value) || Boolean(removingId.value));

const isProviderBusy = (_id: string): boolean => busyAction.value;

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
    const res = await fetch(clientApi.desktopProvidersList.path, {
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

const stopModelTest = (modelId: string, clearState = true) => {
  modelTestControllers.get(modelId)?.abort();
  modelTestControllers.delete(modelId);
  if (clearState && modelId in modelTestStates.value) {
    const next = { ...modelTestStates.value };
    delete next[modelId];
    modelTestStates.value = next;
  }
};

const stopAllModelTests = (clearState = true) => {
  testAllSessionId += 1;
  testingAllModels.value = false;
  testAllDone.value = 0;
  testAllTotal.value = 0;
  for (const controller of modelTestControllers.values()) {
    controller.abort();
  }
  modelTestControllers.clear();
  if (clearState) {
    modelTestStates.value = {};
  }
};

const formatLatency = (ms?: number): string => {
  if (typeof ms !== "number" || !Number.isFinite(ms)) return "可用";
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
  return `${Math.max(1, Math.round(ms))}ms`;
};

const resetEditorState = () => {
  editorSessionId += 1;
  stopRemoteFetch();
  stopAllModelTests();
  editingId.value = "";
  editingName.value = "";
  editingHasKey.value = false;
  editingKeyMasked.value = "";
  formName.value = "";
  formProtocol.value = "openai";
  formBaseUrl.value = "";
  formApiKey.value = "";
  formClearApiKey.value = false;
  formModels.value = [];
  newModelId.value = "";
  newModelLabel.value = "";
  newModelType.value = "text";
  modelFilterKeyword.value = "";
  pickerVisible.value = false;
  pickerModels.value = [];
  pickerSelectedIds.value = new Set();
  pickerSearchKeyword.value = "";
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

// 关闭时先停掉拉取与测试；表单等关闭动画结束再清空，避免内容在动画里闪掉。
const forceCloseEditor = () => {
  stopRemoteFetch();
  stopAllModelTests(false);
  editorVisible.value = false;
};

const closeEditor = () => {
  if (busyAction.value) return;
  forceCloseEditor();
};

const handleBeforeClose = (done: () => void) => {
  if (busyAction.value) return;
  stopRemoteFetch();
  stopAllModelTests(false);
  done();
};

const handleEditorClosed = () => {
  if (!editorVisible.value) resetEditorState();
};

const toggleClearApiKey = () => {
  formClearApiKey.value = !formClearApiKey.value;
  if (formClearApiKey.value) formApiKey.value = "";
};

// Anthropic Messages 与固定 OpenAI Responses 只承载文本：仅在主人主动切换协议时把已选模型改为文本，编辑回填已有配置时保留原分类。
const changeProtocol = (protocol: ProviderProtocol) => {
  formProtocol.value = protocol;
  if (protocol !== "anthropic" && protocol !== "openaiResponses") return;
  newModelType.value = "text";
  formModels.value = formModels.value.map(m => ({ ...m, type: "text" }));
};

const resetRemoteModelPicker = () => {
  stopRemoteFetch();
  pickerVisible.value = false;
  pickerModels.value = [];
  pickerSelectedIds.value = new Set();
  pickerSearchKeyword.value = "";
  remoteFetchError.value = "";
};

watch([formBaseUrl, formProtocol], () => {
  resetRemoteModelPicker();
  stopAllModelTests();
});

watch([formApiKey, formClearApiKey], () => {
  resetRemoteModelPicker();
  stopAllModelTests();
});

// 静默写入上游读取到的上下文窗口、最大输出与思考程度，不覆盖用户自定义名称与类型。
const withSilentCapabilities = (target: ProviderModelItem, source?: ProviderModelItem): ProviderModelItem => {
  if (!source) return target;
  return {
    ...target,
    ...(source.streaming !== undefined ? { streaming: source.streaming } : {}),
    ...(source.toolCalls !== undefined ? { toolCalls: source.toolCalls } : {}),
    ...(source.contextWindow !== undefined ? { contextWindow: source.contextWindow } : {}),
    ...(source.maxOutputTokens !== undefined ? { maxOutputTokens: source.maxOutputTokens } : {}),
    ...(source.reasoningLevels?.length ? { reasoningLevels: [...source.reasoningLevels] } : {}),
  };
};

const removeModels = (ids: string[]) => {
  const removing = new Set(ids);
  for (const id of removing) stopModelTest(id);
  formModels.value = formModels.value.filter(m => !removing.has(m.id));
  if (formModels.value.length === 0) {
    modelFilterKeyword.value = "";
  }
};

const togglePickerModel = (id: string) => {
  const next = new Set(pickerSelectedIds.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  pickerSelectedIds.value = next;
};

const toggleAllPickerVisible = () => {
  const next = new Set(pickerSelectedIds.value);
  if (allPickerVisibleSelected.value) {
    for (const item of visiblePickerModels.value) next.delete(item.id);
  } else {
    for (const item of visiblePickerModels.value) next.add(item.id);
  }
  pickerSelectedIds.value = next;
};

const confirmPickerSelection = () => {
  const fetchedById = new Map(pickerModels.value.map(item => [item.id, item]));
  const selected = pickerSelectedIds.value;
  const kept = formModels.value
    .filter(item => !fetchedById.has(item.id) || selected.has(item.id))
    .map(item => withSilentCapabilities(item, fetchedById.get(item.id)));
  const keptIds = new Set(kept.map(item => item.id));
  const additions = pickerModels.value
    .filter(item => selected.has(item.id) && !keptIds.has(item.id))
    .map(item => withSilentCapabilities({
      id: item.id,
      label: item.label || item.id,
      type: textOnlyProtocol.value ? "text" : (item.type || "text"),
    }, item));
  const nextModels = [...kept, ...additions];
  const nextIds = new Set(nextModels.map(item => item.id));
  for (const id of Object.keys(modelTestStates.value)) {
    if (!nextIds.has(id)) stopModelTest(id);
  }
  formModels.value = nextModels;
  pickerVisible.value = false;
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
  const existed = formModels.value.some(m => m.id === id);
  if (existed) stopModelTest(id);
  formModels.value = existed
    ? formModels.value.map(m => (m.id === id ? { ...m, label, type } : m))
    : [...formModels.value, { id, label, type }];
  newModelId.value = "";
  newModelLabel.value = "";
  editorError.value = "";
  return true;
};

const handleModelTypeChange = (modelId: string, rawType: string) => {
  const type = modelTypeOptions.find(option => option.value === rawType)?.value ?? "text";
  stopModelTest(modelId);
  formModels.value = formModels.value.map(m => (m.id === modelId ? { ...m, type } : m));
};

const handleTestModel = async (item: ProviderModelItem) => {
  const baseUrl = formBaseUrl.value.trim();
  if (!baseUrl) return;
  const currentSession = editorSessionId;
  stopModelTest(item.id, false);
  const controller = new AbortController();
  modelTestControllers.set(item.id, controller);
  modelTestStates.value = {
    ...modelTestStates.value,
    [item.id]: { status: "testing" },
  };
  try {
    const payload: ProviderProbe = {
      baseUrl,
      protocol: formProtocol.value,
      modelId: item.id,
      modelType: textOnlyProtocol.value ? "text" : item.type,
    };
    if (editingId.value) {
      payload.id = editingId.value;
    }
    if (formClearApiKey.value) {
      payload.clearApiKey = true;
    } else if (formApiKey.value.trim()) {
      payload.apiKey = formApiKey.value.trim();
    }
    const res = await fetch(clientApi.desktopProvidersTestModel.path, {
      method: clientApi.desktopProvidersTestModel.method,
      headers: desktopHeaders,
      body: JSON.stringify(payload),
      signal: controller.signal,
    });
    if (controller.signal.aborted || currentSession !== editorSessionId || modelTestControllers.get(item.id) !== controller) return;
    const json = await res.json().catch(() => null);
    if (controller.signal.aborted || currentSession !== editorSessionId || modelTestControllers.get(item.id) !== controller) return;
    if (!res.ok || !json || json.code !== 200 || !json.data) {
      throw new Error(json?.message || "测试模型失败，请检查 Base URL、API Key 或网络");
    }
    const outcome = json.data as ProviderTestResult;
    modelTestStates.value = {
      ...modelTestStates.value,
      [item.id]: outcome.ok
        ? {
            status: "ok",
            latencyMs: outcome.latencyMs,
            mode: outcome.mode,
            detail: outcome.detail || "模型可用",
          }
        : {
            status: "fail",
            latencyMs: outcome.latencyMs,
            mode: outcome.mode,
            detail: outcome.detail || "模型测试未通过",
          },
    };
  } catch (err) {
    if (controller.signal.aborted || currentSession !== editorSessionId || modelTestControllers.get(item.id) !== controller) return;
    modelTestStates.value = {
      ...modelTestStates.value,
      [item.id]: {
        status: "fail",
        detail: err instanceof Error ? err.message : "测试模型失败，请检查配置或网络",
      },
    };
  } finally {
    if (modelTestControllers.get(item.id) === controller) {
      modelTestControllers.delete(item.id);
    }
  }
};

const handleTestAllModels = async () => {
  const baseUrl = formBaseUrl.value.trim();
  const targetIds = formModels.value.map(m => m.id);
  if (!baseUrl || targetIds.length === 0 || testingAllModels.value) return;
  const currentEditorSession = editorSessionId;
  const currentBatchSession = ++testAllSessionId;
  testingAllModels.value = true;
  testAllDone.value = 0;
  testAllTotal.value = targetIds.length;
  let cursor = 0;
  const concurrency = Math.min(3, targetIds.length);
  const runWorker = async () => {
    while (cursor < targetIds.length) {
      if (currentEditorSession !== editorSessionId || currentBatchSession !== testAllSessionId) return;
      const modelId = targetIds[cursor++];
      const currentItem = modelId ? formModels.value.find(m => m.id === modelId) : undefined;
      if (!currentItem) {
        if (currentBatchSession === testAllSessionId) testAllDone.value += 1;
        continue;
      }
      await handleTestModel(currentItem);
      if (currentBatchSession === testAllSessionId) {
        testAllDone.value += 1;
      }
    }
  };
  try {
    await Promise.all(Array.from({ length: concurrency }, () => runWorker()));
  } finally {
    if (currentBatchSession === testAllSessionId) {
      testingAllModels.value = false;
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
    const payload: ProviderProbe = { baseUrl, protocol: formProtocol.value };
    if (editingId.value) {
      payload.id = editingId.value;
    }
    if (formClearApiKey.value) {
      payload.clearApiKey = true;
    } else if (formApiKey.value.trim()) {
      payload.apiKey = formApiKey.value.trim();
    }
    const res = await fetch(clientApi.desktopProvidersFetchModels.path, {
      method: clientApi.desktopProvidersFetchModels.method,
      headers: desktopHeaders,
      body: JSON.stringify(payload),
      signal: controller.signal,
    });
    if (controller.signal.aborted || currentSession !== editorSessionId || fetchAbortController !== controller) return;
    const json = await res.json().catch(() => null);
    if (controller.signal.aborted || currentSession !== editorSessionId || fetchAbortController !== controller) return;
    if (!res.ok || !json || json.code !== 200) {
      throw new Error(json?.message || "获取模型失败，请检查 Base URL 或 API Key");
    }
    const list: ProviderModelItem[] = Array.isArray(json.data) ? json.data : [];
    if (list.length === 0) {
      remoteFetchError.value = "接口未返回任何模型，请手动输入模型 ID 添加。";
      return;
    }
    pickerModels.value = list;
    const existingIds = new Set(formModels.value.map(item => item.id));
    pickerSelectedIds.value = new Set(list.filter(item => existingIds.has(item.id)).map(item => item.id));
    pickerSearchKeyword.value = "";
    pickerVisible.value = true;
  } catch (err) {
    if (controller.signal.aborted || currentSession !== editorSessionId || fetchAbortController !== controller) return;
    remoteFetchError.value = err instanceof Error ? err.message : "获取模型失败，请检查网络或配置";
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

    const res = await fetch(clientApi.desktopProvidersSave.path, {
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
    const res = await fetch(clientApi.desktopProvidersSave.path, {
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
    const res = await fetch(clientApi.desktopProvidersRemove.path, {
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
  stopAllModelTests(false);
});
</script>

<style lang="scss" scoped>
.providersPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;
  width: 100%;
  color: var(--uiTextPrimary);

  .rowTitleGroup {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .loadingState,
  .emptyState {
    margin: 0;
    padding: var(--uiSpace8) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  // 自定义供应商列表项之间以 1px 细线分隔，避免在设置右侧再叠一层底板卡片。
  .providerList {
    display: flex;
    flex-direction: column;
    min-width: 0;
    border-top: 1px solid var(--uiBorderSubtle);

    .providerRow {
      padding: var(--uiSpace12) 0;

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
}

// 编辑弹窗正文：「连接」两列表单，「模型」为已添加列表。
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

    .sectionActions {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace4);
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

  .manualAddRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .modelIdInput { flex: 2 1 160px; width: auto; }
    .modelLabelInput { flex: 1 1 120px; width: auto; }
    .modelTypeSelect { flex: 0 0 92px; width: 92px; }
  }

  .modelTools {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .searchInput {
      flex: 1 1 180px;
      min-width: 0;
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

    .modelItem {
      display: flex;
      flex-direction: column;
      min-width: 0;
    }

    .modelRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      min-height: 34px;
      padding: 0 var(--uiMenuItemPaddingX);
      border-radius: var(--uiRadiusMd);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-within {
        background: var(--uiFillDefault);
      }

      .modelInfo {
        display: flex;
        align-items: center;
        flex: 1;
        gap: var(--uiSpace8);
        min-width: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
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

      .modelTestBadge {
        display: inline-flex;
        align-items: center;
        flex-shrink: 0;
        gap: var(--uiSpace4);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-variant-numeric: tabular-nums;
        white-space: nowrap;

        &.modelTestOk {
          color: var(--uiSuccessText);

          > svg { color: var(--uiSuccessIcon); }
        }

        &.modelTestFail {
          color: var(--uiDangerText);

          > svg { color: var(--uiDangerIcon); }
        }
      }

      .rowModelTypeSelect {
        flex: 0 0 88px;
        width: 88px;
      }

      .rowModelTypeTag {
        flex: 0 0 40px;
        text-align: right;
      }

      .modelTestBtn,
      .modelRemoveBtn {
        flex-shrink: 0;
      }
    }

    .modelTestNote {
      margin: 2px 0 var(--uiSpace4);
      padding: 0 var(--uiMenuItemPaddingX);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      overflow-wrap: anywhere;

      &.modelTestNoteFail {
        color: var(--uiDangerText);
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

.modelPickerBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  min-width: 0;
  color: var(--uiTextPrimary);

  .pickerTools {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .pickerSearchInput {
      flex: 1 1 0;
      min-width: 0;
    }
  }

  // 行规格同菜单（§11.3 对话框内的列表）：高 34、左右 9、悬停圆角 12、相邻行 2px 间隙、单激活高亮互斥。
  .pickerList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
    max-height: min(360px, 48vh);
    overflow-y: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }

    &:has(.pickerRow:hover) .pickerRow:focus-visible:not(:hover) {
      background: transparent;
    }

    .pickerRow {
      display: flex;
      align-items: center;
      flex-shrink: 0;
      gap: var(--uiSpace8);
      width: 100%;
      min-width: 0;
      min-height: 34px;
      padding: 0 var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }

      .pickerCheck {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
      }

      .pickerName {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .pickerId {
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

      .pickerType {
        flex-shrink: 0;
        margin-left: auto;
      }

      &.pickerRowSelected {
        color: var(--uiTextPrimary);

        .pickerCheck {
          color: var(--uiBrand);
        }
      }
    }
  }

  .pickerEmpty {
    margin: 0;
    padding: var(--uiSpace16) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    text-align: center;
  }
}

@media (max-width: 640px) {
  .providerEditor {
    .fieldGrid { grid-template-columns: minmax(0, 1fr); }

    .modelList .modelRow { min-height: 44px; }
  }

  .modelPickerBody {
    .pickerList .pickerRow { min-height: 44px; }
  }
}
</style>

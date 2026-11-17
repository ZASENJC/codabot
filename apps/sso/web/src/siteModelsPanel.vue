<template>
  <div class="siteModelsContainer">
    <section class="panelCard siteModelsSummaryCard" aria-labelledby="siteModelsSummaryHeading">
      <div class="panelHeader">
        <div class="summaryTitleGroup">
          <div class="summaryTitleRow">
            <h3 id="siteModelsSummaryHeading">{{ tenantLabels[tenant] }} 模型目录模式</h3>
            <span
              v-if="siteSettings"
              :class="['statusBadge', siteSettings.declaredModelsOnly ? 'toneInfo' : 'toneNeutral']"
            >
              {{ siteSettings.declaredModelsOnly ? "仅列出已声明模型（白名单）" : "开放列出（未声明按通用规格放行）" }}
            </span>
          </div>
          <p class="mutedText">{{ directoryModeDescription }}</p>
        </div>
        <button type="button" :disabled="loading || saving" @click="goToSiteUpstreams">
          前往「上游与分组」设置
        </button>
      </div>

      <dl class="siteModelsStats">
        <div class="statItem">
          <dt>已声明模型</dt>
          <dd>
            <span class="statPrimaryNum">{{ items.length }}</span>
            <span v-if="items.length" class="mutedText">
              （启用 {{ enabledDeclaredCount }} / 停用 {{ items.length - enabledDeclaredCount }}）
            </span>
          </dd>
        </div>
        <div class="statItem">
          <dt>未声明观察候选</dt>
          <dd>
            <span class="statPrimaryNum">{{ candidates.length }}</span>
          </dd>
        </div>
        <div class="statItem">
          <dt>需代码或能力补齐</dt>
          <dd class="statBadgeRow">
            <span class="statPrimaryNum">{{ gapCandidateCount }}</span>
            <span v-if="gapCandidateCount > 0" class="statusBadge toneWarning">需关注</span>
          </dd>
        </div>
      </dl>

      <div class="siteModelsFilterRow">
        <label class="modelSearchFilter">
          <span>搜索模型</span>
          <input
            v-model.trim="searchQuery"
            type="search"
            placeholder="模型 ID、显示名称或观察分组"
            :disabled="loading"
          />
        </label>
        <label class="modelGroupFilter">
          <span>观察分组</span>
          <select v-model="groupFilter" :disabled="loading">
            <option value="">全部分组</option>
            <option v-if="hasUnobservedDeclared" value="__unobserved__">暂无观察分组</option>
            <option v-for="grp in availableObservedGroups" :key="grp" :value="grp">
              {{ grp }}
            </option>
          </select>
        </label>
      </div>
    </section>

    <section class="panelCard adminMainPane" aria-labelledby="declaredModelsHeading">
      <div class="panelHeader">
        <div>
          <h3 id="declaredModelsHeading">已声明模型（{{ filteredItems.length }}）</h3>
          <p class="mutedText">显式声明该站点模型的能力规格与启停状态；停用声明将在该站点目录中屏蔽对应模型。</p>
        </div>
        <button
          type="button"
          class="primaryButton"
          :disabled="loading || saving"
          @click="openCreateModal($event)"
        >
          新建声明
        </button>
      </div>

      <div class="tableWrap">
        <table class="adminTable">
          <thead>
            <tr>
              <th>模型</th>
              <th>类型</th>
              <th>关键规格摘要</th>
              <th>状态</th>
              <th>启用</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="loading && !items.length">
              <td colspan="6" class="emptyCell mutedText">正在加载站点模型声明…</td>
            </tr>
            <tr v-else-if="!filteredItems.length">
              <td colspan="6" class="emptyCell mutedText">
                {{ items.length ? "没有匹配筛选条件的已声明模型。" : "当前站点暂无显式声明的模型，可点击右上角「新建声明」或从下方观察候选一键登记。" }}
              </td>
            </tr>
            <tr
              v-for="item in filteredItems"
              v-else
              :key="item.modelId"
              class="editableRow"
              tabindex="0"
              @click="openEditModal(item, $event)"
              @keydown.enter.self.prevent="openEditModal(item, $event)"
            >
              <td>
                <div class="stackedCell">
                  <span>{{ item.label }}</span>
                  <div class="subMetaRow">
                    <span class="codeBadge">{{ item.modelId }}</span>
                    <span
                      v-if="item.observedGroups.length"
                      class="mutedText"
                      :title="`观察分组：${item.observedGroups.join('、')}`"
                    >
                      {{ formatGroupList(item.observedGroups) }}
                    </span>
                  </div>
                </div>
              </td>
              <td>{{ mediaTypeLabels[item.mediaType] }}</td>
              <td>
                <div class="stackedCell" :title="formatSpecsTooltip(item.specs)">
                  <span class="specsSummaryText">{{ summarizeItemSpecs(item) }}</span>
                </div>
              </td>
              <td>
                <span
                  :class="['statusBadge', item.enabled ? 'toneSuccess' : 'toneNeutral']"
                  :title="item.enabled ? '按显式声明能力向用户提供' : '已在站点模型目录中屏蔽该模型'"
                >
                  {{ item.enabled ? "已启用" : "已停用（屏蔽）" }}
                </span>
              </td>
              <td @click.stop>
                <switchField
                  class="tableSwitch"
                  :label="`启用 ${item.modelId}`"
                  :modelValue="item.enabled"
                  :disabled="loading || saving"
                  @update:modelValue="toggleDeclaredModel(item, $event)"
                />
              </td>
              <td @click.stop>
                <div class="tableActionButtons">
                  <button type="button" :disabled="saving" @click="openEditModal(item, $event)">编辑</button>
                  <button
                    type="button"
                    class="dangerButton"
                    :disabled="saving"
                    @click="openDeleteConfirm(item, $event)"
                  >
                    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                      <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                    </svg>
                    <span>删除</span>
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <section class="panelCard adminMainPane" aria-labelledby="candidateModelsHeading">
      <div class="panelHeader">
        <div>
          <h3 id="candidateModelsHeading">未声明观察候选（{{ filteredCandidates.length }}）</h3>
          <p class="mutedText">汇总自权益读取与网关观察到的站点分组模型目录；完成声明后将自动移入上方列表。</p>
        </div>
      </div>

      <div class="tableWrap">
        <table class="adminTable">
          <thead>
            <tr>
              <th>候选模型 ID</th>
              <th>所属观察分组</th>
              <th>观察端点</th>
              <th>最近出现</th>
              <th>登记提示与边界</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="loading && !candidates.length">
              <td colspan="6" class="emptyCell mutedText">正在加载站点观察候选…</td>
            </tr>
            <tr v-else-if="!filteredCandidates.length">
              <td colspan="6" class="emptyCell mutedText">
                {{ candidates.length ? "没有匹配筛选条件的未声明候选。" : "暂无未声明的站点观察候选模型。" }}
              </td>
            </tr>
            <tr v-for="cand in filteredCandidates" v-else :key="cand.modelId">
              <td>
                <div class="stackedCell">
                  <span class="codeBadge">{{ cand.modelId }}</span>
                  <span class="mutedText">
                    建议：{{ cand.suggested.label }} · {{ mediaTypeLabels[cand.suggested.mediaType] }}
                  </span>
                </div>
              </td>
              <td :title="cand.observedGroups.join('、')">
                {{ formatGroupList(cand.observedGroups) }}
              </td>
              <td :title="cand.observedEndpoints.join(', ')">
                <span :class="cand.observedEndpoints.length ? '' : 'mutedText'">
                  {{ formatEndpointSummary(cand.observedEndpoints) }}
                </span>
              </td>
              <td class="tabularCell">{{ formatDateTime(cand.lastSeenAt) }}</td>
              <td>
                <div class="stackedCell gapHintCell">
                  <div>
                    <span :class="['statusBadge', gapBadgeOf(cand).tone]">
                      {{ gapBadgeOf(cand).label }}
                    </span>
                  </div>
                  <span class="mutedText gapDetailText">{{ gapBadgeOf(cand).detail }}</span>
                </div>
              </td>
              <td>
                <button
                  type="button"
                  :disabled="loading || saving"
                  @click="openPrefillModal(cand, $event)"
                >
                  一键登记
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <teleport to="body">
      <div
        v-if="modalOpen"
        class="dialogScrim"
        role="dialog"
        aria-modal="true"
        aria-labelledby="siteModelDialogHeading"
        @click.self="closeModal"
        @keydown="handleDialogKeydown"
      >
        <div ref="dialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
          <header class="dialogHeader">
            <span
              class="dialogBadge"
              :data-tone="deleteConfirming ? 'danger' : modalMode !== 'edit' ? 'brand' : undefined"
              aria-hidden="true"
            >
              <svg v-if="deleteConfirming" width="24" height="24" viewBox="0 0 24 24" fill="none">
                <path d="M4 7H20M9 7V5C9 4.45 9.45 4 10 4H14C14.55 4 15 4.45 15 5V7M6 7L6.9 19.1C6.98 20.17 7.87 21 8.94 21H15.06C16.13 21 17.02 20.17 17.1 19.1L18 7" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <svg v-else width="24" height="24" viewBox="0 0 24 24" fill="none">
                <path d="M12 5V19M5 12H19" v-if="modalMode !== 'edit'" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" />
                <path d="M4 20H8L18.5 9.5C19.33 8.67 19.33 7.33 18.5 6.5L17.5 5.5C16.67 4.67 15.33 4.67 14.5 5.5L4 16V20Z" v-else stroke="currentColor" stroke-width="1.75" stroke-linejoin="round" />
              </svg>
            </span>
            <h3 id="siteModelDialogHeading">{{ dialogHeadingText }}</h3>
            <p class="dialogSubtitle">{{ tenantLabels[tenant] }}{{ draftModelId ? ` · ${draftModelId}` : "" }}</p>
            <button
              type="button"
              class="iconCloseButton"
              :disabled="saving"
              aria-label="关闭窗口"
              @click="closeModal"
            >
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </button>
          </header>

          <div v-if="modalError" class="modalInlineAlert dangerAlert" role="alert">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ modalError }}</span>
          </div>

          <template v-if="deleteConfirming">
            <p class="dialogMessage">{{ deleteConfirmMessage }}</p>
            <div class="dialogActions">
              <button
                type="button"
                class="dangerButton"
                :disabled="saving"
                :aria-busy="saving"
                @click="submitDelete"
              >
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>确认删除声明</span>
              </button>
              <button type="button" class="ghostButton" :disabled="saving" @click="cancelDeleteConfirm">
                返回
              </button>
            </div>
          </template>

          <form v-else class="siteModelForm" @submit.prevent="submitSave">
            <div
              v-if="draftMediaType === 'video'"
              class="modalInlineAlert warningAlert"
              role="status"
            >
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>
                视频模型的请求体转换与时长/分辨率校验依赖代码侧适配器（packages/providers/src/compat/videoChannels/）。若为新视频模型，请确认代码适配器已按精确 ID 登记后再开启「启用」。
              </span>
            </div>

            <div
              v-else-if="draftMediaType === 'music'"
              class="modalInlineAlert infoAlert"
              role="status"
            >
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.5" />
                <path d="M8 7.2V11M8 5H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>
                音乐模型须已在 packages/music 登记能力档案，或在下方 JSON 中提供 music 对象（music.modelId 须等于模型 ID）。
              </span>
            </div>

            <label>
              <span>模型 ID</span>
              <input
                v-model.trim="draftModelId"
                required
                maxlength="256"
                pattern="^[^,\s]+$"
                dir="ltr"
                :readonly="modalMode !== 'create'"
                :disabled="saving"
                placeholder="例如 gpt-5.1 或 claude-sonnet-4-5"
              />
            </label>

            <label>
              <span>显示名称</span>
              <input
                v-model.trim="draftLabel"
                required
                maxlength="128"
                :disabled="saving"
                placeholder="在客户端展示的模型名称"
              />
            </label>

            <label>
              <span>媒体类型</span>
              <select v-model="draftMediaType" :disabled="saving" @change="handleMediaTypeChange">
                <option value="text">文本（text）</option>
                <option value="image">图像（image）</option>
                <option value="video">视频（video）</option>
                <option value="audio">语音（audio）</option>
                <option value="music">音乐（music）</option>
              </select>
            </label>

            <label v-if="draftMediaType === 'text'">
              <span>最大输出 Token（选填）</span>
              <input
                v-model.trim="draftDefaultMaxTokens"
                type="number"
                min="1"
                max="1048576"
                step="1"
                placeholder="留空则使用客户端默认上限"
                :disabled="saving"
              />
            </label>

            <label>
              <span>能力规格（JSON）</span>
              <textarea
                v-model="draftSpecsJson"
                rows="6"
                dir="ltr"
                spellcheck="false"
                :disabled="saving"
              />
              <span class="mutedText fieldSubHint">{{ specsFieldHintByMediaType[draftMediaType] }}</span>
            </label>

            <switchField
              v-model="draftEnabled"
              label="启用该模型（关闭将在本站点模型目录中屏蔽该模型）"
              :disabled="saving"
            />

            <div class="dialogActions">
              <button type="submit" class="primaryButton" :disabled="saving" :aria-busy="saving">
                {{ modalMode === "edit" ? "保存修改" : "保存声明" }}
              </button>
              <button
                v-if="modalMode === 'edit'"
                type="button"
                class="dangerButton"
                :disabled="saving"
                @click="startDeleteConfirm"
              >
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>删除声明</span>
              </button>
              <button type="button" class="ghostButton" :disabled="saving" @click="closeModal">
                取消
              </button>
            </div>
          </form>
        </div>
      </div>
    </teleport>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { tenantLabels, type EndpointType } from "@coda/identity/types";
import switchField from "./switchField.vue";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";
import { navigate, setNavigationBlocked } from "./router";
import {
  ssoAdminApi,
  type SsoAdminMediaType,
  type SsoAdminModelRegistrationGap,
  type SsoAdminSiteModelCandidate,
  type SsoAdminSiteModelItem,
  type SsoAdminSiteSettingsView,
  type SsoAdminSiteTenantId,
} from "./adminApi";

type ModalMode = "create" | "prefill" | "edit";

const props = defineProps<{
  tenant: SsoAdminSiteTenantId;
  busy: boolean;
  dialogOpen: boolean;
}>();

const emit = defineEmits<{
  "update:busy": [value: boolean];
  "update:dialogOpen": [value: boolean];
  notice: [text: string];
  error: [text: string];
}>();

const loading = ref(false);
const saving = ref(false);
const siteSettings = ref<SsoAdminSiteSettingsView | null>(null);
const items = ref<SsoAdminSiteModelItem[]>([]);
const candidates = ref<SsoAdminSiteModelCandidate[]>([]);
const searchQuery = ref("");
const groupFilter = ref("");

const modalOpen = ref(false);
const modalMode = ref<ModalMode>("create");
const deleteConfirming = ref(false);
const openedDirectlyInDelete = ref(false);
const prefillGap = ref<SsoAdminModelRegistrationGap>("genericSpecs");
const modalError = ref("");

const draftModelId = ref("");
const draftLabel = ref("");
const draftMediaType = ref<SsoAdminMediaType>("text");
const draftDefaultMaxTokens = ref("");
const draftSpecsJson = ref("{}");
const draftEnabled = ref(true);
const draftExpectedUpdatedAt = ref<string | null>(null);

const dialogRef = ref<HTMLElement>();
let lastTriggerEl: HTMLElement | null = null;
let loadSeq = 0;

const mediaTypeLabels: Readonly<Record<SsoAdminMediaType, string>> = {
  text: "文本",
  image: "图像",
  video: "视频",
  audio: "语音",
  music: "音乐",
};

const endpointShortLabels: Readonly<Record<EndpointType, string>> = {
  openai: "Chat",
  "openai-response": "Responses",
  "openai-response-compact": "Compact",
  "openai-completion": "Completions",
  anthropic: "Anthropic",
  gemini: "Gemini",
  embeddings: "Embeddings",
  "gemini-embedding": "Gemini Emb",
  "jina-rerank": "Rerank",
  "image-generation": "生图",
  "image-edit": "修图",
  "audio-speech": "TTS",
  "audio-transcription": "STT",
  "audio-translation": "语音翻译",
  "audio-generation": "音频生成",
  "openai-video": "OpenAI 视频",
  "video-generation": "视频生成",
  music: "音乐",
  moderation: "审核",
};

const specsFieldHintByMediaType: Readonly<Record<SsoAdminMediaType, string>> = {
  text: "可选键：contextWindow、reasoningLevels、streaming、toolCalls",
  image: "可选键：modes、imageSizes、imageRatios、qualities、outputFormats、maxReferences、supportsMask、vendor、endpointStyle",
  video: "可选键：vendor、endpointStyle、modes、durationResolutionMap、audio",
  audio: "可选键：voices、formats、sampleRates、maxReferences、vendor、endpointStyle",
  music: "可选键：music（含 modelId）、voices、formats、sampleRates、maxReferences、vendor、endpointStyle",
};

const forbiddenSpecsKeys = new Set([
  "id",
  "modelId",
  "label",
  "type",
  "protocol",
  "maxOutputTokens",
  "specPricing",
  "supportedProtocols",
  "supportedEndpoints",
  "preferredProtocol",
  "preferredEndpoint",
]);

watch([loading, saving], ([isLoading, isSaving]) => {
  emit("update:busy", isLoading || isSaving);
});

watch(modalOpen, isOpen => {
  emit("update:dialogOpen", isOpen);
});

onBeforeUnmount(() => {
  emit("update:busy", false);
  emit("update:dialogOpen", false);
});

const directoryModeDescription = computed(() => {
  if (siteSettings.value?.declaredModelsOnly) {
    return "当前仅向用户列出下方已声明且启用的模型；未声明的观察候选不会出现在用户模型目录中，点击「一键登记」即可纳入。";
  }
  return "当前允许向用户列出站点全部可用模型：已声明且启用的模型按显式能力规格下发，设为「停用」的声明模型将对用户隐藏；未声明模型按兼容层通用推导规格列出。";
});

const enabledDeclaredCount = computed(() => items.value.filter(item => item.enabled).length);
const gapCandidateCount = computed(() =>
  candidates.value.filter(item => item.registrationGap !== "genericSpecs").length,
);

const hasUnobservedDeclared = computed(() => items.value.some(item => item.observedGroups.length === 0));

const availableObservedGroups = computed(() => {
  const set = new Set<string>();
  for (const item of items.value) {
    for (const grp of item.observedGroups) set.add(grp);
  }
  for (const cand of candidates.value) {
    for (const grp of cand.observedGroups) set.add(grp);
  }
  return [...set].sort((a, b) => a.localeCompare(b));
});

const filteredItems = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const grp = groupFilter.value;
  return items.value.filter(item => {
    if (grp === "__unobserved__" && item.observedGroups.length > 0) return false;
    if (grp && grp !== "__unobserved__" && !item.observedGroups.includes(grp)) return false;
    if (!q) return true;
    return (
      item.modelId.toLowerCase().includes(q)
      || item.label.toLowerCase().includes(q)
      || item.observedGroups.some(g => g.toLowerCase().includes(q))
    );
  });
});

const filteredCandidates = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const grp = groupFilter.value;
  if (grp === "__unobserved__") return [];
  return candidates.value.filter(cand => {
    if (grp && !cand.observedGroups.includes(grp)) return false;
    if (!q) return true;
    return (
      cand.modelId.toLowerCase().includes(q)
      || cand.suggested.label.toLowerCase().includes(q)
      || cand.observedGroups.some(g => g.toLowerCase().includes(q))
    );
  });
});

const dialogHeadingText = computed(() => {
  if (deleteConfirming.value) return "删除站点模型声明";
  if (modalMode.value === "create") return "新建模型能力声明";
  if (modalMode.value === "prefill") return "登记观察候选模型";
  return "编辑模型能力声明";
});

const deleteConfirmMessage = computed(() => {
  if (siteSettings.value?.declaredModelsOnly) {
    return `确定删除模型「${draftModelId.value}」的能力声明？当前站点开启了「仅列出已声明模型」，删除后该模型将不再向用户列出；若它曾在分组中出现，将回到「未声明观察候选」列表。`;
  }
  return `确定删除模型「${draftModelId.value}」的能力声明？删除后该模型将恢复按兼容层通用推导规格列出（若此前设为停用屏蔽，删除声明后将重新对用户可见）。`;
});

async function loadSiteModels() {
  const seq = ++loadSeq;
  loading.value = true;
  try {
    const res = await ssoAdminApi.readSiteModels(props.tenant);
    if (seq !== loadSeq) return;
    siteSettings.value = res.siteSettings;
    items.value = res.items;
    candidates.value = res.candidates;
  } catch (err) {
    if (seq !== loadSeq) return;
    emit("error", err instanceof Error ? err.message : "加载站点模型能力声明失败");
  } finally {
    if (seq === loadSeq) {
      loading.value = false;
    }
  }
}

async function refresh() {
  await loadSiteModels();
}

defineExpose({ refresh });

watch(
  () => props.tenant,
  () => {
    if (!saving.value) {
      modalOpen.value = false;
      deleteConfirming.value = false;
      modalError.value = "";
    }
    searchQuery.value = "";
    groupFilter.value = "";
    void loadSiteModels();
  },
  { immediate: true },
);

function goToSiteUpstreams() {
  navigate(`/sso/admin/upstreams?tenant=${props.tenant}`);
}

function formatGroupList(groups: readonly string[]): string {
  if (!groups.length) return "-";
  if (groups.length <= 3) return groups.join("、");
  return `${groups.slice(0, 3).join("、")} 等 ${groups.length} 个`;
}

function formatEndpointSummary(eps: readonly EndpointType[]): string {
  if (!eps.length) return "未显式声明";
  return eps.map(ep => endpointShortLabels[ep] ?? ep).join(" / ");
}

function formatDateTime(iso: string | null): string {
  if (!iso) return "-";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString("zh-CN", { hour12: false });
}

function formatSpecsTooltip(specs: Record<string, unknown>): string {
  const keys = Object.keys(specs);
  if (!keys.length) return "通用默认规格（{}）";
  return JSON.stringify(specs, null, 2);
}

function summarizeItemSpecs(item: SsoAdminSiteModelItem): string {
  const specs = item.specs ?? {};
  const parts: string[] = [];
  if (item.mediaType === "text") {
    if (typeof item.defaultMaxTokens === "number") parts.push(`最大输出 ${item.defaultMaxTokens}`);
    if (typeof specs.contextWindow === "number") parts.push(`上下文 ${specs.contextWindow}`);
    if (Array.isArray(specs.reasoningLevels) && specs.reasoningLevels.length) {
      parts.push(`思考 [${specs.reasoningLevels.join("/")}]`);
    }
    if (specs.streaming === false) parts.push("非流式");
    if (specs.toolCalls === false) parts.push("无工具");
  } else if (item.mediaType === "image") {
    if (Array.isArray(specs.modes) && specs.modes.length) parts.push(`模式 ${specs.modes.join("/")}`);
    if (Array.isArray(specs.imageSizes) && specs.imageSizes.length) parts.push(`${specs.imageSizes.length} 种尺寸`);
    if (Array.isArray(specs.imageRatios) && specs.imageRatios.length) parts.push(`${specs.imageRatios.length} 种比例`);
    if (typeof specs.maxReferences === "number") parts.push(`参考图 ≤${specs.maxReferences}`);
    if (specs.supportsMask === true) parts.push("蒙版");
  } else if (item.mediaType === "video") {
    if (typeof specs.vendor === "string") parts.push(specs.vendor);
    if (Array.isArray(specs.modes) && specs.modes.length) parts.push(`${specs.modes.length} 种模式`);
    if (Array.isArray(specs.durationResolutionMap) && specs.durationResolutionMap.length) {
      parts.push(`${specs.durationResolutionMap.length} 组时长×分辨率`);
    }
    if (specs.audio === true) parts.push("支持音频");
    else if (specs.audio === "optional") parts.push("音频可选");
  } else if (item.mediaType === "audio") {
    if (Array.isArray(specs.voices) && specs.voices.length) parts.push(`${specs.voices.length} 音色`);
    if (Array.isArray(specs.formats) && specs.formats.length) parts.push(`格式 ${specs.formats.join("/")}`);
    if (Array.isArray(specs.sampleRates) && specs.sampleRates.length) parts.push(`${specs.sampleRates.length} 采样率`);
  } else if (item.mediaType === "music") {
    parts.push(specs.music ? "已内联音乐能力" : "依赖代码音乐档案");
    if (typeof specs.vendor === "string") parts.push(specs.vendor);
  }
  return parts.length ? parts.join(" · ") : "通用默认规格";
}

function gapBadgeOf(cand: SsoAdminSiteModelCandidate): {
  tone: "toneWarning" | "toneNeutral";
  label: string;
  detail: string;
} {
  if (cand.registrationGap === "videoAdapter") {
    return {
      tone: "toneWarning",
      label: "需代码视频适配器",
      detail: "须在 packages/providers 视频渠道登记表按精确 ID 登记适配器，仅后台声明无法适配参数",
    };
  }
  if (cand.registrationGap === "musicCapability") {
    return {
      tone: "toneWarning",
      label: "需音乐能力声明",
      detail: "须在 packages/music 登记档案，或一键登记后在 JSON 中补齐 music 字段",
    };
  }
  return {
    tone: "toneNeutral",
    label: "通用规格待核对",
    detail: cand.currentlyListed ? "当前按通用推导规格列出" : "白名单模式下当前未向用户列出",
  };
}

function rememberTrigger(event?: Event) {
  const target = event?.currentTarget;
  if (target instanceof HTMLElement) {
    lastTriggerEl = target;
  } else if (document.activeElement instanceof HTMLElement) {
    lastTriggerEl = document.activeElement;
  } else {
    lastTriggerEl = null;
  }
}

function restoreTriggerFocus() {
  const trigger = lastTriggerEl;
  lastTriggerEl = null;
  if (trigger && trigger.isConnected) {
    trigger.focus();
    return;
  }
  const heading = document.getElementById("modelsHeading");
  if (heading instanceof HTMLElement) {
    heading.focus();
  }
}

async function openDialogWithFocus() {
  modalOpen.value = true;
  await nextTick();
  focusFirstAction(dialogRef.value);
}

function openCreateModal(event?: Event) {
  rememberTrigger(event);
  modalMode.value = "create";
  deleteConfirming.value = false;
  openedDirectlyInDelete.value = false;
  prefillGap.value = "genericSpecs";
  modalError.value = "";
  draftModelId.value = "";
  draftLabel.value = "";
  draftMediaType.value = "text";
  draftDefaultMaxTokens.value = "";
  draftSpecsJson.value = "{}";
  draftEnabled.value = true;
  draftExpectedUpdatedAt.value = null;
  void openDialogWithFocus();
}

function openEditModal(item: SsoAdminSiteModelItem, event?: Event) {
  rememberTrigger(event);
  modalMode.value = "edit";
  deleteConfirming.value = false;
  openedDirectlyInDelete.value = false;
  prefillGap.value = "genericSpecs";
  modalError.value = "";
  draftModelId.value = item.modelId;
  draftLabel.value = item.label;
  draftMediaType.value = item.mediaType;
  draftDefaultMaxTokens.value = item.mediaType === "text" && typeof item.defaultMaxTokens === "number"
    ? String(item.defaultMaxTokens)
    : "";
  draftSpecsJson.value = JSON.stringify(item.specs ?? {}, null, 2);
  draftEnabled.value = item.enabled;
  draftExpectedUpdatedAt.value = item.updatedAt;
  void openDialogWithFocus();
}

function openDeleteConfirm(item: SsoAdminSiteModelItem, event?: Event) {
  rememberTrigger(event);
  modalMode.value = "edit";
  deleteConfirming.value = true;
  openedDirectlyInDelete.value = true;
  prefillGap.value = "genericSpecs";
  modalError.value = "";
  draftModelId.value = item.modelId;
  draftLabel.value = item.label;
  draftMediaType.value = item.mediaType;
  draftDefaultMaxTokens.value = item.mediaType === "text" && typeof item.defaultMaxTokens === "number"
    ? String(item.defaultMaxTokens)
    : "";
  draftSpecsJson.value = JSON.stringify(item.specs ?? {}, null, 2);
  draftEnabled.value = item.enabled;
  draftExpectedUpdatedAt.value = item.updatedAt;
  void openDialogWithFocus();
}

function openPrefillModal(cand: SsoAdminSiteModelCandidate, event?: Event) {
  rememberTrigger(event);
  modalMode.value = "prefill";
  deleteConfirming.value = false;
  openedDirectlyInDelete.value = false;
  prefillGap.value = cand.registrationGap;
  modalError.value = "";
  draftModelId.value = cand.modelId;
  draftLabel.value = cand.suggested.label;
  draftMediaType.value = cand.suggested.mediaType;
  draftDefaultMaxTokens.value =
    cand.suggested.mediaType === "text" && typeof cand.suggested.defaultMaxTokens === "number"
      ? String(cand.suggested.defaultMaxTokens)
      : "";
  draftSpecsJson.value = JSON.stringify(cand.suggested.specs ?? {}, null, 2);
  draftEnabled.value = cand.registrationGap === "genericSpecs";
  draftExpectedUpdatedAt.value = null;
  void openDialogWithFocus();
}

function handleMediaTypeChange() {
  modalError.value = "";
  if (draftMediaType.value !== "text") {
    draftDefaultMaxTokens.value = "";
  }
}

async function startDeleteConfirm() {
  modalError.value = "";
  deleteConfirming.value = true;
  openedDirectlyInDelete.value = false;
  await nextTick();
  focusFirstAction(dialogRef.value);
}

async function cancelDeleteConfirm() {
  if (saving.value) return;
  if (openedDirectlyInDelete.value) {
    closeModal();
    return;
  }
  deleteConfirming.value = false;
  modalError.value = "";
  await nextTick();
  focusFirstAction(dialogRef.value);
}

function closeModal() {
  if (saving.value) return;
  modalOpen.value = false;
  deleteConfirming.value = false;
  modalError.value = "";
  void nextTick(() => restoreTriggerFocus());
}

function handleDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, closeModal);
}

function parseAndValidateForm(): {
  modelId: string;
  label: string;
  mediaType: SsoAdminMediaType;
  defaultMaxTokens: number | null;
  specs: Record<string, unknown>;
} | null {
  const modelId = draftModelId.value.trim();
  if (!modelId || /[\s,]/.test(modelId) || modelId.length > 256) {
    modalError.value = "模型 ID 必填，不可包含空白字符或英文逗号，且长度不超过 256。";
    return null;
  }
  const label = draftLabel.value.trim();
  if (!label || label.length > 128) {
    modalError.value = "显示名称必填，且长度不超过 128。";
    return null;
  }
  let defaultMaxTokens: number | null = null;
  if (draftMediaType.value === "text" && draftDefaultMaxTokens.value.trim() !== "") {
    const parsedMax = Number(draftDefaultMaxTokens.value.trim());
    if (!Number.isInteger(parsedMax) || parsedMax < 1 || parsedMax > 1048576) {
      modalError.value = "最大输出 Token 须为 1 至 1048576 之间的整数，或留空。";
      return null;
    }
    defaultMaxTokens = parsedMax;
  }

  const rawJson = draftSpecsJson.value.trim() || "{}";
  let parsedSpecs: unknown;
  try {
    parsedSpecs = JSON.parse(rawJson);
  } catch {
    modalError.value = "能力规格（JSON）不是合法的 JSON 对象。";
    return null;
  }
  if (!parsedSpecs || typeof parsedSpecs !== "object" || Array.isArray(parsedSpecs)) {
    modalError.value = "能力规格（JSON）顶层必须为 JSON 对象（例如 {}）。";
    return null;
  }
  const specsObj = parsedSpecs as Record<string, unknown>;
  for (const key of Object.keys(specsObj)) {
    if (forbiddenSpecsKeys.has(key)) {
      modalError.value = `能力规格（JSON）不可包含顶层保留字段「${key}」，请使用上方对应表单项或策略设置。`;
      return null;
    }
  }
  if (
    draftMediaType.value === "music"
    && specsObj.music
    && typeof specsObj.music === "object"
    && !Array.isArray(specsObj.music)
  ) {
    const musicModelId = (specsObj.music as Record<string, unknown>).modelId;
    if (typeof musicModelId === "string" && musicModelId !== modelId) {
      modalError.value = `音乐能力声明 music.modelId（${musicModelId}）必须与当前模型 ID（${modelId}）一致。`;
      return null;
    }
  }

  return {
    modelId,
    label,
    mediaType: draftMediaType.value,
    defaultMaxTokens,
    specs: specsObj,
  };
}

async function submitSave() {
  if (saving.value) return;
  modalError.value = "";
  const validated = parseAndValidateForm();
  if (!validated) return;

  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.saveSiteModel({
      action: "save",
      tenant: props.tenant,
      modelId: validated.modelId,
      label: validated.label,
      mediaType: validated.mediaType,
      defaultMaxTokens: validated.defaultMaxTokens,
      enabled: draftEnabled.value,
      specs: validated.specs,
      expectedUpdatedAt: draftExpectedUpdatedAt.value,
    });
    modalOpen.value = false;
    await loadSiteModels();
    emit("notice", `已保存模型「${validated.modelId}」的能力声明。`);
    void nextTick(() => restoreTriggerFocus());
  } catch (err) {
    modalError.value = err instanceof Error ? err.message : "保存站点模型能力声明失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

async function submitDelete() {
  if (saving.value || !draftModelId.value) return;
  modalError.value = "";
  const targetModelId = draftModelId.value;

  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.saveSiteModel({
      action: "delete",
      tenant: props.tenant,
      modelId: targetModelId,
      expectedUpdatedAt: draftExpectedUpdatedAt.value!,
    });
    modalOpen.value = false;
    deleteConfirming.value = false;
    await loadSiteModels();
    emit("notice", `已删除模型「${targetModelId}」的能力声明。`);
    void nextTick(() => restoreTriggerFocus());
  } catch (err) {
    modalError.value = err instanceof Error ? err.message : "删除站点模型能力声明失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

async function toggleDeclaredModel(item: SsoAdminSiteModelItem, nextEnabled: boolean) {
  if (saving.value || loading.value) return;
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.saveSiteModel({
      action: "save",
      tenant: props.tenant,
      modelId: item.modelId,
      label: item.label,
      mediaType: item.mediaType,
      defaultMaxTokens: item.mediaType === "text" ? item.defaultMaxTokens : null,
      enabled: nextEnabled,
      specs: item.specs,
      expectedUpdatedAt: item.updatedAt,
    });
    await loadSiteModels();
    emit("notice", nextEnabled ? `已启用模型「${item.modelId}」。` : `已停用并在目录中屏蔽模型「${item.modelId}」。`);
  } catch (err) {
    emit("error", err instanceof Error ? err.message : "更新模型启用状态失败");
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}
</script>

<style lang="scss" scoped>
.siteModelsContainer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
}

.siteModelsSummaryCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.summaryTitleGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.summaryTitleRow {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace8);

  h3 {
    margin: 0;
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
    font-weight: 600;
  }
}

.siteModelsStats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: var(--uiSpace16);
  margin: 0;
  padding-top: var(--uiSpace12);
  border-top: 1px solid var(--uiBorderSubtle);
}

.statItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);

  dt {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  dd {
    margin: 0;
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
    font-variant-numeric: tabular-nums;
  }
}

.statPrimaryNum {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontHeading);
  line-height: var(--uiLineHeading);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.statBadgeRow {
  align-items: center;
}

.siteModelsFilterRow {
  display: grid;
  grid-template-columns: minmax(220px, 1fr) minmax(180px, 240px);
  gap: var(--uiSpace12);
  padding-top: var(--uiSpace12);
  border-top: 1px solid var(--uiBorderSubtle);
}

@media (max-width: 640px) {
  .siteModelsFilterRow {
    grid-template-columns: minmax(0, 1fr);
  }
}

.adminMainPane {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);

  .panelHeader h3 {
    margin: 0;
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
    font-weight: 600;
  }
}

.tableWrap {
  width: 100%;
  overflow-x: auto;
  border-radius: var(--uiRadiusMd);
}

.adminTable {
  width: 100%;
  min-width: 760px;
  border-collapse: separate;
  border-spacing: 0;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
}

.adminTable th,
.adminTable td {
  padding: var(--uiSpace12) var(--uiSpace16);
  border-bottom: 1px solid var(--uiBorderSubtle);
  vertical-align: middle;
  white-space: nowrap;
}

.adminTable th {
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 600;
}

.adminTable td {
  height: 52px;
}

.adminTable tbody tr:last-child td {
  border-bottom: 0;
}

.adminTable tbody tr:hover {
  background: var(--uiFillSubtle);
}

.adminTable .codeBadge {
  display: inline-block;
  max-width: 280px;
  padding: var(--uiSpace2) var(--uiSpace6);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: normal;
}

.adminTable button {
  min-height: 30px;
  padding: var(--uiSpace4) var(--uiSpace12);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.editableRow {
  cursor: pointer;
}

.adminTable tbody tr:focus-visible {
  outline: none;
  background: var(--uiBrandTintStrong);
}

.tableActionButtons {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
}

.emptyCell {
  text-align: center;
  padding: var(--uiSpace24) var(--uiSpace16);
}

.stackedCell {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  line-height: var(--uiLineBodySm);
  font-variant-numeric: tabular-nums;
}

.stackedCell .mutedText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.subMetaRow {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.specsSummaryText {
  max-width: 320px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextSecondary);
}

.tabularCell {
  font-variant-numeric: tabular-nums;
}

.gapHintCell {
  max-width: 340px;
  white-space: normal;
}

.gapDetailText {
  white-space: normal;
}

.tableSwitch {
  min-height: 0;
}

.tableSwitch :deep(.switchLabel) {
  display: none;
}

.statusBadge {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.toneSuccess {
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
}

.toneWarning {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.toneInfo {
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
}

.toneNeutral {
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
}

.siteModelForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.fieldSubHint {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.modalInlineAlert {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  svg {
    flex-shrink: 0;
    margin-top: var(--uiSpace2);
  }
}

.dangerAlert {
  background: var(--uiDangerTint);
  color: var(--uiDangerText);

  svg {
    color: var(--uiDangerIcon);
  }
}

.warningAlert {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);

  svg {
    color: var(--uiWarningIcon);
  }
}

.infoAlert {
  background: var(--uiInfoTint);
  color: var(--uiInfoText);

  svg {
    color: var(--uiInfoIcon);
  }
}
</style>

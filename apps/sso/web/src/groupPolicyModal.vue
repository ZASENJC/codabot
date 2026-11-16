<template>
  <div
    v-if="open"
    class="dialogScrim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="groupPolicyHeading"
    @click.self="requestClose"
    @keydown="handleKeydown"
  >
    <div ref="dialogRef" class="dialogSurface policyDialogSurface" tabindex="-1">
      <header class="dialogHeader">
        <span class="dialogBadge" :data-tone="isCreating ? 'brand' : undefined" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
            <path d="M4 6h16M7 12h10M10 18h4" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" />
          </svg>
        </span>
        <h3 id="groupPolicyHeading">{{ headingText }}</h3>
        <p class="dialogSubtitle">{{ subtitleText }}</p>
        <button type="button" class="iconCloseButton" :disabled="saving" aria-label="关闭分组策略窗口" @click="requestClose">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      </header>

      <div v-if="localError" class="policyInlineError" role="alert">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
          <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span>{{ localError }}</span>
      </div>

      <form class="policyForm" @submit.prevent="submitSave">
        <section class="policyBlock" aria-labelledby="policyBasicTitle">
          <h4 id="policyBasicTitle" class="policyBlockTitle">基本</h4>
          <label v-if="isCreating">
            <span>分组标识（站点上游分组名）</span>
            <input
              v-model.trim="draftGroupKey"
              required
              maxlength="256"
              placeholder="例如 Codex-Only"
              :disabled="saving"
            />
          </label>
          <switchField v-model="draftVisible" label="向用户显示此分组" :disabled="saving" />
          <label>
            <span>备注（选填）</span>
            <input
              v-model.trim="draftNote"
              maxlength="512"
              placeholder="仅供管理员备忘，最多 512 字"
              :disabled="saving"
            />
          </label>
        </section>

        <section class="policyBlock" aria-labelledby="policyEndpointTitle">
          <h4 id="policyEndpointTitle" class="policyBlockTitle">端点</h4>
          <div class="fieldGroup">
            <span class="fieldCaption">端点模式</span>
            <div class="segmentedBar" role="group" aria-label="端点模式">
              <button
                v-for="item in endpointModeOptions"
                :key="item.value"
                type="button"
                :class="{ activeSegment: draftEndpointMode === item.value }"
                :aria-pressed="draftEndpointMode === item.value"
                :disabled="saving"
                @click="selectEndpointMode(item.value)"
              >
                {{ item.label }}
              </button>
            </div>
            <span class="mutedText modeHintText">{{ endpointModeHint }}</span>
          </div>

          <div class="endpointGroupsWrap">
            <div v-for="group in endpointGroups" :key="group.key" class="endpointFamilyGroup">
              <span class="familyGroupLabel">{{ group.label }}</span>
              <div class="endpointOptionList">
                <label
                  v-for="ep in group.items"
                  :key="ep.type"
                  :class="['endpointCheckRow', { disabledCheckRow: draftEndpointMode === 'inherit' || saving }]"
                >
                  <input
                    type="checkbox"
                    :checked="draftEndpointSet.has(ep.type)"
                    :disabled="draftEndpointMode === 'inherit' || saving"
                    @change="toggleEndpoint(ep.type, ($event.target as HTMLInputElement).checked)"
                  />
                  <span class="endpointTitleText">{{ ep.label }}</span>
                  <span class="endpointCodeTag">{{ ep.type }}</span>
                  <span :class="['upstreamSourceTag', upstreamBadgeOf(ep.type).active ? 'upstreamDeclared' : '']">
                    {{ upstreamBadgeOf(ep.type).text }}
                  </span>
                </label>
              </div>
            </div>
          </div>

          <label>
            <span>文本族首选端点</span>
            <select v-model="draftPreferredEndpoint" :disabled="saving">
              <option value="">自动（不指定）</option>
              <option
                v-for="opt in preferredEndpointOptions"
                :key="opt.value"
                :value="opt.value"
                :disabled="isPreferredOptionDisabled(opt.value)"
              >
                {{ opt.label }}{{ isPreferredOptionDisabled(opt.value) ? "（未在当前勾选端点内）" : "" }}
              </option>
            </select>
          </label>
        </section>

        <section class="policyBlock" aria-labelledby="policyModelTitle">
          <div class="policyBlockHeader">
            <h4 id="policyModelTitle" class="policyBlockTitle">模型</h4>
            <span v-if="activeDraftOverrideCount > 0" class="statusBadge toneInfo">
              单模型覆盖 {{ activeDraftOverrideCount }}
            </span>
          </div>

          <div class="fieldGroup">
            <span class="fieldCaption">模型筛选模式</span>
            <div class="segmentedBar" role="group" aria-label="模型筛选模式">
              <button
                v-for="item in modelFilterOptions"
                :key="item.value"
                type="button"
                :class="{ activeSegment: draftModelFilterMode === item.value }"
                :aria-pressed="draftModelFilterMode === item.value"
                :disabled="saving"
                @click="draftModelFilterMode = item.value"
              >
                {{ item.label }}
              </button>
            </div>
          </div>

          <template v-if="displayModels.length > 0 || draftModelFilterMode !== 'all'">
            <div class="inlineModelAddRow">
              <input
                v-model.trim="modelSearchOrAdd"
                type="search"
                maxlength="256"
                :placeholder="modelSearchPlaceholder"
                :disabled="saving"
                @keydown.enter.prevent="handleModelInputEnter"
              />
              <button
                v-if="draftModelFilterMode !== 'all' && canAddManualModel"
                type="button"
                :disabled="saving"
                @click="addManualModelId"
              >
                添加模型
              </button>
            </div>

            <div v-if="draftModelFilterMode !== 'all' && extraSelectedModels.length" class="manualModelsWrap">
              <span class="fieldCaption">手动指定模型（{{ extraSelectedModels.length }}）</span>
              <div class="chipRow">
                <button
                  v-for="modelId in extraSelectedModels"
                  :key="modelId"
                  type="button"
                  class="modelChipButton"
                  :disabled="saving"
                  :aria-label="`移除 ${modelId}`"
                  @click="toggleModelFilter(modelId, false)"
                >
                  <span>{{ modelId }}</span>
                  <span aria-hidden="true">×</span>
                </button>
              </div>
            </div>

            <div v-if="filteredDisplayModels.length" class="knownModelList">
              <div
                v-for="item in filteredDisplayModels"
                :key="item.modelId"
                class="modelPolicyItem"
              >
                <div class="modelPolicyRow">
                  <input
                    v-if="draftModelFilterMode !== 'all'"
                    type="checkbox"
                    :checked="draftModelFilterSet.has(item.modelId)"
                    :disabled="saving"
                    :aria-label="`筛选模型 ${item.modelId}`"
                    @change="toggleModelFilter(item.modelId, ($event.target as HTMLInputElement).checked)"
                  />
                  <span class="endpointTitleText modelRowIdText">{{ item.modelId }}</span>
                  <span class="modelMediaTag">
                    {{ item.isOrphanOverride ? "离表覆盖" : (mediaTypeLabels[item.mediaType] ?? item.mediaType) }}
                  </span>
                  <div class="modelRowBadges">
                    <span
                      v-if="!item.isOrphanOverride"
                      :class="['statusBadge', modelBasisBadge(item).tone]"
                      :title="modelBasisBadge(item).title"
                    >
                      {{ modelBasisBadge(item).label }}
                    </span>
                    <span
                      v-if="modelOverrideBadge(item.modelId)"
                      :class="['statusBadge', modelOverrideBadge(item.modelId)!.tone]"
                    >
                      {{ modelOverrideBadge(item.modelId)!.label }}
                    </span>
                    <button
                      type="button"
                      class="ghostButton modelExpandButton"
                      :aria-expanded="expandedModelId === item.modelId"
                      :disabled="saving"
                      @click="toggleExpandModel(item.modelId)"
                    >
                      <span>{{ expandedModelId === item.modelId ? "收起" : "覆盖" }}</span>
                      <svg
                        width="14"
                        height="14"
                        viewBox="0 0 16 16"
                        fill="none"
                        aria-hidden="true"
                        :class="{ chevronOpen: expandedModelId === item.modelId }"
                      >
                        <path
                          d="M4 6L8 10L12 6"
                          stroke="currentColor"
                          stroke-width="1.75"
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                      </svg>
                    </button>
                  </div>
                </div>

                <div v-if="expandedModelId === item.modelId" class="modelOverridePanel">
                  <span class="modelBaselineText">{{ modelBaselineSummary(item) }}</span>

                  <switchField
                    :modelValue="modelDraftOf(item.modelId).hidden"
                    label="隐藏该分组下的此模型"
                    :disabled="saving"
                    @update:modelValue="setModelHidden(item.modelId, $event)"
                  />

                  <div class="fieldGroup">
                    <span class="fieldCaption">单模型端点模式</span>
                    <div class="segmentedBar" role="group" :aria-label="`${item.modelId} 端点模式`">
                      <button
                        v-for="opt in modelEndpointModeOptions"
                        :key="opt.value"
                        type="button"
                        :class="{ activeSegment: modelDraftOf(item.modelId).endpointMode === opt.value }"
                        :aria-pressed="modelDraftOf(item.modelId).endpointMode === opt.value"
                        :disabled="saving"
                        @click="selectModelEndpointMode(item, opt.value)"
                      >
                        {{ opt.label }}
                      </button>
                    </div>
                  </div>

                  <div v-if="modelDraftOf(item.modelId).endpointMode !== 'inherit'" class="endpointGroupsWrap">
                    <div
                      v-for="group in compatibleEndpointGroupsForItem(item)"
                      :key="group.key"
                      class="endpointFamilyGroup"
                    >
                      <span class="familyGroupLabel">{{ group.label }}</span>
                      <div class="endpointOptionList">
                        <label
                          v-for="ep in group.items"
                          :key="ep.type"
                          :class="['endpointCheckRow', { disabledCheckRow: saving }]"
                        >
                          <input
                            type="checkbox"
                            :checked="modelDraftOf(item.modelId).endpoints.includes(ep.type)"
                            :disabled="saving"
                            @change="toggleModelEndpoint(item.modelId, ep.type, ($event.target as HTMLInputElement).checked)"
                          />
                          <span class="endpointTitleText">{{ ep.label }}</span>
                          <span class="endpointCodeTag">{{ ep.type }}</span>
                        </label>
                      </div>
                    </div>
                  </div>

                  <label v-if="item.isOrphanOverride || item.mediaType === 'text'">
                    <span>文本族首选端点（单模型）</span>
                    <select
                      :value="modelDraftOf(item.modelId).preferredEndpoint"
                      :disabled="saving"
                      @change="setModelPreferredEndpoint(item.modelId, ($event.target as HTMLSelectElement).value)"
                    >
                      <option value="">自动（继承分组或模型默认）</option>
                      <option
                        v-for="opt in preferredEndpointOptions"
                        :key="opt.value"
                        :value="opt.value"
                        :disabled="isModelPreferredOptionDisabled(item.modelId, opt.value)"
                      >
                        {{ opt.label }}{{ isModelPreferredOptionDisabled(item.modelId, opt.value) ? "（未在勾选端点内）" : "" }}
                      </option>
                    </select>
                  </label>

                  <div v-if="isActiveModelOverride(modelDraftOf(item.modelId))" class="modelOverrideFooter">
                    <button
                      type="button"
                      class="ghostButton modelResetButton"
                      :disabled="saving"
                      @click="resetSingleModelDraft(item.modelId)"
                    >
                      恢复继承
                    </button>
                  </div>
                </div>
              </div>
            </div>
            <p v-else-if="displayModels.length" class="mutedText">
              未找到匹配的分组内模型。
            </p>
            <p v-else class="mutedText">
              当前暂无上游分组模型清单，可直接输入真实模型 ID 添加。
            </p>
          </template>
          <p v-else class="mutedText">
            暂无该分组模型明细；待上游渠道或站点同步分组模型后，可在此针对单个模型做显隐与端点覆盖。
          </p>
        </section>

        <section class="policyBlock" aria-labelledby="policyPreviewTitle">
          <h4 id="policyPreviewTitle" class="policyBlockTitle">预览</h4>
          <template v-if="knownModels.length">
            <div class="previewSummaryRow" role="status">
              <span :class="['statusBadge', previewDiff.removed.length ? 'toneWarning' : 'toneNeutral']">
                将不再列出 {{ previewDiff.removed.length }} 个条目
              </span>
              <span v-if="previewDiff.added.length" class="statusBadge toneSuccess">
                将恢复列出 {{ previewDiff.added.length }} 个条目
              </span>
              <span :class="['statusBadge', previewDiff.endpointChanged.length ? 'toneInfo' : 'toneNeutral']">
                {{ previewDiff.endpointChanged.length }} 个条目端点变化
              </span>
            </div>

            <div v-if="previewDiff.excluded.length" class="previewListWrap">
              <span class="fieldCaption">不列出的条目及原因（{{ previewDiff.excluded.length }}）</span>
              <div class="previewRows">
                <div v-for="item in previewDiff.excluded.slice(0, 24)" :key="item.entryId" class="previewRowItem">
                  <span class="previewEntryId">{{ item.modelId }}</span>
                  <span class="previewReasonText">{{ item.reasonText }}</span>
                </div>
                <span v-if="previewDiff.excluded.length > 24" class="mutedText">
                  其余 {{ previewDiff.excluded.length - 24 }} 条原因相同，已折叠显示
                </span>
              </div>
            </div>

            <div v-if="previewDiff.endpointChanged.length" class="previewListWrap">
              <span class="fieldCaption">端点或首选变化（{{ previewDiff.endpointChanged.length }}）</span>
              <div class="previewRows">
                <div v-for="item in previewDiff.endpointChanged.slice(0, 16)" :key="item.entryId" class="previewRowItem">
                  <span class="previewEntryId">{{ item.modelId }}</span>
                  <span class="previewChangeText">{{ item.summary }}</span>
                </div>
                <span v-if="previewDiff.endpointChanged.length > 16" class="mutedText">
                  其余 {{ previewDiff.endpointChanged.length - 16 }} 条已折叠显示
                </span>
              </div>
            </div>
          </template>
          <p v-else class="mutedText">
            暂无该分组模型明细用于逐条预览；保存后网关与权益读取将立即按此分组策略实时生效。
          </p>
        </section>

        <div class="buttonRow">
          <button type="button" class="ghostButton" :disabled="saving" @click="requestClose">取消</button>
          <button
            v-if="canResetToDefault"
            type="button"
            class="ghostButton"
            :disabled="saving"
            :aria-busy="saving"
            @click="submitReset"
          >
            恢复默认（继承）
          </button>
          <button
            type="submit"
            class="primaryButton"
            :disabled="saving || Boolean(validationError)"
            :aria-busy="saving"
          >
            保存策略
          </button>
        </div>
      </form>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import {
  compatibleEndpointsForMediaType,
  defaultEndpointsForMediaType,
  orderEndpointTypes,
  synthesizeEntryEndpoints,
  type EndpointPolicyMode,
  type ModelFilterMode,
} from "@coda/identity/endpoints";
import { preferredEndpoints, tenantLabels, type EndpointType, type PreferredEndpoint } from "@coda/identity/types";
import switchField from "./switchField.vue";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";
import type {
  SsoAdminEndpointDeclarationSource,
  SsoAdminGroupModelItem,
  SsoAdminGroupModelOverrideInput,
  SsoAdminGroupPolicyRow,
  SsoAdminGroupPolicySaveInput,
  SsoAdminGroupPolicyView,
  SsoAdminTenantId,
} from "./adminApi";

type DraftModelOverride = {
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: "" | PreferredEndpoint;
};

type DisplayModelItem = SsoAdminGroupModelItem & {
  isOrphanOverride?: boolean;
};

const props = defineProps<{
  open: boolean;
  groupItem: SsoAdminGroupPolicyRow | null;
  createTenant: SsoAdminTenantId | null;
  saving: boolean;
  errorText: string;
}>();

const emit = defineEmits<{
  close: [];
  save: [payload: SsoAdminGroupPolicySaveInput];
}>();

const dialogRef = ref<HTMLElement>();
const draftGroupKey = ref("");
const draftVisible = ref(true);
const draftEndpointMode = ref<EndpointPolicyMode>("inherit");
const draftEndpoints = ref<EndpointType[]>([]);
const draftPreferredEndpoint = ref<"" | PreferredEndpoint>("");
const draftModelFilterMode = ref<ModelFilterMode>("all");
const draftModelFilter = ref<string[]>([]);
const draftNote = ref("");
const draftModelOverrides = ref<Record<string, DraftModelOverride>>({});
const expandedModelId = ref<string | null>(null);
const modelSearchOrAdd = ref("");
const clientError = ref("");

const isCreating = computed(() => props.open && !props.groupItem && Boolean(props.createTenant));
const activeTenant = computed<SsoAdminTenantId>(() => props.groupItem?.tenant ?? props.createTenant ?? "coda");

const endpointModeOptions: { value: EndpointPolicyMode; label: string }[] = [
  { value: "inherit", label: "继承上游" },
  { value: "restrict", label: "收窄" },
  { value: "override", label: "覆盖" },
];

const modelEndpointModeOptions: { value: EndpointPolicyMode; label: string }[] = [
  { value: "inherit", label: "继承分组" },
  { value: "restrict", label: "继续收窄" },
  { value: "override", label: "覆盖" },
];

const modelFilterOptions: { value: ModelFilterMode; label: string }[] = [
  { value: "all", label: "全部模型" },
  { value: "allow", label: "仅允许" },
  { value: "deny", label: "排除" },
];

const endpointLabels: Readonly<Record<EndpointType, string>> = {
  openai: "Chat Completions",
  "openai-response": "Responses",
  "openai-response-compact": "Responses Compact",
  "openai-completion": "Completions",
  anthropic: "Anthropic Messages",
  gemini: "Gemini Generate",
  embeddings: "Embeddings",
  "gemini-embedding": "Gemini Embedding",
  "jina-rerank": "Rerank",
  "image-generation": "图片生成",
  "image-edit": "图片编辑",
  "audio-speech": "语音合成",
  "audio-transcription": "语音识别",
  "audio-translation": "语音翻译",
  "audio-generation": "音频生成",
  "openai-video": "OpenAI 视频",
  "video-generation": "视频生成",
  music: "音乐生成",
  moderation: "内容审核",
};

const mediaTypeLabels: Record<string, string> = {
  text: "文本",
  embedding: "向量",
  image: "图片",
  video: "视频",
  audio: "语音",
  music: "音乐",
};

const endpointGroups: { key: string; label: string; items: { type: EndpointType; label: string }[] }[] = [
  {
    key: "text",
    label: "文本",
    items: [
      { type: "openai", label: endpointLabels.openai },
      { type: "openai-response", label: endpointLabels["openai-response"] },
      { type: "openai-response-compact", label: endpointLabels["openai-response-compact"] },
      { type: "openai-completion", label: endpointLabels["openai-completion"] },
      { type: "anthropic", label: endpointLabels.anthropic },
      { type: "gemini", label: endpointLabels.gemini },
    ],
  },
  {
    key: "embedding",
    label: "向量",
    items: [
      { type: "embeddings", label: endpointLabels.embeddings },
      { type: "gemini-embedding", label: endpointLabels["gemini-embedding"] },
    ],
  },
  {
    key: "rerank",
    label: "重排",
    items: [{ type: "jina-rerank", label: endpointLabels["jina-rerank"] }],
  },
  {
    key: "image",
    label: "图片",
    items: [
      { type: "image-generation", label: endpointLabels["image-generation"] },
      { type: "image-edit", label: endpointLabels["image-edit"] },
    ],
  },
  {
    key: "audio",
    label: "语音",
    items: [
      { type: "audio-speech", label: endpointLabels["audio-speech"] },
      { type: "audio-transcription", label: endpointLabels["audio-transcription"] },
      { type: "audio-translation", label: endpointLabels["audio-translation"] },
      { type: "audio-generation", label: endpointLabels["audio-generation"] },
    ],
  },
  {
    key: "video",
    label: "视频",
    items: [
      { type: "openai-video", label: endpointLabels["openai-video"] },
      { type: "video-generation", label: endpointLabels["video-generation"] },
    ],
  },
  {
    key: "music",
    label: "音乐",
    items: [{ type: "music", label: endpointLabels.music }],
  },
  {
    key: "moderation",
    label: "审核",
    items: [{ type: "moderation", label: endpointLabels.moderation }],
  },
];

const preferredEndpointOptions = preferredEndpoints.map(value => ({
  value,
  label: endpointLabels[value],
}));

const headingText = computed(() => {
  if (isCreating.value) return "新增站点分组策略";
  const name = props.groupItem?.label || props.groupItem?.groupKey || "";
  return `分组策略 · ${name}`;
});

const subtitleText = computed(() => {
  const tenantName = activeTenant.value === "coda" ? "Coda 渠道" : tenantLabels[activeTenant.value];
  if (isCreating.value) return `${tenantName} · 预先设置分组可见性、端点与模型筛选`;
  const parts = [tenantName];
  if (props.groupItem?.tenant === "coda" && props.groupItem.upstreamGroupId) {
    parts.push(`上游 ${props.groupItem.channelName || props.groupItem.sourceChannelId || ""} · ${props.groupItem.upstreamGroupId}`);
  }
  if (typeof props.groupItem?.ratio === "number") parts.push(`×${props.groupItem.ratio}`);
  else if (props.groupItem?.subscriptionOnly) parts.push("订阅分组");
  if (props.groupItem?.siteCeiling === "allowed") parts.push("站点上限内");
  else if (props.groupItem?.siteCeiling === "blocked") parts.push("不在站点开放名单");
  const rev = props.groupItem?.policy.revision ?? "0";
  if (rev !== "0") parts.push(`策略 v${rev}`);
  return parts.join(" · ");
});

const endpointModeHint = computed(() => {
  if (draftEndpointMode.value === "inherit") return "直接使用上游渠道或站点的端点声明，不做增删。";
  if (draftEndpointMode.value === "restrict") return "在上游声明范围内收窄为交集；例如只保留 Responses。";
  return "用勾选的端点集合替换上游声明（用于上游漏报或误报端点时修正）。";
});

const draftEndpointSet = computed(() => new Set<EndpointType>(draftEndpoints.value));
const draftModelFilterSet = computed(() => new Set<string>(draftModelFilter.value));

const knownModels = computed<SsoAdminGroupModelItem[]>(() => props.groupItem?.models ?? []);
const knownModelIdSet = computed(() => new Set(knownModels.value.map(item => item.modelId)));

const persistedActiveModelIds = computed(() =>
  new Set((props.groupItem?.modelPolicies ?? []).filter(item => !item.isDefault).map(item => item.modelId)),
);

function isActiveModelOverride(draft: DraftModelOverride | undefined): draft is DraftModelOverride {
  if (!draft) return false;
  return draft.hidden || draft.endpointMode !== "inherit" || Boolean(draft.preferredEndpoint);
}

const activeDraftOverrideCount = computed(() =>
  Object.values(draftModelOverrides.value).filter(item => isActiveModelOverride(item)).length,
);

const displayModels = computed<DisplayModelItem[]>(() => {
  const base: DisplayModelItem[] = knownModels.value.map(item => ({ ...item }));
  const orphanIds = new Set<string>();
  for (const mp of props.groupItem?.modelPolicies ?? []) {
    if (!mp.isDefault && !knownModelIdSet.value.has(mp.modelId)) {
      orphanIds.add(mp.modelId);
    }
  }
  for (const [modelId, draft] of Object.entries(draftModelOverrides.value)) {
    if (isActiveModelOverride(draft) && !knownModelIdSet.value.has(modelId)) {
      orphanIds.add(modelId);
    }
  }
  const sortedOrphans = [...orphanIds].sort((a, b) => a.localeCompare(b));
  for (const modelId of sortedOrphans) {
    const persisted = props.groupItem?.modelPolicies.find(item => item.modelId === modelId);
    base.push({
      entryId: `orphan:${modelId}`,
      modelId,
      label: modelId,
      mediaType: "text",
      isPrimary: false,
      declaredEndpoints: [],
      declarationSource: "none",
      modelPreferredEndpoint: null,
      modelPolicy: persisted ?? {
        modelId,
        hidden: false,
        endpointMode: "inherit",
        endpoints: [],
        preferredEndpoint: null,
        revision: "0",
        updatedAt: null,
        isDefault: true,
      },
      isOrphanOverride: true,
    });
  }
  return base;
});

const modelSearchPlaceholder = computed(() => {
  if (draftModelFilterMode.value === "all") return "搜索分组内模型（可展开单模型覆盖）";
  return displayModels.value.length ? "搜索分组内模型或输入模型 ID 添加" : "输入真实模型 ID 后回车或点添加";
});

const filteredDisplayModels = computed(() => {
  const q = modelSearchOrAdd.value.trim().toLowerCase();
  if (!q) return displayModels.value;
  return displayModels.value.filter(item =>
    item.modelId.toLowerCase().includes(q) || item.label.toLowerCase().includes(q),
  );
});

const extraSelectedModels = computed(() =>
  draftModelFilter.value.filter(id => !knownModelIdSet.value.has(id)),
);

const canAddManualModel = computed(() => {
  const raw = modelSearchOrAdd.value.trim();
  return Boolean(raw) && !/[\s,]/.test(raw) && !draftModelFilterSet.value.has(raw);
});

const canResetToDefault = computed(() =>
  Boolean(props.groupItem && (!props.groupItem.policy.isDefault || props.groupItem.activeModelOverrideCount > 0)),
);

const validationError = computed(() => {
  if (isCreating.value && !draftGroupKey.value.trim()) return "请填写分组标识";
  if (draftEndpointMode.value !== "inherit" && draftEndpoints.value.length === 0) {
    return "收窄或覆盖模式下至少需要勾选一个端点类型";
  }
  if (
    draftEndpointMode.value !== "inherit" &&
    draftPreferredEndpoint.value &&
    !draftEndpointSet.value.has(draftPreferredEndpoint.value)
  ) {
    return "首选端点必须包含在当前勾选的端点集合内";
  }
  const sortedModelEntries = Object.entries(draftModelOverrides.value).sort(([a], [b]) => a.localeCompare(b));
  for (const [modelId, draft] of sortedModelEntries) {
    if (draft.endpointMode !== "inherit" && draft.endpoints.length === 0) {
      return `模型「${modelId}」在收窄或覆盖模式下至少需要勾选一个端点类型`;
    }
    if (
      draft.endpointMode !== "inherit" &&
      draft.preferredEndpoint &&
      !draft.endpoints.includes(draft.preferredEndpoint)
    ) {
      return `模型「${modelId}」的首选端点必须包含在当前勾选的端点集合内`;
    }
  }
  return "";
});

const localError = computed(() => clientError.value || props.errorText);

const sourceTextMap: Readonly<Record<SsoAdminEndpointDeclarationSource, string>> = {
  channel: "渠道目录",
  pricing: "定价来源",
  observed: "观察端点",
  model: "模型级",
};

function upstreamBadgeOf(type: EndpointType): { active: boolean; text: string } {
  const stat = props.groupItem?.upstreamEndpoints.byEndpoint[type];
  if (!stat) return { active: false, text: "无声明" };
  return { active: true, text: `${sourceTextMap[stat.source]} · ${stat.count}` };
}

function formatEndpointListText(eps: readonly EndpointType[]): string {
  return eps.map(ep => endpointLabels[ep] ?? ep).join(" / ");
}

function modelBasisBadge(item: SsoAdminGroupModelItem): {
  tone: "toneInfo" | "toneNeutral";
  label: string;
  title: string;
} {
  const epsText = item.declaredEndpoints.length ? formatEndpointListText(item.declaredEndpoints) : "无";
  if (item.declarationSource === "observed") {
    const seen = item.observedLastSeenAt ? `（最近观察 ${item.observedLastSeenAt}）` : "";
    return {
      tone: "toneInfo",
      label: `观察端点 · ${item.declaredEndpoints.length}`,
      title: `站点分组实测观察端点：${epsText}${seen}`,
    };
  }
  if (item.declarationSource === "channel") {
    return {
      tone: "toneInfo",
      label: `渠道端点 · ${item.declaredEndpoints.length}`,
      title: `来源渠道目录声明：${epsText}`,
    };
  }
  if (item.declarationSource === "pricing") {
    return {
      tone: "toneNeutral",
      label: `定价声明 · ${item.declaredEndpoints.length}`,
      title: `全局定价来源回退声明：${epsText}`,
    };
  }
  if (item.declarationSource === "model") {
    return {
      tone: "toneNeutral",
      label: `模型级 · ${item.declaredEndpoints.length}`,
      title: `站点公开 /api/pricing 模型级并集声明（未区分分组）：${epsText}`,
    };
  }
  return {
    tone: "toneNeutral",
    label: "无声明",
    title: "上游无显式端点声明，按模型媒体类型默认集合推导",
  };
}

function modelOverrideBadge(modelId: string): { tone: "toneWarning" | "toneInfo"; label: string } | null {
  const draft = draftModelOverrides.value[modelId];
  if (!isActiveModelOverride(draft)) return null;
  if (draft.hidden) {
    return { tone: "toneWarning", label: "已隐藏" };
  }
  if (draft.endpointMode !== "inherit") {
    if (draft.endpoints.length === 1) {
      const only = draft.endpoints[0]!;
      return { tone: "toneInfo", label: `仅 ${endpointLabels[only] ?? only}` };
    }
    const modeLabel = draft.endpointMode === "restrict" ? "收窄" : "覆盖";
    return { tone: "toneInfo", label: `${modeLabel} · ${draft.endpoints.length} 项` };
  }
  if (draft.preferredEndpoint) {
    return { tone: "toneInfo", label: `首选 ${endpointLabels[draft.preferredEndpoint] ?? draft.preferredEndpoint}` };
  }
  return null;
}

function modelBaselineSummary(item: DisplayModelItem): string {
  if (item.isOrphanOverride) {
    return "该模型当前不在上游分组目录中（可能已被过滤或下架），存在已保存的单模型覆盖策略。";
  }
  if (!item.declaredEndpoints.length) {
    return "上游端点基线：无显式声明（继承时按媒体类型默认集合推导）";
  }
  const sourceLabel = item.declarationSource === "none" ? "未知来源" : sourceTextMap[item.declarationSource];
  return `上游端点基线（${sourceLabel}）：${formatEndpointListText(item.declaredEndpoints)}`;
}

const emptyModelDraft: DraftModelOverride = {
  hidden: false,
  endpointMode: "inherit",
  endpoints: [],
  preferredEndpoint: "",
};

function modelDraftOf(modelId: string): DraftModelOverride {
  return draftModelOverrides.value[modelId] ?? emptyModelDraft;
}

function writeModelDraft(modelId: string, next: DraftModelOverride) {
  clientError.value = "";
  const copy = { ...draftModelOverrides.value };
  if (isActiveModelOverride(next)) {
    copy[modelId] = next;
  } else {
    delete copy[modelId];
  }
  draftModelOverrides.value = copy;
}

function toggleExpandModel(modelId: string) {
  expandedModelId.value = expandedModelId.value === modelId ? null : modelId;
}

function setModelHidden(modelId: string, hidden: boolean) {
  const cur = modelDraftOf(modelId);
  writeModelDraft(modelId, { ...cur, hidden });
}

function compatibleEndpointGroupsForItem(item: DisplayModelItem) {
  if (item.isOrphanOverride) return endpointGroups;
  const compatibleSet = new Set<EndpointType>(compatibleEndpointsForMediaType(item.mediaType));
  return endpointGroups
    .map(group => ({
      key: group.key,
      label: group.label,
      items: group.items.filter(ep => compatibleSet.has(ep.type)),
    }))
    .filter(group => group.items.length > 0);
}

function computeInitialModelEndpoints(item: DisplayModelItem): EndpointType[] {
  if (item.isOrphanOverride) {
    return draftEndpoints.value.length ? [...draftEndpoints.value] : ["openai"];
  }
  const compatibleSet = new Set<EndpointType>(compatibleEndpointsForMediaType(item.mediaType));
  const stageOne = synthesizeEntryEndpoints({
    mediaType: item.mediaType,
    ...(item.declaredEndpoints.length ? { declaredEndpoints: item.declaredEndpoints } : {}),
    endpointMode: draftEndpointMode.value,
    policyEndpoints: draftEndpointMode.value === "inherit" ? [] : draftEndpoints.value,
    preferredEndpoint: draftPreferredEndpoint.value || null,
    modelPreferredEndpoint: item.modelPreferredEndpoint,
  });
  if (stageOne.listed && stageOne.effectiveEndpoints.length > 0) {
    const filtered = stageOne.effectiveEndpoints.filter(ep => compatibleSet.has(ep));
    if (filtered.length > 0) return orderEndpointTypes(filtered);
  }
  const fromDeclared = item.declaredEndpoints.filter(ep => compatibleSet.has(ep));
  if (fromDeclared.length > 0) return orderEndpointTypes(fromDeclared);
  return orderEndpointTypes(defaultEndpointsForMediaType(item.mediaType));
}

function selectModelEndpointMode(item: DisplayModelItem, mode: EndpointPolicyMode) {
  const cur = modelDraftOf(item.modelId);
  if (cur.endpointMode === mode) return;
  let endpoints = [...cur.endpoints];
  let preferred = cur.preferredEndpoint;
  if (mode !== "inherit" && endpoints.length === 0) {
    endpoints = computeInitialModelEndpoints(item);
  }
  if (mode !== "inherit" && preferred && !endpoints.includes(preferred)) {
    preferred = "";
  }
  writeModelDraft(item.modelId, {
    ...cur,
    endpointMode: mode,
    endpoints: mode === "inherit" ? [] : endpoints,
    preferredEndpoint: preferred,
  });
}

function toggleModelEndpoint(modelId: string, type: EndpointType, checked: boolean) {
  const cur = modelDraftOf(modelId);
  const nextSet = new Set<EndpointType>(cur.endpoints);
  if (checked) nextSet.add(type);
  else nextSet.delete(type);
  const endpoints = orderEndpointTypes(nextSet);
  const preferred = cur.endpointMode !== "inherit" && cur.preferredEndpoint && !nextSet.has(cur.preferredEndpoint)
    ? ""
    : cur.preferredEndpoint;
  writeModelDraft(modelId, {
    ...cur,
    endpoints,
    preferredEndpoint: preferred,
  });
}

function setModelPreferredEndpoint(modelId: string, rawValue: string) {
  const cur = modelDraftOf(modelId);
  const preferred = (preferredEndpoints as readonly string[]).includes(rawValue)
    ? (rawValue as PreferredEndpoint)
    : "";
  writeModelDraft(modelId, {
    ...cur,
    preferredEndpoint: preferred,
  });
}

function isModelPreferredOptionDisabled(modelId: string, value: PreferredEndpoint): boolean {
  const cur = modelDraftOf(modelId);
  return cur.endpointMode !== "inherit" && !cur.endpoints.includes(value);
}

function resetSingleModelDraft(modelId: string) {
  writeModelDraft(modelId, { ...emptyModelDraft });
}

function isPreferredOptionDisabled(value: PreferredEndpoint): boolean {
  return draftEndpointMode.value !== "inherit" && !draftEndpointSet.value.has(value);
}

function selectEndpointMode(mode: EndpointPolicyMode) {
  if (draftEndpointMode.value === mode) return;
  draftEndpointMode.value = mode;
  clientError.value = "";
  if (mode !== "inherit" && draftEndpoints.value.length === 0) {
    const upstream = props.groupItem?.upstreamEndpoints.endpoints ?? [];
    if (upstream.length) {
      draftEndpoints.value = orderEndpointTypes(upstream);
    }
  }
  if (mode !== "inherit" && draftPreferredEndpoint.value && !draftEndpoints.value.includes(draftPreferredEndpoint.value)) {
    draftPreferredEndpoint.value = "";
  }
}

function toggleEndpoint(type: EndpointType, checked: boolean) {
  clientError.value = "";
  const next = new Set<EndpointType>(draftEndpoints.value);
  if (checked) next.add(type);
  else next.delete(type);
  draftEndpoints.value = orderEndpointTypes(next);
  if (draftEndpointMode.value !== "inherit" && draftPreferredEndpoint.value && !next.has(draftPreferredEndpoint.value)) {
    draftPreferredEndpoint.value = "";
  }
}

function toggleModelFilter(modelId: string, checked: boolean) {
  clientError.value = "";
  const next = new Set<string>(draftModelFilter.value);
  if (checked) next.add(modelId);
  else next.delete(modelId);
  draftModelFilter.value = [...next];
}

function handleModelInputEnter() {
  if (draftModelFilterMode.value !== "all") {
    addManualModelId();
  }
}

function addManualModelId() {
  const raw = modelSearchOrAdd.value.trim();
  if (!raw || /[\s,]/.test(raw)) return;
  toggleModelFilter(raw, true);
  modelSearchOrAdd.value = "";
}

type EvalModelPolicyInput = {
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
};

type EvalPreview =
  | { listed: false; reasonText: string }
  | { listed: true; endpoints: EndpointType[]; constrained: boolean; preferred?: PreferredEndpoint };

function evalEntryWithPolicy(
  model: SsoAdminGroupModelItem,
  policy: Pick<SsoAdminGroupPolicyView, "hidden" | "endpointMode" | "endpoints" | "preferredEndpoint" | "modelFilterMode" | "modelFilter">,
  modelPolicy: EvalModelPolicyInput | undefined,
  blockedBySiteCeiling: boolean,
): EvalPreview {
  if (blockedBySiteCeiling) {
    return { listed: false, reasonText: "不在站点开放分组上限内" };
  }
  if (policy.hidden) {
    return { listed: false, reasonText: "分组已设为隐藏" };
  }
  if (policy.modelFilterMode === "allow" && !policy.modelFilter.includes(model.modelId)) {
    return { listed: false, reasonText: "不在分组允许模型名单内" };
  }
  if (policy.modelFilterMode === "deny" && policy.modelFilter.includes(model.modelId)) {
    return { listed: false, reasonText: "在分组排除模型名单内" };
  }
  if (modelPolicy?.hidden) {
    return { listed: false, reasonText: "分组下已隐藏该模型" };
  }
  const syn = synthesizeEntryEndpoints({
    mediaType: model.mediaType,
    ...(model.declaredEndpoints.length ? { declaredEndpoints: model.declaredEndpoints } : {}),
    endpointMode: policy.endpointMode,
    policyEndpoints: policy.endpoints,
    preferredEndpoint: policy.preferredEndpoint,
    ...(modelPolicy
      ? {
          groupModelEndpointMode: modelPolicy.endpointMode,
          groupModelEndpoints: modelPolicy.endpointMode === "inherit" ? [] : modelPolicy.endpoints,
          groupModelPreferredEndpoint: modelPolicy.preferredEndpoint,
        }
      : {}),
    modelPreferredEndpoint: model.modelPreferredEndpoint,
  });
  if (!syn.listed) {
    return { listed: false, reasonText: "端点约束无交集" };
  }
  return {
    listed: true,
    endpoints: syn.effectiveEndpoints,
    constrained: syn.endpointConstrained,
    ...(syn.preferredEndpoint ? { preferred: syn.preferredEndpoint } : {}),
  };
}

function toEvalModelPolicy(draft: DraftModelOverride | undefined): EvalModelPolicyInput | undefined {
  if (!isActiveModelOverride(draft)) return undefined;
  return {
    hidden: draft.hidden,
    endpointMode: draft.endpointMode,
    endpoints: draft.endpointMode === "inherit" ? [] : draft.endpoints,
    preferredEndpoint: draft.preferredEndpoint || null,
  };
}

const previewDiff = computed(() => {
  const models = knownModels.value;
  if (!models.length) {
    return {
      removed: [] as { entryId: string; modelId: string; reasonText: string }[],
      added: [] as { entryId: string; modelId: string }[],
      excluded: [] as { entryId: string; modelId: string; reasonText: string }[],
      endpointChanged: [] as { entryId: string; modelId: string; summary: string }[],
    };
  }
  const blocked = props.groupItem?.siteCeiling === "blocked";
  const baseline: Pick<SsoAdminGroupPolicyView, "hidden" | "endpointMode" | "endpoints" | "preferredEndpoint" | "modelFilterMode" | "modelFilter"> =
    props.groupItem?.policy ?? {
      hidden: false,
      endpointMode: "inherit",
      endpoints: [],
      preferredEndpoint: null,
      modelFilterMode: "all",
      modelFilter: [],
    };
  const draft: Pick<SsoAdminGroupPolicyView, "hidden" | "endpointMode" | "endpoints" | "preferredEndpoint" | "modelFilterMode" | "modelFilter"> = {
    hidden: !draftVisible.value,
    endpointMode: draftEndpointMode.value,
    endpoints: draftEndpointMode.value === "inherit" ? [] : draftEndpoints.value,
    preferredEndpoint: draftPreferredEndpoint.value || null,
    modelFilterMode: draftModelFilterMode.value,
    modelFilter: draftModelFilterMode.value === "all" ? [] : draftModelFilter.value,
  };

  const removed: { entryId: string; modelId: string; reasonText: string }[] = [];
  const added: { entryId: string; modelId: string }[] = [];
  const excluded: { entryId: string; modelId: string; reasonText: string }[] = [];
  const endpointChanged: { entryId: string; modelId: string; summary: string }[] = [];

  const formatEpSet = (eps: EndpointType[], constrained: boolean, pref?: PreferredEndpoint) => {
    const baseText = eps.length ? eps.map(e => endpointLabels[e] ?? e).join(" / ") : "按类型默认";
    const modeNote = constrained ? "（严格约束）" : "";
    return pref ? `${baseText}${modeNote} · 首选 ${endpointLabels[pref] ?? pref}` : `${baseText}${modeNote}`;
  };

  for (const model of models) {
    const baselineModelPolicy = model.modelPolicy.isDefault ? undefined : model.modelPolicy;
    const before = evalEntryWithPolicy(model, baseline, baselineModelPolicy, blocked);
    const after = evalEntryWithPolicy(model, draft, toEvalModelPolicy(draftModelOverrides.value[model.modelId]), blocked);
    if (!after.listed) {
      excluded.push({ entryId: model.entryId, modelId: model.modelId, reasonText: after.reasonText });
      if (before.listed) {
        removed.push({ entryId: model.entryId, modelId: model.modelId, reasonText: after.reasonText });
      }
      continue;
    }
    if (!before.listed) {
      added.push({ entryId: model.entryId, modelId: model.modelId });
      continue;
    }
    const sameEps = before.endpoints.length === after.endpoints.length
      && before.endpoints.every((ep, idx) => ep === after.endpoints[idx]);
    if (!sameEps || before.preferred !== after.preferred || before.constrained !== after.constrained) {
      endpointChanged.push({
        entryId: model.entryId,
        modelId: model.modelId,
        summary: `${formatEpSet(before.endpoints, before.constrained, before.preferred)} → ${formatEpSet(after.endpoints, after.constrained, after.preferred)}`,
      });
    }
  }

  return { removed, added, excluded, endpointChanged };
});

function populateFromProps() {
  clientError.value = "";
  modelSearchOrAdd.value = "";
  expandedModelId.value = null;
  const p = props.groupItem?.policy;
  draftGroupKey.value = props.groupItem?.groupKey ?? "";
  draftVisible.value = p ? !p.hidden : true;
  draftEndpointMode.value = p?.endpointMode ?? "inherit";
  draftEndpoints.value = p?.endpoints ? [...p.endpoints] : [];
  draftPreferredEndpoint.value = p?.preferredEndpoint ?? "";
  draftModelFilterMode.value = p?.modelFilterMode ?? "all";
  draftModelFilter.value = p?.modelFilter ? [...p.modelFilter] : [];
  draftNote.value = p?.note ?? "";

  const overrides: Record<string, DraftModelOverride> = {};
  for (const mp of props.groupItem?.modelPolicies ?? []) {
    if (!mp.isDefault) {
      overrides[mp.modelId] = {
        hidden: mp.hidden,
        endpointMode: mp.endpointMode,
        endpoints: [...mp.endpoints],
        preferredEndpoint: mp.preferredEndpoint ?? "",
      };
    }
  }
  draftModelOverrides.value = overrides;
}

watch(() => [props.open, props.groupItem, props.createTenant] as const, async ([isOpen]) => {
  if (!isOpen) return;
  populateFromProps();
  await nextTick();
  focusFirstAction(dialogRef.value);
});

function requestClose() {
  if (props.saving) return;
  emit("close");
}

function handleKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, requestClose);
}

function buildModelOverridesPayload(): SsoAdminGroupModelOverrideInput[] {
  const candidateIds = new Set<string>([
    ...Object.keys(draftModelOverrides.value),
    ...persistedActiveModelIds.value,
  ]);
  return [...candidateIds]
    .sort((a, b) => a.localeCompare(b))
    .flatMap(modelId => {
      const d = draftModelOverrides.value[modelId];
      const normalized: SsoAdminGroupModelOverrideInput = d
        ? {
            modelId,
            hidden: d.hidden,
            endpointMode: d.endpointMode,
            endpoints: d.endpointMode === "inherit" ? [] : orderEndpointTypes(d.endpoints),
            preferredEndpoint: d.preferredEndpoint || null,
          }
        : {
            modelId,
            hidden: false,
            endpointMode: "inherit",
            endpoints: [],
            preferredEndpoint: null,
          };
      const active = normalized.hidden || normalized.endpointMode !== "inherit" || normalized.preferredEndpoint !== null;
      return active || persistedActiveModelIds.value.has(modelId) ? [normalized] : [];
    });
}

function submitSave() {
  if (props.saving) return;
  if (validationError.value) {
    clientError.value = validationError.value;
    return;
  }
  clientError.value = "";
  const groupKey = isCreating.value ? draftGroupKey.value.trim() : (props.groupItem?.groupKey ?? "");
  emit("save", {
    action: "save",
    tenant: activeTenant.value,
    groupKey,
    hidden: !draftVisible.value,
    endpointMode: draftEndpointMode.value,
    endpoints: draftEndpointMode.value === "inherit" ? [] : draftEndpoints.value,
    preferredEndpoint: draftPreferredEndpoint.value || null,
    modelFilterMode: draftModelFilterMode.value,
    modelFilter: draftModelFilterMode.value === "all" ? [] : draftModelFilter.value,
    modelOverrides: buildModelOverridesPayload(),
    note: draftNote.value.trim() || null,
    expectedRevision: props.groupItem ? props.groupItem.policy.revision : "0",
  });
}

function submitReset() {
  if (props.saving || !props.groupItem) return;
  clientError.value = "";
  emit("save", {
    action: "reset",
    tenant: props.groupItem.tenant,
    groupKey: props.groupItem.groupKey,
    expectedRevision: props.groupItem.policy.revision,
  });
}
</script>

<style lang="scss" scoped>
.policyDialogSurface {
  max-width: 600px;
}

@media (max-width: 640px) {
  .policyDialogSurface {
    max-width: 100%;
  }
}

.policyInlineError {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  svg {
    color: var(--uiDangerIcon);
    flex-shrink: 0;
    margin-top: var(--uiSpace2);
  }
}

.policyForm {
  gap: var(--uiSpace20);
}

.policyBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding-top: var(--uiSpace16);
  border-top: 1px solid var(--uiBorderSubtle);
}

.policyBlock:first-of-type {
  padding-top: 0;
  border-top: 0;
}

.policyBlockHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.policyBlockTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitleSm);
  font-weight: 600;
  line-height: var(--uiLineTitleSm);
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.fieldCaption {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
}

.modeHintText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.endpointGroupsWrap {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.endpointFamilyGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.familyGroupLabel {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  line-height: var(--uiLineCaption);
}

.endpointOptionList,
.knownModelList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.endpointCheckRow {
  display: flex;
  flex-direction: row;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  min-height: 34px;
  padding: var(--uiSpace4) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextPrimary);
  cursor: pointer;
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);
}

.endpointCheckRow:hover:not(.disabledCheckRow) {
  background: var(--uiFillSubtle);
}

.disabledCheckRow {
  cursor: default;
}

.endpointTitleText {
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  color: var(--uiTextPrimary);
}

.modelRowIdText {
  font-family: var(--uiFontMono);
  overflow-wrap: anywhere;
}

.modelMediaTag {
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  color: var(--uiTextTertiary);
}

.endpointCodeTag {
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  color: var(--uiTextTertiary);
}

.upstreamSourceTag {
  margin-left: auto;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  color: var(--uiTextTertiary);
  font-variant-numeric: tabular-nums;
}

.upstreamDeclared {
  color: var(--uiInfoText);
}

.modelPolicyItem {
  display: flex;
  flex-direction: column;
  border-bottom: 1px solid var(--uiBorderSubtle);
}

.modelPolicyItem:last-child {
  border-bottom: 0;
}

.modelPolicyRow {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  min-height: 40px;
  padding: var(--uiSpace6) var(--uiSpace4);
}

.modelRowBadges {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.modelExpandButton {
  min-height: 28px;
  padding: var(--uiSpace4) var(--uiSpace8);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);
  }

  .chevronOpen {
    transform: rotate(180deg);
  }
}

.modelOverridePanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  margin: var(--uiSpace4) 0 var(--uiSpace12);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.modelBaselineText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  color: var(--uiTextTertiary);
}

.modelOverrideFooter {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);
}

.modelResetButton {
  min-height: 30px;
  padding: var(--uiSpace4) var(--uiSpace12);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.inlineModelAddRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);

  input {
    flex: 1 1 auto;
  }

  button {
    flex: 0 0 auto;
    white-space: nowrap;
  }
}

.manualModelsWrap {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.chipRow {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.modelChipButton {
  min-height: 28px;
  padding: var(--uiSpace4) var(--uiSpace12);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.previewSummaryRow {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}

.previewListWrap {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.previewRows {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.previewRowItem {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace12);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.previewEntryId {
  font-family: var(--uiFontMono);
  color: var(--uiTextPrimary);
  overflow-wrap: anywhere;
}

.previewReasonText {
  color: var(--uiWarningText);
}

.previewChangeText {
  color: var(--uiTextSecondary);
  overflow-wrap: anywhere;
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

.policyDialogSurface form > .buttonRow {
  display: flex;
  flex-direction: column-reverse;
  align-items: stretch;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

.policyDialogSurface form > .buttonRow > button {
  width: 100%;
  min-height: 40px;
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}
</style>

<template>
  <div class="memoryConfig">
    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">启用长期记忆</div>
        <div class="settingRowDesc">关闭后不再自动注入置顶记忆、不在对话中提供记忆工具，也暂停后台周期整理。</div>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="memoryEnabled"
          :loading="savingKey === 'enabled'"
          aria-label="启用长期记忆"
          @change="value => updateMemoryPref({ enabled: value === true }, 'enabled')" />
      </div>
    </div>

    <div class="settingSubTitle">模型与周期调度</div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">日常记忆提取模型</div>
        <div class="settingRowDesc">{{ extractorHint }}</div>
      </div>
      <div class="settingRowControl">
        <selectBox
          :modelValue="extractorSelection"
          class="modelSelect"
          placeholder="不启用旁路提取（默认，沿用主模型工具 + 压缩提取）"
          :loading="statusLoading"
          :disabled="!!savingKey || !memoryEnabled"
          aria-label="日常记忆提取模型"
          @visibleChange="(open: boolean) => open && loadStatus()"
          @change="value => updateMemoryPref({ extractorModelId: String(value) }, 'extractorModel')">
          <selectOption label="不启用旁路提取（默认，沿用主模型工具 + 压缩提取）" value="" />
          <selectOption
            v-for="model in extractorOptions"
            :key="model.modelId"
            :label="`${model.label} · ${model.providerLabel}`"
            :value="model.modelId" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">专用记忆整理模型</div>
        <div class="settingRowDesc">用于周期性去重合并高熵记忆、生成会话 L0 摘要与沉淀流程技能。</div>
      </div>
      <div class="settingRowControl">
        <selectBox
          :modelValue="consolidationSelection"
          class="modelSelect"
          placeholder="跟随当前会话模型（默认）"
          :loading="statusLoading"
          :disabled="!!savingKey || !memoryEnabled"
          aria-label="专用记忆整理模型"
          @visibleChange="(open: boolean) => open && loadStatus()"
          @change="value => updateMemoryPref({ consolidationModelId: String(value) }, 'consolidationModel')">
          <selectOption label="跟随当前会话模型（默认）" value="" />
          <selectOption
            v-for="model in consolidationOptions"
            :key="model.modelId"
            :label="`${model.label} · ${model.providerLabel}`"
            :value="model.modelId" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">专用向量检索模型</div>
        <div class="settingRowDesc">{{ embeddingHint }}</div>
      </div>
      <div class="settingRowControl">
        <selectBox
          :modelValue="embeddingSelection"
          class="modelSelect"
          placeholder="不使用，只按关键词"
          :loading="statusLoading"
          :disabled="!!savingKey || !memoryEnabled"
          aria-label="专用向量检索模型"
          @visibleChange="(open: boolean) => open && loadStatus()"
          @change="value => updateMemoryPref({ embeddingModelId: String(value) }, 'embeddingModel')">
          <selectOption label="不使用，只按关键词" value="" />
          <selectOption
            v-for="model in embeddingOptions"
            :key="model.modelId"
            :label="`${model.label} · ${model.providerLabel}`"
            :value="model.modelId" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">高熵记忆整理周期</div>
        <div class="settingRowDesc">{{ consolidatorHint }}</div>
      </div>
      <div class="settingRowControl scheduleControls">
        <selectBox
          :modelValue="intervalSelection"
          class="cycleSelect"
          :disabled="!!savingKey || !memoryEnabled"
          aria-label="高熵记忆整理周期"
          @change="value => updateMemoryPref({ consolidationInterval: String(value) }, 'interval')">
          <selectOption v-for="opt in intervalOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </selectBox>
        <actionButton
          variant="secondary"
          size="medium"
          compactTouch
          :loading="consolidatingNow || statusData.consolidator.running"
          :disabled="!memoryEnabled || consolidatingNow || statusData.consolidator.running"
          aria-label="立即整理记忆"
          @click="triggerConsolidate">
          <icon-sparkles v-if="!consolidatingNow && !statusData.consolidator.running" :size="16" aria-hidden="true" />
          <span>{{ statusData.consolidator.running ? "整理中…" : "立即整理" }}</span>
        </actionButton>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">低熵临时记忆遗忘周期</div>
        <div class="settingRowDesc">短期情境记忆存入独立临时库按指数曲线自然衰减；高频检索命中满 3 次会自动晋升为长期记忆。</div>
      </div>
      <div class="settingRowControl">
        <selectBox
          :modelValue="String(retentionSelection)"
          class="cycleSelect"
          :disabled="!!savingKey || !memoryEnabled"
          aria-label="低熵临时记忆遗忘周期"
          @change="value => updateMemoryPref({ ephemeralRetentionDays: Number(value) }, 'retention')">
          <selectOption label="14 天（快速清理）" value="14" />
          <selectOption label="30 天（默认，按月渐进遗忘）" value="30" />
          <selectOption label="90 天（季度保留）" value="90" />
        </selectBox>
      </div>
    </div>

    <section class="pinnedSection" aria-labelledby="pinnedMemoryTitle">
      <div class="pinnedHeader">
        <div id="pinnedMemoryTitle" class="settingRowTitle">全局常驻置顶记忆（memory.md）</div>
        <div class="settingRowDesc">包含顶部称呼与最核心的全局偏好，每次主人对话自动注入（Agent 自动维护上限 1500 字，手动编辑上限 20000 字）。</div>
      </div>
      <inlineAlert v-if="pinnedDoc.error" :title="pinnedErrorText" type="error" showIcon />
      <textInput
        v-model="pinnedDoc.content"
        type="textarea"
        :autosize="{ minRows: 5, maxRows: 10 }"
        :maxlength="maxPinnedLength"
        :disabled="!pinnedDoc.loaded || pinnedDoc.loading"
        resize="none"
        aria-label="全局常驻置顶记忆内容" />
      <div class="pinnedFooter">
        <span class="settingRowDesc pinnedStatus">
          <span v-if="pinnedDoc.loading">正在读取…</span>
          <span v-else-if="isPinnedDirty">有未保存的修改</span>
          <span>{{ pinnedDoc.content.length }} / {{ maxPinnedLength }}</span>
        </span>
        <div class="settingRowControl">
          <actionButton
            variant="secondary"
            size="medium"
            compactTouch
            :loading="pinnedDoc.loading"
            :disabled="pinnedDoc.saving"
            aria-label="重新加载置顶记忆"
            @click="loadPinnedDocument(true)">
            <icon-refresh v-if="!pinnedDoc.loading" :size="16" aria-hidden="true" />
            <span>{{ pinnedDoc.loaded ? "重新加载" : "重试" }}</span>
          </actionButton>
          <actionButton
            :variant="canSavePinned || pinnedDoc.saving ? 'ink' : 'secondary'"
            size="medium"
            compactTouch
            :loading="pinnedDoc.saving"
            :disabled="!canSavePinned"
            aria-label="保存置顶记忆"
            @click="savePinnedDocument">
            <icon-device-floppy v-if="!pinnedDoc.saving" :size="16" aria-hidden="true" />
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
import axios from "axios";
import { computed, onActivated, reactive, ref, watch } from "vue";
import { IconDeviceFloppy, IconRefresh, IconSparkles } from "@tabler/icons-vue";
import { displayModelId, parseCustomModelKey } from "@coda/contracts/customModel";
import { resolveModelChoice, saveSettings, settings } from "@/stores/settings";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { clientId } from "@/lib/projectLease";

type ModelItem = { modelId: string; label: string; providerLabel: string; isPrimary?: boolean; upstreamModelId?: string };
type MemoryStatusPayload = {
  config: {
    enabled: boolean;
    extractorModelId: string | null;
    embeddingModelId: string | null;
    consolidationModelId: string | null;
    consolidationInterval: string;
    ephemeralRetentionDays: number;
  };
  consolidationModels: ModelItem[];
  embeddingModels: ModelItem[];
  counts: { explicit: number; durable: number; ephemeral: number; totalHistory: number };
  consolidator: {
    running: boolean;
    lastRunAt: string | null;
    lastSessionCount: number;
    lastPromotedCount: number;
    lastPrunedCount: number;
    lastError: string | null;
  };
  sidecar?: {
    lastIssue: string | null;
    lastIssueAt: string | null;
    lastSuccessAt: string | null;
  };
  embeddingStats?: {
    indexed: number;
    total: number;
    ephemeralIndexed: number;
    ephemeralTotal: number;
  };
  gatewayError?: string;
};

const props = defineProps<{ visible?: boolean }>();
const maxPinnedLength = 20000;
function requestHeaders() {
  return { "x-coda-workspace": "1", "x-coda-lease": clientId() };
}
const conflictMessage = msg`文件已被其他操作修改。当前草稿已保留，请先复制需要保留的内容，再重新加载最新版本。`;

const intervalOptions = [
  { value: "daily", label: "每天" },
  { value: "every3d", label: "每 3 天" },
  { value: "weekly", label: "每周（默认）" },
  { value: "biweekly", label: "每两周" },
  { value: "manual", label: "仅手动整理" },
];

const statusLoading = ref(false);
const savingKey = ref("");
const consolidatingNow = ref(false);
const statusData = reactive<MemoryStatusPayload>({
  config: {
    enabled: true,
    extractorModelId: null,
    embeddingModelId: null,
    consolidationModelId: null,
    consolidationInterval: "weekly",
    ephemeralRetentionDays: 30,
  },
  consolidationModels: [],
  embeddingModels: [],
  counts: { explicit: 0, durable: 0, ephemeral: 0, totalHistory: 0 },
  consolidator: {
    running: false,
    lastRunAt: null,
    lastSessionCount: 0,
    lastPromotedCount: 0,
    lastPrunedCount: 0,
    lastError: null,
  },
  sidecar: {
    lastIssue: null,
    lastIssueAt: null,
    lastSuccessAt: null,
  },
});

const pinnedDoc = reactive({
  content: "",
  revision: "",
  savedContent: "",
  loaded: false,
  loading: false,
  saving: false,
  conflict: false,
  error: "",
});

const memoryRecord = computed<Record<string, unknown>>(() => {
  const raw = settings.value.memory;
  return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
});
const legacyRecord = computed<Record<string, unknown>>(() => {
  const raw = settings.value.personalization;
  return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
});

const memoryEnabled = computed(() => {
  if (typeof memoryRecord.value.enabled === "boolean") return memoryRecord.value.enabled;
  return legacyRecord.value.memoryEnabled !== false;
});
const extractorSelection = computed(() => {
  const id = memoryRecord.value.extractorModelId;
  if (typeof id !== "string" || !id) return "";
  return resolveModelChoice(id, statusData.consolidationModels)?.modelId ?? id;
});
const consolidationSelection = computed(() => {
  const id = memoryRecord.value.consolidationModelId;
  if (typeof id !== "string" || !id) return "";
  return resolveModelChoice(id, statusData.consolidationModels)?.modelId ?? id;
});
const embeddingSelection = computed(() => {
  const id = memoryRecord.value.embeddingModelId ?? legacyRecord.value.embeddingModelId;
  return typeof id === "string" ? id : "";
});
const intervalSelection = computed(() => {
  const raw = memoryRecord.value.consolidationInterval;
  return typeof raw === "string" && intervalOptions.some(o => o.value === raw) ? raw : "weekly";
});
const retentionSelection = computed(() => {
  const raw = Number(memoryRecord.value.ephemeralRetentionDays);
  return raw === 14 || raw === 90 ? raw : 30;
});

const extractorOptions = computed(() => {
  const list = statusData.consolidationModels;
  const selected = extractorSelection.value;
  return !selected || list.some(m => m.modelId === selected)
    ? list
    : [...list, { modelId: selected, label: displayModelId(selected), providerLabel: "模型已下线，请重选" }];
});
const consolidationOptions = computed(() => {
  const list = statusData.consolidationModels;
  const selected = consolidationSelection.value;
  return !selected || list.some(m => m.modelId === selected)
    ? list
    : [...list, { modelId: selected, label: displayModelId(selected), providerLabel: "模型已下线，请重选" }];
});
const embeddingOptions = computed(() => {
  const list = statusData.embeddingModels;
  const selected = embeddingSelection.value;
  if (!selected || list.some(m => m.modelId === selected)) return list;
  const providerLabel = parseCustomModelKey(selected) ? "模型已下线，请重选" : "线上暂未开放，已回退关键词检索";
  return [...list, { modelId: selected, label: displayModelId(selected), providerLabel }];
});

const extractorHint = computed(() => {
  const base = "选定后压缩提取也改用此模型，且不再产生 S 级记忆；离线模型会话不做旁路提取。";
  const issue = statusData.sidecar?.lastIssue?.trim();
  if (!extractorSelection.value || !issue) return base;
  const issueAt = statusData.sidecar?.lastIssueAt?.trim();
  return issueAt
    ? `${base} · 最近旁路提示（${formatTimestamp(issueAt)}）：${issue}`
    : `${base} · 最近旁路提示：${issue}`;
});

const embeddingHint = computed(() => {
  if (!embeddingSelection.value) {
    return statusData.embeddingModels.length
      ? "未选择向量模型时默认使用内置双字分词关键词检索；启用离线自定义向量模型后支持语义检索（线上账号向量模型暂未开放）。"
      : "线上账号向量模型暂未开放，当前使用内置双字分词关键词检索；如需语义检索，可在「设置 → 模型供应商」添加离线自定义向量模型。";
  }
  if (!parseCustomModelKey(embeddingSelection.value)) {
    return "线上账号向量模型暂未开放，当前已自动回退关键词检索；请改选「不使用」或添加离线自定义向量模型。";
  }
  const stats = statusData.embeddingStats;
  const parts = ["记忆条目与会话档案摘要会生成归一化向量。"];
  if (stats) {
    parts.push(`高熵库已向量化 ${stats.indexed} / ${stats.total} 项，临时库 ${stats.ephemeralIndexed} / ${stats.ephemeralTotal} 项。`);
  }
  if (statusData.gatewayError) {
    parts.push(`账号模型读取提示：${statusData.gatewayError}`);
  }
  return parts.join("");
});

const consolidatorHint = computed(() => {
  const c = statusData.consolidator;
  if (!c.lastRunAt) {
    return `在应用空闲时自动将会话高熵记忆归并为 .memory/MEMORY.md（当前高熵 ${statusData.counts.explicit + statusData.counts.durable} 条，临时池 ${statusData.counts.ephemeral} 条）。`;
  }
  const formatted = formatTimestamp(c.lastRunAt);
  const summary = `上次整理：${formatted}（更新 ${c.lastSessionCount} 个会话，晋升 ${c.lastPromotedCount} 条，清理过期 ${c.lastPrunedCount} 条）`;
  return c.lastError ? `${summary} · 提示：${c.lastError}` : summary;
});

const isPinnedDirty = computed(() => pinnedDoc.content !== pinnedDoc.savedContent);
const canSavePinned = computed(
  () =>
    pinnedDoc.loaded
    && !pinnedDoc.loading
    && !pinnedDoc.saving
    && !pinnedDoc.conflict
    && isPinnedDirty.value
    && pinnedDoc.content.length <= maxPinnedLength,
);
const pinnedErrorText = computed(() =>
  pinnedDoc.error === conflictMessage.id ? translate(conflictMessage) : pinnedDoc.error,
);

function formatTimestamp(iso: string) {
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  return dt.toLocaleString(undefined, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}

function extractError(err: unknown) {
  return axios.isAxiosError<{ message?: string }>(err)
    ? err.response?.data?.message || err.message
    : err instanceof Error
      ? err.message
      : "请求失败";
}

async function loadStatus() {
  if (statusLoading.value) return;
  statusLoading.value = true;
  try {
    const { data } = await axios.get<{ code: number; data: MemoryStatusPayload }>(
      "/api/settings/memory/status",
      { headers: requestHeaders() },
    );
    Object.assign(statusData, data.data);
    if (!data.data.embeddingStats) delete statusData.embeddingStats;
    if (!data.data.gatewayError) delete statusData.gatewayError;
    statusData.sidecar = data.data.sidecar
      ? {
          lastIssue: data.data.sidecar.lastIssue ?? null,
          lastIssueAt: data.data.sidecar.lastIssueAt ?? null,
          lastSuccessAt: data.data.sidecar.lastSuccessAt ?? null,
        }
      : { lastIssue: null, lastIssueAt: null, lastSuccessAt: null };
  } catch {
    // 离线或加载失败保留已有选项，不阻塞表单操作。
  } finally {
    statusLoading.value = false;
  }
}

async function updateMemoryPref(patch: Record<string, unknown>, key: string) {
  if (savingKey.value) return;
  savingKey.value = key;
  try {
    const nextMemory: Record<string, unknown> = {
      enabled: memoryEnabled.value,
      consolidationInterval: intervalSelection.value,
      ephemeralRetentionDays: retentionSelection.value,
      ...(extractorSelection.value ? { extractorModelId: extractorSelection.value } : {}),
      ...(consolidationSelection.value ? { consolidationModelId: consolidationSelection.value } : {}),
      ...(embeddingSelection.value ? { embeddingModelId: embeddingSelection.value } : {}),
      ...patch,
    };
    const clearExtractorModel = !String(nextMemory.extractorModelId ?? "").trim();
    const clearConsolidationModel = !String(nextMemory.consolidationModelId ?? "").trim();
    const clearEmbeddingModel = !String(nextMemory.embeddingModelId ?? "").trim();
    if (clearExtractorModel) delete nextMemory.extractorModelId;
    if (clearConsolidationModel) delete nextMemory.consolidationModelId;
    if (clearEmbeddingModel) delete nextMemory.embeddingModelId;

    const nextPersonalization: Record<string, unknown> = { ...legacyRecord.value };
    nextPersonalization.memoryEnabled = nextMemory.enabled !== false;
    if (!clearEmbeddingModel) {
      nextPersonalization.embeddingModelId = nextMemory.embeddingModelId;
    } else {
      delete nextPersonalization.embeddingModelId;
    }

    await saveSettings(current => {
      const curMem = current.memory && typeof current.memory === "object" && !Array.isArray(current.memory)
        ? (current.memory as Record<string, unknown>)
        : {};
      const curPers = current.personalization && typeof current.personalization === "object" && !Array.isArray(current.personalization)
        ? (current.personalization as Record<string, unknown>)
        : {};
      const mergedMem: Record<string, unknown> = { ...curMem, ...nextMemory };
      if (clearExtractorModel) delete mergedMem.extractorModelId;
      if (clearConsolidationModel) delete mergedMem.consolidationModelId;
      if (clearEmbeddingModel) delete mergedMem.embeddingModelId;
      const mergedPers: Record<string, unknown> = { ...curPers, ...nextPersonalization };
      if (clearEmbeddingModel) delete mergedPers.embeddingModelId;
      return {
        memory: mergedMem,
        personalization: mergedPers,
      };
    });
    await loadStatus();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    savingKey.value = "";
  }
}

async function triggerConsolidate() {
  if (consolidatingNow.value || statusData.consolidator.running) return;
  consolidatingNow.value = true;
  try {
    const { data } = await axios.post<{
      code: number;
      data: {
        started?: boolean;
        consolidatedSessions?: number;
        promotedCount?: number;
        prunedCount?: number;
        status?: { lastError?: string | null };
      };
    }>("/api/settings/memory/consolidate", {}, { headers: requestHeaders() });
    if (data.data.started === false) {
      toast.info("后台已有记忆整理任务正在运行，请稍后查看结果");
    } else if (data.data.status?.lastError) {
      toast.error(data.data.status.lastError);
    } else {
      const sessions = data.data.consolidatedSessions ?? 0;
      const promoted = data.data.promotedCount ?? 0;
      const pruned = data.data.prunedCount ?? 0;
      toast.success(`整理完成：处理 ${sessions} 个会话，晋升 ${promoted} 条，清理过期 ${pruned} 条`);
    }
    await loadStatus();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    consolidatingNow.value = false;
  }
}

async function loadPinnedDocument(force = false) {
  if (pinnedDoc.loading || pinnedDoc.saving) return;
  if (!force && (pinnedDoc.conflict || (pinnedDoc.loaded && isPinnedDirty.value))) return;
  pinnedDoc.loading = true;
  pinnedDoc.error = "";
  try {
    const { data } = await axios.get<{ code: number; data: { content: string; revision: string } }>(
      clientApi.settingsPersonalizationGet.path,
      { params: { document: "memory" }, headers: requestHeaders() },
    );
    pinnedDoc.content = data.data.content;
    pinnedDoc.savedContent = data.data.content;
    pinnedDoc.revision = data.data.revision;
    pinnedDoc.conflict = false;
    pinnedDoc.loaded = true;
  } catch (err) {
    pinnedDoc.error = extractError(err);
  } finally {
    pinnedDoc.loading = false;
  }
}

async function savePinnedDocument() {
  if (!canSavePinned.value) return;
  pinnedDoc.saving = true;
  pinnedDoc.error = "";
  try {
    const { data } = await axios.put<{ code: number; data: { content: string; revision: string } }>(
      clientApi.settingsPersonalizationSave.path,
      { document: "memory", content: pinnedDoc.content, revision: pinnedDoc.revision },
      { headers: requestHeaders() },
    );
    pinnedDoc.content = data.data.content;
    pinnedDoc.savedContent = data.data.content;
    pinnedDoc.revision = data.data.revision;
    pinnedDoc.conflict = false;
    toast.success("全局置顶记忆已保存");
  } catch (err) {
    if (axios.isAxiosError(err) && err.response?.status === 409) {
      pinnedDoc.conflict = true;
      pinnedDoc.error = conflictMessage.id;
    } else {
      pinnedDoc.error = extractError(err);
    }
  } finally {
    pinnedDoc.saving = false;
  }
}

function refreshPanel() {
  void loadStatus();
  void loadPinnedDocument(false);
}

watch(
  () => props.visible,
  visible => {
    if (visible !== false) refreshPanel();
  },
  { immediate: true },
);

onActivated(() => {
  if (props.visible !== false) refreshPanel();
});
</script>

<style scoped lang="scss">
.memoryConfig {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .modelSelect {
    width: 256px;
    max-width: 100%;
  }

  .cycleSelect {
    width: 210px;
    max-width: 100%;
  }

  .scheduleControls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace8);
  }

  .pinnedSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
    margin-top: var(--uiSpace12);
    padding-top: var(--uiSpace16);
    border-top: 1px solid var(--uiBorderSubtle);

    .pinnedHeader {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }

    .pinnedFooter {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8) var(--uiSpace16);

      .pinnedStatus {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        font-variant-numeric: tabular-nums;
      }
    }
  }
}
</style>

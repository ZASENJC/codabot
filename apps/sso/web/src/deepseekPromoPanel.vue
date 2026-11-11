<template>
  <section class="panelCard promoSummaryCard" aria-labelledby="deepseekPromoHeading">
    <header class="panelHeader">
      <div>
        <h2 id="deepseekPromoHeading" tabindex="-1">DeepSeek 活动</h2>
        <p class="mutedText">控制 Coda 账号的 DeepSeek 折扣，以及 AITREEZ / 🍑Code 指定分组的消费返利。</p>
      </div>
      <div class="buttonRow">
        <span :class="['statusBadge', activeTone]">{{ activeLabel }}</span>
        <button type="button" class="primaryButton" :disabled="loading || saving || !data" @click="openEditor">
          编辑活动配置
        </button>
      </div>
    </header>

    <div v-if="errorMessage" class="errorBanner" role="alert">
      <span>{{ errorMessage }}</span>
    </div>
    <div v-if="noticeMessage" class="successBanner" aria-live="polite">
      <span>{{ noticeMessage }}</span>
    </div>

    <p v-if="loading && !data" class="mutedText">正在加载数据…</p>
    <div v-else-if="summaryItems.length" class="summaryGrid">
      <div v-for="item in summaryItems" :key="item.label" class="summaryItem">
        <span class="mutedText">{{ item.label }}</span>
        <strong>{{ item.value }}</strong>
      </div>
    </div>

    <section class="statsSection" aria-labelledby="deepseekPromoStatsHeading">
      <h3 id="deepseekPromoStatsHeading">活动统计</h3>
      <div class="statGrid">
        <div v-for="item in statItems" :key="item.label" class="statItem">
          <span class="mutedText">{{ item.label }}</span>
          <strong>{{ item.value }}</strong>
        </div>
      </div>
      <p v-if="!data && !loading" class="mutedText">暂无统计数据。</p>
    </section>

    <section class="rebatesSection" aria-labelledby="deepseekPromoRebatesHeading">
      <header class="panelHeader">
        <div>
          <h3 id="deepseekPromoRebatesHeading">最近返利记录</h3>
          <p class="mutedText">已入账与跳过的扫描结果都会记录，便于核对活动分组与结算条件。</p>
        </div>
      </header>
      <div class="tableWrap">
        <table class="promoTable">
          <thead>
            <tr>
              <th scope="col">时间</th>
              <th scope="col">来源站点与账号</th>
              <th scope="col">受益 Coda 账号</th>
              <th scope="col">模型</th>
              <th scope="col">分组</th>
              <th scope="col">站点估算消费</th>
              <th scope="col">返利积分</th>
              <th scope="col">状态 / 原因</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="loading && !data">
              <td colspan="8" class="emptyCell">正在加载返利记录…</td>
            </tr>
            <tr v-else-if="!recentRebates.length">
              <td colspan="8" class="emptyCell">暂无返利记录</td>
            </tr>
            <tr v-for="item in recentRebates" :key="item.usageId">
              <td>{{ formatPromoDateTime(item.createdAt) }}</td>
              <td>
                <div class="stackedCell">
                  <span>{{ tenantLabels[item.siteTenant] }}</span>
                  <span v-if="item.siteUsername" class="mutedText">@{{ item.siteUsername }}</span>
                </div>
              </td>
              <td>
                <div class="stackedCell">
                  <span>{{ item.codaEmail || item.codaUsername }}</span>
                  <span v-if="item.codaEmail" class="mutedText">@{{ item.codaUsername }}</span>
                </div>
              </td>
              <td>{{ item.modelId }}</td>
              <td><span class="codeBadge">{{ item.groupId }}</span></td>
              <td>{{ item.estimatedSitePoints }}</td>
              <td>{{ item.rebatePoints }}</td>
              <td>
                <div class="stackedCell">
                  <span :class="['statusBadge', item.status === 'credited' ? 'toneSuccess' : 'toneWarning']">
                    {{ item.status === "credited" ? "已入账" : "已跳过" }}
                  </span>
                  <span v-if="item.skipReason" class="skipReason">{{ item.skipReason }}</span>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <teleport to="body">
      <div
        v-if="dialogOpen"
        class="dialogScrim"
        role="dialog"
        aria-modal="true"
        aria-labelledby="deepseekPromoDialogTitle"
        @click.self="closeEditor"
        @keydown="handleDialogKeydown"
      >
        <div ref="dialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
          <header class="dialogHeader">
            <span class="dialogBadge" data-tone="brand" aria-hidden="true">
              <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
                <path d="M12 3v18M5 8l7 -5l7 5M5 16l7 5l7 -5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </span>
            <h3 id="deepseekPromoDialogTitle">编辑 DeepSeek 活动配置</h3>
            <p class="dialogSubtitle">活动只在设定时间窗内生效；返利仅统计指定分组，且不设上限。</p>
            <button type="button" class="iconCloseButton" :disabled="saving" aria-label="关闭活动配置窗口" @click="closeEditor">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </button>
          </header>

          <form :aria-busy="saving" @submit.prevent="submitConfig">
            <switchField v-model="formEnabled" label="启用活动" :disabled="saving" />

            <div class="formGrid">
              <label>
                <span>开始时间</span>
                <input v-model="formStartsAt" type="datetime-local" required :disabled="saving" />
              </label>
              <label>
                <span>结束时间</span>
                <input v-model="formEndsAt" type="datetime-local" required :disabled="saving" />
              </label>
            </div>

            <fieldset class="configFieldset">
              <legend>Coda 账号折扣</legend>
              <switchField v-model="formCodaEnabled" label="启用 Coda 模型折扣" :disabled="saving" />
              <div v-if="knownModels.length" class="modelChoiceGrid">
                <label v-for="modelId in knownModels" :key="modelId" class="modelChoice">
                  <input
                    type="checkbox"
                    :checked="formCodaModelIds.includes(modelId)"
                    :disabled="saving"
                    @change="onModelToggle($event, modelId)"
                  />
                  <span class="codeBadge">{{ modelId }}</span>
                </label>
              </div>
              <label>
                <span>其他模型 ID（逗号分隔，可选）</span>
                <input v-model.trim="formExtraModelIds" :disabled="saving" placeholder="例如 deepseek-flash" />
              </label>
              <label>
                <span>折扣基点</span>
                <input
                  v-model.trim="formCodaDiscountBps"
                  inputmode="numeric"
                  pattern="^[0-9]{1,5}$"
                  required
                  :disabled="saving"
                />
                <span class="fieldHint">{{ codaDiscountHint }}</span>
              </label>
            </fieldset>

            <fieldset class="configFieldset">
              <legend>{{ tenantLabels.siteA }} 指定分组返利</legend>
              <switchField v-model="formSiteAEnabled" :label="`启用 ${tenantLabels.siteA} 返利`" :disabled="saving" />
              <label>
                <span>返利分组 ID</span>
                <input
                  v-model.trim="formSiteAGroupId"
                  list="knownSiteAGroups"
                  :disabled="saving"
                  placeholder="仅该固定 DeepSeek 分组计入返利"
                />
                <datalist id="knownSiteAGroups">
                  <option v-for="groupId in knownSiteAGroups" :key="groupId" :value="groupId" />
                </datalist>
              </label>
            </fieldset>

            <fieldset class="configFieldset">
              <legend>{{ tenantLabels.siteB }} 指定分组返利</legend>
              <switchField v-model="formSiteBEnabled" :label="`启用 ${tenantLabels.siteB} 返利`" :disabled="saving" />
              <label>
                <span>返利分组 ID</span>
                <input
                  v-model.trim="formSiteBGroupId"
                  list="knownSiteBGroups"
                  :disabled="saving"
                  placeholder="仅该固定 DeepSeek 分组计入返利"
                />
                <datalist id="knownSiteBGroups">
                  <option v-for="groupId in knownSiteBGroups" :key="groupId" :value="groupId" />
                </datalist>
              </label>
            </fieldset>

            <label>
              <span>站点返利基点</span>
              <input
                v-model.trim="formRebateBps"
                inputmode="numeric"
                pattern="^[0-9]{1,5}$"
                required
                :disabled="saving"
              />
              <span class="fieldHint">{{ rebateHint }}</span>
            </label>

            <p v-if="formError" class="fieldError" role="alert">{{ formError }}</p>

            <div class="buttonRow">
              <button type="button" class="ghostButton" :disabled="saving" @click="closeEditor">取消</button>
              <button type="submit" class="primaryButton" :disabled="saving" :aria-busy="saving">
                {{ saving ? "正在保存…" : "保存活动配置" }}
              </button>
            </div>
          </form>
        </div>
      </div>
    </teleport>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from "vue";
import { tenantLabels } from "@coda/identity/types";
import { ssoAdminApi } from "./adminApi";
import type { SsoAdminDeepseekPromoInput, SsoAdminDeepseekPromoResponse } from "./adminApi";
import { formatBpsDiscount, formatBpsPercent, formatPromoDateTime } from "./siteRebateFormat";
import switchField from "./switchField.vue";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";

const emit = defineEmits<{
  dialogChange: [open: boolean];
}>();

const data = ref<SsoAdminDeepseekPromoResponse | null>(null);
const loading = ref(false);
const saving = ref(false);
const errorMessage = ref("");
const noticeMessage = ref("");
useAutoClear(errorMessage, "");
useAutoClear(noticeMessage, "");

const dialogOpen = ref(false);
const dialogRef = ref<HTMLElement>();
const formError = ref("");
let lastTrigger: HTMLElement | null = null;

const formEnabled = ref(false);
const formStartsAt = ref("");
const formEndsAt = ref("");
const formCodaEnabled = ref(false);
const formCodaModelIds = ref<string[]>([]);
const formExtraModelIds = ref("");
const formCodaDiscountBps = ref("8000");
const formSiteAEnabled = ref(false);
const formSiteAGroupId = ref("");
const formSiteBEnabled = ref(false);
const formSiteBGroupId = ref("");
const formRebateBps = ref("2000");

const knownModels = computed(() => data.value?.knownModels ?? []);
const knownSiteAGroups = computed(() => data.value?.knownSiteAGroups ?? []);
const knownSiteBGroups = computed(() => data.value?.knownSiteBGroups ?? []);
const recentRebates = computed(() => data.value?.recentRebates ?? []);

const config = computed(() => data.value?.config ?? null);
const activeNow = computed(() => {
  const value = config.value;
  if (!value?.enabled) return false;
  const startsAt = Date.parse(value.startsAt);
  const endsAt = Date.parse(value.endsAt);
  const now = Date.now();
  return Number.isFinite(startsAt) && Number.isFinite(endsAt) && startsAt <= now && now < endsAt;
});
const activeLabel = computed(() => {
  if (!config.value?.enabled) return "未启用";
  return activeNow.value ? "进行中" : "不在活动时间";
});
const activeTone = computed(() => (activeNow.value ? "toneSuccess" : config.value?.enabled ? "toneWarning" : "toneNeutral"));

const summaryItems = computed(() => {
  const value = config.value;
  if (!value) return [];
  return [
    { label: "活动开关", value: value.enabled ? "已启用" : "已停用" },
    { label: "活动周期", value: `${formatPromoDateTime(value.startsAt)} – ${formatPromoDateTime(value.endsAt)}` },
    {
      label: "Coda 折扣",
      value: value.codaEnabled
        ? `${value.codaModelIds.join("、") || "未选择模型"} · ${formatBpsDiscount(value.codaDiscountBps)}`
        : "未启用",
    },
    {
      label: `${tenantLabels.siteA} 返利`,
      value: value.siteAEnabled
        ? `${value.siteAGroupId || "未设置分组"} · ${formatBpsPercent(value.rebateBps)}`
        : "未启用",
    },
    {
      label: `${tenantLabels.siteB} 返利`,
      value: value.siteBEnabled
        ? `${value.siteBGroupId || "未设置分组"} · ${formatBpsPercent(value.rebateBps)}`
        : "未启用",
    },
    { label: "最近更新", value: formatPromoDateTime(value.updatedAt) },
  ];
});

const statItems = computed(() => {
  const stats = data.value?.stats;
  if (!stats) return [];
  return [
    { label: `${tenantLabels.siteA} 已关联数`, value: String(stats.linkedSiteACount) },
    { label: `${tenantLabels.siteB} 已关联数`, value: String(stats.linkedSiteBCount) },
    { label: "已入账笔数", value: String(stats.creditedCount) },
    { label: "累计发放返利积分", value: stats.totalRebatePoints },
    { label: "跳过笔数", value: String(stats.skippedCount) },
  ];
});

const codaDiscountHint = computed(() => {
  const bps = Number(formCodaDiscountBps.value);
  if (!Number.isInteger(bps) || bps < 1 || bps > 10000) return "填写 1–10000 的整数";
  return `${bps} = ${formatBpsDiscount(bps)}（${formatBpsPercent(bps)}）`;
});

const rebateHint = computed(() => {
  const bps = Number(formRebateBps.value);
  if (!Number.isInteger(bps) || bps < 1 || bps > 10000) return "填写 1–10000 的整数";
  return `${bps} = 返利 ${formatBpsPercent(bps)}`;
});

function toDateTimeLocal(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const pad = (part: number) => String(part).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

async function loadData() {
  if (loading.value) return;
  loading.value = true;
  errorMessage.value = "";
  try {
    data.value = await ssoAdminApi.read<SsoAdminDeepseekPromoResponse>("deepseekPromo");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "加载 DeepSeek 活动配置失败";
  } finally {
    loading.value = false;
  }
}

function openEditor() {
  const value = config.value;
  if (!value || saving.value) return;
  lastTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  formEnabled.value = value.enabled;
  formStartsAt.value = toDateTimeLocal(value.startsAt);
  formEndsAt.value = toDateTimeLocal(value.endsAt);
  formCodaEnabled.value = value.codaEnabled;
  const known = new Set(knownModels.value);
  formCodaModelIds.value = value.codaModelIds.filter(modelId => known.has(modelId));
  formExtraModelIds.value = value.codaModelIds.filter(modelId => !known.has(modelId)).join(", ");
  formCodaDiscountBps.value = String(value.codaDiscountBps);
  formSiteAEnabled.value = value.siteAEnabled;
  formSiteAGroupId.value = value.siteAGroupId;
  formSiteBEnabled.value = value.siteBEnabled;
  formSiteBGroupId.value = value.siteBGroupId;
  formRebateBps.value = String(value.rebateBps);
  formError.value = "";
  dialogOpen.value = true;
  emit("dialogChange", true);
  void nextTick(() => focusFirstAction(dialogRef.value));
}

function closeEditor() {
  if (saving.value) return;
  dialogOpen.value = false;
  emit("dialogChange", false);
  formError.value = "";
  void nextTick(() => lastTrigger?.focus());
}

function handleDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, () => void closeEditor());
}

function onModelToggle(event: Event, modelId: string) {
  const checked = (event.target as HTMLInputElement).checked;
  const next = new Set(formCodaModelIds.value);
  if (checked) next.add(modelId);
  else next.delete(modelId);
  formCodaModelIds.value = [...next];
}

function collectModelIds(): string[] {
  const extra = formExtraModelIds.value
    .split(/[,，\s]+/)
    .map(item => item.trim())
    .filter(Boolean);
  return [...new Set([...formCodaModelIds.value, ...extra])];
}

async function submitConfig() {
  if (saving.value) return;
  formError.value = "";
  const startsAt = new Date(formStartsAt.value);
  const endsAt = new Date(formEndsAt.value);
  if (Number.isNaN(startsAt.getTime()) || Number.isNaN(endsAt.getTime())) {
    formError.value = "请填写有效的开始与结束时间";
    return;
  }
  if (startsAt.getTime() >= endsAt.getTime()) {
    formError.value = "结束时间必须晚于开始时间";
    return;
  }
  const codaDiscountBps = Number(formCodaDiscountBps.value);
  if (!Number.isInteger(codaDiscountBps) || codaDiscountBps < 1 || codaDiscountBps > 10000) {
    formError.value = "Coda 折扣基点必须是 1–10000 的整数";
    return;
  }
  const rebateBps = Number(formRebateBps.value);
  if (!Number.isInteger(rebateBps) || rebateBps < 1 || rebateBps > 10000) {
    formError.value = "站点返利基点必须是 1–10000 的整数";
    return;
  }
  const codaModelIds = collectModelIds();
  if (codaModelIds.length > 64) {
    formError.value = "参与折扣的模型最多 64 个";
    return;
  }
  if (formCodaEnabled.value && codaModelIds.length === 0) {
    formError.value = "启用 Coda 折扣时至少选择一个模型";
    return;
  }
  if (formSiteAEnabled.value && !formSiteAGroupId.value) {
    formError.value = `启用 ${tenantLabels.siteA} 返利时必须填写固定分组 ID`;
    return;
  }
  if (formSiteBEnabled.value && !formSiteBGroupId.value) {
    formError.value = `启用 ${tenantLabels.siteB} 返利时必须填写固定分组 ID`;
    return;
  }
  const input: SsoAdminDeepseekPromoInput = {
    enabled: formEnabled.value,
    startsAt: startsAt.toISOString(),
    endsAt: endsAt.toISOString(),
    codaEnabled: formCodaEnabled.value,
    codaModelIds,
    codaDiscountBps,
    siteAEnabled: formSiteAEnabled.value,
    siteAGroupId: formSiteAGroupId.value,
    siteBEnabled: formSiteBEnabled.value,
    siteBGroupId: formSiteBGroupId.value,
    rebateBps,
  };
  saving.value = true;
  try {
    await ssoAdminApi.save("deepseekPromo", input);
    await loadData();
    dialogOpen.value = false;
    emit("dialogChange", false);
    noticeMessage.value = "DeepSeek 活动配置已保存。";
    void nextTick(() => lastTrigger?.focus());
  } catch (error) {
    formError.value = error instanceof Error ? error.message : "保存 DeepSeek 活动配置失败";
  } finally {
    saving.value = false;
  }
}

onMounted(() => {
  void loadData();
});

onUnmounted(() => {
  if (dialogOpen.value) emit("dialogChange", false);
});

defineExpose({ refresh: loadData });
</script>

<style lang="scss" scoped>
.promoSummaryCard {
  gap: var(--uiSpace20);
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
}

.toneSuccess {
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
}

.toneWarning {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.toneNeutral {
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
}

.summaryGrid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
  gap: var(--uiSpace12);
}

.summaryItem {
  min-width: 0;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace6);

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
  }
}

.statsSection,
.rebatesSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  h3 {
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }
}

.statGrid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: var(--uiSpace12);
}

.statItem {
  min-width: 0;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontHeading);
    font-weight: 600;
    line-height: var(--uiLineHeading);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
}

.tableWrap {
  width: 100%;
  overflow-x: auto;
  border-radius: var(--uiRadiusMd);
}

.promoTable {
  width: 100%;
  min-width: 1080px;
  border-collapse: separate;
  border-spacing: 0;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;

  th,
  td {
    padding: var(--uiSpace12) var(--uiSpace16);
    border-bottom: 1px solid var(--uiBorderSubtle);
    vertical-align: middle;
    white-space: nowrap;
  }

  th {
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 600;
  }

  td {
    height: 52px;
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  tbody tr:hover {
    background: var(--uiFillSubtle);
  }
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

.skipReason {
  max-width: 300px;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: normal;
}

.emptyCell {
  padding: var(--uiSpace32);
  color: var(--uiTextTertiary);
  text-align: center;
}

.formGrid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.configFieldset {
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  gap: var(--uiSpace12);
}

.configFieldset legend {
  padding: 0 var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineLabel);
}

.fieldHint {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.modelChoiceGrid {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}

.modelChoice {
  flex-direction: row;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 36px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextPrimary);
  background: var(--uiBgSurface);
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);

  &:has(> input:focus-visible) {
    background: var(--uiBrandTintStrong);
  }
}

.modelChoice input {
  width: 16px;
  height: 16px;
  min-height: 16px;
  flex: 0 0 16px;
  padding: 0;
  accent-color: var(--uiBrand);
}

.dialogSurface form > .buttonRow {
  display: flex;
  flex-direction: column-reverse;
  align-items: stretch;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

.dialogSurface form > .buttonRow > button {
  width: 100%;
  min-height: 40px;
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}

@media (max-width: 760px) {
  .formGrid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 640px) {
  .modelChoice,
  .dialogSurface form > .buttonRow > button {
    min-height: 44px;
  }
}
</style>

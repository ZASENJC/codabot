<template>
  <section class="panelCard" aria-labelledby="usageHeading">
    <header class="panelHeader">
      <div>
        <h2 id="usageHeading">调用明细</h2>
        <p v-if="siteBilled" class="mutedText">由所属站点计费</p>
      </div>
      <div class="buttonRow">
        <a v-if="siteConsoleUrl" class="actionLink" :href="siteConsoleUrl" target="_blank" rel="noopener noreferrer">站点控制台</a>
        <button type="button" class="ghostButton" :disabled="loading" :aria-busy="loading && !loadingMore" @click="reload">刷新</button>
      </div>
    </header>

    <div class="inlineRow usageFilters">
      <label>
        <span>状态</span>
        <select v-model="stateFilter" :disabled="loading" @change="reload">
          <option value="">全部状态</option>
          <option v-for="(label, key) in stateLabels" :key="key" :value="key">{{ label }}</option>
        </select>
      </label>
      <label>
        <span>模型</span>
        <select v-model="modelFilter" :disabled="loading" @change="reload">
          <option value="">全部模型</option>
          <option v-for="id in models" :key="id" :value="id">{{ id }}</option>
        </select>
      </label>
    </div>

    <div v-if="errorMessage" class="errorBanner" role="alert">
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
        <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span>{{ errorMessage }}</span>
    </div>

    <p v-if="loading && items.length === 0" class="mutedText emptyUsageState" role="status" aria-busy="true">正在加载调用明细…</p>
    <p v-else-if="items.length === 0" class="mutedText emptyUsageState">暂无调用明细</p>

    <ul v-else class="usageList" :aria-busy="loading">
      <li v-for="item in items" :key="item.id" class="usageRow">
        <div class="usageMain">
          <strong class="usageModel">{{ item.modelId }}</strong>
          <span class="mutedText">{{ mediaLabels[item.mediaType] ?? item.mediaType }} · {{ formatTime(item.createdAt) }}</span>
          <span v-if="tokenSummary(item)" class="mutedText usageTokens">{{ tokenSummary(item) }}</span>
          <span class="mutedText usageRequestId">请求 ID {{ item.requestId }}</span>
        </div>
        <div class="usageSide">
          <span class="stateBadge" :class="`${item.state}State`">{{ stateLabels[item.state] }}</span>
          <strong class="usagePoints">{{ pointsText(item) }}</strong>
          <span v-if="!siteBilled && item.platformSubsidyPoints !== '0'" class="mutedText">超出预扣部分平台承担 {{ item.platformSubsidyPoints }} 积分</span>
        </div>
      </li>
    </ul>

    <div v-if="hasMore" class="buttonRow loadMoreRow">
      <button type="button" class="ghostButton" :disabled="loading" :aria-busy="loadingMore" @click="loadMore">加载更多</button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { ssoApi } from "./api";
import type { SsoUsageItem, SsoUsageState } from "./api";

const props = defineProps<{ siteBilled: boolean; siteConsoleUrl?: string }>();

const stateLabels: Record<SsoUsageState, string> = {
  running: "进行中",
  succeeded: "成功",
  failed: "失败",
  cancelled: "已取消",
  unknown: "待核对",
};

const mediaLabels: Record<string, string> = {
  text: "对话",
  image: "图片",
  video: "视频",
  audio: "音频",
  music: "音乐",
};

const items = ref<SsoUsageItem[]>([]);
const models = ref<string[]>([]);
const hasMore = ref(false);
const loading = ref(false);
const loadingMore = ref(false);
const errorMessage = ref("");
const stateFilter = ref<SsoUsageState | "">("");
const modelFilter = ref("");
let requestSeq = 0;

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}

function tokenSummary(item: SsoUsageItem): string {
  const parts: [string, number][] = [
    ["输入", item.inputTokens],
    ["输出", item.outputTokens],
    ["缓存命中", item.cachedTokens],
    ["缓存写入", item.cacheCreationTokens],
  ];
  const segments = parts.filter(([, count]) => count > 0).map(([label, count]) => `${label} ${count.toLocaleString("zh-CN")} Token`);
  if (item.inputTokens > 0) {
    const rate = Number((Math.min(item.cachedTokens, item.inputTokens) / item.inputTokens * 100).toFixed(1));
    segments.push(`缓存率 ${rate}%`);
  }
  return segments.join(" · ");
}

function pointsText(item: SsoUsageItem): string {
  if (props.siteBilled) return "站点计费";
  if (item.heldPoints !== null) return `预扣 ${item.heldPoints} 积分`;
  if (item.pointsCharged !== "0") return `-${item.pointsCharged} 积分`;
  return item.state === "failed" || item.state === "cancelled" ? "未扣费" : "0 积分";
}

// 翻页按偏移量追加；期间有新调用插入时旧记录会后移，按 id 去重避免重复显示。
async function load(append: boolean) {
  const seq = ++requestSeq;
  loading.value = true;
  loadingMore.value = append;
  errorMessage.value = "";
  try {
    const page = await ssoApi.usage({
      offset: append ? items.value.length : 0,
      state: stateFilter.value || undefined,
      modelId: modelFilter.value || undefined,
    });
    if (seq !== requestSeq) return;
    const known = new Set(append ? items.value.map(item => item.id) : []);
    items.value = append ? [...items.value, ...page.items.filter(item => !known.has(item.id))] : page.items;
    hasMore.value = page.hasMore;
    models.value = page.models;
  } catch (error) {
    if (seq === requestSeq) errorMessage.value = error instanceof Error ? error.message : "加载调用明细失败";
  } finally {
    if (seq === requestSeq) {
      loading.value = false;
      loadingMore.value = false;
    }
  }
}

function reload() {
  void load(false);
}

function loadMore() {
  void load(true);
}

onMounted(reload);
</script>

<style lang="scss" scoped>
.usageFilters > label {
  max-width: 280px;
}

.emptyUsageState {
  padding: var(--uiSpace24) 0;
  text-align: center;
}

.usageList {
  display: flex;
  flex-direction: column;
}

.usageRow {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--uiSpace16);
  padding: var(--uiSpace16) 0;
  border-bottom: 1px solid var(--uiBorderSubtle);

  &:last-child {
    border-bottom: 0;
  }
}

.usageMain {
  min-width: 0;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace4);
}

.usageModel {
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontTitleSm);
  line-height: var(--uiLineTitleSm);
  font-weight: 600;
  overflow-wrap: anywhere;
}

.usageTokens {
  font-variant-numeric: tabular-nums;
}

.usageRequestId {
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
}

.usageSide {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: var(--uiSpace6);
  text-align: right;
}

.usagePoints {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  line-height: var(--uiLineTitle);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.stateBadge {
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.succeededState {
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
}

.failedState {
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
}

.runningState {
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
}

.unknownState {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.loadMoreRow {
  justify-content: center;
}

@media (max-width: 640px) {
  .usageFilters {
    flex-direction: column;
    align-items: stretch;
  }

  .usageFilters > label {
    max-width: none;
  }

  .usageRow {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--uiSpace12);
  }

  .usageSide {
    align-items: flex-start;
    text-align: left;
  }
}
</style>

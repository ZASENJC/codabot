<template>
  <div
    v-if="item"
    class="dialogScrim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="usageDetailHeading"
    @click.self="emit('close')"
    @keydown="handleKeydown"
  >
    <div ref="dialogRef" class="dialogSurface usageDetailSurface" tabindex="-1">
      <header class="usageDetailHeader">
        <div class="usageDetailTitleGroup">
          <h3 id="usageDetailHeading">日志详情</h3>
          <span :class="['usageHeaderState', `stateTone${capitalize(stateMeta.tone)}`]">{{ stateMeta.label }}</span>
        </div>
        <button type="button" class="iconCloseButton" aria-label="关闭日志详情" @click="emit('close')">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      </header>

      <div class="usageDetailBody">
        <dl class="metaGrid">
          <div class="metaRow">
            <dt>请求 ID</dt>
            <dd class="monoText copyableValue">
              <span>{{ item.requestId }}</span>
              <button
                type="button"
                class="inlineCopyButton"
                :aria-label="copiedKey === 'requestId' ? '已复制请求 ID' : '复制请求 ID'"
                @click="copyText('requestId', item.requestId)"
              >
                <svg v-if="copiedKey === 'requestId'" width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M3.5 8.5L6.5 11.5L12.5 4.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <svg v-else width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" stroke="currentColor" stroke-width="1.4" />
                  <path d="M10.5 5.5V3.5C10.5 2.95 10.05 2.5 9.5 2.5H3.5C2.95 2.5 2.5 2.95 2.5 3.5V9.5C2.5 10.05 2.95 10.5 3.5 10.5H5.5" stroke="currentColor" stroke-width="1.4" />
                </svg>
              </button>
            </dd>
          </div>
          <div class="metaRow">
            <dt>渠道</dt>
            <dd class="monoText">{{ channelMeta.full }}</dd>
          </div>
          <div class="metaRow">
            <dt>用户</dt>
            <dd class="userMetaCell">
              <span class="userPrimaryName">{{ userMeta.name }}</span>
              <span class="monoSubtle">{{ userMeta.shortTag }}</span>
              <span class="tenantPill">{{ tenantLabelOf(item.tenant) }}</span>
              <span v-if="item.user?.email" class="monoSubtle">{{ item.user.email }}</span>
            </dd>
          </div>
          <div class="metaRow">
            <dt>用户 ID</dt>
            <dd class="monoSubtle">{{ item.userId }}</dd>
          </div>
          <div class="metaRow">
            <dt>分组</dt>
            <dd class="monoText">
              <span>{{ groupMeta.badge }}</span>
              <span v-if="groupMeta.subGroup && groupMeta.subGroup !== groupMeta.badge" class="monoSubtle">（上游 {{ groupMeta.subGroup }}）</span>
            </dd>
          </div>
          <div class="metaRow">
            <dt>模型</dt>
            <dd class="monoText">
              <span>{{ item.modelId }}</span>
              <span class="monoSubtle"> · {{ mediaTypeLabels[item.mediaType] ?? item.mediaType }}</span>
            </dd>
          </div>
          <div class="metaRow">
            <dt>响应时间</dt>
            <dd :class="['monoText', item.durationMs ? 'highlightLatency' : '']">
              <span>{{ responseTimeSummary }}</span>
              <span v-if="streamMeta.tps" class="monoSubtle"> · {{ streamMeta.tps }}</span>
            </dd>
          </div>
          <div class="metaRow">
            <dt>调用时间</dt>
            <dd class="monoText">{{ formatDateTime(item.createdAt) }}</dd>
          </div>
          <div v-if="item.reconcileReason" class="metaRow">
            <dt>状态原因</dt>
            <dd class="reasonText monoText">{{ item.reconcileReason }}</dd>
          </div>
        </dl>

        <section class="detailSection" aria-label="请求转换">
          <h4 class="sectionHeading">请求转换</h4>
          <div class="sectionCard requestCard">
            <div class="requestPathRow">
              <span class="cardLabel">路径</span>
              <span class="monoText requestPathText">{{ item.requestPath }}</span>
              <button
                type="button"
                class="inlineCopyButton"
                :aria-label="copiedKey === 'path' ? '已复制路径' : '复制路径'"
                @click="copyText('path', item.requestPath)"
              >
                <svg v-if="copiedKey === 'path'" width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M3.5 8.5L6.5 11.5L12.5 4.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <svg v-else width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" stroke="currentColor" stroke-width="1.4" />
                  <path d="M10.5 5.5V3.5C10.5 2.95 10.05 2.5 9.5 2.5H3.5C2.95 2.5 2.5 2.95 2.5 3.5V9.5C2.5 10.05 2.95 10.5 3.5 10.5H5.5" stroke="currentColor" stroke-width="1.4" />
                </svg>
              </button>
            </div>
            <div class="protocolTagRow">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="4" cy="4" r="1.75" stroke="currentColor" stroke-width="1.4" />
                <circle cx="12" cy="12" r="1.75" stroke="currentColor" stroke-width="1.4" />
                <path d="M5.75 4H9.5C10.88 4 12 5.12 12 6.5V10.25" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              </svg>
              <span>{{ protocolFormatLabel }}</span>
            </div>
          </div>
        </section>

        <section class="detailSection" aria-label="请求策略决策">
          <h4 class="sectionHeading withIcon">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <circle cx="4" cy="4" r="1.75" stroke="currentColor" stroke-width="1.4" />
              <circle cx="12" cy="12" r="1.75" stroke="currentColor" stroke-width="1.4" />
              <path d="M5.75 4H9.5C10.88 4 12 5.12 12 6.5V10.25" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
            </svg>
            <span>请求策略决策</span>
          </h4>
          <ol class="sectionCard stepList">
            <li class="stepItem">
              <span class="stepIndex">1</span>
              <div class="stepContent">
                <div class="stepTitle">选择渠道 · {{ channelMeta.primary }}</div>
                <div class="stepSub">分组 {{ groupMeta.subGroup || groupMeta.badge }}{{ groupMeta.ratioText ? ` · 倍率 ${groupMeta.ratioText}` : "" }}</div>
                <div class="stepSource">来源：{{ item.tenant === "coda" ? "固定分组路由" : "站点实时权益" }}</div>
              </div>
            </li>
            <li class="stepItem">
              <span class="stepIndex">2</span>
              <div class="stepContent">
                <div class="stepTitle">{{ stepResultTitle }} · {{ channelMeta.primary }}</div>
                <div class="stepSub">
                  <span v-if="item.durationMs">{{ item.durationMs }} ms · </span>
                  <span>{{ groupMeta.subGroup || groupMeta.badge }}</span>
                </div>
                <div class="stepSource">来源：{{ stepResultSource }}</div>
              </div>
            </li>
          </ol>
        </section>

        <div v-if="item.reasoningEffort" class="inlineHighlightRow">
          <span class="cardLabel">推理强度</span>
          <strong class="effortValue monoText">{{ item.reasoningEffort }}</strong>
        </div>

        <section v-if="showTokenSection" class="detailSection" aria-label="Token 明细">
          <h4 class="sectionHeading">Token 明细</h4>
          <dl class="sectionCard kvCardList">
            <div class="kvRow">
              <dt>输入 Token</dt>
              <dd class="monoText">{{ formatInt(item.inputTokens) }}</dd>
            </div>
            <div class="kvRow">
              <dt>输出 Token</dt>
              <dd class="monoText">{{ formatInt(item.outputTokens) }}</dd>
            </div>
            <div v-if="item.cachedTokens > 0 || item.pricing?.cacheReadPer1m !== null" class="kvRow">
              <dt>缓存读取</dt>
              <dd class="monoText">
                <span>{{ formatInt(item.cachedTokens) }}</span>
                <span v-if="cacheBadge" class="cacheHitPill">{{ cacheBadge }}</span>
              </dd>
            </div>
            <div v-if="item.cacheCreationTokens > 0 || item.pricing?.cacheWritePer1m !== null" class="kvRow">
              <dt>缓存写入</dt>
              <dd class="monoText">{{ formatInt(item.cacheCreationTokens) }}</dd>
            </div>
            <div v-if="streamMeta.tps" class="kvRow">
              <dt>生成速度</dt>
              <dd class="monoText">{{ streamMeta.tps }}</dd>
            </div>
          </dl>
        </section>

        <section class="detailSection" aria-label="计费详情">
          <h4 class="sectionHeading">计费详情</h4>
          <dl class="sectionCard kvCardList">
            <div class="kvRow">
              <dt>计费模式</dt>
              <dd>{{ billingModeTitle(item) }}</dd>
            </div>
            <div v-if="item.pricing?.matchedTier" class="kvRow">
              <dt>命中阶梯</dt>
              <dd class="monoText">{{ item.pricing.matchedTier }}</dd>
            </div>
            <template v-if="item.pricing?.mode === 'perCall' && item.pricing.callPrice !== null">
              <div class="kvRow">
                <dt>单次价格</dt>
                <dd class="monoText">积分 {{ formatRateNumber(item.pricing.callPrice) }}/次</dd>
              </div>
              <div v-if="item.pricing.requestedCount" class="kvRow">
                <dt>调用次数</dt>
                <dd class="monoText">{{ item.pricing.requestedCount }}</dd>
              </div>
            </template>
            <template v-else-if="item.pricing?.inputPer1m !== null && item.pricing?.outputPer1m !== null">
              <div class="kvRow">
                <dt>输入</dt>
                <dd class="monoText">积分 {{ formatRateNumber(item.pricing.inputPer1m) }}/M</dd>
              </div>
              <div class="kvRow">
                <dt>输出</dt>
                <dd class="monoText">积分 {{ formatRateNumber(item.pricing.outputPer1m) }}/M</dd>
              </div>
              <div v-if="item.pricing.cacheReadPer1m !== null" class="kvRow">
                <dt>缓存读取</dt>
                <dd class="monoText">积分 {{ formatRateNumber(item.pricing.cacheReadPer1m) }}/M</dd>
              </div>
              <div v-if="item.pricing.cacheWritePer1m !== null" class="kvRow">
                <dt>缓存写入</dt>
                <dd class="monoText">积分 {{ formatRateNumber(item.pricing.cacheWritePer1m) }}/M</dd>
              </div>
            </template>
            <div class="kvRow">
              <dt>专属倍率</dt>
              <dd class="monoText">{{ groupMeta.fixedRatioText }}</dd>
            </div>
            <div class="kvRow">
              <dt>计费路径</dt>
              <dd>{{ item.tenant === "coda" ? "上游返回 · 积分账本" : `${tenantLabelOf(item.tenant)} 站点结算` }}</dd>
            </div>
            <div v-if="item.pricing?.heldPoints !== null && item.pricing?.heldPoints !== undefined" class="kvRow">
              <dt>预扣积分</dt>
              <dd class="monoText">积分 {{ item.pricing.heldPoints }}</dd>
            </div>
            <div class="kvRow">
              <dt>总费用</dt>
              <dd class="monoText">{{ item.tenant === "coda" ? `积分 ${item.pointsCharged}` : "站点直扣" }}</dd>
            </div>
            <div v-if="item.platformSubsidyPoints && item.platformSubsidyPoints !== '0'" class="kvRow">
              <dt>平台补贴</dt>
              <dd class="monoText">积分 {{ item.platformSubsidyPoints }}</dd>
            </div>
          </dl>
        </section>

        <section v-if="showDynamicPricingSection" class="detailSection" aria-label="动态计费">
          <h4 class="sectionHeading">动态计费</h4>
          <div class="sectionCard dynamicCard">
            <div v-if="item.pricing.tiers.length > 0" class="tierBlock">
              <div class="subBlockTitle">分档价格表</div>
              <div class="tierTableWrap">
                <table class="tierTable">
                  <thead>
                    <tr>
                      <th scope="col">档位</th>
                      <th scope="col">输入</th>
                      <th scope="col">输出</th>
                      <th v-if="hasTierCacheRead" scope="col">缓存读取</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr v-for="tier in item.pricing.tiers" :key="tier.name" :class="{ matchedTierRow: tier.matched }">
                      <td>
                        <div class="tierNameCell">
                          <span class="tierPill monoText">{{ tier.name }}</span>
                          <span v-if="tier.matched" class="tierHitBadge">已命中</span>
                        </div>
                      </td>
                      <td class="monoText">积分{{ formatRateNumber(tier.input, true) }}</td>
                      <td class="monoText">积分{{ formatRateNumber(tier.output, true) }}</td>
                      <td v-if="hasTierCacheRead" class="monoText">
                        {{ tier.cacheRead !== undefined ? `积分${formatRateNumber(tier.cacheRead, true)}` : "-" }}
                      </td>
                    </tr>
                  </tbody>
                </table>
              </div>
            </div>
            <div v-if="item.pricing.timeBased" class="conditionBlock">
              <div class="subBlockTitle">条件乘数</div>
              <div class="conditionRow">
                <span>含时段动态计费规则（按请求预扣时刻所在时区与时段结算）</span>
                <span class="conditionTag monoText">时段规则</span>
              </div>
            </div>
          </div>
        </section>
      </div>

      <footer v-if="item.resolvable" class="usageDetailFooter">
        <button type="button" class="primaryButton" @click="emit('resolve', item)">人工处置此记录</button>
      </footer>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import type { SsoAdminUsageItem } from "./adminApi";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";
import {
  billingModeTitle,
  formatCacheRateBadge,
  formatDateTime,
  formatInt,
  formatRateNumber,
  formatSeconds,
  formatUsageChannel,
  formatUsageGroup,
  formatUsageStream,
  formatUsageUser,
  mediaTypeLabels,
  tenantLabelOf,
  usageStateMeta,
} from "./usageFormat";

const props = defineProps<{
  item: SsoAdminUsageItem | null;
}>();

const emit = defineEmits<{
  close: [];
  resolve: [item: SsoAdminUsageItem];
}>();

const dialogRef = ref<HTMLElement | null>(null);
const copiedKey = ref<"" | "requestId" | "path">("");
let copyTimer: ReturnType<typeof setTimeout> | undefined;

watch(
  () => props.item,
  async next => {
    copiedKey.value = "";
    if (next) {
      await nextTick();
      focusFirstAction(dialogRef.value);
    }
  },
);

const stateMeta = computed(() => (props.item ? usageStateMeta(props.item) : { label: "-", tone: "neutral" as const }));
const channelMeta = computed(() => (props.item ? formatUsageChannel(props.item) : { primary: "-", secondary: "", full: "-" }));
const userMeta = computed(() => (props.item ? formatUsageUser(props.item) : { name: "-", initial: "U", shortTag: "", tooltip: "" }));
const groupMeta = computed(() => (props.item ? formatUsageGroup(props.item) : { badge: "-", subGroup: "", ratioText: "", fixedRatioText: "-" }));
const streamMeta = computed(() => (props.item ? formatUsageStream(props.item) : { label: "-", isStream: false, tps: "" }));
const cacheBadge = computed(() => (props.item ? formatCacheRateBadge(props.item) : ""));

const responseTimeSummary = computed(() => {
  const row = props.item;
  if (!row) return "-";
  const total = formatSeconds(row.durationMs);
  if (row.firstTokenMs && row.durationMs) {
    return `${total} (FRT: ${formatSeconds(row.firstTokenMs)})`;
  }
  return total;
});

const protocolFormatLabel = computed(() => {
  const row = props.item;
  if (!row) return "-";
  if (row.mediaType === "video" || row.mediaType === "music") return "异步任务格式";
  if (row.stream === true) return "流式格式 (SSE)";
  return "原生格式 (JSON)";
});

const stepResultTitle = computed(() => {
  switch (props.item?.state) {
    case "succeeded": return "请求已完成";
    case "running": return "请求执行中";
    case "failed": return "请求未通过";
    case "cancelled": return "请求已取消";
    default: return "结果待核实";
  }
});

const stepResultSource = computed(() => {
  if (!props.item) return "-";
  if (props.item.state === "succeeded") return "上游响应";
  if (props.item.reconcileReason) return props.item.reconcileReason;
  return "网关状态记录";
});

const showTokenSection = computed(() => {
  const row = props.item;
  if (!row) return false;
  return row.mediaType === "text" || row.inputTokens > 0 || row.outputTokens > 0 || row.cachedTokens > 0;
});

const showDynamicPricingSection = computed(() => {
  const p = props.item?.pricing;
  if (!p) return false;
  return p.mode === "dynamic" || p.tiers.length > 1 || p.timeBased;
});

const hasTierCacheRead = computed(() => Boolean(props.item?.pricing?.tiers.some(tier => tier.cacheRead !== undefined)));

function capitalize(text: string): string {
  return text ? text[0]!.toUpperCase() + text.slice(1) : "";
}

async function copyText(key: "requestId" | "path", value: string) {
  if (!value || typeof navigator === "undefined" || !navigator.clipboard) return;
  try {
    await navigator.clipboard.writeText(value);
    copiedKey.value = key;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copiedKey.value = ""; }, 1600);
  } catch {
    copiedKey.value = "";
  }
}

function handleKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, () => emit("close"));
}
</script>

<style lang="scss" scoped>
.usageDetailSurface {
  max-width: 600px;
  padding: 0;
  gap: 0;
  overflow: hidden;

  .usageDetailHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16) var(--uiSpace20);
    border-bottom: 1px solid var(--uiBorderSubtle);

    .usageDetailTitleGroup {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;

      h3 {
        font-size: var(--uiFontTitle);
        line-height: var(--uiLineTitle);
        font-weight: 600;
        color: var(--uiTextPrimary);
      }
    }
  }

  .usageHeaderState {
    display: inline-flex;
    align-items: center;
    padding: var(--uiSpace2) var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 600;

    &.stateToneSuccess {
      background: var(--uiSuccessTint);
      color: var(--uiSuccessText);
    }

    &.stateToneInfo {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.stateToneWarning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.stateToneDanger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &.stateToneNeutral {
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }

  .usageDetailBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    padding: var(--uiSpace20);
    overflow-y: auto;
    max-height: calc(min(85vh, calc(100dvh - var(--uiSpace32))) - 64px);
  }

  .monoText {
    font-family: var(--uiFontMono);
    font-variant-numeric: tabular-nums;
  }

  .monoSubtle {
    font-family: var(--uiFontMono);
    font-variant-numeric: tabular-nums;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .metaGrid {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: var(--uiSpace8) var(--uiSpace16);
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .metaRow {
      display: contents;
    }

    dt {
      color: var(--uiTextTertiary);
    }

    dd {
      margin: 0;
      min-width: 0;
      color: var(--uiTextPrimary);
      overflow-wrap: anywhere;
    }

    .copyableValue {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex-wrap: wrap;
    }

    .userMetaCell {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .userPrimaryName {
        font-weight: 600;
      }

      .tenantPill {
        padding: 0 var(--uiSpace6);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }
    }

    .highlightLatency {
      color: var(--uiSuccessText);
      font-weight: 600;
    }

    .reasonText {
      color: var(--uiWarningText);
    }
  }

  .inlineCopyButton {
    width: 24px;
    height: 24px;
    min-height: 24px;
    padding: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextTertiary);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .detailSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .sectionHeading {
      margin: 0;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 600;
      color: var(--uiTextSecondary);

      &.withIcon {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
      }
    }
  }

  .sectionCard {
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    padding: var(--uiSpace12) var(--uiSpace16);
  }

  .cardLabel {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .requestCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .requestPathRow {
      display: grid;
      grid-template-columns: 72px minmax(0, 1fr) auto;
      align-items: center;
      gap: var(--uiSpace12);

      .requestPathText {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        overflow-wrap: anywhere;
      }
    }

    .protocolTagRow {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .stepList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .stepItem {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace12);

      .stepIndex {
        flex: 0 0 22px;
        width: 22px;
        height: 22px;
        margin-top: var(--uiSpace2);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        color: var(--uiTextSecondary);
        display: inline-flex;
        align-items: center;
        justify-content: center;
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
      }

      .stepContent {
        min-width: 0;
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);

        .stepTitle {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 600;
        }

        .stepSub,
        .stepSource {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }
      }
    }
  }

  .inlineHighlightRow {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    align-items: center;
    gap: var(--uiSpace16);
    padding: 0 var(--uiSpace4);

    .effortValue {
      color: var(--uiWarningText);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 600;
    }
  }

  .kvCardList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .kvRow {
      display: grid;
      grid-template-columns: 96px minmax(0, 1fr);
      align-items: baseline;
      gap: var(--uiSpace16);

      dt {
        color: var(--uiTextTertiary);
      }

      dd {
        margin: 0;
        color: var(--uiTextPrimary);
        display: inline-flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
      }
    }
  }

  .cacheHitPill {
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusSm);
    background: var(--uiInfoTint);
    color: var(--uiInfoText);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 600;
  }

  .dynamicCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);

    .subBlockTitle {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      margin-bottom: var(--uiSpace8);
    }

    .tierTableWrap {
      width: 100%;
      overflow-x: auto;
    }

    .tierTable {
      width: 100%;
      border-collapse: separate;
      border-spacing: 0 var(--uiSpace4);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);

      th {
        padding: var(--uiSpace4) var(--uiSpace12);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        text-align: right;

        &:first-child {
          text-align: left;
        }
      }

      td {
        padding: var(--uiSpace8) var(--uiSpace12);
        color: var(--uiTextPrimary);
        text-align: right;
        white-space: nowrap;

        &:first-child {
          text-align: left;
          border-top-left-radius: var(--uiRadiusSm);
          border-bottom-left-radius: var(--uiRadiusSm);
        }

        &:last-child {
          border-top-right-radius: var(--uiRadiusSm);
          border-bottom-right-radius: var(--uiRadiusSm);
        }
      }

      .matchedTierRow td {
        background: var(--uiSuccessTint);
      }
    }

    .tierNameCell {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);

      .tierPill {
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiInfoTint);
        color: var(--uiInfoText);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
      }

      .tierHitBadge {
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiSuccessText);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
      }
    }

    .conditionBlock {
      padding-top: var(--uiSpace12);
      border-top: 1px solid var(--uiBorderSubtle);

      .conditionRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        padding: var(--uiSpace8) var(--uiSpace12);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);

        .conditionTag {
          flex-shrink: 0;
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusSm);
          background: var(--uiWarningTint);
          color: var(--uiWarningText);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 600;
        }
      }
    }
  }

  .usageDetailFooter {
    padding: var(--uiSpace12) var(--uiSpace20) var(--uiSpace20);
    border-top: 1px solid var(--uiBorderSubtle);

    button {
      width: 100%;
      min-height: 40px;
    }
  }
}

@media (max-width: 640px) {
  .usageDetailSurface {
    max-width: 100%;
    padding-top: var(--uiSpace12);

    .metaGrid,
    .kvCardList .kvRow,
    .inlineHighlightRow {
      grid-template-columns: 80px minmax(0, 1fr);
      gap: var(--uiSpace6) var(--uiSpace12);
    }
  }
}
</style>

<template>
  <section v-show="showCard" class="panelCard siteRebateCard" :aria-labelledby="headingId">
    <template v-if="isSiteTenant">
      <header class="rebateHeader">
        <div class="rebateIntro">
          <span class="rebateKicker">DeepSeek 限时返利</span>
          <h2 :id="headingId" ref="headingEl" tabindex="-1">DeepSeek 限时返利 · Coda 账号关联</h2>
          <p class="mutedText">关联 Coda 账号后，经 Coda 应用或网关调用指定分组的 DeepSeek 模型，站点消费按比例返还 Coda 积分。</p>
        </div>
        <div class="rebateRate" aria-label="返利比例">
          <strong>{{ rebatePercentText }}</strong>
          <span>返利</span>
        </div>
      </header>

      <dl class="rebateFacts">
        <div>
          <dt>指定 DeepSeek 分组</dt>
          <dd class="codeBadge">{{ fixedGroupId || "未配置" }}</dd>
        </div>
        <div>
          <dt>活动周期</dt>
          <dd>{{ campaignWindowText }}</dd>
        </div>
        <div>
          <dt>当前状态</dt>
          <dd>
            <span :class="['promoBadge', { activePromoBadge: promoBadgeActive }]">{{ promoStateLabel }}</span>
          </dd>
        </div>
      </dl>

      <p class="rebateNote">
        仅统计经 Coda 应用 / 网关内调用「{{ fixedGroupId || "指定分组" }}」的 DeepSeek 模型，直接在站点网页调用不计入。返利按笔自动入账，不设上限。
      </p>

      <div v-if="!linkedCoda" class="linkActions">
        <div class="actionCopy">
          <strong>还没有关联 Coda 账号</strong>
          <p class="mutedText">创建新账号或关联已有账号后，返利自动累计到 Coda 积分账户，当前站点登录状态保持不变。</p>
        </div>
        <div class="buttonRow">
          <button type="button" class="primaryButton" :disabled="!createAvailable" :title="createUnavailableHint || undefined" @click="openDialog('create')">
            一键创建 Coda 账号领返利
          </button>
          <button type="button" :disabled="!bindAvailable" :title="activeCaptcha ? undefined : '当前未配置人机验证，暂时无法关联'" @click="openDialog('bind')">
            关联已有 Coda 账号
          </button>
        </div>
        <p v-if="!activeCaptcha" class="mutedText">当前站点未启用人机验证，暂时无法创建或关联 Coda 账号，请联系管理员。</p>
      </div>

      <div v-else class="linkedCoda">
        <div class="linkedIdentity">
          <span class="linkedMark" aria-hidden="true">{{ linkedInitial }}</span>
          <div>
            <strong>{{ linkedDisplayName }}</strong>
            <span class="mutedText">{{ linkedAccountLine }}</span>
            <span class="mutedText">关联于 {{ formatPromoDateTime(linkedCoda.linkedAt) }}</span>
          </div>
        </div>
        <div class="rebateSummary">
          <span class="mutedText">累计返利</span>
          <strong>{{ status.summary.totalRebatePoints }}</strong>
          <span class="mutedText">积分 · 共 {{ status.summary.creditedCount }} 笔</span>
        </div>
      </div>

      <div v-if="linkedCoda && recentRebates.length" class="recentRebates">
        <h3>最近返利</h3>
        <ul>
          <li v-for="item in recentRebates" :key="item.usageId">
            <div class="rebateRecordMain">
              <strong>{{ item.modelId }}</strong>
              <span class="mutedText">{{ tenantLabels[item.siteTenant] }} · @{{ item.siteUsername }} · {{ item.groupId }}</span>
            </div>
            <div class="rebateRecordAmount">
              <strong>+{{ item.rebatePoints }}</strong>
              <span class="mutedText">{{ formatPromoDateTime(item.createdAt) }}</span>
            </div>
          </li>
        </ul>
      </div>
      <p v-else-if="linkedCoda" class="mutedText">关联后产生的返利会显示在这里。</p>
    </template>

    <template v-else>
      <header class="panelHeader">
        <div>
          <h2 :id="headingId">DeepSeek 限时活动</h2>
          <p class="mutedText">站点账号关联后，指定分组的 DeepSeek 消费会按笔返还到你的 Coda 积分账户。</p>
        </div>
        <span :class="['promoBadge', { activePromoBadge: promoBadgeActive }]">{{ promoStateLabel }}</span>
      </header>

      <div v-if="promo.activeNow && promo.codaEnabled" class="codaPromoRow">
        <div>
          <span class="mutedText">Coda 账号折扣</span>
          <strong>调用 {{ codaModelText }} 享{{ discountText }}</strong>
        </div>
        <span class="mutedText">{{ campaignWindowText }}</span>
      </div>

      <div v-if="linkedSites.length" class="linkedSiteList">
        <h3>已关联站点账号</h3>
        <ul>
          <li v-for="link in linkedSites" :key="link.siteTenant">
            <span class="mutedText">{{ tenantLabels[link.siteTenant] }}</span>
            <strong class="codeBadge">@{{ link.siteUsername }}</strong>
            <span class="mutedText">{{ formatPromoDateTime(link.linkedAt) }}</span>
          </li>
        </ul>
        <p class="mutedText">累计返利 <strong>{{ status.summary.totalRebatePoints }}</strong> 积分 · 共 {{ status.summary.creditedCount }} 笔</p>
      </div>
    </template>

    <siteRebateLinkDialog
      v-if="dialogOpen && activeCaptcha"
      :initialMode="dialogMode"
      :linkToken="linkToken"
      :siteUsername="status.siteUsername ?? ''"
      :captcha="activeCaptcha"
      :suggestedUsername="status.suggestedUsername ?? ''"
      :registrationEnabled="status.registrationEnabled"
      :siteLabel="tenantLabels[tenant]"
      @close="closeDialog"
      @linked="handleLinked"
    />

    <div v-if="successMessage" class="successBanner" aria-live="polite">
      <span>{{ successMessage }}</span>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import { tenantLabels } from "@coda/identity/types";
import type { TenantId } from "@coda/identity/types";
import type { SiteRebateAccountStatus } from "./api";
import { formatBpsDiscount, formatBpsPercent, formatPromoDateTime } from "./siteRebateFormat";
import siteRebateLinkDialog from "./siteRebateLinkDialog.vue";
import { useAutoClear } from "./dialogFocus";
import { resolveActiveCaptcha } from "./turnstile";

const props = defineProps<{
  tenant: TenantId;
  status: SiteRebateAccountStatus;
}>();

const emit = defineEmits<{
  updated: [status: SiteRebateAccountStatus];
}>();

type LinkMode = "create" | "bind";

const isSiteTenant = computed(() => props.tenant === "siteA" || props.tenant === "siteB");
const siteTenant = computed<"siteA" | "siteB">(() => (props.tenant === "siteB" ? "siteB" : "siteA"));
const promo = computed(() => props.status.promo);
const linkedCoda = computed(() => props.status.linkedCoda ?? null);
const linkedSites = computed(() => props.status.linkedSites ?? []);
const recentRebates = computed(() => props.status.recentRebates ?? []);
const headingId = computed(() => (isSiteTenant.value ? "siteRebateHeading" : "codaPromoHeading"));
const showCard = computed(() =>
  isSiteTenant.value || promo.value.activeNow || linkedSites.value.length > 0,
);
const fixedGroupId = computed(() =>
  siteTenant.value === "siteA" ? promo.value.siteAGroupId : promo.value.siteBGroupId,
);
const rebatePercentText = computed(() => formatBpsPercent(promo.value.rebateBps));
const campaignWindowText = computed(() => {
  const start = Date.parse(promo.value.startsAt);
  const end = Date.parse(promo.value.endsAt);
  if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) return "未配置";
  return `${formatPromoDateTime(promo.value.startsAt)} 至 ${formatPromoDateTime(promo.value.endsAt)}`;
});
const siteRebateEnabled = computed(() =>
  siteTenant.value === "siteA" ? promo.value.siteAEnabled : promo.value.siteBEnabled,
);
const promoBadgeActive = computed(() =>
  isSiteTenant.value ? promo.value.activeNow && siteRebateEnabled.value : promo.value.activeNow,
);
const promoStateLabel = computed(() => {
  if (!promo.value.enabled) return "活动已关闭";
  if (isSiteTenant.value && !siteRebateEnabled.value) return "本站点返利未开启";
  return promo.value.activeNow ? "返利进行中" : "当前不在活动时间";
});
const codaModelText = computed(() =>
  promo.value.codaModelIds.length ? promo.value.codaModelIds.join("、") : "指定 DeepSeek 模型",
);
const discountText = computed(() => formatBpsDiscount(promo.value.codaDiscountBps));
const linkedInitial = computed(() =>
  (linkedCoda.value?.displayName || linkedCoda.value?.username || "C").slice(0, 1).toUpperCase(),
);
const linkedDisplayName = computed(() => linkedCoda.value?.displayName || linkedCoda.value?.username || "");
const linkedAccountLine = computed(() => {
  if (!linkedCoda.value) return "";
  return [linkedCoda.value.email, `@${linkedCoda.value.username}`].filter(Boolean).join(" · ");
});
const activeCaptcha = computed(() => resolveActiveCaptcha(props.status));
const linkToken = computed(() => props.status.linkToken ?? "");
const bindAvailable = computed(() => Boolean(activeCaptcha.value) && Boolean(linkToken.value));
const createAvailable = computed(() => bindAvailable.value && props.status.registrationEnabled !== false);
const createUnavailableHint = computed(() => {
  if (props.status.registrationEnabled === false) return "公开注册暂未开放，请关联已有 Coda 账号。";
  if (!activeCaptcha.value) return "当前未配置人机验证，暂时无法创建账号。";
  return "";
});

const dialogOpen = ref(false);
const dialogMode = ref<LinkMode>("create");
const headingEl = ref<HTMLElement | null>(null);
const lastTrigger = ref<HTMLElement | null>(null);
const successMessage = ref("");
useAutoClear(successMessage, "");

function openDialog(next: LinkMode) {
  if (!bindAvailable.value) return;
  dialogMode.value = next === "create" && !createAvailable.value ? "bind" : next;
  lastTrigger.value = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  successMessage.value = "";
  dialogOpen.value = true;
}

async function closeDialog() {
  dialogOpen.value = false;
  await nextTick();
  if (lastTrigger.value?.isConnected) lastTrigger.value.focus();
  else headingEl.value?.focus();
}

function handleLinked(status: SiteRebateAccountStatus) {
  emit("updated", status);
  dialogOpen.value = false;
  successMessage.value = "关联成功：当前站点登录状态保持不变，之后的返利会自动入账到该 Coda 账号。";
  void nextTick(() => headingEl.value?.focus());
}
</script>

<style lang="scss" scoped>
.siteRebateCard {
  gap: var(--uiSpace16);
}

.rebateHeader {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--uiSpace20);
}

.rebateIntro {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;

  h2 {
    font-size: var(--uiFontHeading);
    line-height: var(--uiLineHeading);
    letter-spacing: -0.01em;
  }
}

.rebateKicker {
  color: var(--uiBrandText);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  letter-spacing: 0.08em;
  line-height: var(--uiLineLabel);
}

.rebateRate {
  flex: 0 0 auto;
  min-width: 96px;
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace2);

  strong {
    font-size: var(--uiFontDisplay);
    font-weight: 600;
    line-height: var(--uiLineDisplay);
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }

  span {
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

.rebateFacts {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: var(--uiSpace12);
  margin: 0;

  > div {
    min-width: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--uiSpace6);
  }

  dt {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  dd {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
  }
}

.promoBadge {
  display: inline-flex;
  align-items: center;
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
  white-space: nowrap;
}

.activePromoBadge {
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
}

.rebateNote {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.linkActions {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding-top: var(--uiSpace16);
  border-top: 1px solid var(--uiBorderSubtle);
}

.actionCopy {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }
}

.linkedCoda {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace16);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.linkedIdentity {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  min-width: 0;

  > div {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
  }

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
    overflow-wrap: anywhere;
  }
}

.linkedMark {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font-size: var(--uiFontTitle);
  font-weight: 600;
}

.rebateSummary {
  display: flex;
  align-items: baseline;
  gap: var(--uiSpace6);
  font-variant-numeric: tabular-nums;

  strong {
    color: var(--uiBrandText);
    font-size: var(--uiFontHeading);
    font-weight: 600;
    line-height: var(--uiLineHeading);
  }
}

.recentRebates {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  h3 {
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }

  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12) var(--uiSpace4);
  }

  li + li {
    border-top: 1px solid var(--uiBorderSubtle);
  }
}

.rebateRecordMain,
.rebateRecordAmount {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
    line-height: var(--uiLineBodySm);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
}

.rebateRecordAmount {
  align-items: flex-end;
  flex: 0 0 auto;

  strong {
    color: var(--uiSuccessText);
  }
}

.codaPromoRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBrandTint);

  > div {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
  }

  strong {
    color: var(--uiBrandText);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
    overflow-wrap: anywhere;
  }
}

.linkedSiteList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  h3 {
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex-wrap: wrap;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
  }
}

@media (max-width: 640px) {
  .rebateHeader {
    flex-direction: column;
  }

  .rebateRate {
    width: 100%;
    flex-direction: row;
    justify-content: space-between;
    padding: var(--uiSpace12) var(--uiSpace16);
  }

  .linkedCoda {
    align-items: flex-start;
  }

  .linkedIdentity {
    width: 100%;
  }

  .linkedSiteList li {
    flex-direction: column;
    align-items: flex-start;
  }
}
</style>

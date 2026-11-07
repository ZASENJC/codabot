<template>
  <section v-show="visible" class="panelCard" aria-labelledby="walletHeading">
    <header class="panelHeader">
      <div>
        <h2 id="walletHeading">积分钱包与在线充值</h2>
        <p class="mutedText">当前可用积分：<strong>{{ wallet?.balance ?? "—" }}</strong></p>
      </div>
      <div class="buttonRow">
        <button type="button" class="ghostButton" :disabled="loading || creatingOrder" :aria-busy="loading" @click="refreshAll">
          刷新状态
        </button>
      </div>
    </header>

    <div v-if="errorMessage" class="errorBanner" role="alert">
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
        <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span>{{ errorMessage }}</span>
    </div>

    <div v-if="focusedOrder" :class="focusedOrder.state === 'paid' ? 'successBanner' : 'infoBanner'" aria-live="polite">
      <div>
        <strong>订单 {{ focusedOrder.id }}</strong> · 状态：{{ formatOrderState(focusedOrder.state) }} · 金额：¥{{ formatYuan(focusedOrder.amountCents) }} · 积分：{{ focusedOrder.points }} · {{ focusedOrder.expiryDays ? `有效期 ${focusedOrder.expiryDays} 天` : "长期有效" }}
      </div>
    </div>

    <form @submit.prevent="handleCreateOrder">
      <fieldset :disabled="creatingOrder">
        <div class="fieldGroup">
          <span>选择充值套餐</span>
          <div class="packageGrid" role="radiogroup" aria-label="充值套餐">
            <button
              v-for="pkg in packages"
              :key="pkg.id"
              type="button"
              class="packageCard"
              :class="{ activePackageCard: selectedPackageId === pkg.id }"
              role="radio"
              :aria-checked="selectedPackageId === pkg.id"
              @click="selectPackage(pkg.id)"
            >
              <span class="packageTitle">{{ pkg.name }}</span>
              <span class="packagePrice">¥{{ formatYuan(pkg.amountCents) }}</span>
              <span class="mutedText">
                到账 {{ pkg.totalPoints }} 积分
                <template v-if="pkg.bonusPoints !== '0'">（含赠送 {{ pkg.bonusPoints }}）</template>
              </span>
              <span class="mutedText">{{ pkg.expiryDays ? `有效期 ${pkg.expiryDays} 天（自到账起算）` : "长期有效" }}</span>
            </button>
          </div>
        </div>

        <div class="inlineRow">
          <div class="fieldGroup">
            <span>支付方式</span>
            <div class="segmentedBar" role="radiogroup" aria-label="支付方式">
              <button
                type="button"
                :class="{ activeSegment: selectedPayType === 'alipay' }"
                role="radio"
                :aria-checked="selectedPayType === 'alipay'"
                @click="selectPayType('alipay')"
              >
                支付宝 (Alipay)
              </button>
              <button
                type="button"
                :class="{ activeSegment: selectedPayType === 'wxpay' }"
                role="radio"
                :aria-checked="selectedPayType === 'wxpay'"
                @click="selectPayType('wxpay')"
              >
                微信支付 (WeChat)
              </button>
            </div>
          </div>
        </div>

        <div class="buttonRow">
          <button
            type="submit"
            class="primaryButton"
            :disabled="creatingOrder || !selectedPackageId"
            :aria-busy="creatingOrder"
          >
            <span>{{ creatingOrder ? "正在创建订单..." : "创建充值订单" }}</span>
          </button>
          <a
            v-if="activeCheckoutUrl"
            class="actionLink"
            :href="activeCheckoutUrl"
            target="_blank"
            rel="noopener noreferrer"
          >
            前往收银台完成支付
          </a>
        </div>
      </fieldset>
    </form>

    <div v-if="orders.length || wallet?.ledger.length" class="walletSplit">
      <div v-if="orders.length" class="subSection">
        <h3>最近充值订单</h3>
        <ul class="recordList">
          <li
            v-for="item in orders"
            :key="item.id"
            class="recordRow interactiveRecordRow"
            tabindex="0"
            @click="!loading ? inspectOrder(item.id) : undefined"
            @keydown.enter.self="!loading ? inspectOrder(item.id) : undefined"
          >
            <div>
              <span class="codeBadge">{{ item.id }}</span>
              <span class="mutedText"> · {{ item.payType === "alipay" ? "支付宝" : "微信支付" }} · ¥{{ formatYuan(item.amountCents) }} · +{{ item.points }} 积分 · {{ item.expiryDays ? `有效期 ${item.expiryDays} 天` : "长期有效" }}</span>
            </div>
            <div class="buttonRow">
              <span class="codeBadge">{{ formatOrderState(item.state) }}</span>
              <button type="button" class="ghostButton" :disabled="loading" @click.stop="inspectOrder(item.id)">
                核对状态
              </button>
            </div>
          </li>
        </ul>
      </div>

      <div v-if="wallet?.ledger.length" class="subSection">
        <h3>积分流水明细</h3>
        <ul class="recordList">
          <li v-for="entry in wallet?.ledger ?? []" :key="entry.id" class="recordRow">
            <div>
              <strong>{{ entry.note || entry.type }}</strong>
              <span class="mutedText"> · {{ formatTime(entry.createdAt) }}</span>
            </div>
            <div class="codeBadge">
              {{ Number(entry.delta) >= 0 ? `+${entry.delta}` : entry.delta }}（余额 {{ entry.balanceAfter }}）
            </div>
          </li>
        </ul>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { payApi } from "./payApi";
import type { RechargePackageItem, SsoOrderItem, WalletOverview } from "./payApi";

const props = defineProps<{ visible: boolean }>();

const emit = defineEmits<{
  walletUpdated: [];
  busyChange: [busy: boolean];
}>();

const loading = ref(false);
const creatingOrder = ref(false);
const errorMessage = ref("");
const wallet = ref<WalletOverview | null>(null);
const packages = ref<RechargePackageItem[]>([]);
const orders = ref<SsoOrderItem[]>([]);
const focusedOrder = ref<SsoOrderItem | null>(null);
const selectedPackageId = ref("");
const selectedPayType = ref<"alipay" | "wxpay">("alipay");
const currentAttemptRequestId = ref<string | null>(null);
const activeAttemptOrder = ref<SsoOrderItem | null>(null);
const activeAttemptCheckoutUrl = ref("");
const nowMs = ref(Date.now());
let expiryTimer: ReturnType<typeof setInterval> | null = null;

function isOrderActivePending(order: SsoOrderItem | null, currentTimeMs = nowMs.value): boolean {
  if (!order || order.state !== "pending") return false;
  const expiresAtMs = Date.parse(order.expiresAt);
  return Number.isFinite(expiresAtMs) && expiresAtMs > currentTimeMs;
}

const activeCheckoutUrl = computed(() => {
  if (!activeAttemptCheckoutUrl.value) return "";
  return isOrderActivePending(activeAttemptOrder.value, nowMs.value) ? activeAttemptCheckoutUrl.value : "";
});

function resetCreationAttempt() {
  currentAttemptRequestId.value = null;
  activeAttemptOrder.value = null;
  activeAttemptCheckoutUrl.value = "";
}

function syncActiveAttemptOrder(order: SsoOrderItem) {
  if (!activeAttemptOrder.value || activeAttemptOrder.value.id !== order.id) return;
  activeAttemptOrder.value = order;
  if (!isOrderActivePending(order, Date.now())) {
    resetCreationAttempt();
  }
}

function formatYuan(amountCents: string): string {
  try {
    const cents = BigInt(amountCents);
    const whole = cents / 100n;
    const frac = cents % 100n;
    return `${whole.toString()}.${frac.toString().padStart(2, "0")}`;
  } catch {
    return "—";
  }
}

function formatOrderState(state: SsoOrderItem["state"]): string {
  switch (state) {
    case "paid":
      return "已入账";
    case "pending":
      return "待支付 / 对账中";
    case "expired":
      return "已过期";
    case "disputed":
      return "异常待核查";
  }
}

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}

function selectPackage(id: string) {
  if (selectedPackageId.value !== id) {
    selectedPackageId.value = id;
    resetCreationAttempt();
  }
}

function selectPayType(payType: "alipay" | "wxpay") {
  if (selectedPayType.value !== payType) {
    selectedPayType.value = payType;
    resetCreationAttempt();
  }
}

async function refreshAll() {
  loading.value = true;
  errorMessage.value = "";
  try {
    const [walletData, pkgList, orderList] = await Promise.all([
      payApi.wallet(),
      payApi.listPackages(),
      payApi.listOrders(),
    ]);
    wallet.value = walletData;
    packages.value = pkgList;
    orders.value = orderList;
    if (!selectedPackageId.value && pkgList[0]) {
      selectedPackageId.value = pkgList[0].id;
    }
    const focusedId = focusedOrder.value?.id ?? null;
    const activeId = activeAttemptOrder.value?.id ?? null;
    if (focusedId) {
      const refreshedFocused = await payApi.getOrder(focusedId);
      focusedOrder.value = refreshedFocused;
      syncActiveAttemptOrder(refreshedFocused);
    }
    if (activeId && activeId !== focusedId && activeAttemptOrder.value?.id === activeId) {
      const refreshedActive = await payApi.getOrder(activeId);
      syncActiveAttemptOrder(refreshedActive);
    }
    emit("walletUpdated");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "加载钱包数据失败";
  } finally {
    loading.value = false;
  }
}

async function inspectOrder(orderId: string) {
  if (!/^[0-9a-f]{32}$/.test(orderId)) return;
  loading.value = true;
  errorMessage.value = "";
  try {
    const [order, walletData, orderList] = await Promise.all([
      payApi.getOrder(orderId),
      payApi.wallet(),
      payApi.listOrders(),
    ]);
    focusedOrder.value = order;
    wallet.value = walletData;
    orders.value = orderList;
    const activeId = activeAttemptOrder.value?.id ?? null;
    if (activeId === order.id) {
      syncActiveAttemptOrder(order);
    } else if (activeId) {
      const matchedInList = orderList.find(item => item.id === activeId);
      if (matchedInList) {
        syncActiveAttemptOrder(matchedInList);
      }
    }
    emit("walletUpdated");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "查询订单状态失败";
  } finally {
    loading.value = false;
  }
}

async function handleCreateOrder() {
  if (creatingOrder.value || !selectedPackageId.value) return;
  creatingOrder.value = true;
  emit("busyChange", true);
  errorMessage.value = "";
  nowMs.value = Date.now();
  if (activeAttemptOrder.value && !isOrderActivePending(activeAttemptOrder.value, nowMs.value)) {
    resetCreationAttempt();
  }
  const requestId = currentAttemptRequestId.value ?? crypto.randomUUID();
  currentAttemptRequestId.value = requestId;
  try {
    const result = await payApi.createOrder({
      packageId: selectedPackageId.value,
      payType: selectedPayType.value,
      requestId,
    });
    const checkout = new URL(result.checkoutUrl);
    if (checkout.protocol !== "https:" || checkout.username || checkout.password) throw new Error("支付地址无效");
    focusedOrder.value = result.order;
    nowMs.value = Date.now();
    if (isOrderActivePending(result.order, nowMs.value)) {
      activeAttemptOrder.value = result.order;
      activeAttemptCheckoutUrl.value = checkout.toString();
    } else {
      resetCreationAttempt();
    }
    orders.value = await payApi.listOrders();
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "创建充值订单失败";
  } finally {
    creatingOrder.value = false;
    emit("busyChange", false);
  }
}

watch(() => props.visible, async visible => {
  if (!visible) return;
  const params = new URLSearchParams(window.location.search);
  const returnOrderId = (params.get("order") ?? "").trim().toLowerCase();
  await refreshAll();
  if (/^[0-9a-f]{32}$/.test(returnOrderId)) await inspectOrder(returnOrderId);
}, { immediate: true });

onMounted(() => {
  expiryTimer = setInterval(() => {
    nowMs.value = Date.now();
    if (activeAttemptOrder.value && !isOrderActivePending(activeAttemptOrder.value, nowMs.value)) {
      resetCreationAttempt();
    }
  }, 1000);
});

onUnmounted(() => {
  if (expiryTimer) {
    clearInterval(expiryTimer);
    expiryTimer = null;
  }
});
</script>

<style lang="scss" scoped>
.packageGrid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
  gap: var(--uiSpace12);
}

.packageCard {
  min-height: 156px;
  padding: var(--uiSpace20);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace6);
  text-align: left;
}

.packageCard:hover:not(:disabled) {
  background: var(--uiFillDefault);
}

.activePackageCard,
.activePackageCard:hover:not(:disabled),
.activePackageCard:focus-visible:not(:disabled) {
  background: var(--uiBrandTintStrong);
  box-shadow: var(--uiShadowNode);
}

.activePackageCard .packageTitle {
  color: var(--uiBrandText);
}

.packageTitle {
  color: var(--uiTextPrimary);
  font-weight: 600;
}

.packagePrice {
  margin-bottom: var(--uiSpace4);
  color: var(--uiBrandText);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  font-variant-numeric: tabular-nums;
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.inlineRow > .fieldGroup {
  flex: 1;
  max-width: 460px;
}

.subSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding-top: var(--uiSpace20);
  border-top: 1px solid var(--uiBorderSubtle);
}

.walletSplit {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  align-items: start;
  gap: var(--uiSpace24);
  padding-top: var(--uiSpace20);
  border-top: 1px solid var(--uiBorderSubtle);
}

.walletSplit > .subSection {
  padding-top: 0;
  border-top: 0;
}

.walletSplit > .subSection:only-child {
  grid-column: 1 / -1;
}

.walletSplit .recordRow {
  grid-template-columns: minmax(0, 1fr);
  gap: var(--uiSpace8);
}

.walletSplit .recordRow .buttonRow {
  justify-content: flex-start;
}

@media (max-width: 900px) {
  .walletSplit {
    grid-template-columns: minmax(0, 1fr);
  }
}

.recordList {
  display: flex;
  flex-direction: column;
}

.recordRow {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--uiSpace16);
  padding: var(--uiSpace16) 0;
  border-bottom: 1px solid var(--uiBorderSubtle);
}

.recordRow:last-child {
  border-bottom: 0;
}

.interactiveRecordRow {
  cursor: pointer;
  border-radius: var(--uiRadiusMd);
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);
}

.interactiveRecordRow:hover {
  background: var(--uiFillSubtle);
}

.interactiveRecordRow:focus-visible {
  outline: none;
  background: var(--uiBrandTintStrong);
}

.recordRow > div:first-child {
  min-width: 0;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace6);
}

.recordRow .codeBadge {
  max-width: 100%;
  padding: var(--uiSpace2) var(--uiSpace6);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.recordRow .buttonRow {
  flex-wrap: nowrap;
}

@media (max-width: 640px) {
  .packageGrid {
    grid-template-columns: minmax(0, 1fr);
  }

  .packageCard {
    min-height: 0;
  }

  .recordRow {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--uiSpace12);
  }

  .recordRow .buttonRow {
    justify-content: flex-start;
    flex-wrap: wrap;
  }
}
</style>

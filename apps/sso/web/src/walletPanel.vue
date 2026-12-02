<template>
  <section v-show="visible" class="walletPanel" aria-label="积分充值">
    <header class="walletHero">
      <div class="balanceBlock">
        <span class="balanceLabel">可用积分</span>
        <strong class="balanceValue">{{ wallet?.balance ?? "—" }}</strong>
        <span class="mutedText">{{ options ? `1 元 = ${options.pointsPerYuan} 积分 · ${expiryText(options.expiryDays)}` : "正在读取充值规则…" }}</span>
      </div>
      <button type="button" class="ghostButton" :disabled="loading || creatingOrder" :aria-busy="loading" @click="refreshAll">
        <svg class="buttonIcon" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 11a8.1 8.1 0 0 0 -15.5 -2m-.5 -4v4h4" /><path d="M4 13a8.1 8.1 0 0 0 15.5 2m.5 4v-4h-4" /></svg>
        <span>刷新</span>
      </button>
    </header>

    <div v-if="errorMessage" class="errorBanner" role="alert">
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
        <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span>{{ errorMessage }}</span>
    </div>

    <div v-if="focusedOrder" :class="focusedOrder.state === 'paid' ? 'successBanner' : 'infoBanner'" aria-live="polite">
      <span>订单 {{ focusedOrder.id.slice(0, 8) }}… {{ formatOrderState(focusedOrder.state) }} · ¥{{ formatYuan(focusedOrder.amountCents) }} · {{ focusedOrder.points }} 积分</span>
    </div>

    <form class="rechargeCard" @submit.prevent="handleCreateOrder">
      <fieldset :disabled="creatingOrder">
        <section class="rechargeStep" aria-labelledby="amountHeading">
          <h2 id="amountHeading"><span class="stepIndex">1</span>选择金额</h2>
          <div v-if="amountChoices.length" class="amountGrid" role="radiogroup" aria-labelledby="amountHeading">
            <button
              v-for="choice in amountChoices"
              :key="choice.key"
              type="button"
              class="amountCard"
              :class="{ activeAmount: selectedKey === choice.key }"
              role="radio"
              :aria-checked="selectedKey === choice.key"
              @click="selectAmount(choice.key)"
            >
              <span class="amountName">{{ choice.name }}</span>
              <span class="amountPrice"><small>¥</small>{{ choice.priceText }}</span>
              <span class="amountPoints">{{ choice.pointsText }} 积分</span>
              <span v-if="choice.bonusText" class="amountBonus">{{ choice.bonusText }}</span>
            </button>
            <button
              v-if="options?.customEnabled"
              type="button"
              class="amountCard customCard"
              :class="{ activeAmount: selectedKey === 'custom' }"
              role="radio"
              :aria-checked="selectedKey === 'custom'"
              @click="selectAmount('custom')"
            >
              <span class="amountName">自定义</span>
              <span class="amountPrice customHint">{{ options.customMinYuan }}–{{ options.customMaxYuan }} 元</span>
            </button>
          </div>
          <p v-else-if="!loading" class="mutedText">暂未开放充值金额，请联系管理员。</p>
          <label v-if="selectedKey === 'custom' && options" class="customField">
            <span>充值金额（元）</span>
            <input
              ref="customInputRef"
              v-model.trim="customYuanText"
              inputmode="numeric"
              autocomplete="off"
              :placeholder="`${options.customMinYuan}–${options.customMaxYuan} 的整数`"
              :aria-invalid="customError ? 'true' : undefined"
              :aria-describedby="customError ? 'customAmountError' : 'customAmountHint'"
              @input="resetCreationAttempt"
            />
            <span v-if="customError" id="customAmountError" class="fieldError">{{ customError }}</span>
            <span v-else id="customAmountHint" class="mutedText">{{ customYuan ? `到账 ${customPointsText} 积分` : "按整数元输入" }}</span>
          </label>
        </section>

        <section class="rechargeStep" aria-labelledby="methodHeading">
          <h2 id="methodHeading"><span class="stepIndex">2</span>支付方式</h2>
          <div v-if="methods.length" class="methodGrid" role="radiogroup" aria-labelledby="methodHeading">
            <button
              v-for="method in methods"
              :key="method.payType"
              type="button"
              class="methodCard"
              :class="[`${method.payType}Method`, { activeMethod: selectedPayType === method.payType }]"
              role="radio"
              :aria-checked="selectedPayType === method.payType"
              @click="selectPayType(method.payType)"
            >
              <svg class="methodIcon" viewBox="0 0 24 24" aria-hidden="true">
                <template v-if="method.payType === 'alipay'">
                  <path d="M19 3h-14a2 2 0 0 0 -2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2 -2v-14a2 2 0 0 0 -2 -2" /><path d="M7 7h10" /><path d="M12 3v7" /><path d="M21 17.314c-2.971 -1.923 -15 -8.779 -15 -1.864c0 1.716 1.52 2.55 2.985 2.55c3.512 0 6.814 -5.425 6.814 -8h-6.604" />
                </template>
                <template v-else-if="method.payType === 'wxpay'">
                  <path d="M16.5 10c3.038 0 5.5 2.015 5.5 4.5c0 1.397 -.778 2.645 -2 3.47l0 2.03l-1.964 -1.178a6.649 6.649 0 0 1 -1.536 .178c-3.038 0 -5.5 -2.015 -5.5 -4.5s2.462 -4.5 5.5 -4.5" /><path d="M11.197 15.698c-.69 .196 -1.43 .302 -2.197 .302a8.008 8.008 0 0 1 -2.612 -.432l-2.388 1.432v-2.801c-1.237 -1.082 -2 -2.564 -2 -4.199c0 -3.314 3.134 -6 7 -6c3.782 0 6.863 2.57 7 5.785l0 .233" /><path d="M10 8h.01" /><path d="M7 8h.01" /><path d="M15 14h.01" /><path d="M18 14h.01" />
                </template>
                <template v-else>
                  <path d="M3 8a3 3 0 0 1 3 -3h12a3 3 0 0 1 3 3v8a3 3 0 0 1 -3 3h-12a3 3 0 0 1 -3 -3l0 -8" /><path d="M3 10l18 0" /><path d="M7 15l.01 0" /><path d="M11 15l2 0" />
                </template>
              </svg>
              <span class="methodText">
                <strong>{{ payTypeLabels[method.payType] }}</strong>
                <span>{{ methodHint(method) }}</span>
              </span>
            </button>
          </div>
          <p v-else-if="!loading" class="mutedText">在线支付暂未开放，请联系管理员。</p>
        </section>

        <footer class="rechargeFooter">
          <div class="summaryText" aria-live="polite">
            <template v-if="selection">
              <span class="mutedText">应付</span>
              <strong>¥{{ selection.priceText }}</strong>
              <span class="mutedText">到账 {{ selection.pointsText }} 积分</span>
            </template>
            <span v-else class="mutedText">选择金额后显示应付金额</span>
          </div>
          <div class="buttonRow">
            <a v-if="activeCheckoutUrl && activeCheckoutKind === 'redirect'" class="actionLink" :href="activeCheckoutUrl" target="_blank" rel="noopener noreferrer">
              继续支付
            </a>
            <button v-else-if="activeCheckoutUrl && activeCheckoutKind === 'qrCode'" type="button" @click="openQrDialog">显示付款码</button>
            <button type="submit" class="primaryButton payButton" :disabled="creatingOrder || !canSubmit" :aria-busy="creatingOrder">
              {{ creatingOrder ? "正在创建订单…" : selectedMethod?.checkout === "qrCode" ? "生成付款码" : "去支付" }}
            </button>
          </div>
        </footer>
      </fieldset>
    </form>

    <section v-if="orders.length" class="ordersCard" aria-labelledby="ordersHeading">
      <h2 id="ordersHeading">最近订单</h2>
      <ul class="orderList">
        <li v-for="item in orders" :key="item.id">
          <button type="button" class="orderRow" :disabled="loading" @click="inspectOrder(item.id)">
            <span class="orderMain">
              <strong>¥{{ formatYuan(item.amountCents) }}</strong>
              <span class="mutedText">{{ payTypeLabels[item.payType] ?? item.payType }} · {{ formatTime(item.createdAt) }} · +{{ item.points }} 积分</span>
            </span>
            <span class="orderState" :class="`${item.state}Order`">{{ formatOrderState(item.state) }}</span>
          </button>
        </li>
      </ul>
    </section>

    <section v-if="wallet" class="ordersCard ledgerCard" aria-labelledby="ledgerHeading">
      <h2 id="ledgerHeading">最近积分流水</h2>
      <ul v-if="wallet.ledger.length" class="ledgerList">
        <li v-for="item in wallet.ledger" :key="item.id">
          <div class="ledgerMain">
            <strong>{{ ledgerLabel(item) }}</strong>
            <span v-if="item.note" class="mutedText">{{ item.note }}</span>
            <span class="mutedText">{{ formatLedgerTime(item.createdAt) }}</span>
          </div>
          <div class="ledgerValues">
            <strong :class="item.delta.startsWith('-') ? 'ledgerNegative' : 'ledgerPositive'">{{ formatDelta(item.delta) }}</strong>
            <span class="mutedText">余额 {{ item.balanceAfter }}</span>
          </div>
        </li>
      </ul>
      <p v-else class="mutedText">暂无积分流水。</p>
    </section>

    <div
      v-if="qrDialogOpen && activeCheckoutUrl"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="qrDialogTitle"
      @click.self="closeQrDialog"
      @keydown="handleQrKeydown"
    >
      <div ref="qrDialogRef" class="dialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <h3 id="qrDialogTitle">微信扫码支付</h3>
          <p class="dialogSubtitle">¥{{ activeAttemptOrder ? formatYuan(activeAttemptOrder.amountCents) : "" }} · {{ remainingText }}</p>
          <button type="button" class="iconCloseButton" aria-label="关闭付款码" @click="closeQrDialog">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>
        <figure class="qrFrame">
          <qrCode :value="activeCheckoutUrl" :size="200" />
          <figcaption>用微信扫一扫付款，付款后自动到账</figcaption>
        </figure>
        <div class="dialogActions">
          <button type="button" class="inkButton" :disabled="loading" :aria-busy="loading" @click="checkActiveOrder">我已支付</button>
          <button type="button" class="ghostButton" @click="closeQrDialog">稍后再付</button>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import qrCode from "@coda/node-shared/qrCode";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";
import { payApi } from "./payApi";
import type { PayMethodItem, PayType, RechargeOptions, RechargePackageItem, SsoOrderItem, WalletLedgerItem, WalletOverview } from "./payApi";

const props = defineProps<{ visible: boolean }>();

const emit = defineEmits<{
  walletUpdated: [];
  busyChange: [busy: boolean];
}>();

type AmountChoice = { key: string; name: string; priceText: string; pointsText: string; bonusText: string; packageId?: string; amountYuan?: number };

const payTypeLabels: Record<PayType, string> = { alipay: "支付宝", wxpay: "微信支付", stripe: "银行卡" };
const qrPollIntervalMs = 3000;

const loading = ref(false);
const creatingOrder = ref(false);
const errorMessage = ref("");
const wallet = ref<WalletOverview | null>(null);
const packages = ref<RechargePackageItem[]>([]);
const options = ref<RechargeOptions | null>(null);
const orders = ref<SsoOrderItem[]>([]);
const focusedOrder = ref<SsoOrderItem | null>(null);
useAutoClear(errorMessage, "");
useAutoClear(focusedOrder, null);
const selectedKey = ref("");
const customYuanText = ref("");
const selectedPayType = ref<PayType | "">("");
const currentAttemptRequestId = ref<string | null>(null);
const activeAttemptOrder = ref<SsoOrderItem | null>(null);
const activeAttemptCheckoutUrl = ref("");
const activeCheckoutKind = ref<"redirect" | "qrCode">("redirect");
const qrDialogOpen = ref(false);
const qrDialogRef = ref<HTMLElement>();
const customInputRef = ref<HTMLInputElement>();
const nowMs = ref(Date.now());
let tickTimer: ReturnType<typeof setInterval> | null = null;
let pollTimer: ReturnType<typeof setInterval> | null = null;
let lastQrTrigger: HTMLElement | null = null;

const methods = computed<PayMethodItem[]>(() => options.value?.methods ?? []);
const selectedMethod = computed(() => methods.value.find(item => item.payType === selectedPayType.value) ?? null);

function formatYuan(amountCents: string): string {
  try {
    const cents = BigInt(amountCents);
    const frac = cents % 100n;
    return frac === 0n ? (cents / 100n).toString() : `${cents / 100n}.${frac.toString().padStart(2, "0")}`;
  } catch {
    return "—";
  }
}

function formatPoints(value: bigint): string {
  return value.toLocaleString("zh-CN");
}

function expiryText(days: number | null): string {
  return days ? `积分 ${days} 天内有效` : "积分长期有效";
}

function formatTime(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString("zh-CN", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

const ledgerTypeLabels: Record<string, string> = {
  recharge: "账户充值",
  gift: "系统赠送",
  hold: "消费预扣",
  settle: "消费结算",
  release: "预扣释放",
  adjust: "人工调账",
  expire: "到期清理",
};

function ledgerLabel(item: WalletLedgerItem): string {
  if (item.referenceType === "siteRebate") return "活动返利";
  return ledgerTypeLabels[item.type] ?? item.type;
}

function formatDelta(delta: string): string {
  return delta.startsWith("-") ? delta : `+${delta}`;
}

function formatLedgerTime(timestamp: number): string {
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString("zh-CN", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

const amountChoices = computed<AmountChoice[]>(() => {
  const rate = BigInt(options.value?.pointsPerYuan ?? "1");
  const fromPackages = packages.value.map(pkg => ({
    key: `pkg:${pkg.id}`,
    name: pkg.name,
    priceText: formatYuan(pkg.amountCents),
    pointsText: formatPoints(BigInt(pkg.totalPoints)),
    bonusText: pkg.bonusPoints !== "0" ? `含赠送 ${formatPoints(BigInt(pkg.bonusPoints))}` : "",
    packageId: pkg.id,
  }));
  // 与套餐同价的快捷金额不重复显示，以套餐为准（套餐可能含赠送积分）。
  const packagePrices = new Set(packages.value.map(pkg => pkg.amountCents));
  const fromPresets = (options.value?.presetYuan ?? []).filter(yuan => !packagePrices.has(String(yuan * 100))).map(yuan => ({
    key: `yuan:${yuan}`,
    name: "",
    priceText: String(yuan),
    pointsText: formatPoints(BigInt(yuan) * rate),
    bonusText: "",
    amountYuan: yuan,
  }));
  return [...fromPackages, ...fromPresets];
});

const customYuan = computed(() => (/^[0-9]{1,8}$/.test(customYuanText.value) ? Number(customYuanText.value) : 0));
const customPointsText = computed(() => formatPoints(BigInt(customYuan.value) * BigInt(options.value?.pointsPerYuan ?? "1")));
const customError = computed(() => {
  if (selectedKey.value !== "custom" || !customYuanText.value || !options.value) return "";
  if (!customYuan.value) return "请输入整数元";
  if (customYuan.value < options.value.customMinYuan || customYuan.value > options.value.customMaxYuan) {
    return `金额需在 ${options.value.customMinYuan}–${options.value.customMaxYuan} 元之间`;
  }
  return "";
});

const selection = computed<AmountChoice | null>(() => {
  if (selectedKey.value === "custom") {
    if (!customYuan.value || customError.value) return null;
    return { key: "custom", name: "", priceText: String(customYuan.value), pointsText: customPointsText.value, bonusText: "", amountYuan: customYuan.value };
  }
  return amountChoices.value.find(item => item.key === selectedKey.value) ?? null;
});

const canSubmit = computed(() => Boolean(selection.value && selectedMethod.value));

function methodHint(method: PayMethodItem): string {
  if (method.payType === "stripe") return "Visa、Mastercard 等";
  if (method.checkout === "qrCode") return "微信扫码付款";
  return method.payType === "alipay" ? "跳转支付宝付款" : "跳转收银台付款";
}

function isOrderActivePending(order: SsoOrderItem | null, currentTimeMs = nowMs.value): boolean {
  if (!order || order.state !== "pending") return false;
  const expiresAtMs = Date.parse(order.expiresAt);
  return Number.isFinite(expiresAtMs) && expiresAtMs > currentTimeMs;
}

const activeCheckoutUrl = computed(() =>
  activeAttemptCheckoutUrl.value && isOrderActivePending(activeAttemptOrder.value, nowMs.value) ? activeAttemptCheckoutUrl.value : "",
);

const remainingText = computed(() => {
  const expiresAtMs = activeAttemptOrder.value ? Date.parse(activeAttemptOrder.value.expiresAt) : 0;
  const seconds = Math.max(0, Math.floor((expiresAtMs - nowMs.value) / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")} 后失效`;
});

function stopPolling() {
  if (pollTimer) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
}

function resetCreationAttempt() {
  currentAttemptRequestId.value = null;
  activeAttemptOrder.value = null;
  activeAttemptCheckoutUrl.value = "";
  qrDialogOpen.value = false;
  stopPolling();
}

function syncActiveAttemptOrder(order: SsoOrderItem) {
  if (!activeAttemptOrder.value || activeAttemptOrder.value.id !== order.id) return;
  activeAttemptOrder.value = order;
  if (order.state === "paid") {
    focusedOrder.value = order;
    emit("walletUpdated");
  }
  if (!isOrderActivePending(order, Date.now())) resetCreationAttempt();
}

function formatOrderState(state: SsoOrderItem["state"]): string {
  switch (state) {
    case "paid": return "已到账";
    case "pending": return "待支付";
    case "expired": return "已过期";
    case "disputed": return "待核查";
  }
}

async function selectAmount(key: string) {
  if (selectedKey.value === key) return;
  selectedKey.value = key;
  resetCreationAttempt();
  if (key === "custom") {
    await nextTick();
    customInputRef.value?.focus();
  }
}

function selectPayType(payType: PayType) {
  if (selectedPayType.value === payType) return;
  selectedPayType.value = payType;
  resetCreationAttempt();
}

async function refreshAll() {
  loading.value = true;
  errorMessage.value = "";
  try {
    const [walletData, pkgList, optionData, orderList] = await Promise.all([
      payApi.wallet(),
      payApi.listPackages(),
      payApi.options(),
      payApi.listOrders(),
    ]);
    wallet.value = walletData;
    packages.value = pkgList;
    options.value = optionData;
    orders.value = orderList;
    const keys = new Set([...amountChoices.value.map(item => item.key), ...(optionData.customEnabled ? ["custom"] : [])]);
    if (!keys.has(selectedKey.value)) selectedKey.value = amountChoices.value[0]?.key ?? (optionData.customEnabled ? "custom" : "");
    if (!optionData.methods.some(item => item.payType === selectedPayType.value)) selectedPayType.value = optionData.methods[0]?.payType ?? "";
    const activeId = activeAttemptOrder.value?.id;
    if (activeId) syncActiveAttemptOrder(orderList.find(item => item.id === activeId) ?? await payApi.getOrder(activeId));
    emit("walletUpdated");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "加载充值信息失败";
  } finally {
    loading.value = false;
  }
}

async function inspectOrder(orderId: string) {
  if (!/^[0-9a-f]{32}$/.test(orderId)) return;
  loading.value = true;
  errorMessage.value = "";
  try {
    const [order, walletData, orderList] = await Promise.all([payApi.getOrder(orderId), payApi.wallet(), payApi.listOrders()]);
    focusedOrder.value = order;
    wallet.value = walletData;
    orders.value = orderList;
    syncActiveAttemptOrder(order);
    emit("walletUpdated");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "查询订单状态失败";
  } finally {
    loading.value = false;
  }
}

// 付款码打开期间轮询订单状态，到账后自动关闭；只读接口，不改变订单。
async function pollActiveOrder() {
  const order = activeAttemptOrder.value;
  if (!order || !isOrderActivePending(order)) {
    stopPolling();
    return;
  }
  try {
    const latest = await payApi.getOrder(order.id);
    if (latest.state !== "pending") {
      syncActiveAttemptOrder(latest);
      wallet.value = await payApi.wallet();
      orders.value = await payApi.listOrders();
    }
  } catch {
    // 轮询失败不打断付款，下一轮再试；用户也可以点「我已支付」手动核对。
  }
}

async function checkActiveOrder() {
  const order = activeAttemptOrder.value;
  if (!order) return;
  await inspectOrder(order.id);
  if (activeAttemptOrder.value?.state === "pending") errorMessage.value = "还没有收到付款结果，完成支付后稍等片刻";
}

async function openQrDialog() {
  lastQrTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  qrDialogOpen.value = true;
  if (!pollTimer) pollTimer = setInterval(() => void pollActiveOrder(), qrPollIntervalMs);
  await nextTick();
  focusFirstAction(qrDialogRef.value);
}

async function closeQrDialog() {
  qrDialogOpen.value = false;
  stopPolling();
  await nextTick();
  lastQrTrigger?.focus();
}

function handleQrKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, qrDialogRef.value, () => void closeQrDialog());
}

async function handleCreateOrder() {
  const choice = selection.value;
  const method = selectedMethod.value;
  if (creatingOrder.value || !choice || !method) return;
  creatingOrder.value = true;
  emit("busyChange", true);
  errorMessage.value = "";
  nowMs.value = Date.now();
  if (activeAttemptOrder.value && !isOrderActivePending(activeAttemptOrder.value, nowMs.value)) resetCreationAttempt();
  const requestId = currentAttemptRequestId.value ?? crypto.randomUUID();
  currentAttemptRequestId.value = requestId;
  // 跳转类收银台在点击时先开空白页，下单后再导向收银台，避免异步返回后被浏览器拦截弹窗；空白页断开 opener。
  const payWindow = method.checkout === "redirect" ? window.open("", "_blank") : null;
  if (payWindow) payWindow.opener = null;
  try {
    const result = await payApi.createOrder({
      ...(choice.packageId ? { packageId: choice.packageId } : { amountYuan: choice.amountYuan }),
      payType: method.payType,
      requestId,
    });
    if (result.checkoutKind === "qrCode") {
      if (!/^weixin:\/\//.test(result.checkoutUrl)) throw new Error("付款码无效");
    } else {
      const checkout = new URL(result.checkoutUrl);
      if (checkout.protocol !== "https:" || checkout.username || checkout.password) throw new Error("支付地址无效");
    }
    nowMs.value = Date.now();
    if (!isOrderActivePending(result.order, nowMs.value)) {
      payWindow?.close();
      resetCreationAttempt();
      focusedOrder.value = result.order;
      orders.value = await payApi.listOrders();
      return;
    }
    activeAttemptOrder.value = result.order;
    activeAttemptCheckoutUrl.value = result.checkoutUrl;
    activeCheckoutKind.value = result.checkoutKind;
    if (result.checkoutKind === "qrCode") {
      payWindow?.close();
      await openQrDialog();
    } else {
      // 收银台在新标签页打开，当前页保留订单并在切回时核对；空白页被拦截时可点「继续支付」。
      if (payWindow && !payWindow.closed) payWindow.location.replace(result.checkoutUrl);
      focusedOrder.value = result.order;
    }
    orders.value = await payApi.listOrders();
  } catch (error) {
    payWindow?.close();
    errorMessage.value = error instanceof Error ? error.message : "创建充值订单失败";
  } finally {
    creatingOrder.value = false;
    emit("busyChange", false);
  }
}

watch(() => props.visible, async visible => {
  if (!visible) return;
  const returnOrderId = (new URLSearchParams(window.location.search).get("order") ?? "").trim().toLowerCase();
  await refreshAll();
  if (/^[0-9a-f]{32}$/.test(returnOrderId)) await inspectOrder(returnOrderId);
}, { immediate: true });

// 从收银台切回本页时核对一次订单，付款后无需手动刷新。
function handleVisibilityChange() {
  if (document.visibilityState === "visible" && activeAttemptOrder.value) void pollActiveOrder();
}

onMounted(() => {
  document.addEventListener("visibilitychange", handleVisibilityChange);
  tickTimer = setInterval(() => {
    nowMs.value = Date.now();
    if (activeAttemptOrder.value && !isOrderActivePending(activeAttemptOrder.value, nowMs.value)) resetCreationAttempt();
  }, 1000);
});

onUnmounted(() => {
  document.removeEventListener("visibilitychange", handleVisibilityChange);
  if (tickTimer) clearInterval(tickTimer);
  tickTimer = null;
  stopPolling();
});
</script>

<style lang="scss" scoped>
.walletPanel {
  --checkMark: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='3' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 12l5 5l10 -10'/%3E%3C/svg%3E");
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
}

.walletHero {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: var(--uiSpace16);
  padding: var(--uiSpace8) var(--uiSpace4) 0;
}

.balanceBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.balanceLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.balanceValue {
  color: var(--uiTextPrimary);
  font-size: clamp(40px, 7vw, 64px);
  font-weight: 600;
  line-height: 1.05;
  letter-spacing: -0.03em;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}

.buttonIcon {
  width: 16px;
  height: 16px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.75;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.rechargeCard,
.ordersCard {
  padding: var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
}

.rechargeCard fieldset {
  gap: var(--uiSpace32);
}

.rechargeStep {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);

  h2 {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
  }
}

.stepIndex {
  display: inline-grid;
  place-items: center;
  width: 22px;
  height: 22px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.amountGrid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: var(--uiSpace12);
}

/* 选中只改底板并抬起（designSystem.md §12：不画描边环），品牌色对勾标出当前选择。 */
.amountCard,
.methodCard {
  position: relative;
  min-height: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  text-align: left;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
  }

  &:focus-visible:not(:disabled) {
    background: var(--uiBrandTintStrong);
  }
}

.amountCard {
  padding: var(--uiSpace16);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  justify-content: flex-start;
  gap: var(--uiSpace4);
}

.activeAmount,
.activeMethod {
  &,
  &:hover:not(:disabled) {
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  &:focus-visible:not(:disabled) {
    background: var(--uiBrandTintStrong);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  &::before,
  &::after {
    content: "";
    position: absolute;
    top: var(--uiSpace12);
    right: var(--uiSpace12);
    width: 18px;
    height: 18px;
    pointer-events: none;
  }

  &::before {
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
  }

  &::after {
    background: var(--uiTextOnBrand);
    -webkit-mask: var(--checkMark) center / 12px no-repeat;
    mask: var(--checkMark) center / 12px no-repeat;
  }
}

.activeMethod::before,
.activeMethod::after {
  top: 50%;
  margin-top: -9px;
}

/* 名称行始终占位，套餐与快捷金额的价格在同一水平线上。 */
.amountName {
  min-height: var(--uiLineLabel);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
}

.amountPrice {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontDisplay);
  font-weight: 600;
  line-height: var(--uiLineDisplay);
  letter-spacing: -0.02em;
  font-variant-numeric: tabular-nums;

  small {
    margin-inline-end: var(--uiSpace2);
    font-size: var(--uiFontTitle);
    font-weight: 500;
  }
}

.customHint {
  font-size: var(--uiFontTitle);
  line-height: var(--uiLineTitle);
  color: var(--uiTextSecondary);
}

.amountPoints {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  font-variant-numeric: tabular-nums;
}

.amountBonus {
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTintStrong);
  color: var(--uiBrandText);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: 20px;
}

.customField {
  max-width: 320px;
}

.methodGrid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
  gap: var(--uiSpace12);
}

.methodCard {
  padding: var(--uiSpace12) var(--uiSpace16);
  display: flex;
  align-items: center;
  justify-content: flex-start;
  gap: var(--uiSpace12);
}

.methodIcon {
  flex-shrink: 0;
  width: 28px;
  height: 28px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
  stroke-linejoin: round;
  color: var(--uiTextSecondary);
}

.alipayMethod .methodIcon { color: var(--uiInfoIcon); }
.wxpayMethod .methodIcon { color: var(--uiSuccessIcon); }
.stripeMethod .methodIcon { color: var(--uiTextPrimary); }

.methodText {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }

  span {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    font-weight: 400;
    line-height: var(--uiLineLabel);
  }
}

.rechargeFooter {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace16);
  padding-top: var(--uiSpace20);
  border-top: 1px solid var(--uiBorderSubtle);
}

.summaryText {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: var(--uiSpace8);

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontHeading);
    line-height: var(--uiLineHeading);
    font-variant-numeric: tabular-nums;
  }
}

.payButton {
  min-width: 132px;
  min-height: 44px;
  font-size: var(--uiFontBody);
}

.ordersCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  h2 {
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
  }
}

.orderList > li + li {
  border-top: 1px solid var(--uiBorderSubtle);
}

.orderRow {
  width: 100%;
  min-height: 56px;
  padding: var(--uiSpace12) var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  background: transparent;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  text-align: left;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &:active:not(:disabled) { transform: none; }
}

.orderMain {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
    font-variant-numeric: tabular-nums;
  }
}

.orderState {
  flex-shrink: 0;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: 22px;
}

.paidOrder { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
.pendingOrder { background: var(--uiInfoTint); color: var(--uiInfoText); }
.disputedOrder { background: var(--uiWarningTint); color: var(--uiWarningText); }

.ledgerCard {
  gap: var(--uiSpace4);
}

.ledgerList > li {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12) var(--uiSpace8);
}

.ledgerList > li + li {
  border-top: 1px solid var(--uiBorderSubtle);
}

.ledgerMain,
.ledgerValues {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;

  strong {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
}

.ledgerValues {
  align-items: flex-end;
  flex: 0 0 auto;
}

.ledgerPositive {
  color: var(--uiSuccessText);
}

.ledgerNegative {
  color: var(--uiTextPrimary);
}

/* 付款码卡片固定白底，深色主题下也能扫（同官网交流群二维码卡片）。 */
.qrFrame {
  margin: 0;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgFixedWhite);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace12);

  figcaption {
    color: var(--uiOnNodeSolid);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    text-align: center;
  }
}

@media (max-width: 640px) {
  .rechargeCard,
  .ordersCard {
    padding: var(--uiSpace20) var(--uiSpace16);
  }

  .amountGrid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .methodGrid {
    grid-template-columns: minmax(0, 1fr);
  }

  .rechargeFooter {
    flex-direction: column;
    align-items: stretch;

    .buttonRow {
      flex-direction: column-reverse;
      align-items: stretch;
    }
  }

  .payButton {
    width: 100%;
  }
}
</style>

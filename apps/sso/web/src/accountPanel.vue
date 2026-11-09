<template>
  <main class="accountShell">
    <section class="panelCard accountHeaderCard" :inert="securityModalOpen || recoveryCodesModal.length > 0">
      <header class="panelHeader accountHeader">
        <div>
          <h1>{{ user.displayName }}</h1>
          <p class="mutedText accountMeta">{{ tenantName }} · @{{ user.username }}<span v-if="user.email"> · {{ user.email }}</span></p>
        </div>
        <div class="buttonRow">
          <button v-if="user.tenant === 'coda' && (user.role === 'admin' || user.role === 'root') && user.totpEnabled" type="button" :disabled="busy || walletBusy" @click="emit('openAdmin')">管理后台</button>
          <button type="button" class="dangerButton" :disabled="busy || walletBusy" :aria-busy="loggingOut" @click="handleLogout">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M6 2.5H3.5V13.5H6M10.5 5L13.5 8L10.5 11M6.5 8H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <span>退出登录</span>
          </button>
        </div>
      </header>

      <nav class="accountNav" aria-label="账户中心导航">
        <a v-for="item in accountNavItems" :key="item.view" :href="item.href" :class="{ activeAccountLink: view === item.view }" :aria-current="view === item.view ? 'page' : undefined" :aria-disabled="busy || walletBusy ? 'true' : undefined" @click="navigateTo($event, item.view)">
          {{ item.label }}
        </a>
      </nav>
    </section>

    <div v-if="errorMessage" class="errorBanner" role="alert">
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
        <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
      <span>{{ errorMessage }}</span>
    </div>

    <div v-if="noticeMessage" class="successBanner" aria-live="polite">
      <span>{{ noticeMessage }}</span>
    </div>

    <section v-if="view === 'overview' && entitlement" class="panelCard" aria-label="权益与额度" :inert="securityModalOpen || recoveryCodesModal.length > 0">
      <div v-if="user.tenant !== 'coda'" class="buttonRow">
        <a class="actionLink" :href="entitlement.rechargeUrl" target="_blank" rel="noopener noreferrer">前往站点充值</a>
        <a class="actionLink" :href="entitlement.manageUrl" target="_blank" rel="noopener noreferrer">站点控制台</a>
      </div>
      <div class="entitlementStats">
        <button v-if="user.tenant === 'coda'" type="button" class="entitlementStat interactiveStat" :disabled="busy || walletBusy" @click="emit('navigate', 'wallet')">
          <span class="mutedText">剩余额度</span>
          <strong v-if="entitlement.quota">{{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}</strong>
          <strong v-else>站点未提供</strong>
        </button>
        <div v-else class="entitlementStat">
          <span class="mutedText">剩余额度</span>
          <strong v-if="entitlement.quota">{{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}</strong>
          <strong v-else>站点未提供</strong>
        </div>
        <div class="entitlementStat">
          <span class="mutedText">可用模型</span>
          <strong>{{ entitlement.modelIds.length }} 个</strong>
        </div>
      </div>
    </section>

    <walletPanel v-if="user.tenant === 'coda'" :visible="view === 'wallet'" :inert="securityModalOpen || recoveryCodesModal.length > 0" @walletUpdated="refreshAfterWalletUpdate" @busyChange="setWalletBusy" />

    <usagePanel
      v-if="view === 'usage'"
      :siteBilled="user.tenant !== 'coda'"
      :siteConsoleUrl="user.tenant !== 'coda' ? entitlement?.manageUrl : undefined"
      :inert="securityModalOpen || recoveryCodesModal.length > 0"
    />

    <section v-if="user.tenant === 'coda' && view === 'security'" class="panelCard" aria-labelledby="passwordHeading" :inert="securityModalOpen || recoveryCodesModal.length > 0">
      <header class="panelHeader">
        <div>
          <h2 id="passwordHeading">登录密码</h2>
        </div>
        <button
          type="button"
          class="primaryButton"
          :disabled="busy"
          @click="openPasswordModal"
        >
          修改密码
        </button>
      </header>
    </section>

    <section v-if="user.tenant === 'coda' && view === 'security'" class="panelCard" aria-labelledby="totpHeading" :inert="securityModalOpen || recoveryCodesModal.length > 0">
      <header class="panelHeader">
        <div>
          <h2 id="totpHeading" ref="totpHeadingRef" tabindex="-1">双重验证</h2>
          <p class="mutedText">{{ user.totpEnabled ? "已启用" : "未启用" }}</p>
        </div>
        <button
          v-if="!user.totpEnabled"
          type="button"
          class="primaryButton"
          :disabled="busy"
          :aria-busy="settingUpTotp"
          @click="startTotpSetup"
        >
          启用
        </button>
        <button
          v-else-if="user.role !== 'admin' && user.role !== 'root'"
          type="button"
          class="dangerButton"
          :disabled="busy"
          @click="openTotpDisableModal"
        >
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          <span>关闭</span>
        </button>
      </header>
    </section>

    <div
      v-if="securityModalOpen"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="securityDialogTitle"
      @click.self="closeSecurityModal"
      @keydown="handleSecurityDialogKeydown"
    >
      <div ref="securityDialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" :data-tone="securityModalMode === 'totpDisable' ? 'danger' : 'brand'" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M12 3a12 12 0 0 0 8.5 3a12 12 0 0 1 -8.5 15a12 12 0 0 1 -8.5 -15a12 12 0 0 0 8.5 -3" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M12 11m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M12 12l0 2.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="securityDialogTitle">{{ securityModalMode === "totpEnable" ? "配置双重验证" : securityModalMode === "password" ? "修改登录密码" : "关闭双重验证" }}</h3>
          <button type="button" class="iconCloseButton" :disabled="busy" aria-label="关闭窗口" @click="closeSecurityModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>

        <form v-if="securityModalMode === 'totpEnable' && stagedTotp" @submit.prevent="confirmTotpEnable">
          <p class="dialogMessage">将以下密钥添加到身份验证器，再输入 6 位验证码：</p>
          <div class="codeBadge">{{ stagedTotp.secret }}</div>
          <div class="codeBadge">{{ stagedTotp.otpauthUri }}</div>
          <label>
            <span>6 位验证码</span>
            <input
              v-model="totpCode"
              dir="ltr"
              autocomplete="one-time-code"
              required
              pattern="\d{6}"
              :disabled="busy"
              :aria-invalid="invalidField === 'totpCode'"
              :aria-describedby="invalidField === 'totpCode' ? 'fieldErrTotpEnable' : undefined"
              placeholder="输入身份验证器显示的 6 位数字"
            />
            <span v-if="invalidField === 'totpCode' && fieldError" id="fieldErrTotpEnable" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="closeSecurityModal">取消</button>
            <button type="submit" class="primaryButton" :disabled="busy" :aria-busy="busy">确认启用</button>
          </div>
        </form>

        <form v-else-if="securityModalMode === 'password'" @submit.prevent="confirmPasswordChange">
          <label>
            <span>当前密码</span>
            <input
              v-model="currentPassword"
              type="password"
              dir="ltr"
              autocomplete="current-password"
              required
              :disabled="busy"
              :aria-invalid="invalidField === 'currentPassword'"
              :aria-describedby="invalidField === 'currentPassword' ? 'fieldErrCurrentPwd' : undefined"
              placeholder="输入当前登录密码"
            />
            <span v-if="invalidField === 'currentPassword' && fieldError" id="fieldErrCurrentPwd" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <label>
            <span>新密码</span>
            <input
              v-model="newPassword"
              type="password"
              dir="ltr"
              autocomplete="new-password"
              required
              minlength="8"
              maxlength="128"
              :disabled="busy"
              :aria-invalid="invalidField === 'newPassword'"
              :aria-describedby="invalidField === 'newPassword' ? 'fieldErrNewPwd' : undefined"
              placeholder="8–128 位新密码"
            />
            <span v-if="invalidField === 'newPassword' && fieldError" id="fieldErrNewPwd" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="closeSecurityModal">取消</button>
            <button type="submit" class="primaryButton" :disabled="busy" :aria-busy="busy">确认修改</button>
          </div>
        </form>

        <form v-else @submit.prevent="confirmTotpDisable">
          <label>
            <span>当前密码</span>
            <input
              v-model="disablePassword"
              type="password"
              dir="ltr"
              autocomplete="current-password"
              required
              :disabled="busy"
              :aria-invalid="invalidField === 'disablePassword'"
              :aria-describedby="invalidField === 'disablePassword' ? 'fieldErrTotpPwd' : undefined"
            />
            <span v-if="invalidField === 'disablePassword' && fieldError" id="fieldErrTotpPwd" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <label>
            <span>验证方式</span>
            <select v-model="disableMethod" :disabled="busy">
              <option value="totp">身份验证器验证码</option>
              <option value="recovery">一次性恢复码</option>
            </select>
          </label>
          <label>
            <span>验证码 / 恢复码</span>
            <input
              v-model="disableCode"
              dir="ltr"
              autocomplete="one-time-code"
              required
              :disabled="busy"
              :aria-invalid="invalidField === 'disableCode'"
              :aria-describedby="invalidField === 'disableCode' ? 'fieldErrTotpDisableCode' : undefined"
            />
            <span v-if="invalidField === 'disableCode' && fieldError" id="fieldErrTotpDisableCode" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="closeSecurityModal">取消</button>
            <button type="submit" class="dangerButton" :disabled="busy" :aria-busy="busy">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>关闭双重验证</span>
            </button>
          </div>
        </form>
      </div>
    </div>

    <div
      v-if="recoveryCodesModal.length"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="recoveryDialogTitle"
      @keydown="handleDialogKeydown"
    >
      <div ref="recoveryDialogRef" class="dialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" data-tone="success" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M16.555 3.843l3.602 3.602a2.877 2.877 0 0 1 0 4.069l-2.643 2.643a2.877 2.877 0 0 1 -4.069 0l-.301 -.301l-6.558 6.558a2 2 0 0 1 -1.239 .578l-.175 .008h-1.172a1 1 0 0 1 -.993 -.883l-.007 -.117v-1.172a2 2 0 0 1 .467 -1.284l.119 -.13l.414 -.414h2v-2h2v-2l2.144 -2.144l-.301 -.301a2.877 2.877 0 0 1 0 -4.069l2.643 -2.643a2.877 2.877 0 0 1 4.069 0z" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M15 9h.01" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="recoveryDialogTitle">请妥善保存一次性恢复码</h3>
          <button type="button" class="iconCloseButton" aria-label="关闭对话框" @click="closeRecoveryModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>
        <p class="dialogMessage">以下 10 个恢复码仅显示这一次。无法使用验证器时，每个恢复码可代替一次双重验证。</p>
        <ul class="codeGrid">
          <li v-for="code in recoveryCodesModal" :key="code" class="codeBadge">{{ code }}</li>
        </ul>
        <div class="buttonRow">
          <button type="button" class="primaryButton" @click="closeRecoveryModal">我已安全保存</button>
        </div>
      </div>
    </div>
  </main>
</template>

<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import type { SiteEntitlement } from "@coda/identity/types";
import { setNavigationBlocked } from "./router";
import type { AccountView } from "./router";
import { ssoApi } from "./api";
import type { SsoMe, SsoTenantEntry } from "./api";
import walletPanel from "./walletPanel.vue";
import usagePanel from "./usagePanel.vue";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";

const props = defineProps<{
  user: SsoMe;
  entitlement: SiteEntitlement | null;
  tenants: SsoTenantEntry[];
  view: AccountView;
}>();

const emit = defineEmits<{
  loggedOut: [];
  refreshUser: [];
  recoveryPending: [];
  navigate: [view: AccountView];
  openAdmin: [];
}>();

const busy = ref(false);
const walletBusy = ref(false);
const loggingOut = ref(false);
const settingUpTotp = ref(false);
const errorMessage = ref("");
const noticeMessage = ref("");
useAutoClear(errorMessage, "");
useAutoClear(noticeMessage, "");
const invalidField = ref<"totpCode" | "disablePassword" | "disableCode" | "currentPassword" | "newPassword" | null>(null);
const fieldError = ref("");
const stagedTotp = ref<{ secret: string; otpauthUri: string; setupToken: string } | null>(null);
const totpCode = ref("");
const disablePassword = ref("");
const disableMethod = ref<"totp" | "recovery">("totp");
const disableCode = ref("");
const currentPassword = ref("");
const newPassword = ref("");
const recoveryCodesModal = ref<string[]>([]);
const securityModalOpen = ref(false);
const securityModalMode = ref<"totpEnable" | "totpDisable" | "password">("totpDisable");
const recoveryDialogRef = ref<HTMLElement>();
const securityDialogRef = ref<HTMLElement>();
const totpHeadingRef = ref<HTMLElement>();
let lastSecurityTrigger: HTMLElement | null = null;

const tenantName = computed(() => props.tenants.find(item => item.id === props.user.tenant)?.label ?? props.user.tenant);
const accountNavItems = computed(() => [
  { view: "overview" as const, label: "概览", href: "/" },
  ...(props.user.tenant === "coda" ? [{ view: "wallet" as const, label: "充值", href: "/sso/wallet" }] : []),
  { view: "usage" as const, label: "调用明细", href: "/sso/usage" },
  ...(props.user.tenant === "coda" ? [{ view: "security" as const, label: "安全设置", href: "/sso/security" }] : []),
]);

function setWalletBusy(value: boolean) {
  walletBusy.value = value;
  setNavigationBlocked(value);
}

function navigateTo(event: MouseEvent, view: AccountView) {
  if (busy.value || walletBusy.value || recoveryCodesModal.value.length) {
    event.preventDefault();
    return;
  }
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  if (props.view !== view) emit("navigate", view);
}

watch(() => props.view, view => {
  const title = view === "wallet" ? "积分钱包与充值" : view === "usage" ? "调用明细" : view === "security" ? "双重验证与安全" : "账户概览";
  document.title = `${title} · Coda Bot`;
}, { immediate: true });

function clearErrors() {
  errorMessage.value = "";
  invalidField.value = null;
  fieldError.value = "";
}

function refreshAfterWalletUpdate() {
  if (!busy.value && !recoveryCodesModal.value.length) emit("refreshUser");
}

async function handleLogout() {
  busy.value = true;
  loggingOut.value = true;
  clearErrors();
  try {
    await ssoApi.logout();
    emit("loggedOut");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "退出失败";
  } finally {
    loggingOut.value = false;
    busy.value = false;
  }
}

async function startTotpSetup() {
  lastSecurityTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  busy.value = true;
  settingUpTotp.value = true;
  clearErrors();
  noticeMessage.value = "";
  try {
    stagedTotp.value = await ssoApi.setupTotp();
    totpCode.value = "";
    securityModalMode.value = "totpEnable";
    securityModalOpen.value = true;
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "初始化双重验证失败";
  } finally {
    settingUpTotp.value = false;
    busy.value = false;
  }
  if (securityModalOpen.value) {
    await nextTick();
    focusFirstAction(securityDialogRef.value);
  }
}

async function openTotpDisableModal() {
  lastSecurityTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  clearErrors();
  noticeMessage.value = "";
  stagedTotp.value = null;
  disablePassword.value = "";
  disableMethod.value = "totp";
  disableCode.value = "";
  securityModalMode.value = "totpDisable";
  securityModalOpen.value = true;
  await nextTick();
  focusFirstAction(securityDialogRef.value);
}

async function openPasswordModal() {
  lastSecurityTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  clearErrors();
  noticeMessage.value = "";
  stagedTotp.value = null;
  currentPassword.value = "";
  newPassword.value = "";
  securityModalMode.value = "password";
  securityModalOpen.value = true;
  await nextTick();
  focusFirstAction(securityDialogRef.value);
}

async function closeSecurityModal() {
  if (busy.value) return;
  securityModalOpen.value = false;
  stagedTotp.value = null;
  totpCode.value = "";
  disablePassword.value = "";
  disableCode.value = "";
  currentPassword.value = "";
  newPassword.value = "";
  clearErrors();
  await nextTick();
  lastSecurityTrigger?.focus();
}

async function confirmTotpEnable() {
  if (!stagedTotp.value) return;
  busy.value = true;
  setNavigationBlocked(true);
  emit("recoveryPending");
  clearErrors();
  try {
    const res = await ssoApi.enableTotp({
      setupToken: stagedTotp.value.setupToken,
      code: totpCode.value.trim(),
    });
    securityModalOpen.value = false;
    stagedTotp.value = null;
    totpCode.value = "";
    recoveryCodesModal.value = res.recoveryCodes;
    await nextTick();
    focusFirstAction(recoveryDialogRef.value);
  } catch (error) {
    const msg = error instanceof Error ? error.message : "启用双重验证失败";
    errorMessage.value = msg;
    invalidField.value = "totpCode";
    fieldError.value = msg;
    setNavigationBlocked(false);
    emit("refreshUser");
  } finally {
    busy.value = false;
  }
}

async function confirmTotpDisable() {
  busy.value = true;
  clearErrors();
  try {
    await ssoApi.disableTotp({
      password: disablePassword.value,
      method: disableMethod.value,
      code: disableCode.value.trim(),
    });
    securityModalOpen.value = false;
    disablePassword.value = "";
    disableCode.value = "";
    noticeMessage.value = "已关闭双重验证。";
    emit("refreshUser");
    await nextTick();
    lastSecurityTrigger?.focus();
  } catch (error) {
    const msg = error instanceof Error ? error.message : "关闭双重验证失败";
    errorMessage.value = msg;
    invalidField.value = msg.includes("密码") ? "disablePassword" : "disableCode";
    fieldError.value = msg;
  } finally {
    busy.value = false;
  }
}

async function confirmPasswordChange() {
  busy.value = true;
  clearErrors();
  try {
    await ssoApi.changePassword({
      currentPassword: currentPassword.value,
      newPassword: newPassword.value,
    });
    securityModalOpen.value = false;
    currentPassword.value = "";
    newPassword.value = "";
    noticeMessage.value = "密码已修改，其他设备上的登录会话已失效。";
    await nextTick();
    lastSecurityTrigger?.focus();
  } catch (error) {
    const msg = error instanceof Error ? error.message : "修改密码失败";
    errorMessage.value = msg;
    invalidField.value = msg.includes("当前密码") ? "currentPassword" : "newPassword";
    fieldError.value = msg;
  } finally {
    busy.value = false;
  }
}

function handleSecurityDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, securityDialogRef.value, () => void closeSecurityModal());
}

function handleDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, recoveryDialogRef.value, () => void closeRecoveryModal());
}

async function closeRecoveryModal() {
  recoveryCodesModal.value = [];
  setNavigationBlocked(false);
  emit("refreshUser");
  await nextTick();
  totpHeadingRef.value?.focus();
}

onUnmounted(() => setNavigationBlocked(false));
</script>

<style lang="scss" scoped>
.accountHeaderCard {
  gap: var(--uiSpace20);
}

.accountHeader {
  align-items: center;
}

.accountMeta {
  overflow-wrap: anywhere;
}

.entitlementStats {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.entitlementStat {
  min-width: 0;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace4);
  text-align: left;
}

.interactiveStat:hover:not(:disabled) {
  background: var(--uiFillDefault);
}

.entitlementStat strong {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}

.securityStatusRow {
  width: 100%;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace12);
  text-align: left;
}

.securityStatusRow > div:first-child {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace4);
}

.securityStatusRow strong {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  line-height: var(--uiLineTitle);
  font-weight: 600;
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
  .accountHeader {
    align-items: flex-start;
  }

  .accountHeader .buttonRow {
    justify-content: flex-start;
  }
}

@media (max-width: 480px) {
  .entitlementStats {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>

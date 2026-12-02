<template>
  <div class="accountPage">
  <header class="accountTopbar" :inert="securityModalOpen || recoveryCodesModal.length > 0">
    <a class="topCapsule topBrand" href="https://codabot.app/" aria-label="Coda Bot 官网">
      <img :src="logoMarkUrl" width="24" height="24" alt="" />
      <span>Coda Bot</span>
    </a>
    <div class="topActions">
      <button v-if="user.tenant === 'coda' && (user.role === 'admin' || user.role === 'root') && user.totpEnabled" type="button" class="topCapsuleButton" :disabled="busy || walletBusy" @click="emit('openAdmin')">管理后台</button>
      <button type="button" class="topCapsuleButton" :disabled="busy || walletBusy" :aria-busy="loggingOut" @click="handleLogout">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path d="M14 8v-2a2 2 0 0 0 -2 -2h-7a2 2 0 0 0 -2 2v12a2 2 0 0 0 2 2h7a2 2 0 0 0 2 -2v-2" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M9 12h12l-3 -3M18 15l3 -3" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <span>退出</span>
      </button>
    </div>
  </header>

  <main class="accountShell">
    <section class="accountHeaderCard" :inert="securityModalOpen || recoveryCodesModal.length > 0">
      <div class="accountHello">
        <span class="accountAvatar" aria-hidden="true">{{ (user.displayName || user.username || "C").slice(0, 1).toUpperCase() }}</span>
        <div>
          <h1>{{ user.displayName }}<em>。</em></h1>
          <p class="mutedText accountMeta">{{ tenantName }} · @{{ user.username }}<span v-if="user.email"> · {{ user.email }}</span></p>
        </div>
      </div>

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
          class="inkButton"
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
          <p class="mutedText">
            {{ user.totpEnabled ? "已启用 · 登录时可任选一种已启用的方式验证" : "未启用 · 通行密钥与身份验证器可同时启用" }}
          </p>
        </div>
      </header>
      <ul class="twoFactorList">
        <li v-for="item in twoFactorItems" :key="item.id" class="securityStatusRow">
          <div>
            <strong>{{ item.label }}</strong>
            <span class="mutedText">{{ item.enabled ? "已启用" : item.hint }}</span>
          </div>
          <div class="buttonRow">
            <template v-if="item.enabled">
              <button
                type="button"
                :disabled="busy || (item.id === 'passkey' && !passkeySupported)"
                :aria-busy="settingUpTotp && item.id === 'totp'"
                @click="openEnableModal(item.id)"
              >
                重新配置
              </button>
              <button v-if="canRemove" type="button" class="dangerButton" :disabled="busy" @click="openRemoveModal(item.id)">
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>删除</span>
              </button>
            </template>
            <button
              v-else
              type="button"
              class="primaryButton"
              :disabled="busy || (item.id === 'passkey' && !passkeySupported)"
              :aria-busy="settingUpTotp && item.id === 'totp'"
              @click="openEnableModal(item.id)"
            >
              启用
            </button>
          </div>
        </li>
      </ul>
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
          <span class="dialogBadge" :data-tone="securityModalMode === 'remove' ? 'danger' : 'brand'" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M12 3a12 12 0 0 0 8.5 3a12 12 0 0 1 -8.5 15a12 12 0 0 1 -8.5 -15a12 12 0 0 0 8.5 -3" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M12 11m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M12 12l0 2.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="securityDialogTitle">{{ securityDialogTitle }}</h3>
          <button type="button" class="iconCloseButton" :disabled="busy" aria-label="关闭窗口" @click="closeSecurityModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>

        <form v-if="securityModalMode !== 'password'" @submit.prevent="confirmSecurityAction">
          <template v-if="securityModalMode === 'totpEnable' && stagedTotp">
            <p class="dialogMessage">将以下密钥添加到身份验证器，再输入 6 位验证码：</p>
            <div class="codeBadge">{{ stagedTotp.secret }}</div>
            <div class="codeBadge">{{ stagedTotp.otpauthUri }}</div>
            <label>
              <span>新身份验证器显示的 6 位验证码</span>
              <input
                v-model="totpCode"
                dir="ltr"
                autocomplete="one-time-code"
                required
                pattern="\d{6}"
                :disabled="busy"
                :aria-invalid="invalidField === 'totpCode'"
                :aria-describedby="invalidField === 'totpCode' ? 'fieldErrTotpEnable' : undefined"
              />
              <span v-if="invalidField === 'totpCode' && fieldError" id="fieldErrTotpEnable" class="fieldError">
                <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                  <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                </svg>
                <span>{{ fieldError }}</span>
              </span>
            </label>
          </template>
          <p v-else-if="securityModalMode === 'passkeyEnable'" class="dialogMessage">
            使用当前设备或密码管理器的通行密钥（Touch ID、Face ID、Windows Hello 或安全密钥）作为双重验证。{{ user.totpEnabled ? "" : "首次启用将生成 10 个一次性恢复码。" }}
          </p>
          <p v-else class="dialogMessage">{{ removeHint }}</p>

          <fieldset v-if="user.totpEnabled" class="stepUpFields">
            <legend>验证当前身份</legend>
            <label>
              <span>当前密码</span>
              <input
                v-model="stepUpPassword"
                type="password"
                dir="ltr"
                autocomplete="current-password"
                required
                :disabled="busy"
                :aria-invalid="invalidField === 'stepUpPassword'"
                :aria-describedby="invalidField === 'stepUpPassword' ? 'fieldErrStepUpPwd' : undefined"
              />
              <span v-if="invalidField === 'stepUpPassword' && fieldError" id="fieldErrStepUpPwd" class="fieldError">
                <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                  <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                </svg>
                <span>{{ fieldError }}</span>
              </span>
            </label>
            <label>
              <span>验证方式</span>
              <select v-model="stepUpMethod" :disabled="busy" @change="clearErrors">
                <option v-for="item in stepUpOptions" :key="item.id" :value="item.id" :disabled="item.disabled">{{ item.label }}</option>
              </select>
            </label>
            <p v-if="stepUpMethod === 'passkey'" class="dialogMessage">提交时将调起已绑定的通行密钥完成核验。</p>
            <label v-else>
              <span>{{ stepUpMethod === "recovery" ? "一次性恢复码" : "当前身份验证器验证码" }}</span>
              <input
                v-model="stepUpCode"
                dir="ltr"
                autocomplete="one-time-code"
                required
                :disabled="busy"
                :aria-invalid="invalidField === 'stepUpCode'"
                :aria-describedby="invalidField === 'stepUpCode' ? 'fieldErrStepUpCode' : undefined"
              />
              <span v-if="invalidField === 'stepUpCode' && fieldError" id="fieldErrStepUpCode" class="fieldError">
                <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                  <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                </svg>
                <span>{{ fieldError }}</span>
              </span>
            </label>
          </fieldset>

          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="closeSecurityModal">取消</button>
            <button
              type="submit"
              :class="securityModalMode === 'remove' ? 'dangerButton' : 'inkButton'"
              :disabled="busy || (securityModalMode === 'passkeyEnable' && !passkeySupported)"
              :aria-busy="busy"
            >
              <svg v-if="securityModalMode === 'remove'" width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>{{ securitySubmitLabel }}</span>
            </button>
          </div>
        </form>

        <form v-else @submit.prevent="confirmPasswordChange">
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
            <button type="submit" class="inkButton" :disabled="busy" :aria-busy="busy">确认修改</button>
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
          <button type="button" class="inkButton" @click="closeRecoveryModal">我已安全保存</button>
        </div>
      </div>
    </div>
  </main>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import type { SiteEntitlement } from "@coda/identity/types";
import { setNavigationBlocked } from "./router";
import type { AccountView } from "./router";
import { ssoApi } from "./api";
import type { SsoMe, SsoStepUp, SsoTenantEntry } from "./api";
import walletPanel from "./walletPanel.vue";
import usagePanel from "./usagePanel.vue";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";
import { createPasskeyCredential, getPasskeyAssertion, isPasskeySupported } from "./passkeyClient";
import logoMarkUrl from "./logoMark.svg";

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
const invalidField = ref<"totpCode" | "stepUpPassword" | "stepUpCode" | "currentPassword" | "newPassword" | null>(null);
const fieldError = ref("");
const passkeySupported = isPasskeySupported();
const stagedTotp = ref<{ secret: string; otpauthUri: string; setupToken: string } | null>(null);
const totpCode = ref("");
const stepUpPassword = ref("");
const stepUpMethod = ref<StepUpMethod>("recovery");
const stepUpCode = ref("");
const currentPassword = ref("");
const newPassword = ref("");
const recoveryCodesModal = ref<string[]>([]);
const securityModalOpen = ref(false);
const securityModalMode = ref<"totpEnable" | "passkeyEnable" | "remove" | "password">("password");
const securityTarget = ref<TwoFactorKind>("passkey");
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

type TwoFactorKind = "totp" | "passkey";
type StepUpMethod = "totp" | "passkey" | "recovery";

const twoFactorLabels: Record<TwoFactorKind, string> = { passkey: "通行密钥（Passkey）", totp: "身份验证器（TOTP）" };

const twoFactorItems = computed(() => [
  { id: "passkey" as const, label: twoFactorLabels.passkey, enabled: props.user.twoFactor.passkey, hint: passkeySupported ? "未启用" : "当前浏览器不支持通行密钥" },
  { id: "totp" as const, label: twoFactorLabels.totp, enabled: props.user.twoFactor.totp, hint: "未启用" },
]);

// 管理员至少保留一种方式；只剩最后一种时不显示删除，可重新配置。
const canRemove = computed(() =>
  (props.user.role !== "admin" && props.user.role !== "root") ||
  (props.user.twoFactor.totp && props.user.twoFactor.passkey),
);

const stepUpOptions = computed(() => [
  ...(props.user.twoFactor.passkey ? [{ id: "passkey" as const, label: "通行密钥", disabled: !passkeySupported }] : []),
  ...(props.user.twoFactor.totp ? [{ id: "totp" as const, label: "身份验证器验证码", disabled: false }] : []),
  { id: "recovery" as const, label: "一次性恢复码", disabled: false },
]);

const removeHint = computed(() => {
  const label = twoFactorLabels[securityTarget.value];
  const other = securityTarget.value === "totp" ? props.user.twoFactor.passkey : props.user.twoFactor.totp;
  return other ? `删除后登录时不能再用${label}验证，另一种方式与恢复码仍可使用。` : `删除${label}后将关闭双重验证，已有恢复码同时作废。`;
});

const securityDialogTitle = computed(() => {
  const label = twoFactorLabels[securityTarget.value];
  if (securityModalMode.value === "password") return "修改登录密码";
  if (securityModalMode.value === "remove") return `删除${label}`;
  return `${twoFactorItems.value.find(item => item.id === securityTarget.value)?.enabled ? "重新配置" : "启用"}${label}`;
});

const securitySubmitLabel = computed(() => {
  if (securityModalMode.value === "remove") return "确认删除";
  if (securityModalMode.value === "passkeyEnable") return "验证并保存通行密钥";
  return "确认保存";
});

function resetStepUp() {
  stepUpPassword.value = "";
  stepUpCode.value = "";
  const first = stepUpOptions.value.find(item => !item.disabled && item.id !== securityTarget.value) ?? stepUpOptions.value.find(item => !item.disabled);
  stepUpMethod.value = first?.id ?? "recovery";
}

async function openSecurityModal(mode: "totpEnable" | "passkeyEnable" | "remove", target: TwoFactorKind) {
  securityTarget.value = target;
  securityModalMode.value = mode;
  resetStepUp();
  securityModalOpen.value = true;
  await nextTick();
  focusFirstAction(securityDialogRef.value);
}

async function openEnableModal(target: TwoFactorKind) {
  lastSecurityTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  clearErrors();
  noticeMessage.value = "";
  stagedTotp.value = null;
  if (target === "passkey") {
    await openSecurityModal("passkeyEnable", target);
    return;
  }
  busy.value = true;
  settingUpTotp.value = true;
  try {
    stagedTotp.value = await ssoApi.setupTotp();
    totpCode.value = "";
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "初始化身份验证器失败";
  } finally {
    settingUpTotp.value = false;
    busy.value = false;
  }
  if (stagedTotp.value) await openSecurityModal("totpEnable", target);
}

async function openRemoveModal(target: TwoFactorKind) {
  lastSecurityTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  clearErrors();
  noticeMessage.value = "";
  stagedTotp.value = null;
  await openSecurityModal("remove", target);
}

async function collectStepUp(): Promise<SsoStepUp | undefined> {
  if (!props.user.totpEnabled) return undefined;
  if (stepUpMethod.value !== "passkey") {
    return { password: stepUpPassword.value, method: stepUpMethod.value, code: stepUpCode.value.trim() };
  }
  const challenge = await ssoApi.challengePasskeyStepUp();
  return {
    password: stepUpPassword.value,
    method: "passkey",
    code: await getPasskeyAssertion(challenge.publicKey),
    challengeToken: challenge.challengeToken,
  };
}

async function confirmSecurityAction() {
  const mode = securityModalMode.value;
  const target = securityTarget.value;
  busy.value = true;
  setNavigationBlocked(true);
  if (mode !== "remove") emit("recoveryPending");
  clearErrors();
  try {
    const stepUp = await collectStepUp();
    let recoveryCodes: string[] = [];
    if (mode === "remove") {
      await ssoApi.removeTwoFactor(target, stepUp!);
    } else if (mode === "totpEnable") {
      if (!stagedTotp.value) throw new Error("身份验证器初始化已失效，请关闭后重新启用");
      ({ recoveryCodes } = await ssoApi.enableTotp({ setupToken: stagedTotp.value.setupToken, code: totpCode.value.trim(), ...(stepUp ? { stepUp } : {}) }));
    } else {
      const setup = await ssoApi.setupPasskey();
      const credential = await createPasskeyCredential(setup.publicKey);
      ({ recoveryCodes } = await ssoApi.enablePasskey({ setupToken: setup.setupToken, credential, ...(stepUp ? { stepUp } : {}) }));
    }
    securityModalOpen.value = false;
    stagedTotp.value = null;
    totpCode.value = "";
    resetStepUp();
    if (recoveryCodes.length) {
      recoveryCodesModal.value = recoveryCodes;
      await nextTick();
      focusFirstAction(recoveryDialogRef.value);
      return;
    }
    setNavigationBlocked(false);
    noticeMessage.value = mode === "remove" ? `已删除${twoFactorLabels[target]}。` : `已保存${twoFactorLabels[target]}。`;
    emit("refreshUser");
    await nextTick();
    totpHeadingRef.value?.focus();
  } catch (error) {
    const msg = error instanceof Error ? error.message : "操作失败";
    errorMessage.value = msg;
    fieldError.value = msg;
    invalidField.value = msg.includes("密码")
      ? "stepUpPassword"
      : msg.includes("当前身份验证器") || msg.includes("恢复码")
        ? "stepUpCode"
        : mode === "totpEnable" && msg.includes("验证码") ? "totpCode" : null;
    setNavigationBlocked(false);
    emit("refreshUser");
  } finally {
    busy.value = false;
  }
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
  resetStepUp();
  currentPassword.value = "";
  newPassword.value = "";
  clearErrors();
  await nextTick();
  lastSecurityTrigger?.focus();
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
.accountPage {
  min-height: 100dvh;
}

/* 顶部与官网一致：左侧品牌胶囊，右侧独立胶囊按钮（designSystem.md §11.2）。 */
.accountTopbar {
  position: sticky;
  top: 0;
  z-index: var(--uiZSticky);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  pointer-events: none;

  > * { pointer-events: auto; }
}

.topCapsule,
.topCapsuleButton {
  display: inline-flex;
  align-items: center;
  height: 40px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);
}

.topBrand {
  gap: var(--uiSpace8);
  padding: var(--uiSpace4) var(--uiSpace16) var(--uiSpace4) var(--uiSpace4);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;

  img {
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgFixedWhite);
  }

  &:hover { text-decoration: none; }
  &:focus-visible { border-radius: var(--uiRadiusFull); background: var(--uiBrandTintStrong); }
}

.topActions {
  display: flex;
  gap: var(--uiSpace8);
}

.topCapsuleButton {
  min-height: 40px;
  padding: 0 var(--uiSpace16);
  color: var(--uiTextPrimary);

  &:hover:not(:disabled) { background: var(--uiBgElevated); }
}

@media (prefers-reduced-transparency: reduce) {
  .topCapsule,
  .topCapsuleButton {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}

.accountHeaderCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace24);
  padding: var(--uiSpace24) var(--uiSpace4) var(--uiSpace8);
}

.accountHello {
  display: flex;
  align-items: center;
  gap: var(--uiSpace16);
  min-width: 0;

  > div {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  h1 {
    font-size: clamp(28px, 4.4vw, 44px);
    line-height: 1.12;
    letter-spacing: -0.02em;
    overflow-wrap: anywhere;
  }

  /* 句号是标题里唯一的品牌色（designSystem.md §2.3 大字展示）。 */
  em {
    color: var(--uiBrand);
    font-style: normal;
  }
}

.accountAvatar {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 56px;
  height: 56px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font-size: var(--uiFontHeading);
  font-weight: 600;
}

.accountMeta {
  overflow-wrap: anywhere;
}

.accountNav {
  align-self: flex-start;
  max-width: 100%;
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

.twoFactorList {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.stepUpFields {
  padding-top: var(--uiSpace4);
}

.stepUpFields legend {
  padding: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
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
  .accountNav {
    align-self: stretch;
  }

  .accountAvatar {
    width: 44px;
    height: 44px;
    font-size: var(--uiFontTitle);
  }
}

@media (max-width: 480px) {
  .entitlementStats {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>

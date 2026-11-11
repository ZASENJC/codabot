<template>
  <teleport to="body">
    <div
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="siteRebateDialogTitle"
      @click.self="requestClose"
      @keydown="handleDialogKeydown"
    >
      <div ref="dialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" data-tone="brand" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M10 13a5 5 0 0 0 7.07 0l1.41 -1.41a5 5 0 0 0 -7.07 -7.07l-1.41 1.41" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M14 11a5 5 0 0 0 -7.07 0l-1.41 1.41a5 5 0 0 0 7.07 7.07l1.41 -1.41" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="siteRebateDialogTitle">关联 Coda 账号领返利</h3>
          <p class="dialogSubtitle">{{ siteLabel }}{{ confirmedSiteUsername ? `（@${confirmedSiteUsername}）` : "" }} 站点登录状态保持不变，返利自动入账到 Coda 账号。</p>
          <button type="button" class="iconCloseButton" :disabled="busy" aria-label="关闭关联窗口" @click="requestClose">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>

        <div class="segmentedBar rebateModeSwitch" role="group" aria-label="关联方式">
          <button
            type="button"
            :class="{ activeSegment: mode === 'create' }"
            :aria-pressed="mode === 'create'"
            :disabled="busy || identityMismatch || !createAvailable"
            @click="switchMode('create')"
          >
            创建新 Coda 账号
          </button>
          <button
            type="button"
            :class="{ activeSegment: mode === 'bind' }"
            :aria-pressed="mode === 'bind'"
            :disabled="busy || identityMismatch || !captchaReady"
            @click="switchMode('bind')"
          >
            关联已有 Coda 账号
          </button>
        </div>

        <form v-if="mode === 'create'" :aria-busy="busy || sendingCode" @submit.prevent="submitCreate">
          <label>
            <span>Coda 用户名</span>
            <input
              v-model.trim="createUsername"
              autocomplete="username"
              required
              minlength="2"
              maxlength="32"
              :disabled="busy || identityMismatch"
              placeholder="2–32 位中英文、数字或 _ . -"
            />
          </label>
          <label>
            <span>邮箱</span>
            <input
              v-model.trim="createEmail"
              type="email"
              autocomplete="email"
              required
              :disabled="busy || sendingCode || identityMismatch"
              placeholder="用于接收验证码与找回账号"
            />
          </label>
          <div class="inlineRow codeRow">
            <label>
              <span>邮箱验证码</span>
              <input
                v-model.trim="createCode"
                inputmode="numeric"
                autocomplete="one-time-code"
                pattern="\d{6}"
                maxlength="6"
                required
                :disabled="busy || identityMismatch"
                placeholder="6 位数字"
              />
            </label>
            <button
              type="button"
              class="ghostButton"
              :disabled="busy || sendingCode || identityMismatch || !createEmail || !registerToken || !createAvailable"
              :aria-busy="sendingCode"
              @click="sendRegisterCode"
            >
              {{ sendingCode ? "发送中…" : "发送验证码" }}
            </button>
          </div>
          <label>
            <span>设置密码</span>
            <input
              v-model="createPassword"
              type="password"
              autocomplete="new-password"
              minlength="8"
              maxlength="128"
              required
              :disabled="busy || identityMismatch"
              placeholder="8–128 位密码"
            />
          </label>
          <p v-if="!createAvailable" class="fieldError">{{ createUnavailableHint }}</p>
          <turnstileBox
            v-if="captchaReady && !identityMismatch"
            :key="`${captchaIdentityKey(captcha, 'register')}-${turnstileKey}`"
            :captcha="captcha"
            action="register"
            @token="onRegisterToken"
            @failure="turnstileError = $event"
          />
          <p v-if="formError || turnstileError" class="fieldError" role="alert">{{ formError || turnstileError }}</p>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="requestClose">取消</button>
            <button v-if="identityMismatch || captchaChanged" type="button" class="primaryButton" @click="reloadPage">
              {{ captchaChanged ? "刷新页面加载新验证" : "刷新页面确认当前账号" }}
            </button>
            <button v-else type="submit" class="primaryButton" :disabled="createSubmitDisabled" :aria-busy="busy">
              {{ busy ? "正在创建…" : "创建并关联" }}
            </button>
          </div>
        </form>

        <form v-else :aria-busy="busy" @submit.prevent="submitBind">
          <label>
            <span>Coda 账号邮箱</span>
            <input
              v-model.trim="bindEmail"
              type="email"
              autocomplete="email"
              required
              :disabled="busy || identityMismatch"
              placeholder="已有 Coda 账号的登录邮箱"
            />
          </label>
          <label>
            <span>Coda 账号密码</span>
            <input
              v-model="bindPassword"
              type="password"
              autocomplete="current-password"
              required
              :disabled="busy || identityMismatch"
            />
          </label>
          <label>
            <span>双重验证码 / 恢复码（未开启可留空）</span>
            <input
              v-model.trim="bindTwoFactorCode"
              autocomplete="one-time-code"
              :disabled="busy || identityMismatch"
              placeholder="已开启双重验证时填写"
            />
          </label>
          <turnstileBox
            v-if="captchaReady && !identityMismatch"
            :key="`${captchaIdentityKey(captcha, 'login')}-${turnstileKey}`"
            :captcha="captcha"
            action="login"
            @token="onLoginToken"
            @failure="turnstileError = $event"
          />
          <p v-if="formError || turnstileError" class="fieldError" role="alert">{{ formError || turnstileError }}</p>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="busy" @click="requestClose">取消</button>
            <button v-if="identityMismatch || captchaChanged" type="button" class="primaryButton" @click="reloadPage">
              {{ captchaChanged ? "刷新页面加载新验证" : "刷新页面确认当前账号" }}
            </button>
            <button v-else type="submit" class="primaryButton" :disabled="bindSubmitDisabled" :aria-busy="busy">
              {{ busy ? "正在验证…" : "验证并关联" }}
            </button>
          </div>
        </form>

        <div v-if="noticeMessage" class="infoBanner" aria-live="polite">
          <span>{{ noticeMessage }}</span>
        </div>
      </div>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { ssoApi } from "./api";
import type { SiteRebateAccountStatus } from "./api";
import { captchaIdentityKey, type SsoPublicCaptcha } from "./turnstile";
import turnstileBox from "./turnstileBox.vue";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";

type LinkMode = "create" | "bind";

const props = defineProps<{
  initialMode: LinkMode;
  linkToken: string;
  siteUsername?: string;
  captcha: SsoPublicCaptcha;
  suggestedUsername: string;
  registrationEnabled?: boolean;
  siteLabel: string;
}>();

const emit = defineEmits<{
  close: [];
  linked: [status: SiteRebateAccountStatus];
}>();

// 固定弹窗打开时确认的原站点身份与服务端确认凭据，复核或提交时不再用最新会话刷新替换。
const confirmedLinkToken = props.linkToken.trim();
const confirmedSiteUsername = props.siteUsername?.trim() ?? "";

const dialogRef = ref<HTMLElement>();
const mode = ref<LinkMode>(props.initialMode);
const busy = ref(false);
const sendingCode = ref(false);
const identityMismatch = ref(false);
const captchaChanged = ref(false);
const formError = ref("");
const turnstileError = ref("");
const noticeMessage = ref("");
useAutoClear(noticeMessage, "");
const createUsername = ref("");
const createEmail = ref("");
const createCode = ref("");
const createPassword = ref("");
const bindEmail = ref("");
const bindPassword = ref("");
const bindTwoFactorCode = ref("");
const registerToken = ref("");
const loginToken = ref("");
const turnstileKey = ref(0);

const captchaReady = computed(() =>
  props.captcha.provider === "cap"
    ? Boolean(props.captcha.origin && props.captcha.siteKeys.login && props.captcha.siteKeys.register)
    : Boolean(props.captcha.siteKey),
);
const createAvailable = computed(() => captchaReady.value && Boolean(confirmedLinkToken) && props.registrationEnabled !== false);
const createUnavailableHint = computed(() => {
  if (props.registrationEnabled === false) return "公开注册暂未开放，请关联已有 Coda 账号。";
  if (!captchaReady.value) return "当前未配置人机验证，暂时无法创建账号。";
  return "";
});

function isEmail(value: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value);
}

const createSubmitDisabled = computed(() =>
  busy.value ||
  sendingCode.value ||
  identityMismatch.value ||
  !createAvailable.value ||
  !createUsername.value.trim() ||
  !isEmail(createEmail.value) ||
  !/^\d{6}$/.test(createCode.value) ||
  createPassword.value.length < 8 ||
  createPassword.value.length > 128 ||
  !registerToken.value,
);

const bindSubmitDisabled = computed(() =>
  busy.value ||
  identityMismatch.value ||
  !confirmedLinkToken ||
  !captchaReady.value ||
  !isEmail(bindEmail.value) ||
  !bindPassword.value ||
  !loginToken.value,
);

watch(() => props.captcha, () => {
  resetTokens();
});

function isSiteIdentityMismatch(error: unknown): boolean {
  return (error as { code?: unknown })?.code === "site_identity_mismatch";
}

function isCaptchaConfigChanged(error: unknown): boolean {
  return (error as { code?: unknown })?.code === "captcha_config_changed";
}

function markIdentityMismatch(error: unknown) {
  identityMismatch.value = true;
  createPassword.value = "";
  createCode.value = "";
  bindPassword.value = "";
  bindTwoFactorCode.value = "";
  noticeMessage.value = "";
  turnstileError.value = "";
  formError.value = error instanceof Error
    ? error.message
    : "当前登录的站点账号已变化，请刷新页面确认当前账号后再关联";
}

async function verifyOriginalSiteSession(): Promise<boolean> {
  if (!confirmedLinkToken) {
    markIdentityMismatch(new Error("站点账号确认凭据无效，请刷新页面确认当前账号后再关联"));
    return false;
  }
  const latest = await ssoApi.siteRebateStatus(confirmedLinkToken);
  if (latest.linkedCoda) {
    emit("linked", latest);
    return false;
  }
  return true;
}

function reloadPage() {
  window.location.reload();
}

function onRegisterToken(token: string) {
  registerToken.value = token;
  if (token) turnstileError.value = "";
}

function onLoginToken(token: string) {
  loginToken.value = token;
  if (token) turnstileError.value = "";
}

function resetTokens() {
  registerToken.value = "";
  loginToken.value = "";
  turnstileError.value = "";
  turnstileKey.value += 1;
}

function switchMode(next: LinkMode) {
  if (busy.value || identityMismatch.value || mode.value === next) return;
  mode.value = next;
  formError.value = "";
  turnstileError.value = "";
  noticeMessage.value = "";
  resetTokens();
}

function requestClose() {
  if (busy.value) return;
  emit("close");
}

function handleDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, requestClose);
}

async function sendRegisterCode() {
  if (busy.value || sendingCode.value || identityMismatch.value) return;
  formError.value = "";
  noticeMessage.value = "";
  if (!createAvailable.value) {
    formError.value = createUnavailableHint.value;
    return;
  }
  if (!isEmail(createEmail.value)) {
    formError.value = "请输入有效的邮箱地址";
    return;
  }
  if (!registerToken.value) {
    formError.value = "请先完成人机验证";
    return;
  }
  sendingCode.value = true;
  try {
    if (!(await verifyOriginalSiteSession())) return;
    await ssoApi.sendCode({
      tenant_hint: "coda",
      email: createEmail.value,
      turnstileToken: registerToken.value,
    });
    noticeMessage.value = "验证码已发送，请查收邮箱（10 分钟内有效）。";
    resetTokens();
  } catch (error) {
    if (isSiteIdentityMismatch(error)) {
      markIdentityMismatch(error);
      return;
    }
    if (isCaptchaConfigChanged(error)) captchaChanged.value = true;
    formError.value = error instanceof Error ? error.message : "发送验证码失败";
    resetTokens();
  } finally {
    sendingCode.value = false;
  }
}

async function submitCreate() {
  if (createSubmitDisabled.value) return;
  busy.value = true;
  formError.value = "";
  try {
    const status = await ssoApi.createSiteRebateCoda({
      linkToken: confirmedLinkToken,
      username: createUsername.value.trim(),
      email: createEmail.value.trim(),
      verificationCode: createCode.value,
      password: createPassword.value,
      turnstileToken: registerToken.value,
    });
    emit("linked", status);
  } catch (error) {
    if (isSiteIdentityMismatch(error)) {
      markIdentityMismatch(error);
      return;
    }
    if (isCaptchaConfigChanged(error)) captchaChanged.value = true;
    formError.value = error instanceof Error ? error.message : "创建并关联失败";
    resetTokens();
  } finally {
    busy.value = false;
  }
}

async function submitBind() {
  if (bindSubmitDisabled.value) return;
  busy.value = true;
  formError.value = "";
  try {
    const twoFactorCode = bindTwoFactorCode.value.trim();
    const status = await ssoApi.bindSiteRebateCoda({
      linkToken: confirmedLinkToken,
      email: bindEmail.value.trim(),
      password: bindPassword.value,
      ...(twoFactorCode ? { twoFactorCode } : {}),
      turnstileToken: loginToken.value,
    });
    emit("linked", status);
  } catch (error) {
    if (isSiteIdentityMismatch(error)) {
      markIdentityMismatch(error);
      return;
    }
    if (isCaptchaConfigChanged(error)) captchaChanged.value = true;
    formError.value = error instanceof Error ? error.message : "验证并关联失败";
    resetTokens();
  } finally {
    busy.value = false;
  }
}

onMounted(() => {
  createUsername.value = props.suggestedUsername;
  void nextTick(() => focusFirstAction(dialogRef.value));
  void verifyOriginalSiteSession().catch(error => {
    if (isSiteIdentityMismatch(error)) {
      markIdentityMismatch(error);
    }
  });
});
</script>

<style lang="scss" scoped>
.rebateModeSwitch {
  width: 100%;
}

.codeRow {
  align-items: flex-end;

  > button {
    flex: 0 0 auto;
    white-space: nowrap;
  }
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

@media (max-width: 640px) {
  .codeRow {
    flex-direction: column;
    align-items: stretch;
  }

  .codeRow > button {
    width: 100%;
  }

  .dialogSurface form > .buttonRow > button {
    min-height: 44px;
  }
}
</style>

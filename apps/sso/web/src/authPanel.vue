<template>
  <authStage :title="titleText" :lead="leadText" titleId="ssoAuthTitle">

      <div v-if="errorMessage" class="errorBanner" role="alert">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
          <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span>{{ errorMessage }}</span>
        <button v-if="captchaConfigChanged" type="button" class="ghostButton bannerReloadBtn" @click="reloadPage">刷新页面</button>
      </div>

      <div v-if="noticeMessage" class="successBanner" aria-live="polite">
        <span>{{ noticeMessage }}</span>
      </div>

      <form v-if="challenge" @submit.prevent="submitVerify">
        <label v-if="challenge.methods.length > 1">
          <span>验证方式</span>
          <select v-model="verifyMethod" :disabled="formLocked" @change="clearMessages">
            <option v-for="m in challenge.methods" :key="m.id" :value="m.id">{{ m.label }}</option>
          </select>
        </label>
        <p v-if="verifyMethod === 'passkey'" class="mutedText">
          使用当前设备或密码管理器中已绑定的通行密钥完成身份验证。
        </p>
        <label v-else>
          <span>{{ verifyMethod === "recovery" ? "恢复码" : "验证码" }}</span>
          <input
            v-model="verifyCode"
            dir="ltr"
            autocomplete="one-time-code"
            required
            :disabled="formLocked"
            :aria-invalid="invalidField === 'verifyCode'"
            :aria-describedby="invalidField === 'verifyCode' ? 'fieldErrVerify' : undefined"
            :placeholder="verifyMethod === 'recovery' ? '输入一次性恢复码' : '输入身份验证器显示的 6 位数字'"
          />
          <span v-if="invalidField === 'verifyCode' && fieldError" id="fieldErrVerify" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <div class="buttonRow">
          <button type="button" :disabled="formLocked" @click="cancelChallenge">返回</button>
          <button type="submit" class="inkButton" :disabled="formLocked" :aria-busy="busy">
            {{ verifyMethod === "passkey" ? "使用通行密钥验证" : "验证并登录" }}
          </button>
        </div>
      </form>

      <form v-else-if="viewMode === 'reset' && selectedTenant === 'coda'" @submit.prevent="submitReset">
        <div class="inlineRow sendCodeRow">
          <label>
            <span>注册邮箱</span>
            <input
              v-model="email"
              type="email"
              dir="ltr"
              autocomplete="email"
              required
              :disabled="formLocked"
              :aria-invalid="invalidField === 'email'"
              :aria-describedby="invalidField === 'email' ? 'fieldErrResetEmail' : undefined"
              placeholder="name@example.com"
            />
            <span v-if="invalidField === 'email' && fieldError" id="fieldErrResetEmail" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <button type="button" :disabled="formLocked || !email.trim()" :aria-busy="sendingCode" @click="handleSendResetCode">
            发送验证码
          </button>
        </div>
        <label>
          <span>邮箱验证码</span>
          <input
            v-model="verificationCode"
            dir="ltr"
            autocomplete="one-time-code"
            required
            :disabled="formLocked"
            :aria-invalid="invalidField === 'code'"
            :aria-describedby="invalidField === 'code' ? 'fieldErrResetCode' : undefined"
            placeholder="6 位数字验证码"
          />
          <span v-if="invalidField === 'code' && fieldError" id="fieldErrResetCode" class="fieldError">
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
            v-model="password"
            type="password"
            dir="ltr"
            autocomplete="new-password"
            required
            minlength="8"
            maxlength="128"
            :disabled="formLocked"
            :aria-invalid="invalidField === 'password'"
            :aria-describedby="invalidField === 'password' ? 'fieldErrResetPwd' : undefined"
            placeholder="8–128 位新密码"
          />
          <span v-if="invalidField === 'password' && fieldError" id="fieldErrResetPwd" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <turnstileBox
          v-if="activeCaptcha"
          :key="`${selectedTenant}:${captchaIdentityKey(activeCaptcha, 'resetPassword')}:${turnstileKey}`"
          :captcha="activeCaptcha"
          action="resetPassword"
          @token="onTurnstileToken"
          @failure="errorMessage = $event"
        />
        <div class="buttonRow">
          <button type="button" :disabled="formLocked" @click="switchView('login')">返回登录</button>
          <button type="submit" class="inkButton" :disabled="formLocked" :aria-busy="busy">重置密码</button>
        </div>
      </form>

      <form v-else-if="viewMode === 'register'" @submit.prevent="submitRegister">
        <label>
          <span>用户名</span>
          <input
            v-model="username"
            dir="ltr"
            autocomplete="username"
            required
            :disabled="formLocked"
            :aria-invalid="invalidField === 'username'"
            :aria-describedby="invalidField === 'username' ? 'fieldErrRegUser' : undefined"
            placeholder="2–32 位用户名"
          />
          <span v-if="invalidField === 'username' && fieldError" id="fieldErrRegUser" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <div v-if="currentOptions?.emailVerification || selectedTenant === 'coda'" class="inlineRow sendCodeRow">
          <label>
            <span>邮箱</span>
            <input
              v-model="email"
              type="email"
              dir="ltr"
              autocomplete="email"
              required
              :disabled="formLocked"
              :aria-invalid="invalidField === 'email'"
              :aria-describedby="invalidField === 'email' ? 'fieldErrRegEmail' : undefined"
              placeholder="name@example.com"
            />
            <span v-if="invalidField === 'email' && fieldError" id="fieldErrRegEmail" class="fieldError">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              <span>{{ fieldError }}</span>
            </span>
          </label>
          <button type="button" :disabled="formLocked || !email.trim()" :aria-busy="sendingCode" @click="handleSendRegisterCode">
            发送验证码
          </button>
        </div>
        <label v-if="currentOptions?.emailVerification || selectedTenant === 'coda'">
          <span>邮箱验证码</span>
          <input
            v-model="verificationCode"
            dir="ltr"
            autocomplete="one-time-code"
            required
            :disabled="formLocked"
            :aria-invalid="invalidField === 'code'"
            :aria-describedby="invalidField === 'code' ? 'fieldErrRegCode' : undefined"
            placeholder="输入邮箱验证码"
          />
          <span v-if="invalidField === 'code' && fieldError" id="fieldErrRegCode" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <label>
          <span>密码</span>
          <input
            v-model="password"
            type="password"
            dir="ltr"
            autocomplete="new-password"
            required
            minlength="8"
            maxlength="128"
            :disabled="formLocked"
            :aria-invalid="invalidField === 'password'"
            :aria-describedby="invalidField === 'password' ? 'fieldErrRegPwd' : undefined"
            placeholder="设置登录密码"
          />
          <span v-if="invalidField === 'password' && fieldError" id="fieldErrRegPwd" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <turnstileBox
          v-if="activeCaptcha"
          :key="`${selectedTenant}:${captchaIdentityKey(activeCaptcha, 'register')}:${turnstileKey}`"
          :captcha="activeCaptcha"
          action="register"
          @token="onTurnstileToken"
          @failure="errorMessage = $event"
        />
        <div class="buttonRow">
          <button type="button" :disabled="formLocked" @click="switchView('login')">已有账号登录</button>
          <button type="submit" class="inkButton" :disabled="formLocked" :aria-busy="busy">注册账号</button>
        </div>
      </form>

      <div v-else-if="currentOptions?.federatedLogin" class="buttonRow federatedRow">
        <button
          type="button"
          class="inkButton"
          :disabled="formLocked || !currentTenant?.available"
          :aria-busy="busy"
          @click="startFederatedLogin()"
        >
          前往{{ currentTenant?.label }}登录
        </button>
      </div>

      <form v-else @submit.prevent="submitLogin">
        <label>
          <span>{{ selectedTenant === 'coda' ? '邮箱' : '用户名或邮箱' }}</span>
          <input
            v-model="username"
            :type="selectedTenant === 'coda' ? 'email' : 'text'"
            dir="ltr"
            autocomplete="username"
            required
            :disabled="formLocked || !currentTenant?.available"
            :aria-invalid="invalidField === 'username'"
            :aria-describedby="invalidField === 'username' ? 'fieldErrLoginUser' : undefined"
          />
          <span v-if="invalidField === 'username' && fieldError" id="fieldErrLoginUser" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <label>
          <span>密码</span>
          <input
            v-model="password"
            type="password"
            dir="ltr"
            autocomplete="current-password"
            required
            :disabled="formLocked || !currentTenant?.available"
            :aria-invalid="invalidField === 'password'"
            :aria-describedby="invalidField === 'password' ? 'fieldErrLoginPwd' : undefined"
          />
          <span v-if="invalidField === 'password' && fieldError" id="fieldErrLoginPwd" class="fieldError">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ fieldError }}</span>
          </span>
        </label>
        <turnstileBox
          v-if="activeCaptcha"
          :key="`${selectedTenant}:${captchaIdentityKey(activeCaptcha, 'login')}:${turnstileKey}`"
          :captcha="activeCaptcha"
          action="login"
          @token="onTurnstileToken"
          @failure="errorMessage = $event"
        />
        <div class="buttonRow">
          <button v-if="selectedTenant === 'coda'" type="button" :disabled="formLocked" @click="switchView('reset')">找回密码</button>
          <button v-if="currentOptions?.registration" type="button" :disabled="formLocked" @click="switchView('register')">注册新账号</button>
          <button type="submit" class="inkButton" :disabled="formLocked || !currentTenant?.available" :aria-busy="busy">登录</button>
        </div>
      </form>

      <section v-if="!challenge && viewMode === 'login' && otherTenants.length" class="otherTenants" aria-labelledby="otherTenantsTitle">
        <p id="otherTenantsTitle" class="otherTenantsTitle">其他账号登录</p>
        <div class="otherTenantsList">
          <button
            v-for="item in otherTenants"
            :key="item.id"
            type="button"
            :disabled="formLocked || !item.available"
            @click="chooseTenant(item)"
          >
            {{ item.available ? item.label : `${item.label}（暂时不可用）` }}
          </button>
        </div>
        <button
          v-if="otherTenants.some(item => !item.available)"
          type="button"
          class="ghostButton retryTenants"
          :disabled="formLocked || refreshingTenants"
          :aria-busy="refreshingTenants"
          @click="$emit('refreshTenants')"
        >
          重新检测站点
        </button>
      </section>
  </authStage>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { TenantId } from "@coda/identity/types";
import { ssoApi } from "./api";
import type { SsoTenantEntry } from "./api";
import { useAutoClear } from "./dialogFocus";
import { getPasskeyAssertion, isPasskeySupported, type PasskeyServerRequestOptions } from "./passkeyClient";
import { captchaIdentityKey, resolveActiveCaptcha } from "./turnstile";
import turnstileBox from "./turnstileBox.vue";
import authStage from "./authStage.vue";

const props = defineProps<{
  tenants: SsoTenantEntry[];
  initialTenant: TenantId;
  refreshingTenants: boolean;
}>();

const emit = defineEmits<{
  authenticated: [];
  refreshTenants: [];
}>();

const selectedTenant = ref<TenantId>(props.initialTenant);
const viewMode = ref<"login" | "register" | "reset">("login");
const username = ref("");
const email = ref("");
const password = ref("");
const verificationCode = ref("");
const turnstileToken = ref("");
const turnstileKey = ref(0);
const challenge = ref<{ methods: { id: string; label: string }[]; passkey?: PasskeyServerRequestOptions } | null>(null);
const verifyMethod = ref("");
const verifyCode = ref("");
const busy = ref(false);
const sendingCode = ref(false);
// 跳转登录回调失败时服务端只带回固定错误码。
const federationErrors: Record<string, string> = {
  cancelled: "已取消登录",
  expired: "登录已超时，请重新登录",
  rejected: "账号未通过站点核验，请确认账号状态后重试",
  failed: "站点登录暂时不可用，请稍后再试",
};
const errorMessage = ref(federationErrors[new URLSearchParams(window.location.search).get("federation_error") ?? ""] ?? "");
const noticeMessage = ref("");
useAutoClear(errorMessage, "");
useAutoClear(noticeMessage, "");
const invalidField = ref<"username" | "email" | "password" | "code" | "verifyCode" | null>(null);
const fieldError = ref("");
const captchaConfigChanged = ref(false);
watch(errorMessage, value => {
  if (!value) captchaConfigChanged.value = false;
});

const formLocked = computed(() => busy.value || sendingCode.value);

watch(() => props.initialTenant, value => {
  selectedTenant.value = value;
});

const currentTenant = computed(() => props.tenants.find(item => item.id === selectedTenant.value));
const currentOptions = computed(() => currentTenant.value?.options ?? null);
const activeCaptcha = computed(() => resolveActiveCaptcha(currentOptions.value));
const otherTenants = computed(() => props.tenants.filter(item => item.id !== selectedTenant.value));

watch(activeCaptcha, () => {
  turnstileToken.value = "";
});

// 进入时选中跳转登录渠道就直接跳走，不展示中间页；回调失败带回错误码时停在本页，避免循环跳转。
let federationTried = Boolean(errorMessage.value);
watch(currentTenant, tenant => {
  if (federationTried || !tenant?.available || !tenant.options?.federatedLogin) return;
  federationTried = true;
  void startFederatedLogin(true);
}, { immediate: true });

const titleText = computed(() => {
  if (challenge.value) return "双重验证";
  if (viewMode.value === "register") return "创建账号";
  if (viewMode.value === "reset") return "重置密码";
  return selectedTenant.value === "coda" ? "登录 Coda Bot" : `登录${currentTenant.value?.label ?? ""}`;
});

const leadText = computed(() => {
  if (challenge.value) return "再确认一次是你本人。";
  if (viewMode.value === "register") return "一个账号通用于桌面版、手机与线上 Web。";
  if (viewMode.value === "reset") return "验证邮箱后设置新密码。";
  return selectedTenant.value === "coda" ? "一个账号，桌面版、手机与线上 Web 通用。" : "使用该站点的账号登录。";
});

function onTurnstileToken(token: string) {
  turnstileToken.value = token;
  if (token && (errorMessage.value.includes("人机验证") || errorMessage.value.includes("安全验证"))) {
    errorMessage.value = "";
  }
}

// 令牌未就绪时返回 null：不提交，也不重建验证组件，避免打断正在进行的验证。
function consumeTurnstileToken(): string | null {
  if (!activeCaptcha.value) return "";
  const token = turnstileToken.value;
  if (!token) {
    errorMessage.value = "请先完成上方人机验证";
    return null;
  }
  turnstileToken.value = "";
  turnstileKey.value += 1;
  return token;
}

function clearMessages() {
  errorMessage.value = "";
  noticeMessage.value = "";
  invalidField.value = null;
  fieldError.value = "";
  captchaConfigChanged.value = false;
}

function reloadPage() {
  window.location.reload();
}

function assignError(err: unknown, defaultField?: "username" | "email" | "password" | "code" | "verifyCode") {
  const msg = err instanceof Error ? err.message : "操作失败";
  errorMessage.value = msg;
  if ((err as { code?: unknown })?.code === "captcha_config_changed") {
    captchaConfigChanged.value = true;
    invalidField.value = null;
    fieldError.value = "";
    return;
  }
  captchaConfigChanged.value = false;
  if (msg.includes("验证码") || msg.includes("恢复码")) {
    invalidField.value = challenge.value ? "verifyCode" : "code";
    fieldError.value = msg;
  } else if (msg.includes("密码")) {
    invalidField.value = "password";
    fieldError.value = msg;
  } else if (msg.includes("邮箱")) {
    invalidField.value = viewMode.value === "login" ? "username" : "email";
    fieldError.value = msg;
  } else if (msg.includes("用户名")) {
    invalidField.value = "username";
    fieldError.value = msg;
  } else if (defaultField) {
    invalidField.value = defaultField;
    fieldError.value = msg;
  }
}

function selectTenant(tenant: TenantId) {
  if (formLocked.value || selectedTenant.value === tenant) return;
  selectedTenant.value = tenant;
  viewMode.value = "login";
  challenge.value = null;
  username.value = "";
  email.value = "";
  password.value = "";
  verificationCode.value = "";
  consumeTurnstileToken();
  clearMessages();
}

// 站点跳转登录的渠道点击即走，其余渠道切换到对应的账密表单。
function chooseTenant(item: SsoTenantEntry) {
  selectTenant(item.id);
  if (item.options?.federatedLogin) void startFederatedLogin();
}

function switchView(next: "login" | "register" | "reset") {
  if (formLocked.value) return;
  viewMode.value = next;
  password.value = "";
  verificationCode.value = "";
  consumeTurnstileToken();
  clearMessages();
}

function cancelChallenge() {
  if (formLocked.value) return;
  challenge.value = null;
  verifyCode.value = "";
  clearMessages();
}

async function handleSendRegisterCode() {
  if (formLocked.value) return;
  clearMessages();
  const token = consumeTurnstileToken();
  if (token === null) return;
  sendingCode.value = true;
  const targetTenant = selectedTenant.value;
  const targetEmail = email.value.trim();
  try {
    await ssoApi.sendCode({
      tenant_hint: targetTenant,
      email: targetEmail,
      ...(token ? { turnstileToken: token } : {}),
    });
    noticeMessage.value = "验证码已发送，请查收邮箱（10 分钟内有效）。";
  } catch (error) {
    assignError(error, "email");
  } finally {
    sendingCode.value = false;
  }
}

async function handleSendResetCode() {
  if (formLocked.value) return;
  clearMessages();
  const token = consumeTurnstileToken();
  if (token === null) return;
  sendingCode.value = true;
  const targetEmail = email.value.trim();
  try {
    await ssoApi.sendResetCode({
      email: targetEmail,
      ...(token ? { turnstileToken: token } : {}),
    });
    noticeMessage.value = "验证码已发送，请查收邮箱。";
  } catch (error) {
    assignError(error, "email");
  } finally {
    sendingCode.value = false;
  }
}

async function submitLogin() {
  if (formLocked.value) return;
  clearMessages();
  const token = consumeTurnstileToken();
  if (token === null) return;
  busy.value = true;
  const targetTenant = selectedTenant.value;
  const targetUser = username.value.trim();
  const targetPwd = password.value;
  try {
    const reply = await ssoApi.login({
      tenant_hint: targetTenant,
      username: targetUser,
      password: targetPwd,
      ...(token ? { turnstileToken: token } : {}),
    });
    if (reply.kind === "challenge") {
      challenge.value = { methods: reply.methods, passkey: reply.passkey };
      // 通行密钥排在最前；浏览器不支持时默认改用身份验证器或恢复码。
      verifyMethod.value = reply.methods.find(m => m.id !== "passkey" || isPasskeySupported())?.id ?? "recovery";
      verifyCode.value = "";
      return;
    }
    emit("authenticated");
  } catch (error) {
    assignError(error, "password");
  } finally {
    busy.value = false;
  }
}

async function startFederatedLogin(replace = false) {
  const tenant = selectedTenant.value;
  if (formLocked.value || tenant === "coda") return;
  clearMessages();
  busy.value = true;
  try {
    const { authorizationUrl } = await ssoApi.startFederatedLogin({ tenant_hint: tenant, returnQuery: window.location.search });
    // 保持忙碌态直到页面跳走。
    if (replace) window.location.replace(authorizationUrl);
    else window.location.assign(authorizationUrl);
  } catch (error) {
    assignError(error);
    busy.value = false;
  }
}

async function submitVerify() {
  if (formLocked.value) return;
  clearMessages();
  busy.value = true;
  try {
    let code = verifyCode.value.trim();
    if (verifyMethod.value === "passkey") {
      if (!challenge.value?.passkey) {
        throw new Error("未获取到通行密钥挑战参数，请返回重新登录");
      }
      code = await getPasskeyAssertion(challenge.value.passkey);
    }
    const reply = await ssoApi.verify({
      tenant_hint: selectedTenant.value,
      method: verifyMethod.value,
      code,
    });
    if (reply.kind === "authenticated") {
      challenge.value = null;
      emit("authenticated");
    }
  } catch (error) {
    assignError(error, verifyMethod.value === "passkey" ? undefined : "verifyCode");
  } finally {
    busy.value = false;
  }
}

async function submitRegister() {
  if (formLocked.value) return;
  clearMessages();
  const token = consumeTurnstileToken();
  if (token === null) return;
  busy.value = true;
  const targetTenant = selectedTenant.value;
  const targetUser = username.value.trim();
  const targetEmail = email.value.trim();
  const targetCode = verificationCode.value.trim();
  const targetPwd = password.value;
  try {
    await ssoApi.register({
      tenant_hint: targetTenant,
      username: targetUser,
      password: targetPwd,
      ...(targetEmail ? { email: targetEmail } : {}),
      ...(targetCode ? { verificationCode: targetCode } : {}),
      ...(token ? { turnstileToken: token } : {}),
    });
    viewMode.value = "login";
    if (targetTenant === "coda") username.value = targetEmail;
    password.value = "";
    verificationCode.value = "";
    noticeMessage.value = "注册成功，请登录。";
  } catch (error) {
    assignError(error);
  } finally {
    busy.value = false;
  }
}

async function submitReset() {
  if (formLocked.value) return;
  clearMessages();
  busy.value = true;
  const targetEmail = email.value.trim();
  const targetCode = verificationCode.value.trim();
  const targetPwd = password.value;
  try {
    await ssoApi.resetPassword({
      email: targetEmail,
      code: targetCode,
      password: targetPwd,
    });
    viewMode.value = "login";
    username.value = targetEmail;
    password.value = "";
    verificationCode.value = "";
    noticeMessage.value = "密码已重置，请使用新密码登录。";
  } catch (error) {
    assignError(error, "code");
  } finally {
    busy.value = false;
  }
}
</script>

<style lang="scss" scoped>
.otherTenants {
  display: grid;
  gap: var(--uiSpace12);

  .otherTenantsTitle {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    &::before, &::after { content: ""; flex: 1; height: 1px; background: var(--uiBorderSubtle); }
  }

  .otherTenantsList {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(0, 1fr));
    gap: var(--uiSpace8);

    @media (max-width: 480px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }
}

.retryTenants {
  justify-self: center;
}

.bannerReloadBtn {
  flex-shrink: 0;
  margin-left: auto;
}

/* 表单主按钮铺满卡片宽度，次要操作在其下方居中。 */
form > .buttonRow {
  flex-direction: column-reverse;
  align-items: stretch;
  gap: var(--uiSpace8);

  > button {
    width: 100%;
    min-height: 44px;
  }

  > .primaryButton,
  > .inkButton {
    font-size: var(--uiFontBody);
  }

  > button:not(.primaryButton):not(.inkButton) {
    background: transparent;
    color: var(--uiTextSecondary);

    &:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
    // 本规则优先级高于全局 button:focus-visible，须在此补回键盘焦点底板。
    &:focus-visible:not(:disabled) { background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
  }
}

.federatedRow > button {
  width: 100%;
  min-height: 44px;
}

.sendCodeRow {
  align-items: flex-start;
}

.sendCodeRow > button {
  flex: 0 0 auto;
  margin-top: calc(var(--uiLineBodySm) + var(--uiSpace8));
  white-space: nowrap;
}

@media (max-width: 760px) {
  .sendCodeRow {
    align-items: stretch;
  }

  .sendCodeRow > button {
    margin-top: 0;
  }
}
</style>

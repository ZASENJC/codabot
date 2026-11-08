<template>
  <main class="ssoPage">
    <section v-if="mode === 'logout'" class="authCard" aria-labelledby="logoutConfirmTitle">
      <header>
        <p class="brandMark">Coda Bot</p>
        <h1 id="logoutConfirmTitle">确认退出登录</h1>
      </header>
      <p class="mutedText">退出后将关闭当前浏览器会话及关联授权令牌。</p>
      <div v-if="errorMessage" class="errorBanner" role="alert">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
          <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span>{{ errorMessage }}</span>
      </div>
      <div class="buttonRow">
        <button type="button" class="ghostButton" :disabled="busy" @click="$emit('cancelLogout')">取消</button>
        <button type="button" class="dangerButton" :disabled="busy" :aria-busy="busy" @click="confirmLogout">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M6 2.5H3.5V13.5H6M10.5 5L13.5 8L10.5 11M6.5 8H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <span>确认退出</span>
        </button>
      </div>
    </section>

    <section v-else-if="mode === 'select'" class="authCard" aria-labelledby="selectAccountTitle">
      <header>
        <p class="brandMark">Coda Bot</p>
        <h1 id="selectAccountTitle">选择登录账号</h1>
      </header>
      <p class="mutedText">此浏览器已登录以下账号</p>
      <div class="currentAccount">
        <span class="accountAvatar" aria-hidden="true">{{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}</span>
        <div class="accountSummary">
          <strong>{{ user.displayName || user.username }}</strong>
          <span>{{ user.email || user.username }} · {{ tenantLabel }}</span>
        </div>
      </div>
      <div v-if="errorMessage" class="errorBanner" role="alert">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
          <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span>{{ errorMessage }}</span>
      </div>
      <div class="buttonRow">
        <button type="button" class="ghostButton" :disabled="busy" :aria-busy="busy" @click="switchAccount">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M6 2.5H3.5V13.5H6M10.5 5L13.5 8L10.5 11M6.5 8H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <span>使用其他账号</span>
        </button>
        <button type="button" class="primaryButton" :disabled="busy" @click="$emit('continueAccount')">继续使用此账号</button>
      </div>
    </section>

    <section v-else class="authCard" aria-labelledby="consentTitle">
      <header>
        <p class="brandMark">Coda Bot</p>
        <h1 id="consentTitle">授权应用访问</h1>
      </header>

      <div v-if="errorMessage" class="errorBanner" role="alert">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
          <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span>{{ errorMessage }}</span>
      </div>

      <template v-if="info">
        <p class="mutedText">
          应用 <strong>{{ info.clientName }}</strong> 请求以当前账号（{{ user.displayName }}）登录并读取以下信息：
        </p>
        <ul class="scopeList">
          <li v-for="scope in info.scope" :key="scope" class="scopeItem">{{ scopeLabel(scope) }}</li>
        </ul>
        <div class="buttonRow">
          <button type="button" class="dangerButton" :disabled="busy" :aria-busy="busy" @click="decide('deny')">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>拒绝</span>
          </button>
          <button type="button" class="primaryButton" :disabled="busy" :aria-busy="busy" @click="decide('approve')">同意并继续</button>
        </div>
      </template>
    </section>
  </main>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { ssoApi } from "./api";
import type { SsoConsentInfo, SsoMe } from "./api";

const props = defineProps<{
  mode: "consent" | "logout" | "select";
  user: SsoMe;
  tenantLabel?: string;
  authorizeQuery: Record<string, string>;
  logoutTicket?: string;
}>();

const emit = defineEmits<{
  loggedOut: [];
  cancelLogout: [];
  continueAccount: [];
  switchedAccount: [];
}>();

const info = ref<SsoConsentInfo | null>(null);
const busy = ref(false);
const errorMessage = ref("");

function scopeLabel(scope: string): string {
  const map: Record<string, string> = {
    openid: "基本身份标识 (openid)",
    profile: "用户名与昵称 (profile)",
    email: "电子邮箱 (email)",
    offline_access: "离线令牌续期 (offline_access)",
    "coda.workbench": "线上工作台访问",
    "coda.gateway": "模型网关访问",
  };
  return map[scope] ?? scope;
}

function safeRedirect(target: string) {
  const parsed = new URL(target, window.location.origin);
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    throw new Error("跳转协议不安全");
  }
  window.location.replace(parsed.toString());
}

onMounted(async () => {
  if (props.mode !== "consent") return;
  busy.value = true;
  try {
    info.value = await ssoApi.oidcInfo(props.authorizeQuery);
    if (!info.value.mustPrompt && info.value.consented) {
      const result = await ssoApi.oidcConsent("approve", props.authorizeQuery);
      safeRedirect(result.redirectTo);
    }
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "读取授权信息失败";
  } finally {
    busy.value = false;
  }
});

async function decide(decision: "approve" | "deny") {
  errorMessage.value = "";
  busy.value = true;
  try {
    const result = await ssoApi.oidcConsent(decision, props.authorizeQuery);
    safeRedirect(result.redirectTo);
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "提交授权结果失败";
  } finally {
    busy.value = false;
  }
}

async function switchAccount() {
  errorMessage.value = "";
  busy.value = true;
  try {
    await ssoApi.logout();
    emit("switchedAccount");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "退出当前账号失败";
  } finally {
    busy.value = false;
  }
}

async function confirmLogout() {
  errorMessage.value = "";
  busy.value = true;
  try {
    const res = await ssoApi.logout(props.logoutTicket);
    if (res.redirectTo) {
      safeRedirect(res.redirectTo);
      return;
    }
    emit("loggedOut");
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : "退出登录失败";
  } finally {
    busy.value = false;
  }
}
</script>

<style lang="scss" scoped>
.currentAccount {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .accountAvatar {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 40px;
    height: 40px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
    font-weight: 600;
  }

  .accountSummary {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      line-height: var(--uiLineTitleSm);
      overflow-wrap: anywhere;
    }

    span {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      overflow-wrap: anywhere;
    }
  }
}

.scopeList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.scopeItem {
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;
}
</style>

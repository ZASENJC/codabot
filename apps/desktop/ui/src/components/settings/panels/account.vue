<template>
  <div class="accountPanel" :aria-busy="!loaded && busy">
    <input
      ref="avatarFileInput"
      type="file"
      class="avatarFileInput"
      accept="image/png,image/jpeg,image/webp,image/gif,.png,.jpg,.jpeg,.webp,.gif"
      @change="onAvatarFileChange"
    />
    <inlineAlert v-if="error" :title="error" type="error" showIcon />
    <inlineAlert v-if="notice" :title="notice" type="success" showIcon />

    <div v-if="!loaded && !error && busy" class="loadingState" role="status" aria-live="polite">
      <spinnerIcon class="loadingSpinner" :size="18" />
      <span class="loadingText">正在读取账号状态…</span>
    </div>

    <template v-else-if="loaded">
      <template v-if="enabled">
        <div class="authContent">
          <section v-if="user" class="accountInfo">
            <div class="userIdentity">
              <button
                type="button"
                class="userAvatar"
                :class="{ isEditable: canManageAvatar }"
                :disabled="busy || avatarSaving || !canManageAvatar"
                :title="canManageAvatar ? '点击上传或更换自定义头像' : undefined"
                aria-label="上传或更换自定义头像"
                @click="triggerAvatarUpload"
              >
                <img
                  v-if="customAvatarUrl"
                  class="avatarImage"
                  :src="customAvatarUrl"
                  alt=""
                  @error="clearBrokenAccountAvatar(customAvatarUrl)"
                />
                <span v-else aria-hidden="true">{{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}</span>
              </button>
              <div class="userSummary">
                <div class="userTitleRow">
                  <h3 class="userName">{{ user.displayName }}</h3>
                  <span class="settingTag">{{ tenantLabels[user.tenant ?? "coda"] }}</span>
                </div>
                <p class="userHandle">{{ user.username }}</p>
              </div>
            </div>
            <div class="accountActions">
              <actionButton v-if="canManageAvatar" variant="secondary" size="medium" compactTouch :loading="avatarSaving" :disabled="busy" @click="triggerAvatarUpload">
                <icon-upload v-if="!avatarSaving" :size="16" aria-hidden="true" />
                <span>{{ customAvatarUrl ? "更换头像" : "上传头像" }}</span>
              </actionButton>
              <actionButton v-if="canManageAvatar && customAvatarUrl" size="medium" compactTouch :disabled="busy || avatarSaving" @click="handleResetAvatar">
                <span>恢复默认头像</span>
              </actionButton>
              <actionButton size="medium" compactTouch :disabled="busy" @click="refreshStatus">
                <icon-refresh :size="16" aria-hidden="true" />
                <span>刷新状态</span>
              </actionButton>
              <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" @click="switchAccount">切换账号</actionButton>
              <actionButton variant="danger" size="medium" compactTouch :loading="busy" @click="logout">
                <icon-logout v-if="!busy" :size="16" aria-hidden="true" />
                <span>退出当前客户端</span>
              </actionButton>
            </div>
            <div v-if="entitlement" class="entitlementSummary">
              <div class="settingRow">
                <div class="settingRowText">
                  <span class="settingRowTitle">当前套餐</span>
                </div>
                <div class="settingRowControl">
                  <span class="entitlementValue">{{ entitlement.plan.name }} · {{ entitlement.status }}</span>
                </div>
              </div>
              <div class="settingRow">
                <div class="settingRowText">
                  <span class="settingRowTitle">{{ entitlement.quota ? "额度与模型" : "可用模型" }}</span>
                </div>
                <div class="settingRowControl">
                  <span class="entitlementValue">
                    <template v-if="entitlement.quota">
                      剩余 {{ entitlement.quota.remaining }} {{ entitlement.quota.unit }} ·
                    </template>
                    {{ entitlement.modelIds.length }} 个可用模型
                  </span>
                </div>
              </div>
              <div v-if="entitlement.manageUrl || entitlement.rechargeUrl" class="entitlementLinks">
                <a v-if="entitlement.manageUrl" class="linkBtn" :href="entitlement.manageUrl" target="_blank" rel="noopener noreferrer">
                  <span>安全设置</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
                <a v-if="entitlement.rechargeUrl" class="linkBtn" :href="entitlement.rechargeUrl" target="_blank" rel="noopener noreferrer">
                  <span>积分充值 / 钱包</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
              </div>
            </div>
          </section>
          <section v-else-if="pending" class="authorizationInfo">
            <div class="authHeader">
              <spinnerIcon class="loadingSpinner" :size="18" />
              <h3 class="authTitle" role="status">{{ pending.completing ? "正在完成本机登录" : "等待浏览器完成登录" }}</h3>
            </div>
            <p v-if="pending.completing" class="completionHint">浏览器已返回，正在验证账号并安全保存凭据。若系统请求确认，请在本机完成。</p>
            <div v-if="!pending.completing && pending.userCode" class="settingRow">
              <div class="settingRowText">
                <span class="settingRowTitle">设备验证码</span>
              </div>
              <div class="settingRowControl">
                <strong class="userCode">{{ pending.userCode }}</strong>
              </div>
            </div>
            <div v-if="!pending.completing && pending.verificationUri" class="entitlementLinks">
              <a class="linkBtn" :href="pending.verificationUri" target="_blank" rel="noopener noreferrer">
                <span>重新在浏览器打开授权链接</span>
                <icon-external-link :size="14" aria-hidden="true" />
              </a>
            </div>
            <div class="accountActions">
              <actionButton variant="ink" size="medium" compactTouch :loading="busy" @click="poll">检查登录结果</actionButton>
              <actionButton size="medium" compactTouch :disabled="busy" @click="logout">取消登录</actionButton>
            </div>
          </section>
          <section v-else class="loginEntry" aria-labelledby="loginEntryTitle">
            <div class="settingRow">
              <div class="codaIdentity">
                <img class="codaLogo" src="/favicon.svg" alt="" />
                <span id="loginEntryTitle" class="settingRowTitle">{{ tenantLabels.coda }}</span>
              </div>
              <div class="settingRowControl">
                <actionButton variant="ink" size="medium" compactTouch :loading="busy" @click="start">登录</actionButton>
              </div>
            </div>
            <div v-if="offlineEntry" class="offlineGroup">
              <div class="settingSubTitle">或离线使用</div>
              <actionButton variant="secondary" size="medium" compactTouch @click="openOfflineProviders">
                <icon-server-cog :size="16" aria-hidden="true" />
                <span>离线模式 · 自定义供应商</span>
              </actionButton>
            </div>
          </section>
        </div>
        <section v-if="canShowUsageActivity && !pending" class="usageActivitySection" aria-label="Token 活跃度">
          <div class="settingSubTitle">Token 活跃度</div>
          <tokenUsageActivity :visible="visible" :refreshKey="usageRefreshKey" @unavailable="usageUnavailable = $event" />
        </section>
      </template>
      <div v-else class="disabledAccount">
        <div class="statusBanner errorBanner" role="status">
          <span>此客户端尚未配置账号服务</span>
        </div>
        <div class="accountActions">
          <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" @click="load">重试连接</actionButton>
          <actionButton variant="secondary" size="medium" compactTouch @click="openOfflineProviders">配置离线自定义供应商</actionButton>
        </div>
        <section v-if="canShowUsageActivity" class="usageActivitySection" aria-label="Token 活跃度">
          <div class="settingSubTitle">Token 活跃度</div>
          <tokenUsageActivity :visible="visible" :refreshKey="usageRefreshKey" @unavailable="usageUnavailable = $event" />
        </section>
      </div>
    </template>
    <div v-else-if="!busy" class="disabledAccount">
      <div class="accountActions">
        <actionButton variant="secondary" size="medium" compactTouch @click="load">重新加载账号状态</actionButton>
        <actionButton variant="secondary" size="medium" compactTouch @click="openOfflineProviders">配置离线自定义供应商</actionButton>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import spinnerIcon from "@coda/ui/spinnerIcon";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import {
  IconExternalLink,
  IconLogout,
  IconRefresh,
  IconServerCog,
  IconUpload,
} from "@tabler/icons-vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import type { ClientLoginProgress } from "@coda/contracts/clientPolicy";
import { tenantLabels, type SiteEntitlement } from "@coda/identity/types";
import {
  clearBrokenAccountAvatar,
  refreshAccountAvatar,
  resetAccountAvatar,
  uploadAccountAvatar,
  useAccountAvatar,
} from "@/lib/accountAvatar";
import { accountCacheRevision, currentAccountScopeKey, markDesktopAccountInvalidated, peekDesktopAccount, selectSite, syncDesktopAccountSnapshot } from "@/lib/cloudClient";
import actionButton from "@coda/ui/actionButton";
import inlineAlert from "@coda/ui/inlineAlert";
import tokenUsageActivity from "./tokenUsageActivity.vue";

// offlineEntry：登录对话框里显示离线入口；设置中心的账号分类下方就是供应商，不再重复。
// showUsageActivity：仅在「设置 → 账号」中展示近一年 Token 活跃度热力图，紧凑登录弹窗不展示。
const { offlineEntry = false, showUsageActivity = false, visible = true } = defineProps<{
  offlineEntry?: boolean;
  showUsageActivity?: boolean;
  visible?: boolean;
}>();
const emit = defineEmits<{ authenticated: [user: IdentityUser]; openProviders: [] }>();
const usageRefreshKey = ref(0);
const usageUnavailable = ref(false);
const canShowUsageActivity = computed(() => showUsageActivity && !usageUnavailable.value);

function openOfflineProviders() {
  emit("openProviders");
  window.dispatchEvent(new CustomEvent("coda:open-providers"));
}
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const fetchRequest = Object.assign(
  (input: Parameters<typeof fetch>[0], init?: RequestInit) => fetch(input, { ...init, headers: { ...init?.headers, ...headers } }),
  { preconnect: fetch.preconnect },
) as typeof fetch;
const client = createIdentityClient(fetchRequest, "/api/desktop/account");

type Authorization = { verificationUri: string; userCode?: string; expiresAt: number };
type PendingLogin = Partial<Authorization> & { completing?: boolean };

const enabled = ref(false);
const user = ref<IdentityUser>();
const entitlement = ref<SiteEntitlement | null>(null);
const pending = ref<PendingLogin | null>(null);
const busy = ref(false);
const loaded = ref(false);
const error = ref("");
const notice = ref("");
const avatarFileInput = ref<HTMLInputElement | null>(null);
const avatarSaving = ref(false);
const customAvatarUrl = useAccountAvatar();
const canManageAvatar = computed(() => Boolean(user.value));

function triggerAvatarUpload() {
  if (busy.value || avatarSaving.value || !canManageAvatar.value) return;
  avatarFileInput.value?.click();
}

async function onAvatarFileChange(event: Event) {
  const input = event.target as HTMLInputElement | null;
  const file = input?.files?.[0];
  if (input) input.value = "";
  if (!file || busy.value || avatarSaving.value) return;
  error.value = "";
  notice.value = "";
  avatarSaving.value = true;
  try {
    await uploadAccountAvatar(file);
    if (!disposed) notice.value = "自定义头像已更新";
  } catch (cause) {
    if (!disposed) error.value = cause instanceof Error ? cause.message : "上传自定义头像失败";
  } finally {
    avatarSaving.value = false;
  }
}

async function handleResetAvatar() {
  if (busy.value || avatarSaving.value || !canManageAvatar.value) return;
  error.value = "";
  notice.value = "";
  avatarSaving.value = true;
  try {
    await resetAccountAvatar();
    if (!disposed) notice.value = "已恢复默认头像";
  } catch (cause) {
    if (!disposed) error.value = cause instanceof Error ? cause.message : "恢复默认头像失败";
  } finally {
    avatarSaving.value = false;
  }
}
let disposed = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let retryPoll = false;
let generation = 0;
let dispatchingOwnAuthEvent = false;

function emitAccountAuthenticated(signedIn = false) {
  dispatchingOwnAuthEvent = true;
  try {
    window.dispatchEvent(new CustomEvent("coda:account-authenticated", { detail: { signedIn } }));
  } finally {
    dispatchingOwnAuthEvent = false;
  }
}

function syncOwnSnapshot(account: Parameters<typeof syncDesktopAccountSnapshot>[0], revision?: number, scope?: string) {
  dispatchingOwnAuthEvent = true;
  try {
    syncDesktopAccountSnapshot(account, revision, scope);
  } finally {
    dispatchingOwnAuthEvent = false;
  }
}

async function request<T>(path: string, post = false, body: unknown = {}): Promise<T> {
  const response = await fetchRequest(`/api/desktop/account/${path}`, {
    method: post ? "POST" : "GET",
    cache: "no-store",
    signal: AbortSignal.timeout(30000),
    ...(post ? { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) } : {}),
  });
  const result = (await response.json().catch(() => null)) as { code?: number; data?: T; message?: string } | null;
  if (!response.ok || !result || (result.code !== 200 && response.status !== 201)) {
    throw Object.assign(new Error(result?.message || "账号请求未完成"), { status: response.status });
  }
  return result.data as T;
}

function schedule() {
  clearTimeout(timer);
  if (!disposed && pending.value) timer = setTimeout(poll, 2000);
}

async function perform(run: (generation: number) => Promise<void>) {
  if (busy.value || disposed) return;
  const current = generation;
  busy.value = true;
  error.value = "";
  notice.value = "";
  clearTimeout(timer);
  try {
    await run(current);
  } catch (cause) {
    if (current !== generation) return;
    if ((cause as { status?: number })?.status === 401) {
      clearAccount();
      markDesktopAccountInvalidated();
    }
    if (!disposed) {
      error.value = cause instanceof TypeError ? "暂时无法连接账号服务" : cause instanceof Error ? cause.message : "账号操作未完成";
    }
  } finally {
    if (current === generation) {
      busy.value = false;
      if (retryPoll && !disposed && !user.value) {
        retryPoll = false;
        void poll();
      } else {
        retryPoll = false;
        schedule();
      }
    }
  }
}

// 登录后一律是 Coda 账号。记着站点的只有还没失效的旧登录，退出后不再沿用。
function clearAccount() {
  user.value = undefined;
  entitlement.value = null;
  pending.value = null;
  selectSite("coda");
}

function signedInAs(authenticated: IdentityUser) {
  const tenant = authenticated.tenant ?? "coda";
  selectSite(tenant);
  return { ...authenticated, tenant };
}

async function loadEntitlement(current: number) {
  try {
    const result = await request<SiteEntitlement>("entitlement");
    if (current === generation) entitlement.value = result;
  } catch {
    if (current === generation) entitlement.value = null;
  }
}

async function readStatus(current: number) {
  const startRevision = accountCacheRevision();
  const startScope = currentAccountScopeKey();
  const result = await request<{
    enabled: boolean;
    origin: string;
    signedIn?: boolean;
    user?: IdentityUser;
    pending: Authorization | null;
  }>("status");
  if (current !== generation || startScope !== currentAccountScopeKey()) return;
  enabled.value = result.enabled;
  loaded.value = true;
  if (startRevision !== accountCacheRevision()) return showLatestAccount(current, result.pending);
  const currentUser = result.signedIn ? (result.user ?? await client.me()) : undefined;
  if (current !== generation || startScope !== currentAccountScopeKey()) return;
  if (startRevision !== accountCacheRevision()) return showLatestAccount(current, result.pending);
  if (currentUser) {
    pending.value = null;
    user.value = signedInAs(currentUser);
    syncOwnSnapshot({ enabled: result.enabled, signedIn: true, tenant: user.value.tenant, user: user.value }, accountCacheRevision(), startScope);
    await loadEntitlement(current);
  } else {
    clearAccount();
    pending.value = result.pending;
    syncOwnSnapshot({ enabled: result.enabled, signedIn: false }, accountCacheRevision(), startScope);
  }
}

// 读取期间别处已经登录或退出，以它记下的为准。
async function showLatestAccount(current: number, waiting: Authorization | null) {
  const latest = peekDesktopAccount();
  clearAccount();
  if (latest?.signedIn && latest.user) {
    user.value = signedInAs({ ...latest.user, tenant: latest.tenant });
    await loadEntitlement(current);
  } else {
    pending.value = waiting;
  }
}

function load() {
  return perform(async current => {
    await readStatus(current);
    void refreshAccountAvatar();
  });
}

function refreshStatus() {
  if (showUsageActivity) {
    usageUnavailable.value = false;
    usageRefreshKey.value += 1;
  }
  return load();
}

function start() {
  return perform(async current => {
    const result = await request<Authorization>("start", true);
    if (current !== generation) return;
    pending.value = result;
    openAuthorization(result.verificationUri);
  });
}

function openAuthorization(url?: string) {
  if (disposed || !url) return;
  window.open(url, "_blank", "noopener,noreferrer");
}

// 本机必须先退出当前账号才能发起新登录；授权页带 select_account，在浏览器的账号中心完成登录与人机验证。
function switchAccount() {
  return perform(async current => {
    const result = await client.logout();
    if (current !== generation) return;
    clearAccount();
    emitAccountAuthenticated();
    const authorization = await request<Authorization>("start", true);
    if (current !== generation) return;
    pending.value = authorization;
    openAuthorization(authorization.verificationUri);
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

function poll() {
  return perform(async current => {
    const result = await request<ClientLoginProgress & { user?: IdentityUser }>("poll", true);
    if (current !== generation) return;
    if (result.state === "pending") {
      pending.value = { ...pending.value, completing: result.completing === true };
      return;
    }
    if (result.state === "authenticated" && result.user) {
      retryPoll = false;
      const authenticated = signedInAs(result.user);
      user.value = authenticated;
      pending.value = null;
      notice.value = "客户端已登录";
      await loadEntitlement(current);
      if (current !== generation) return;
      emitAccountAuthenticated(true);
      syncOwnSnapshot({ enabled: true, signedIn: true, tenant: authenticated.tenant, user: authenticated });
      emit("authenticated", result.user);
    } else {
      pending.value = null;
      error.value = result.message || (result.state === "denied" ? "已拒绝登录" : "登录请求已失效，请重新发起");
    }
  });
}

function requestPoll() {
  if (disposed) return;
  if (busy.value) {
    retryPoll = true;
    return;
  }
  void poll();
}

function onAccountLogin(event: WindowEventMap["coda:account-login"]) {
  if (disposed || !event.detail) return;
  event.preventDefault();
  requestPoll();
}

function onWindowFocus() {
  if (!disposed && pending.value && document.visibilityState !== "hidden") requestPoll();
}

function onAccountAuthenticated() {
  if (disposed || dispatchingOwnAuthEvent) return;
  const hadUser = Boolean(user.value);
  generation += 1;
  clearTimeout(timer);
  retryPoll = false;
  busy.value = false;
  void perform(async current => {
    await readStatus(current);
    if (current === generation && !hadUser && user.value) notice.value = "客户端已登录";
  });
}

function onAccountInvalidated() {
  if (disposed || dispatchingOwnAuthEvent) return;
  generation += 1;
  clearTimeout(timer);
  retryPoll = false;
  busy.value = false;
  loaded.value = true;
  clearAccount();
}

function onAccountReplaced() {
  if (disposed || dispatchingOwnAuthEvent) return;
  const latest = peekDesktopAccount();
  if (!latest?.signedIn || !latest.user) return;
  generation += 1;
  clearTimeout(timer);
  retryPoll = false;
  busy.value = false;
  loaded.value = true;
  pending.value = null;
  entitlement.value = null;
  enabled.value = latest.enabled;
  user.value = signedInAs({ ...latest.user, tenant: latest.tenant });
  void loadEntitlement(generation);
}

function logout() {
  return perform(async current => {
    const result = await client.logout();
    if (current !== generation) return;
    clearAccount();
    emitAccountAuthenticated();
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

onMounted(() => {
  window.addEventListener("coda:account-login", onAccountLogin);
  window.addEventListener("coda:account-authenticated", onAccountAuthenticated);
  window.addEventListener("coda:account-scope-changed", onAccountAuthenticated);
  window.addEventListener("coda:account-replaced", onAccountReplaced);
  window.addEventListener("coda:account-invalidated", onAccountInvalidated);
  window.addEventListener("focus", onWindowFocus);
  document.addEventListener("visibilitychange", onWindowFocus);
  void load();
});

onBeforeUnmount(() => {
  disposed = true;
  generation++;
  clearTimeout(timer);
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:account-authenticated", onAccountAuthenticated);
  window.removeEventListener("coda:account-scope-changed", onAccountAuthenticated);
  window.removeEventListener("coda:account-replaced", onAccountReplaced);
  window.removeEventListener("coda:account-invalidated", onAccountInvalidated);
  window.removeEventListener("focus", onWindowFocus);
  document.removeEventListener("visibilitychange", onWindowFocus);
  user.value = undefined;
  entitlement.value = null;
  pending.value = null;
});
</script>

<style lang="scss" scoped>
.accountPanel {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  gap: var(--uiSpace16);
  width: 100%;
  min-width: 0;

  .avatarFileInput {
    display: none;
  }

  .avatarImage {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    border-radius: inherit;
  }

  .loadingState {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace24) 0;
    color: var(--uiTextSecondary);

    .loadingText {
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .loadingSpinner {
    flex-shrink: 0;
    color: var(--uiBrandText);
    animation: accountSpin 1s linear infinite;

    &.btnSpinner {
      color: currentColor;
    }
  }

  .authContent,
  .accountInfo,
  .authorizationInfo {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace12);
    width: 100%;
    min-width: 0;
  }

  .authHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    .authTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
    }
  }

  .userIdentity {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    min-width: 0;

    .userAvatar {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 40px;
      aspect-ratio: 1;
      padding: 0;
      border: 0;
      overflow: hidden;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);

      &.isEditable:not(:disabled) {
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          opacity: 0.86;
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
        }
      }

      &:disabled {
        cursor: default;
      }
    }

    .userSummary {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      .userTitleRow {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace8);

        .userName {
          margin: 0;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontTitle);
          font-weight: 600;
          line-height: var(--uiLineTitle);
          overflow-wrap: anywhere;
        }
      }

      .userHandle {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        overflow-wrap: anywhere;
      }
    }
  }

  .userCode {
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: var(--uiSpace2);
    font-variant-numeric: tabular-nums;
  }

  .entitlementSummary {
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;

    .entitlementValue {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-variant-numeric: tabular-nums;
      overflow-wrap: anywhere;
    }
  }

  .entitlementLinks {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8) var(--uiSpace16);
    padding-top: var(--uiSpace8);
  }

  .linkBtn {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding-inline: var(--uiSpace2);
    border-radius: var(--uiRadiusSm);
    color: var(--uiBrandText);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    text-decoration: none;

    &:hover {
      text-decoration: underline;
    }

    &:focus-visible {
      outline: 0;
      background: var(--uiFocusPlate);
      text-decoration: underline;
    }
  }

  .accountActions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .loginEntry {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    min-width: 0;

    .codaIdentity {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;

      .codaLogo {
        flex-shrink: 0;
        width: 24px;
        aspect-ratio: 1;
        border-radius: var(--uiRadiusSm);
      }
    }

    .offlineGroup {
      display: flex;
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace8);
      min-width: 0;
    }
  }

  .usageActivitySection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    width: 100%;
    min-width: 0;

    .settingSubTitle {
      margin: var(--uiSpace4) 0 0;
    }
  }

  .disabledAccount {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--uiSpace12);
    width: 100%;
    min-width: 0;
  }
}

@keyframes accountSpin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .accountPanel .loadingSpinner {
    animation: none;
  }
}

html.dark .accountPanel .channelSegment .segmentItem.active {
  background: var(--uiFillStrong);
  box-shadow: none;
}
.completionHint {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}
</style>

<template>
  <div class="accountPanel" :aria-busy="!loaded && busy">
    <el-alert v-if="error" :title="error" type="error" :closable="false" showIcon />
    <el-alert v-if="notice" :title="notice" type="success" :closable="false" showIcon />
    <div v-if="!loaded && !error && busy" class="loadingState" role="status" aria-live="polite">
      <span class="loadingBadge">
        <icon-loader-2 class="loadingSpinner" :size="22" aria-hidden="true" />
      </span>
      <p class="loadingText">正在读取账号状态…</p>
    </div>
    <template v-else-if="loaded">
      <template v-if="enabled">
        <div class="authContent">
          <section v-if="user" class="accountInfo">
            <div class="userCard">
              <div class="userIdentity">
                <span class="userAvatar" aria-hidden="true">{{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}</span>
                <div class="userSummary">
                  <div class="userTitleRow">
                    <h3>{{ user.displayName }}</h3>
                    <span class="tenantTag">{{ siteName(actualTenant) }}</span>
                  </div>
                  <p>{{ user.username }}</p>
                </div>
              </div>
              <div class="accountActions">
                <el-button text :disabled="busy" @click="load">
                  <icon-refresh :size="15" aria-hidden="true" />
                  <span>刷新状态</span>
                </el-button>
                <el-button :disabled="busy" @click="switchAccount(actualTenant)">切换账号</el-button>
                <el-button :loading="busy" @click="logout">退出当前客户端</el-button>
              </div>
            </div>
            <div v-if="entitlement" class="entitlementSummary">
              <div class="entitlementGrid">
                <div class="entitlementItem">
                  <span class="entitlementLabel">当前套餐</span>
                  <strong class="entitlementValue">{{ entitlement.plan.name }} · {{ entitlement.status }}</strong>
                </div>
                <div class="entitlementItem">
                  <span class="entitlementLabel">额度与模型</span>
                  <strong class="entitlementValue">
                    <template v-if="entitlement.quota">
                      剩余 {{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}
                    </template>
                    <template v-else>站点未提供额度信息</template>
                    · {{ entitlement.modelIds.length }} 个可用模型
                  </strong>
                </div>
              </div>
              <div v-if="entitlement.manageUrl || entitlement.rechargeUrl" class="entitlementLinks">
                <a v-if="entitlement.manageUrl" :href="entitlement.manageUrl" target="_blank" rel="noopener noreferrer">
                  <span>{{ actualTenant === "coda" ? "SSO 账户中心" : "站点控制台" }}</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
                <a v-if="entitlement.rechargeUrl" :href="entitlement.rechargeUrl" target="_blank" rel="noopener noreferrer">
                  <span>{{ actualTenant === "coda" ? "积分充值 / 钱包" : "前往站点充值" }}</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
              </div>
            </div>
          </section>
          <template v-else-if="pending">
            <div class="authHeader">
              <span class="authIcon" aria-hidden="true">
                <icon-loader-2 class="loadingSpinner" :size="20" />
              </span>
              <h3 class="authTitle">等待浏览器完成登录</h3>
            </div>
            <section class="authorizationInfo">
              <div class="pendingCard">
                <div v-if="pending.userCode" class="userCodeBox">
                  <span class="userCodeLabel">设备验证码</span>
                  <strong class="userCode">{{ pending.userCode }}</strong>
                </div>
                <a class="reopenLink" :href="pending.verificationUri" target="_blank" rel="noopener noreferrer">
                  <span>重新在浏览器打开授权链接</span>
                  <icon-external-link :size="15" aria-hidden="true" />
                </a>
              </div>
              <div class="accountActions pendingActions">
                <el-button type="primary" :loading="busy" @click="poll">检查登录结果</el-button>
                <el-button :disabled="busy" @click="logout">取消登录</el-button>
              </div>
            </section>
          </template>
          <section v-else class="loginEntry" aria-labelledby="loginEntryTitle">
            <div class="codaCard">
              <img class="codaLogo" src="/favicon.svg" alt="" />
              <h3 id="loginEntryTitle" class="loginTitle">{{ siteName("coda") }}</h3>
              <el-button class="codaLogin" type="primary" :loading="busy" :disabled="!codaSite?.available" @click="codaSite && quickLogin(codaSite)">
                {{ codaSite?.available ? "登录" : "暂时不可用" }}
              </el-button>
            </div>
            <div v-if="partnerSites.length" class="loginGroup">
              <p class="divider">其他账号登录</p>
              <div class="partnerSites" role="group" aria-label="其他账号登录">
                <button
                  v-for="site in partnerSites"
                  :key="site.id"
                  type="button"
                  class="partnerSite"
                  :disabled="busy || !site.available"
                  @click="quickLogin(site)"
                >
                  <span class="siteBadge" aria-hidden="true">
                    <img v-if="siteLogos[site.id]" :src="siteLogos[site.id]" alt="" />
                    <template v-else>{{ siteName(site.id).slice(0, 1) }}</template>
                  </span>
                  <span class="siteName">{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
                </button>
              </div>
            </div>
            <div class="loginGroup">
              <p class="divider">或离线使用</p>
              <button type="button" class="offlineProviderBtn" @click="openOfflineProviders">
                <span class="offlineBadge" aria-hidden="true">
                  <icon-server-cog :size="16" />
                </span>
                <span class="offlinePrimary">离线模式 · 自定义供应商</span>
                <icon-arrow-right class="offlineArrow" :size="16" aria-hidden="true" />
              </button>
            </div>
          </section>
        </div>
        <footer v-if="user" class="siteFooter">
          <p class="siteTitle">切换账号渠道</p>
          <div class="siteSwitcher" role="group" aria-label="切换站点">
            <el-button
              v-for="site in displaySites.filter(item => item.id !== actualTenant)"
              :key="site.id"
              class="siteSwitchBtn"
              :disabled="busy || !site.available"
              @click="changeSite(site.id)"
            >
              <span class="siteSwitchName">{{ siteName(site.id) }}</span>
              <span v-if="!site.available" class="siteUnavailable">暂时不可用</span>
            </el-button>
          </div>
        </footer>
      </template>
      <div v-else class="disabledAccount">
        <el-alert title="此客户端尚未配置账号服务" type="info" :closable="false" />
        <div class="disabledActions">
          <el-button :disabled="busy" @click="load">重试连接</el-button>
          <el-button type="primary" @click="openOfflineProviders">配置离线自定义供应商</el-button>
        </div>
      </div>
    </template>
    <div v-else-if="!busy" class="disabledAccount">
      <div class="disabledActions">
        <el-button @click="load">重新加载账号状态</el-button>
        <el-button type="primary" @click="openOfflineProviders">配置离线自定义供应商</el-button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconArrowRight, IconExternalLink, IconLoader2, IconRefresh, IconServerCog } from "@tabler/icons-vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import { tenantLabels, type SiteEntitlement, type TenantId } from "@coda/identity/types";
import { selectSite, selectedSite } from "@/lib/cloudClient";

const emit = defineEmits<{ authenticated: [user: IdentityUser]; openProviders: [] }>();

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

type Authorization = { verificationUri: string; userCode: string; expiresAt: number };
type SiteEntry = { id: TenantId; label: string; available: boolean };

const siteLogos: Partial<Record<TenantId, string>> = { coda: "/favicon.svg", siteA: "/aitreezLogo.png", siteB: "/xpeachLogo.png" };

const defaultSites: SiteEntry[] = [
  { id: "coda", label: tenantLabels.coda, available: true },
  { id: "siteA", label: tenantLabels.siteA, available: true },
  { id: "siteB", label: tenantLabels.siteB, available: true },
];

const sites = ref<SiteEntry[]>([]);
const siteId = ref<TenantId>("coda");
const enabled = ref(false);
const user = ref<IdentityUser>();
const entitlement = ref<SiteEntitlement | null>(null);
const pending = ref<Authorization | null>(null);
const busy = ref(false);
const loaded = ref(false);
const error = ref("");
const notice = ref("");
let disposed = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let retryPoll = false;
let generation = 0;

const displaySites = computed<SiteEntry[]>(() => (sites.value.length ? sites.value : defaultSites));
const actualTenant = computed<TenantId>(() => user.value?.tenant ?? siteId.value);
const codaSite = computed(() => displaySites.value.find(item => item.id === "coda"));
const partnerSites = computed(() => displaySites.value.filter(item => item.id !== "coda"));

function isValidSiteId(value: unknown): value is TenantId {
  return value === "coda" || value === "siteA" || value === "siteB";
}

function siteName(id: TenantId) {
  return tenantLabels[id] ?? id;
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
      clearSite();
      selectSite(siteId.value);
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

function clearSite() {
  user.value = undefined;
  entitlement.value = null;
  pending.value = null;
}

function syncAuthenticatedTenant(authenticatedUser: IdentityUser) {
  const resolved = isValidSiteId(authenticatedUser.tenant) ? authenticatedUser.tenant : siteId.value;
  siteId.value = resolved;
  selectSite(resolved);
  return resolved;
}

async function loadEntitlement(current: number, targetSiteId: TenantId) {
  try {
    const result = await request<SiteEntitlement>(`entitlement?${new URLSearchParams({ siteId: targetSiteId })}`);
    if (current === generation) entitlement.value = result;
  } catch {
    if (current === generation) entitlement.value = null;
  }
}

async function readStatus(current: number) {
  const result = await request<{
    enabled: boolean;
    origin: string;
    sites?: SiteEntry[];
    signedIn?: boolean;
    pending: Authorization | null;
  }>(`status?${new URLSearchParams({ siteId: siteId.value })}`);
  if (current !== generation) return;
  enabled.value = result.enabled;
  pending.value = result.pending;
  loaded.value = true;
  if (result.sites?.length) sites.value = result.sites;
  user.value = undefined;
  entitlement.value = null;
  const currentUser = result.signedIn ? await client.me(siteId.value) : undefined;
  if (current !== generation) return;
  user.value = currentUser;
  if (currentUser) {
    const tenant = syncAuthenticatedTenant(currentUser);
    await loadEntitlement(current, tenant);
  } else {
    selectSite(siteId.value);
  }
}

function load() {
  return perform(async current => {
    await readStatus(current);
  });
}

function resetSite() {
  generation++;
  clearTimeout(timer);
  retryPoll = false;
  clearSite();
  error.value = "";
  notice.value = "";
  busy.value = false;
}

function changeSite(value: TenantId) {
  if (user.value) return value === user.value.tenant ? undefined : switchAccount(value);
  if (value === siteId.value) return;
  resetSite();
  siteId.value = value;
  selectSite(value);
  return load();
}

async function quickLogin(site: SiteEntry) {
  if (busy.value || !site.available) return;
  if (site.id !== siteId.value) {
    resetSite();
    siteId.value = site.id;
    selectSite(site.id);
  }
  if (!busy.value && !disposed && !user.value) await start(site.id);
}

function start(targetSiteId: TenantId = siteId.value) {
  return perform(async current => {
    const result = await request<Authorization>("start", true, { siteId: targetSiteId });
    if (current !== generation) return;
    pending.value = result;
    if (!disposed) window.open(result.verificationUri, "_blank", "noopener,noreferrer");
  });
}

// 本机必须先退出当前账号才能发起新登录；授权页带 select_account，浏览器已有 SSO 会话时由用户确认或改用其他账号。
function switchAccount(targetSiteId: TenantId) {
  return perform(async current => {
    const result = await client.logout(actualTenant.value);
    if (current !== generation) return;
    clearSite();
    siteId.value = targetSiteId;
    selectSite(targetSiteId);
    window.dispatchEvent(new Event("coda:account-authenticated"));
    const authorization = await request<Authorization>("start", true, { siteId: targetSiteId });
    if (current !== generation) return;
    pending.value = authorization;
    if (!disposed) window.open(authorization.verificationUri, "_blank", "noopener,noreferrer");
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

function poll() {
  return perform(async current => {
    const result = await request<{ state: string; user?: IdentityUser; message?: string }>("poll", true, { siteId: siteId.value });
    if (current !== generation) return;
    if (result.state === "authenticated" && result.user) {
      retryPoll = false;
      user.value = result.user;
      pending.value = null;
      notice.value = "客户端已登录";
      const tenant = syncAuthenticatedTenant(result.user);
      await loadEntitlement(current, tenant);
      if (current !== generation) return;
      window.dispatchEvent(new Event("coda:account-authenticated"));
      emit("authenticated", result.user);
    } else if (result.state !== "pending") {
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
  const detail = event.detail;
  if (disposed || !detail || !isValidSiteId(detail.siteId)) return;
  event.preventDefault();
  if (detail.siteId !== siteId.value) {
    resetSite();
    siteId.value = detail.siteId;
    selectSite(detail.siteId);
  }
  requestPoll();
}

function onWindowFocus() {
  if (!disposed && pending.value && document.visibilityState !== "hidden") requestPoll();
}

function onAccountAuthenticated() {
  if (disposed) return;
  const next = selectedSite();
  if (next !== siteId.value) {
    resetSite();
    siteId.value = next;
  }
  if (!user.value) {
    if (busy.value) retryPoll = true;
    else {
      void perform(async current => {
        await readStatus(current);
        if (current === generation && user.value) notice.value = "客户端已登录";
      });
    }
  }
}

function logout() {
  return perform(async current => {
    const result = await client.logout(actualTenant.value);
    if (current !== generation) return;
    clearSite();
    selectSite(siteId.value);
    window.dispatchEvent(new Event("coda:account-authenticated"));
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

onMounted(() => {
  siteId.value = selectedSite();
  window.addEventListener("coda:account-login", onAccountLogin);
  window.addEventListener("coda:account-authenticated", onAccountAuthenticated);
  window.addEventListener("focus", onWindowFocus);
  document.addEventListener("visibilitychange", onWindowFocus);
  void load();
});

onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(timer);
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:account-authenticated", onAccountAuthenticated);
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
  gap: 16px;
  width: 100%;
  min-height: 200px;

  > .el-alert {
    width: 100%;
    flex-shrink: 0;
    max-height: 76px;
    border-radius: var(--uiRadiusMd);
    overflow-y: auto;
  }

  .loadingState {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    min-height: 220px;
    padding: 24px 16px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .loadingBadge {
      display: grid;
      place-items: center;
      width: 44px;
      height: 44px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    .loadingText {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .loadingSpinner {
    animation: accountSpin 1s linear infinite;
  }

  .authContent {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 16px;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
  }

  .authHeader {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 14px 16px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .authIcon {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 40px;
      height: 40px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    .authTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);
    }
  }

  .accountInfo,
  .authorizationInfo {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 14px;
    width: 100%;

    p {
      margin: 0;
      line-height: 1.6;
    }
  }

  .userCard {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 14px;
    padding: 16px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .userIdentity {
      display: flex;
      align-items: center;
      gap: 12px;
      min-width: 0;

      .userAvatar {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 42px;
        height: 42px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontTitle);
        font-weight: 600;
      }

      .userSummary {
        display: flex;
        flex-direction: column;
        gap: 4px;
        min-width: 0;

        .userTitleRow {
          display: flex;
          align-items: center;
          flex-wrap: wrap;
          gap: 8px;

          h3 {
            margin: 0;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontTitle);
            font-weight: 600;
            line-height: var(--uiLineTitle);
          }

          .tenantTag {
            display: inline-flex;
            align-items: center;
            padding: 2px 8px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            line-height: var(--uiLineCaption);
          }
        }

        p {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          overflow-wrap: anywhere;
        }
      }
    }
  }

  .pendingCard {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 12px;
    padding: 16px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .userCodeBox {
      display: flex;
      flex-direction: column;
      gap: 4px;

      .userCodeLabel {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }

      .userCode {
        color: var(--uiTextPrimary);
        font-size: 24px;
        font-weight: 600;
        letter-spacing: 3px;
        font-variant-numeric: tabular-nums;
      }
    }

    .reopenLink {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      color: var(--uiBrandText);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      text-decoration: none;

      &:hover {
        text-decoration: underline;
      }
    }
  }

  .entitlementSummary {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 100%;
    padding: 16px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .entitlementGrid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
      gap: 12px;

      .entitlementItem {
        display: flex;
        flex-direction: column;
        gap: 4px;
        padding: 10px 12px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);

        .entitlementLabel {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }

        .entitlementValue {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
          font-variant-numeric: tabular-nums;
        }
      }
    }

    .entitlementLinks {
      display: flex;
      flex-wrap: wrap;
      gap: 10px;

      a {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        padding: 6px 12px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiBrandText);
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        text-decoration: none;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillStrong);
        }
      }
    }
  }

  .accountActions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;

    .el-button {
      margin-left: 0;
    }
  }

  .pendingActions {
    align-items: stretch;

    .el-button {
      min-height: 40px;
      border-radius: var(--uiRadiusMd);
    }

    .el-button:first-child {
      flex: 1;
    }
  }

  .loginEntry {
    display: flex;
    flex-direction: column;
    gap: 24px;
    padding-top: 12px;

    .codaCard {
      display: flex;
      align-items: center;
      gap: 16px;
      padding: 20px;
      border-radius: var(--uiRadiusLg);
      background: var(--uiBrandTint);

      .codaLogo {
        flex-shrink: 0;
        width: 52px;
        height: 52px;
        border-radius: var(--uiRadiusMd);
        box-shadow: var(--uiShadowNode);
      }

      .loginTitle {
        flex: 1;
        min-width: 0;
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontHeading);
        font-weight: 650;
        line-height: var(--uiLineHeading);
      }

      .codaLogin {
        flex-shrink: 0;
        min-width: 112px;
        min-height: 44px;
        margin: 0;
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontBody);
        font-weight: 600;
      }
    }

    .loginGroup {
      display: flex;
      flex-direction: column;
      gap: 12px;
    }

    .divider {
      display: flex;
      align-items: center;
      gap: 10px;
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &::before,
      &::after {
        content: "";
        flex: 1;
        height: 1px;
        background: var(--uiBorderSubtle);
      }
    }

    .partnerSites {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(0, 1fr));
      gap: 8px;
    }

    .partnerSite {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 8px;
      min-width: 0;
      min-height: 40px;
      margin: 0;
      padding: 8px 12px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      .siteBadge {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 22px;
        height: 22px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillStrong);
        font-size: var(--uiFontCaption);
        overflow: hidden;

        img {
          display: block;
          width: 100%;
          height: 100%;
          object-fit: cover;
        }
      }

      .siteName {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }

      &:focus-visible {
        outline: 2px solid var(--uiBrand);
        outline-offset: 2px;
      }

      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
    }

    .offlineProviderBtn {
      display: flex;
      align-items: center;
      gap: 10px;
      width: 100%;
      min-height: 44px;
      margin: 0;
      padding: 6px 14px 6px 6px;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      .offlineBadge {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);
      }

      .offlinePrimary {
        flex: 1;
        min-width: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
      }

      .offlineArrow {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        transition: transform var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);
      }

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);

        .offlineBadge {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        .offlinePrimary,
        .offlineArrow {
          color: var(--uiBrandText);
        }

        .offlineArrow {
          transform: translateX(2px);
        }
      }
    }
  }

  .siteFooter {
    display: flex;
    flex-shrink: 0;
    flex-direction: column;
    gap: 10px;
    padding-top: 4px;

    > * {
      flex-shrink: 0;
    }
  }

  .siteTitle {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
  }

  .siteSwitcher {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .siteSwitchBtn {
    min-width: 0;
    min-height: 38px;
    height: auto;
    margin: 0;
    padding: 8px 10px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-weight: 500;
    line-height: 1.4;
    white-space: normal;
    overflow-wrap: anywhere;

    :deep(> span) {
      flex-direction: column;
      gap: 2px;
      min-width: 0;
      max-width: 100%;
    }

    .siteUnavailable {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 400;
    }
  }

  .disabledAccount {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    width: 100%;
    min-height: 180px;
    padding: 20px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .disabledActions {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      justify-content: center;
      gap: 8px;
    }
  }

  @media (max-width: 480px) {
    .siteSwitcher {
      grid-template-columns: 1fr;
    }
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
</style>
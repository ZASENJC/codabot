<template>
  <div class="accountPanel" :aria-busy="!loaded && busy">
    <el-alert v-if="error" :title="error" type="error" :closable="false" showIcon />
    <el-alert v-if="notice" :title="notice" type="success" :closable="false" showIcon />
    <div v-if="!loaded && !error && busy" class="loadingState" role="status" aria-live="polite">
      <icon-loader-2 class="loadingSpinner" :size="18" aria-hidden="true" />
      <span class="loadingText">正在读取账号状态…</span>
    </div>
    <template v-else-if="loaded">
      <template v-if="enabled">
        <div class="authContent">
          <section v-if="user" class="accountInfo">
            <div class="userIdentity">
              <span class="userAvatar" aria-hidden="true">{{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}</span>
              <div class="userSummary">
                <div class="userTitleRow">
                  <h3 class="userName">{{ user.displayName }}</h3>
                  <span class="settingTag">{{ siteName(actualTenant) }}</span>
                </div>
                <p class="userHandle">{{ user.username }}</p>
              </div>
            </div>
            <div class="accountActions">
              <el-button text :disabled="busy" @click="load">
                <icon-refresh :size="16" aria-hidden="true" />
                <span>刷新状态</span>
              </el-button>
              <el-button :disabled="busy" @click="switchAccount(actualTenant)">切换账号</el-button>
              <el-button type="danger" :loading="busy" @click="logout">
                <icon-logout v-if="!busy" :size="16" aria-hidden="true" />
                <span>退出当前客户端</span>
              </el-button>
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
                  <span class="settingRowTitle">额度与模型</span>
                </div>
                <div class="settingRowControl">
                  <span class="entitlementValue">
                    <template v-if="entitlement.quota">
                      剩余 {{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}
                    </template>
                    <template v-else>站点未提供额度信息</template>
                    · {{ entitlement.modelIds.length }} 个可用模型
                  </span>
                </div>
              </div>
              <div v-if="entitlement.manageUrl || entitlement.rechargeUrl" class="entitlementLinks">
                <a v-if="entitlement.manageUrl" class="linkBtn" :href="entitlement.manageUrl" target="_blank" rel="noopener noreferrer">
                  <span>{{ actualTenant === "coda" ? "SSO 账户中心" : "站点控制台" }}</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
                <a v-if="entitlement.rechargeUrl" class="linkBtn" :href="entitlement.rechargeUrl" target="_blank" rel="noopener noreferrer">
                  <span>{{ actualTenant === "coda" ? "积分充值 / 钱包" : "前往站点充值" }}</span>
                  <icon-external-link :size="14" aria-hidden="true" />
                </a>
              </div>
            </div>
          </section>
          <section v-else-if="pending" class="authorizationInfo">
            <div class="authHeader">
              <icon-loader-2 class="loadingSpinner" :size="18" aria-hidden="true" />
              <h3 class="authTitle">等待浏览器完成登录</h3>
            </div>
            <div v-if="pending.userCode" class="settingRow">
              <div class="settingRowText">
                <span class="settingRowTitle">设备验证码</span>
              </div>
              <div class="settingRowControl">
                <strong class="userCode">{{ pending.userCode }}</strong>
              </div>
            </div>
            <div class="entitlementLinks">
              <a class="linkBtn" :href="pending.verificationUri" target="_blank" rel="noopener noreferrer">
                <span>重新在浏览器打开授权链接</span>
                <icon-external-link :size="14" aria-hidden="true" />
              </a>
            </div>
            <div class="accountActions">
              <el-button :loading="busy" @click="poll">检查登录结果</el-button>
              <el-button text :disabled="busy" @click="logout">取消登录</el-button>
            </div>
          </section>
          <section v-else class="loginEntry" aria-labelledby="loginEntryTitle">
            <div class="settingRow">
              <div class="codaIdentity">
                <img class="codaLogo" src="/favicon.svg" alt="" />
                <span id="loginEntryTitle" class="settingRowTitle">{{ siteName("coda") }}</span>
              </div>
              <div class="settingRowControl">
                <el-button :loading="busy" :disabled="!codaSite?.available" @click="codaSite && quickLogin(codaSite)">
                  {{ codaSite?.available ? "登录" : "暂时不可用" }}
                </el-button>
              </div>
            </div>
            <div v-if="partnerSites.length" class="loginGroup">
              <div class="settingSubTitle">其他账号登录</div>
              <div class="partnerSites" role="group" aria-label="其他账号登录">
                <el-button
                  v-for="site in partnerSites"
                  :key="site.id"
                  :disabled="busy || !site.available"
                  @click="quickLogin(site)"
                >
                  <img v-if="siteLogos[site.id]" class="siteLogo" :src="siteLogos[site.id]" alt="" />
                  <span>{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
                </el-button>
              </div>
            </div>
            <div v-if="offlineEntry" class="loginGroup">
              <div class="settingSubTitle">或离线使用</div>
              <div class="partnerSites">
                <el-button @click="openOfflineProviders">
                  <icon-server-cog :size="16" aria-hidden="true" />
                  <span>离线模式 · 自定义供应商</span>
                </el-button>
              </div>
            </div>
          </section>
        </div>
        <footer v-if="user" class="siteFooter">
          <div class="settingSubTitle">切换账号渠道</div>
          <div class="siteSwitcher" role="group" aria-label="切换站点">
            <el-button
              v-for="site in displaySites.filter(item => item.id !== actualTenant)"
              :key="site.id"
              :disabled="busy || !site.available"
              @click="changeSite(site.id)"
            >
              <span>{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
            </el-button>
          </div>
        </footer>
      </template>
      <div v-else class="disabledAccount">
        <el-alert title="此客户端尚未配置账号服务" type="info" :closable="false" />
        <div class="accountActions">
          <el-button :disabled="busy" @click="load">重试连接</el-button>
          <el-button @click="openOfflineProviders">配置离线自定义供应商</el-button>
        </div>
      </div>
    </template>
    <div v-else-if="!busy" class="disabledAccount">
      <div class="accountActions">
        <el-button @click="load">重新加载账号状态</el-button>
        <el-button @click="openOfflineProviders">配置离线自定义供应商</el-button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconExternalLink, IconLoader2, IconLogout, IconRefresh, IconServerCog } from "@tabler/icons-vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import { tenantLabels, type SiteEntitlement, type TenantId } from "@coda/identity/types";
import { selectSite, selectedSite } from "@/lib/cloudClient";

// offlineEntry：登录对话框里显示离线入口；设置中心的账号分类下方就是供应商，不再重复。
const { offlineEntry = false } = defineProps<{ offlineEntry?: boolean }>();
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
  gap: var(--uiSpace16);
  width: 100%;
  min-width: 0;

  > .el-alert {
    width: 100%;
    border-radius: var(--uiRadiusMd);
  }

  .loadingState {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12) 0;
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
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);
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
    color: var(--uiBrandText);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    text-decoration: none;

    &:hover,
    &:focus-visible {
      outline: 0;
      text-decoration: underline;
    }
  }

  .accountActions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);

    .el-button {
      margin-left: 0;
    }

    :deep(.el-button > span) {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
    }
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

    .loginGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      min-width: 0;
    }

    .partnerSites {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);

      .el-button {
        margin-left: 0;
      }

      :deep(.el-button > span) {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
      }

      .siteLogo {
        flex-shrink: 0;
        width: 16px;
        aspect-ratio: 1;
        border-radius: var(--uiRadiusSm);
        object-fit: cover;
      }
    }
  }

  .siteFooter {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;

    .settingSubTitle {
      margin: var(--uiSpace8) 0 0;
    }
  }

  .siteSwitcher {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);

    .el-button {
      margin-left: 0;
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
</style>
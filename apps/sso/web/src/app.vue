<template>
  <main v-if="loading" class="ssoPage">
    <p class="mutedText" role="status" aria-busy="true">正在加载身份服务…</p>
  </main>

  <consentPanel
    v-else-if="user && (queryMode === 'consent' || queryMode === 'logout' || (queryMode === 'select' && hasOidcAuthorizeRequest))"
    :mode="queryMode"
    :user="user"
    :tenantLabel="tenantLabel(user.tenant)"
    :authorizeQuery="oidcAuthorizeParams"
    :logoutTicket="logoutTicket"
    @loggedOut="onLoggedOut"
    @cancelLogout="clearModeQuery"
    @continueAccount="continueOidcAuthorize"
    @switchedAccount="onSwitchedAccount"
  />

  <authPanel
    v-else-if="!user || queryMode === 'login'"
    :tenants="tenants"
    :initialTenant="initialTenant"
    :refreshingTenants="refreshingTenants"
    @authenticated="onAuthenticated"
    @refreshTenants="loadTenants"
  />

  <adminPanel
    v-else-if="pageRoute.name === 'admin' && canAdmin"
    :section="pageRoute.section"
    :actorRole="user?.role ?? 'user'"
    @close="openAccount('overview')"
  />

  <main v-else-if="pageRoute.name === 'admin'" class="ssoPage">
    <section class="authCard" aria-labelledby="adminDeniedTitle">
      <header>
        <p class="brandMark">Coda Bot</p>
        <h1 id="adminDeniedTitle">管理后台</h1>
      </header>
      <p class="mutedText">需要已启用双重验证的管理员账号</p>
      <div class="buttonRow">
        <button type="button" @click="openAccount('overview')">返回账户中心</button>
      </div>
    </section>
  </main>

  <accountPanel
    v-else
    :user="user"
    :entitlement="entitlement"
    :tenants="tenants"
    :view="pageRoute.view"
    @loggedOut="onLoggedOut"
    @refreshUser="loadSession"
    @recoveryPending="sessionRevision++"
    @navigate="openAccount"
    @openAdmin="openAdmin"
  />
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { tenantLabels, type SiteEntitlement, type TenantId } from "@coda/identity/types";
import { ssoApi } from "./api";
import type { SsoMe, SsoTenantEntry } from "./api";
import { currentRoute, navigate, route } from "./router";
import type { AccountView } from "./router";
import authPanel from "./authPanel.vue";
import consentPanel from "./consentPanel.vue";
import accountPanel from "./accountPanel.vue";
import adminPanel from "./adminPanel.vue";

const loading = ref(true);
const refreshingTenants = ref(false);
let sessionRevision = 0;
const tenants = ref<SsoTenantEntry[]>([
  { id: "coda", label: tenantLabels.coda, available: true, options: { passwordLogin: true, registration: false, emailVerification: true } },
]);
const user = ref<SsoMe | null>(null);
const entitlement = ref<SiteEntitlement | null>(null);
const pageRoute = route;
const canAdmin = computed(() => Boolean(user.value && user.value.tenant === "coda" && (user.value.role === "admin" || user.value.role === "root") && user.value.totpEnabled));

watch([user, pageRoute], ([current, page]) => {
  if (current && current.tenant !== "coda" && page.name === "account" && page.view !== "overview" && page.view !== "usage") {
    navigate("/", true);
  }
}, { flush: "sync" });

const searchParams = new URLSearchParams(window.location.search);
const queryMode = ref<"login" | "consent" | "logout" | "select" | null>(
  ["login", "consent", "logout", "select"].includes(searchParams.get("mode") ?? "")
    ? (searchParams.get("mode") as "login" | "consent" | "logout" | "select")
    : null,
);
const logoutTicket = searchParams.get("logout_ticket") ?? undefined;

const initialTenant = computed<TenantId>(() => {
  const hint = searchParams.get("tenant_hint");
  if (hint === "coda" || hint === "siteA" || hint === "siteB") return hint;
  return "coda";
});

const oidcAuthorizeParams = computed<Record<string, string>>(() => {
  const allowed = [
    "response_type",
    "response_mode",
    "client_id",
    "redirect_uri",
    "scope",
    "state",
    "nonce",
    "code_challenge",
    "code_challenge_method",
    "audience",
    "prompt",
    "max_age",
    "tenant_hint",
    "reauth_ticket",
  ];
  const result: Record<string, string> = {};
  for (const key of allowed) {
    const val = searchParams.get(key);
    if (val !== null) result[key] = val;
  }
  // 账号选择只在本页完成一次；继续授权时去掉 select_account，避免回到授权端点后再次弹出选择页。
  const prompt = result.prompt?.split(/\s+/).filter(item => item && item !== "select_account").join(" ");
  if (prompt) result.prompt = prompt;
  else delete result.prompt;
  return result;
});

const hasOidcAuthorizeRequest = computed(() => {
  const p = oidcAuthorizeParams.value;
  return Boolean(p.client_id && p.redirect_uri && p.state && p.code_challenge);
});

async function loadTenants() {
  if (refreshingTenants.value) return;
  refreshingTenants.value = true;
  try {
    const list = await ssoApi.listTenants();
    if (list.length) tenants.value = list;
  } catch { /* keep fallback */ }
  finally {
    refreshingTenants.value = false;
  }
}

async function loadSession() {
  const revision = ++sessionRevision;
  try {
    const current = await ssoApi.me();
    if (revision !== sessionRevision) return;
    user.value = current;
    const nextEntitlement = await ssoApi.entitlement().catch(() => null);
    if (revision === sessionRevision) entitlement.value = nextEntitlement;
  } catch {
    if (revision !== sessionRevision) return;
    user.value = null;
    entitlement.value = null;
  }
}

function continueOidcAuthorize() {
  const target = new URL("/oidc/authorize", window.location.origin);
  for (const [key, value] of Object.entries(oidcAuthorizeParams.value)) target.searchParams.set(key, value);
  window.location.replace(target.toString());
}

async function onAuthenticated() {
  if (hasOidcAuthorizeRequest.value) {
    continueOidcAuthorize();
    return;
  }
  if (queryMode.value === "login") clearModeQuery();
  await loadSession();
}

function tenantLabel(id: TenantId) {
  return tenants.value.find(item => item.id === id)?.label ?? id;
}

function onSwitchedAccount() {
  sessionRevision++;
  user.value = null;
  entitlement.value = null;
  clearModeQuery();
}

function openAccount(view: AccountView) {
  const path = view === "overview" ? "/" : `/sso/${view}`;
  if (window.location.pathname !== path) navigate(path);
  else navigate(path, true);
}

function openAdmin() {
  navigate("/sso/admin/users");
}

function onLoggedOut() {
  sessionRevision++;
  user.value = null;
  entitlement.value = null;
  queryMode.value = null;
  navigate("/", true);
}

function clearModeQuery() {
  queryMode.value = null;
  const url = new URL(window.location.href);
  url.searchParams.delete("mode");
  url.searchParams.delete("logout_ticket");
  navigate(`${url.pathname}${url.search}`, true);
}

const initialRoute = currentRoute();
const initialPath = initialRoute.name === "admin"
  ? `/sso/admin/${initialRoute.section}`
  : initialRoute.view === "overview" ? "/" : `/sso/${initialRoute.view}`;
if (searchParams.get("tab") === "wallet" && initialRoute.name === "account" && !hasOidcAuthorizeRequest.value && !queryMode.value) {
  const returnUrl = new URL("/sso/wallet", window.location.origin);
  const order = searchParams.get("order");
  if (order) returnUrl.searchParams.set("order", order);
  navigate(`${returnUrl.pathname}${returnUrl.search}`, true);
} else if (window.location.pathname !== initialPath) {
  navigate(`${initialPath}${window.location.search}${window.location.hash}`, true);
}

onMounted(async () => {
  await Promise.all([loadTenants(), loadSession()]);
  if (user.value && hasOidcAuthorizeRequest.value && queryMode.value !== "login" && queryMode.value !== "consent" && queryMode.value !== "select") {
    continueOidcAuthorize();
    return;
  }
  loading.value = false;
});
</script>

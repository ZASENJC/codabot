<template>
  <div class="accountPanel" :class="{ isMobilePanel: isMobile }" :aria-busy="!loaded && busy">
    <div v-if="error" class="statusBanner errorBanner" role="alert">
      <span>{{ error }}</span>
    </div>
    <div v-if="notice" class="statusBanner successBanner" role="status" aria-live="polite">
      <span>{{ notice }}</span>
    </div>

    <div v-if="!loaded && !error && busy" class="loadingState" role="status" aria-live="polite">
      <icon-loader-2 class="loadingSpinner" :size="18" aria-hidden="true" />
      <span class="loadingText">正在读取账号状态…</span>
    </div>

    <template v-else-if="loaded">
      <template v-if="enabled">
        <!-- 移动端专属排版 -->
        <template v-if="isMobile">
          <template v-if="user">
            <section class="mobileCard mobileProfileCard" aria-label="当前登录账号">
              <div class="mobileProfileHeader">
                <span class="mobileAvatar" aria-hidden="true">
                  {{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}
                </span>
                <div class="mobileProfileMeta">
                  <div class="mobileProfileNameRow">
                    <h2 class="mobileProfileName">{{ user.displayName || user.username }}</h2>
                    <span class="mobileTenantBadge">{{ siteName(actualTenant) }}</span>
                  </div>
                  <p class="mobileProfileHandle">{{ user.email || user.username }}</p>
                </div>
                <button
                  type="button"
                  class="mobileRefreshBtn"
                  :disabled="busy"
                  aria-label="刷新账号状态"
                  @click="load"
                >
                  <icon-refresh :size="18" aria-hidden="true" />
                </button>
              </div>

              <div v-if="entitlement" class="mobileEntitlementList">
                <div class="mobileInfoRow">
                  <span class="mobileInfoLabel">当前套餐</span>
                  <span class="mobileInfoValue">{{ entitlement.plan.name }} · {{ entitlement.status === "active" ? "正常" : entitlement.status }}</span>
                </div>
                <div class="mobileInfoRow">
                  <span class="mobileInfoLabel">剩余额度</span>
                  <span class="mobileInfoValue">
                    <template v-if="entitlement.quota">
                      {{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}
                    </template>
                    <template v-else>站点未提供</template>
                  </span>
                </div>
                <div class="mobileInfoRow">
                  <span class="mobileInfoLabel">可用模型</span>
                  <span class="mobileInfoValue">{{ entitlement.modelIds.length }} 个</span>
                </div>
              </div>
            </section>

            <section v-if="switcherSites.length" class="mobileSectionGroup" aria-label="切换账号渠道">
              <h3 class="mobileSectionHeading">切换账号渠道</h3>
              <div class="mobileCard mobileListCard">
                <button
                  v-for="site in switcherSites"
                  :key="site.id"
                  type="button"
                  class="mobileListItem"
                  :disabled="busy || !site.available"
                  @click="changeSite(site.id)"
                >
                  <img v-if="siteLogos[site.id]" class="mobileSiteLogo" :src="siteLogos[site.id]" alt="" />
                  <span class="mobileListItemLabel">
                    {{ site.available ? `切换至 ${siteName(site.id)}` : `${siteName(site.id)}（暂时不可用）` }}
                  </span>
                  <icon-chevron-right :size="18" aria-hidden="true" />
                </button>
              </div>
            </section>

            <div class="mobileActionStack">
              <button type="button" class="mobileSecondaryBtn" :disabled="busy" @click="switchAccount(actualTenant)">
                <span>切换其他 {{ siteName(actualTenant) }}</span>
              </button>
              <button type="button" class="mobileDangerBtn" :disabled="busy" :aria-busy="busy" @click="logout">
                <icon-logout :size="18" aria-hidden="true" />
                <span>退出当前客户端</span>
              </button>
            </div>
          </template>

          <template v-else>
            <section class="mobileCard mobileAuthCard" aria-labelledby="mobileAuthTitle">
              <div v-if="!challenge && mobileSites.length > 1" class="channelSegment" role="tablist" aria-label="选择登录渠道">
                <button
                  v-for="site in mobileSites"
                  :key="site.id"
                  type="button"
                  role="tab"
                  class="segmentItem"
                  :class="{ active: siteId === site.id }"
                  :aria-selected="siteId === site.id"
                  :disabled="busy || !site.available"
                  @click="selectMobileSite(site.id)"
                >
                  <img v-if="siteLogos[site.id]" class="segmentLogo" :src="siteLogos[site.id]" alt="" />
                  <span>{{ siteName(site.id) }}</span>
                </button>
              </div>

              <div class="mobileAuthHeader">
                <img v-if="siteLogos[siteId]" class="mobileAuthLogo" :src="siteLogos[siteId]" alt="" />
                <div class="mobileAuthTitleWrap">
                  <h2 id="mobileAuthTitle" class="mobileAuthTitle">
                    {{ challenge ? "双重验证" : `登录 ${siteName(siteId)}` }}
                  </h2>
                  <p class="mobileAuthSub">
                    {{
                      challenge
                        ? "请输入双重验证码或恢复码继续登录"
                        : currentSite && !supportsPasswordLogin(currentSite)
                          ? "跳转浏览器完成站点统一身份授权，完成后自动同步接力与模型权限"
                          : "输入账号与密码直接登录当前设备"
                    }}
                  </p>
                </div>
              </div>

              <div v-if="currentSite && !supportsPasswordLogin(currentSite)" class="mobileForm">
                <div v-if="pending" class="mobileActionStack">
                  <button
                    type="button"
                    class="mobilePrimaryBtn"
                    :disabled="busy"
                    :aria-busy="busy"
                    @click="poll"
                  >
                    <icon-loader-2 v-if="busy" class="loadingSpinner btnSpinner" :size="18" aria-hidden="true" />
                    <span>{{ busy ? "正在同步登录状态…" : "已完成授权，立即同步" }}</span>
                  </button>
                  <button
                    type="button"
                    class="mobileSecondaryBtn"
                    :disabled="busy"
                    @click="openAuthorization(pending.verificationUri)"
                  >
                    <span>重新打开浏览器授权页</span>
                  </button>
                </div>
                <div v-else class="mobileActionStack">
                  <button
                    type="button"
                    class="mobilePrimaryBtn"
                    :disabled="busy || !currentSite?.available"
                    :aria-busy="busy"
                    @click="start(siteId)"
                  >
                    <icon-loader-2 v-if="busy" class="loadingSpinner btnSpinner" :size="18" aria-hidden="true" />
                    <span>
                      {{ !currentSite?.available ? "当前渠道不可用" : busy ? "正在发起授权…" : `前往浏览器登录 ${siteName(siteId)}` }}
                    </span>
                  </button>
                </div>
              </div>

              <form v-else-if="challenge" class="mobileForm" @submit.prevent="submitVerify">
                <div v-if="challenge.methods.length > 1" class="channelSegment" role="radiogroup" aria-label="验证方式">
                  <button
                    v-for="method in challenge.methods"
                    :key="method.id"
                    type="button"
                    role="radio"
                    class="segmentItem"
                    :class="{ active: verifyMethod === method.id }"
                    :aria-checked="verifyMethod === method.id"
                    :disabled="busy || method.id === 'passkey'"
                    @click="verifyMethod = method.id"
                  >
                    <span>{{ method.label }}</span>
                  </button>
                </div>

                <label class="mobileField">
                  <span class="mobileFieldLabel">验证码</span>
                  <input
                    v-model="verifyCode"
                    type="text"
                    class="mobileInput"
                    autocomplete="one-time-code"
                    placeholder="输入 6 位验证码或恢复码"
                    :disabled="busy"
                    required
                  />
                </label>

                <div class="mobileActionStack">
                  <button
                    type="submit"
                    class="mobilePrimaryBtn"
                    :disabled="busy || !verifyCode.trim()"
                    :aria-busy="busy"
                  >
                    <icon-loader-2 v-if="busy" class="loadingSpinner btnSpinner" :size="18" aria-hidden="true" />
                    <span>{{ busy ? "正在验证…" : "验证并登录" }}</span>
                  </button>
                  <button type="button" class="mobileSecondaryBtn" :disabled="busy" @click="cancelChallenge">
                    <span>返回密码登录</span>
                  </button>
                </div>
              </form>

              <form v-else class="mobileForm" @submit.prevent="submitLogin">
                <label class="mobileField">
                  <span class="mobileFieldLabel">{{ siteId === "coda" ? "邮箱" : "用户名或邮箱" }}</span>
                  <input
                    v-model="username"
                    :type="siteId === 'coda' ? 'email' : 'text'"
                    class="mobileInput"
                    dir="ltr"
                    autocomplete="username"
                    :placeholder="siteId === 'coda' ? 'name@example.com' : '请输入用户名或注册邮箱'"
                    :disabled="busy || !currentSite?.available"
                    required
                  />
                </label>

                <label class="mobileField">
                  <span class="mobileFieldLabel">密码</span>
                  <div class="mobilePasswordWrap">
                    <input
                      v-model="password"
                      :type="showPassword ? 'text' : 'password'"
                      class="mobileInput withTrailingIcon"
                      dir="ltr"
                      autocomplete="current-password"
                      placeholder="请输入登录密码"
                      :disabled="busy || !currentSite?.available"
                      required
                    />
                    <button
                      type="button"
                      class="passwordToggleBtn"
                      :aria-label="showPassword ? '隐藏密码' : '显示密码'"
                      :disabled="busy || !currentSite?.available"
                      @click="showPassword = !showPassword"
                    >
                      <icon-eye-off v-if="showPassword" :size="18" aria-hidden="true" />
                      <icon-eye v-else :size="18" aria-hidden="true" />
                    </button>
                  </div>
                </label>

                <div v-if="currentTurnstileSiteKey" class="mobileTurnstileField">
                  <span class="mobileFieldLabel">安全人机验证</span>
                  <turnstileBox
                    :key="`${siteId}:${turnstileKey}`"
                    :siteKey="currentTurnstileSiteKey"
                    @token="onTurnstileToken"
                    @failure="onTurnstileFailure"
                  />
                </div>

                <div class="mobileActionStack">
                  <button
                    type="submit"
                    class="mobilePrimaryBtn"
                    :disabled="busy || !currentSite?.available || !username.trim() || !password || (Boolean(currentTurnstileSiteKey) && !turnstileToken)"
                    :aria-busy="busy"
                  >
                    <icon-loader-2 v-if="busy" class="loadingSpinner btnSpinner" :size="18" aria-hidden="true" />
                    <span>
                      {{
                        !currentSite?.available
                          ? "当前渠道不可用"
                          : busy
                            ? "正在登录…"
                            : currentTurnstileSiteKey && !turnstileToken
                              ? "请先完成上方人机验证"
                              : "登录"
                      }}
                    </span>
                  </button>
                </div>
              </form>
            </section>

            <section v-if="offlineEntry" class="mobileCard mobileListCard" aria-label="离线模式">
              <button type="button" class="mobileListItem" @click="openOfflineProviders">
                <span class="mobileOfflineIcon" aria-hidden="true">
                  <icon-server-cog :size="20" />
                </span>
                <span class="mobileListItemText">
                  <strong>离线模式 · 自定义供应商</strong>
                  <small>不登录账号，直接配置 API Key 使用模型</small>
                </span>
                <icon-chevron-right :size="18" aria-hidden="true" />
              </button>
            </section>
          </template>
        </template>

        <!-- 桌面端原有排版与浏览器授权流程 -->
        <template v-else>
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
          <footer v-if="user && switcherSites.length" class="siteFooter">
            <div class="settingSubTitle">切换账号渠道</div>
            <div class="siteSwitcher" role="group" aria-label="切换站点">
              <el-button
                v-for="site in switcherSites"
                :key="site.id"
                :disabled="busy || !site.available"
                @click="changeSite(site.id)"
              >
                <span>{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
              </el-button>
            </div>
          </footer>
        </template>
      </template>
      <div v-else class="disabledAccount">
        <div class="statusBanner errorBanner" role="status">
          <span>此客户端尚未配置账号服务</span>
        </div>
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
import {
  IconChevronRight,
  IconExternalLink,
  IconEye,
  IconEyeOff,
  IconLoader2,
  IconLogout,
  IconRefresh,
  IconServerCog,
} from "@tabler/icons-vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import { tenantLabels, type SiteEntitlement, type TenantId } from "@coda/identity/types";
import { selectSite, selectedSite } from "@/lib/cloudClient";
import { isMobile } from "@/lib/platform";
import turnstileBox from "./turnstileBox.vue";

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
type SiteOptions = {
  passwordLogin?: boolean;
  registration?: boolean;
  emailVerification?: boolean;
  turnstileSiteKey?: string;
  federatedLogin?: boolean;
} | null;
type SiteEntry = { id: TenantId; label: string; available: boolean; options?: SiteOptions };

const siteLogos: Partial<Record<TenantId, string>> = { coda: "/favicon.svg", siteA: "/aitreezLogo.png", siteB: "/xpeachLogo.png" };

const defaultSites: SiteEntry[] = [
  { id: "coda", label: tenantLabels.coda, available: true, options: { passwordLogin: true } },
  { id: "siteA", label: tenantLabels.siteA, available: true, options: { passwordLogin: true } },
  { id: "siteB", label: tenantLabels.siteB, available: true, options: { passwordLogin: false, federatedLogin: true } },
];

const sites = ref<SiteEntry[]>([]);
const siteId = ref<TenantId>("coda");
const enabled = ref(false);
const user = ref<IdentityUser>();
const entitlement = ref<SiteEntitlement | null>(null);
const pending = ref<Authorization | null>(null);
const username = ref("");
const password = ref("");
const showPassword = ref(false);
const turnstileToken = ref("");
const turnstileKey = ref(0);
const challenge = ref<{ methods: { id: string; label: string }[] } | null>(null);
const verifyMethod = ref("");
const verifyCode = ref("");
const busy = ref(false);
const loaded = ref(false);
const error = ref("");
const notice = ref("");
let disposed = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let retryPoll = false;
let generation = 0;

function supportsPasswordLogin(site: SiteEntry) {
  return !site.options?.federatedLogin && site.options?.passwordLogin !== false;
}

const displaySites = computed<SiteEntry[]>(() => (sites.value.length ? sites.value : defaultSites));
const mobileSites = computed<SiteEntry[]>(() => displaySites.value);
const actualTenant = computed<TenantId>(() => user.value?.tenant ?? siteId.value);
const currentSite = computed(() => displaySites.value.find(item => item.id === siteId.value) ?? displaySites.value[0]);
const currentTurnstileSiteKey = computed(() => currentSite.value?.options?.turnstileSiteKey?.trim() || "");
const codaSite = computed(() => displaySites.value.find(item => item.id === "coda"));
const partnerSites = computed(() => displaySites.value.filter(item => item.id !== "coda"));
const switcherSites = computed(() => (isMobile ? mobileSites.value : displaySites.value).filter(item => item.id !== actualTenant.value));

function isValidSiteId(value: unknown): value is TenantId {
  return value === "coda" || value === "siteA" || value === "siteB";
}

function siteName(id: TenantId) {
  return tenantLabels[id] ?? id;
}

function consumeTurnstileToken(): string {
  const token = turnstileToken.value;
  turnstileToken.value = "";
  turnstileKey.value += 1;
  return token;
}

function onTurnstileToken(token: string) {
  turnstileToken.value = token;
  if (token && error.value.includes("人机验证")) {
    error.value = "";
  }
}

function onTurnstileFailure(message: string) {
  turnstileToken.value = "";
  error.value = message;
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
    if ((cause as { status?: number })?.status === 401 && !isMobile) {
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
  challenge.value = null;
  verifyCode.value = "";
}

function normalizeMobileSiteSelection() {
  if (!isMobile || user.value) return;
  if (!displaySites.value.some(item => item.id === siteId.value)) {
    siteId.value = "coda";
    selectSite("coda");
  }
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
    normalizeMobileSiteSelection();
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
  turnstileToken.value = "";
  turnstileKey.value += 1;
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

function selectMobileSite(value: TenantId) {
  if (busy.value || value === siteId.value) return;
  resetSite();
  password.value = "";
  showPassword.value = false;
  siteId.value = value;
  selectSite(value);
}

function cancelChallenge() {
  if (busy.value) return;
  challenge.value = null;
  verifyCode.value = "";
  error.value = "";
}

async function completeDirectAuth(current: number, authenticatedUser: IdentityUser) {
  user.value = authenticatedUser;
  pending.value = null;
  challenge.value = null;
  password.value = "";
  showPassword.value = false;
  verifyCode.value = "";
  notice.value = "客户端已登录";
  const tenant = syncAuthenticatedTenant(authenticatedUser);
  await loadEntitlement(current, tenant);
  if (current !== generation) return;
  window.dispatchEvent(new Event("coda:account-authenticated"));
  emit("authenticated", authenticatedUser);
}

function submitLogin() {
  const targetUser = username.value.trim();
  const targetPassword = password.value;
  if (!targetUser || !targetPassword) return;
  if (currentTurnstileSiteKey.value && !turnstileToken.value) {
    error.value = "请先完成人机验证";
    return;
  }
  const token = currentTurnstileSiteKey.value ? consumeTurnstileToken() : "";
  return perform(async current => {
    const reply = await client.login(siteId.value, {
      username: targetUser,
      password: targetPassword,
      ...(token ? { turnstileToken: token } : {}),
    });
    if (current !== generation) return;
    if (reply.kind === "challenge") {
      challenge.value = { methods: reply.methods };
      const firstId = reply.methods[0]?.id ?? "totp";
      verifyMethod.value = firstId === "passkey"
        ? (reply.methods.find(m => m.id !== "passkey")?.id ?? "recovery")
        : firstId;
      verifyCode.value = "";
      return;
    }
    await completeDirectAuth(current, reply.user);
  });
}

function submitVerify() {
  const code = verifyCode.value.trim();
  if (!challenge.value || !code) return;
  return perform(async current => {
    const reply = await client.verify(siteId.value, {
      method: verifyMethod.value || challenge.value?.methods[0]?.id || "totp",
      code,
    });
    if (current !== generation) return;
    if (reply.kind === "authenticated") {
      await completeDirectAuth(current, reply.user);
    }
  });
}

function start(targetSiteId: TenantId = siteId.value) {
  return perform(async current => {
    const result = await request<Authorization>("start", true, { siteId: targetSiteId });
    if (current !== generation) return;
    pending.value = result;
    openAuthorization(result.verificationUri);
  });
}

function openAuthorization(url: string) {
  if (disposed) return;
  window.open(url, "_blank", "noopener,noreferrer");
}

// 本机必须先退出当前账号才能发起新登录；桌面端授权页带 select_account，移动端切回目标渠道的账密表单。
function switchAccount(targetSiteId: TenantId) {
  return perform(async current => {
    const result = await client.logout(actualTenant.value);
    if (current !== generation) return;
    clearSite();
    password.value = "";
    showPassword.value = false;
    turnstileToken.value = "";
    turnstileKey.value += 1;
    siteId.value = isMobile && !mobileSites.value.some(item => item.id === targetSiteId) ? "coda" : targetSiteId;
    selectSite(siteId.value);
    window.dispatchEvent(new Event("coda:account-authenticated"));
    if (!isMobile) {
      const authorization = await request<Authorization>("start", true, { siteId: targetSiteId });
      if (current !== generation) return;
      pending.value = authorization;
      openAuthorization(authorization.verificationUri);
    }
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
    password.value = "";
    showPassword.value = false;
    turnstileToken.value = "";
    turnstileKey.value += 1;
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

  &.isMobilePanel {
    gap: var(--uiSpace20);
  }

  .statusBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;

    &.errorBanner {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &.successBanner {
      background: var(--uiSuccessTint);
      color: var(--uiSuccessText);
    }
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

  // 移动端卡片与表单版式
  .mobileCard {
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    overflow: hidden;
  }

  .mobileAuthCard {
    gap: var(--uiSpace20);
    padding: var(--uiSpace20);
  }

  .channelSegment {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: 1fr;
    gap: var(--uiSpace4);
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    .segmentItem {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      min-height: 40px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      white-space: nowrap;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        box-shadow var(--uiDurationFast) var(--uiEaseStandard);

      .segmentLogo {
        flex-shrink: 0;
        width: 18px;
        height: 18px;
        border-radius: var(--uiRadiusSm);
        object-fit: cover;
      }

      &.active {
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-weight: 600;
        box-shadow: var(--uiShadowNode);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }

  .mobileAuthHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    min-width: 0;

    .mobileAuthLogo {
      flex-shrink: 0;
      width: 44px;
      height: 44px;
      border-radius: var(--uiRadiusMd);
      object-fit: cover;
    }

    .mobileAuthTitleWrap {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      .mobileAuthTitle {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitle);
        font-weight: 600;
        line-height: var(--uiLineTitle);
      }

      .mobileAuthSub {
        margin: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }
    }
  }

  .mobileForm {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: 100%;
    min-width: 0;
  }

  .mobileField,
  .mobileTurnstileField {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;

    .mobileFieldLabel {
      padding-inline: var(--uiSpace4);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
    }
  }

  .mobilePasswordWrap {
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    min-width: 0;

    .passwordToggleBtn {
      position: absolute;
      inset-inline-end: var(--uiSpace6);
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 36px;
      height: 36px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextTertiary);
      cursor: pointer;

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }

  .mobileInput {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    min-height: 46px;
    padding: var(--uiSpace10, 10px) var(--uiSpace16);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    caret-color: var(--uiBrand);
    font: inherit;
    font-size: max(16px, var(--uiFontBody));
    line-height: var(--uiLineBody);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &.withTrailingIcon {
      padding-inline-end: 46px;
    }

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:focus,
    &:focus-visible {
      outline: none;
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowNode);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .mobileActionStack {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    width: 100%;
  }

  .mobilePrimaryBtn,
  .mobileSecondaryBtn,
  .mobileDangerBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    width: 100%;
    min-height: 46px;
    padding: 0 var(--uiSpace20);
    border: 0;
    border-radius: var(--uiRadiusFull);
    font: inherit;
    font-size: var(--uiFontTitle);
    font-weight: 600;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:active:not(:disabled) {
      transform: scale(0.98);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .mobilePrimaryBtn {
    background: var(--uiBrandFill);
    color: #FFFFFF;

    &:focus-visible {
      outline: none;
      background: var(--uiBrandFillPressed);
    }
  }

  .mobileSecondaryBtn {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }
  }

  .mobileAuthCard .mobileSecondaryBtn {
    background: var(--uiFillDefault);
  }

  .mobileDangerBtn {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    svg {
      color: var(--uiDangerIcon);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiDangerTintHover);
    }
  }

  .mobileProfileCard {
    padding: var(--uiSpace20);
    gap: var(--uiSpace16);

    .mobileProfileHeader {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      min-width: 0;

      .mobileAvatar {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 48px;
        height: 48px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandFill);
        color: #FFFFFF;
        font-size: var(--uiFontHeading);
        font-weight: 600;
      }

      .mobileProfileMeta {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: var(--uiSpace4);
        min-width: 0;

        .mobileProfileNameRow {
          display: flex;
          align-items: center;
          flex-wrap: wrap;
          gap: var(--uiSpace8);

          .mobileProfileName {
            margin: 0;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontTitle);
            font-weight: 600;
            overflow-wrap: anywhere;
          }

          .mobileTenantBadge {
            padding: 2px var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
            font-size: var(--uiFontLabel);
            font-weight: 500;
          }
        }

        .mobileProfileHandle {
          margin: 0;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontBodySm);
          overflow-wrap: anywhere;
        }
      }

      .mobileRefreshBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 40px;
        height: 40px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        cursor: pointer;

        &:focus-visible {
          outline: none;
          background: var(--uiBrandTintStrong);
        }

        &:disabled {
          opacity: 0.4;
          cursor: not-allowed;
        }
      }
    }

    .mobileEntitlementList {
      display: flex;
      flex-direction: column;
      border-top: 1px solid var(--uiBorderSubtle);
      padding-top: var(--uiSpace8);

      .mobileInfoRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        min-height: 44px;

        & + .mobileInfoRow {
          border-top: 1px solid var(--uiBorderSubtle);
        }

        .mobileInfoLabel {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBody);
        }

        .mobileInfoValue {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBody);
          font-weight: 500;
          font-variant-numeric: tabular-nums;
          text-align: end;
        }
      }
    }
  }

  .mobileSectionGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .mobileSectionHeading {
      margin: 0 var(--uiSpace16);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
    }
  }

  .mobileListCard {
    .mobileListItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      width: 100%;
      min-height: 60px;
      padding: var(--uiSpace12) var(--uiSpace16);
      border: 0;
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontTitle);
      text-align: start;
      cursor: pointer;

      & + .mobileListItem {
        border-top: 1px solid var(--uiBorderSubtle);
      }

      > svg {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
      }

      .mobileSiteLogo {
        flex-shrink: 0;
        width: 24px;
        height: 24px;
        border-radius: var(--uiRadiusSm);
        object-fit: cover;
      }

      .mobileOfflineIcon {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 36px;
        height: 36px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      .mobileListItemLabel {
        flex: 1;
        min-width: 0;
        font-weight: 500;
      }

      .mobileListItemText {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: 2px;
        min-width: 0;

        strong {
          font-size: var(--uiFontBody);
          font-weight: 600;
        }

        small {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }
      }

      &:focus-visible,
      &:active:not(:disabled) {
        outline: none;
        background: var(--uiFillSubtle);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }

  // 桌面端原有样式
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

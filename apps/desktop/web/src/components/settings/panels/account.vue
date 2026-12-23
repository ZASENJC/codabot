<template>
  <div class="accountPanel" :class="{ isMobilePanel: isMobile }" :aria-busy="!loaded && busy">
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
        <inlineAlert v-if="user && botOwnership && !botOwnership.matches" type="warning" showIcon
          :title="'本机对话属于' + ownerLabel">
          要同步这些对话，请用原登录渠道切回该账号，并在两端登录同一账号。新建角色不会改变归属。
          <template v-if="botSpace?.independent">要为其他账号开设独立空间，请先返回原空间。</template>
        </inlineAlert>
        <inlineAlert v-if="botSpace" showIcon :title="spaceTitle">
          <p class="spaceDetail">{{ spaceDetail }}</p>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" @click="changeSpace">
            {{ spaceButton }}
          </actionButton>
        </inlineAlert>
        <!-- 移动端专属排版 -->
        <template v-if="isMobile">
          <template v-if="user">
            <section class="mobileCard mobileProfileCard" aria-label="当前登录账号">
              <div class="mobileProfileHeader">
                <button
                  type="button"
                  class="mobileAvatar"
                  :disabled="busy || avatarSaving || !canManageAvatar"
                  aria-label="更换自定义头像"
                  @click="triggerAvatarUpload"
                >
                  <img
                    v-if="customAvatarUrl"
                    class="avatarImage"
                    :src="customAvatarUrl"
                    alt=""
                    @error="clearBrokenAccountAvatar(customAvatarUrl)"
                  />
                  <span v-else aria-hidden="true">
                    {{ (user.displayName || user.username || "U").slice(0, 1).toUpperCase() }}
                  </span>
                </button>
                <div class="mobileProfileMeta">
                  <div class="mobileProfileNameRow">
                    <h2 class="mobileProfileName">{{ user.displayName || user.username }}</h2>
                    <span class="mobileTenantBadge">{{ siteName(actualTenant) }}</span>
                  </div>
                  <p class="mobileProfileHandle">{{ user.email || user.username }}</p>
                  <p v-if="botOwnership?.matches" class="mobileProfileHandle">本机对话属于当前账号</p>
                </div>
                <button
                  type="button"
                  class="mobileRefreshBtn"
                  :disabled="busy"
                  aria-label="刷新账号状态"
                  @click="refreshStatus"
                >
                  <icon-refresh :size="18" aria-hidden="true" />
                </button>
              </div>

              <div v-if="entitlement" class="mobileEntitlementList">
                <div class="mobileInfoRow">
                  <span class="mobileInfoLabel">当前套餐</span>
                  <span class="mobileInfoValue">{{ entitlement.plan.name }} · {{ entitlement.status === "active" ? "正常" : entitlement.status }}</span>
                </div>
                <div v-if="entitlement.quota" class="mobileInfoRow">
                  <span class="mobileInfoLabel">剩余额度</span>
                  <span class="mobileInfoValue">
                    {{ entitlement.quota.remaining }} {{ entitlement.quota.unit }}
                  </span>
                </div>
                <div class="mobileInfoRow">
                  <span class="mobileInfoLabel">可用模型</span>
                  <span class="mobileInfoValue">{{ entitlement.modelIds.length }} 个</span>
                </div>
              </div>
            </section>

            <section v-if="canShowUsageActivity" class="mobileSectionGroup" aria-label="Token 活跃度">
              <h3 class="mobileSectionHeading">Token 活跃度</h3>
              <tokenUsageActivity :visible="visible" :refreshKey="usageRefreshKey" @unavailable="usageUnavailable = $event" />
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
              <button
                v-if="canManageAvatar"
                type="button"
                class="mobileSecondaryBtn"
                :disabled="busy || avatarSaving"
                @click="triggerAvatarUpload"
              >
                <span>{{ customAvatarUrl ? "更换自定义头像" : "上传自定义头像" }}</span>
              </button>
              <button
                v-if="canManageAvatar && customAvatarUrl"
                type="button"
                class="mobileSecondaryBtn"
                :disabled="busy || avatarSaving"
                @click="handleResetAvatar"
              >
                <span>恢复默认头像</span>
              </button>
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
              <div v-if="mobileSites.length > 1" class="channelSegment" role="tablist" aria-label="选择登录渠道">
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
                  <h2 id="mobileAuthTitle" class="mobileAuthTitle">{{ `登录 ${siteName(siteId)}` }}</h2>
                  <p class="mobileAuthSub" role="status">{{ pending?.completing ? "浏览器已返回，正在验证账号并保存到本机" : "在浏览器打开账号中心完成登录，完成后回到本应用自动同步" }}</p>
                </div>
              </div>

              <div class="mobileForm">
                <div v-if="pending" class="mobileActionStack">
                  <button
                    type="button"
                    class="mobilePrimaryBtn"
                    :disabled="busy"
                    :aria-busy="busy"
                    @click="poll"
                  >
                    <spinnerIcon v-if="busy" class="loadingSpinner btnSpinner" :size="18" />
                    <span>{{ busy ? "正在同步登录状态…" : "已完成授权，立即同步" }}</span>
                  </button>
                  <button
                    type="button"
                    v-if="!pending.completing && pending.verificationUri"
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
                    <spinnerIcon v-if="busy" class="loadingSpinner btnSpinner" :size="18" />
                    <span>
                      {{ !currentSite?.available ? "当前渠道不可用" : busy ? "正在发起授权…" : `前往浏览器登录 ${siteName(siteId)}` }}
                    </span>
                  </button>
                </div>
              </div>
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

            <section v-if="canShowUsageActivity && !pending" class="mobileSectionGroup" aria-label="Token 活跃度">
              <h3 class="mobileSectionHeading">Token 活跃度</h3>
              <tokenUsageActivity :visible="visible" :refreshKey="usageRefreshKey" @unavailable="usageUnavailable = $event" />
            </section>
          </template>
        </template>

        <!-- 桌面端原有排版与浏览器授权流程 -->
        <template v-else>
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
                    <span class="settingTag">{{ siteName(actualTenant) }}</span>
                  </div>
                  <p class="userHandle">{{ user.username }}</p>
                  <p v-if="botOwnership?.matches" class="userHandle">本机对话属于当前账号</p>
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
                <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" @click="switchAccount(actualTenant)">切换账号</actionButton>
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
                    <span>{{ actualTenant === "coda" ? "安全设置" : "站点控制台" }}</span>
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
                  <span id="loginEntryTitle" class="settingRowTitle">{{ siteName("coda") }}</span>
                </div>
                <div class="settingRowControl">
                  <actionButton variant="ink" size="medium" compactTouch :loading="busy" :disabled="!codaSite?.available" @click="codaSite && quickLogin(codaSite)">
                    {{ codaSite?.available ? "登录" : "暂时不可用" }}
                  </actionButton>
                </div>
              </div>
              <div v-if="partnerSites.length" class="loginGroup">
                <div class="settingSubTitle">其他账号登录</div>
                <div class="partnerSites" role="group" aria-label="其他账号登录">
                  <actionButton
                    v-for="site in partnerSites"
                    :key="site.id"
                    variant="secondary"
                    size="medium"
                    compactTouch
                    :disabled="busy || !site.available"
                    @click="quickLogin(site)"
                  >
                    <img v-if="siteLogos[site.id]" class="siteLogo" :src="siteLogos[site.id]" alt="" />
                    <span>{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
                  </actionButton>
                </div>
              </div>
              <div v-if="offlineEntry" class="loginGroup">
                <div class="settingSubTitle">或离线使用</div>
                <div class="partnerSites">
                  <actionButton variant="secondary" size="medium" compactTouch @click="openOfflineProviders">
                    <icon-server-cog :size="16" aria-hidden="true" />
                    <span>离线模式 · 自定义供应商</span>
                  </actionButton>
                </div>
              </div>
            </section>
          </div>
          <section v-if="canShowUsageActivity && !pending" class="usageActivitySection" aria-label="Token 活跃度">
            <div class="settingSubTitle">Token 活跃度</div>
            <tokenUsageActivity :visible="visible" :refreshKey="usageRefreshKey" @unavailable="usageUnavailable = $event" />
          </section>
          <footer v-if="user && switcherSites.length" class="siteFooter">
            <div class="settingSubTitle">切换账号渠道</div>
            <div class="siteSwitcher" role="group" aria-label="切换站点">
              <actionButton
                v-for="site in switcherSites"
                :key="site.id"
                variant="secondary"
                size="medium"
                compactTouch
                :disabled="busy || !site.available"
                @click="changeSite(site.id)"
              >
                <span>{{ site.available ? siteName(site.id) : `${siteName(site.id)}（暂时不可用）` }}</span>
              </actionButton>
            </div>
          </footer>
        </template>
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
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import {
  IconChevronRight,
  IconExternalLink,
  IconLogout,
  IconRefresh,
  IconServerCog,
  IconUpload,
} from "@tabler/icons-vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import { clientApi } from "@coda/contracts/clientApi";
import { confirmDialog } from "@/components/ui/confirmDialog";
import type { ClientBotOwnership, ClientBotSpace, ClientBotSpaceChange, ClientLoginProgress } from "@coda/contracts/clientPolicy";
import { tenantLabels, type SiteEntitlement, type TenantId } from "@coda/identity/types";
import {
  clearBrokenAccountAvatar,
  refreshAccountAvatar,
  resetAccountAvatar,
  uploadAccountAvatar,
  useAccountAvatar,
} from "@/lib/accountAvatar";
import { accountCacheRevision, currentAccountScopeKey, markDesktopAccountInvalidated, peekDesktopAccount, selectSite, selectedSite, syncDesktopAccountSnapshot } from "@/lib/cloudClient";
import { isWeb } from "@/lib/host";
import { isMobile } from "@/lib/platform";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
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
const canShowUsageActivity = computed(() => showUsageActivity && !isWeb && !usageUnavailable.value);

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
type SiteEntry = { id: TenantId; label: string; available: boolean };

const siteLogos: Partial<Record<TenantId, string>> = { coda: "/favicon.svg", siteA: "/aitreezLogo.png", siteB: "/xpeachLogo.png" };

const defaultSites: SiteEntry[] = [
  { id: "coda", label: tenantLabels.coda, available: true },
];

const sites = ref<SiteEntry[]>([]);
const siteId = ref<TenantId>("coda");
const enabled = ref(false);
const user = ref<IdentityUser>();
const botOwnership = ref<ClientBotOwnership>();
const botSpace = ref<ClientBotSpace>();
const spaceTitle = computed(() => {
  const space = botSpace.value;
  if (space?.pending) return space.independent ? "下次启动将回到原空间" : "下次启动将进入独立空间";
  return space?.independent ? "正在使用独立空间" : "在此设备上独立同步";
});
const spaceButton = computed(() => {
  if (botSpace.value?.pending) return "取消切换";
  return botSpace.value?.independent ? "返回原空间" : "使用独立空间";
});
const spaceDetail = computed(() => {
  if (botSpace.value?.pending) return "请先保存工作，再完全退出并重新打开 Coda。切换后请核对账号，重新连接并绑定主工作机。";
  if (botSpace.value?.independent) return "返回后将恢复原空间的对话和设置。独立空间的数据会保留，登录账号不变。";
  return "当前账号将使用单独的对话、附件、设置和设备授权。首次使用需重新配置，原空间的数据会保留。";
});
const ownerLabel = computed(() => {
  const owner = botOwnership.value;
  if (!isValidSiteId(owner?.tenant)) return "最初在本机登录的账号（未保存账号提示）";
  const channel = sites.value.find(site => site.id === owner.tenant)?.label || siteName(owner.tenant);
  return owner.usernameHint ? `「${channel} · ${owner.usernameHint}」` : `最初登录的「${channel}」账号`;
});
const entitlement = ref<SiteEntitlement | null>(null);
const pending = ref<PendingLogin | null>(null);
const busy = ref(false);
const loaded = ref(false);
const error = ref("");
const notice = ref("");
const avatarFileInput = ref<HTMLInputElement | null>(null);
const avatarSaving = ref(false);
const customAvatarUrl = useAccountAvatar();
const canManageAvatar = computed(() => !isWeb && Boolean(user.value));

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

const displaySites = computed<SiteEntry[]>(() => {
  const active = sites.value.filter(item => item.available);
  return active.length ? active : defaultSites;
});
const mobileSites = computed<SiteEntry[]>(() => displaySites.value);
const actualTenant = computed<TenantId>(() => user.value?.tenant ?? siteId.value);
const currentSite = computed(() => displaySites.value.find(item => item.id === siteId.value) ?? displaySites.value[0]);
const codaSite = computed(() => displaySites.value.find(item => item.id === "coda"));
const partnerSites = computed(() => displaySites.value.filter(item => item.id !== "coda" && item.available));
const switcherSites = computed(() => (isMobile ? mobileSites.value : displaySites.value).filter(item => item.id !== actualTenant.value && item.available));

function isValidSiteId(value: unknown): value is TenantId {
  return value === "coda" || value === "siteA" || value === "siteB";
}

function siteName(id: TenantId) {
  return tenantLabels[id] ?? id;
}

async function request<T>(path: string, post = false, body: unknown = {}): Promise<T> {
  const response = await fetchRequest(path.startsWith("/") ? path : `/api/desktop/account/${path}`, {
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
      markDesktopAccountInvalidated();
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
  botOwnership.value = undefined;
  botSpace.value = undefined;
  entitlement.value = null;
  pending.value = null;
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
  const startRevision = accountCacheRevision();
  const startScope = currentAccountScopeKey();
  const result = await request<{
    enabled: boolean;
    origin: string;
    sites?: SiteEntry[];
    signedIn?: boolean;
    user?: IdentityUser;
    botOwnership?: ClientBotOwnership;
    botSpace?: ClientBotSpace;
    pending: Authorization | null;
  }>(`status?${new URLSearchParams({ siteId: siteId.value })}`);
  if (current !== generation || startScope !== currentAccountScopeKey()) return;
  enabled.value = result.enabled;
  loaded.value = true;
  if (result.sites?.length) sites.value = result.sites;
  botOwnership.value = undefined;
  botSpace.value = undefined;
  if (startRevision !== accountCacheRevision()) {
    const latest = peekDesktopAccount();
    if (latest?.signedIn && latest.user) {
      pending.value = null;
      const tenant = syncAuthenticatedTenant({ ...latest.user, tenant: latest.tenant });
      user.value = { ...latest.user, tenant };
      await loadEntitlement(current, tenant);
    } else {
      pending.value = result.pending;
      user.value = undefined;
      entitlement.value = null;
      normalizeMobileSiteSelection();
      selectSite(siteId.value);
    }
    return;
  }
  pending.value = result.pending;
  const currentUser = result.signedIn ? (result.user ?? await client.me(siteId.value)) : undefined;
  if (current !== generation || startScope !== currentAccountScopeKey()) return;
  if (startRevision !== accountCacheRevision()) {
    const latest = peekDesktopAccount();
    if (latest?.signedIn && latest.user) {
      pending.value = null;
      const tenant = syncAuthenticatedTenant({ ...latest.user, tenant: latest.tenant });
      user.value = { ...latest.user, tenant };
      await loadEntitlement(current, tenant);
    } else {
      user.value = undefined;
      entitlement.value = null;
    }
    return;
  }
  botSpace.value = result.botSpace;
  user.value = currentUser;
  if (currentUser) {
    botOwnership.value = result.botOwnership;
    const tenant = syncAuthenticatedTenant(currentUser);
    syncOwnSnapshot(
      { enabled: result.enabled, signedIn: true, tenant, user: { ...currentUser, tenant } },
      accountCacheRevision(),
      startScope,
    );
    await loadEntitlement(current, tenant);
  } else {
    entitlement.value = null;
    syncOwnSnapshot(
      { enabled: result.enabled, signedIn: false, tenant: siteId.value },
      accountCacheRevision(),
      startScope,
    );
    normalizeMobileSiteSelection();
    selectSite(siteId.value);
  }
}

function load() {
  return perform(async current => {
    await readStatus(current);
    void refreshAccountAvatar();
  });
}

function refreshStatus() {
  if (showUsageActivity && !isWeb) {
    usageUnavailable.value = false;
    usageRefreshKey.value += 1;
  }
  return load();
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

function selectMobileSite(value: TenantId) {
  if (busy.value || value === siteId.value) return;
  resetSite();
  siteId.value = value;
  selectSite(value);
}

function start(targetSiteId: TenantId = siteId.value) {
  return perform(async current => {
    const result = await request<Authorization>("start", true, { siteId: targetSiteId });
    if (current !== generation) return;
    pending.value = result;
    openAuthorization(result.verificationUri);
  });
}

function openAuthorization(url?: string) {
  if (disposed || !url) return;
  window.open(url, "_blank", "noopener,noreferrer");
}

// 本机必须先退出当前账号才能发起新登录；授权页带 select_account，桌面与手机都在浏览器的账号中心完成登录与人机验证。
function switchAccount(targetSiteId: TenantId) {
  return perform(async current => {
    const result = await client.logout(actualTenant.value);
    if (current !== generation) return;
    clearSite();
    siteId.value = isMobile && !mobileSites.value.some(item => item.id === targetSiteId) ? "coda" : targetSiteId;
    selectSite(siteId.value);
    emitAccountAuthenticated();
    const authorization = await request<Authorization>("start", true, { siteId: siteId.value });
    if (current !== generation) return;
    pending.value = authorization;
    openAuthorization(authorization.verificationUri);
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

function poll() {
  return perform(async current => {
    const result = await request<ClientLoginProgress & { user?: IdentityUser }>("poll", true, { siteId: siteId.value });
    if (current !== generation) return;
    if (result.state === "pending") {
      pending.value = { ...pending.value, completing: result.completing === true };
      return;
    }
    if (result.state === "authenticated" && result.user) {
      retryPoll = false;
      user.value = result.user;
      botOwnership.value = result.botOwnership;
      botSpace.value = result.botSpace;
      pending.value = null;
      notice.value = "客户端已登录";
      const tenant = syncAuthenticatedTenant(result.user);
      await loadEntitlement(current, tenant);
      if (current !== generation) return;
      emitAccountAuthenticated(true);
      syncOwnSnapshot({ enabled: true, signedIn: true, tenant, user: { ...result.user, tenant } });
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
  if (disposed || dispatchingOwnAuthEvent) return;
  botOwnership.value = undefined;
  botSpace.value = undefined;
  const next = selectedSite();
  const hadUser = Boolean(user.value);
  generation += 1;
  clearTimeout(timer);
  retryPoll = false;
  busy.value = false;
  siteId.value = next;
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
  clearSite();
}

function onAccountReplaced() {
  if (disposed || dispatchingOwnAuthEvent) return;
  botOwnership.value = undefined;
  botSpace.value = undefined;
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
  const tenant = isValidSiteId(latest.tenant) ? latest.tenant : siteId.value;
  siteId.value = tenant;
  user.value = { ...latest.user, tenant };
  // 其他窗口切换了账号，公共缓存没有本机对话归属。
  if (currentAccountScopeKey() === "local") void perform(readStatus);
  else void loadEntitlement(generation, tenant);
}

async function changeSpace() {
  const space = botSpace.value;
  if (!space || busy.value) return;
  if (!space.pending) {
    try {
      await confirmDialog.confirm(spaceDetail.value + " 完全退出并重新打开 Coda 后生效。", spaceButton.value, {
        confirmButtonText: "下次启动时切换", cancelButtonText: "取消",
      });
    } catch {
      return;
    }
  }
  if (space !== botSpace.value || currentAccountScopeKey() !== "local") return;
  await perform(async current => {
    const body: ClientBotSpaceChange = { revision: space.revision };
    const result = await request<ClientBotSpace | null>(clientApi.desktopAccountSpace.path, true, body);
    if (current === generation) botSpace.value = result ?? undefined;
  });
}

function logout() {
  return perform(async current => {
    const result = await client.logout(actualTenant.value);
    if (current !== generation) return;
    const reloadSpace = botSpace.value?.pending || botSpace.value?.independent;
    clearSite();
    selectSite(siteId.value);
    emitAccountAuthenticated();
    if (reloadSpace) await readStatus(current);
    if (current !== generation) return;
    if (!result.upstreamSignedOut) error.value = "本机已退出，云端暂未确认撤销设备授权";
  });
}

onMounted(() => {
  siteId.value = selectedSite();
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

  .spaceDetail {
    margin: 0 0 var(--uiSpace8);
  }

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

  &.isMobilePanel {
    gap: var(--uiSpace20);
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

  // 移动端卡片与表单版式（全局卡片统一 12px 圆角 + 棱线，D43、D46）
  .mobileCard {
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: none;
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
        box-shadow: none;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFillStrong);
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
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);

    &:hover:not(:disabled) {
      background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk));
    }

    &:focus-visible {
      outline: none;
      background: var(--uiInkFillPressed);
    }
  }

  .mobileSecondaryBtn {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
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
        padding: 0;
        border: 0;
        overflow: hidden;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
        font-size: var(--uiFontHeading);
        font-weight: 600;
        cursor: pointer;

        &:disabled {
          cursor: default;
        }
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
          background: var(--uiFillStrong);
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

      .siteLogo {
        flex-shrink: 0;
        width: 16px;
        aspect-ratio: 1;
        border-radius: var(--uiRadiusSm);
        object-fit: cover;
      }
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

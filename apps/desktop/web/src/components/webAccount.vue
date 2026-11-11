<template>
  <section class="webAccount" aria-label="当前账号" :aria-busy="loadingEntitlement || signingOut || switching">
    <dl class="accountInfo">
      <dt>账号</dt>
      <dd>{{ user?.displayName || user?.username || "未登录" }}</dd>
      <dt>用户名</dt>
      <dd>{{ user?.username || "—" }}</dd>
      <dt>账号类型</dt>
      <dd>{{ tenantLabels[tenant] }}</dd>
      <dt>当前套餐</dt>
      <dd>{{ planText }}</dd>
      <dt>剩余额度</dt>
      <dd>{{ quotaText }}</dd>
      <dt>可用模型</dt>
      <dd>{{ modelsText }}</dd>
    </dl>
    <div v-if="entitlement?.manageUrl || entitlement?.rechargeUrl || ssoRebateHref" class="entitlementLinks">
      <el-button
        v-if="entitlement?.manageUrl"
        tag="a"
        :href="entitlement.manageUrl"
        target="_blank"
        rel="noopener noreferrer">
        <span>{{ tenant === "coda" ? "账户中心" : "站点控制台" }}</span>
        <icon-external-link :size="14" aria-hidden="true" />
      </el-button>
      <el-button
        v-if="entitlement?.rechargeUrl"
        tag="a"
        :href="entitlement.rechargeUrl"
        target="_blank"
        rel="noopener noreferrer">
        <span>充值</span>
        <icon-external-link :size="14" aria-hidden="true" />
      </el-button>
      <el-button
        v-if="ssoRebateHref"
        tag="a"
        :href="ssoRebateHref"
        target="_blank"
        rel="noopener noreferrer">
        <span>关联 Coda 账号领返利</span>
        <icon-external-link :size="14" aria-hidden="true" />
      </el-button>
    </div>
    <el-alert v-if="error" type="error" :title="error" :closable="false" />
    <div class="accountActions">
      <el-button :loading="switching" :disabled="sessionBusy || signingOut" @click="switchAccount">
        <icon-arrows-exchange v-if="!switching" :size="16" aria-hidden="true" />
        <span>{{ switching ? "正在跳转…" : "切换账号" }}</span>
      </el-button>
      <el-button type="danger" :loading="signingOut" :disabled="sessionBusy || switching" @click="signOut">
        <icon-logout v-if="!signingOut" :size="16" aria-hidden="true" />
        <span>{{ signingOut ? "正在退出…" : "退出登录" }}</span>
      </el-button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconArrowsExchange, IconExternalLink, IconLogout } from "@tabler/icons-vue";
import { tenantLabels, type SiteEntitlement } from "@coda/identity/types";
import { readEntitlement } from "@/lib/cloudClient";
import { isRecovering, isRemoteTransitioning, logout, message, onSessionNotice, sessionUser, startLogin } from "@/lib/webSession";

const user = sessionUser();
const tenant = user?.tenant ?? "coda";
const ssoRebateHref = computed(() => {
  if (tenant === "coda" || !user?.issuer) return "";
  try {
    return `${new URL(user.issuer).origin}/sso/`;
  } catch {
    return "";
  }
});
const entitlement = ref<SiteEntitlement | null>(null);
const loadingEntitlement = ref(false);
const signingOut = ref(false);
const switching = ref(false);
const error = ref("");
const sessionBusy = ref(isRemoteTransitioning());
const stopSessionNotice = onSessionNotice(() => { sessionBusy.value = isRemoteTransitioning(); });
onBeforeUnmount(stopSessionNotice);

const planText = computed(() => {
  if (loadingEntitlement.value && !entitlement.value) return "读取中…";
  if (!entitlement.value) return "—";
  const statusLabel = entitlement.value.status === "active" ? "正常" : entitlement.value.status;
  return `${entitlement.value.plan.name} · ${statusLabel}`;
});

const quotaText = computed(() => {
  if (loadingEntitlement.value && !entitlement.value) return "读取中…";
  if (!entitlement.value) return "—";
  return entitlement.value.quota ? `${entitlement.value.quota.remaining} ${entitlement.value.quota.unit}` : "站点未提供";
});

const modelsText = computed(() => {
  if (loadingEntitlement.value && !entitlement.value) return "读取中…";
  if (!entitlement.value) return "—";
  return `${entitlement.value.modelIds.length} 个`;
});

async function loadEntitlement() {
  loadingEntitlement.value = true;
  try {
    const result = await readEntitlement(tenant);
    entitlement.value = result;
    if (!result && !error.value) error.value = "暂时读取不到账号额度信息，请稍后重试";
  } finally {
    loadingEntitlement.value = false;
  }
}
onMounted(() => { void loadEntitlement(); });

function switchAccount() {
  if (switching.value || signingOut.value || sessionBusy.value) return;
  error.value = "";
  try {
    startLogin(tenant, { prompt: "select_account" });
    switching.value = true;
  } catch (cause) {
    error.value = message(cause);
  }
}

async function signOut() {
  if (signingOut.value || switching.value) return;
  signingOut.value = true;
  error.value = "";
  try { await logout(); }
  catch (cause) {
    if (!isRecovering(cause)) error.value = message(cause);
    signingOut.value = false;
  }
}
</script>

<style lang="scss" scoped>
.webAccount {
  display: grid;
  gap: var(--uiSpace16);
  width: 100%;

  .accountInfo {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: var(--uiSpace8) var(--uiSpace16);
    margin: 0;
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);

    dt { color: var(--uiTextSecondary); }
    dd {
      margin: 0;
      font-variant-numeric: tabular-nums;
      overflow-wrap: anywhere;
    }
  }

  .entitlementLinks,
  .accountActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);

    > .el-button {
      flex: 1 1 auto;
      margin: 0;
      text-decoration: none;
    }
  }
}
</style>

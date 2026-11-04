<template>
  <section class="webAccount" aria-label="当前账号">
    <dl class="accountInfo">
      <dt>账号</dt>
      <dd>{{ user?.displayName || user?.username || "未登录" }}</dd>
      <dt>用户名</dt>
      <dd>{{ user?.username || "—" }}</dd>
      <dt>账号类型</dt>
      <dd>{{ tenantLabels[user?.tenant ?? "coda"] }}</dd>
    </dl>
    <el-alert v-if="error" type="error" :title="error" :closable="false" />
    <el-button :loading="signingOut" :disabled="sessionBusy" @click="signOut">
      <icon-logout :size="16" aria-hidden="true" />
      <span>{{ signingOut ? "正在退出…" : "退出登录" }}</span>
    </el-button>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { tenantLabels } from "@coda/identity/types";
import { isRecovering, isRemoteTransitioning, logout, message, onSessionNotice, sessionUser } from "@/lib/webSession";

const user = sessionUser();
const signingOut = ref(false);
const error = ref("");
const sessionBusy = ref(isRemoteTransitioning());
const stopSessionNotice = onSessionNotice(() => { sessionBusy.value = isRemoteTransitioning(); });
onBeforeUnmount(stopSessionNotice);

async function signOut() {
  if (signingOut.value) return;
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
  gap: 16px;

  .accountInfo {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 8px 16px;
    margin: 0;

    dt { color: var(--uiTextSecondary); }
    dd { margin: 0; overflow-wrap: anywhere; }
  }
}
</style>

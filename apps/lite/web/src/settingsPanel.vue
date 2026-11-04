<template>
  <section class="panel settingsPanel">
    <header class="panelHeader"><h2>账号设置</h2><button :disabled="busy" @click="load">重新读取</button></header>
    <p v-if="notice" role="status" class="noticeBox">{{ notice }}</p>
    <section class="entitlementPanel" aria-labelledby="entitlementHeading">
      <h3 id="entitlementHeading">当前站点权益</h3>
      <p v-if="entitlementError" role="alert" class="errorBox">{{ entitlementError }}</p>
      <template v-else-if="entitlement">
        <div class="fieldGrid">
          <p><strong>状态</strong><br />{{ statusLabels[entitlement.status] }}</p>
          <p><strong>套餐</strong><br />{{ entitlement.plan.name }}（{{ entitlement.plan.code }}）</p>
          <p><strong>剩余额度</strong><br />{{ entitlement.quota ? `${entitlement.quota.remaining} ${entitlement.quota.unit}` : "站点未提供额度信息" }}</p>
          <p><strong>可用模型</strong><br />{{ entitlement.modelIds.length ? `${entitlement.modelIds.length} 个` : "当前没有可用模型" }}</p>
        </div>
        <p v-if="entitlement.modelIds.length" class="mutedText">模型：{{ entitlement.modelIds.join("、") }}</p>
        <div class="buttonRow">
          <a :href="entitlement.manageUrl" target="_blank" rel="noopener noreferrer">站点管理</a>
          <a :href="entitlement.rechargeUrl" target="_blank" rel="noopener noreferrer">充值</a>
        </div>
      </template>
      <p v-else class="mutedText">正在读取站点权益…</p>
    </section>
    <form v-if="settings" @submit.prevent="savePreferences">
      <h3>显示偏好</h3><label>主题<select v-model="theme"><option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option></select></label>
      <button :disabled="busy" class="primaryButton">保存偏好</button>
    </form>
  </section>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import type { SiteEntitlement } from "@coda/identity/types";
import { message, request, type Settings } from "./api";
const emit = defineEmits<{ failure: [message: string]; theme: [value: "light" | "dark" | "system"] }>();
const settings = ref<Settings>();
const theme = ref<"light" | "dark" | "system">("system");
const entitlement = ref<SiteEntitlement | null>(null);
const entitlementError = ref("");
const statusLabels = { active: "正常", expired: "已过期", disabled: "已停用" } as const;
const busy = ref(false);
const notice = ref("");
async function perform(action: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true; notice.value = "";
  try { await action(); } catch (cause) { emit("failure", message(cause)); }
  finally { busy.value = false; }
}
async function read() {
  const preferences = await request<Settings>("settings/get");
  settings.value = preferences; theme.value = preferences.preferences.ui?.theme ?? "system";
}
// 权益按当前会话所属站点读取；失败时只提示本面板，不伪造套餐、额度或模型。
async function readEntitlement() {
  entitlementError.value = "";
  try { entitlement.value = await request<SiteEntitlement>("account/entitlement"); }
  catch (cause) {
    if (cause instanceof DOMException && cause.name === "AbortError") return;
    entitlement.value = null; entitlementError.value = `权益读取失败：${message(cause)}`;
  }
}
// 两路请求都结束后才释放刷新锁，避免偏好先失败时锁提前放开、与仍在进行的权益请求并发。
function load() { return perform(async () => {
  const [settingsResult] = await Promise.allSettled([read(), readEntitlement()]);
  if (settingsResult.status === "rejected") throw settingsResult.reason;
}); }
function savePreferences() { return perform(async () => {
  const previous = settings.value!;
  settings.value = await request<Settings>("settings/save", { method: "PUT", body: { expectedRevision: previous.revision, preferences: { ...previous.preferences, ui: { ...previous.preferences.ui, theme: theme.value } } } });
  emit("theme", theme.value); notice.value = "偏好已保存";
}); }
onMounted(load);
</script>

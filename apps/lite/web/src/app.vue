<template>
  <main v-if="loading" class="startupPanel" aria-live="polite">正在读取账号…</main>
  <template v-else>
    <div v-if="error" class="globalNotice errorBox" role="alert"><span>{{ error }}</span><button @click="dismissError">关闭提示</button></div>
    <p v-if="offlineStatus" class="globalNotice" role="status">{{ offlineStatus }}</p>
    <section v-if="offline" class="startupPanel">
      <h1>本机音乐作品（只读）</h1>
      <button @click="offline = false">返回</button>
      <label>选择本机分区与工程<select v-model="localPartition"><option value="">请选择</option><option v-for="item in partitions" :key="JSON.stringify([item.userId, item.projectId])" :value="JSON.stringify([item.userId, item.projectId])">用户 {{ item.userId }} · 工程 {{ item.projectId }}</option></select></label>
      <musicLibrary v-if="selectedPartition" :key="localPartition" :userId="selectedPartition.userId" :projectId="selectedPartition.projectId" :readOnly="true" @failure="error = $event" />
    </section>
    <section v-else-if="!status" class="startupPanel"><button @click="boot">重新连接</button><button @click="openOffline">查看本机音乐作品</button></section>
    <template v-else-if="!user"><authPanel @authenticated="authenticated" /><button @click="openOffline">查看本机音乐作品</button></template>
    <div v-else-if="user" class="appShell" :inert="signingOut || switching">
      <p v-if="switching" class="globalNotice" role="status">账号正在其他标签页切换，本页暂时只读。</p>
      <aside class="sidebar"><div class="brandBlock"><strong class="brand">Coda Bot</strong><span class="mutedText">在线创作</span></div>
        <nav aria-label="创作功能"><button v-for="item in pages" :key="item.id" :class="{ activeButton: page === item.id }" :aria-current="page === item.id ? 'page' : undefined" @click="page = item.id">{{ item.label }}</button></nav>
        <div class="accountBlock"><strong>{{ user.displayName }}</strong><button :disabled="signingOut || switching" @click="logout">{{ signingOut ? '退出中…' : '退出登录' }}</button></div>
      </aside>
      <main class="workspace">
        <header class="workspaceHeader"><h1>{{ pages.find(item => item.id === page)?.label }}</h1><span class="mutedText">{{ user.username }}</span><button @click="openOffline">查看本机音乐作品</button></header>
        <projectPanel :key="user.id" :projectId="projectId" @select="projectId = $event" @origin="projectOrigin = $event" @failure="error = $event" />
        <settingsPanel v-if="page === 'settings'" :key="`settings:${user.id}`" @failure="error = $event" @theme="setTheme" />
        <template v-else-if="projectId">
          <chatPanel v-if="page === 'chat'" :key="`chat:${user.id}:${projectId}`" :userId="user.id" :projectId="projectId" :enabled="status.textEnabled" :locked="projectReadOnly" @failure="error = $event" />
          <mediaPanel v-if="page === 'media'" :key="`media:${user.id}:${projectId}`" :userId="user.id" :projectId="projectId" :enabled="status.generationEnabled" :locked="projectReadOnly" @failure="error = $event" @accepted="page = 'tasks'" />
          <assetsPanel v-if="page === 'assets'" :key="`assets:${user.id}:${projectId}`" :projectId="projectId" :locked="projectReadOnly" @failure="error = $event" />
          <tasksPanel v-if="page === 'tasks'" :key="`tasks:${user.id}:${projectId}`" :userId="user.id" :projectId="projectId" :locked="projectReadOnly" @failure="error = $event" />
          <musicComposer v-if="page === 'media'" :key="`music:${user.id}:${projectId}`" :userId="user.id" :projectId="projectId" :enabled="status.generationEnabled" :locked="projectReadOnly" :selectedSource="activeSource" @sourceConsumed="consumeSource" @failure="error = $event" @accepted="page = 'tasks'" />
          <musicLibrary v-if="page === 'assets'" :key="`library:${user.id}:${projectId}`" :userId="user.id" :projectId="projectId" :readOnly="projectReadOnly" @source="chooseSource" @failure="error = $event" />
        </template>
      </main>
    </div>
  </template>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { IdentityUser } from "@coda/identity/client";
import type { MusicSource } from "@coda/music";
import { clearFailureNotice, commitOidcLogin, identity, isRecovering, isRemoteTransitioning, isTransitioning, message, onSessionNotice, readFailureNotice, readIdentityAfterPendingChanges, request, resetSession, runCookieChange, saveFailureNotice, setExpectedUser, setIdentityMismatchHandler, setSignedOutHandler, type CloudStatus, type Settings } from "./api";
import type { ProjectOrigin } from "./api";
import authPanel from "./authPanel.vue";
import projectPanel from "./projectPanel.vue";
import chatPanel from "./chatPanel.vue";
import mediaPanel from "./mediaPanel.vue";
import assetsPanel from "./assetsPanel.vue";
import tasksPanel from "./tasksPanel.vue";
import musicComposer from "./musicComposer.vue";
import musicLibrary from "./musicLibrary.vue";
import { listMusicPartitions } from "./musicStorage";
import settingsPanel from "./settingsPanel.vue";
const pages = [{ id: "chat", label: "文本对话" }, { id: "media", label: "媒体生成" }, { id: "assets", label: "素材管理" }, { id: "tasks", label: "任务管理" }, { id: "settings", label: "账号设置" }];
const page = ref("chat");
const user = ref<IdentityUser | null>(null);
const status = ref<CloudStatus>();
const projectId = ref("");
// 桌面来源工程线上只读：页面隐藏/禁用写操作，服务端仍逐接口拒绝。
const projectOrigin = ref<ProjectOrigin>("cloud");
const projectReadOnly = computed(() => projectOrigin.value === "desktop");
const selectedSource = ref<{ id: string; userId: string; projectId: string; source: MusicSource }>();
const activeSource = computed(() => selectedSource.value?.userId === user.value?.id && selectedSource.value?.projectId === projectId.value ? selectedSource.value : undefined);
watch([projectId, () => user.value?.id], () => { selectedSource.value = undefined; }, { flush: "sync" });
function chooseSource(source: MusicSource) {
  if (!user.value || !projectId.value || projectReadOnly.value || switching.value) return;
  selectedSource.value = { id: crypto.randomUUID(), userId: user.value.id, projectId: projectId.value, source };
  page.value = "media";
}
function consumeSource(id: string) { if (selectedSource.value?.id === id) selectedSource.value = undefined; }
const loading = ref(true);
const signingOut = ref(false);
const switching = ref(false);
const error = ref("");
const offlineStatus = ref(import.meta.env.PROD ? "首次联网访问需完成离线资源准备后，才能断网打开本机作品。" : "");
const handleOfflineStatus = (event: Event) => { offlineStatus.value = (event as CustomEvent<string>).detail; };
window.addEventListener("cloudOfflineStatus", handleOfflineStatus);
const offline = ref(false);
const localPartition = ref("");
const partitions = ref<{ userId: string; projectId: string }[]>([]);
const selectedPartition = computed(() => partitions.value.find(item => JSON.stringify([item.userId, item.projectId]) === localPartition.value));
async function openOffline() {
  try { partitions.value = await listMusicPartitions(); localPartition.value = ""; offline.value = true; }
  catch (cause) { error.value = message(cause); }
}
function setTheme(theme: "light" | "dark" | "system") { document.documentElement.dataset.theme = theme; }
// 只有用户点「关闭提示」才同时清掉存储里的恢复提示；自动选择项目、切换页面都不算用户确认。
function dismissError() { error.value = ""; clearFailureNotice(); }
function clearUser() { resetSession(); setExpectedUser(""); user.value = null; projectId.value = ""; projectOrigin.value = "cloud"; page.value = "chat"; setTheme("system"); }
// 主题错误追加到当前提示，不覆盖已有内容（例如恢复原因）。
async function loadTheme() {
  try { const result = await request<Settings>("settings/get"); setTheme(result.preferences.ui?.theme ?? "system"); }
  catch (cause) {
    if (cause instanceof DOMException && cause.name === "AbortError") return;
    const failure = `主题读取失败：${message(cause)}`;
    error.value = error.value ? `${error.value}（${failure}）` : failure;
  }
}
setSignedOutHandler(() => { if (user.value && !signingOut.value && !isTransitioning()) { clearUser(); error.value = "登录已失效，请重新登录"; } });
setIdentityMismatchHandler(() => { if (user.value) { clearUser(); error.value = "页面登录身份已变化，请重新登录"; } });
// 主动登录成功时清掉旧提示（例如上次恢复留下的原因）及其存储；boot 不走这里，提示由 boot 自己保留。
async function authenticated(value: IdentityUser) {
  resetSession(); setExpectedUser(value.id); user.value = value; error.value = ""; clearFailureNotice();
  await loadTheme();
}
// 另一页改写共享 Cookie 时本页只暂时只读；需要重载时由 api 层负责，本页不自行导航。
const stopSessionNotice = onSessionNotice(() => {
  switching.value = isRemoteTransitioning();
});
const callbackErrorMessages: Record<string, string> = {
  invalid_callback: "登录回调参数无效，请重新发起登录",
  expired: "登录请求已过期，请重新发起登录",
  access_denied: "登录未完成或授权已拒绝",
  upstream_error: "服务暂时不可用，请稍后再试",
};

async function boot() {
  loading.value = true;
  const searchParams = new URLSearchParams(location.search);
  const authTicket = searchParams.get("auth_ticket");
  const callbackError = searchParams.get("auth_error");
  if (authTicket || callbackError) {
    searchParams.delete("auth_ticket");
    searchParams.delete("auth_error");
    const cleanQuery = searchParams.toString();
    history.replaceState({}, "", cleanQuery ? `${location.pathname}?${cleanQuery}` : location.pathname);
    if (callbackError) {
      saveFailureNotice(callbackErrorMessages[callbackError] ?? "登录验证未完成，请重新登录");
    }
  }
  // 恢复提示来自上一次按真实 Cookie 重载的失败；读取不删除，让它跨必要的补偿重载继续显示。
  const recovery = readFailureNotice();
  error.value = recovery;
  try {
    status.value = await request<CloudStatus>("status");
    // OIDC 回调票据在 Web Locks 内调用 /api/cloud/auth/commit 写入 Cookie、推进水位并广播 changed。
    let value: IdentityUser | null = null;
    try {
      value = authTicket
        ? await runCookieChange(() => commitOidcLogin(authTicket))
        : await readIdentityAfterPendingChanges(() => identity.me());
    } catch (cause) {
      if ((cause as { status?: number }).status !== 401) throw cause;
    }
    if (value) {
      if (authTicket) {
        error.value = "";
        clearFailureNotice();
      }
      resetSession(); setExpectedUser(value.id); user.value = value;
      await loadTheme();
    }
  } catch (cause) {
    if (isRecovering(cause)) return;
    // 恢复过程本身失败时保留原有恢复提示，两份信息都不丢。
    const failure = `恢复失败：${message(cause)}`;
    error.value = recovery ? `${recovery}（${failure}）` : failure;
  }
  finally { loading.value = false; }
}
// 退出成功后由本页清空界面；失败或结果不确定时按真实 Cookie 重载（runCookieChange 内处理）。
async function logout() {
  if (signingOut.value || switching.value) return;
  signingOut.value = true;
  resetSession();
  try {
    const result = await runCookieChange(() => identity.logout());
    clearUser();
    if (!result.upstreamSignedOut) error.value = "本站已退出，账号站点暂未确认退出";
  } catch (cause) { if (!isRecovering(cause)) error.value = message(cause); }
  finally { signingOut.value = false; }
}
onMounted(boot);
onBeforeUnmount(() => { stopSessionNotice(); window.removeEventListener("cloudOfflineStatus", handleOfflineStatus); });
</script>

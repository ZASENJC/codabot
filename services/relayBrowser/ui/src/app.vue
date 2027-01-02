<template>
  <main class="relayPage">
    <header class="topBar">
      <div class="brand"><img :src="logo" width="30" height="30" alt="" />Coda Bot</div>
      <actionButton size="large" variant="secondary" :aria-expanded="settingsOpen" aria-controls="preferences" @click="settingsOpen = !settingsOpen">
        <icon-settings aria-hidden="true" />设置
      </actionButton>
    </header>
    <section v-show="settingsOpen" id="preferences" class="preferences" aria-label="入口设置">
      <label>主题
        <select :value="preferences.theme" :disabled="busy || !canSave" @change="changeSetting('theme', $event)">
          <option value="system">跟随系统</option>
          <option value="light">浅色</option>
          <option value="dark">深色</option>
        </select>
      </label>
      <label>语言
        <select :value="preferences.language" :disabled="busy || !canSave" @change="changeSetting('language', $event)">
          <option value="system">跟随系统</option>
          <option v-for="item in supportedLocales" :key="item.code" :value="item.code">{{ item.name }}</option>
        </select>
      </label>
      <label>字体大小
        <select :value="preferences.fontScale" :disabled="busy || !canSave" @change="changeSetting('fontScale', $event)">
          <option v-for="size in scales" :key="size" :value="size">{{ size }}%</option>
        </select>
      </label>
    </section>
    <section class="panel" aria-labelledby="title">
      <div class="heading">
        <h1 id="title">连接我的电脑</h1>
        <actionButton size="large" variant="secondary" v-if="user" :disabled="busy" :loading="loading" @click="refresh">
          <icon-refresh v-if="!loading" aria-hidden="true" />刷新
        </actionButton>
      </div>
      <inlineAlert v-if="notice" type="error" :title="notice" />
      <inlineAlert v-if="error" type="error" :title="error" />
      <p v-if="transitioning" role="status">账号正在其他标签页操作，完成后再试</p>
      <p v-if="starting" role="status">正在读取账号…</p>
      <template v-else-if="!user">
        <p>登录与电脑相同的 Coda Bot 账号以使用接力。</p>
        <div class="actions">
          <actionButton size="large" variant="ink" :disabled="busy" @click="login(false)">登录</actionButton>
          <a href="https://codabot.app/#download" target="_blank" rel="noopener noreferrer">下载桌面版</a>
        </div>
      </template>
      <template v-else>
        <ul class="devices" :aria-busy="loading" aria-label="已登录同一账号的电脑">
          <li v-for="device in devices" :key="device.id">
            <icon-device-desktop class="computer" aria-hidden="true" />
            <div class="info">
              <strong>{{ device.name }}</strong>
              <small v-if="device.appVersion">v{{ device.appVersion }}</small>
              <p :class="{ online: device.online && device.enabled }">{{ stateText(device) }}</p>
              <p v-if="device.primaryDirectory" dir="ltr">主工作区目录：{{ device.primaryDirectory }}</p>
            </div>
            <div class="actions">
              <actionButton size="large" variant="secondary" v-if="!device.primary" :disabled="!device.online || busy || loading"
                :aria-label="(device.enabled ? '关闭接力 ' : '开启接力 ') + device.name" @click="toggle(device)">
                {{ device.enabled ? "关闭接力" : "开启接力" }}
              </actionButton>
              <actionButton size="large" variant="ink" :disabled="busy || !device.online || !device.enabled"
                :aria-label="'进入 ' + device.name" @click="enter(device)">进入</actionButton>
            </div>
          </li>
        </ul>
        <p v-if="!devices.length && loading" role="status">正在读取电脑列表…</p>
        <p v-else-if="!devices.length && !error">暂无在线电脑，请在电脑上登录同一账号。</p>
        <p v-else-if="devices.length" class="hint">进入该电脑接力后可点击右上角「远程桌面」查看或控制。</p>
        <footer>
          <div class="info">
            <strong>{{ user.displayName || user.username }}</strong>
            <p>{{ tenantLabels[user.tenant ?? "coda"] }} · {{ user.username }}</p>
          </div>
          <div class="actions">
            <actionButton size="large" variant="secondary" :disabled="busy" @click="login(true)">切换账号</actionButton>
            <actionButton size="large" variant="secondary" :disabled="busy" @click="signOut">退出登录</actionButton>
          </div>
        </footer>
      </template>
    </section>
  </main>
</template>

<script setup lang="ts">
import actionButton from "@coda/ui/actionButton";
import inlineAlert from "@coda/ui/inlineAlert";
import { computed, onBeforeUnmount, onMounted, ref, watch, watchEffect } from "vue";
import { IconDeviceDesktop, IconRefresh, IconSettings } from "@tabler/icons-vue";
import { detectLocale, locale, normalizeLocale, setLocale, supportedLocales } from "@coda/i18n/vue";
import { tenantLabels } from "@coda/identity/types";
import type { RelayDevice } from "@coda/contracts/browserRelay";
import logo from "../../../../brand/logo/web/favicon.svg";
import {
  bootSession, clearFailureNotice, isRecovering, isTransitioning, logout, message,
  onSessionNotice, readFailureNotice, request, savePreference, sessionUser as user, startLogin,
} from "./webSession";

const starting = ref(true);
const devices = ref<RelayDevice[]>([]);
const notice = ref("");
const error = ref("");
const loading = ref(false);
const pending = ref(false);
const transitioning = ref(isTransitioning());
const stopNotice = onSessionNotice(() => { transitioning.value = isTransitioning(); });
const busy = computed(() => starting.value || pending.value || transitioning.value);
const settingsOpen = ref(false);
const canSave = ref(false);
const guestKey = "coda.guestSettings";
const scales = [85, 90, 95, 100, 105, 110, 115, 120, 125];
type Settings = Record<string, unknown> & { ui?: Record<string, unknown> };
const settings = ref<Settings>({});
const preferences = computed(() => {
  const ui = settings.value.ui ?? {};
  return {
    theme: ui.theme === "light" || ui.theme === "system" ? ui.theme : "dark",
    language: normalizeLocale(ui.language) ?? "system" as const,
    fontScale: typeof ui.fontScale === "number" && scales.includes(ui.fontScale) ? ui.fontScale : 100,
  };
});
const scheme = matchMedia("(prefers-color-scheme: dark)");
const systemDark = ref(scheme.matches);
const systemLanguage = ref(detectLocale(navigator.languages));
function syncSystem() {
  systemDark.value = scheme.matches;
  systemLanguage.value = detectLocale(navigator.languages);
}
watchEffect(() => {
  const { theme, language, fontScale } = preferences.value;
  const root = document.documentElement;
  root.dataset.theme = theme === "system" ? (systemDark.value ? "dark" : "light") : theme;
  root.style.fontSize = fontScale + "%";
  root.style.setProperty("--uiFontScale", String(fontScale / 100));
  root.lang = language === "system" ? systemLanguage.value : language;
  setLocale(language === "system" ? systemLanguage.value : language);
});

function guestSettings(): Settings {
  const value = JSON.parse(localStorage.getItem(guestKey) ?? "{}");
  return value && typeof value === "object" && !Array.isArray(value) ? value : {};
}

async function changeSetting(key: keyof typeof preferences.value, event: Event) {
  const select = event.target as HTMLSelectElement;
  const value = key === "fontScale" ? Number(select.value) : select.value;
  select.value = String(preferences.value[key]);
  if (busy.value || !canSave.value) return;
  pending.value = true;
  error.value = "";
  try {
    const account = user.value;
    const saved = await savePreference(async () => {
      const current = account ? await request<Settings>("/api/settings/get") : guestSettings();
      const next = { ...current, ui: { ...current.ui, [key]: value } };
      if (account) await request("/api/settings/save", "PUT", { settings: next });
      else localStorage.setItem(guestKey, JSON.stringify(next));
      return next;
    });
    if (account === user.value) settings.value = saved;
  } catch (cause) {
    error.value = message(cause);
  } finally {
    pending.value = false;
  }
}

function login(switching: boolean) {
  if (busy.value) return;
  try {
    startLogin(switching ? "select_account" : undefined);
    pending.value = true;
  } catch (cause) {
    error.value = message(cause);
  }
}

async function signOut() {
  if (busy.value) return;
  pending.value = true;
  try {
    await logout();
  } catch (cause) {
    if (!isRecovering(cause)) error.value = message(cause);
    pending.value = false;
  }
}

function stateText(device: RelayDevice) {
  if (!device.online) {
    return device.lastSeenAt
      ? "离线 · 最后在线 " + new Date(device.lastSeenAt).toLocaleString(locale.value, { hour12: false })
      : "离线";
  }
  const state = device.primary ? "接力已开启 · 主工作区保持开启" : device.enabled ? "接力已开启" : "在线 · 接力未开启";
  return device.lanAddresses.length ? state + " · 内网可达（" + device.lanAddresses[0] + "）" : state;
}

function enter(device: RelayDevice) {
  if (transitioning.value || !device.online || !device.enabled) return;
  location.assign("/api/relay/open?" + new URLSearchParams({ deviceId: device.id, target: "coda" }));
}

let pollingPaused = false;
function handleDeviceError(cause: unknown) {
  if ((cause as { status?: number })?.status === 401) {
    devices.value = [];
    pollingPaused = true;
  }
  error.value = message(cause);
}

function poll() {
  if (!pollingPaused) void refresh();
}

async function toggle(device: RelayDevice) {
  if (busy.value || loading.value || !device.online || device.primary) return;
  pending.value = true;
  error.value = "";
  try {
    const updated = await request<RelayDevice>("/api/relay/toggle", "POST", { deviceId: device.id, enabled: !device.enabled });
    devices.value = devices.value.map(item => item.id === updated.id ? updated : item);
    if (!device.enabled && updated.enabled) enter(updated);
  } catch (cause) {
    handleDeviceError(cause);
  } finally {
    pending.value = false;
  }
}

async function refresh() {
  if (!user.value || loading.value || busy.value || document.hidden) return;
  loading.value = true;
  try {
    devices.value = await request<RelayDevice[]>("/api/relay/devices");
    pollingPaused = false;
    error.value = "";
  } catch (cause) {
    handleDeviceError(cause);
  } finally {
    loading.value = false;
  }
}

// 从登录页或已退出的接力页返回时，浏览器可能恢复旧 DOM 和旧账号。
function restore(event: PageTransitionEvent) {
  if (event.persisted) location.reload();
}

let timer: number | undefined;
watch(user, account => {
  if (account) return;
  window.clearInterval(timer);
  document.removeEventListener("visibilitychange", poll);
  devices.value = [];
  settings.value = {};
  settingsOpen.value = false;
});
onMounted(async () => {
  scheme.addEventListener("change", syncSystem);
  window.addEventListener("languagechange", syncSystem);
  window.addEventListener("pageshow", restore);
  try {
    await bootSession();
    notice.value = readFailureNotice();
    clearFailureNotice();
    canSave.value = true;
    settings.value = user.value ? await request<Settings>("/api/settings/get") : guestSettings();
  } catch (cause) {
    if (!isRecovering(cause)) notice.value = message(cause);
  } finally {
    starting.value = false;
  }
  if (user.value) {
    void refresh();
    timer = window.setInterval(poll, 10000);
    document.addEventListener("visibilitychange", poll);
  }
});
onBeforeUnmount(() => {
  stopNotice();
  window.clearInterval(timer);
  scheme.removeEventListener("change", syncSystem);
  window.removeEventListener("languagechange", syncSystem);
  window.removeEventListener("pageshow", restore);
  document.removeEventListener("visibilitychange", poll);
});
</script>

<style scoped>
:global(body) { margin: 0; background: var(--uiBgApp); color: var(--uiTextPrimary); font-family: system-ui, sans-serif; }
.relayPage { max-width: 46rem; margin: auto; padding: max(1rem, env(safe-area-inset-top)) 1rem 2rem; }
.topBar, .brand, .heading, .actions, .devices li, footer, .preferences, label { display: flex; align-items: center; gap: .75rem; }
.topBar, .heading, footer { justify-content: space-between; }
.brand { font-size: 1.1rem; font-weight: 650; }
.preferences, .actions, footer, .devices li { flex-wrap: wrap; }
.preferences { margin-top: 1rem; justify-content: flex-end; }
.panel { margin-top: clamp(2rem, 11vh, 7rem); padding: clamp(1.25rem, 5vw, 2.25rem); background: var(--uiBgSurface); border-radius: var(--uiRadiusLg); box-shadow: var(--uiShadowFloat); }
h1 { margin: 0; font-size: 1.45rem; letter-spacing: -.025em; }
p, small, label { color: var(--uiTextSecondary); font-size: .875rem; line-height: 1.6; }
p { margin: .4rem 0 0; }
.panel > .actions, .devices { margin: 1.5rem 0 0; }
.devices { list-style: none; padding: 0; }
.devices li, footer { border-top: 1px solid var(--uiBorderSubtle); padding: 1.25rem 0; }
footer { padding-bottom: 0; margin-top: 1.25rem; }
.info { flex: 1 1 14rem; min-width: 0; overflow-wrap: anywhere; }
small { margin-left: .5rem; }
.computer { color: var(--uiTextSecondary); flex: none; }
select, a { font: inherit; font-size: .9rem; }
select { min-height: 2.75rem; color: inherit; background: var(--uiFillDefault); padding: .5rem .875rem; border: 0; border-radius: var(--uiRadiusSm); cursor: pointer; }
.actionButton svg { width: 1.125rem; height: 1.125rem; }
:disabled { opacity: .55; cursor: default; }
a { color: var(--uiBrandText); }
:focus-visible { outline: 2px solid var(--uiBrandText); outline-offset: 3px; }
.inlineAlert { margin-top: 1rem; }
.online { color: var(--uiSuccessText); }
</style>

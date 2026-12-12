<template>
  <div class="startupPanel" :aria-busy="loading || saving">
    <inlineAlert v-if="error" class="startupAlert" :title="error" type="error" showIcon />

    <div class="settingRow">
      <div class="settingRowText">
        <div :id="autoStartId" class="settingRowTitle">开机自动启动</div>
        <div class="settingRowDesc">
          {{ startup?.supported === false ? "当前运行环境不支持开机自启。" : "登录系统后自动启动本机应用，便于随时响应与跨端接力在线。" }}
        </div>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="startup?.autoStart ?? false"
          :loading="savingField === 'autoStart'"
          :disabled="!startup || !startup.supported || saving"
          :aria-labelledby="autoStartId"
          @change="value => saveStartup('autoStart', { autoStart: value })" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div :id="startHiddenId" class="settingRowTitle">无窗启动（仅托盘）</div>
        <div class="settingRowDesc">启动时不自动弹出主窗口，只保留系统托盘图标，可随时从托盘打开。</div>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="startup?.startHidden ?? false"
          :loading="savingField === 'startHidden'"
          :disabled="!startup || saving"
          :aria-labelledby="startHiddenId"
          @change="value => saveStartup('startHidden', { startHidden: value })" />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from "vue";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { patchLocalSettings } from "@/stores/settings";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";

type ApiResponse<T> = { code: number; data?: T; message?: string };
type StartupStatus = {
  supported: boolean;
  autoStart: boolean;
  startHidden: boolean;
};
type StartupField = "autoStart" | "startHidden";

const props = defineProps<{ visible?: boolean }>();
const idPrefix = useId();
const autoStartId = `${idPrefix}-autoStart`;
const startHiddenId = `${idPrefix}-startHidden`;
const desktopHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

const startup = ref<StartupStatus>();
const loading = ref(false);
const savingField = ref<StartupField | null>(null);
const saving = computed(() => savingField.value !== null);
const error = ref("");
let readController: AbortController | undefined;

function errorMessage(cause: unknown, fallback: string) {
  if (axios.isAxiosError(cause)) return cause.response?.data?.message || cause.message || fallback;
  return cause instanceof Error ? cause.message : fallback;
}

async function loadStartup() {
  if (!isDesktop || isRemoteConnection || saving.value) return;
  readController?.abort();
  const controller = new AbortController();
  readController = controller;
  loading.value = true;
  try {
    const { data } = await axios.get<ApiResponse<StartupStatus>>("/api/desktop/startup", {
      headers: desktopHeaders,
      signal: controller.signal,
    });
    if (readController !== controller) return;
    if (data.code !== 200 || !data.data) throw new Error(data.message || "读取启动设置失败");
    startup.value = data.data;
    error.value = "";
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch (cause) {
    if (axios.isCancel(cause) || readController !== controller) return;
    error.value = errorMessage(cause, "读取启动设置失败");
  } finally {
    if (readController === controller) {
      readController = undefined;
      loading.value = false;
    }
  }
}

async function saveStartup(field: StartupField, patch: { autoStart?: boolean; startHidden?: boolean }) {
  if (!isDesktop || isRemoteConnection || saving.value) return;
  readController?.abort();
  readController = undefined;
  loading.value = false;
  savingField.value = field;
  error.value = "";
  try {
    const { data } = await axios.post<ApiResponse<StartupStatus>>("/api/desktop/startup", patch, { headers: desktopHeaders });
    if (data.code !== 200 || !data.data) throw new Error(data.message || "保存启动设置失败");
    startup.value = data.data;
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch (cause) {
    toast.error(errorMessage(cause, "保存启动设置失败"));
  } finally {
    savingField.value = null;
  }
}

function refreshWhenActive() {
  if (props.visible && !document.hidden) void loadStartup();
}

watch(() => props.visible, visible => {
  if (visible) void loadStartup();
  else readController?.abort();
}, { immediate: true });

onMounted(() => {
  document.addEventListener("visibilitychange", refreshWhenActive);
  window.addEventListener("focus", refreshWhenActive);
});
onBeforeUnmount(() => {
  readController?.abort();
  document.removeEventListener("visibilitychange", refreshWhenActive);
  window.removeEventListener("focus", refreshWhenActive);
});
</script>

<style lang="scss" scoped>
.startupPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .startupAlert {
    margin-bottom: var(--uiSpace8);
  }
}
</style>

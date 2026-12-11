<template>
  <modalDialog v-model="visible" class="relayDialog" title="接力" width="480px" alignCenter @open="startPolling" @close="stopPolling">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-device-desktop aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">接力</span>
      <span class="dialogSubtitle">打开我的电脑上的项目</span>
    </template>
    <div class="relayHeaderBar">
      <span class="relayHint">仅可使用当前登录账号有权限的站点模型</span>
      <actionButton iconOnly size="medium" compactTouch :loading="loading" :disabled="!!switching" aria-label="刷新电脑列表" title="刷新电脑列表" @click="refresh">
        <icon-refresh :size="16" aria-hidden="true" />
      </actionButton>
    </div>
    <div class="deviceList" :aria-busy="loading">
      <loadingMask :loading="loading" />
      <p v-if="!loading && !devices.length" class="dialogMessage">暂无在线电脑，请在电脑上登录同一账号。</p>
      <div v-for="device in devices" :key="device.id" class="deviceRow">
        <icon-device-desktop :size="20" aria-hidden="true" />
        <span class="deviceInfo">
          <span class="deviceTitleRow">
            <span class="deviceName">{{ device.name }}</span>
            <span v-if="device.primary" class="primaryBadge">主工作区</span>
            <span v-if="device.appVersion" class="deviceVersion">v{{ device.appVersion }}</span>
          </span>
          <span class="deviceState" :class="{ online: device.enabled }">{{ stateText(device) }}</span>
          <span v-if="device.primaryDirectory" class="deviceDirectory" dir="ltr">主工作区目录：{{ device.primaryDirectory }}</span>
        </span>
        <div class="deviceActions">
          <tooltipHint :disabled="!device.primary" content="主工作区保持开启接力" placement="top">
            <span>
              <toggleSwitch
                :modelValue="device.enabled"
                :loading="switching === device.id"
                :disabled="!device.online || !!switching || Boolean(device.primary)"
                :aria-label="`接力 ${device.name}`"
                @change="value => toggle(device, value)" />
            </span>
          </tooltipHint>
          <tooltipHint
            v-if="!isStandaloneApp && device.online && device.enabled"
            :disabled="!isWeb"
            content="进入该电脑接力后可点击右上角「远程桌面」查看或控制"
            placement="top"
          >
            <actionButton
              variant="secondary"
              size="medium"
              compactTouch
              :disabled="!!switching"
              :title="isWeb ? '进入该电脑接力后可点击右上角「远程桌面」查看或控制' : undefined"
              :aria-label="`远程桌面连接 ${device.name}`"
              @click="openRemoteDesktop(device)"
            >
              <icon-screen-share :size="16" aria-hidden="true" />
              <span>远程桌面</span>
            </actionButton>
          </tooltipHint>
          <actionButton variant="ink" size="medium" compactTouch :disabled="!device.enabled || !!switching" @click="openDevice(device.id)">进入</actionButton>
        </div>
      </div>
    </div>
    <inlineAlert v-if="error" :title="error" type="error" />
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { onBeforeUnmount, ref } from "vue";
import { locale } from "@coda/i18n/vue";
import { IconDeviceDesktop, IconRefresh, IconScreenShare } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import { appMode, saveMode } from "@/lib/appMode";
import { isStandaloneApp } from "@/lib/appProduct";
import { isWeb } from "@/lib/host";
import { isLinuxDesktop } from "@/lib/platform";
import { openRemoteDesktopViewer } from "@/components/remoteDesktop/remoteDesktopState";

type Device = {
  id: string;
  name: string;
  appVersion: string;
  online: boolean;
  enabled: boolean;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
  lastSeenAt?: number;
};

const visible = defineModel<boolean>({ default: false });
const loading = ref(false);
const switching = ref("");
const error = ref("");
const devices = ref<Device[]>([]);
let pollTimer: ReturnType<typeof setInterval> | undefined;

function message(cause: unknown, fallback: string) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}

function stateText(device: Device) {
  if (!device.online) {
    return device.lastSeenAt
      ? `离线 · 最后在线 ${new Date(device.lastSeenAt).toLocaleString(locale.value, { hour12: false })}`
      : "离线";
  }
  const base = device.primary
    ? "接力已开启 · 主工作区保持开启"
    : device.enabled
      ? "接力已开启"
      : "在线 · 接力未开启";
  return device.lanAddresses?.length ? `${base} · 内网可达（${device.lanAddresses[0]}）` : base;
}

async function refresh() {
  loading.value = true;
  error.value = "";
  try { devices.value = (await axios.get<{ data: Device[] }>("/api/cloud/relay/devices")).data.data; }
  catch (cause) { error.value = message(cause, "无法读取电脑列表，请重试"); }
  finally { loading.value = false; }
}

function startPolling() {
  void refresh();
  stopPolling();
  pollTimer = setInterval(() => {
    if (!loading.value && !switching.value && document.visibilityState === "visible") void refresh();
  }, 10000);
}

function stopPolling() {
  if (pollTimer) {
    clearInterval(pollTimer);
    pollTimer = undefined;
  }
}
onBeforeUnmount(stopPolling);

// 整页进入接力：之后页面由所选电脑提供，Dock 的“断开接力”回到线上 Web。
function openDevice(deviceId: string) {
  const target = isWeb || appMode.value === "bot" ? "coda" : "home";
  saveMode(appMode.value);
  window.location.href = `/api/cloud/relay/open?${new URLSearchParams({ deviceId, target })}`;
}

function openRemoteDesktop(device: Device) {
  if (isStandaloneApp || !device.online || !device.enabled || switching.value) return;
  const relayUrl = new URL(`/api/cloud/relay/open?${new URLSearchParams({ deviceId: device.id, target: "coda" })}`, window.location.origin).toString();
  if (isLinuxDesktop) {
    window.open(relayUrl, "_blank", "noopener,noreferrer");
    toast.info("已在系统浏览器打开接力入口，进入后点击右上角「远程桌面」即可查看");
    return;
  }
  if (isWeb) {
    openDevice(device.id);
    return;
  }
  visible.value = false;
  openRemoteDesktopViewer({
    hostKey: device.id,
    hostName: device.name,
    initialMode: "control",
    fallbackBrowserUrl: relayUrl,
  });
}

// 打开接力后直接进入这台电脑；关闭后这台电脑不再接受接力请求。
async function toggle(device: Device, enabled: boolean) {
  if (device.primary && !enabled) return;
  switching.value = device.id;
  error.value = "";
  try {
    const updated = (await axios.post<{ data: Device }>("/api/cloud/relay/toggle", { deviceId: device.id, enabled })).data.data;
    devices.value = devices.value.map(item => item.id === updated.id ? updated : item);
    if (enabled && updated.enabled) openDevice(updated.id);
  } catch (cause) { error.value = message(cause, enabled ? "打开接力失败，请重试" : "关闭接力失败，请重试"); }
  finally { switching.value = ""; }
}
</script>

<style lang="scss" scoped>
.relayHeaderBar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);

  .relayHint {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

.deviceList {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 48px;

  .deviceRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace10) var(--uiSpace12);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);

    .deviceInfo {
      display: flex;
      flex: 1 1 180px;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);

      .deviceTitleRow {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace6);
        min-width: 0;
      }

      .deviceName {
        overflow: hidden;
        font-weight: 600;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .primaryBadge {
        padding: 0 var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        line-height: var(--uiLineCaption);
        white-space: nowrap;
      }

      .deviceVersion {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-variant-numeric: tabular-nums;
      }

      .deviceDirectory {
        overflow: hidden;
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .deviceState {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      &.online { color: var(--uiSuccessText); }
    }

    .deviceActions {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      flex-wrap: wrap;
      justify-content: flex-end;
      gap: var(--uiSpace8);
      margin-left: auto;
    }
  }
}

.inlineAlert { margin-top: var(--uiSpace12); }
</style>

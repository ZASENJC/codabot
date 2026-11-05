<template>
  <el-dialog v-model="visible" class="relayDialog" title="接力" width="420px" alignCenter appendToBody @open="refresh">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-device-desktop aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">接力</span>
      <span class="dialogSubtitle">打开我的电脑上的项目</span>
    </template>
    <div v-loading="loading" class="deviceList" :aria-busy="loading">
      <p v-if="!loading && !devices.length" class="dialogMessage">暂无在线电脑，请在电脑上登录同一账号。</p>
      <div v-for="device in devices" :key="device.id" class="deviceRow">
        <icon-device-desktop :size="20" aria-hidden="true" />
        <span class="deviceInfo">
          <span class="deviceName">{{ device.name }}</span>
          <span class="deviceState" :class="{ online: device.enabled }">{{ stateText(device) }}</span>
        </span>
        <el-switch
          :modelValue="device.enabled"
          :loading="switching === device.id"
          :disabled="!device.online || !!switching"
          :aria-label="`接力 ${device.name}`"
          @change="value => toggle(device, value === true)" />
        <el-button type="primary" :disabled="!device.enabled || !!switching" @click="openDevice(device.id)">进入</el-button>
      </div>
    </div>
    <el-alert v-if="error" :title="error" type="error" :closable="false" />
  </el-dialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { ref } from "vue";
import { locale } from "@coda/i18n/vue";
import { IconDeviceDesktop } from "@tabler/icons-vue";

type Device = { id: string; name: string; appVersion: string; online: boolean; enabled: boolean; lastSeenAt: number };

const visible = defineModel<boolean>({ default: false });
const loading = ref(false);
const switching = ref("");
const error = ref("");
const devices = ref<Device[]>([]);

function message(cause: unknown, fallback: string) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}

function stateText(device: Device) {
  if (!device.online) return `离线 · 最后在线 ${new Date(device.lastSeenAt).toLocaleString(locale.value, { hour12: false })}`;
  return device.enabled ? "接力已开启" : "在线 · 接力未开启";
}

async function refresh() {
  loading.value = true;
  error.value = "";
  try { devices.value = (await axios.get<{ data: Device[] }>("/api/cloud/relay/devices")).data.data; }
  catch (cause) { error.value = message(cause, "无法读取电脑列表，请重试"); }
  finally { loading.value = false; }
}

// 整页进入接力：之后页面由所选电脑提供，Dock 的“断开接力”回到线上 Web。
function openDevice(deviceId: string) {
  window.location.href = `/api/cloud/relay/open?${new URLSearchParams({ deviceId })}`;
}

// 打开接力后直接进入这台电脑；关闭后这台电脑不再接受接力请求。
async function toggle(device: Device, enabled: boolean) {
  switching.value = device.id;
  error.value = "";
  try {
    const updated = (await axios.post<{ data: Device }>("/api/cloud/relay/toggle", { deviceId: device.id, enabled })).data.data;
    devices.value = devices.value.map(item => item.id === updated.id ? updated : item);
    if (updated.enabled) openDevice(updated.id);
  } catch (cause) { error.value = message(cause, enabled ? "打开接力失败，请重试" : "关闭接力失败，请重试"); }
  finally { switching.value = ""; }
}
</script>

<style lang="scss" scoped>
.deviceList {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-height: 48px;

  .deviceRow {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);

    .deviceInfo {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: 2px;
      min-width: 0;
      color: var(--uiTextPrimary);
      font-size: 14px;
      line-height: 20px;

      .deviceName { overflow: hidden; font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
    }

    .deviceState {
      color: var(--uiTextSecondary);
      font-size: 12px;
      line-height: 16px;

      &.online { color: var(--uiBrandFill); }
    }

    .el-button { margin: 0; }
  }
}

.el-alert { margin-top: 12px; }
</style>

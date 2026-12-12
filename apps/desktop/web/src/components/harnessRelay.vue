<template>
  <template v-if="settings">
    <div class="settingSubTitle">Harness 可信设备</div>
    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">编程会话与远程终端</div>
        <div class="settingRowDesc">在手机上打开 Harness 后核对校验码。只批准你自己的设备。受信设备可以查看、接管会话，使用已配置主机的终端。</div>
        <div v-if="error" class="settingRowDesc" role="alert">{{ error }}</div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" size="medium" :disabled="busy" @click="refresh">刷新</actionButton>
      </div>
    </div>
    <div v-for="item in state.pending" :key="item.id" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">{{ item.name }}</div>
        <div class="settingRowDesc">校验码 <code dir="ltr">{{ item.code }}</code></div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" :disabled="busy" @click="decide({ action: 'reject', id: item.id })">拒绝</actionButton>
        <actionButton :disabled="busy" @click="approve(item)">核对并批准</actionButton>
      </div>
    </div>
    <div v-for="device in state.devices" :key="device.key" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">{{ device.name }}</div>
        <div class="settingRowDesc">已批准 · <code dir="ltr">{{ device.key.slice(0, 10) }}</code></div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="danger" :disabled="busy" @click="revoke(device)">撤销</actionButton>
      </div>
    </div>
  </template>
  <aside v-else-if="state.controls.length" class="relayControl" aria-label="接力控制中的会话" aria-live="polite">
    <div v-for="item in state.controls" :key="item.epoch" class="relaySession">
      <icon-device-mobile :size="16" aria-hidden="true" />
      <span>{{ state.devices.find(d => d.key === item.key)?.name || "手机" }} 正在控制 {{ item.title }}</span>
      <actionButton variant="secondary" size="small" :disabled="busy" @click="decide({ action: 'reclaim', epoch: item.epoch })">收回</actionButton>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { IconDeviceMobile } from "@tabler/icons-vue";
import { clientApi } from "@coda/contracts/clientApi";
import { clientSchemas } from "@coda/contracts/clientPolicy";
import {
  type HarnessDevice,
  type HarnessPairRequest,
  type HarnessRelayDecision,
  type HarnessRelayState,
} from "@coda/contracts/harnessRelay";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { peekDesktopAccount } from "@/lib/cloudClient";

const props = defineProps<{ settings?: boolean }>();
const empty: HarnessRelayState = { controls: [], devices: [], pending: [] };
const state = shallowRef(empty);
const error = ref("");
const busy = ref(false);
let request: AbortController | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;

async function requestState(decision?: HarnessRelayDecision) {
  request?.abort();
  const current = new AbortController();
  request = current;
  try {
    const { path, method } = decision ? clientApi.harnessRelayManageWrite : clientApi.harnessRelayManageRead;
    const result = await fetch(path, {
      method,
      headers: { "x-coda-desktop": "1", "x-coda-workspace": "1", "Content-Type": "application/json" },
      body: decision ? JSON.stringify(decision) : undefined,
      cache: "no-store",
      signal: current.signal,
    });
    const reply = await result.json() as { data: HarnessRelayState; message?: string };
    if (current.signal.aborted) return;
    if (!result.ok) throw new Error(reply.message || "无法读取设备授权");
    state.value = clientSchemas.harnessRelayState.parse(reply.data);
    error.value = "";
  } catch (cause) {
    if (current.signal.aborted) return;
    error.value = cause instanceof Error ? cause.message : "无法读取设备授权";
    if (decision) toast.error(error.value);
    if (!decision) state.value = empty;
  }
}

async function refresh() {
  clearTimeout(timer);
  if (!busy.value && (props.settings || peekDesktopAccount()?.signedIn || state.value.controls.length)) await requestState();
  if (request?.signal.aborted) return;
  timer = setTimeout(refresh, props.settings || state.value.controls.length ? 2000 : 5000);
}

async function decide(decision: HarnessRelayDecision) {
  if (busy.value) return;
  busy.value = true;
  try {
    await requestState(decision);
  } finally {
    busy.value = false;
  }
}

async function approve(item: HarnessPairRequest) {
  try {
    await confirmDialog.confirm(
      '确认两端都显示 ' + item.code + '。批准后，' + item.name + ' 可以查看本机编程会话、发起和接管任务、处理单次授权，并以远程账号的实际权限使用终端。',
      "批准此设备使用 Harness？",
      { confirmButtonText: "校验码一致，批准", cancelButtonText: "取消", type: "warning" },
    );
  } catch { return; }
  await decide({ action: "approve", id: item.id });
}

async function revoke(device: HarnessDevice) {
  try {
    await confirmDialog.confirm(
      '撤销后，' + device.name + ' 将失去跟看和控制权限。已运行的任务不会被终止。',
      "撤销设备授权？",
      { confirmButtonText: "撤销", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch { return; }
  await decide({ action: "revoke", key: device.key });
}

onMounted(refresh);
onBeforeUnmount(() => {
  clearTimeout(timer);
  request?.abort();
});
</script>

<style scoped lang="scss">
.relayControl {
  position: fixed;
  inset-block-start: calc(var(--windowInsetTop, 0px) + var(--uiSpace8));
  inset-inline-end: var(--uiSpace12);
  z-index: var(--uiZModeOverlay);
  display: grid;
  gap: var(--uiSpace6);
  max-width: min(420px, 90vw);
  max-height: 38vh;
  overflow: auto;

  .relaySession {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace6) var(--uiSpace12);
    background: var(--uiBgElevated);
    border-radius: var(--uiRadiusFull);
    box-shadow: var(--uiShadowFloat);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);

    span {
      min-width: 0;
      flex: 1;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}
</style>

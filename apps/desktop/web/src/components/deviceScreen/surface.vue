<template>
  <button v-if="state && !state.listVisible" class="surfaceBar" type="button" aria-label="返回窗口列表" @click="run({ type: 'showList' })">
    <span class="barHandle" aria-hidden="true" />
  </button>
  <main v-else-if="view && state" class="surfaceList">
    <header class="listHeader">
      <selectBox
        :modelValue="state.device ?? ''"
        class="deviceSelect"
        size="large"
        ariaLabel="当前设备"
        :disabled="busy"
        @update:modelValue="value => run({ type: 'start', device: String(value) })">
        <selectOption v-for="item in view.settings.devices" :key="item.name" :value="item.name" :label="item.name" />
      </selectBox>
      <actionButton variant="secondary" size="large" :disabled="busy" @click="run({ type: 'stop' })">结束</actionButton>
    </header>

    <div v-if="otherDevice" class="listNotice">
      <span>检测到「{{ otherDevice }}」</span>
      <actionButton variant="ink" size="medium" :disabled="busy" @click="run({ type: 'start', device: otherDevice })">切换</actionButton>
    </div>
    <div v-else-if="device && !device.confirmed" class="listNotice">
      <span>按常见尺寸 {{ device.width }}×{{ device.height }} 准备。有黑边时，在 Coda 的「设置 → 设备屏幕」中修改</span>
      <actionButton variant="ink" size="medium" :disabled="busy" @click="confirmDevice">合适</actionButton>
    </div>
    <p v-if="error || state.message" class="listError" role="alert">{{ error || state.message }}</p>

    <textInput v-model="query" class="listSearch" size="large" placeholder="搜索窗口和应用" aria-label="搜索窗口和应用">
      <template #prefix><icon-search :size="20" /></template>
    </textInput>

    <section class="listContent" :aria-busy="busy">
      <h2 v-if="windows.length">窗口</h2>
      <button v-for="item in windows" :key="item.id" class="listItem" type="button" :disabled="busy" @click="run({ type: 'place', window: item.id })">
        <span class="itemTitle">{{ item.app }}</span>
        <span v-if="item.title && item.title !== item.app" class="itemDesc">{{ item.title }}</span>
      </button>
      <h2 v-if="apps.length">应用</h2>
      <button v-for="item in apps" :key="item.path" class="listItem" type="button" :disabled="busy" @click="run({ type: 'open', path: item.path })">
        <span class="itemTitle">{{ item.name }}</span>
      </button>
      <p v-if="query && !windows.length && !apps.length" class="listEmpty">没有找到</p>
    </section>
  </main>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconSearch } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import { runDeviceScreen, saveDeviceScreen, useDeviceScreen, type AppInfo, type DeviceScreenAction, type WindowInfo } from "./deviceScreenApi";

const { view, accept, refresh } = useDeviceScreen(() => true);
const state = computed(() => view.value?.state);
const device = computed(() => view.value?.settings.devices.find(item => item.name === state.value?.device));
const otherDevice = computed(() => {
  const name = state.value?.controller;
  return name && name !== state.value?.device ? name : undefined;
});

const query = ref("");
const busy = ref(false);
const error = ref("");
const allWindows = ref<WindowInfo[]>([]);
const allApps = ref<AppInfo[]>([]);
const matches = (text: string) => text.toLowerCase().includes(query.value.trim().toLowerCase());
const windows = computed(() => allWindows.value.filter(item => matches(`${item.app} ${item.title}`)));
const apps = computed(() => allApps.value.filter(item => matches(item.name)));

async function attempt(work: () => Promise<unknown>) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    await work();
    await refresh();
  } catch (cause) {
    error.value = (cause as Error).message;
  } finally {
    busy.value = false;
  }
}

const run = (action: DeviceScreenAction) => attempt(() => runDeviceScreen(action));

function confirmDevice() {
  const name = device.value?.name;
  const devices = view.value?.settings.devices.map(item => item.name === name ? { ...item, confirmed: true } : item);
  return attempt(async () => accept(await saveDeviceScreen({ devices })));
}

async function load() {
  try {
    allWindows.value = (await runDeviceScreen({ type: "windows" })).windows ?? [];
    allApps.value = (await runDeviceScreen({ type: "apps" })).apps ?? [];
  } catch (cause) {
    error.value = (cause as Error).message;
  }
}

// 每次回到列表时重新读取。返回列表的操作此时还没结束，不受 `busy` 限制。
watch(() => state.value?.listVisible, visible => {
  if (!visible) return;
  query.value = "";
  void load();
}, { immediate: true });
</script>

<style scoped lang="scss">
.surfaceBar {
  position: fixed;
  inset: 0;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  background: var(--uiBgApp);
}

.barHandle {
  width: 32%;
  height: 24%;
  min-height: 5px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);
}

.surfaceList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  box-sizing: border-box;
  height: 100vh;
  padding: var(--uiSpace16);
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);
  font-size: 17px;
  line-height: 1.4;
  user-select: none;
}

.listHeader,
.listNotice {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);

  > :first-child { flex: 1; min-width: 0; }
}

.listNotice {
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-size: 15px;
}

.listError {
  margin: 0;
  color: var(--uiDangerText);
  font-size: 15px;
}

.listSearch { flex: none; }

.listContent {
  flex: 1;
  min-height: 0;
  overflow-y: auto;

  h2 {
    margin: var(--uiSpace12) 0 var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-size: 15px;
    font-weight: 500;
  }
}

.listItem {
  display: flex;
  flex-direction: column;
  justify-content: center;
  width: 100%;
  min-height: 60px;
  padding: var(--uiSpace8) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;

  &:hover { background: var(--uiFillSubtle); }
  &:active { background: var(--uiFillDefault); }
  &:disabled { opacity: 0.5; }
}

.itemTitle,
.itemDesc {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.itemDesc {
  color: var(--uiTextTertiary);
  font-size: 14px;
}

.listEmpty {
  color: var(--uiTextTertiary);
  text-align: center;
}
</style>

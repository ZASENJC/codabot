<template>
  <section class="remotePanel" aria-label="远程终端">
    <div class="hostBar">
      <selectBox
        :modelValue="session.selectedHostId.value"
        size="small"
        class="hostSelect"
        placeholder="选择远程主机"
        ariaLabel="选择远程主机"
        :disabled="!session.hosts.value.length"
        @change="session.selectHost(String($event))">
        <selectOption v-for="item in session.hosts.value" :key="item.hostId" :label="item.alias" :value="item.hostId">
          <span class="hostOptionName">{{ item.alias }}</span>
          <span class="hostOptionAddr" dir="ltr">{{ item.username }}@{{ item.host }}</span>
        </selectOption>
      </selectBox>
      <span
        v-if="session.selectedHost.value"
        class="statusPill"
        :data-status="status"
        role="status"
        :title="session.selectedState.value?.error || statusText">
        <span class="statusDot" aria-hidden="true" />{{ statusText }}
      </span>
      <button type="button" class="barButton" aria-label="添加远程主机" title="添加远程主机" @click="openAdd">
        <icon-plus :size="15" aria-hidden="true" />
      </button>
      <button type="button" class="barButton" aria-label="从 ~/.ssh/config 导入" title="从 ~/.ssh/config 导入" @click="importVisible = true">
        <icon-file-import :size="15" aria-hidden="true" />
      </button>
      <button
        v-if="session.selectedHost.value"
        type="button"
        class="barButton"
        aria-label="编辑主机"
        title="编辑主机"
        @click="openEdit">
        <icon-settings :size="15" aria-hidden="true" />
      </button>
    </div>

    <p v-if="session.loadError.value" class="panelNotice danger" role="alert">{{ session.loadError.value }}</p>
    <p v-else-if="session.selectedState.value?.error && status !== 'connected'" class="panelNotice" role="status">
      {{ session.selectedState.value.error }}
    </p>

    <div v-if="!session.hosts.value.length" class="emptyPane">
      <p>{{ session.loaded.value ? "还没有远程主机" : "正在读取远程主机…" }}</p>
      <div v-if="session.loaded.value" class="emptyActions">
        <actionButton variant="ink" size="small" @click="openAdd">添加主机</actionButton>
        <actionButton variant="secondary" size="small" @click="importVisible = true">从 ~/.ssh/config 导入</actionButton>
      </div>
    </div>

    <div v-else-if="status !== 'connected'" class="emptyPane">
      <p>{{ status === "connecting" || status === "reconnecting" ? "正在连接…" : "尚未连接到该主机" }}</p>
      <div class="emptyActions">
        <actionButton variant="ink" size="small" :loading="connector.busy.value || status === 'connecting'" @click="connector.connect(hostId)">连接</actionButton>
      </div>
    </div>

    <template v-else>
      <div class="tabBar">
        <div class="tabList" role="tablist" aria-label="终端标签">
          <div
            v-for="item in session.hostTerminals.value"
            :key="item.terminalId"
            class="tabItem"
            :class="{ active: item.terminalId === session.activeTerminalId.value }">
            <button
              type="button"
              role="tab"
              class="tabMain"
              :aria-selected="item.terminalId === session.activeTerminalId.value"
              :title="item.title"
              @click="session.activeTerminalId.value = item.terminalId">
              <span class="tabDot" :data-status="item.status" aria-hidden="true" />
              <span class="tabTitle">{{ item.title }}</span>
              <span v-if="item.status === 'ended'" class="tabState">已结束</span>
            </button>
            <button type="button" class="tabClose" :aria-label="`关闭终端 ${item.title}`" @click="closeTab(item.terminalId)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </div>
        </div>
        <div ref="menuRef" class="newMenu">
          <button
            type="button"
            class="barButton newButton"
            aria-haspopup="menu"
            :aria-expanded="menuOpen"
            :disabled="opening"
            @click="menuOpen = !menuOpen">
            <icon-plus :size="14" aria-hidden="true" /><span>新建终端</span>
          </button>
          <div v-if="menuOpen" class="menuList" role="menu">
            <button v-for="item in launchOptions" :key="item.launch" type="button" role="menuitem" class="menuItem" @click="openNew(item.launch)">
              {{ item.label }}
            </button>
          </div>
        </div>
        <button type="button" class="barButton" aria-label="断开主机连接" title="断开主机连接（终端保留在服务端）" @click="disconnect">
          <icon-plug-connected-x :size="15" aria-hidden="true" />
        </button>
      </div>
      <terminalView
        v-if="session.activeTerminal.value"
        :key="session.activeTerminal.value.terminalId"
        :terminal="session.activeTerminal.value" />
      <div v-else class="emptyPane">
        <p>该主机还没有终端</p>
        <div class="emptyActions">
          <actionButton variant="ink" size="small" :loading="opening" @click="openNew('shell')">新建 Shell 终端</actionButton>
        </div>
      </div>
    </template>

    <hostDialog v-model="hostDialogVisible" :host="editingHost" @saved="onHostSaved" @deleted="onHostDeleted" />
    <importDialog v-model="importVisible" @imported="session.refresh()" />
    <connectDialog
      :flow="connector.flow.value"
      :busy="connector.busy.value"
      :hostLabel="flowHostLabel"
      :canForget="flowCanForget"
      @close="connector.close"
      @trust="connector.trust"
      @answer="connector.answer"
      @forget="connector.forgetFingerprint" />
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconFileImport, IconPlugConnectedX, IconPlus, IconSettings, IconX } from "@tabler/icons-vue";
import type { HarnessRemoteConnectionStatus, HarnessRemoteHost, HarnessRemoteLaunch } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import connectDialog from "./connectDialog.vue";
import { useConnectFlow } from "./connectFlow";
import hostDialog from "./hostDialog.vue";
import importDialog from "./importDialog.vue";
import { closeTerminal, disconnectHost, errorMessage, openTerminal } from "./remoteApi";
import { useRemoteSession } from "./remoteSession";
import terminalView from "./terminalView.vue";

const { toast, components: { actionButton, selectBox, selectOption } } = useHost();
const session = useRemoteSession();

const connector = useConnectFlow(session);
const hostDialogVisible = ref(false);
const editingHost = ref<HarnessRemoteHost>();
const importVisible = ref(false);
const menuOpen = ref(false);
const menuRef = ref<HTMLElement>();
const opening = ref(false);

const launchOptions: { launch: HarnessRemoteLaunch; label: string }[] = [
  { launch: "shell", label: "Shell" },
  { launch: "claudeCode", label: "Claude Code" },
  { launch: "codex", label: "Codex" },
];
const statusTexts: Record<HarnessRemoteConnectionStatus, string> = {
  disconnected: "未连接",
  connecting: "连接中",
  connected: "已连接",
  reconnecting: "重连中",
  failed: "连接失败",
};

const hostId = computed(() => session.selectedHostId.value);
const status = computed<HarnessRemoteConnectionStatus>(() => session.selectedState.value?.status ?? "disconnected");
const statusText = computed(() => {
  const state = session.selectedState.value;
  const text = statusTexts[status.value];
  return status.value === "connected" && state?.rttMs !== undefined ? `${text} · ${Math.round(state.rttMs)} ms` : text;
});
const flowHost = computed(() => session.hosts.value.find(item => item.hostId === connector.flow.value?.hostId));
const flowHostLabel = computed(() => (flowHost.value ? `${flowHost.value.alias}（${flowHost.value.host}）` : "该主机"));
const flowCanForget = computed(() => Boolean(flowHost.value?.fingerprint));

function openAdd() {
  editingHost.value = undefined;
  hostDialogVisible.value = true;
}

function openEdit() {
  editingHost.value = session.selectedHost.value;
  hostDialogVisible.value = true;
}

// 首页「连接远程 VPS」按钮的请求：面板挂载后消费一次。
watch(session.pendingAddHost, pending => {
  if (!pending) return;
  session.pendingAddHost.value = false;
  openAdd();
}, { immediate: true });

async function onHostSaved(host: HarnessRemoteHost) {
  await session.refresh();
  session.selectHost(host.hostId);
}

async function onHostDeleted() {
  await session.refresh();
}

async function openNew(launch: HarnessRemoteLaunch) {
  menuOpen.value = false;
  const host = session.selectedHost.value;
  if (!host || opening.value) return;
  opening.value = true;
  try {
    const terminal = await openTerminal({ hostId: host.hostId, launch, cols: 80, rows: 24, cwd: host.defaultRemoteDir || undefined });
    session.upsertTerminal(terminal);
    session.activeTerminalId.value = terminal.terminalId;
  } catch (error) {
    toast.error(errorMessage(error, "新建终端失败"));
  } finally {
    opening.value = false;
  }
}

async function closeTab(terminalId: string) {
  try {
    await closeTerminal(terminalId);
  } catch (error) {
    toast.error(errorMessage(error, "关闭终端失败"));
  }
  await session.refresh();
}

async function disconnect() {
  try {
    await disconnectHost(hostId.value);
  } catch (error) {
    toast.error(errorMessage(error, "断开连接失败"));
  }
  await session.refresh();
}

// WebKit 点击按钮不会聚焦，故用文档级按下事件收起菜单。
function closeMenuOutside(event: PointerEvent) {
  if (menuOpen.value && !menuRef.value?.contains(event.target as Node)) menuOpen.value = false;
}

onMounted(() => document.addEventListener("pointerdown", closeMenuOutside));
onBeforeUnmount(() => document.removeEventListener("pointerdown", closeMenuOutside));
</script>

<style lang="scss" scoped>
.remotePanel {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  min-height: 0;
  padding-bottom: var(--uiSpace8);
  overflow: hidden;

  .hostBar,
  .tabBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
  }

  .hostSelect {
    flex: 1;
    min-width: 0;
  }

  .hostOptionName {
    font-weight: 600;
  }

  .hostOptionAddr {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .statusPill {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 22px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    white-space: nowrap;

    .statusDot {
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextDisabled);
    }

    &[data-status="connected"] .statusDot {
      background: var(--uiSuccessIcon);
    }

    &[data-status="connecting"] .statusDot,
    &[data-status="reconnecting"] .statusDot {
      background: var(--uiWarningIcon);
    }

    &[data-status="failed"] {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);

      .statusDot {
        background: var(--uiDangerIcon);
      }
    }
  }

  .barButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace4);
    min-width: 26px;
    height: 26px;
    padding: 0 var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontLabel);
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: default;
    }
  }

  .panelNotice {
    margin: 0;
    padding: var(--uiSpace6) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }

  .emptyPane {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);

    p {
      margin: 0;
    }

    .emptyActions {
      display: flex;
      flex-wrap: wrap;
      justify-content: center;
      gap: var(--uiSpace8);
    }
  }

  .tabList {
    display: flex;
    flex: 1;
    gap: var(--uiSpace2);
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .tabItem {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    max-width: 160px;
    border-radius: var(--uiRadiusSm);
    color: var(--uiTextSecondary);

    &:hover {
      background: var(--uiFillSubtle);
    }

    &.active {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    .tabMain {
      display: inline-flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      height: 26px;
      padding: 0 var(--uiSpace4) 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: inherit;
      font: inherit;
      font-size: var(--uiFontLabel);
      cursor: pointer;

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .tabDot {
      flex-shrink: 0;
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiSuccessIcon);

      &[data-status="starting"] {
        background: var(--uiWarningIcon);
      }

      &[data-status="ended"] {
        background: var(--uiTextDisabled);
      }
    }

    .tabTitle {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .tabState {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
    }

    .tabClose {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 20px;
      height: 20px;
      margin-right: var(--uiSpace4);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextTertiary);
      cursor: pointer;

      &:hover {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }
  }

  .newMenu {
    position: relative;
    flex-shrink: 0;

    .menuList {
      position: absolute;
      top: calc(100% + var(--uiSpace2));
      right: 0;
      z-index: var(--uiZPopover);
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 132px;
      padding: var(--uiSpace4);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowMenu);
    }

    .menuItem {
      height: 28px;
      padding: 0 var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      text-align: left;
      cursor: pointer;

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillSubtle);
      }
    }
  }
}
</style>

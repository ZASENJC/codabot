<template>
  <section class="remotePanel" :aria-label="view === 'files' ? '远端文件' : '远程终端'">
    <!-- 远程面板自己的顶栏，不与检视栏（文件 / 变更 / 记忆）共用：左侧终端 / 文件切换；
         右侧是主机（状态点在选择框里、编辑在下拉选项里）、延迟、端口转发与「⋯」（添加、导入、外部 Agent 授权、终端字号、断开）；最右是所在面板的动作。 -->
    <header
      class="panelHeader"
      :class="{ 'electrobun-webkit-app-region-drag': dragRegion, reserveLeft, reserveRight }">
      <slot name="lead" />
      <div class="viewTabs" role="tablist" aria-label="远程视图">
        <button
          type="button"
          role="tab"
          class="viewTab"
          :aria-selected="view !== 'files'"
          title="远程终端"
          @click="emit('update:view', 'terminal')">
          <icon-terminal-2 :size="14" aria-hidden="true" /><span>终端</span>
        </button>
        <button
          type="button"
          role="tab"
          class="viewTab"
          :aria-selected="view === 'files'"
          title="远端文件"
          @click="emit('update:view', 'files')">
          <icon-folder :size="14" aria-hidden="true" /><span>文件</span>
        </button>
      </div>
      <div class="hostGroup">
        <selectBox
          ref="hostSelectRef"
          :modelValue="session.selectedHostId.value"
          size="small"
          class="hostSelect electrobun-webkit-app-region-no-drag"
          popperClass="hostSelectPopper"
          placeholder="选择远程主机"
          ariaLabel="选择远程主机"
          :disabled="!session.hosts.value.length"
          @change="session.selectHost(String($event))">
          <template v-if="session.selectedHost.value" #prefix>
            <span
              class="statusDot"
              :data-status="status"
              role="img"
              :aria-label="statusTitle"
              :title="[session.selectedState.value?.error || statusTitle, selectedJumpPath].filter(Boolean).join('；')" />
          </template>
          <selectOption v-for="item in session.hosts.value" :key="item.hostId" :label="item.alias" :value="item.hostId">
            <span class="hostOption">
              <span class="hostOptionText">
                <span class="hostOptionName">{{ item.alias }}</span>
                <span class="hostOptionAddr" dir="ltr">{{ item.username }}@{{ item.host }}</span>
                <span v-if="item.jumpHostId" class="hostOptionAddr">{{ jumpPathText(session.hosts.value, item.hostId) }}</span>
              </span>
              <!-- 点编辑不切换主机：拦下冒泡，否则选项的点击会先选中它。 -->
              <button
                type="button"
                class="hostOptionEdit"
                tabindex="-1"
                :aria-label="`编辑主机 ${item.alias}`"
                title="编辑主机"
                @click.stop="openEdit(item)">
                <icon-settings :size="14" aria-hidden="true" />
              </button>
            </span>
          </selectOption>
        </selectBox>
        <span v-if="rttText" class="rttText" :title="statusTitle"><span class="srOnly">已连接，延迟</span>{{ rttText }}</span>
        <popoverPanel
          v-if="status === 'connected'"
          v-model:visible="portsOpen"
          trigger="click"
          placement="bottom-end"
          :offset="6"
          :width="340"
          :popperStyle="{ padding: '10px' }"
          panelLabel="端口转发">
          <template #reference>
            <button
              type="button"
              class="barButton portsButton"
              :class="{ open: portsOpen }"
              :aria-label="hostForwards.length ? `端口转发（${hostForwards.length} 个转发中）` : '端口转发'"
              title="端口转发：发现远端服务并映射到本机浏览器"
              aria-haspopup="dialog"
              :aria-expanded="portsOpen">
              <icon-arrows-transfer-down :size="15" aria-hidden="true" />
              <span v-if="hostForwards.length" class="portsCount" aria-hidden="true">{{ hostForwards.length }}</span>
            </button>
          </template>
          <portPanel v-if="portsOpen && hostId" :key="hostId" :hostId="hostId" />
        </popoverPanel>
        <dropdownMenu placement="bottom-end" menuLabel="更多远程操作" @command="onMore">
          <button type="button" class="barButton" aria-label="更多远程操作" title="更多">
            <icon-dots :size="15" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem command="add" :icon="IconPlus">添加主机…</dropdownItem>
            <dropdownItem command="import" :icon="IconFileImport">从 ~/.ssh/config 导入</dropdownItem>
            <dropdownItem command="grants" :icon="IconKey">外部 Agent 授权…</dropdownItem>
            <dropdownItem command="fontIn" :icon="IconZoomIn" divided>放大终端字号（{{ terminalFontSize }}）</dropdownItem>
            <dropdownItem command="fontOut" :icon="IconZoomOut">缩小终端字号</dropdownItem>
            <dropdownItem v-if="terminalFontSize !== terminalFontDefault" command="fontReset" :icon="IconZoomReset">恢复默认字号</dropdownItem>
            <dropdownItem v-if="status === 'connected'" command="disconnect" :icon="IconPlugConnectedX" divided>
              断开连接（终端保留在服务端）
            </dropdownItem>
          </template>
        </dropdownMenu>
      </div>
      <slot name="actions" />
    </header>

    <div class="panelBody">
      <p v-if="session.loadError.value" class="panelNotice danger" role="alert">{{ session.loadError.value }}</p>
      <p v-else-if="session.selectedState.value?.error && status !== 'connected'" class="panelNotice" role="status">
        {{ session.selectedState.value.error }}
      </p>

      <section v-if="inlineImport" class="importPane" aria-label="从本机 ~/.ssh/config 导入">
        <div class="importHead">
          <span class="importTitle">从本机 ~/.ssh/config 导入</span>
          <span class="importHint">勾选要添加的主机，导入后仍可在主机设置里修改。</span>
        </div>
        <importList :importer="importer" class="importBody" />
        <div class="importActions">
          <actionButton variant="ghost" size="small" @click="openAdd">手动添加</actionButton>
          <actionButton variant="ink" size="small" :disabled="!importer.pickedCount.value" :loading="importer.applying.value" @click="runInlineImport">
            {{ importer.actionLabel.value }}
          </actionButton>
        </div>
      </section>

      <div v-else-if="!session.hosts.value.length" class="emptyPane">
        <p>{{ emptyText }}</p>
        <div v-if="session.loaded.value && !importer.loading.value" class="emptyActions">
          <actionButton variant="ink" size="small" @click="openAdd">添加主机</actionButton>
          <actionButton v-if="importer.message.value" variant="secondary" size="small" @click="importVisible = true">从 ~/.ssh/config 导入</actionButton>
        </div>
      </div>

      <div v-else-if="status !== 'connected'" class="emptyPane">
        <p>{{ status === "reconnecting" ? "连接中断，正在重连…" : status === "connecting" ? "正在连接…" : "尚未连接到该主机" }}</p>
        <div v-if="status === 'reconnecting'" class="emptyActions">
          <actionButton variant="ink" size="small" :loading="connector.busy.value" @click="connector.connect(hostId)">立即重试</actionButton>
          <actionButton variant="ghost" size="small" @click="disconnect">停止重连</actionButton>
        </div>
        <div v-else class="emptyActions">
          <actionButton variant="ink" size="small" :loading="connector.busy.value || status === 'connecting'" @click="connector.connect(hostId)">连接</actionButton>
        </div>
      </div>

      <div v-else v-show="view !== 'files'" class="terminalBody">
        <helperCard v-if="hostId" :key="hostId" :hostId="hostId" />
        <!-- 会话横条：本侧边栏已打开的终端在前（可左右拖动排序），远端后台的受管会话在后（点一下即接入），最右侧新建 -->
        <div class="sessionStrip">
          <div ref="tabListRef" class="tabList" role="tablist" aria-label="终端会话" @scroll="dismissCloseMenu" @wheel="onTabWheel">
            <div
              v-for="item in orderedTerminals"
              :key="item.terminalId"
              class="tabItem"
              :data-order-key="orderKey(item)"
              :data-terminal-id="item.terminalId"
              :class="{ active: item.terminalId === session.activeTerminalId.value, harnessControl: item.control.kind === 'harness', dragging: draggingKey === orderKey(item), withTree: Boolean(treeTags[item.terminalId]), away: item.terminalId in awayTerminals }"
              :style="draggingKey === orderKey(item) ? { transform: `translateX(${tabDrag?.dx ?? 0}px)` } : undefined"
              @pointerdown="onTabPointerDown(item, $event)">
              <button
                type="button"
                role="tab"
                class="tabMain"
                :aria-selected="item.terminalId === session.activeTerminalId.value"
                :title="tabTitle(item)"
                @click="onTabClick(item)">
                <span class="tabDot" :data-status="item.status" aria-hidden="true" />
                <span class="tabTitle">{{ item.title }}</span>
                <span v-if="treeTags[item.terminalId]" class="tabState tree" :class="{ away: treeTags[item.terminalId]!.away }">
                  <icon-git-branch :size="11" aria-hidden="true" /><span class="treeLabel">{{ treeTags[item.terminalId]!.short }}</span>
                </span>
                <span v-if="item.openedBy === 'harness'" class="tabState" title="由 Harness 打开">H</span>
                <span v-if="item.control.kind === 'harness'" class="tabState control" title="Harness 接管中">{{ item.control.borrowed ? "发送中" : "接管中" }}</span>
                <span v-if="badgeOf(item)" class="tabState agent" :data-tone="badgeOf(item)?.tone" :title="`Agent 状态：${badgeOf(item)?.text}`">{{ badgeOf(item)?.text }}</span>
                <span v-if="item.status === 'ended'" class="tabState">已结束</span>
                <span v-else-if="item.status === 'reconnecting'" class="tabState warn">{{ hostAway ? "已断开" : "重连中" }}</span>
              </button>
              <button type="button" class="tabClose" :aria-label="`关闭终端 ${item.title}`" :aria-haspopup="item.persistence === 'tmux' ? 'menu' : undefined" @click="onCloseClick(item, $event)">
                <icon-x :size="12" aria-hidden="true" />
              </button>
            </div>
            <div v-for="item in backgroundSessions" :key="item.name" class="tabItem background">
              <button
                type="button"
                role="tab"
                class="tabMain"
                aria-selected="false"
                :title="sessionTitle(item)"
                :disabled="opening"
                @click="attachSession(item.name)">
                <span class="tabDot" data-status="background" aria-hidden="true" />
                <span class="tabTitle">{{ sessionLabel(item) }}</span>
                <span class="tabState">{{ item.local ? "后台" : "其他电脑" }}</span>
              </button>
              <button type="button" class="tabClose" :aria-label="`结束后台会话 ${sessionLabel(item)}`" aria-haspopup="menu" @click="onSessionCloseClick(item.name, $event)">
                <icon-x :size="12" aria-hidden="true" />
              </button>
            </div>
          </div>
          <button
            v-if="chatTerminal"
            type="button"
            class="barButton"
            :disabled="attachingChat"
            :title="`在中栏打开 ${agentName(chatTerminal)} 会话`"
            :aria-label="`在中栏打开 ${agentName(chatTerminal)} 会话`"
            @click="attachChat(chatTerminal)">
            <icon-message :size="16" aria-hidden="true" />
          </button>
          <div ref="menuRef" class="newMenu">
            <button
              type="button"
              class="barButton"
              aria-label="新建终端"
              title="新建终端"
              aria-haspopup="menu"
              :aria-expanded="menuOpen"
              :disabled="opening"
              @click="menuOpen = !menuOpen">
              <icon-plus :size="15" aria-hidden="true" />
            </button>
            <div v-if="menuOpen" class="menuList" role="menu">
              <button v-for="item in launchOptions" :key="item.launch" type="button" role="menuitem" class="menuItem" @click="startNew(item.launch)">
                {{ item.label }}
              </button>
            </div>
          </div>
        </div>
        <!-- 转发条：每条转发一枚小标签，点标签在本机浏览器打开、× 停止；本机地址与连接数放悬停提示 -->
        <div v-if="hostForwards.length && !portsOpen" class="forwardBar" role="group" aria-label="端口转发">
          <icon-arrows-transfer-down :size="13" class="forwardIcon" aria-hidden="true" />
          <div class="forwardList">
            <div v-for="item in hostForwards" :key="item.forwardId" class="forwardChip">
              <button type="button" class="forwardOpen" :title="forwardTitle(item)" :aria-label="`在本机浏览器打开 ${forwardLabel(item)}`" @click="openForwardUrl(item.url)">
                <span v-if="item.connections" class="forwardDot" aria-hidden="true" />
                <span dir="ltr">{{ forwardLabel(item) }}</span>
                <span v-if="item.localPort !== item.remotePort" class="forwardLocal" dir="ltr">→ :{{ item.localPort }}</span>
                <icon-external-link :size="12" class="forwardGo" aria-hidden="true" />
              </button>
              <button
                type="button"
                class="forwardStop"
                :aria-label="`停止转发 ${forwardLabel(item)}`"
                title="停止转发（不再自动恢复）"
                :disabled="stoppingForward === item.forwardId"
                @click="closeForwardItem(item)">
                <icon-x :size="12" aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
        <terminalView
          v-if="session.activeTerminal.value"
          :key="session.activeTerminal.value.terminalId"
          :terminal="session.activeTerminal.value" />
        <div v-else class="emptyPane">
          <p>{{ emptyTerminalText }}</p>
          <div v-if="!session.hostTerminals.value.length" class="emptyActions">
            <actionButton variant="ink" size="small" :loading="opening" @click="startNew('shell')">新建 Shell 终端</actionButton>
          </div>
        </div>
        <!-- 同步状态放在终端下方，作状态栏（参照 IDE 底部状态栏）：上方只留会话标签，标签紧贴所属终端 -->
        <syncStatusBar :hostId="hostId" />
      </div>
      <fileBrowser
        v-if="filesOpened && session.hosts.value.length"
        v-show="view === 'files' && status === 'connected'"
        :active="view === 'files' && status === 'connected'" />
    </div>

    <!-- 挂到 body：侧栏外框的 transform 与 contain 会让 fixed 改按外框定位，菜单被推出侧栏并裁掉 -->
    <Teleport to="body">
      <div v-if="closeMenu" class="closePopover" role="menu" :style="{ top: `${closeMenu.top}px`, right: `${closeMenu.right}px` }">
        <button
          v-if="closeMenu.terminalId"
          type="button"
          role="menuitem"
          class="menuItem"
          title="从侧边栏断开，远端会话在后台继续运行，之后可在会话横条里重新接入"
          @click="detachFromMenu">
          转入后台运行
        </button>
        <button type="button" role="menuitem" class="menuItem danger" @click="confirmKill">
          {{ closeMenu.confirming ? "确认结束（不可恢复）" : "结束远端会话" }}
        </button>
      </div>
    </Teleport>

    <persistenceDialog
      :state="opener.dialog.value"
      @close="opener.dialog.value = null"
      @choose="opener.choose"
      @neverAsk="opener.neverAsk"
      @run="opener.runVisible" />
    <syncLayer />
    <hostDialog v-model="hostDialogVisible" :host="editingHost" @saved="onHostSaved" @deleted="onHostDeleted" />
    <importDialog v-model="importVisible" @imported="session.refresh()" />
    <grantDialog v-model="grantsVisible" />
    <connectDialog
      :flow="connector.flow.value"
      :busy="connector.busy.value"
      :hostLabel="flowHostLabel"
      :goalLabel="flowGoalLabel"
      :canForget="flowCanForget"
      @close="connector.close"
      @trust="connector.trust"
      @answer="connector.answer"
      @forget="connector.forgetFingerprint" />
  </section>
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconArrowsTransferDown, IconDots, IconExternalLink, IconFileImport, IconFolder, IconGitBranch, IconKey, IconMessage, IconPlugConnectedX, IconPlus, IconSettings, IconTerminal2, IconX, IconZoomIn, IconZoomOut, IconZoomReset } from "@tabler/icons-vue";
import { resetTerminalFont, terminalFontDefault, terminalFontSize, zoomTerminalFont } from "./terminalFont";
import type { HarnessRemoteConnectionStatus, HarnessRemoteForward, HarnessRemoteHost, HarnessRemoteLaunch, HarnessRemoteTerminal, HarnessRemoteTmuxSession, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import connectDialog from "./connectDialog.vue";
import { useConnectFlow } from "./connectFlow";
import helperCard from "./helperCard.vue";
import hostDialog from "./hostDialog.vue";
import { jumpPathText } from "./jumpPath";
import importDialog from "./importDialog.vue";
import importList from "./importList.vue";
import { useFileDrop } from "./fileDrop";
import fileBrowser from "./files/fileBrowser.vue";
import { baseName } from "./files/filesFormat";
import persistenceDialog from "./persistenceDialog.vue";
import { isLoopback } from "./ports/portMemory";
import portPanel from "./ports/portPanel.vue";
import { closeTerminal, disconnectHost, errorMessage } from "./remoteApi";
import { openTerminalChatKey, useRemoteSession, type RemotePanelView } from "./remoteSession";
import { outcomeText, useSshImport } from "./sshImport";
import { useTerminalOpener } from "./terminalOpener";
import { agentBadge, agentName } from "./agentBadge";
import syncLayer from "./sync/syncLayer.vue";
import syncStatusBar from "./sync/syncStatusBar.vue";
import { useSyncStore } from "./sync/syncStore";
import { switchBlocked, useWorktreeSwitch } from "./sync/worktreeSwitch";
import { normalizePath, samePath } from "./sync/syncFormat";
import { orderKey, saveOrder, sortTerminals } from "./terminalOrder";
import { setManagedSessions, useTerminalTrees, type TerminalFollow, type TerminalTree } from "./terminalTree";
import terminalView from "./terminalView.vue";
import grantDialog from "./toolkit/grantDialog.vue";

// 远程面板分「终端」与「文件」两个视图，由所在面板（检视栏的远程面 / 首页侧边栏）持有当前视图；
// 停靠在窗口里时顶栏空白处兼作窗口拖动区（窄屏弹窗里不用）。
const props = withDefaults(defineProps<{ view?: RemotePanelView; dragRegion?: boolean; reserveLeft?: boolean; reserveRight?: boolean }>(), {
  view: "terminal",
  dragRegion: false,
  reserveLeft: false,
  reserveRight: false,
});
const emit = defineEmits<{ "update:view": [view: RemotePanelView] }>();

const { toast, remote, components: { actionButton, dropdownMenu, dropdownItem, popoverPanel, selectBox, selectOption } } = useHost();
// 远端文件首次切到后保持挂载，切走再回来不丢目录与选择。
const filesOpened = ref(props.view === "files");
watch(() => props.view, view => { if (view === "files") filesOpened.value = true; });
const session = useRemoteSession();
const openTerminalChat = inject(openTerminalChatKey, undefined);
const attachingChat = ref(false);
const chatTerminal = computed(() => {
  const term = session.activeTerminal.value;
  return openTerminalChat && term?.status === "running" && term.agent.adapter !== "generic" ? term : undefined;
});

async function attachChat(term: HarnessRemoteTerminal) {
  if (attachingChat.value || !openTerminalChat) return;
  attachingChat.value = true;
  try {
    await openTerminalChat(term.terminalId);
  } finally {
    attachingChat.value = false;
  }
}

const connector = useConnectFlow(session);
const syncStore = useSyncStore();
const hostDialogVisible = ref(false);
const editingHost = ref<HarnessRemoteHost>();
const importVisible = ref(false);
const grantsVisible = ref(false);

// 主机栏「⋯」：导入与外部 Agent 授权（次要操作收进菜单）。
function onMore(command: string | number) {
  if (command === "add") openAdd();
  else if (command === "import") importVisible.value = true;
  else if (command === "grants") grantsVisible.value = true;
  else if (command === "disconnect") void disconnect();
  else if (command === "fontIn") zoomTerminalFont(1);
  else if (command === "fontOut") zoomTerminalFont(-1);
  else if (command === "fontReset") resetTerminalFont();
}
const importer = useSshImport();
const menuOpen = ref(false);
const menuRef = ref<HTMLElement>();
const portsOpen = ref(false);
const opener = useTerminalOpener(session);
const badgeOf = (item: HarnessRemoteTerminal) => agentBadge(item);
const opening = opener.opening;
const hostSelectRef = ref<{ close: () => void }>();
// 关闭菜单：已打开的持久终端带 `terminalId`（可断开或结束），后台会话只带 `sessionName`（只能结束）；同时记录归属主机，防止切主机后误操作。
// 定位用 top + right：右缘贴所在标签的右缘，宽度随文字收缩、往左长，不用先量菜单宽度。
const closeMenu = ref<{ hostId: string; terminalId?: string; sessionName?: string; top: number; right: number; confirming: boolean } | null>(null);

const launchOptions: { launch: HarnessRemoteLaunch; label: string }[] = [
  { launch: "shell", label: "Shell" },
  { launch: "claudeCode", label: "Claude Code" },
  { launch: "codex", label: "Codex" },
  { launch: "agy", label: "Antigravity" },
];
// 当前主机的跳板路径，显示在连接状态的提示里。
const selectedJumpPath = computed(() => jumpPathText(session.hosts.value, session.selectedHostId.value));

const statusTexts: Record<HarnessRemoteConnectionStatus, string> = {
  disconnected: "未连接",
  connecting: "连接中",
  connected: "已连接",
  reconnecting: "重连中",
  failed: "连接失败",
};

const hostId = computed(() => session.selectedHostId.value);
const status = computed<HarnessRemoteConnectionStatus>(() => session.selectedState.value?.status ?? "disconnected");
/** 主机已断开且没有在自动重连：终端留着，连上后接回。 */
const hostAway = computed(() => status.value === "disconnected" || status.value === "failed");
// 已连接时状态胶囊只显示绿点与延迟（「已连接」在悬停提示与读屏文字里），给主机栏腾出宽度；其余状态照常显示文字。
const rttText = computed(() => {
  const rtt = session.selectedState.value?.rttMs;
  return status.value === "connected" && rtt !== undefined ? `${Math.round(rtt)} ms` : "";
});
const statusTitle = computed(() => [statusTexts[status.value], rttText.value].filter(Boolean).join(" · "));
const flowHost = computed(() => session.hosts.value.find(item => item.hostId === connector.flow.value?.hostId));
const flowHostLabel = computed(() => (flowHost.value ? `${flowHost.value.alias}（${flowHost.value.host}）` : "该主机"));
const flowGoalLabel = computed(() => session.hosts.value.find(item => item.hostId === connector.viaGoalId.value)?.alias ?? "");
const flowCanForget = computed(() => Boolean(flowHost.value?.fingerprint));

function openAdd() {
  editingHost.value = undefined;
  hostDialogVisible.value = true;
}

// 从下拉选项编辑：收起下拉再开对话框，编辑的可以不是当前选中的主机。
function openEdit(host: HarnessRemoteHost) {
  hostSelectRef.value?.close();
  editingHost.value = host;
  hostDialogVisible.value = true;
}

// 还没有任何主机时（首次打开），空态直接内嵌本机 ~/.ssh/config 的导入列表；配置里没有主机时退回「添加主机」空态。
const noHosts = computed(() => session.loaded.value && !session.loadError.value && !session.hosts.value.length);
const inlineImport = computed(() => noHosts.value && importer.entries.value.length > 0);
const emptyText = computed(() => {
  if (!session.loaded.value) return "正在读取远程主机…";
  return importer.loading.value ? "正在读取 ~/.ssh/config…" : "还没有远程主机";
});
// 首页「连接远程 VPS」在还没有主机时等本机配置读完再决定：有可导入的主机就停在内嵌列表，没有才弹添加主机对话框。
const addAfterImportCheck = ref(false);

watch(noHosts, async need => {
  if (!need) return;
  await importer.load();
  addIfNothingToImport();
}, { immediate: true });

function addIfNothingToImport() {
  if (!addAfterImportCheck.value || !importer.ready.value) return;
  addAfterImportCheck.value = false;
  if (!importer.entries.value.length) openAdd();
}

async function runInlineImport() {
  const outcome = await importer.apply();
  if (!outcome) return;
  await session.refresh();
  // 仍没有主机时内嵌列表留在原处并逐条展示原因；已导入部分主机时列表随空态消失，改用提示告知。
  if (!outcome.failures.length) toast.success(outcomeText(outcome));
  else if (session.hosts.value.length) toast.warning(`${outcome.failures.length} 个条目未成功：${outcome.failures[0]}`);
}

// 首页「连接远程 VPS」按钮的请求：面板挂载且主机列表读完后消费一次。
watch([session.pendingAddHost, session.loaded], ([pending, loaded]) => {
  if (!pending || !loaded) return;
  session.pendingAddHost.value = false;
  if (!noHosts.value) {
    openAdd();
    return;
  }
  addAfterImportCheck.value = true;
  addIfNothingToImport();
}, { immediate: true });

// 顶栏「连接主机」：选中该主机并连接。连上后同步引擎自动继续检测改动；主人停止过的同步保持停止，不在这里恢复。
watch(syncStore.pendingConnectHostId, async target => {
  if (!target) return;
  syncStore.pendingConnectHostId.value = "";
  session.selectHost(target);
  if (session.hostStates.value[target]?.status !== "connected") await connector.connect(target);
}, { immediate: true });

// 新加的主机直接选中；编辑已有主机不改变当前选择（可能编辑的是下拉里别的主机）。
async function onHostSaved(host: HarnessRemoteHost) {
  const added = !editingHost.value;
  await session.refresh();
  if (added) session.selectHost(host.hostId);
}

async function onHostDeleted() {
  await session.refresh();
}

// 用户自己选过标签（点标签、接入后台会话、新建终端）之后，不再按工程自动换标签（见 alignToProject）。
const autoAlignWindow = 20_000;
let pickedByUser = false;
let autoAlignUntil = performance.now() + autoAlignWindow;

function startNew(launch: HarnessRemoteLaunch) {
  menuOpen.value = false;
  pickedByUser = true;
  opener.openNew(launch);
}

function attachSession(name: string) {
  pickedByUser = true;
  void opener.attach(name);
}

// 已打开的终端按拖动排过的顺序显示（没排过的按打开先后）。
const orderedTerminals = computed(() => sortTerminals(hostId.value, session.hostTerminals.value));

// ---- 拖动标签排序 ----
// 只响应鼠标与触控笔的主键（触屏上横条照常左右滑动），从 × 上按下不算；移动超过阈值才进入拖动，之前仍是普通点击。
// 被拖的标签跟着指针平移，指针越过其他标签的中线就换位并立即记住顺序。
// 拖动结束的时刻：松手时浏览器还会在标签上补发一次点击，据此忽略。
let dragEndedAt = Number.NEGATIVE_INFINITY;
type TabDrag = { key: string; pointerId: number; startX: number; lastX: number; originLeft: number; el: HTMLElement; moved: boolean; dx: number };
const tabListRef = ref<HTMLElement>();
const tabDrag = ref<TabDrag | null>(null);
const draggingKey = computed(() => (tabDrag.value?.moved ? tabDrag.value.key : ""));
const dragThreshold = 4;
const edgeScroll = { zone: 24, step: 12 };

// 标签在横条可视区里的左缘（扣掉横条滚动），拖动中横条自动滚动时据此保持标签贴着指针。
function visualLeft(el: HTMLElement) {
  return el.offsetLeft - (tabListRef.value?.scrollLeft ?? 0);
}

function onTabPointerDown(item: HarnessRemoteTerminal, event: PointerEvent) {
  if (event.button !== 0 || event.pointerType === "touch" || (event.target as HTMLElement).closest(".tabClose")) return;
  const el = event.currentTarget as HTMLElement;
  tabDrag.value = { key: orderKey(item), pointerId: event.pointerId, startX: event.clientX, lastX: event.clientX, originLeft: visualLeft(el), el, moved: false, dx: 0 };
  window.addEventListener("pointermove", onTabDragMove);
  window.addEventListener("pointerup", endTabDrag);
  window.addEventListener("pointercancel", endTabDrag);
}

function onTabDragMove(event: PointerEvent) {
  const state = tabDrag.value;
  if (!state || event.pointerId !== state.pointerId) return;
  if (!state.moved) {
    if (Math.abs(event.clientX - state.startX) < dragThreshold) return;
    state.moved = true;
    closeMenu.value = null;
  }
  event.preventDefault();
  state.lastX = event.clientX;
  scrollNearEdge(event.clientX);
  followPointer(state);
}

// 按指针所在位置换位，并让被拖的标签贴着指针（横条贴边自动滚、滚轮滚动后同样适用）。
// 换位后标签要到下一次渲染才挪进新槽位，届时按新槽位再贴一次，否则指针停下（或只滚滚轮）时标签会偏开一个槽位。
function followPointer(state: TabDrag) {
  moveDraggedTo(state, state.lastX);
  const stick = () => {
    if (tabDrag.value === state) state.dx = state.lastX - state.startX - (visualLeft(state.el) - state.originLeft);
  };
  stick();
  void nextTick(stick);
}

// 一行放不下时，鼠标竖向滚轮在横条上左右滚动（拖动标签途中也可以，用来把远处的位置滚出来）。
// 横向为主的滚动（触控板横滑、多数浏览器的 Shift+滚轮）浏览器本来就横向滚，不拦；Ctrl / ⌘ + 滚轮留给缩放。
function onTabWheel(event: WheelEvent) {
  const list = tabListRef.value;
  if (!list || event.ctrlKey || event.metaKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY) || list.scrollWidth <= list.clientWidth) return;
  event.preventDefault();
  const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? list.clientWidth : 1;
  list.scrollLeft += event.deltaY * unit;
  if (tabDrag.value?.moved) followPointer(tabDrag.value);
}

function scrollNearEdge(x: number) {
  const list = tabListRef.value;
  if (!list || list.scrollWidth <= list.clientWidth) return;
  const rect = list.getBoundingClientRect();
  if (x < rect.left + edgeScroll.zone) list.scrollLeft -= edgeScroll.step;
  else if (x > rect.right - edgeScroll.zone) list.scrollLeft += edgeScroll.step;
}

// 目标位置 = 中线在指针左侧的其他已打开标签个数。
function moveDraggedTo(state: TabDrag, x: number) {
  const keys = orderedTerminals.value.map(orderKey);
  const from = keys.indexOf(state.key);
  if (from < 0) return;
  const others = [...(tabListRef.value?.querySelectorAll<HTMLElement>(".tabItem[data-order-key]") ?? [])].filter(el => el.dataset.orderKey !== state.key);
  const to = others.filter(el => { const rect = el.getBoundingClientRect(); return x > rect.left + rect.width / 2; }).length;
  if (to === from) return;
  const next = keys.filter(key => key !== state.key);
  next.splice(to, 0, state.key);
  saveOrder(hostId.value, next);
}

function cancelTabDrag() {
  if (!tabDrag.value) return;
  tabDrag.value = null;
  window.removeEventListener("pointermove", onTabDragMove);
  window.removeEventListener("pointerup", endTabDrag);
  window.removeEventListener("pointercancel", endTabDrag);
}

function endTabDrag(event: PointerEvent) {
  const state = tabDrag.value;
  if (state && event.pointerId !== state.pointerId) return;
  if (state?.moved) dragEndedAt = performance.now();
  cancelTabDrag();
}

const managedSessions = computed(() => (opener.probe.value?.hostId === hostId.value ? opener.probe.value.sessions : []));
// 后台会话：远端仍在运行、但没有在本侧边栏打开的受管会话，最近活动的在前。
const backgroundSessions = computed(() => {
  const opened = new Set(session.hostTerminals.value.map(item => item.sessionName).filter(Boolean));
  return managedSessions.value.filter(item => !item.terminalId && !opened.has(item.name)).sort((a, b) => b.lastActivity - a.lastActivity);
});
const emptyTerminalText = computed(() => {
  if (session.hostTerminals.value.length) return "选择一个标签查看终端";
  return backgroundSessions.value.length ? "点击上方的后台会话接入，或新建终端" : "该主机还没有终端";
});

// 终端实际所在的远端工作树（设计 §3.4）：各终端可能各在一个工作树里，标签上标出分支，点标签时当前工程跟过去。
const trees = useTerminalTrees();
watch(managedSessions, sessions => setManagedSessions(hostId.value, sessions), { immediate: true });
const defaultRemoteDir = computed(() => session.hosts.value.find(item => item.hostId === hostId.value)?.defaultRemoteDir);
// 当前工程在这台主机上同步的绑定
const baseStatus = computed(() => syncStore.pickForHost(hostId.value, defaultRemoteDir.value));
// 侧边栏正在看的绑定（同步状态条显示的那一个）：点了别处的终端后改看它所在的绑定，否则同 `baseStatus`
const syncedStatus = computed(() => syncStore.shownForHost(hostId.value, defaultRemoteDir.value));
const terminalTrees = computed(() => Object.fromEntries(session.hostTerminals.value.map(item => [item.terminalId, trees.treeOf(item)])));

// 标签上的分支：终端分在不同工作树里、或终端不在当前工程同步的工作树里时才标（都在同一处时不占地方）；
// 只标对得上工作树或 Agent 报了分支的终端，普通 shell 在家目录之类的不标。
const treeTags = computed(() => {
  const synced = syncedStatus.value;
  const tagged = session.hostTerminals.value.flatMap(item => {
    const tree = terminalTrees.value[item.terminalId];
    return tree && (tree.worktree || item.workBranch) ? [{ item, tree }] : [];
  });
  const places = new Set(tagged.map(({ tree }) => normalizePath(tree.worktree?.path ?? tree.dir)));
  const out: Record<string, { label: string; short: string; away: boolean }> = {};
  for (const { item, tree } of tagged) {
    const away = Boolean(synced && !trees.inSynced(tree, synced));
    // 标签上只写分支名最后一段（`plan/foo` 写 `foo`），完整分支在悬停提示里
    if (places.size > 1 || away) out[item.terminalId] = { label: tree.label, short: tree.label.split("/").filter(Boolean).pop() ?? tree.label, away };
  }
  return out;
});

// 终端所在的绑定：在当前工程同步的地方时是当前工程的绑定，否则按 `followOf` 找（带 `worktree` 时该绑定还要改为同步它）；对不上任何绑定时缺省。
function targetOf(tree: TerminalTree): TerminalFollow | undefined {
  const base = baseStatus.value;
  if (base && trees.inSynced(tree, base)) return { status: base };
  return trees.followOf(tree, hostId.value, base);
}

// 不在侧边栏正在看的同步处的终端：标签用虚线圈出，值为点它时侧边栏改看哪个绑定（对不上任何绑定时为 null，点了回到当前工程的绑定）。
// 侧边栏没有在看的同步时没有参照，只圈对得上某个绑定、点了会改看过去的终端。
const awayTerminals = computed(() => {
  const synced = syncedStatus.value;
  const out: Record<string, TerminalFollow | null> = {};
  for (const item of session.hostTerminals.value) {
    const tree = terminalTrees.value[item.terminalId];
    if (!tree || (synced && trees.inSynced(tree, synced))) continue;
    const target = targetOf(tree) ?? null;
    if (synced || target) out[item.terminalId] = target;
  }
  return out;
});

const projectNameOf = (directory: string) => baseName(syncStore.projectFor(directory));
const isCurrentProject = (status: HarnessSyncStatus) => samePath(syncStore.projectFor(status.binding.localDirectory), syncStore.workspaceDirectory.value);
const linkOf = (status: HarnessSyncStatus | undefined) => (status ? syncStore.linkSessions.value[status.binding.bindingId] : undefined);

function tabTitle(item: HarnessRemoteTerminal) {
  const cli = item.agent.adapter === "generic" ? "" : agentName(item);
  const head = cli && item.title !== cli ? `${cli} · ${item.title}` : item.title;
  const tree = terminalTrees.value[item.terminalId];
  if (!tree) return head;
  const lines = [head, `${tree.worktree ? `工作树 ${tree.label}` : "目录"} · ${tree.dir}`];
  if (item.terminalId in awayTerminals.value) lines.push(followText(awayTerminals.value[item.terminalId]!));
  return lines.join("\n");
}

// 悬停提示里说清点了会怎样；文案写出工程名，不用「本工程」「左侧」。
function followText(target: TerminalFollow | null) {
  const synced = syncedStatus.value;
  const base = baseStatus.value;
  if (!target) {
    if (!synced) return "";
    const outside = `不在工程 ${projectNameOf(synced.binding.localDirectory)} 同步的目录里`;
    return synced.binding.bindingId === base?.binding.bindingId || !syncStore.workspaceDirectory.value ? outside : `${outside}，点击后状态条回到当前工程 ${baseName(syncStore.workspaceDirectory.value)}`;
  }
  const status = target.status;
  const name = projectNameOf(status.binding.localDirectory);
  const current = isCurrentProject(status);
  // 状态条已经在看这个绑定时（只差工作树）不用再说改看
  const showing = synced?.binding.bindingId === status.binding.bindingId;
  const lead = linkOf(status)
    ? `点击切到工程 ${name} 的联调会话`
    : showing ? "" : current ? `点击后状态条回到当前工程 ${name}` : `点击后状态条改看工程 ${name}（当前工程不变）`;
  if (!target.worktree) return lead;
  const who = current ? `当前工程 ${name}` : `工程 ${name}`;
  const blocked = switchBlocked(status);
  if (blocked) return `${lead ? `${lead}；` : ""}${who} 暂不能改为同步该工作树：${blocked}`;
  return `${lead ? `${lead}，并让它` : `点击让${who} `}改为同步该工作树（本机仓库切到它的分支，未提交的改动会保留）`;
}

// 点标签：切到该终端。左侧工程与会话默认不动，只有终端所在的绑定开着联调、有联调会话时才跳到那个会话。
// 终端不在侧边栏正在看的同步处时（虚线圈出），状态条改看它所在的绑定（目标见 `targetOf`）：工作树已开成工程的只改看、不改文件；
// 还没开成工程的让对应绑定改为同步它（由 git 更新文件；会覆盖未提交的改动或有未决冲突时不切，提示原因，
// 状态条下的提醒卡仍可处理）；对不上任何绑定的回到当前工程的绑定。拖动排序结束时的那次点击不算。
async function onTabClick(item: HarnessRemoteTerminal) {
  if (performance.now() - dragEndedAt < 300) return;
  pickedByUser = true;
  session.selectTerminal(item.terminalId);
  session.requestFocus(item.terminalId);
  const tree = terminalTrees.value[item.terminalId];
  const target = tree ? targetOf(tree) : undefined;
  const away = item.terminalId in awayTerminals.value;
  if (away || linkOf(target?.status)) await followTerminal(item.terminalId, target, away);
}

// 正在跟过去的终端：跟随中换了工程时，「换工程对齐」不把它换走。同一时间只跟一个，跟随中再点别的标签只切终端。
let followingId = "";
const worktreeSwitch = useWorktreeSwitch();

async function followTerminal(terminalId: string, target: TerminalFollow | undefined, away: boolean) {
  if (followingId) return;
  followingId = terminalId;
  const host = hostId.value;
  try {
    const link = linkOf(target?.status);
    // 跳到联调会话（含跨工程）；被取消（如有未保存的改动时选了取消）时不再改看、不改工作树
    if (link && syncStore.hooks.openSession) {
      if (!(await syncStore.hooks.openSession(syncStore.projectFor(link.directory), link.file))) return;
      // 换了工程时等改看记录随之作废后再按新的当前工程计算
      await nextTick();
    }
    if (!away) return;
    // 改看该绑定；它就是当前工程的绑定（或对不上任何绑定）时回到当前工程
    const shown = target && target.status.binding.bindingId !== baseStatus.value?.binding.bindingId ? target.status.binding.bindingId : "";
    if (session.activeTerminalId.value === terminalId) syncStore.pin(host, shown);
    const worktree = target?.worktree;
    // 途中（如跳会话时确认未保存的改动）用户又点了别的标签，就不再替它换工作树
    const status = target && syncStore.bindings.value[target.status.binding.bindingId];
    if (!worktree || !status || session.activeTerminalId.value !== terminalId) return;
    if (status.worktrees.some(entry => entry.current && samePath(entry.path, worktree.path))) return;
    const blocked = switchBlocked(status);
    if (blocked) toast.warning(`工作树没有跟过去：${projectNameOf(status.binding.localDirectory)} ${blocked}`);
    else await worktreeSwitch.switchTo(status.binding.bindingId, worktree);
  } finally {
    await nextTick();
    followingId = "";
  }
}

// 正在看的标签被横条遮住时（如随工程自动换过去）只横向滚动横条本身，露出即可；已完整可见时不滚，免得收起刚打开的浮层。
watch(
  () => session.activeTerminalId.value,
  id => {
    void nextTick(() => {
      const list = tabListRef.value;
      const el = id ? list?.querySelector<HTMLElement>(`.tabItem[data-terminal-id="${id}"]`) : null;
      if (!list || !el) return;
      const view = list.getBoundingClientRect();
      const rect = el.getBoundingClientRect();
      if (rect.left < view.left) list.scrollLeft -= view.left - rect.left;
      else if (rect.right > view.right) list.scrollLeft += Math.min(rect.right - view.right, rect.left - view.left);
    });
  },
);

// 反方向：正在看的终端不在当前工程同步的工作树里时，换到横条上第一个在的终端（没有就不动）。
function alignToProject() {
  const synced = baseStatus.value;
  if (!synced || (followingId && session.activeTerminalId.value === followingId)) return;
  const inside = (item: HarnessRemoteTerminal) => {
    const tree = terminalTrees.value[item.terminalId];
    return Boolean(tree && trees.inSynced(tree, synced));
  };
  const active = session.activeTerminal.value;
  if (active && active.hostId === hostId.value && inside(active)) return;
  const next = orderedTerminals.value.find(item => item.openedBy !== "harness" && inside(item));
  if (next) session.selectTerminal(next.terminalId);
}

// 换工程时对齐一次。
watch(() => syncStore.workspaceDirectory.value, alignToProject);

// 刚打开（含重启后重新接入）或换主机后的一小段时间里，标签是自动选的、各终端的目录也陆续才读到（Agent 一轮结束才报目录）：
// 用户还没自己选过标签时，目录一读到就再对齐一次；选过之后不再替用户换。
// 跨主机显式切到某个指定终端（如点通知或中栏「去终端」）时保留该选择，不被自动对齐覆盖。
watch(hostId, () => {
  closeMenu.value = null;
  menuOpen.value = false;
  portsOpen.value = false;
  cancelTabDrag();
  pickedByUser = Boolean(session.activeTerminalId.value && session.activeTerminalId.value === session.explicitTerminalId.value);
  autoAlignUntil = performance.now() + autoAlignWindow;
});
watch(status, next => {
  if (next !== "connected") {
    closeMenu.value = null;
    menuOpen.value = false;
    portsOpen.value = false;
    cancelTabDrag();
  }
});
const treeKey = computed(() => [
  syncedStatus.value?.binding.bindingId ?? "",
  ...session.hostTerminals.value.map(item => `${item.terminalId}:${terminalTrees.value[item.terminalId]?.worktree?.path ?? ""}`),
].join("|"));
watch(treeKey, () => {
  if (!pickedByUser && session.explicitTerminalId.value !== session.activeTerminalId.value && performance.now() < autoAlignUntil) alignToProject();
}, { immediate: true });

// 新建工作树工程后在新工作树里开终端：左侧切到新工程后主机选择随新绑定，起始目录随之落在新工作树。
watch(
  [() => syncStore.terminalRequest.value, hostId, status, () => syncStore.workspaceDirectory.value],
  ([request]) => {
    if (!request || request.hostId !== hostId.value || status.value !== "connected" || !samePath(syncStore.workspaceDirectory.value, request.directory)) return;
    syncStore.terminalRequest.value = null;
    opener.openNew("shell");
  },
  { immediate: true },
);

// 标签名优先用已知的会话标题，缺省退回「前台程序 · 目录名」，再读不到退回会话名。
function sessionLabel(item: HarnessRemoteTmuxSession) {
  return item.title?.trim() || [item.command, item.cwd && baseName(item.cwd)].filter(Boolean).join(" · ") || item.name;
}

function sessionTitle(item: HarnessRemoteTmuxSession) {
  const proc = [item.command, item.cwd].filter(Boolean).join(" · ");
  const meta = `${item.local ? "本机" : "其他电脑"} · ${item.attachedClients} 个接入 · ${formatActivity(item.lastActivity)}`;
  return [item.title, proc, item.name, meta, "点击接入"].filter(Boolean).join("\n");
}
const hostForwards = computed(() => session.forwards.value[hostId.value] ?? []);

function formatActivity(timestamp: number) {
  const minutes = Math.max(0, Math.round((Date.now() - timestamp) / 60_000));
  if (minutes < 1) return "刚刚活动";
  if (minutes < 60) return `${minutes} 分钟前`;
  return minutes < 1440 ? `${Math.round(minutes / 60)} 小时前` : `${Math.round(minutes / 1440)} 天前`;
}

// tmux 终端先弹关闭菜单（转入后台 / 结束远端会话）；普通终端与已结束终端直接关闭。
function onCloseClick(terminal: HarnessRemoteTerminal, event: MouseEvent) {
  if (terminal.persistence !== "tmux" || terminal.status === "ended") {
    void closeTab(terminal.terminalId, "kill");
    return;
  }
  openCloseMenu(event, { terminalId: terminal.terminalId });
}

// 后台会话的 × 只提供「结束远端会话」，同样要二次确认。
function onSessionCloseClick(sessionName: string, event: MouseEvent) {
  openCloseMenu(event, { sessionName });
}

// 菜单挂在 body 上按视口定位：贴着 × 所在标签的下方、右缘与标签对齐；再点同一个 × 收起。
function openCloseMenu(event: MouseEvent, target: { terminalId?: string; sessionName?: string }) {
  const current = closeMenu.value;
  const currentHostId = hostId.value;
  if (current && current.hostId === currentHostId && current.terminalId === target.terminalId && current.sessionName === target.sessionName) {
    closeMenu.value = null;
    return;
  }
  const button = event.currentTarget as HTMLElement;
  const rect = (button.closest(".tabItem") ?? button).getBoundingClientRect();
  closeMenu.value = { hostId: currentHostId, ...target, top: rect.bottom + 4, right: Math.max(8, document.documentElement.clientWidth - rect.right), confirming: false };
}

// 标签条滚动、窗口改尺寸后锚点已变，直接收起；Esc 同样收起。
function dismissCloseMenu() {
  closeMenu.value = null;
}

function closeMenuOnEscape(event: KeyboardEvent) {
  if (event.key === "Escape" && closeMenu.value) closeMenu.value = null;
}

function detachFromMenu() {
  const menu = closeMenu.value;
  if (!menu || menu.hostId !== hostId.value) {
    closeMenu.value = null;
    return;
  }
  if (menu.terminalId) void closeTab(menu.terminalId, "detach");
}

function confirmKill() {
  const menu = closeMenu.value;
  if (!menu || menu.hostId !== hostId.value) {
    closeMenu.value = null;
    return;
  }
  if (!menu.confirming) { menu.confirming = true; return; }
  closeMenu.value = null;
  if (menu.terminalId) void closeTab(menu.terminalId, "kill");
  else if (menu.sessionName) void opener.kill(menu.sessionName);
}

// 断开后会话转入后台、结束后会话消失：关闭后都重读一次会话列表。
async function closeTab(terminalId: string, mode: "detach" | "kill") {
  closeMenu.value = null;
  try {
    await closeTerminal(terminalId, mode);
  } catch (error) {
    toast.error(errorMessage(error, "关闭终端失败"));
  }
  await session.refresh();
  void opener.loadSessions(true);
}

function openForwardUrl(url: string) {
  void remote.openExternal(url).catch(error => toast.error(errorMessage(error, "打开链接失败")));
}

// 远端目标是回环地址时只显示端口。
function forwardLabel(forward: HarnessRemoteForward) {
  return isLoopback(forward.remoteHost) ? `:${forward.remotePort}` : `${forward.remoteHost}:${forward.remotePort}`;
}

function forwardTitle(forward: HarnessRemoteForward) {
  return `在本机浏览器打开 ${forward.url}\n本机 127.0.0.1:${forward.localPort} → 远端 ${forward.remoteHost}:${forward.remotePort}\n${forward.connections} 个连接`;
}

const stoppingForward = ref("");
async function closeForwardItem(forward: HarnessRemoteForward) {
  stoppingForward.value = forward.forwardId;
  try {
    await session.stopForward(forward);
  } catch (error) {
    toast.error(errorMessage(error, "停止端口转发失败"));
  } finally {
    stoppingForward.value = "";
  }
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
  const target = event.target as Node;
  if (menuOpen.value && !menuRef.value?.contains(target)) menuOpen.value = false;
  if (closeMenu.value && !(target as HTMLElement).closest?.(".closePopover, .tabClose")) closeMenu.value = null;
}

// 连接成功或切换主机后读取端口转发与后台会话；窗口重新获得焦点时再刷新后台会话（期间可能在别处新开或结束了会话）。
watch([hostId, status], ([id, state]) => {
  if (!id || state !== "connected") return;
  void session.loadForwards(id);
  void opener.loadSessions(true);
}, { immediate: true });

function refreshOnFocus() {
  if (status.value === "connected") void opener.loadSessions(true);
}

let stopFileDrop: (() => void) | undefined;
onMounted(() => {
  document.addEventListener("pointerdown", closeMenuOutside);
  document.addEventListener("keydown", closeMenuOnEscape);
  window.addEventListener("resize", dismissCloseMenu);
  window.addEventListener("focus", refreshOnFocus);
  stopFileDrop = useFileDrop(session).start();
});
onBeforeUnmount(() => {
  document.removeEventListener("pointerdown", closeMenuOutside);
  document.removeEventListener("keydown", closeMenuOnEscape);
  window.removeEventListener("resize", dismissCloseMenu);
  window.removeEventListener("focus", refreshOnFocus);
  window.removeEventListener("pointermove", onTabDragMove);
  window.removeEventListener("pointerup", endTabDrag);
  window.removeEventListener("pointercancel", endTabDrag);
  stopFileDrop?.();
});
</script>

<style lang="scss" scoped>
// 远程面板 = 顶栏（44，与左栏、中栏、检视栏顶栏同高同线）+ 主体（左右与底部留 8，内嵌卡片圆角 16 − 8 = 8）。
.remotePanel {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  overflow: hidden;

  .panelHeader {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    height: var(--harnessPanelHeaderHeight, 44px);
    padding: 0 var(--uiSpace8);
    min-width: 0;
    container-type: inline-size;
    -webkit-user-select: none;
    user-select: none;
    transition:
      padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
      padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--harnessRightPlateInset, var(--uiSpace6)) + 28px + var(--uiSpace6));
    }

    &.reserveRight {
      padding-right: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--harnessRightPlateInset, var(--uiSpace6)) + var(--workspaceRightTogglesWidth, 28px) + var(--uiSpace2));
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }

    // 栏窄时延迟让位（悬停状态点仍可看到），终端 / 文件只留图标
    @container (max-width: 400px) {
      .rttText { display: none; }
    }

    @container (max-width: 340px) {
      .viewTab span { display: none; }
    }
  }

  // 与检视栏标签同一形制：文字标签 + 选中下方 2px 指示条
  .viewTabs {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace2);

    .viewTab {
      position: relative;
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 28px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      white-space: nowrap;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard);

      &::after {
        position: absolute;
        left: 50%;
        bottom: 0;
        width: 20px;
        height: 2px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiAccent);
        transform: translateX(-50%) scaleX(0);
        opacity: 0;
        transition:
          transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
          opacity var(--uiDurationFast) var(--uiEaseStandard);
        content: "";
      }

      &:hover {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &[aria-selected="true"] {
        color: var(--uiTextPrimary);

        &::after {
          transform: translateX(-50%) scaleX(1);
          opacity: 1;
        }
      }

      @media (prefers-reduced-motion: reduce) {
        &::after { transition: none; }
      }
    }
  }

  // 主机组靠右：选择框随栏宽收缩，其余按钮不动。
  .hostGroup {
    display: flex;
    flex: 1 1 0;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .hostSelect {
    flex: 0 1 152px;
    width: 152px;
    min-width: 64px;

    // 下拉框在窄窗口下会加高到触控尺寸，撑满顶栏；鼠标操作时保持与旁边按钮同高。
    @media (max-width: 640px) and (pointer: fine) {
      :deep(.selectTrigger.selectTrigger.sizeSmall) {
        min-height: 28px;
        border-radius: var(--uiRadiusSm);
      }
    }
  }

  .statusDot {
    display: block;
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiTextDisabled);

    &[data-status="connected"] { background: var(--uiSuccessIcon); }
    &[data-status="connecting"],
    &[data-status="reconnecting"] { background: var(--uiWarningIcon); }
    &[data-status="failed"] { background: var(--uiDangerIcon); }
  }

  .rttText {
    flex-shrink: 0;
    padding: 0 var(--uiSpace2);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .srOnly {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .barButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace4);
    min-width: 28px;
    height: 28px;
    padding: 0 var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusFull);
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
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: default;
    }
  }

  // 端口转发按钮：有转发时带数量角标，弹层打开时保持按下态。
  .portsButton {
    &.open {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    .portsCount {
      min-width: 14px;
      height: 14px;
      padding: 0 3px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandContainer);
      color: var(--uiBrandText);
      font-size: 10px;
      font-weight: 600;
      line-height: 14px;
      text-align: center;
    }
  }

  // 主体与终端区：行与行之间统一 6，终端卡贴满剩余高度，同步状态栏在最下。
  .panelBody,
  .terminalBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace6);
    min-width: 0;
    min-height: 0;
  }

  .panelBody {
    padding: 0 var(--uiSpace8) var(--uiSpace8);
  }

  .sessionStrip {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;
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

  .importPane {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace10);
    min-height: 0;
    padding-top: var(--uiSpace8);

    .importHead {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }

    .importTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 600;
      line-height: var(--uiLineBodySm);
    }

    .importHint {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .importBody {
      flex: 1;
    }

    .importActions {
      display: flex;
      flex-shrink: 0;
      justify-content: flex-end;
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
    max-width: 210px;
    border-radius: var(--uiRadiusSm);
    color: var(--uiTextSecondary);

    // 带分支的标签放宽一些；挤不下时先缩标题，分支至少留几个字
    &.withTree {
      max-width: 264px;
    }
    -webkit-user-select: none;
    user-select: none;
    // 松手时从指针位置滑回槽位；拖动中不加过渡，紧跟指针。
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.dragging {
      position: relative;
      z-index: 1;
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
      transition: none;
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }

    &:hover {
      background: var(--uiFillSubtle);
    }

    &.active {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    // 不在当前工程同步的地方：虚线圈出，点了左侧工程与底部工作树会跟过去；接管中的醒目边框优先。
    &.away:not(.harnessControl) {
      position: relative;

      &::after {
        position: absolute;
        inset: 0;
        border: 1px dashed var(--uiBorderControl);
        border-radius: inherit;
        content: "";
        pointer-events: none;
      }
    }

    // Harness 接管中的标签带醒目边框。
    &.harnessControl {
      box-shadow: inset 0 0 0 1px var(--uiWarningIcon);
    }

    // 后台会话：细边框与弱化文字，点击即接入本侧边栏。
    &.background {
      box-shadow: inset 0 0 0 1px var(--uiBorderDefault);
      color: var(--uiTextTertiary);

      &:hover {
        color: var(--uiTextSecondary);
      }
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
        background: var(--uiFocusPlate);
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

      &[data-status="reconnecting"] {
        background: var(--uiWarningIcon);
      }

      &[data-status="ended"] {
        background: var(--uiTextDisabled);
      }

      &[data-status="background"] {
        background: transparent;
        box-shadow: inset 0 0 0 1px var(--uiTextTertiary);
      }
    }

    .tabTitle {
      overflow: hidden;
      min-width: 28px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .tabState {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);

      &.warn,
      &.control,
      &.agent[data-tone="attention"] {
        color: var(--uiWarningIcon);
      }

      &.agent[data-tone="working"] {
        color: var(--uiBrandText);
      }

      // 所在工作树的分支：在当前工程同步的工作树里的用次要字色，在别处的（away）再淡一级
      &.tree {
        display: inline-flex;
        align-items: center;
        gap: 2px;
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        white-space: nowrap;

        &.away {
          color: var(--uiTextTertiary);
        }

        .treeLabel {
          overflow: hidden;
          max-width: 80px;
          text-overflow: ellipsis;
        }

        svg {
          flex-shrink: 0;
        }
      }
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
        background: var(--uiFocusPlate);
      }
    }
  }

  // 转发条：与标签同一套小标签形制，图标与标签内文字和下方同步条对齐；窄栏换行时各行仍从图标右侧起排。
  .forwardBar {
    display: flex;
    flex-shrink: 0;
    align-items: flex-start;
    gap: var(--uiSpace6);
    min-width: 0;
    padding-left: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;

    .forwardIcon {
      flex-shrink: 0;
      height: 22px;
      color: var(--uiTextTertiary);
    }

    .forwardList {
      display: flex;
      flex: 1;
      flex-wrap: wrap;
      gap: var(--uiSpace4);
      min-width: 0;
    }

    .forwardChip {
      display: inline-flex;
      align-items: center;
      height: 22px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);

        .forwardGo {
          color: var(--uiTextSecondary);
        }
      }
    }

    .forwardOpen,
    .forwardStop {
      display: inline-flex;
      align-items: center;
      height: 100%;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: inherit;
      font: inherit;
      cursor: pointer;

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }
    }

    .forwardOpen {
      gap: var(--uiSpace4);
      padding: 0 var(--uiSpace2) 0 var(--uiSpace6);
    }

    .forwardDot {
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiSuccessIcon);
    }

    .forwardLocal,
    .forwardGo {
      color: var(--uiTextTertiary);
    }

    .forwardStop {
      justify-content: center;
      width: 20px;
      color: var(--uiTextTertiary);

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        color: var(--uiTextDisabled);
        cursor: default;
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
      width: max-content;
      min-width: 120px;
      padding: var(--uiSpace4);
      border-radius: 12px;
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowFloat);
    }

    .menuItem {
      height: 28px;
      padding: 0 var(--uiSpace10);
      white-space: nowrap;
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

// 主机下拉的选项同样经 Teleport 挂在 body 下：主机名、地址，右侧编辑按钮常驻弱化、悬停该行时转实。
.hostSelectPopper .hostOption {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;

  .hostOptionText {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hostOptionName {
    font-weight: 600;
  }

  .hostOptionAddr {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-weight: 400;
  }

  .hostOptionEdit {
    display: grid;
    flex-shrink: 0;
    place-items: center;
    width: 24px;
    height: 24px;
    margin-right: calc(-1 * var(--uiSpace4));
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextDisabled);
    cursor: pointer;

    &:hover {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }
  }
}

.hostSelectPopper .isHighlighted .hostOptionEdit {
  color: var(--uiTextSecondary);
}

// 关闭菜单经 Teleport 挂在 body 下，样式不能嵌在 .remotePanel 里；宽度随文字，圆角与内边距同心（12 − 4 = 8）。
.closePopover {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  width: max-content;
  max-width: calc(100vw - 16px);
  padding: var(--uiSpace4);
  border-radius: 12px;
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .menuItem {
    height: 28px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    text-align: left;
    white-space: nowrap;
    cursor: pointer;

    &.danger {
      color: var(--uiDangerText);
    }

    &:hover,
    &:focus-visible {
      outline: none;
      background: var(--uiFillSubtle);
    }
  }
}
</style>

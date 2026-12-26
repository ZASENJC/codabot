import { computed, onBeforeUnmount, onMounted, provide, ref, shallowRef, watch, type Ref } from "vue";
import type { HarnessKernelId } from "@coda/contracts/harnessAcp";
import { isAcpKernel, type AcpSessionStore } from "./acp/acpSession";
import { createCcStore } from "./cc/ccSession";
import type { HarnessPulseTarget } from "./host";
import { isRemoteTuiKernel } from "./useSessionProjection";
import { createRemoteSession, remoteSessionKey, type RemotePanelView } from "./remote/remoteSession";
import { listToolkitGrants } from "./remote/toolkit/toolkitApi";
import { useSyncStore } from "./remote/sync/syncStore";
import { stateLabel, syncTone, type SyncTone } from "./remote/sync/syncFormat";
import type { HarnessInspectorTab } from "./rightInspector/harnessInspectorPanel.vue";

const tabStorageKey = "coda.harness.inspectorTab";

function loadSavedTab(): HarnessInspectorTab {
  if (typeof localStorage === "undefined") return "git";
  try {
    const raw = localStorage.getItem(tabStorageKey);
    if (raw === "files" || raw === "git" || raw === "memory" || raw === "remote" || raw === "remoteFiles") return raw;
  } catch { /* 忽略存储异常 */ }
  return "git";
}

function saveTab(tab: HarnessInspectorTab) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(tabStorageKey, tab);
  } catch { /* 忽略存储异常 */ }
}

interface PanelOptions {
  currentDirectory: Ref<string>;
  activeKernel: Ref<HarnessKernelId>;
  allAcpStores: readonly AcpSessionStore[];
  hasWorkspace: Ref<boolean>;
  isGuidePreview: Ref<boolean>;
  effectiveNarrow: Ref<boolean>;
  rightSidebarOpen: Ref<boolean>;
  expandRight: () => void;
}

// 页面内的各入口都借用这一个远程事件流与 TUI 存储。
export function useRemotePanel(options: PanelOptions) {
  const { currentDirectory, activeKernel, allAcpStores, hasWorkspace, isGuidePreview, effectiveNarrow, rightSidebarOpen, expandRight } = options;
  let disposed = false;
  const inspectorTab = ref<HarnessInspectorTab>(isGuidePreview.value ? "git" : loadSavedTab());
  const remoteSession = createRemoteSession();
  const syncStore = useSyncStore();
  // 中栏远程 Claude Code 内核（harnessTermViewDesign §6）：会话索引与当前会话的会话记录，经远程事件流推送。
  const ccStore = createCcStore(remoteSession);
  const emptyRemoteOpen = ref(false);
  const emptyRemoteTab = ref<RemotePanelView>("terminal");

  // 右栏两个面各记住上次停在哪个标签，面板开关切回来时回到原处（动态「浏览器」栏不持久化也不覆盖本地默认标签）。
  const isRemoteTab = (tab: HarnessInspectorTab) => tab === "remote" || tab === "remoteFiles";
  const lastLocalTab = ref<HarnessInspectorTab>(isRemoteTab(inspectorTab.value) || inspectorTab.value === "browser" ? "git" : inspectorTab.value);
  const lastRemoteTab = ref<HarnessInspectorTab>(inspectorTab.value === "remoteFiles" ? "remoteFiles" : "remote");

  watch(inspectorTab, next => {
    if (!isGuidePreview.value && next !== "browser") saveTab(next);
    if (isRemoteTab(next)) lastRemoteTab.value = next;
    else if (next !== "browser") lastLocalTab.value = next;
    if (isRemoteTab(next) && !isGuidePreview.value) {
      remoteSession.start();
    }
  });

  // 中栏顶栏的远程面开关：右栏展开着、且正停在远程面时亮起。
  const remoteFaceOpen = computed(() => rightSidebarOpen.value && !isGuidePreview.value && isRemoteTab(inspectorTab.value));

  provide(remoteSessionKey, remoteSession);
  // ACP 会话（agy / dsh）注入了远程工具包时，需主人授权的操作经远程事件流弹卡（A-D11），所以它们在线期间常驻事件流。
  watch(
    () => !isGuidePreview.value
      && allAcpStores.some(store => Boolean(store.status.value?.connected && store.status.value.remoteToolkit)),
    on => {
      if (on) remoteSession.start();
    },
    { immediate: true },
  );

  // ---- 镜像工程与远程 VPS 侧边栏状态联动 ----
  // 工程的镜像状态：工程目录本身的同步优先，其次落在工程子目录里的
  const mirrorOf = (directory: string) => syncStore.forProject(directory)[0];
  const currentMirror = computed(() => (currentDirectory.value ? mirrorOf(currentDirectory.value) : undefined));
  const pendingReviewMirrors = computed(() => (
    currentDirectory.value
      ? syncStore.forProject(currentDirectory.value).filter(item => item.counts.pendingReview > 0)
      : []
  ));
  const mirrorPendingCount = computed(() =>
    pendingReviewMirrors.value.reduce((sum, item) => sum + item.counts.pendingReview, 0),
  );
  const mirrorReviewPopoverOpen = ref(false);

  watch([activeKernel, currentDirectory, mirrorPendingCount], ([kernel, , count]) => {
    if (!isAcpKernel(kernel) || count <= 0) mirrorReviewPopoverOpen.value = false;
  });

  function openMirrorReview() {
    const target = pendingReviewMirrors.value[0];
    if (!target) return;
    mirrorReviewPopoverOpen.value = false;
    syncStore.openDetail(target.binding.bindingId, "review");
    if (effectiveNarrow.value) {
      inspectorTab.value = "remote";
      expandRight();
    }
  }
  const toneOf = (directory: string): SyncTone => {
    const mirror = mirrorOf(directory);
    if (!mirror) return "offline";
    // 主机未连接时同步引擎可能还没来得及上报离线，这里按连接状态兜底显示灰点。
    return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? syncTone(mirror) : "offline";
  };
  const toneText = (directory: string) => {
    const mirror = mirrorOf(directory);
    return mirror ? stateLabel(mirror, toneOf(directory)) : "未连接";
  };
  const currentMirrorTitle = computed(() => {
    const mirror = currentMirror.value;
    if (!mirror) return "";
    return `镜像自 ${mirror.hostAlias}：${mirror.binding.remotePath}\n${toneText(currentDirectory.value)}`;
  });
  const overallTone = computed<SyncTone | "">(() => {
    const tones = syncStore.list.value.map(item => syncTone(item));
    for (const tone of ["error", "paused", "attention", "transferring", "pending"] as const) if (tones.includes(tone)) return tone;
    return tones.length ? (tones.includes("synced") ? "synced" : "offline") : "";
  });
  const reconnectTarget = computed(() => {
    if (isGuidePreview.value) return undefined;
    const mirror = currentMirror.value;
    if (!mirror) return undefined;
    return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? undefined : mirror;
  });

  function showTerminalPanel() {
    if (hasWorkspace.value) {
      inspectorTab.value = "remote";
      expandRight();
    } else {
      emptyRemoteTab.value = "terminal";
      emptyRemoteOpen.value = true;
    }
  }

  function reconnectMirror(hostId: string) {
    showTerminalPanel();
    remoteSession.start();
    syncStore.pendingConnectHostId.value = hostId;
  }

  // 左 → 右对齐：切到镜像工程且主机在线时选中该主机的终端标签页。
  function focusMirrorTerminal(directory: string) {
    const mirror = mirrorOf(directory);
    if (!mirror || remoteSession.hostStates.value[mirror.binding.hostId]?.status !== "connected") return;
    remoteSession.selectHost(mirror.binding.hostId);
  }

  // 中栏 CC 会话的「去终端」：打开右栏远程面、切到该会话的主机与终端并聚焦（harnessTermViewDesign §6.3、§6.5）。
  function openCcTerminal(hostId: string, terminalId: string) {
    inspectorTab.value = "remote";
    expandRight();
    remoteSession.start();
    remoteSession.selectTerminal(terminalId, hostId);
    remoteSession.requestFocus(terminalId);
  }

  // CC 草稿态还没有主机：打开右栏远程面添加主机。
  function openRemoteForCc() {
    inspectorTab.value = "remote";
    expandRight();
    remoteSession.start();
    remoteSession.pendingAddHost.value = true;
  }

  // 会话里点开的远端目录、「在远端文件中显示」：右栏展开到「远端文件」，看哪里由 `requestFileReveal` 决定。
  function showRemoteFiles() {
    inspectorTab.value = "remoteFiles";
    expandRight();
    remoteSession.start();
  }

  // 右栏跟随（§6.3）：中栏切到某个远程 TUI 会话时，右栏远程面正开着终端视图就切到该会话的终端；收起、在看文件或检视面时不动。
  watch(
    () => (isRemoteTuiKernel(activeKernel.value) ? ccStore.activeSession.value?.terminalId : undefined),
    terminalId => {
      const session = ccStore.activeSession.value;
      if (!terminalId || !session || !remoteFaceOpen.value || inspectorTab.value !== "remote") return;
      remoteSession.selectTerminal(terminalId, session.hostId);
    },
  );

  function toggleRemoteInspector() {
    if (isGuidePreview.value) return;
    if (remoteFaceOpen.value) {
      inspectorTab.value = lastLocalTab.value;
      return;
    }
    inspectorTab.value = lastRemoteTab.value;
    expandRight();
    remoteSession.start();
  }

  function toggleEmptyRemote() {
    emptyRemoteOpen.value = !emptyRemoteOpen.value;
    if (emptyRemoteOpen.value) remoteSession.start();
  }

  // 首页「连接远程 VPS」：打开远程标签；已有主机时弹出添加主机对话框，还没有主机时先展示本机 ~/.ssh/config 导入列表。
  function openRemoteAdd() {
    emptyRemoteTab.value = "terminal";
    emptyRemoteOpen.value = true;
    remoteSession.pendingAddHost.value = true;
    remoteSession.start();
  }

  // 空态远程侧边栏开着时打开本地工程（如先连上 VPS 再打开工程），切入三栏右栏对应远程页保持衔接。
  watch(hasWorkspace, (opened, prev) => {
    if (opened && !prev && emptyRemoteOpen.value) {
      inspectorTab.value = emptyRemoteTab.value === "files" ? "remoteFiles" : "remote";
      expandRight();
      emptyRemoteOpen.value = false;
    }
  });

  const pendingRemoteFocus = shallowRef<{ hostId?: string; terminalId?: string } | null>(null);

  function applyRemoteFocus(focus: { hostId?: string; terminalId?: string }): boolean {
    const hosts = remoteSession.hosts.value;
    const terminals = remoteSession.terminals.value;
    const terminal = focus.terminalId
      ? terminals.find(item => item.terminalId === focus.terminalId)
      : undefined;
    const resolvedHostId = terminal?.hostId ?? focus.hostId;
    if (terminal) {
      if (!hosts.some(item => item.hostId === terminal.hostId)) return false;
      remoteSession.selectTerminal(terminal.terminalId);
      remoteSession.requestFocus(terminal.terminalId);
      return true;
    }
    if (!focus.terminalId && resolvedHostId && hosts.some(item => item.hostId === resolvedHostId)) {
      if (remoteSession.selectedHostId.value !== resolvedHostId) remoteSession.selectHost(resolvedHostId);
      return true;
    }
    return false;
  }

  watch(
    () => [remoteSession.hosts.value, remoteSession.terminals.value, pendingRemoteFocus.value] as const,
    ([_hosts, _terminals, focus]) => {
      if (!focus) return;
      if (applyRemoteFocus(focus)) {
        pendingRemoteFocus.value = null;
      }
    },
    { immediate: true },
  );

  function focusRemoteTarget(target: HarnessPulseTarget) {
    if (target.approvalId && !target.terminalId && !target.hostId) {
      remoteSession.start();
      return;
    }
    showTerminalPanel();
    const focus = { hostId: target.hostId, terminalId: target.terminalId };
    pendingRemoteFocus.value = focus;
    remoteSession.start();
    void remoteSession.refresh().then(() => {
      if (pendingRemoteFocus.value !== focus) return;
      applyRemoteFocus(focus);
      pendingRemoteFocus.value = null;
    });
  }

  onMounted(() => {
    if (isGuidePreview.value) return;
    void Promise.all([remoteSession.refresh(), syncStore.load(), ccStore.load()]).then(() => {
      // 已有连接、终端或同步绑定时常驻事件流，使顶栏连接数与同步状态实时更新；否则等用户打开远程标签再连。
      if (disposed) return;
      if (remoteSession.connectedCount.value || remoteSession.terminals.value.length || syncStore.list.value.length || ccStore.sessions.value.length) {
        remoteSession.start();
      }
    });
    // 外部来源（对外 MCP 授权）的主人授权卡走远程事件流：有授权时也常驻事件流，否则外部调用会因无人接卡被拒。
    void listToolkitGrants().then(list => {
      if (!disposed && list.length) remoteSession.start();
    }, () => undefined);
  });

  onBeforeUnmount(() => {
    disposed = true;
    pendingRemoteFocus.value = null;
  });

  function disposeRemotePanel() {
    remoteSession.stop();
    ccStore.dispose();
  }

  return {
    remoteSession, ccStore, syncStore, inspectorTab, lastLocalTab, remoteFaceOpen, emptyRemoteOpen, emptyRemoteTab,
    mirrorOf, currentMirror, currentMirrorTitle, mirrorReviewPopoverOpen, mirrorPendingCount, openMirrorReview,
    overallTone, toneOf, toneText, reconnectTarget, reconnectMirror, focusMirrorTerminal, focusRemoteTarget,
    openCcTerminal, openRemoteForCc, showRemoteFiles, toggleRemoteInspector, toggleEmptyRemote, openRemoteAdd, disposeRemotePanel,
  };
}

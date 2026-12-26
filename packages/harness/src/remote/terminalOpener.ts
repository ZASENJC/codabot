import { ref } from "vue";
import type { HarnessRemoteHost, HarnessRemoteLaunch, HarnessRemotePersistence, HarnessRemotePersistencePreference, HarnessRemoteProbe } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { errorCode, errorMessage, killSession, openTerminal, patchHost, probeHost } from "./remoteApi";
import type { RemoteSession } from "./remoteSession";
import { useSyncStore } from "./sync/syncStore";

export type PersistenceDialogState = { host: HarnessRemoteHost; launch: HarnessRemoteLaunch; cwd?: string; probe: HarnessRemoteProbe };

// 新建终端流程：按主机的持久化偏好决定直接打开，或先探针并弹出确认（设计 §4.4）；受管会话列表、接入与结束也在这里。
export function useTerminalOpener(session: RemoteSession) {
  const { toast } = useHost();
  const syncStore = useSyncStore();
  const opening = ref(false);
  const dialog = ref<PersistenceDialogState | null>(null);
  const probe = ref<HarnessRemoteProbe | null>(null);
  // 读取序号：只采用最后一次发起的读取结果，结束或断开会话后的重读不会被更早的结果覆盖。
  let loadSeq = 0;

  // 新建终端的起始目录：侧边栏改看了别的绑定时用它的远端目录，其次当前工程（含其子目录）在这台主机上的同步绑定，
  // 否则用主机默认目录，都没有时由远端落在家目录。
  function startDirectory(host: HarnessRemoteHost) {
    const binding = (syncStore.pinnedFor(host.hostId) ?? syncStore.forProject(syncStore.workspaceDirectory.value).find(item => item.binding.hostId === host.hostId))?.binding;
    return (binding ? binding.remotePath : host.defaultRemoteDir) || undefined;
  }

  async function spawn(host: HarnessRemoteHost, launch: HarnessRemoteLaunch, persistence: HarnessRemotePersistence, cwd?: string, attachSession?: string) {
    const terminal = await openTerminal({
      hostId: host.hostId, launch, persistence, cols: 80, rows: 24,
      cwd: attachSession ? undefined : cwd || startDirectory(host), attachSession,
    });
    session.upsertTerminal(terminal);
    session.selectTerminal(terminal.terminalId);
    session.requestFocus(terminal.terminalId);
    return terminal;
  }

  function warnOpenFailure(error: unknown, fallback: string) {
    const message = errorMessage(error, fallback);
    if (errorCode(error) === "SESSION_LIMIT") toast.warning({ message, duration: 6000, showClose: true });
    else toast.warning(message);
  }

  async function guarded(task: () => Promise<unknown>, fallback: string) {
    if (opening.value) return;
    opening.value = true;
    try {
      await task();
    } catch (error) {
      warnOpenFailure(error, fallback);
    } finally {
      opening.value = false;
    }
  }

  async function showDialog(host: HarnessRemoteHost, launch: HarnessRemoteLaunch, cwd?: string) {
    const result = await probeHost(host.hostId);
    probe.value = result;
    dialog.value = { host, launch, cwd, probe: result };
  }

  async function startNew(host: HarnessRemoteHost, launch: HarnessRemoteLaunch, cwd?: string) {
    const preference = host.persistencePreference;
    if (preference === "plain") { await spawn(host, launch, "plain", cwd); return; }
    if (preference === "tmux") {
      try {
        await spawn(host, launch, "tmux", cwd);
      } catch (error) {
        // 记住了 tmux 但远端已不可用：回到确认弹窗，让用户重新选择。
        if (errorCode(error) !== "TMUX_UNAVAILABLE") throw error;
        await showDialog(host, launch, cwd);
      }
      return;
    }
    await showDialog(host, launch, cwd);
  }

  /** 新建终端；`cwd` 是用户选的工作区，缺省按 `startDirectory`。 */
  function openNew(launch: HarnessRemoteLaunch, cwd?: string) {
    const host = session.selectedHost.value;
    if (host) void guarded(() => startNew(host, launch, cwd), "新建终端失败");
  }

  async function remember(host: HarnessRemoteHost, preference: HarnessRemotePersistencePreference) {
    try {
      await patchHost(host.hostId, { persistencePreference: preference });
      await session.refresh();
    } catch (error) {
      toast.error(errorMessage(error, "保存选择失败"));
    }
  }

  // 弹窗选择：`remember` 为真时把选择写入主机档案。
  function choose(persistence: HarnessRemotePersistence, rememberChoice: boolean) {
    const state = dialog.value;
    dialog.value = null;
    if (!state) return;
    void guarded(async () => {
      if (rememberChoice) await remember(state.host, persistence);
      await spawn(state.host, state.launch, persistence, state.cwd);
    }, "新建终端失败");
  }

  function neverAsk() {
    const state = dialog.value;
    dialog.value = null;
    if (!state) return;
    void guarded(async () => {
      await remember(state.host, "plain");
      await spawn(state.host, state.launch, "plain", state.cwd);
    }, "新建终端失败");
  }

  // 在可见的普通终端里键入用户确认过的命令（linger、安装 tmux）；不静默执行，可输入 sudo 密码。
  function runVisible(command: string) {
    const state = dialog.value;
    dialog.value = null;
    const trimmed = command.trim();
    if (!state || !trimmed) return;
    void guarded(async () => {
      const terminal = await spawn(state.host, "shell", "plain");
      session.pendingCommands.set(terminal.terminalId, trimmed);
    }, "打开终端失败");
  }

  // 自动刷新（连接、切回窗口、关闭标签后）静默失败，避免反复弹错。
  async function loadSessions(silent = false) {
    const hostId = session.selectedHostId.value;
    if (!hostId) return;
    const seq = ++loadSeq;
    try {
      const result = await probeHost(hostId);
      if (seq === loadSeq && session.selectedHostId.value === hostId) probe.value = result;
    } catch (error) {
      if (!silent) toast.error(errorMessage(error, "读取受管会话失败"));
    }
  }

  // 结束一个后台会话：先从列表移除，再重新读取确认。
  async function kill(name: string) {
    const hostId = session.selectedHostId.value;
    if (!hostId) return;
    try {
      await killSession(hostId, name);
      if (probe.value?.hostId === hostId) probe.value = { ...probe.value, sessions: probe.value.sessions.filter(item => item.name !== name) };
    } catch (error) {
      toast.error(errorMessage(error, "结束会话失败"));
    }
    await loadSessions(true);
  }

  function attach(name: string, terminalId?: string) {
    const host = session.selectedHost.value;
    if (terminalId && session.terminals.value.some(item => item.terminalId === terminalId)) {
      session.selectTerminal(terminalId);
      session.requestFocus(terminalId);
      return;
    }
    // 接入后重读一次：会话已不存在时列表随之更新。
    if (host) void guarded(() => spawn(host, "shell", "tmux", undefined, name), "接入会话失败").then(() => loadSessions(true));
  }

  return { opening, dialog, probe, startDirectory, openNew, choose, neverAsk, runVisible, loadSessions, attach, kill };
}

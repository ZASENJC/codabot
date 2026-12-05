import { ref } from "vue";
import type { HarnessRemoteHost, HarnessRemoteLaunch, HarnessRemotePersistence, HarnessRemotePersistencePreference, HarnessRemoteProbe } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { errorCode, errorMessage, openTerminal, patchHost, probeHost } from "./remoteApi";
import type { RemoteSession } from "./remoteSession";

export type PersistenceDialogState = { host: HarnessRemoteHost; launch: HarnessRemoteLaunch; probe: HarnessRemoteProbe };

// 新建终端流程：按主机的持久化偏好决定直接打开，或先探针并弹出确认（设计 §4.4）；受管会话列表与接入也在这里。
export function useTerminalOpener(session: RemoteSession) {
  const { toast } = useHost();
  const opening = ref(false);
  const dialog = ref<PersistenceDialogState | null>(null);
  const probe = ref<HarnessRemoteProbe | null>(null);
  const probing = ref(false);

  async function spawn(host: HarnessRemoteHost, launch: HarnessRemoteLaunch, persistence: HarnessRemotePersistence, attachSession?: string) {
    const terminal = await openTerminal({
      hostId: host.hostId, launch, persistence, cols: 80, rows: 24,
      cwd: attachSession ? undefined : host.defaultRemoteDir || undefined, attachSession,
    });
    session.upsertTerminal(terminal);
    session.activeTerminalId.value = terminal.terminalId;
    return terminal;
  }

  async function guarded(task: () => Promise<unknown>, fallback: string) {
    if (opening.value) return;
    opening.value = true;
    try {
      await task();
    } catch (error) {
      toast.error(errorMessage(error, fallback));
    } finally {
      opening.value = false;
    }
  }

  async function showDialog(host: HarnessRemoteHost, launch: HarnessRemoteLaunch) {
    const result = await probeHost(host.hostId);
    probe.value = result;
    dialog.value = { host, launch, probe: result };
  }

  async function startNew(host: HarnessRemoteHost, launch: HarnessRemoteLaunch) {
    const preference = host.persistencePreference;
    if (preference === "plain") { await spawn(host, launch, "plain"); return; }
    if (preference === "tmux") {
      try {
        await spawn(host, launch, "tmux");
      } catch (error) {
        // 记住了 tmux 但远端已不可用：回到确认弹窗，让用户重新选择。
        if (errorCode(error) !== "TMUX_UNAVAILABLE") throw error;
        await showDialog(host, launch);
      }
      return;
    }
    await showDialog(host, launch);
  }

  function openNew(launch: HarnessRemoteLaunch) {
    const host = session.selectedHost.value;
    if (host) void guarded(() => startNew(host, launch), "新建终端失败");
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
      await spawn(state.host, state.launch, persistence);
    }, "新建终端失败");
  }

  function neverAsk() {
    const state = dialog.value;
    dialog.value = null;
    if (!state) return;
    void guarded(async () => {
      await remember(state.host, "plain");
      await spawn(state.host, state.launch, "plain");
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

  async function loadSessions() {
    const host = session.selectedHost.value;
    if (!host || probing.value) return;
    probing.value = true;
    try {
      probe.value = await probeHost(host.hostId);
    } catch (error) {
      toast.error(errorMessage(error, "读取受管会话失败"));
    } finally {
      probing.value = false;
    }
  }

  function attach(name: string, terminalId?: string) {
    const host = session.selectedHost.value;
    if (terminalId && session.terminals.value.some(item => item.terminalId === terminalId)) {
      session.activeTerminalId.value = terminalId;
      return;
    }
    if (host) void guarded(() => spawn(host, "shell", "tmux", name), "接入会话失败");
  }

  return { opening, dialog, probe, probing, openNew, choose, neverAsk, runVisible, loadSessions, attach };
}

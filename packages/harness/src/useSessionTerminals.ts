import { onBeforeUnmount } from "vue";
import { useHost } from "./host";
import { parseTuiFileKey, sessionAdapter, tuiFileKey, type CcStore } from "./cc/ccSession";
import type { RemoteSession } from "./remote/remoteSession";
import type { NavigationResult } from "./useProjectNavigation";
import { closeTerminal, errorMessage as remoteErrorMessage } from "./remote/remoteApi";

interface TerminalActions {
  ccStore: CcStore;
  remoteSession: RemoteSession;
  selectProjectSession: (directory: string, file: string) => Promise<NavigationResult>;
  isCurrent: (directory: string, file: string) => boolean;
  openCcTerminal: (hostId: string, terminalId: string) => void;
}

export function useSessionTerminals(actions: TerminalActions) {
  const { ccStore, remoteSession, selectProjectSession, isCurrent, openCcTerminal } = actions;
  const { toast, confirmDialog } = useHost();
  let disposed = false;
  onBeforeUnmount(() => { disposed = true; });

  // 左栏「打开终端」（`TV-D19`）：先在中栏选中这个会话；终端开着就切过去，已结束或远端历史会话在原目录续接后打开新终端。
  async function onOpenSessionTerminal(directory: string, file: string) {
    const tui = parseTuiFileKey(file);
    if (!tui) return;
    const session = ccStore.sessionById(tui.sessionId);
    if (!session) return;
    if (!ccStore.isOpen(session) && remoteSession.hostStates.value[session.hostId]?.status !== "connected") {
      const alias = remoteSession.hosts.value.find(item => item.hostId === session.hostId)?.alias;
      toast.warning(`${alias || "主机"} 未连接，连上后才能打开终端`);
      return;
    }
    if (await selectProjectSession(directory, file) !== "done" || disposed || !isCurrent(directory, file)) return;
    const target = await ccStore.openInTerminal(tui.sessionId);
    // 续接可能用远端的真实会话 ID 替换原记录。
    if (target && !disposed && isCurrent(directory, tuiFileKey(tui.adapter, target.sessionId))) {
      openCcTerminal(target.hostId, target.terminalId);
    }
  }

  // 左栏「仅结束终端」：只结束远程 TUI 会话所在的终端（受管 tmux 连同远端会话一起结束，CLI 随之退出），
  // 会话留在左栏、记录由后端在终端结束后补同步进本机缓存，之后可「打开终端」在原目录续接（与 `TV-D18` 空闲自动结束同一效果）。
  async function onCloseSessionTerminal(_directory: string, file: string) {
    const tui = parseTuiFileKey(file);
    const session = tui ? ccStore.sessionById(tui.sessionId) : undefined;
    const terminal = session ? ccStore.terminalOf(session) : undefined;
    if (!session || !terminal || !ccStore.isOpen(session)) {
      toast.warning("这个会话的终端已经结束");
      return;
    }
    const adapter = sessionAdapter(session);
    const cliName = adapter === "codex" ? "Codex" : adapter === "agy" ? "Antigravity" : "Claude Code";
    const working = terminal.agent.state === "working";
    const message = `${working ? `${cliName} 正在工作中，结束会中断当前回合。` : ""}结束后远端终端里的 ${cliName} 会退出，左栏照常保留这个会话，之后可用「打开终端」在原目录续接。`;
    try {
      await confirmDialog.confirm(message, "结束终端", { type: "warning", confirmButtonText: "结束终端" });
    } catch {
      return;
    }
    if (disposed) return;
    try {
      await closeTerminal(terminal.terminalId, "kill");
    } catch (error) {
      toast.error(remoteErrorMessage(error, "结束终端失败"));
    }
    if (!disposed) await remoteSession.refresh();
  }

  return { onOpenSessionTerminal, onCloseSessionTerminal };
}

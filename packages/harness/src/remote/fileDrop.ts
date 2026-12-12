import type { RemoteSession } from "./remoteSession";
import { useHost, type HarnessFileDropEvent } from "../host";
import { uploadLocalPaths } from "./terminalUpload";

// 系统拖放：外壳转发物理像素坐标，换算为 CSS 像素后命中终端视图；按住 Option / Alt 放入则落到终端当前目录（仅 tmux）。
export function useFileDrop(session: RemoteSession) {
  const { remote, toast } = useHost();
  let altDown = false;

  const trackKey = (event: KeyboardEvent) => { altDown = event.altKey; };
  const resetKey = () => { altDown = false; };

  function terminalIdAt(event: HarnessFileDropEvent) {
    const ratio = window.devicePixelRatio || 1;
    const element = document.elementFromPoint(event.x / ratio, event.y / ratio);
    const id = element?.closest<HTMLElement>("[data-terminal-id]")?.dataset.terminalId ?? "";
    const terminal = session.terminals.value.find(item => item.terminalId === id);
    if (!terminal || terminal.status === "ended" || terminal.status === "reconnecting") return undefined;
    if (terminal.hostId !== session.selectedHostId.value || session.hostStates.value[terminal.hostId]?.status !== "connected") return undefined;
    return terminal;
  }

  async function drop(event: HarnessFileDropEvent) {
    const terminal = terminalIdAt(event);
    if (!terminal || !event.paths.length) return;
    const keep = altDown;
    if (keep && terminal.persistence !== "tmux") {
      toast.warning("放进当前目录仅支持持久（tmux）终端，请先使用持久会话");
      return;
    }
    if (terminal.control.kind === "harness" || session.isControlBusy(terminal.terminalId)) {
      const ok = await session.ensureHumanControl(terminal.terminalId);
      if (!ok) return;
    }
    // 收回控制期间终端可能已结束、重连或切换主机，上传前再次核对。
    const current = session.terminals.value.find(item => item.terminalId === terminal.terminalId);
    if (!current || current.status === "ended" || current.status === "reconnecting") return;
    if (current.hostId !== session.selectedHostId.value || session.hostStates.value[current.hostId]?.status !== "connected") return;
    const message = await uploadLocalPaths(current.terminalId, event.paths, keep);
    if (message) toast.error(message);
  }

  function handle(event: HarnessFileDropEvent) {
    if (event.phase === "drop") {
      session.dropTargetId.value = "";
      void drop(event);
    } else if (event.phase === "leave") {
      session.dropTargetId.value = "";
    } else {
      session.dropTargetId.value = terminalIdAt(event)?.terminalId ?? "";
    }
  }

  // 返回取消函数；宿主不支持系统拖放时（如浏览器）不做任何事。
  function start() {
    const stop = remote.onFileDrop?.(handle);
    window.addEventListener("keydown", trackKey, true);
    window.addEventListener("keyup", trackKey, true);
    window.addEventListener("blur", resetKey);
    return () => {
      stop?.();
      window.removeEventListener("keydown", trackKey, true);
      window.removeEventListener("keyup", trackKey, true);
      window.removeEventListener("blur", resetKey);
      session.dropTargetId.value = "";
    };
  }

  return { start };
}

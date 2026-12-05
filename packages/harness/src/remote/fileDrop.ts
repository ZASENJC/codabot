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
    return terminal && terminal.status !== "ended" ? terminal : undefined;
  }

  async function drop(event: HarnessFileDropEvent) {
    const terminal = terminalIdAt(event);
    if (!terminal || !event.paths.length) return;
    const keep = altDown;
    if (keep && terminal.persistence !== "tmux") {
      toast.warning("放进当前目录仅支持持久（tmux）终端，请先使用持久会话");
      return;
    }
    const message = await uploadLocalPaths(terminal.terminalId, event.paths, keep);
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

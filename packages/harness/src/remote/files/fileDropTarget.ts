import { ref, type Ref } from "vue";
import { useHost, type HarnessFileDropEvent } from "../../host";
import { joinRemote } from "./filesFormat";

// 系统拖放到文件栏：命中文件夹行则上传到该文件夹，否则上传到当前目录。外壳转发的是物理像素坐标，换算为 CSS 像素后查找落点。
export function useRemoteFileDrop(root: Ref<HTMLElement | undefined>, currentPath: () => string, onDrop: (dir: string, paths: string[]) => void) {
  const { remote } = useHost();
  /** 悬停中的目标目录（绝对路径）；空串表示不在文件栏上。 */
  const hoverDir = ref("");

  function targetDir(event: HarnessFileDropEvent) {
    const path = currentPath();
    if (!path || !root.value) return "";
    const ratio = window.devicePixelRatio || 1;
    const element = document.elementFromPoint(event.x / ratio, event.y / ratio);
    if (!element || !root.value.contains(element)) return "";
    const folder = element.closest<HTMLElement>("[data-dir-name]")?.dataset.dirName;
    return folder ? joinRemote(path, folder) : path;
  }

  function handle(event: HarnessFileDropEvent) {
    if (event.phase === "leave") {
      hoverDir.value = "";
    } else if (event.phase === "drop") {
      const dir = targetDir(event);
      hoverDir.value = "";
      if (dir && event.paths.length) onDrop(dir, event.paths);
    } else {
      hoverDir.value = targetDir(event);
    }
  }

  // 返回取消函数；宿主不支持系统拖放时（如浏览器）不做任何事。
  function start() {
    const stop = remote.onFileDrop?.(handle);
    return () => {
      stop?.();
      hoverDir.value = "";
    };
  }

  return { hoverDir, start };
}

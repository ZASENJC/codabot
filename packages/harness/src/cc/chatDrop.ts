import { onBeforeUnmount, onMounted, ref, type Ref } from "vue";
import { useHost, type HarnessFileDropEvent } from "../host";

/** 拖进会话的文件放到哪：`directory` 是会话目录里的正式文件，`message` 是这条消息的附件。 */
export type DropZone = "directory" | "message";

/** 两处都能放时，会话区上方这么多归会话目录，其余（输入框所在的下方）归消息。 */
const directoryShare = 0.4;

type Options = {
  /** 现在能放的地方，自上而下；为空时不接收。 */
  zones: () => DropZone[];
  /** 桌面应用里拖入的本机路径。 */
  onPaths: (zone: DropZone, paths: string[]) => void;
  /** 浏览器里拖入的文件：没有本机路径，只能附到消息。 */
  onFiles: (files: File[]) => void;
};

/** 整个会话区接收拖入的文件；`dropping` 是拖动期间能放的地方与指着的那一处。 */
export function useChatDrop(root: Ref<HTMLElement | undefined>, options: Options) {
  const { remote } = useHost();
  const dropping = ref<{ zones: DropZone[]; over: DropZone } | null>(null);

  // 桌面外壳接管系统拖放，页面收不到 HTML5 drop：按转发的物理像素坐标判断落在哪一处
  function onShellDrop(event: HarnessFileDropEvent) {
    const ratio = window.devicePixelRatio || 1;
    const y = event.y / ratio;
    const target = event.phase === "leave" ? null : document.elementFromPoint(event.x / ratio, y);
    const area = target && root.value?.contains(target) ? root.value.getBoundingClientRect() : undefined;
    const zones = area ? options.zones() : [];
    const over = area && y - area.top >= area.height * directoryShare ? zones.at(-1) : zones[0];
    dropping.value = over && event.phase !== "drop" ? { zones, over } : null;
    if (over && event.phase === "drop" && event.paths.length) options.onPaths(over, event.paths);
  }

  let depth = 0;
  const hasFiles = (event: DragEvent) => Boolean(event.dataTransfer?.types.includes("Files")) && options.zones().includes("message");

  function reset() {
    depth = 0;
    dropping.value = null;
  }

  function onDragEnter(event: DragEvent) {
    if (!hasFiles(event)) return;
    depth += 1;
    onDragOver(event);
  }

  function onDragOver(event: DragEvent) {
    if (!hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    dropping.value ??= { zones: ["message"], over: "message" };
    event.dataTransfer!.dropEffect = "copy";
  }

  function onDragLeave(event: DragEvent) {
    if (!depth) return;
    event.stopPropagation();
    if (--depth === 0) reset();
  }

  function onDrop(event: DragEvent) {
    const files = hasFiles(event) ? [...event.dataTransfer!.files] : [];
    reset();
    if (!files.length) return;
    event.preventDefault();
    event.stopPropagation();
    options.onFiles(files);
  }

  let stop: (() => void) | undefined;
  onMounted(() => { stop = remote.onFileDrop?.(onShellDrop); });
  onBeforeUnmount(() => stop?.());

  return { dropping, onDragEnter, onDragOver, onDragLeave, onDrop };
}

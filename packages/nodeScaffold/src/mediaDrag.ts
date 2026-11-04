// 页面内拖放内存中的媒体文件：只登记最近一次拖动，宿主落到工作台后按普通文件导入。
export const mediaDragType = "application/x-coda-media-file";
const dragsKey = Symbol.for("coda.mediaDrags");

function drags() {
  const host = globalThis as typeof globalThis & { [dragsKey]?: Map<string, File> };
  return host[dragsKey] ??= new Map();
}

export function startMediaDrag(event: DragEvent, file: File) {
  if (!event.dataTransfer) return;
  const token = crypto.randomUUID();
  drags().clear();
  drags().set(token, file);
  event.dataTransfer.effectAllowed = "copy";
  event.dataTransfer.setData(mediaDragType, token);
}

export function readMediaDrag(event: DragEvent) {
  const token = event.dataTransfer?.getData(mediaDragType);
  return token ? drags().get(token) : undefined;
}

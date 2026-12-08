import axios from "axios";
import { ElMessage } from "element-plus";
import type { useVueFlow } from "@vue-flow/core";
import { uploadNodeFile } from "@coda/nodes-scaffold/workspaceFiles";
import { newCard } from "@coda/nodes-scaffold/connection";
import { mediaDragType, readMediaDrag } from "@coda/nodes-scaffold/mediaDrag";
import type { NodeOutput } from "@coda/nodes-scaffold/values";
import { useHost } from "../../../host";

const { useWorkspaceFiles } = useHost();

const fileMimeTypes: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif",
  avif: "image/avif", apng: "image/apng", bmp: "image/bmp", svg: "image/svg+xml", ico: "image/x-icon",
  mp4: "video/mp4", m4v: "video/mp4", webm: "video/webm", mov: "video/quicktime", mkv: "video/x-matroska", avi: "video/x-msvideo",
  flv: "video/x-flv", ts: "video/mp2t", mts: "video/mp2t", m2ts: "video/mp2t", wmv: "video/x-ms-wmv", mpg: "video/mpeg", mpeg: "video/mpeg", "3gp": "video/3gpp", ogv: "video/ogg",
  mp3: "audio/mpeg", wav: "audio/wav", ogg: "audio/ogg", opus: "audio/ogg", flac: "audio/flac", m4a: "audio/mp4", aac: "audio/aac",
  txt: "text/plain", md: "text/markdown", markdown: "text/markdown", csv: "text/csv", log: "text/plain",
  json: "application/json", xml: "application/xml", html: "text/html", css: "text/css", js: "text/javascript", ndjson: "application/x-ndjson",
};

const mediaExtensions: Record<string, string> = {
  "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif", "image/avif": "avif",
  "image/apng": "apng", "image/bmp": "bmp", "image/svg+xml": "svg", "image/x-icon": "ico",
  "audio/mpeg": "mp3", "audio/wav": "wav", "audio/ogg": "ogg", "audio/mp4": "m4a", "audio/aac": "aac", "audio/flac": "flac",
  "video/mp4": "mp4", "video/webm": "webm", "video/quicktime": "mov", "video/x-matroska": "mkv", "video/x-msvideo": "avi",
};

function inferredMediaType(file: File) {
  const type = file.type.split(";")[0]?.trim().toLowerCase() ?? "";
  if (/^(image|audio|video)\//.test(type)) return type;
  const extension = file.name.split(".").pop()?.toLowerCase() ?? "";
  return fileMimeTypes[extension] ?? "";
}

function clipboardMediaName(type: string, index: number) {
  const extension = mediaExtensions[type] ?? (type.split("/")[1]?.replace(/[^a-z0-9]/gi, "") || "bin");
  return "pasted-media-" + Date.now() + "-" + (index + 1) + "." + extension;
}

export function createClipboardMediaFile(blob: Blob, index = 0) {
  const file = blob instanceof File ? blob : undefined;
  const type = (file && inferredMediaType(file)) || (/^(image|audio|video)\//.test(blob.type) ? blob.type : "application/octet-stream");
  return new File([blob], clipboardMediaName(type, index), { type });
}

export function getClipboardMediaFiles(event: ClipboardEvent) {
  const transfer = event.clipboardData;
  if (!transfer) return [];
  const files: File[] = [];
  for (const item of transfer.items) {
    if (item.kind !== "file") continue;
    const file = item.getAsFile();
    if (file && inferredMediaType(file)) files.push(file);
  }
  if (!files.length) files.push(...Array.from(transfer.files).filter(file => !!inferredMediaType(file)));
  return files.map((file, index) => createClipboardMediaFile(file, index));
}

// 从「库」拖到画布：只带工程内路径，新节点直接引用同一份文件，不复制。
const libraryDragType = "application/x-coda-library";
type LibraryDragItem = { path: string; name: string; mimeType: string };

export function startLibraryDrag(event: DragEvent, directory: string, items: LibraryDragItem[]) {
  if (!event.dataTransfer || !items.length) return;
  event.dataTransfer.effectAllowed = "copy";
  event.dataTransfer.setData(libraryDragType, JSON.stringify({ directory, items }));
}

function readLibraryDrag(event: DragEvent) {
  const raw = event.dataTransfer?.getData(libraryDragType);
  if (!raw) return;
  try {
    const value = JSON.parse(raw) as { directory?: unknown; items?: unknown };
    if (typeof value.directory !== "string" || !Array.isArray(value.items)) return;
    const items = value.items.filter((item): item is LibraryDragItem => !!item && typeof item === "object"
      && typeof item.path === "string" && typeof item.name === "string" && typeof item.mimeType === "string"
      && /^assets\/[^/]+\/[^/]+$/.test(item.path) && !item.path.split("/").includes(".."));
    return { directory: value.directory, items };
  } catch {
    return;
  }
}

// 导入画布的文件记进库后通知「库」面板刷新。
const importListeners = new Set<(directory: string) => void>();
export function onLibraryImported(listener: (directory: string) => void) {
  importListeners.add(listener);
  return () => importListeners.delete(listener);
}

async function recordImports(directory: string, items: { path: string; originalName: string }[]) {
  if (!items.length) return;
  // 原始文件名只用于库里显示，记录失败不影响已导入的节点。
  await useWorkspaceFiles(directory).recordLibraryImports(items).catch(() => undefined);
  for (const listener of importListeners) listener(directory);
}

export function isCanvasFileDrag(event: DragEvent) {
  return event.dataTransfer?.types.some(type => type === mediaDragType || type === libraryDragType || type === "Files") ?? false;
}

type CanvasFileContext = {
  directory: string;
  availableNodes: { type: string }[];
  signal: AbortSignal;
  flow: Pick<ReturnType<typeof useVueFlow>, "addNodes" | "screenToFlowCoordinate">;
};

export async function dropCanvasFiles(event: DragEvent, context: CanvasFileContext) {
  const transfer = event.dataTransfer;
  if (!transfer) return;
  const library = readLibraryDrag(event);
  if (library) return placeLibraryFiles(library, event, context);
  const dragged = readMediaDrag(event);
  const droppedFiles = dragged ? [dragged] : Array.from(transfer.files);
  const { signal, flow } = context;
  const position = flow.screenToFlowCoordinate({ x: event.clientX, y: event.clientY });
  try {
    signal.throwIfAborted();
    await importCanvasFiles(droppedFiles, position, context);
  } catch (error) {
    if (!signal.aborted) showError(error);
  }
}

type CanvasFileKind = "image" | "audio" | "video" | "text";
type CanvasFileContent = { path: string; mimeType: string } | { textSnapshot: string };

// 按 MIME（缺失或泛型时按扩展名）判断节点类型，并确认对应基础节点已启用。
function resolveCanvasFile(name: string, type: string, availableNodes: { type: string }[]) {
  const fileType = type.split(";")[0]!.trim().toLowerCase();
  const extension = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  const mimeType = !fileType || fileType === "application/octet-stream" ? fileMimeTypes[extension] ?? fileType : fileType;
  const kind: CanvasFileKind | undefined = mimeType.startsWith("image/") ? "image" : mimeType.startsWith("audio/") ? "audio" : mimeType.startsWith("video/") ? "video"
    : mimeType.startsWith("text/") || /^application\/(json|xml|javascript|x-ndjson)$/.test(mimeType) ? "text" : undefined;
  if (!kind) throw new Error(extension ? `${name}：该文件类型暂不支持导入工作台` : `${name}：暂不支持导入文件夹或没有扩展名的文件`);
  const nodeType = `remote-${kind}Node`;
  if (!availableNodes.some(node => node.type === nodeType)) throw new Error(`${name}：请先安装并启用对应的基础节点`);
  return { kind, nodeType, mimeType, extension };
}

function addFileNode(flow: CanvasFileContext["flow"], node: { id: string; type: string; kind: CanvasFileKind; name: string }, position: { x: number; y: number }, index: number, content: CanvasFileContent) {
  const output: NodeOutput | undefined = "path" in content
    ? { dataType: node.kind === "image" ? "IMAGE" : node.kind === "audio" ? "AUDIO" : "VIDEO", value: { url: content.path, mimeType: content.mimeType } }
    : undefined;
  flow.addNodes(newCard({ id: node.id, type: node.type, position: { x: position.x + index * 32, y: position.y + index * 32 },
    data: "textSnapshot" in content ? { label: node.name, textSnapshot: content.textSnapshot } : { label: node.name, outputs: { [node.kind]: output } } }));
}

// 库里的文件已在工程内：新节点直接引用原路径，库与画布始终是同一份文件。
function placeLibraryFiles(library: { directory: string; items: LibraryDragItem[] }, event: DragEvent, context: CanvasFileContext) {
  const { signal, flow, availableNodes } = context;
  if (library.directory !== context.directory) return showError(new Error("只能拖入当前工程库里的文件"));
  const position = flow.screenToFlowCoordinate({ x: event.clientX, y: event.clientY });
  for (const [index, item] of library.items.entries()) {
    if (signal.aborted) break;
    try {
      const fileName = item.path.split("/").pop()!;
      const { kind, nodeType, mimeType } = resolveCanvasFile(fileName, item.mimeType, availableNodes);
      if (kind === "text") throw new Error(`${item.name}：库里只有图片、视频与音频`);
      addFileNode(flow, { id: crypto.randomUUID(), type: nodeType, kind, name: item.name }, position, index, { path: item.path, mimeType });
    } catch (error) {
      showError(error);
    }
  }
}

// 粘贴时生成的临时名（pasted-media-时间-序号）不算原始文件名。
const pastedName = /^pasted-media-\d+-\d+\.[a-z0-9]+$/i;

export async function importCanvasFiles(droppedFiles: File[], position: { x: number; y: number }, context: CanvasFileContext) {
  const { signal, flow, availableNodes } = context;
  const files = useWorkspaceFiles(context.directory);
  const imported: { path: string; originalName: string }[] = [];
  for (const [index, file] of droppedFiles.entries()) {
    if (signal.aborted) break;
    const id = crypto.randomUUID();
    let copiedPath: string | undefined;
    try {
      const { kind, nodeType, mimeType } = resolveCanvasFile(file.name, file.type, availableNodes);
      let content: CanvasFileContent;
      if (kind === "text") {
        content = { textSnapshot: await file.text() };
      } else {
        copiedPath = await uploadNodeFile(files, id, file);
        content = { path: copiedPath, mimeType };
      }
      signal.throwIfAborted();
      addFileNode(flow, { id, type: nodeType, kind, name: file.name }, position, index, content);
      if (copiedPath && !pastedName.test(file.name)) imported.push({ path: copiedPath, originalName: file.name });
    } catch (error) {
      if (copiedPath) await files.remove(copiedPath).catch(showError);
      if (!signal.aborted) showError(error);
    }
  }
  await recordImports(context.directory, imported);
}

const maxLocalTextBytes = 20 * 1024 * 1024;

// 系统拖放的本机文件：由本机服务直接复制进 assets/<节点 ID>/，大视频不经页面内存；文本与网页拖入一致，读出内容存进节点后删除临时副本。
export async function importLocalCanvasFiles(paths: string[], position: { x: number; y: number }, context: CanvasFileContext) {
  const { signal, flow, availableNodes } = context;
  const files = useWorkspaceFiles(context.directory);
  const imported: { path: string; originalName: string }[] = [];
  for (const [index, source] of paths.entries()) {
    if (signal.aborted) break;
    const id = crypto.randomUUID();
    const name = source.split(/[\\/]/).filter(Boolean).pop() ?? source;
    const directory = `assets/${id}`;
    let created = false;
    let keep = false;
    try {
      const { kind, nodeType, mimeType, extension } = resolveCanvasFile(name, "", availableNodes);
      await files.mkdir(directory, true);
      created = true;
      const copied = await files.importLocal(source, `${directory}/${crypto.randomUUID()}.${extension}`);
      let content: CanvasFileContent;
      if (kind === "text") {
        if (copied.size > maxLocalTextBytes) throw new Error(`${name}：文本文件超过 20 MB，暂不支持导入工作台`);
        content = { textSnapshot: await files.readText(copied.path) };
      } else {
        content = { path: copied.path, mimeType };
      }
      signal.throwIfAborted();
      addFileNode(flow, { id, type: nodeType, kind, name }, position, index, content);
      keep = kind !== "text";
      if (keep) imported.push({ path: copied.path, originalName: name });
    } catch (error) {
      if (!signal.aborted) showError(error);
    } finally {
      // 目录以新节点 ID 命名、只放本次复制的文件，失败或文本导入后整体删除。
      if (created && !keep) await files.remove(directory, true).catch(showError);
    }
  }
  await recordImports(context.directory, imported);
}

function showError(error: unknown) {
  ElMessage.error(axios.isAxiosError<{ message: string }>(error) ? error.response?.data.message || error.message : error instanceof Error ? error.message : "文件导入失败");
}

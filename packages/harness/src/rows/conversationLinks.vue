<template>
  <teleport to="body">
    <div v-if="tip" class="conversationLinkTip" :style="{ left: `${tip.x}px`, top: `${tip.y}px` }" aria-hidden="true">{{ tip.text }}</div>
  </teleport>
  <dropdownMenu ref="menuRef" virtualTriggering :virtualRef="menuAnchor" :offset="2" menuLabel="文件操作" @command="onMenuCommand">
    <template #dropdown>
      <dropdownItem v-for="item in menuItems" :key="item.command" :command="item.command" :icon="item.icon">{{ item.label }}</dropdownItem>
    </template>
  </dropdownMenu>
  <template v-if="place?.hostId">
    <fileViewer :hostId="place.hostId" :target="viewing" @close="closeViewer" @navigate="viewing = $event" @download="downloadViewed" />
    <workspacePicker ref="pickerRef" hideTrigger />
  </template>
</template>

<script setup lang="ts">
// 中栏会话里的文件与网址，各内核共用：点开正文、工具输出里的路径就能查看，右键可下载、定位、复制。
// 在页面上统一识别，不改消息组件：明确是文件的元素带 `data-link-path`（行号 `data-link-line`），链接带 `data-link-href`，步骤行带
// `data-step-path`；其余按鼠标处的文字识别、核实（`textLinks.ts`、`linkResolver.ts`）。
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Component } from "vue";
import { IconCopy, IconDownload, IconFileText, IconFolderOpen, IconFolderSearch } from "@tabler/icons-vue";
import { relativePath, useFileStat } from "../fileIndex";
import { useHost } from "../host";
import { requestFileReveal } from "../remote/files/fileReveal";
import { statRemoteFiles } from "../remote/files/filesApi";
import { useDirectoryPicker, useFileTransfers } from "../remote/files/fileTransfers";
import fileViewer from "../remote/files/fileViewer.vue";
import { createLinkResolver, urlTarget, type LinkResolver, type LinkTarget, type PathTarget } from "../remote/linkResolver";
import { openRemoteUrl } from "../remote/openRemoteUrl";
import { errorMessage } from "../remote/remoteApi";
import { useRemoteSession } from "../remote/remoteSession";
import { withOpenKey } from "../remote/terminalKeys";
import { loopbackTarget, parseFileHref } from "../remote/terminalUrls";
import { closeTaskDetail } from "./taskDock.vue";
import { paintRanges, rangeWithin, textAt } from "./textLinks";

const props = defineProps<{
  /** 中栏会话区域。 */
  root?: HTMLElement;
  active: boolean;
  /** 会话所在的位置：远程会话带主机，`directories` 为解析相对路径的各个目录（按先后）；本机会话只有工程目录。 */
  place?: { hostId?: string; directories: string[] };
}>();

const emit = defineEmits<{
  /** 在右栏打开工程内的本机文件，路径相对工程目录。 */
  openFile: [path: string, line?: number];
  /** 要在右栏的「远端文件」里看（去哪由 `requestFileReveal` 决定）。 */
  showRemoteFiles: [];
}>();

/** 鼠标或键盘指着的一处。 */
type Spot = {
  element: Element;
  /** 同一段文字、同一个目标相同。 */
  key: string;
  /** 已核实的目标；还没有时用 `resolve` 去核实。 */
  target?: LinkTarget;
  resolve(): Promise<LinkTarget | undefined>;
  /** 悬停时加下划线的文字；本身有样式的按钮没有。 */
  range?: Range;
  /** 明确写着是文件：找不到时要说明。 */
  named?: string;
  /** 落在点击另有用途的控件里：按住 ⌘ / Ctrl 点击才打开。 */
  withKey: boolean;
};

const areaSelector = "[data-harness-quote-root], [data-text-links]";
const markedSelector = "[data-link-path], [data-step-path], [data-link-href], a, input, textarea, select";
const controlSelector = "button, summary, label, [role='button'], [role='tab']";
const linkPaint = "coda-file-link";
const hoverPaint = "coda-file-link-hover";
const checkDelayMs = 60;
const tipDelayMs = 400;
const tipWidth = 220;
const scanGapMs = 500;
/** 屏上的文字查过、不存在的，这段时间内不再查。 */
const scanMissingMs = 60_000;
const codeCharsMax = 300;

const { remote, toast, useWorkspaceFiles, components: { dropdownMenu, dropdownItem, workspacePicker } } = useHost();
const session = useRemoteSession();
const { pickerRef, pickDirectory } = useDirectoryPicker();
const transfers = useFileTransfers(session, "chat", { pickDirectory });

const hostId = computed(() => props.place?.hostId);
const directory = computed(() => (hostId.value ? "" : props.place?.directories[0] ?? ""));
/** 路径按哪里解析：变了，之前认出或正在核实的就不再适用。 */
const placeKey = computed(() => [hostId.value ?? "", ...(props.place?.directories ?? [])].join("\n"));
const statLocal = useFileStat(() => directory.value);

async function statRemote(paths: string[]) {
  const id = hostId.value;
  if (!id || session.hostStates.value[id]?.status !== "connected") throw new Error("远端主机未连接");
  return (await statRemoteFiles(id, paths)).items;
}

const newResolver = () => createLinkResolver(hostId.value
  ? { bases: () => props.place?.directories ?? [], stat: statRemote }
  : { bases: () => [], stat: statLocal });
const resolver = shallowRef<LinkResolver>(newResolver());
// Windows 本机会话的路径用反斜杠：换成 `/` 再识别，长度不变，下标照用。
const plain = (text: string) => (directory.value.includes("\\") ? text.replaceAll("\\", "/") : text);

const viewing = ref<PathTarget | null>(null);
const tip = ref<{ x: number; y: number; text: string } | null>(null);

// ---- 识别 ----

function inside(target: EventTarget | null): target is Element {
  if (!(target instanceof Element)) return false;
  const area = target.closest(areaSelector);
  // 任务详情弹窗挂在页面外层，带 `data-text-links`
  return Boolean(area && (props.root?.contains(area) || area.matches("[data-text-links]")));
}

function pathSpot(element: Element, path: string, line: number | undefined, withKey: boolean): Spot {
  // `file:///C:/…` 取出的路径在盘符前多一条斜杠
  const target = hostId.value ? resolver.value.peek(path, line) : { path: path.replace(/^\/(?=[a-z]:[\\/])/iu, ""), kind: "file" as const, line };
  return { element, key: `${path}:${line ?? ""}`, target, resolve: async () => target ?? resolver.value.resolve(path, line), named: path, withKey };
}

function urlSpot(element: Element, url: string): Spot {
  const target = urlTarget(url);
  return { element, key: url, target, resolve: async () => target, withKey: false };
}

function markedSpot(element: HTMLElement): Spot | undefined {
  const { linkPath, linkLine, stepPath, linkHref } = element.dataset;
  if (linkPath) return pathSpot(element, linkPath, Number(linkLine) || undefined, false);
  if (stepPath) {
    const [, path = stepPath, line] = /^(.+?):(\d+)(?:-\d+)?$/su.exec(stepPath) ?? [];
    return pathSpot(element, path, Number(line) || undefined, true);
  }
  if (linkHref) {
    if (/^https?:/iu.test(linkHref)) return urlSpot(element, linkHref);
    const file = parseFileHref(linkHref);
    return file ? { ...pathSpot(element, file.path, file.line, false), range: rangeWithin(element, 0, Infinity) } : undefined;
  }
  // 其余链接由页面照常打开；远程会话里指向 localhost 的说的是远端那台，要先转发端口
  const url = hostId.value && element instanceof HTMLAnchorElement ? element.href : "";
  return url && loopbackTarget(url) ? urlSpot(element, url) : undefined;
}

function textSpot(element: Element, x: number, y: number): Spot | undefined {
  const spot = textAt(x, y);
  if (!spot) return undefined;
  const text = plain(spot.text);
  const find = () => {
    const found = resolver.value.pick(text).find(item => item.start <= spot.at && spot.at <= item.end);
    if (!found) return undefined;
    const range = spot.rangeOf(found.start, found.end);
    // 光标取的是最近的字，鼠标可能还在行尾的空白处
    const over = [...range.getClientRects()].some(rect => x >= rect.left - 2 && x <= rect.right + 2 && y >= rect.top - 2 && y <= rect.bottom + 2);
    return over ? { target: found.target, range } : undefined;
  };
  const found = find();
  return {
    element,
    key: found ? `${text}\n${found.range.startOffset}` : text,
    ...found,
    resolve: async () => {
      await resolver.value.load(text);
      return find()?.target;
    },
    withKey: Boolean(element.closest(controlSelector)),
  };
}

function spotAt(event: MouseEvent): Spot | undefined {
  const element = event.target;
  if (!props.place || !inside(element)) return undefined;
  const marked = element.closest<HTMLElement>(markedSelector);
  return marked ? markedSpot(marked) : textSpot(element, event.clientX, event.clientY);
}

// ---- 悬停 ----

let pointer: PointerEvent | undefined;
let hoverFrame = 0;
let hovered = "";
let checked = "";
let checkTimer: ReturnType<typeof setTimeout> | undefined;
let tipTimer: ReturnType<typeof setTimeout> | undefined;
let cursorOwner: HTMLElement | undefined;

function leave() {
  clearTimeout(tipTimer);
  tip.value = null;
  if (!hovered) return;
  hovered = "";
  paintRanges(hoverPaint, []);
  cursorOwner?.style.removeProperty("cursor");
  cursorOwner = undefined;
}

function tipText(target: LinkTarget) {
  if (target.kind === "url") return target.local && hostId.value ? "转发端口并打开" : "在浏览器打开";
  if (target.kind === "dir") return "在远端文件中打开";
  if (hostId.value) return "查看";
  return relativePath(directory.value, target.path) ? "打开" : "在文件管理器中定位";
}

function hover() {
  hoverFrame = 0;
  clearTimeout(checkTimer);
  const event = pointer;
  const spot = props.active && event && !event.buttons ? spotAt(event) : undefined;
  // 按钮与步骤行有自己的悬停样式，正文里的文字才需要标出来
  if (!event || !spot || spot.withKey || (spot.named && !spot.range)) return leave();
  const target = spot.target;
  if (!target) {
    leave();
    if (spot.key !== checked) {
      checkTimer = setTimeout(() => {
        checked = spot.key;
        spot.resolve().then(hover, () => {});
      }, checkDelayMs);
    }
    return;
  }
  if (spot.key === hovered && cursorOwner === spot.element) return;
  leave();
  hovered = spot.key;
  if (spot.range) paintRanges(hoverPaint, [spot.range]);
  if (spot.element instanceof HTMLElement) {
    cursorOwner = spot.element;
    cursorOwner.style.setProperty("cursor", "pointer");
  }
  const x = Math.max(4, Math.min(event.clientX, window.innerWidth - tipWidth));
  const y = Math.min(event.clientY + 18, window.innerHeight - 34);
  tipTimer = setTimeout(() => { tip.value = { x, y, text: tipText(target) }; }, tipDelayMs);
}

function onPointerMove(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  pointer = event;
  hoverFrame ||= requestAnimationFrame(hover);
}

function onScroll() {
  leave();
  scheduleScan();
}

// ---- 打开 ----

// 右栏里打开的内容会被任务详情弹窗盖住，先收起弹窗。
function showInRemoteFiles(target: PathTarget) {
  closeTaskDetail();
  requestFileReveal({ hostId: hostId.value!, path: target.path, kind: target.kind });
  emit("showRemoteFiles");
}

// 工程以外的文件右栏打不开，到文件管理器里定位。
function openLocal({ path, line }: PathTarget) {
  const inside = relativePath(directory.value, path);
  if (!inside) return revealLocal(path);
  closeTaskDetail();
  emit("openFile", inside, line);
}

function revealLocal(path: string) {
  const inside = relativePath(directory.value, path);
  (inside ? useWorkspaceFiles(directory.value).reveal(inside) : remote.revealInFileManager(localPath(path)))
    .catch(error => toast.error(errorMessage(error, "无法打开文件管理器")));
}

async function openUrl(url: string) {
  try {
    if (hostId.value) await openRemoteUrl(session, remote.openExternal, hostId.value, url);
    else await remote.openExternal(url);
  } catch (error) {
    toast.error(errorMessage(error, "打开链接失败"));
  }
}

function open(target: LinkTarget) {
  leave();
  if (target.kind === "url") void openUrl(target.url);
  else if (!hostId.value) openLocal(target);
  else if (target.kind === "dir") showInRemoteFiles(target);
  else viewing.value = target;
}

/** 取这一处的目标；明确是文件却打不开时说明原因，正文里的文字认不出来就当普通文字。核实途中换了会话就作罢。 */
async function targetOf(spot: Spot) {
  const place = placeKey.value;
  try {
    const target = spot.target ?? await spot.resolve();
    if (place !== placeKey.value) return undefined;
    if (!target && spot.named) toast.warning(`远端没有找到 ${spot.named}`);
    return target;
  } catch (error) {
    if (spot.named && place === placeKey.value) toast.error(errorMessage(error, "读取远端文件失败"));
    return undefined;
  }
}

const selecting = () => window.getSelection()?.isCollapsed === false;

function take(event: Event) {
  event.preventDefault();
  event.stopPropagation();
}

async function onClick(event: MouseEvent) {
  if (!props.active || event.button !== 0 || event.shiftKey || event.altKey) return;
  const spot = spotAt(event);
  if (!spot || (spot.withKey && !withOpenKey(event))) return;
  // 拖动选中文字后松开也算一次点击；双击只在第一下打开
  if (!spot.withKey && !spot.named && selecting()) return;
  if (spot.target || spot.named) take(event);
  if (event.detail > 1) return;
  const target = await targetOf(spot);
  if (target) open(target);
}

function closeViewer(revealed: boolean) {
  viewing.value = null;
  if (!revealed) return;
  closeTaskDetail();
  emit("showRemoteFiles");
}

async function downloadViewed(path: string) {
  if (hostId.value && await transfers.downloadTo(hostId.value, [path])) viewing.value = null;
}

// ---- 右键菜单 ----

type MenuCommand = "open" | "download" | "reveal" | "copy";

const menuRef = ref<{ handleOpen?: () => void; handleClose?: () => void }>();
const menuAnchor = shallowRef<{ getBoundingClientRect: () => DOMRect } | null>(null);
const menuTarget = shallowRef<PathTarget | null>(null);
const menuItems = computed<Array<{ command: MenuCommand; label: string; icon: Component }>>(() => {
  const copy = { command: "copy" as const, label: "复制路径", icon: IconCopy };
  if (!hostId.value) {
    const reveal = { command: "reveal" as const, label: "在文件管理器中定位", icon: IconFolderSearch };
    return relativePath(directory.value, menuTarget.value?.path ?? "") ? [{ command: "open", label: "打开", icon: IconFileText }, reveal, copy] : [reveal, copy];
  }
  const download = { command: "download" as const, label: "下载到…", icon: IconDownload };
  return menuTarget.value?.kind === "dir"
    ? [{ command: "open", label: "在远端文件中打开", icon: IconFolderOpen }, download, copy]
    : [{ command: "open", label: "查看", icon: IconFileText }, download, { command: "reveal", label: "在远端文件中显示", icon: IconFolderSearch }, copy];
});

async function onContextMenu(event: MouseEvent) {
  const spot = props.active ? spotAt(event) : undefined;
  if (!spot || spot.target?.kind === "url") return;
  if (spot.target || spot.named) take(event);
  const target = await targetOf(spot);
  if (!target || target.kind === "url") return;
  leave();
  // macOS 右键会顺带选中一个词，留着会弹出引用气泡
  window.getSelection()?.removeAllRanges();
  menuRef.value?.handleClose?.();
  menuTarget.value = target;
  menuAnchor.value = { getBoundingClientRect: () => new DOMRect(event.clientX, event.clientY, 0, 0) };
  void nextTick(() => menuRef.value?.handleOpen?.());
}

/** 本机文件的完整路径：核实过的正文路径相对工程目录。 */
function localPath(path: string) {
  if (/^(?:[/~\\]|[a-z]:)/iu.test(path)) return path;
  const windows = directory.value.includes("\\");
  return `${directory.value.replace(/[\\/]+$/u, "")}${windows ? "\\" : "/"}${windows ? path.replaceAll("/", "\\") : path}`;
}

async function onMenuCommand(command: MenuCommand) {
  const target = menuTarget.value;
  if (!target) return;
  if (command === "open") open(target);
  else if (command === "download") void transfers.downloadTo(hostId.value!, [target.path]);
  else if (command === "copy") {
    const path = hostId.value ? target.path : localPath(target.path);
    try {
      await (remote.writeClipboard ? remote.writeClipboard(path) : navigator.clipboard.writeText(path));
      toast.success("已复制路径");
    } catch {
      toast.error("复制失败");
    }
  } else if (hostId.value) showInRemoteFiles(target);
  else revealLocal(target.path);
}

// ---- 屏上的行内代码与文件链接：核实后常驻下划线，不用悬停也看得出能点 ----

let scanTimer: ReturnType<typeof setTimeout> | undefined;
let scannedAt = 0;
let scanSeq = 0;

/** 屏上各条消息里的行内代码与文件链接。 */
function visibleMarks() {
  const view = props.root?.getBoundingClientRect();
  const found: Array<{ element: Element; text: string; file?: { path: string; line?: number } }> = [];
  if (!view || !props.root) return found;
  for (const message of props.root.querySelectorAll("[data-harness-quote-root] [data-quote-message-id]")) {
    const box = message.getBoundingClientRect();
    if (!box.height || box.bottom < view.top) continue;
    if (box.top > view.bottom) break;
    for (const element of message.querySelectorAll<HTMLElement>("code, [data-link-href]")) {
      const text = plain(element.textContent ?? "");
      if (!text || text.length > codeCharsMax || element.closest("pre, a")) continue;
      const href = element.dataset.linkHref;
      const file = href ? parseFileHref(href) ?? undefined : undefined;
      if (!href || file) found.push({ element, text, file });
    }
  }
  return found;
}

async function scan() {
  scanTimer = undefined;
  scannedAt = Date.now();
  const seq = ++scanSeq;
  const marks = props.active && props.place ? visibleMarks() : [];
  if (marks.length) {
    const texts = marks.filter(mark => !mark.file).map(mark => mark.text);
    const paths = marks.flatMap(mark => (mark.file ? [mark.file.path] : []));
    // 主机没连上时查不了，已经核实过的照常显示
    await resolver.value.preload(texts, paths, scanMissingMs).catch(() => {});
    if (seq !== scanSeq) return;
  }
  paintRanges(linkPaint, marks.filter(mark => mark.element.isConnected).flatMap(({ element, text, file }) => {
    if (file) return resolver.value.peek(file.path) ? [rangeWithin(element, 0, Infinity)] : [];
    return resolver.value.pick(text).map(item => rangeWithin(element, item.start, item.end));
  }));
}

function scheduleScan() {
  scanTimer ??= setTimeout(() => void scan(), Math.max(checkDelayMs, scannedAt + scanGapMs - Date.now()));
}

const observer = new MutationObserver(scheduleScan);
watch(() => props.root, root => {
  observer.disconnect();
  if (root) observer.observe(root, { childList: true, subtree: true, characterData: true });
  scheduleScan();
}, { immediate: true });

watch(() => `${hostId.value ?? ""}\n${directory.value}`, () => {
  resolver.value = newResolver();
  checked = "";
  viewing.value = null;
  menuRef.value?.handleClose?.();
});
watch(() => [props.active, placeKey.value, hostId.value && session.hostStates.value[hostId.value]?.status], () => {
  leave();
  checked = "";
  scheduleScan();
});

onMounted(() => {
  document.addEventListener("pointermove", onPointerMove, true);
  document.addEventListener("pointerdown", leave, true);
  document.addEventListener("click", onClick, true);
  document.addEventListener("contextmenu", onContextMenu, true);
  window.addEventListener("scroll", onScroll, true);
});

onBeforeUnmount(() => {
  document.removeEventListener("pointermove", onPointerMove, true);
  document.removeEventListener("pointerdown", leave, true);
  document.removeEventListener("click", onClick, true);
  document.removeEventListener("contextmenu", onContextMenu, true);
  window.removeEventListener("scroll", onScroll, true);
  observer.disconnect();
  cancelAnimationFrame(hoverFrame);
  clearTimeout(checkTimer);
  clearTimeout(scanTimer);
  scanSeq += 1;
  leave();
  paintRanges(linkPaint, []);
});
</script>

<style lang="scss" scoped>
// 与正文链接同一种下划线（设计规范 §11.1）。
:global(::highlight(coda-file-link)) {
  text-decoration: underline 1px color-mix(in srgb, var(--uiTextPrimary) 35%, transparent);
  text-underline-offset: 3px;
}

:global(::highlight(coda-file-link-hover)) {
  text-decoration: underline 1px var(--uiTextPrimary);
  text-underline-offset: 3px;
}

.conversationLinkTip {
  position: fixed;
  z-index: var(--uiZNotification);
  padding: var(--uiSpace6) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiInverseSurface);
  color: var(--uiInverseText);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  white-space: nowrap;
  pointer-events: none;
}
</style>

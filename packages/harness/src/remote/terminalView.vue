<template>
  <div
    ref="rootRef"
    class="remoteTerminal"
    :class="{ dropActive: session.dropTargetId.value === terminal.terminalId, harnessControl: control?.kind === 'harness' && !control.borrowed, harnessBorrow: control?.kind === 'harness' && control.borrowed }"
    :data-terminal-id="terminal.terminalId">
    <div v-if="control?.kind === 'harness'" class="controlBar" role="status">
      <span class="controlText">
        <template v-if="control.borrowed">Harness 正在发送…</template>
        <template v-else>Harness 接管中</template>
        <template v-if="control.goal"> · {{ control.goal }}</template>
      </span>
      <button type="button" class="controlButton" :disabled="gate.busy" @click="reclaimClick">收回</button>
    </div>
    <div v-else-if="terminal.openedBy === 'harness' && !markerDismissed" class="openedBar" role="note">
      <span class="controlText">由 Harness 打开</span>
      <button type="button" class="controlButton" @click="dismissOpenedBar">知道了</button>
    </div>
    <div class="terminalFrame">
      <div
        ref="screenRef"
        class="terminalScreen"
        :class="{ isScrolling: terminalScrolling }"
        :aria-label="`远程终端 ${terminal.title}`"
        @contextmenu="openMenu($event, term?.getSelection() || pressedText)" />
      <terminalFind
        v-if="finding"
        ref="findRef"
        :live="finding"
        :tmux="isTmux()"
        :terminalId="terminal.terminalId"
        @close="closeFind"
        @copy="copyText"
        @menu="openMenu"
        @notice="notice = $event" />
    </div>
    <!-- 挂到 body：侧栏外框的 transform 与 contain 会让 fixed 改按外框定位，菜单被推出侧栏并裁掉 -->
    <Teleport to="body">
      <selectionMenu
        v-if="selectionMenuState"
        :x="selectionMenuState.x"
        :y="selectionMenuState.y"
        :text="selectionMenuState.text"
        :title="terminal.title"
        :hostAlias="hostAlias"
        :canSendCtrlV="!isMac"
        @paste="pasteFromMenu"
        @sendCtrlV="sendCtrlV"
        @close="selectionMenuState = null" />
    </Teleport>
    <div v-if="linkTip" class="linkTip" :style="{ left: `${linkTip.x}px`, top: `${linkTip.y}px` }" aria-hidden="true">{{ linkTip.text }}</div>
    <fileViewer :hostId="terminal.hostId" :target="viewing" @close="closeViewer" @navigate="viewing = $event" />
    <div v-if="terminal.status === 'reconnecting'" class="terminalOverlay" role="status">
      <span class="overlayDot" aria-hidden="true" />{{ hostAway ? "主机已断开，终端仍在服务端运行，重新连接后自动接回" : "连接中断，正在重连…重连前输入已暂停" }}
    </div>
    <div v-if="hints.length || uploadList.length || openRequests.length || copyRequest" class="terminalStrips">
      <div v-if="copyRequest" class="stripItem" data-copy-request>
        <span class="stripText" :title="copyRequest.preview">远端程序请求复制 {{ copyRequest.chars }} 个字符：{{ copyRequest.preview }}</span>
        <button type="button" class="stripButton primary" @click="acceptCopyRequest">复制</button>
        <button type="button" class="stripButton" @click="copyRequest = null">忽略</button>
      </div>
      <div v-for="request in openRequests" :key="request.url" class="stripItem" data-open-request>
        <span class="stripText" :title="request.url">远端程序请求打开 <span dir="ltr">{{ shortUrl(request.url) }}</span></span>
        <button type="button" class="stripButton primary" @click="acceptOpenRequest(request.url)">打开</button>
        <button type="button" class="stripButton" @click="dismissOpenRequest(request.url)">忽略</button>
      </div>
      <div v-for="hint in hints" :key="hint.port" class="stripItem">
        <span class="stripText">检测到 localhost:{{ hint.port }} — 转发到本机并打开</span>
        <button type="button" class="stripButton primary" :disabled="forwarding === hint.port" @click="forwardHint(hint)">转发并打开</button>
        <button type="button" class="stripButton" @click="session.dismissPortHint(terminal.terminalId, hint.port)">忽略</button>
      </div>
      <div v-for="item in uploadList" :key="item.uploadId" class="stripItem" :data-status="item.status">
        <span class="stripText">
          {{ item.name }} ·
          {{ uploadState(item) }}
        </span>
        <button v-if="(item.status === 'queued' || item.status === 'running') && !cancelling.has(item.uploadId)" type="button" class="stripButton" @click="cancelUpload(item.uploadId)">取消</button>
        <button v-if="item.status === 'failed'" type="button" class="stripButton" @click="session.dismissUpload(terminal.terminalId, item.uploadId)">关闭</button>
      </div>
    </div>
    <div v-if="notice" class="terminalNotice" role="status">{{ notice }}</div>
    <div v-else-if="terminal.status === 'ended'" class="terminalNotice" role="status">
      终端已结束{{ terminal.exitCode === undefined ? "" : `（退出码 ${terminal.exitCode}）` }}
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import type { HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { createControlGate } from "./controlGate";
import fileViewer from "./files/fileViewer.vue";
import { requestFileReveal } from "./files/fileReveal";
import { cancelRemoteTransfer, statRemoteFiles } from "./files/filesApi";
import { errorMessage, resizeTerminal, terminalHistory } from "./remoteApi";
import { dismissedOpenedBars, useRemoteSession, type PortHint, type TerminalFeedEvent, type UploadItem } from "./remoteSession";
import { cleanPaste, decodeOsc52, isOnScreen } from "./terminalClipboard";
import terminalFind from "./terminalFind.vue";
import { isCopyKey, isFindKey, isMac, isPasteKey, withOpenKey } from "./terminalKeys";
import { installReplyGuards } from "./terminalGuards";
import { installImeText } from "./terminalIme";
import { classifyOrigin, createInputQueue } from "./terminalInput";
import { installTerminalLinks, type LinkTarget, type PathTarget } from "./terminalLinks";
import { dirsOf } from "./terminalTree";
import { loopbackTarget, parseFileUri } from "./terminalUrls";
import { openRemoteUrl, parseOpenRequest, shortUrl } from "./openRemoteUrl";
import selectionMenu from "./sync/selectionMenu.vue";
import { uploadBlobFiles } from "./terminalUpload";
import { fontKeyStep, resetTerminalFont, terminalFontFamily, terminalFontSize, zoomTerminalFont } from "./terminalFont";
import { terminalAppearance } from "./terminalTheme";
import { installWheelBoost } from "./terminalWheel";

const props = defineProps<{ terminal: HarnessRemoteTerminal }>();
const session = useRemoteSession();
/** 主机已断开且没有在自动重连（用户断开或连接失败）。 */
const hostAway = computed(() => ["disconnected", "failed"].includes(session.hostStates.value[props.terminal.hostId]?.status ?? "disconnected"));
const { remote, toast, isAppShortcut } = useHost();

const rootRef = ref<HTMLElement>();
const screenRef = ref<HTMLElement>();
const terminalScrolling = ref(false);
let terminalScrollTimer: ReturnType<typeof setTimeout> | undefined;
const notice = ref("");
const forwarding = ref(0);
const markerDismissed = ref(dismissedOpenedBars.has(props.terminal.terminalId));
const control = computed(() => props.terminal.control);
const hints = computed(() => session.portHints.value[props.terminal.terminalId] ?? []);
const uploadList = computed(() => session.uploads.value[props.terminal.terminalId] ?? []);
const isTmux = () => props.terminal.persistence === "tmux";
const inputBlocked = () => props.terminal.status === "ended" || props.terminal.status === "reconnecting";
const resizeDebounceMs = 120;
// 右键菜单：选中文字时可发到 Harness 对话、复制；任何时候都能粘贴。
const selectionMenuState = ref<{ x: number; y: number; text: string } | null>(null);
const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === props.terminal.hostId)?.alias ?? "远端主机");
const menuWidth = 170;
const menuItemHeight = 42;

// 输出里的链接（网址与文件路径）：悬停提示与点开后的查看框。
const viewing = ref<PathTarget | null>(null);
const linkTip = ref<{ x: number; y: number; text: string } | null>(null);
const navUa = `${navigator.platform} ${navigator.userAgent}`;
const isLinux = !isMac && !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";
const openKey = isMac ? "⌘" : "Ctrl";
const tipWidth = 220;
// 停留一会儿才出提示，鼠标扫过整屏输出时不闪。
const tipDelayMs = 300;
let tipTimer: ReturnType<typeof setTimeout> | undefined;

let term: Terminal | undefined;
let fit: FitAddon | undefined;
let terminalLinks: { dispose(): void } | undefined;
let imeText: ReturnType<typeof installImeText> | undefined;
let detach: (() => void) | undefined;
let stopControlGate: (() => void) | undefined;
let observer: ResizeObserver | undefined;
let themeObserver: MutationObserver | undefined;
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
let lastSeq = 0;
let awaitingSnapshot = true;
let reportedSize = { cols: props.terminal.cols, rows: props.terminal.rows };
let pasting = false;
// 快照写入前需先取历史：期间到达的事件排队，写完后按序处理。
let applying = false;
const queuedEvents: TerminalFeedEvent[] = [];
let disposed = false;
const input = createInputQueue(props.terminal.terminalId, message => { notice.value = message; });
// 收回闸门挡在输入队列之前：Harness 控制期间首次击键 / 粘贴单独发给后端判定收回，其后的输入经队列照常送达。
const gate = createControlGate({
  isHarness: () => props.terminal.control.kind === "harness",
  reclaim: () => session.reclaimTerminal(props.terminal.terminalId),
  send: (origin, encoding, data) => input.push(origin, encoding, data),
  sendAlone: (origin, encoding, data) => input.pushAlone(origin, encoding, data),
  onReclaimError: message => { notice.value = message; },
});
// 备用屏里滚轮会被 xterm 转成方向键：这类输入按鼠标处理，不触发收回。
const wheelWindowMs = 120;
let lastWheelAt = 0;
const wheelKeys = new Set(["\x1b[A", "\x1b[B", "\x1bOA", "\x1bOB", "\x1b[5~", "\x1b[6~"]);

// 右键按下时选中的文字：查找开着时右键会让焦点回到终端、命中处随之取消选中，菜单仍要能复制它。
let pressedText = "";

function openMenu(event: MouseEvent, text: string) {
  event.preventDefault();
  pressedText = "";
  // xterm 右键时把选中文字放进隐藏输入框，留着会让随后输入法上屏的字被截掉。
  if (term?.textarea) term.textarea.value = "";
  const items = (text.trim() ? 2 : 0) + (isMac ? 1 : 2);
  selectionMenuState.value = {
    x: Math.min(event.clientX, window.innerWidth - menuWidth),
    y: Math.min(event.clientY, window.innerHeight - items * menuItemHeight),
    text,
  };
}

// 点菜单时 WebView 不会给粘贴事件，文字经宿主剪贴板读取；Linux 桌面宿主另支持原生图片剪贴板，没有文字时一并读取图片粘贴。
async function pasteFromMenu() {
  closeSelectionMenu();
  closeFind();
  if (isLinuxWindow) {
    if (!inputBlocked()) await pasteClipboard(true);
    return;
  }
  const key = isMac ? "⌘V" : "Ctrl+V";
  let text: string;
  try {
    text = await (remote.readClipboard ? remote.readClipboard() : navigator.clipboard.readText());
  } catch {
    toast.error(`读取剪贴板失败，请按 ${key} 粘贴`);
    return;
  }
  if (!text) {
    toast.info(`剪贴板里没有文字，图片请按 ${key} 粘贴`);
    return;
  }
  if (!disposed) pasteText(text);
}

function pasteText(text: string) {
  const clean = cleanPaste(text);
  // 没有可粘贴的内容时不向远端发出一对空的粘贴标记。
  if (!clean) {
    toast.info("剪贴板里没有可粘贴的文字或图片");
    return;
  }
  pasting = true;
  if (!isLinux) {
    term?.paste(clean);
    pasting = false;
    return;
  }
  try {
    term?.paste(clean);
  } finally {
    pasting = false;
  }
}

function sendCtrlV() {
  closeSelectionMenu();
  closeFind();
  routeInput("\x16", "utf8");
}

// 查找条：打开时持有所在终端，关闭后焦点还给终端。
const finding = shallowRef<Terminal | null>(null);
const findRef = ref<InstanceType<typeof terminalFind>>();

function closeFind() {
  finding.value = null;
  term?.focus();
}

function handleFindKey(event: KeyboardEvent) {
  if (!isFindKey(event)) return false;
  if (event.type !== "keydown") return true;
  event.preventDefault();
  if (finding.value) findRef.value?.focus();
  else finding.value = term ?? null;
  return true;
}

function closeSelectionMenu() {
  selectionMenuState.value = null;
}

// 右键菜单开着时焦点仍在终端：Esc 只关菜单，不发往远端；按其他键先收起菜单再照常处理。
function onMenuKey(event: KeyboardEvent) {
  if (event.key !== "Escape") {
    if (!(event.target instanceof Element && event.target.closest(".selectionMenu"))) closeSelectionMenu();
    return;
  }
  event.preventDefault();
  event.stopImmediatePropagation();
  closeSelectionMenu();
}
watch(selectionMenuState, (open, before) => {
  if (Boolean(open) === Boolean(before)) return;
  if (open) window.addEventListener("keydown", onMenuKey, true);
  else window.removeEventListener("keydown", onMenuKey, true);
}, { flush: "sync" });

function dismissOpenedBar() {
  dismissedOpenedBars.add(props.terminal.terminalId);
  markerDismissed.value = true;
}

function reclaimClick() {
  void gate.reclaimNow();
  term?.focus();
}

function routeInput(data: string, encoding: "utf8" | "binary") {
  if (inputBlocked()) return;
  const wheeled = !pasting && Date.now() - lastWheelAt < wheelWindowMs && wheelKeys.has(data);
  gate.feed(wheeled ? "mouse" : classifyOrigin(data, pasting), encoding, data);
}

// Ctrl / ⌘ + `=` / `-` / `0` 调整字号（全局，所有终端一起变），按键不送到远端。
function handleFontKey(event: KeyboardEvent) {
  const step = fontKeyStep(event);
  if (!step) return false;
  if (event.type !== "keydown") return true;
  event.preventDefault();
  if (step === "reset") resetTerminalFont();
  else zoomTerminalFont(step === "in" ? 1 : -1);
  return true;
}

// 复制键一律不进终端输入，也就不会触发收回；没有选中内容时，只有 Ctrl+C 照常作为中断发给远端。Ctrl+C 复制后清掉选区，再按一次即中断。
function handleCopyKey(event: KeyboardEvent) {
  if (!isCopyKey(event, Boolean(term?.hasSelection()))) return false;
  if (event.type !== "keydown") return true;
  event.preventDefault();
  const text = term?.getSelection() ?? "";
  if (!text) return true;
  if (!isMac && !event.shiftKey && event.key.toLowerCase() === "c") term?.clearSelection();
  void copyText(text);
  return true;
}

// 粘贴键：Linux 终端标准粘贴 Ctrl+Shift+V 与 Shift+Insert（macOS 的 ⌘V 与 Windows WebView2 继续走原生 paste 事件，保留原图/文本零弹窗体验）。
// 优先调用宿主原生剪贴板接口，避开 WebKitGTK 拒绝对 navigator.clipboard.readText() 的授权。
function pasteKey(event: KeyboardEvent) {
  if (!isLinuxWindow) return false;
  const key = event.key.toLowerCase();
  if (event.altKey || event.metaKey || !event.shiftKey) return false;
  if (key === "v") return event.ctrlKey;
  return key === "insert" && !event.ctrlKey;
}

function handlePasteKey(event: KeyboardEvent) {
  if (!pasteKey(event)) return false;
  if (event.type !== "keydown") return true;
  event.preventDefault();
  if (!event.repeat && !inputBlocked()) void pasteClipboard();
  return true;
}

// 宿主的原生剪贴板优先：远端写入到达时已不在按键、点击的当下，WebView 自己的剪贴板接口可能拒绝。
async function copyText(text: string) {
  try {
    await (remote.writeClipboard ? remote.writeClipboard(text) : navigator.clipboard.writeText(text));
  } catch {
    toast.error("复制失败");
  }
}

async function readBrowserClipboardImages(): Promise<File[]> {
  if (!navigator.clipboard?.read) return [];
  try {
    const files: File[] = [];
    for (const item of await navigator.clipboard.read()) {
      for (const type of item.types.filter(t => t.startsWith("image/"))) {
        const extension = type.split("/")[1]?.replace(/[^a-z0-9]/gi, "") || "png";
        files.push(new File([await item.getType(type)], `pasted-image-${files.length + 1}.${extension}`, { type }));
      }
    }
    return files;
  } catch {
    return [];
  }
}

async function readClipboardImages(): Promise<File[]> {
  let images: File[] = [];
  if (remote.readClipboardFiles) {
    try {
      images = (await remote.readClipboardFiles()).filter(file => file.type.startsWith("image/"));
    } catch {
      // 剪贴板里是普通路径文本或无文件读取权限时回退到浏览器接口
    }
  }
  if (!images.length) images = await readBrowserClipboardImages();
  return images;
}

// 与原生 paste 事件对齐：表格等同时带文字与截图时有文字优先粘贴文字，文字为空时再读取图片剪贴板上传。
async function pasteClipboard(fromMenu = false) {
  let text = "";
  let readFailed = false;
  try {
    text = await (remote.readClipboard ? remote.readClipboard() : navigator.clipboard.readText());
  } catch {
    readFailed = true;
  }
  if (disposed || inputBlocked()) return;
  if (text) {
    pasteText(text);
    return;
  }
  const images = await readClipboardImages();
  if (disposed || inputBlocked()) return;
  if (images.length) {
    await pasteImages(images);
    return;
  }
  if (readFailed) {
    toast.error(fromMenu ? "读取剪贴板失败，请按 Ctrl+Shift+V 粘贴" : "读取剪贴板失败");
    return;
  }
  toast.info("剪贴板里没有可粘贴的文字或图片");
}

async function pasteLinuxFallbackImages() {
  const images = await readClipboardImages();
  if (disposed || inputBlocked()) return;
  if (images.length) {
    await pasteImages(images);
    return;
  }
  toast.info("剪贴板里没有可粘贴的文字或图片");
}

// 远端程序自己的选中（Claude Code 全屏界面等接管鼠标时不带修饰键拖动、双击选词）：程序在松开鼠标时经 OSC 52 写剪贴板。
// 只有用户刚在这个终端里拖动或双击过（松开后 2 秒内，一次手势只放行一次）才处理：内容是当前屏幕上的文字就直接写入本机剪贴板，
// 屏幕上找不到就列在提示条里等用户点「复制」；其余写入一律丢弃（设计 §4.5）。
const copyGestureMs = 2000;
const dragPx = 3;
const copyPreviewChars = 40;
let press: { x: number; y: number; multi: boolean } | null = null;
let copyGestureAt = 0;
const copyRequest = ref<{ text: string; chars: number; preview: string } | null>(null);

// 按住 Shift（macOS 为 Option）时由 xterm 自己选中，远端程序收不到这次拖动。
function notePress(created: Terminal, event: MouseEvent) {
  const forced = isMac ? event.altKey : event.shiftKey;
  press = created.modes.mouseTrackingMode === "none" || forced ? null : { x: event.clientX, y: event.clientY, multi: event.detail >= 2 };
}

function onPointerRelease(event: MouseEvent) {
  if (event.button !== 0 || !press) return;
  const moved = Math.hypot(event.clientX - press.x, event.clientY - press.y) >= dragPx;
  if (moved || press.multi) copyGestureAt = Date.now();
  press = null;
}

function screenRows(created: Terminal) {
  const buffer = created.buffer.active;
  return Array.from({ length: created.rows }, (_, row) => buffer.getLine(buffer.baseY + row)?.translateToString(true) ?? "");
}

function onClipboardWrite(created: Terminal, data: string) {
  if (Date.now() - copyGestureAt >= copyGestureMs) return;
  const text = decodeOsc52(data);
  if (!text) return;
  copyGestureAt = 0;
  if (isOnScreen(text, screenRows(created))) {
    void copyText(text);
    return;
  }
  const flat = text.trim().replace(/\s+/gu, " ");
  const preview = flat.length > copyPreviewChars ? `${flat.slice(0, copyPreviewChars)}…` : flat;
  copyRequest.value = { text, chars: [...text].length, preview };
}

function acceptCopyRequest() {
  const request = copyRequest.value;
  copyRequest.value = null;
  if (request) void copyText(request.text);
  term?.focus();
}

function decode(base64: string) {
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let index = 0; index < text.length; index += 1) bytes[index] = text.charCodeAt(index);
  return bytes;
}

let lastThemeKey = "";

function applyTheme() {
  if (!term || !screenRef.value) return;
  const { theme, minimumContrastRatio } = terminalAppearance(screenRef.value);
  const key = `${theme.background}|${theme.foreground}|${theme.cursor}|${theme.selectionBackground}|${minimumContrastRatio}`;
  if (key === lastThemeKey) return;
  lastThemeKey = key;
  term.options.theme = theme;
  term.options.minimumContrastRatio = minimumContrastRatio;
  findRef.value?.syncTheme();
}

// 输出缺口（丢包或背压）时放弃增量，等服务端重发快照。
function requestResync() {
  if (awaitingSnapshot) return;
  awaitingSnapshot = true;
  session.resubscribe(props.terminal.terminalId);
}

function onFeed(event: TerminalFeedEvent) {
  if (!term) return;
  if (applying) { queuedEvents.push(event); return; }
  if (event.type === "term.snapshot") { void applySnapshot(event); return; }
  applyOutput(event);
}

function applyOutput(event: Extract<TerminalFeedEvent, { type: "term.output" }>) {
  if (!term || awaitingSnapshot) return;
  const bytes = decode(event.data);
  const start = event.seq - bytes.length;
  if (event.seq <= lastSeq) return;
  if (start > lastSeq) { requestResync(); return; }
  term.write(start < lastSeq ? bytes.subarray(lastSeq - start) : bytes);
  lastSeq = event.seq;
}

// tmux 终端的历史每个终端只拉取一次（缓存在会话里，重连后失效）；失败时不阻塞快照。
async function loadHistory() {
  if (!isTmux()) return undefined;
  const cached = session.histories.get(props.terminal.terminalId);
  if (cached) return cached;
  try {
    const result = await terminalHistory(props.terminal.terminalId);
    const bytes = result.lines > 0 ? decode(result.data) : new Uint8Array();
    session.histories.set(props.terminal.terminalId, bytes);
    return bytes;
  } catch {
    return undefined;
  }
}

// 顺序：重置 → 历史 → 足量换行把历史推入回滚区 → 快照重绘可见屏幕。
async function applySnapshot(event: Extract<TerminalFeedEvent, { type: "term.snapshot" }>) {
  applying = true;
  try {
    const history = await loadHistory();
    if (!term || disposed) return;
    term.reset();
    term.resize(event.cols, event.rows);
    if (history?.length) {
      term.write(history);
      term.write("\r\n".repeat(event.rows));
    }
    term.write(decode(event.data));
    lastSeq = event.seq;
    awaitingSnapshot = false;
    reportedSize = { cols: event.cols, rows: event.rows };
    scheduleResize();
    runPendingCommand();
  } finally {
    applying = false;
    for (const queued of queuedEvents.splice(0)) onFeed(queued);
  }
}

// 用户确认过的命令（如 linger、安装 tmux）在可见终端内键入并回车，用户可在此输入 sudo 密码。
function runPendingCommand() {
  const command = session.pendingCommands.get(props.terminal.terminalId);
  if (!command) return;
  session.pendingCommands.delete(props.terminal.terminalId);
  input.push("key", "utf8", `${command}\r`);
}

function scheduleResize() {
  if (resizeTimer) clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => void syncSize(), resizeDebounceMs);
}

async function syncSize() {
  resizeTimer = undefined;
  if (!term || !fit || disposed || !screenRef.value?.clientWidth) return;
  fit.fit();
  const { cols, rows } = term;
  if (cols === reportedSize.cols && rows === reportedSize.rows) return;
  reportedSize = { cols, rows };
  try {
    await resizeTerminal(props.terminal.terminalId, { cols, rows });
  } catch (error) {
    notice.value = error instanceof Error ? error.message : "调整终端尺寸失败";
  }
}

function openTarget(target: LinkTarget) {
  hideLinkTip();
  if (target.kind === "url") void openUrl(target.url);
  else openPath(target);
}

async function openUrl(url: string) {
  try {
    await openRemoteUrl(session, remote.openExternal, props.terminal.hostId, url);
  } catch (error) {
    notice.value = errorMessage(error, loopbackTarget(url) ? "端口转发失败" : "打开链接失败");
  }
}

// 远端程序要打开网址（Claude Code 里单击链接、`gh auth login`、`xdg-open` 等，经远端 `BROWSER` 转交脚本发来 OSC 7766）：
// 用户刚在这个终端里点过鼠标（3 秒内，Coda 自己拦下的 Ctrl / ⌘ 点击不算）视为本人操作，直接打开，一次点击只放行一个；
// 否则只在提示条里列出，由用户点「打开」（设计 §4.5）。回车不算：命令输出里夹带的请求不能借回车自行打开。
const openRequests = ref<Array<{ url: string }>>([]);
const gestureMs = 3000;
const openRequestsMax = 3;
let lastGesture = 0;

function onOpenRequest(data: string) {
  const url = parseOpenRequest(data);
  if (!url) return;
  if (Date.now() - lastGesture < gestureMs) {
    lastGesture = 0;
    void openUrl(url);
    return;
  }
  openRequests.value = [{ url }, ...openRequests.value.filter(item => item.url !== url)].slice(0, openRequestsMax);
}

function acceptOpenRequest(url: string) {
  dismissOpenRequest(url);
  void openUrl(url);
}

function dismissOpenRequest(url: string) {
  openRequests.value = openRequests.value.filter(item => item.url !== url);
}

// 文件在查看框里打开；目录交给「远端文件」标签进入。
function openPath(target: PathTarget) {
  if (target.kind === "dir") requestFileReveal({ hostId: props.terminal.hostId, path: target.path, kind: "dir" });
  else viewing.value = target;
}

// 程序输出的超链接（OSC 8）：网址同上；`file://` 与编辑器链接（如 Codex 的 `vscode://file/…`）指向远端路径，核实后在远端打开，
// 绝不交给本机去打开；其他协议不处理。
function oscTarget(uri: string): LinkTarget | null {
  if (/^https?:\/\//iu.test(uri)) return { kind: "url", url: uri, local: Boolean(loopbackTarget(uri)) };
  const file = parseFileUri(uri);
  return file ? { kind: "file", ...file } : null;
}

async function openOscLink(event: MouseEvent, uri: string) {
  if (!withOpenKey(event)) return;
  const target = oscTarget(uri);
  if (!target) return;
  event.preventDefault();
  if (target.kind === "url") {
    openTarget(target);
    return;
  }
  hideLinkTip();
  try {
    const [item] = await statPaths([target.path]);
    if (item?.kind === "file" || item?.kind === "dir") openPath({ ...target, path: item.path, kind: item.kind });
    else notice.value = `远端没有找到 ${target.path}`;
  } catch (error) {
    notice.value = errorMessage(error, "读取远端文件失败");
  }
}

function tipText(target: LinkTarget) {
  if (target.kind === "url") return `${openKey} + 点击${target.local ? "转发端口并打开" : "在浏览器打开"}`;
  return `${openKey} + 点击${target.kind === "dir" ? "在远端文件中打开" : "查看"}`;
}

function showLinkTip(target: LinkTarget, event: MouseEvent) {
  hideLinkTip();
  const box = rootRef.value?.getBoundingClientRect();
  if (!box) return;
  const tip = {
    x: Math.max(4, Math.min(event.clientX - box.left, box.width - tipWidth)),
    y: Math.min(event.clientY - box.top + 18, box.height - 28),
    text: tipText(target),
  };
  tipTimer = setTimeout(() => { linkTip.value = tip; }, tipDelayMs);
}

function hideLinkTip() {
  clearTimeout(tipTimer);
  linkTip.value = null;
}

function closeViewer(revealed: boolean) {
  viewing.value = null;
  if (!revealed) term?.focus();
}

async function statPaths(paths: string[]) {
  return (await statRemoteFiles(props.terminal.hostId, paths)).items;
}

function createTerminal(element: HTMLElement) {
  const style = getComputedStyle(element);
  const { theme, minimumContrastRatio } = terminalAppearance(element);
  lastThemeKey = `${theme.background}|${theme.foreground}|${theme.cursor}|${theme.selectionBackground}|${minimumContrastRatio}`;
  const created = new Terminal({
    allowProposedApi: true,
    cursorBlink: true,
    scrollback: isTmux() ? 50000 : 5000,
    // 远端程序接管鼠标时（如 Claude Code 全屏界面）拖动会交给程序：macOS 上按住 Option 拖动改为终端自己选中文字，
    // 与 Windows / Linux 上按住 Shift 一致（代价是 macOS 上不再用 Option 做列选）。
    macOptionClickForcesSelection: true,
    fontSize: terminalFontSize.value,
    fontFamily: terminalFontFamily(style.getPropertyValue("--uiFontMono").trim()),
    // 行高略放松，框线字符由 xterm 自绘（customGlyphs）保持上下连贯；宽字形溢出相邻格时按格缩放。
    lineHeight: 1.15,
    customGlyphs: true,
    rescaleOverlappingGlyphs: true,
    theme,
    minimumContrastRatio,
    linkHandler: {
      allowNonHttpProtocols: true,
      activate: (event, uri) => void openOscLink(event, uri),
      hover: (event, uri) => {
        const target = oscTarget(uri);
        if (target) showLinkTip(target, event);
      },
      leave: () => hideLinkTip(),
    },
    cols: props.terminal.cols,
    rows: props.terminal.rows,
  });
  fit = new FitAddon();
  created.loadAddon(fit);
  created.loadAddon(new Unicode11Addon());
  created.unicode.activeVersion = "11";
  installReplyGuards(created, data => onClipboardWrite(created, data));
  created.parser.registerOscHandler(7766, data => {
    onOpenRequest(data);
    return true;
  });
  terminalLinks = installTerminalLinks(created, {
    host: element,
    bases: () => dirsOf(props.terminal),
    stat: statPaths,
    open: openTarget,
    hover: showLinkTip,
    leave: hideLinkTip,
  });
  // 注册在链接拦截之后：被拦下的 Ctrl / ⌘ 点击已 preventDefault，不算作放行远端打开请求与剪贴板写入的手势
  element.addEventListener("mousedown", event => {
    // 右键（macOS 含 Control 加单击）用来开菜单，不再同时上报给接管鼠标的远端程序；保住焦点，免得远端收到失焦又聚焦。
    if (event.button === 2 || isMac && event.button === 0 && event.ctrlKey) {
      pressedText = created.getSelection();
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (event.button !== 0 || event.defaultPrevented) return;
    lastGesture = Date.now();
    notePress(created, event);
  }, true);
  created.open(element);
  try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => webgl.dispose());
    created.loadAddon(webgl);
  } catch {
    // WebGL 不可用时沿用默认渲染器。
  }
  return created;
}

function revealTerminalScrollbar() {
  terminalScrolling.value = true;
  clearTimeout(terminalScrollTimer);
  terminalScrollTimer = setTimeout(() => { terminalScrolling.value = false; }, 850);
}

function bindInput(created: Terminal) {
  imeText = installImeText(created);
  created.attachCustomKeyEventHandler(event => {
    // 输入法补丁要看到每一个按键事件（含复制、粘贴键），先调用再判断。
    const pass = imeText?.onKey(event) ?? true;
    if (handleFontKey(event)) return false;
    if (handleCopyKey(event)) return false;
    if (isPasteKey(event)) return false;
    if (handlePasteKey(event)) return false;
    if (handleFindKey(event)) return false;
    // 应用快捷键（如 Ctrl+Tab 切换会话、Ctrl+` 终端面板）交给宿主，不发往远端；不带其他修饰键的 Ctrl+字母等控制字符宿主不认领，照常进终端。
    return event.type === "keydown" && isAppShortcut?.(event) ? false : pass;
  });
  created.onData(data => routeInput(data, "utf8"));
  created.onBinary(data => routeInput(data, "binary"));
  created.element?.addEventListener("wheel", () => {
    lastWheelAt = Date.now();
    revealTerminalScrollbar();
  }, { capture: true, passive: true });
  created.element?.addEventListener("touchmove", revealTerminalScrollbar, { capture: true, passive: true });
  installWheelBoost(created, {
    tmux: isTmux,
    sendTmux: data => { if (!inputBlocked()) gate.feed("mouse", "utf8", data); },
  });
  created.element?.addEventListener("paste", onPaste, true);
}

// 粘贴内容含图片时先经收回闸门收回控制权，再上传到远端并插入路径；文字清掉控制字符后由 xterm 按粘贴送出。
// Windows / Linux 上从表格等复制会同时带文字与截图，有文字就按文字粘贴。
function onPaste(event: ClipboardEvent) {
  event.preventDefault();
  event.stopPropagation();
  const text = event.clipboardData?.getData("text/plain");
  const images = Array.from(event.clipboardData?.files ?? []).filter(file => file.type.startsWith("image/"));
  if (images.length && (isMac || !text)) {
    if (!inputBlocked()) void pasteImages(images);
  } else if (isLinuxWindow && !text && !images.length) {
    // WebKitGTK 对纯文本 textarea 派发原生 paste 事件时不携带系统内存截图，回退经宿主原生剪贴板读取图片。
    if (!inputBlocked()) void pasteLinuxFallbackImages();
  } else pasteText(text ?? "");
}

async function pasteImages(images: File[]) {
  if (props.terminal.control.kind === "harness" || gate.busy) {
    const ok = await gate.reclaimNow();
    if (!ok || disposed || inputBlocked()) return;
  }
  const message = await uploadBlobFiles(props.terminal.terminalId, images);
  if (message && !disposed) notice.value = message;
}

const cancelling = ref(new Set<string>());

function uploadState(item: UploadItem) {
  if (item.status === "done") return "已上传";
  if (item.status === "failed") return `上传失败${item.error ? `：${item.error}` : ""}`;
  if (cancelling.value.has(item.uploadId)) return "正在取消…";
  return item.status === "queued" ? "等待中" : `${item.percent}%`;
}

// 取消整次上传：同一次粘贴或拖入的其余文件也不再传，路径不插入。
async function cancelUpload(uploadId: string) {
  cancelling.value.add(uploadId);
  try {
    const { cancelled } = await cancelRemoteTransfer(props.terminal.hostId, uploadId);
    if (!cancelled) cancelling.value.delete(uploadId);
  } catch (error) {
    cancelling.value.delete(uploadId);
    notice.value = errorMessage(error, "取消失败");
  }
}

async function forwardHint(hint: PortHint) {
  forwarding.value = hint.port;
  try {
    const forward = await session.forwardPort(hint.hostId, { remotePort: hint.port });
    session.dismissPortHint(props.terminal.terminalId, hint.port);
    await remote.openExternal(forward.url);
  } catch (error) {
    notice.value = errorMessage(error, "端口转发失败");
  } finally {
    forwarding.value = 0;
  }
}

// 右栏收起或停在别的面时终端还没显示，聚焦不会生效：登记留着，等显示出来（尺寸变化）再取用。
function focusIfRequested() {
  if (term && screenRef.value?.clientWidth && session.takeFocus(props.terminal.terminalId)) term.focus();
}

// 点的就是已经显示的终端（如再点一次当前标签）时没有重新挂载，在这里取用。
watch(session.focusRequest, focusIfRequested, { flush: "post" });

onMounted(async () => {
  const element = screenRef.value as HTMLElement;
  term = createTerminal(element);
  bindInput(term);
  // 自动重连、换标签与跟随会话都会重新挂载：没有用户主动操作的登记就不抢焦点。
  focusIfRequested();
  observer = new ResizeObserver(() => {
    scheduleResize();
    focusIfRequested();
  });
  observer.observe(element);
  themeObserver = new MutationObserver(applyTheme);
  themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["class", "style"] });
  // 先按容器尺寸对齐远端，再订阅，使首个快照即是目标尺寸。
  await syncSize();
  if (disposed) return;
  document.addEventListener("pointerdown", closeSelectionMenu);
  // 拖到终端外才松开同样算数，所以挂在窗口上。
  window.addEventListener("mouseup", onPointerRelease, true);
  stopControlGate = session.registerControlGate(props.terminal.terminalId, gate);
  detach = session.attachTerminal(props.terminal.terminalId, onFeed);
});

// 字号变了：重排并按新的行列数同步远端 PTY。
watch(terminalFontSize, size => {
  if (!term) return;
  term.options.fontSize = size;
  scheduleResize();
});

watch(() => props.terminal.status, status => {
  if (term) term.options.disableStdin = status === "ended" || status === "reconnecting";
});

onBeforeUnmount(() => {
  disposed = true;
  closeSelectionMenu();
  document.removeEventListener("pointerdown", closeSelectionMenu);
  window.removeEventListener("mouseup", onPointerRelease, true);
  if (resizeTimer) clearTimeout(resizeTimer);
  clearTimeout(terminalScrollTimer);
  clearTimeout(tipTimer);
  stopControlGate?.();
  stopControlGate = undefined;
  detach?.();
  gate.discard();
  input.close();
  observer?.disconnect();
  themeObserver?.disconnect();
  terminalLinks?.dispose();
  imeText?.dispose();
  term?.dispose();
});

defineExpose({ focus: () => term?.focus() });
</script>

<style lang="scss" scoped>
.remoteTerminal {
  position: relative;
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  background: var(--uiTerminalBg);
  border-radius: var(--uiRadiusSm);
  overflow: hidden;

  // 四周留白放在外层：FitAddon 按挂载点的尺寸算行列，挂载点本身不带内边距才不会多算一行。
  .terminalFrame {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
    padding: var(--uiSpace12);
    padding-right: var(--uiSpace6);
  }

  .terminalScreen {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    // xterm 内部各层自带 z-index：不自成一层就会盖在查找条与历史上面，点击、滚轮落到看不见的原终端。
    isolation: isolate;

    :deep(.xterm) {
      height: 100%;
    }

    :deep(.xterm-viewport) {
      background: transparent !important;
    }

    // 滚动条：细的悬浮滑块，平时隐藏、仅滚动或拖动滑块期间显示，不要 xterm 自带的顶部内阴影。
    :deep(.xterm-scrollable-element > .shadow) {
      display: none !important;
    }

    :deep(.xterm-scrollable-element > .scrollbar.vertical) {
      opacity: 0 !important;
      pointer-events: none !important;
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.isScrolling :deep(.xterm-scrollable-element > .scrollbar.vertical.visible),
    :deep(.xterm-scrollable-element > .scrollbar.vertical.visible:has(.slider.active)) {
      opacity: 1 !important;
      pointer-events: auto !important;
    }

    :deep(.xterm-scrollable-element > .scrollbar.vertical > .slider) {
      left: auto !important;
      right: 1px;
      width: 6px !important;
      border-radius: 3px;
    }
  }

  &.dropActive {
    box-shadow: inset 0 0 0 2px var(--uiBrandText);
  }

  // Harness 接管中：整个终端加醒目边框；单次借用只用细边框提示。
  &.harnessControl {
    box-shadow: inset 0 0 0 2px var(--uiWarningIcon);
  }

  &.harnessBorrow {
    box-shadow: inset 0 0 0 1px var(--uiWarningIcon);
  }

  .controlBar,
  .openedBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    padding: var(--uiSpace4) var(--uiSpace8);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .controlBar {
    background: var(--uiWarningTint, var(--uiFillDefault));
    color: var(--uiTextPrimary);
  }

  .openedBar {
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  .controlText {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .controlButton {
    flex-shrink: 0;
    height: 20px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    &:disabled {
      opacity: 0.5;
      cursor: default;
    }
  }

  .linkTip {
    position: absolute;
    z-index: 3;
    max-width: 220px;
    padding: var(--uiSpace2) var(--uiSpace6);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevatedHigh);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    white-space: nowrap;
    pointer-events: none;
  }

  .terminalOverlay {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace6);
    background: color-mix(in srgb, var(--uiTerminalBg) 72%, transparent);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);

    .overlayDot {
      width: 8px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningIcon);
      animation: remoteReconnectPulse 1.2s ease-in-out infinite;
    }
  }

  .terminalStrips {
    display: flex;
    flex-shrink: 0;
    flex-direction: column;
    gap: var(--uiSpace2);
    padding: var(--uiSpace4) var(--uiSpace8);
    background: var(--uiFillSubtle);

    .stripItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &[data-status="failed"] {
        color: var(--uiDangerText);
      }
    }

    .stripText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .stripButton {
      flex-shrink: 0;
      height: 20px;
      padding: 0 var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      cursor: pointer;

      &.primary {
        color: var(--uiBrandText);
      }

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }
    }
  }

  .terminalNotice {
    flex-shrink: 0;
    padding: var(--uiSpace4) var(--uiSpace8);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}
</style>

@keyframes remoteReconnectPulse {
  50% {
    opacity: 0.35;
  }
}

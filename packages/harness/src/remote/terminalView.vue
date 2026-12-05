<template>
  <div class="remoteTerminal">
    <div ref="screenRef" class="terminalScreen" :aria-label="`远程终端 ${terminal.title}`" />
    <div v-if="notice" class="terminalNotice" role="status">{{ notice }}</div>
    <div v-else-if="terminal.status === 'ended'" class="terminalNotice" role="status">
      终端已结束{{ terminal.exitCode === undefined ? "" : `（退出码 ${terminal.exitCode}）` }}
    </div>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import type { HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { resizeTerminal } from "./remoteApi";
import { useRemoteSession, type TerminalFeedEvent } from "./remoteSession";
import { installReplyGuards } from "./terminalGuards";
import { classifyOrigin, createInputQueue } from "./terminalInput";

const props = defineProps<{ terminal: HarnessRemoteTerminal }>();
const session = useRemoteSession();
const { remote } = useHost();

const screenRef = ref<HTMLElement>();
const notice = ref("");
const resizeDebounceMs = 120;

let term: Terminal | undefined;
let fit: FitAddon | undefined;
let detach: (() => void) | undefined;
let observer: ResizeObserver | undefined;
let themeObserver: MutationObserver | undefined;
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
let lastSeq = 0;
let awaitingSnapshot = true;
let reportedSize = { cols: props.terminal.cols, rows: props.terminal.rows };
let pasting = false;
let disposed = false;
const input = createInputQueue(props.terminal.terminalId, message => { notice.value = message; });

function decode(base64: string) {
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let index = 0; index < text.length; index += 1) bytes[index] = text.charCodeAt(index);
  return bytes;
}

function readTheme() {
  const style = getComputedStyle(screenRef.value as HTMLElement);
  const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  return {
    background: read("--uiTerminalBg", "#100f0f"),
    foreground: read("--uiTextPrimary", "#cecdc3"),
    cursor: read("--uiTextPrimary", "#cecdc3"),
    selectionBackground: read("--uiBrandTintStrong", "#3c3b38"),
  };
}

function applyTheme() {
  if (term && screenRef.value) term.options.theme = readTheme();
}

// 输出缺口（丢包或背压）时放弃增量，等服务端重发快照。
function requestResync() {
  if (awaitingSnapshot) return;
  awaitingSnapshot = true;
  session.resubscribe();
}

function onFeed(event: TerminalFeedEvent) {
  if (!term) return;
  if (event.type === "term.snapshot") {
    term.reset();
    term.resize(event.cols, event.rows);
    term.write(decode(event.data));
    lastSeq = event.seq;
    awaitingSnapshot = false;
    reportedSize = { cols: event.cols, rows: event.rows };
    scheduleResize();
    return;
  }
  if (awaitingSnapshot) return;
  const bytes = decode(event.data);
  const start = event.seq - bytes.length;
  if (event.seq <= lastSeq) return;
  if (start > lastSeq) { requestResync(); return; }
  term.write(start < lastSeq ? bytes.subarray(lastSeq - start) : bytes);
  lastSeq = event.seq;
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

function openLink(uri: string) {
  if (/^https?:\/\//i.test(uri)) void remote.openExternal(uri).catch(() => {});
}

function createTerminal(element: HTMLElement) {
  const style = getComputedStyle(element);
  const created = new Terminal({
    allowProposedApi: true,
    cursorBlink: true,
    scrollback: 5000,
    fontSize: 13,
    fontFamily: style.getPropertyValue("--uiFontMono").trim() || "monospace",
    theme: readTheme(),
    linkHandler: { allowNonHttpProtocols: false, activate: (_event, uri) => openLink(uri) },
    cols: props.terminal.cols,
    rows: props.terminal.rows,
  });
  fit = new FitAddon();
  created.loadAddon(fit);
  created.loadAddon(new Unicode11Addon());
  created.unicode.activeVersion = "11";
  installReplyGuards(created);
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

function bindInput(created: Terminal) {
  created.onData(data => {
    input.push(classifyOrigin(data, pasting), "utf8", data);
  });
  created.onBinary(data => input.push(classifyOrigin(data, pasting), "binary", data));
  created.element?.addEventListener("paste", () => {
    pasting = true;
    setTimeout(() => { pasting = false; });
  }, true);
}

onMounted(async () => {
  const element = screenRef.value as HTMLElement;
  term = createTerminal(element);
  bindInput(term);
  observer = new ResizeObserver(scheduleResize);
  observer.observe(element);
  themeObserver = new MutationObserver(applyTheme);
  themeObserver.observe(document.documentElement, { attributes: true });
  // 先按容器尺寸对齐远端，再订阅，使首个快照即是目标尺寸。
  await syncSize();
  if (disposed) return;
  detach = session.attachTerminal(props.terminal.terminalId, onFeed);
  term.focus();
});

watch(() => props.terminal.status, status => {
  if (term) term.options.disableStdin = status === "ended";
});

onBeforeUnmount(() => {
  disposed = true;
  if (resizeTimer) clearTimeout(resizeTimer);
  detach?.();
  input.close();
  observer?.disconnect();
  themeObserver?.disconnect();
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

  .terminalScreen {
    flex: 1;
    min-height: 0;
    padding: var(--uiSpace4) var(--uiSpace6);
    overflow: hidden;

    :deep(.xterm) {
      height: 100%;
    }

    :deep(.xterm-viewport) {
      background: transparent !important;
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

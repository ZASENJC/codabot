<template>
  <!-- tmux 终端：历史在远端，取回后铺在终端上方查找与翻看；普通终端直接在原终端的本地回滚里找。 -->
  <div v-if="tmux" class="findHistory" :class="{ ready }" @contextmenu="emit('menu', $event, target?.getSelection() ?? '')">
    <div ref="historyRef" class="historyScreen" aria-label="终端历史" />
  </div>
  <div class="findBar" role="search">
    <input
      ref="inputRef"
      v-model="query"
      class="findInput"
      type="text"
      placeholder="查找"
      aria-label="在终端中查找"
      autocomplete="off"
      spellcheck="false"
      @keydown="onKeydown" />
    <span class="findStatus" role="status">{{ statusText }}</span>
    <button type="button" class="findButton" title="上一个（Enter）" aria-label="上一个" :disabled="!result?.count" @click="step('previous')">
      <icon-chevron-up :size="15" aria-hidden="true" />
    </button>
    <button type="button" class="findButton" title="下一个（Shift+Enter）" aria-label="下一个" :disabled="!result?.count" @click="step('next')">
      <icon-chevron-down :size="15" aria-hidden="true" />
    </button>
    <button type="button" class="findButton" title="关闭（Esc）" aria-label="关闭查找" @click="emit('close')">
      <icon-x :size="14" aria-hidden="true" />
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { IconChevronDown, IconChevronUp, IconX } from "@tabler/icons-vue";
import { errorMessage, terminalHistory } from "./remoteApi";
import { terminalFontSize } from "./terminalFont";
import { isCopyKey, isFindKey } from "./terminalKeys";
import { searchColors } from "./terminalTheme";

const props = defineProps<{ live: Terminal; tmux: boolean; terminalId: string }>();
const emit = defineEmits<{ close: []; notice: [message: string]; copy: [text: string]; menu: [event: MouseEvent, text: string] }>();

const inputRef = ref<HTMLInputElement>();
const historyRef = ref<HTMLElement>();
const query = ref("");
const result = ref<{ index: number; count: number } | null>(null);
const ready = ref(!props.tmux);
const typingDelayMs = 120;
// 历史很长时查一次要几百毫秒，多等一会儿，连续打字不逐字卡住。
const longTypingDelayMs = 350;
const longHistoryLines = 10_000;
let typingTimer: ReturnType<typeof setTimeout> | undefined;
// 查找所在的终端：普通终端就是原终端，tmux 终端是铺在上面的只读历史。
let target: Terminal | undefined;
let search: SearchAddon | undefined;
let resizing: { dispose(): void } | undefined;
let disposed = false;
let released = false;

const statusText = computed(() => {
  if (!ready.value) return "正在读取历史…";
  if (!query.value || !result.value) return "";
  const { index, count } = result.value;
  if (!count) return "无结果";
  // 命中过多时插件只标出前一批，序号给不出来。
  return index < 0 ? `${count}+` : `${index + 1}/${count}`;
});

function attach(terminal: Terminal) {
  target = terminal;
  search = new SearchAddon();
  terminal.loadAddon(search);
  search.onDidChangeResults(event => { result.value = { index: event.resultIndex, count: event.resultCount }; });
}

// 从最新的输出往回找，与看终端的习惯一致；继续输入时先尝试扩展当前命中。
function step(direction: "previous" | "next", incremental = false) {
  if (!search || !target?.element) return;
  if (!query.value) {
    search.clearDecorations();
    target.clearSelection();
    result.value = null;
    return;
  }
  const options = { incremental, decorations: searchColors(target.element) };
  if (direction === "previous") search.findPrevious(query.value, options);
  else search.findNext(query.value, options);
}

// 还没查的先查；已知没有结果时不再重查一遍。
function submit(direction: "previous" | "next") {
  if (typingTimer === undefined && result.value?.count === 0) return;
  clearTimeout(typingTimer);
  typingTimer = undefined;
  step(direction);
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || (isLinux && event.keyCode === 229)) return;
  if (isFindKey(event)) inputRef.value?.select();
  else if (event.key === "Escape") emit("close");
  else if (event.key === "Enter") submit(event.shiftKey ? "next" : "previous");
  else return;
  event.preventDefault();
  event.stopPropagation();
}

function decode(base64: string) {
  return Uint8Array.from(atob(base64), char => char.charCodeAt(0));
}

// ACT: 当前屏幕按纯文本接在历史之后（不带颜色）；打开之后的新输出不进来，重新打开查找即刷新。
function visibleScreen() {
  const buffer = props.live.buffer.active;
  const lines = Array.from({ length: props.live.rows }, (_, row) => buffer.getLine(buffer.baseY + row)?.translateToString(true) ?? "");
  return lines.join("\r\n").trimEnd();
}

async function loadHistory(element: HTMLElement) {
  // 先记下屏幕再取历史：期间滚出屏幕的行最多重复，不会漏掉。
  const screen = visibleScreen();
  let history: Uint8Array | undefined;
  try {
    history = decode((await terminalHistory(props.terminalId)).data);
  } catch (error) {
    if (!disposed) emit("notice", `${errorMessage(error, "读取终端历史失败")}，只在当前屏幕里查找`);
  }
  if (disposed) return;
  // 只读：不接 onData，历史里的查询序列不会产生应答。外观、字体与链接处理沿用原终端。
  const view = new Terminal({ ...props.live.options, scrollback: 50000, disableStdin: true, cursorBlink: false });
  const fit = new FitAddon();
  view.loadAddon(fit);
  view.loadAddon(new Unicode11Addon());
  view.unicode.activeVersion = "11";
  view.attachCustomKeyEventHandler(onHistoryKey);
  view.open(element);
  attach(view);
  // 默认渲染器的字格宽度与原终端的 WebGL 略有出入，按自己的尺寸排行列。
  fit.fit();
  resizing = props.live.onResize(() => fit.fit());
  if (history) view.write(history);
  view.write(`${screen}\x1b[?25l`, () => {
    if (disposed) return;
    ready.value = true;
    step("previous");
  });
}

function onHistoryKey(event: KeyboardEvent) {
  if (event.type !== "keydown") return false;
  if (isFindKey(event)) inputRef.value?.select();
  else if (event.key === "Escape") emit("close");
  else if (isCopyKey(event, Boolean(target?.hasSelection()))) emit("copy", target?.getSelection() ?? "");
  else return false;
  event.preventDefault();
  event.stopPropagation();
  return false;
}

// 焦点一旦回到原终端就收起：tmux 的历史盖着原终端，看不见的按键会发往远端；普通终端每来一次输出插件都会重新选中命中处，
// Windows / Linux 上 Ctrl+C 就一直是复制，发不出中断。
function onLiveFocus() {
  release();
  emit("close");
}

// 命中处是选中状态，收起时清掉。点进终端引起的收起只清一次，不打断用户随即开始的拖选。
function release() {
  if (released) return;
  released = true;
  props.live.textarea?.removeEventListener("focus", onLiveFocus);
  if (props.tmux) return;
  search?.dispose();
  if (props.live.hasSelection()) props.live.clearSelection();
}

function syncTheme() {
  if (!props.tmux || !target) return;
  target.options.theme = props.live.options.theme;
  target.options.minimumContrastRatio = props.live.options.minimumContrastRatio;
}

watch(query, () => {
  clearTimeout(typingTimer);
  typingTimer = setTimeout(() => {
    typingTimer = undefined;
    step("previous", true);
  }, (target?.buffer.active.length ?? 0) > longHistoryLines ? longTypingDelayMs : typingDelayMs);
});

watch(terminalFontSize, size => { if (props.tmux && target) target.options.fontSize = size; });

onMounted(() => {
  inputRef.value?.focus();
  props.live.textarea?.addEventListener("focus", onLiveFocus);
  if (props.tmux) void loadHistory(historyRef.value as HTMLElement);
  else attach(props.live);
});

onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(typingTimer);
  resizing?.dispose();
  release();
  if (props.tmux) target?.dispose();
});

defineExpose({ focus: () => inputRef.value?.select(), syncTheme });
</script>

<style lang="scss" scoped>
.findHistory {
  position: absolute;
  inset: 0;
  z-index: 1;
  padding: var(--uiSpace12);
  padding-right: var(--uiSpace6);
  background: var(--uiTerminalBg);
  visibility: hidden;

  &.ready {
    visibility: visible;
  }

  .historyScreen {
    height: 100%;
    overflow: hidden;
  }

  :deep(.xterm) {
    height: 100%;
  }

  :deep(.xterm-viewport) {
    background: transparent !important;
  }

  :deep(.xterm-scrollable-element > .shadow) {
    display: none !important;
  }

  :deep(.xterm-scrollable-element > .scrollbar.vertical > .slider) {
    left: auto !important;
    right: 1px;
    width: 6px !important;
    border-radius: 3px;
  }
}

.findBar {
  position: absolute;
  top: var(--uiSpace8);
  right: var(--uiSpace12);
  z-index: 2;
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  max-width: calc(100% - var(--uiSpace24));
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
  font-size: var(--uiFontBodySm);

  .findInput {
    flex: 1 1 160px;
    width: 160px;
    min-width: 60px;
    height: 24px;
    padding: 0 var(--uiSpace6);
    border: 0;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;

    &::placeholder {
      color: var(--uiTextTertiary);
    }
  }

  .findStatus {
    flex-shrink: 0;
    min-width: 44px;
    text-align: right;
    padding: 0 var(--uiSpace4);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .findButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    &:disabled {
      opacity: 0.4;
      cursor: default;
    }
  }
}
</style>

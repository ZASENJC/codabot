<template>
  <teleport to="body">
    <transition name="harnessQuotePop">
      <div
        v-if="current"
        ref="menuRef"
        class="harnessSelectionQuoteMenu"
        role="dialog"
        aria-label="引用回复气泡"
        data-coda-floating-surface="1"
        :data-placement="placement"
        :style="{ left: `${position.left}px`, top: `${position.top}px` }"
        @pointerdown.stop="onMenuPointerDown"
        @mousedown.stop
        @focusout="onMenuFocusOut">
        <div class="quoteBubbleExcerpt" :title="current.item.text" @click="focusReplyInput">
          <span class="quoteExcerptBar" aria-hidden="true" />
          <span class="quoteExcerptText">{{ excerptPreview }}</span>
        </div>
        <div class="quoteBubbleInputRow">
          <textarea
            ref="inputRef"
            v-model="replyText"
            rows="1"
            class="quoteBubbleInput"
            placeholder="回复这段内容…"
            aria-label="针对选中内容的回复"
            @focus="onInputFocus"
            @blur="onInputBlur"
            @input="onInputChange"
            @keydown="onInputKeydown" />
          <button
            type="button"
            class="quoteCommitBtn"
            :class="{ hasReply: Boolean(replyText.trim()) }"
            :aria-label="commitLabel"
            :title="commitLabel"
            @mousedown.prevent
            @click="commitQuote">
            <icon-message-circle-plus :size="18" stroke="1.75" aria-hidden="true" />
          </button>
        </div>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { IconMessageCirclePlus } from "@tabler/icons-vue";
import type { HarnessQuoteItem } from "../host";
import { insertTextareaText } from "./composerExpand";
import { createQuoteItem, extractRangeQuoteText, normalizeQuoteText, quoteSkipContainerSelector } from "./quoteReply";

// 监听 Harness 中栏会话区域（含内置 codacli、本机 ACP 与远程 TUI）的文本选区，
// 直接在选中位置浮现内联引用回复气泡，供用户输入一一对应回复并添加到输入框引用列表。
const props = defineProps<{
  root?: HTMLElement;
  active?: boolean;
  contextKey?: string;
  /** 自定义摘录（「变更」页按整行取代码并带路径与行号），返回空则不弹出。缺省取选中的文字。 */
  describe?: (range: Range) => { text: string; source: string } | undefined;
}>();

const emit = defineEmits<{
  quote: [item: HarnessQuoteItem, done?: (accepted: boolean) => void];
}>();

type ActiveSelection = {
  item: HarnessQuoteItem;
  range: Range;
  scrollBox: HTMLElement;
  innerScrollBox?: HTMLElement;
};

const skipSelector = `${quoteSkipContainerSelector}, input, textarea, [contenteditable="true"]`;
const innerScrollSelector = ".terminalOutput, .diffBody, .dataPre";
const anchorHighlightName = "coda-harness-quote-anchor";

const menuGap = 10;
const viewportMargin = 8;

const current = shallowRef<ActiveSelection | null>(null);
const menuRef = ref<HTMLElement>();
const inputRef = ref<HTMLTextAreaElement>();
const replyText = ref("");
const editing = ref(false);
const position = reactive({ left: 0, top: 0 });
const placement = ref<"top" | "bottom">("top");
let placeFrame: number | null = null;
let refreshFrame: number | null = null;
let blurFrame: number | null = null;
let interacting = false;
let committing = false;

const excerptPreview = computed(() => current.value?.item.text.replace(/\s+/g, " ").trim() ?? "");
const commitLabel = computed(() =>
  replyText.value.trim() ? "添加到引用列表（Enter）" : "仅添加引用（Enter）",
);

function setAnchorHighlight(range: Range | null) {
  if (typeof CSS === "undefined" || !("highlights" in CSS)) return;
  try {
    const registry = CSS.highlights as Map<string, unknown> & { delete(name: string): boolean; set(name: string, value: unknown): unknown };
    if (!range) {
      registry.delete(anchorHighlightName);
      return;
    }
    const HighlightCtor = (globalThis as { Highlight?: new (...ranges: AbstractRange[]) => unknown }).Highlight;
    if (typeof HighlightCtor === "function") {
      registry.set(anchorHighlightName, new HighlightCtor(range));
    }
  } catch {
    // 浏览器不支持 Custom Highlight 时静默退回，不影响功能。
  }
}

function elementOf(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement;
}

function quoteRootOf(node: Node): HTMLElement | null {
  return elementOf(node)?.closest<HTMLElement>("[data-harness-quote-root]") ?? null;
}

function isEditableNode(node: Node): boolean {
  return Boolean(elementOf(node)?.closest("input, textarea, [contenteditable='true']"));
}

function inferSourceLabel(range: Range): string {
  const startEl = elementOf(range.startContainer);
  const endEl = elementOf(range.endContainer);
  const startRole = startEl?.closest<HTMLElement>("[data-quote-role]")?.dataset.quoteRole;
  const endRole = endEl?.closest<HTMLElement>("[data-quote-role]")?.dataset.quoteRole;
  const ancestorEl = elementOf(range.commonAncestorContainer);
  if (ancestorEl?.closest(".convThinkingText, .reasoningBody")) return "引用自思考";
  if (ancestorEl?.closest(".stepBody, .toolDetails, .diffBody, .terminalOutput")) return "引用自工具输出";
  if (startRole && startRole === endRole) {
    return startRole === "user" ? "引用自我的消息" : "引用自回复";
  }
  return "引用自对话";
}

function inferSourceMessageId(range: Range): string | undefined {
  const startId = elementOf(range.startContainer)?.closest<HTMLElement>("[data-quote-message-id]")?.dataset.quoteMessageId;
  const endId = elementOf(range.endContainer)?.closest<HTMLElement>("[data-quote-message-id]")?.dataset.quoteMessageId;
  return startId && startId === endId ? startId : undefined;
}

function isRootVisible(root: HTMLElement | undefined): root is HTMLElement {
  return Boolean(
    root
    && root.isConnected
    && root.getClientRects().length
    && !root.closest("[inert]")
    && getComputedStyle(root).visibility !== "hidden",
  );
}

function readSelection(): ActiveSelection | null {
  const root = props.root;
  if (!props.active || !isRootVisible(root)) {
    return null;
  }
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.rangeCount) return null;
  const range = selection.getRangeAt(0);
  if (isEditableNode(range.startContainer) || isEditableNode(range.endContainer)) return null;
  const startRoot = quoteRootOf(range.startContainer);
  const endRoot = quoteRootOf(range.endContainer);
  if (!startRoot || startRoot !== endRoot || !root.contains(startRoot) || !startRoot.getClientRects().length) return null;
  if (elementOf(range.commonAncestorContainer)?.closest(skipSelector)) return null;

  const described = props.describe?.(range);
  if (props.describe && !described) return null;
  const { text, truncated } = described ? normalizeQuoteText(described.text) : extractRangeQuoteText(range);
  if (!text) return null;

  const scrollBox = startRoot.closest<HTMLElement>(".messageList, .acpScroll, .ccScroll") ?? startRoot;
  const candidateInner = elementOf(range.commonAncestorContainer)?.closest<HTMLElement>(innerScrollSelector) ?? undefined;
  const innerScrollBox = candidateInner && candidateInner !== scrollBox && scrollBox.contains(candidateInner)
    ? candidateInner
    : undefined;
  return {
    scrollBox,
    innerScrollBox,
    range: range.cloneRange(),
    item: createQuoteItem(text, described?.source ?? inferSourceLabel(range), truncated, undefined, inferSourceMessageId(range)),
  };
}

function intersectRect(a: DOMRect, b: DOMRect) {
  const top = Math.max(a.top, b.top);
  const bottom = Math.min(a.bottom, b.bottom);
  const left = Math.max(a.left, b.left);
  const right = Math.min(a.right, b.right);
  return { top, bottom, left, right, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
}

function place() {
  placeFrame = null;
  const active = current.value;
  const menu = menuRef.value;
  if (!active || !menu) return;
  if (
    !props.active
    || !isRootVisible(props.root)
    || !active.range.startContainer.isConnected
    || !active.range.endContainer.isConnected
    || (active.innerScrollBox && !active.innerScrollBox.isConnected)
  ) {
    hide();
    return;
  }
  const rect = active.range.getBoundingClientRect();
  const outerRect = active.scrollBox.getBoundingClientRect();
  const boxRect = active.innerScrollBox
    ? intersectRect(outerRect, active.innerScrollBox.getBoundingClientRect())
    : outerRect;
  const outOfView = (
    (!rect.width && !rect.height)
    || !boxRect.width
    || !boxRect.height
    || rect.bottom < boxRect.top
    || rect.top > boxRect.bottom
    || rect.right < boxRect.left
    || rect.left > boxRect.right
  );
  if (outOfView) {
    if (!replyText.value.trim()) {
      hide();
      return;
    }
  }
  const width = menu.offsetWidth || 340;
  const height = menu.offsetHeight || 84;
  const anchorTop = Math.min(Math.max(rect.top, boxRect.top), boxRect.bottom);
  const anchorBottom = Math.max(Math.min(rect.bottom, boxRect.bottom), boxRect.top);
  const anchorLeft = Math.min(Math.max(rect.left, boxRect.left), boxRect.right);
  const anchorRight = Math.max(Math.min(rect.right, boxRect.right), boxRect.left);

  let top = anchorTop - height - menuGap;
  placement.value = "top";
  if (top < Math.max(viewportMargin, boxRect.top)) {
    top = Math.min(anchorBottom + menuGap, window.innerHeight - height - viewportMargin);
    placement.value = "bottom";
  }
  const centered = anchorLeft + (anchorRight - anchorLeft) / 2 - width / 2;
  position.left = Math.round(Math.min(Math.max(centered, viewportMargin), window.innerWidth - width - viewportMargin));
  position.top = Math.round(Math.max(viewportMargin, top));
}

function schedulePlace() {
  if (!current.value || placeFrame !== null) return;
  placeFrame = requestAnimationFrame(place);
}

function hide() {
  // 中栏与「变更」页各有一个气泡，没在显示的不能清掉另一个的选区标记。
  if (current.value) setAnchorHighlight(null);
  current.value = null;
  replyText.value = "";
  editing.value = false;
  interacting = false;
  committing = false;
  if (placeFrame !== null) {
    cancelAnimationFrame(placeFrame);
    placeFrame = null;
  }
  if (refreshFrame !== null) {
    cancelAnimationFrame(refreshFrame);
    refreshFrame = null;
  }
  if (blurFrame !== null) {
    cancelAnimationFrame(blurFrame);
    blurFrame = null;
  }
}

async function refresh() {
  refreshFrame = null;
  const next = readSelection();
  if (!next) {
    if (!editing.value && !interacting) hide();
    return;
  }
  current.value = next;
  replyText.value = "";
  editing.value = false;
  setAnchorHighlight(null);
  await nextTick();
  resetInputHeight();
  place();
}

function scheduleRefresh() {
  if (refreshFrame !== null) cancelAnimationFrame(refreshFrame);
  refreshFrame = requestAnimationFrame(() => void refresh());
}

function insideMenu(target: EventTarget | null): boolean {
  return target instanceof Node && Boolean(menuRef.value?.contains(target));
}

function resetInputHeight() {
  const el = inputRef.value;
  if (!el) return;
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
}

function focusReplyInput() {
  interacting = true;
  inputRef.value?.focus();
}

function onMenuPointerDown() {
  interacting = true;
}

function onInputFocus() {
  editing.value = true;
  interacting = false;
  if (current.value) setAnchorHighlight(current.value.range);
}

function onInputBlur() {
  editing.value = false;
}

function onMenuFocusOut(event: FocusEvent) {
  if (!current.value || committing) return;
  const nextTarget = event.relatedTarget as EventTarget | null;
  if (nextTarget && insideMenu(nextTarget)) return;
  if (blurFrame !== null) cancelAnimationFrame(blurFrame);
  blurFrame = requestAnimationFrame(() => {
    blurFrame = null;
    if (!current.value || committing || interacting) return;
    if (insideMenu(document.activeElement)) return;
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed) hide();
  });
}

function onDocumentFocusIn(event: FocusEvent) {
  if (!current.value || committing) return;
  if (insideMenu(event.target)) return;
  hide();
}

function onInputChange() {
  resetInputHeight();
  schedulePlace();
}

function onInputKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && event.altKey && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    insertTextareaText(inputRef.value, "\n");
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    event.stopPropagation();
    commitQuote();
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    hide();
  }
}

function onDocumentPointerDown(event: PointerEvent) {
  if (!current.value) return;
  if (insideMenu(event.target)) {
    interacting = true;
    return;
  }
  hide();
}

function onPointerUp(event: PointerEvent) {
  if (insideMenu(event.target)) {
    interacting = false;
    return;
  }
  interacting = false;
  scheduleRefresh();
}

function onKeyUp(event: KeyboardEvent) {
  if (insideMenu(event.target)) return;
  if (event.shiftKey || event.key === "Shift" || ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "a")) {
    scheduleRefresh();
  }
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key !== "Escape" || !current.value) return;
  event.preventDefault();
  event.stopPropagation();
  hide();
}

function onSelectionChange() {
  if (editing.value || interacting || insideMenu(document.activeElement)) return;
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed) {
    if (current.value) hide();
  }
}

function commitQuote() {
  const active = current.value;
  if (!active || committing) return;
  const cleanReply = replyText.value.trim();
  const item: HarnessQuoteItem = cleanReply ? { ...active.item, reply: cleanReply } : { ...active.item };
  committing = true;
  let settled = false;
  const finish = (accepted: boolean) => {
    if (settled) return;
    settled = true;
    committing = false;
    if (current.value !== active) return;
    if (!accepted) {
      inputRef.value?.focus();
      return;
    }
    hide();
    window.getSelection()?.removeAllRanges();
  };
  emit("quote", item, finish);
}

watch(
  () => [props.active, props.root, props.contextKey] as const,
  ([active], prev) => {
    if (!active || (prev && prev[2] !== props.contextKey)) hide();
  },
);

let rootObserver: ResizeObserver | undefined;
watch(
  () => props.root,
  root => {
    rootObserver?.disconnect();
    rootObserver = undefined;
    if (!root || typeof ResizeObserver === "undefined") return;
    rootObserver = new ResizeObserver(() => {
      if (!current.value) return;
      if (!root.getClientRects().length) hide();
      else schedulePlace();
    });
    rootObserver.observe(root);
  },
  { immediate: true },
);

onMounted(() => {
  document.addEventListener("pointerdown", onDocumentPointerDown, true);
  document.addEventListener("focusin", onDocumentFocusIn, true);
  document.addEventListener("pointerup", onPointerUp);
  document.addEventListener("keyup", onKeyUp);
  document.addEventListener("keydown", onKeyDown, true);
  document.addEventListener("selectionchange", onSelectionChange);
  window.addEventListener("scroll", schedulePlace, true);
  window.addEventListener("resize", schedulePlace);
});

onBeforeUnmount(() => {
  hide();
  rootObserver?.disconnect();
  rootObserver = undefined;
  document.removeEventListener("pointerdown", onDocumentPointerDown, true);
  document.removeEventListener("focusin", onDocumentFocusIn, true);
  document.removeEventListener("pointerup", onPointerUp);
  document.removeEventListener("keyup", onKeyUp);
  document.removeEventListener("keydown", onKeyDown, true);
  document.removeEventListener("selectionchange", onSelectionChange);
  window.removeEventListener("scroll", schedulePlace, true);
  window.removeEventListener("resize", schedulePlace);
});
</script>

<style lang="scss" scoped>
:global(::highlight(coda-harness-quote-anchor)) {
  background-color: color-mix(in srgb, var(--uiBrand) 26%, transparent);
}

.harnessSelectionQuoteMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: min(352px, calc(100vw - 16px));
  padding: var(--uiSpace10) var(--uiSpace12);
  box-sizing: border-box;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .quoteBubbleExcerpt {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
    cursor: text;

    .quoteExcerptBar {
      width: 2px;
      height: 15px;
      flex-shrink: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBorderControl);
    }

    .quoteExcerptText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-overflow: ellipsis;
      white-space: nowrap;
      user-select: none;
    }
  }

  .quoteBubbleInputRow {
    display: flex;
    align-items: flex-end;
    gap: var(--uiSpace8);
    min-width: 0;

    .quoteBubbleInput {
      flex: 1;
      min-width: 0;
      min-height: 24px;
      max-height: 84px;
      padding: 2px 0;
      border: 0;
      outline: none;
      resize: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontControl);
      line-height: var(--uiLineControl);
      caret-color: var(--uiBrand);

      &::placeholder {
        color: var(--uiTextTertiary);
      }
    }

    .quoteCommitBtn {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      justify-content: center;
      width: 28px;
      height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      user-select: none;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &.hasReply {
        color: var(--uiTextPrimary);
      }

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:active {
        background: var(--uiFillStrong);
        transform: scale(0.94);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }
    }
  }
}

.harnessQuotePop-enter-active,
.harnessQuotePop-leave-active {
  transition:
    opacity var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationFast) var(--uiEaseStandard);
}

.harnessQuotePop-enter-from,
.harnessQuotePop-leave-to {
  opacity: 0;
  transform: translateY(4px) scale(0.97);
}

.harnessSelectionQuoteMenu[data-placement="bottom"].harnessQuotePop-enter-from,
.harnessSelectionQuoteMenu[data-placement="bottom"].harnessQuotePop-leave-to {
  transform: translateY(-4px) scale(0.97);
}

@media (prefers-reduced-motion: reduce) {
  .harnessSelectionQuoteMenu .quoteBubbleInputRow .quoteCommitBtn,
  .harnessQuotePop-enter-active,
  .harnessQuotePop-leave-active {
    transition: none;
  }
}
</style>

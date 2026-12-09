<template>
  <teleport to="body">
    <transition name="harnessQuotePop">
      <div
        v-if="current"
        ref="menuRef"
        class="harnessSelectionQuoteMenu"
        role="toolbar"
        aria-label="选中内容操作"
        data-coda-floating-surface="1"
        :data-placement="placement"
        :style="{ left: `${position.left}px`, top: `${position.top}px` }"
        @pointerdown.prevent
        @mousedown.prevent>
        <button type="button" class="quoteReplyAction" aria-label="引用回复" @click="triggerQuote">
          <icon-quote :size="14" aria-hidden="true" />
          <span>引用回复</span>
        </button>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { IconQuote } from "@tabler/icons-vue";
import type { HarnessQuoteItem } from "../host";
import { createQuoteItem, extractRangeQuoteText, quoteSkipContainerSelector } from "./quoteReply";

// 监听 Harness 中栏会话区域（含内置 codacli、本机 ACP 与远程 TUI）的文本选区，
// 浮现紧凑「引用回复」胶囊，点击后将选区片段交由当前内核挂入输入框引用托盘。
const props = defineProps<{
  root?: HTMLElement;
  active?: boolean;
  contextKey?: string;
}>();

const emit = defineEmits<{
  quote: [item: HarnessQuoteItem];
}>();

type ActiveSelection = {
  item: HarnessQuoteItem;
  range: Range;
  scrollBox: HTMLElement;
  innerScrollBox?: HTMLElement;
};

const skipSelector = `${quoteSkipContainerSelector}, input, textarea, [contenteditable="true"]`;
const innerScrollSelector = ".terminalOutput, .diffBody, .dataPre";

const menuGap = 10;
const viewportMargin = 8;

const current = shallowRef<ActiveSelection | null>(null);
const menuRef = ref<HTMLElement>();
const position = reactive({ left: 0, top: 0 });
const placement = ref<"top" | "bottom">("top");
let placeFrame: number | null = null;
let refreshFrame: number | null = null;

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

function readSelection(): ActiveSelection | null {
  const root = props.root;
  if (!props.active || !root || !root.isConnected || !root.getClientRects().length || root.closest("[inert]")) {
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

  const { text, truncated } = extractRangeQuoteText(range);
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
    item: createQuoteItem(text, inferSourceLabel(range), truncated),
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
    || !props.root?.isConnected
    || !props.root.getClientRects().length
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
  if (
    (!rect.width && !rect.height)
    || !boxRect.width
    || !boxRect.height
    || rect.bottom < boxRect.top
    || rect.top > boxRect.bottom
    || rect.right < boxRect.left
    || rect.left > boxRect.right
  ) {
    hide();
    return;
  }
  const width = menu.offsetWidth || 96;
  const height = menu.offsetHeight || 36;
  const anchorTop = Math.max(rect.top, boxRect.top);
  const anchorBottom = Math.min(rect.bottom, boxRect.bottom);
  const anchorLeft = Math.max(rect.left, boxRect.left);
  const anchorRight = Math.min(rect.right, boxRect.right);

  let top = anchorTop - height - menuGap;
  placement.value = "top";
  if (top < Math.max(viewportMargin, boxRect.top)) {
    top = Math.min(anchorBottom + menuGap, window.innerHeight - height - viewportMargin);
    placement.value = "bottom";
  }
  const centered = anchorLeft + (anchorRight - anchorLeft) / 2 - width / 2;
  position.left = Math.round(Math.min(Math.max(centered, viewportMargin), window.innerWidth - width - viewportMargin));
  position.top = Math.round(top);
}

function schedulePlace() {
  if (!current.value || placeFrame !== null) return;
  placeFrame = requestAnimationFrame(place);
}

function hide() {
  current.value = null;
  if (placeFrame !== null) {
    cancelAnimationFrame(placeFrame);
    placeFrame = null;
  }
  if (refreshFrame !== null) {
    cancelAnimationFrame(refreshFrame);
    refreshFrame = null;
  }
}

async function refresh() {
  refreshFrame = null;
  const next = readSelection();
  if (!next) {
    hide();
    return;
  }
  current.value = next;
  await nextTick();
  place();
}

function scheduleRefresh() {
  if (refreshFrame !== null) cancelAnimationFrame(refreshFrame);
  refreshFrame = requestAnimationFrame(() => void refresh());
}

function insideMenu(target: EventTarget | null): boolean {
  return target instanceof Node && Boolean(menuRef.value?.contains(target));
}

function onPointerUp(event: PointerEvent) {
  if (insideMenu(event.target)) return;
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
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed) {
    if (current.value) hide();
  }
}

function triggerQuote() {
  const active = current.value;
  if (!active) return;
  hide();
  window.getSelection()?.removeAllRanges();
  emit("quote", active.item);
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
  document.removeEventListener("pointerup", onPointerUp);
  document.removeEventListener("keyup", onKeyUp);
  document.removeEventListener("keydown", onKeyDown, true);
  document.removeEventListener("selectionchange", onSelectionChange);
  window.removeEventListener("scroll", schedulePlace, true);
  window.removeEventListener("resize", schedulePlace);
});
</script>

<style lang="scss" scoped>
.harnessSelectionQuoteMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .quoteReplyAction {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
    }

    &:active {
      background: var(--uiFillStrong);
      transform: scale(0.96);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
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
  transform: translateY(4px) scale(0.96);
}

.harnessSelectionQuoteMenu[data-placement="bottom"].harnessQuotePop-enter-from,
.harnessSelectionQuoteMenu[data-placement="bottom"].harnessQuotePop-leave-to {
  transform: translateY(-4px) scale(0.96);
}

@media (prefers-reduced-motion: reduce) {
  .harnessSelectionQuoteMenu .quoteReplyAction,
  .harnessQuotePop-enter-active,
  .harnessQuotePop-leave-active {
    transition: none;
  }
}
</style>

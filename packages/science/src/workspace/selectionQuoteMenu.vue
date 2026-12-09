<template>
  <teleport to="body">
    <transition name="sciToolbar">
      <div
        v-if="current"
        ref="menuRef"
        class="selectionQuoteMenu"
        role="dialog"
        aria-label="划词引用回复气泡"
        data-coda-floating-surface="1"
        :data-placement="placement"
        :style="{ left: `${position.left}px`, top: `${position.top}px` }"
        @pointerdown.stop="onMenuPointerDown"
        @mousedown.stop
        @focusout="onMenuFocusOut">
        <div class="quoteBubbleHead">
          <div class="quoteBubbleExcerpt" :title="current.quote.text" @click="focusReplyInput">
            <span class="quoteExcerptBar" aria-hidden="true" />
            <span class="quoteExcerptText">{{ excerptPreview }}</span>
          </div>
          <div class="quoteQuickActions" role="toolbar" aria-label="快捷学术操作">
            <button type="button" class="quoteAction" aria-label="解释" @mousedown.prevent @click="run('explain')">
              <icon-bulb :size="14" aria-hidden="true" />
              <span class="quoteTooltip" aria-hidden="true">解释</span>
            </button>
            <button type="button" class="quoteAction" aria-label="翻译" @mousedown.prevent @click="run('translate')">
              <icon-language :size="14" aria-hidden="true" />
              <span class="quoteTooltip" aria-hidden="true">翻译</span>
            </button>
            <button type="button" class="quoteAction" aria-label="存为知识卡" @mousedown.prevent @click="run('saveCard')">
              <icon-bookmark-plus :size="14" aria-hidden="true" />
              <span class="quoteTooltip" aria-hidden="true">存为知识卡</span>
            </button>
            <button
              v-if="current.quote.kind !== 'manuscript'"
              type="button"
              class="quoteAction accent"
              aria-label="插入文稿"
              @mousedown.prevent
              @click="run('insertManuscript')">
              <icon-file-plus :size="14" aria-hidden="true" />
              <span class="quoteTooltip" aria-hidden="true">插入文稿</span>
            </button>
          </div>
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
import { IconBookmarkPlus, IconBulb, IconFilePlus, IconLanguage, IconMessageCirclePlus } from "@tabler/icons-vue";
import { normalizeQuoteText, type ScienceQuote, type ScienceQuoteAction, type ScienceQuoteKind } from "../quote";

// 可划词区域在 DOM 上声明 data-quote-kind / data-quote-title，可选 data-quote-path / data-quote-slug；
// 文献分页区块另带 data-paper-page。选区首尾必须落在同一个区域内；带 data-quote-skip 的界面标签与按钮文字不计入引用。
// 视觉与交互对齐 Harness 内联引用回复气泡：直接在选中处输入一一对应回复并添加到输入框引用列表，右上保留学术快捷操作。
const props = defineProps<{
  root?: HTMLElement;
  active?: boolean;
  contextKey?: string;
}>();
const emit = defineEmits<{
  action: [action: ScienceQuoteAction, quote: ScienceQuote, done?: (accepted: boolean) => void];
}>();

type ActiveSelection = { quote: ScienceQuote; range: Range; zone: HTMLElement };

const quoteKinds = new Set<ScienceQuoteKind>(["paper", "knowledge", "manuscript", "reply"]);
const anchorHighlightName = "coda-science-quote-anchor";
const menuGap = 10;
const viewportMargin = 8;

const current = shallowRef<ActiveSelection | null>(null);
const menuRef = ref<HTMLElement>();
const inputRef = ref<HTMLTextAreaElement>();
const replyText = ref("");
const editing = ref(false);
const position = reactive({ left: 0, top: 0 });
const placement = ref<"top" | "bottom">("top");
let frame: number | null = null;
let refreshFrame: number | null = null;
let blurFrame: number | null = null;
let interacting = false;
let committing = false;

const excerptPreview = computed(() => current.value?.quote.text.replace(/\s+/g, " ").trim() ?? "");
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
    // 浏览器不支持 Custom Highlight 时静默退回。
  }
}

function elementOf(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement;
}

function zoneOf(node: Node): HTMLElement | null {
  return elementOf(node)?.closest<HTMLElement>("[data-quote-kind]") ?? null;
}

function isEditableNode(node: Node): boolean {
  return Boolean(elementOf(node)?.closest("input, textarea, [contenteditable='true']"));
}

function pageOf(node: Node): number | undefined {
  const page = Number(elementOf(node)?.closest<HTMLElement>("[data-paper-page]")?.dataset.paperPage);
  return Number.isInteger(page) && page > 0 ? page : undefined;
}

// 公式还原为 KaTeX 源码，避免选中渲染结果时 MathML 与 HTML 两份文字叠在一起；
// 借离屏节点的 innerText 保留段落与列表的换行。
function rangeText(range: Range): string {
  const fragment = range.cloneContents();
  for (const skipped of fragment.querySelectorAll("[data-quote-skip], button")) skipped.remove();
  for (const katex of fragment.querySelectorAll(".katex")) {
    const tex = katex.querySelector('annotation[encoding="application/x-tex"]')?.textContent?.trim();
    const display = Boolean(katex.closest(".katex-display"));
    const fallback = katex.querySelector(".katex-html")?.textContent ?? "";
    katex.replaceWith(tex ? (display ? `\n$$${tex}$$\n` : `$${tex}$`) : fallback);
  }
  for (const hidden of fragment.querySelectorAll(".katex-mathml")) hidden.remove();
  const box = document.createElement("div");
  box.style.cssText = "position:fixed;left:-10000px;top:0;width:640px;white-space:pre-wrap;opacity:0;pointer-events:none;";
  box.append(fragment);
  document.body.append(box);
  const text = box.innerText;
  box.remove();
  return text;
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
  if (props.active === false || !isRootVisible(props.root)) return null;
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.rangeCount) return null;
  const range = selection.getRangeAt(0);
  if (isEditableNode(range.startContainer) || isEditableNode(range.endContainer)) return null;
  const zone = zoneOf(range.startContainer);
  if (!zone || zone !== zoneOf(range.endContainer) || !props.root.contains(zone) || !zone.getClientRects().length) return null;
  // 选区整体落在页码徽标、空状态说明等界面标签里时不算引用。
  if (elementOf(range.commonAncestorContainer)?.closest("[data-quote-skip]")) return null;
  const kind = zone.dataset.quoteKind as ScienceQuoteKind;
  if (!quoteKinds.has(kind)) return null;
  const { text, truncated } = normalizeQuoteText(rangeText(range));
  if (!text) return null;
  const page = kind === "paper" ? pageOf(range.startContainer) : undefined;
  const pageEnd = page ? pageOf(range.endContainer) : undefined;
  return {
    zone,
    range: range.cloneRange(),
    quote: {
      text,
      kind,
      title: zone.dataset.quoteTitle || "未命名",
      path: zone.dataset.quotePath || undefined,
      paperSlug: zone.dataset.quoteSlug || undefined,
      sourceMessageId: zone.dataset.quoteMessageId || undefined,
      page,
      pageEnd: pageEnd && pageEnd !== page ? pageEnd : undefined,
      truncated: truncated || undefined,
    },
  };
}

function place() {
  frame = null;
  const active = current.value;
  const menu = menuRef.value;
  if (!active || !menu) return;
  if (
    props.active === false
    || !isRootVisible(props.root)
    || !active.zone.isConnected
    || !active.range.startContainer.isConnected
    || !active.range.endContainer.isConnected
  ) {
    hide();
    return;
  }
  const rect = active.range.getBoundingClientRect();
  const zoneRect = active.zone.getBoundingClientRect();
  const outOfView = (!rect.width && !rect.height) || rect.bottom < zoneRect.top || rect.top > zoneRect.bottom;
  if (outOfView && !replyText.value.trim()) {
    hide();
    return;
  }
  const width = menu.offsetWidth || 360;
  const height = menu.offsetHeight || 86;
  const anchorTop = Math.min(Math.max(rect.top, zoneRect.top), zoneRect.bottom);
  const anchorBottom = Math.max(Math.min(rect.bottom, zoneRect.bottom), zoneRect.top);
  let top = anchorTop - height - menuGap;
  placement.value = "top";
  if (top < viewportMargin) {
    top = Math.min(anchorBottom + menuGap, window.innerHeight - height - viewportMargin);
    placement.value = "bottom";
  }
  const centered = rect.left + rect.width / 2 - width / 2;
  position.left = Math.round(Math.min(Math.max(centered, viewportMargin), window.innerWidth - width - viewportMargin));
  position.top = Math.round(Math.max(viewportMargin, top));
}

function schedulePlace() {
  if (!current.value || frame !== null) return;
  frame = requestAnimationFrame(place);
}

function hide() {
  current.value = null;
  replyText.value = "";
  editing.value = false;
  interacting = false;
  committing = false;
  setAnchorHighlight(null);
  if (frame !== null) {
    cancelAnimationFrame(frame);
    frame = null;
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

function resetInputHeight() {
  const el = inputRef.value;
  if (!el) return;
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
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

function insideMenu(target: EventTarget | null) {
  return target instanceof Node && Boolean(menuRef.value?.contains(target));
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
  // 等浏览器把双击、三击或拖拽的选区落定后再读取。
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
  // 只收起气泡，不连带关闭窄屏抽屉。
  event.preventDefault();
  event.stopPropagation();
  hide();
}

function onSelectionChange() {
  if (editing.value || interacting || insideMenu(document.activeElement)) return;
  if (current.value && window.getSelection()?.isCollapsed) hide();
}

function commitQuote() {
  const active = current.value;
  if (!active || committing) return;
  const cleanComment = replyText.value.trim();
  const quote: ScienceQuote = cleanComment ? { ...active.quote, comment: cleanComment } : { ...active.quote };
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
  emit("action", "ask", quote, finish);
}

function run(action: ScienceQuoteAction) {
  const active = current.value;
  if (!active) return;
  hide();
  window.getSelection()?.removeAllRanges();
  emit("action", action, active.quote);
}

watch(
  () => [props.active, props.root, props.contextKey] as const,
  ([active], prev) => {
    if (active === false || (prev && prev[2] !== props.contextKey)) hide();
  },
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

<style scoped lang="scss">
:global(::highlight(coda-science-quote-anchor)) {
  background-color: color-mix(in srgb, var(--uiBrand) 26%, transparent);
}

.selectionQuoteMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: min(380px, calc(100vw - 16px));
  padding: var(--uiSpace10) var(--uiSpace12);
  box-sizing: border-box;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .quoteBubbleHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .quoteBubbleExcerpt {
      display: flex;
      flex: 1;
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

    .quoteQuickActions {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace2);

      .quoteAction {
        position: relative;
        display: grid;
        place-items: center;
        width: 24px;
        height: 24px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        font: inherit;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        .quoteTooltip {
          position: absolute;
          left: 50%;
          bottom: calc(100% + 8px);
          z-index: 2;
          padding: 3px var(--uiSpace8);
          border-radius: var(--uiRadiusSm);
          background: var(--uiInverseSurface, var(--uiTextPrimary));
          color: var(--uiInverseText, var(--uiBgCanvas));
          font-size: var(--uiFontCaption);
          line-height: 1.3;
          font-weight: 500;
          white-space: nowrap;
          pointer-events: none;
          opacity: 0;
          transform: translate(-50%, 3px);
          transition:
            opacity var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationFast) var(--uiEaseStandard);
        }

        &:hover,
        &:focus-visible {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);

          .quoteTooltip {
            opacity: 1;
            transform: translate(-50%, 0);
          }
        }

        &.accent {
          color: var(--uiBrandText);

          &:hover,
          &:focus-visible {
            background: var(--uiBrandTint);
          }
        }

        &:active {
          background: var(--uiFillStrong);
          transform: scale(0.94);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
        }
      }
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

  &[data-placement="bottom"] .quoteBubbleHead .quoteQuickActions .quoteAction {
    .quoteTooltip {
      bottom: auto;
      top: calc(100% + 8px);
      transform: translate(-50%, -3px);
    }

    &:hover .quoteTooltip,
    &:focus-visible .quoteTooltip {
      transform: translate(-50%, 0);
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .selectionQuoteMenu {
    .quoteBubbleHead .quoteQuickActions .quoteAction,
    .quoteBubbleInputRow .quoteCommitBtn {
      transition: none;
    }
  }
}
</style>

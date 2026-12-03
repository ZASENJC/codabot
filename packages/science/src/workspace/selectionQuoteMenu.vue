<template>
  <teleport to="body">
    <transition name="sciToolbar">
      <div
        v-if="current"
        ref="menuRef"
        class="selectionQuoteMenu"
        role="toolbar"
        aria-label="划词操作"
        :data-placement="placement"
        :style="{ left: `${position.left}px`, top: `${position.top}px` }"
        @pointerdown.prevent
        @mousedown.prevent>
      <button type="button" class="quoteAction" aria-label="引用提问" @click="run('ask')">
        <icon-quote :size="15" aria-hidden="true" />
        <span class="quoteTooltip" aria-hidden="true">引用提问</span>
      </button>
      <button type="button" class="quoteAction" aria-label="解释" @click="run('explain')">
        <icon-bulb :size="15" aria-hidden="true" />
        <span class="quoteTooltip" aria-hidden="true">解释</span>
      </button>
      <button type="button" class="quoteAction" aria-label="翻译" @click="run('translate')">
        <icon-language :size="15" aria-hidden="true" />
        <span class="quoteTooltip" aria-hidden="true">翻译</span>
      </button>
      <button type="button" class="quoteAction" aria-label="存为知识卡" @click="run('saveCard')">
        <icon-bookmark-plus :size="15" aria-hidden="true" />
        <span class="quoteTooltip" aria-hidden="true">存为知识卡</span>
      </button>
      <button v-if="current.quote.kind !== 'manuscript'" type="button" class="quoteAction accent" aria-label="插入文稿" @click="run('insertManuscript')">
        <icon-file-plus :size="15" aria-hidden="true" />
        <span class="quoteTooltip" aria-hidden="true">插入文稿</span>
      </button>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef } from "vue";
import { IconBookmarkPlus, IconBulb, IconFilePlus, IconLanguage, IconQuote } from "@tabler/icons-vue";
import { normalizeQuoteText, type ScienceQuote, type ScienceQuoteAction, type ScienceQuoteKind } from "../quote";

// 可划词区域在 DOM 上声明 data-quote-kind / data-quote-title，可选 data-quote-path / data-quote-slug；
// 文献分页区块另带 data-paper-page。选区首尾必须落在同一个区域内；带 data-quote-skip 的界面标签与按钮文字不计入引用。
const props = defineProps<{ root?: HTMLElement }>();
const emit = defineEmits<{ action: [action: ScienceQuoteAction, quote: ScienceQuote] }>();

type ActiveSelection = { quote: ScienceQuote; range: Range; zone: HTMLElement };

const quoteKinds = new Set<ScienceQuoteKind>(["paper", "knowledge", "manuscript", "reply"]);
const menuGap = 12;
const viewportMargin = 8;

const current = shallowRef<ActiveSelection | null>(null);
const menuRef = ref<HTMLElement>();
const position = reactive({ left: 0, top: 0 });
const placement = ref<"top" | "bottom">("top");
let frame: number | null = null;

function elementOf(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement;
}

function zoneOf(node: Node): HTMLElement | null {
  return elementOf(node)?.closest<HTMLElement>("[data-quote-kind]") ?? null;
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

function readSelection(): ActiveSelection | null {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.rangeCount) return null;
  const range = selection.getRangeAt(0);
  const zone = zoneOf(range.startContainer);
  if (!zone || zone !== zoneOf(range.endContainer) || !props.root?.contains(zone)) return null;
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
  const rect = active.range.getBoundingClientRect();
  const zoneRect = active.zone.getBoundingClientRect();
  if ((!rect.width && !rect.height) || rect.bottom < zoneRect.top || rect.top > zoneRect.bottom) {
    hide();
    return;
  }
  const width = menu.offsetWidth;
  const height = menu.offsetHeight;
  const anchorTop = Math.max(rect.top, zoneRect.top);
  const anchorBottom = Math.min(rect.bottom, zoneRect.bottom);
  let top = anchorTop - height - menuGap;
  placement.value = "top";
  if (top < viewportMargin) {
    top = Math.min(anchorBottom + menuGap, window.innerHeight - height - viewportMargin);
    placement.value = "bottom";
  }
  const centered = rect.left + rect.width / 2 - width / 2;
  position.left = Math.round(Math.min(Math.max(centered, viewportMargin), window.innerWidth - width - viewportMargin));
  position.top = Math.round(top);
}

function schedulePlace() {
  if (!current.value || frame !== null) return;
  frame = requestAnimationFrame(place);
}

function hide() {
  current.value = null;
  if (frame !== null) {
    cancelAnimationFrame(frame);
    frame = null;
  }
}

async function refresh() {
  const next = readSelection();
  if (!next) {
    hide();
    return;
  }
  current.value = next;
  await nextTick();
  place();
}

function insideMenu(target: EventTarget | null) {
  return target instanceof Node && Boolean(menuRef.value?.contains(target));
}

function onPointerUp(event: PointerEvent) {
  if (insideMenu(event.target)) return;
  // 等浏览器把双击、三击或拖拽的选区落定后再读取。
  requestAnimationFrame(() => void refresh());
}

function onKeyUp(event: KeyboardEvent) {
  if (insideMenu(event.target)) return;
  if (event.shiftKey || event.key === "Shift" || ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "a")) {
    void refresh();
  }
}

function onKeyDown(event: KeyboardEvent) {
  if (event.key !== "Escape" || !current.value) return;
  // 只收起工具条，不连带关闭窄屏抽屉。
  event.stopPropagation();
  hide();
}

function onSelectionChange() {
  if (current.value && window.getSelection()?.isCollapsed) hide();
}

function run(action: ScienceQuoteAction) {
  const active = current.value;
  if (!active) return;
  hide();
  window.getSelection()?.removeAllRanges();
  emit("action", action, active.quote);
}

onMounted(() => {
  document.addEventListener("pointerup", onPointerUp);
  document.addEventListener("keyup", onKeyUp);
  document.addEventListener("keydown", onKeyDown);
  document.addEventListener("selectionchange", onSelectionChange);
  window.addEventListener("scroll", schedulePlace, true);
  window.addEventListener("resize", schedulePlace);
});

onBeforeUnmount(() => {
  hide();
  document.removeEventListener("pointerup", onPointerUp);
  document.removeEventListener("keyup", onKeyUp);
  document.removeEventListener("keydown", onKeyDown);
  document.removeEventListener("selectionchange", onSelectionChange);
  window.removeEventListener("scroll", schedulePlace, true);
  window.removeEventListener("resize", schedulePlace);
});
</script>

<style scoped lang="scss">
.selectionQuoteMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);

  .quoteAction {
    position: relative;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationFast) var(--uiEaseStandard);

    .quoteTooltip {
      position: absolute;
      left: 50%;
      bottom: calc(100% + 8px);
      z-index: 2;
      padding: 3px var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiTextPrimary);
      color: var(--uiBgCanvas);
      font-size: var(--uiFontCaption);
      line-height: 1.3;
      font-weight: 500;
      white-space: nowrap;
      pointer-events: none;
      opacity: 0;
      transform: translate(-50%, 3px);
      box-shadow: var(--uiShadowFloat);
      transition:
        opacity var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover,
    &:focus-visible {
      background: var(--uiFillDefault);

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
      transform: scale(0.95);
    }

    &:focus-visible {
      outline: none;
      box-shadow: 0 0 0 2px var(--uiBrandTintStrong);
    }
  }

  &[data-placement="bottom"] .quoteAction {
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
  .selectionQuoteMenu .quoteAction {
    transition: none;
  }
}
</style>

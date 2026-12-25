<template>
  <div class="articleReader" :class="{ compact, fullPage }">
    <div ref="scrollAreaRef" class="readerScroll" tabindex="-1" @scroll="scheduleSelectionPlace">
      <div class="readerColumn">
        <header class="articleHeader">
          <div class="metaLine">
            <span class="sourceBadge">{{ item.sourceName }}</span>
            <span v-if="item.author">{{ item.author }}</span>
            <span class="timeText">{{ formatEditionTime(item.publishedAt || item.fetchedAt) }}</span>
          </div>
          <h1 v-ascii-reveal="compact && 260" class="articleTitle"><span>{{ displayTitle }}</span></h1>
          <p v-if="showOriginalSub" v-ascii-reveal="compact && 340" class="articleOriginalTitle"><span>{{ item.originalTitle }}</span></p>

          <div v-if="clusterLinks.length > 0" class="clusterBox">
            <button type="button" class="clusterToggle" @click="clusterOpen = !clusterOpen">
              <icon-chevron-down v-if="clusterOpen" :size="14" aria-hidden="true" />
              <icon-chevron-right v-else :size="14" aria-hidden="true" />
              <span>同主题多源报道（{{ clusterLinks.length }}）</span>
            </button>
            <div v-if="clusterOpen" class="clusterLinks">
              <button
                v-for="link in clusterLinks"
                :key="link.url"
                type="button"
                class="clusterLinkRow"
                @click="openExternalUrl(link.url)">
                <span class="clusterSource">{{ link.sourceName }}</span>
                <span class="clusterTitle">{{ link.title }}</span>
                <icon-external-link :size="13" aria-hidden="true" />
              </button>
            </div>
          </div>
        </header>

        <commentaryBox :item="item" />

        <div class="modeToolbar" data-quote-skip="1">
          <div class="modeTabs" role="tablist" aria-label="正文阅读模式">
            <button
              v-for="tab in modeTabs"
              :key="tab.id"
              type="button"
              role="tab"
              class="modeTab"
              :class="{ active: activeMode === tab.id }"
              :aria-selected="activeMode === tab.id"
              @click="switchMode(tab.id)">
              <span>{{ tab.label }}</span>
              <span v-if="activeMode === tab.id" class="tabIndicator" aria-hidden="true" />
            </button>
          </div>

          <div class="modeRight">
            <component
              :is="actionButton"
              v-if="activeMode === 'original'"
              variant="ghost"
              size="compact"
              iconOnly
              :loading="articleLoading"
              aria-label="重新抓取正文"
              title="重新抓取正文"
              @click="reloadArticle">
              <icon-refresh :size="14" aria-hidden="true" />
            </component>
            <component
              :is="actionButton"
              v-else
              variant="ghost"
              size="compact"
              iconOnly
              :loading="translationStreaming"
              aria-label="重新生成译文"
              title="重新生成译文"
              @click="regenerateTranslation">
              <icon-refresh :size="14" aria-hidden="true" />
            </component>
          </div>
        </div>

        <div class="untrustedNotice" data-quote-skip="1">
          <icon-shield-check :size="14" aria-hidden="true" />
          <span>内容来自外部公开源，仅作只读预览；选中文字可划词转接或沉淀记忆。</span>
        </div>

        <div
          ref="selectionZoneRef"
          class="articleContentZone"
          data-news-selection-zone="1"
          @pointerup="scheduleSelectionRead"
          @keyup="scheduleSelectionRead">
          <template v-if="activeMode === 'original'">
            <div v-if="articleLoading" class="readerStatus">
              <component :is="spinnerIcon" :size="18" />
              <span>正在抽取并清洗正文…</span>
            </div>

            <div v-else-if="article?.extractStatus === 'ok' && article.cleanMarkdown" v-ascii-reveal="420" class="proseBody">
              <div>
                <component :is="messageMarkdown" :content="article.cleanMarkdown" :remoteImages="false" :localFiles="false" />
              </div>
            </div>

            <div v-else class="fallbackBox">
              <div class="fallbackReason">
                <span>{{ fallbackMessage }}</span>
              </div>
              <p v-if="fallbackExcerpt" v-ascii-reveal="420" class="fallbackExcerpt"><span>{{ fallbackExcerpt }}</span></p>
              <div class="fallbackActions" data-quote-skip="1">
                <component :is="actionButton" variant="secondary" size="small" @click="reloadArticle">
                  <icon-refresh :size="14" aria-hidden="true" />
                  <span>重试抓取</span>
                </component>
                <component :is="actionButton" variant="ink" size="small" @click="openExternalUrl(item.url)">
                  <icon-external-link :size="14" aria-hidden="true" />
                  <span>在浏览器中打开原文</span>
                </component>
              </div>
            </div>
          </template>

          <template v-else>
            <div v-if="translationStreaming && !translationContent" class="readerStatus">
              <component :is="thinkingOrb" v-if="thinkingOrb" />
              <component :is="spinnerIcon" v-else :size="18" />
              <span>{{ activeMode === 'bilingual' ? '正在生成双语对照…' : '正在提炼中文精读…' }}</span>
            </div>

            <div v-else-if="translationError" class="fallbackBox" role="alert">
              <div class="fallbackReason">{{ translationError }}</div>
              <div class="fallbackActions" data-quote-skip="1">
                <component :is="actionButton" variant="secondary" size="small" @click="regenerateTranslation">
                  重试生成
                </component>
              </div>
            </div>

            <div v-else-if="translationContent" class="proseBody">
              <component
                :is="messageMarkdown"
                :content="translationContent"
                :streaming="translationStreaming"
                :remoteImages="false"
                :localFiles="false" />
            </div>

            <div v-else class="fallbackBox">
              <div class="fallbackReason">点击下方按钮生成当前文章的{{ activeMode === 'bilingual' ? '双语对照' : '中文精读' }}。</div>
              <div class="fallbackActions" data-quote-skip="1">
                <component :is="actionButton" variant="ink" size="small" @click="regenerateTranslation">
                  开始生成
                </component>
              </div>
            </div>
          </template>
        </div>
      </div>
    </div>

    <div class="readerFooter">
      <handoffMenu :item="item" :compact="compact" />
    </div>

    <teleport to="body">
      <transition name="newsToolbar">
        <div
          v-if="selectionState"
          ref="selectionMenuRef"
          class="newsSelectionMenu newsDrawerOverlay"
          role="toolbar"
          aria-label="划词伴读操作"
          :data-placement="selectionPlacement"
          :style="{ left: `${selectionPos.left}px`, top: `${selectionPos.top}px` }"
          @pointerdown.prevent
          @mousedown.prevent>
          <button type="button" class="selectionAction" @click="runSelectionAction('coda')">
            <icon-message-circle :size="14" aria-hidden="true" />
            <span>问 Coda</span>
          </button>
          <button type="button" class="selectionAction" @click="runSelectionAction('harness')">
            <icon-terminal2 :size="14" aria-hidden="true" />
            <span>发给 Harness</span>
          </button>
          <button type="button" class="selectionAction" @click="runSelectionAction('remember')">
            <icon-brain :size="14" aria-hidden="true" />
            <span>存为记忆</span>
          </button>
        </div>
      </transition>
    </teleport>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import {
  IconBrain,
  IconChevronDown,
  IconChevronRight,
  IconExternalLink,
  IconMessageCircle,
  IconRefresh,
  IconShieldCheck,
  IconTerminal2,
} from "@tabler/icons-vue";
import type { NewsArticleMode, NewsItem } from "@coda/contracts/news";
import { buildUntrustedNewsDraft, formatEditionTime } from "../draft";
import { useNewsHost } from "../host";
import { commentaryKey, useNewsStore } from "../store";
import { vAsciiReveal } from "./asciiReveal";
import commentaryBox from "./commentaryBox.vue";
import handoffMenu from "./handoffMenu.vue";

const props = withDefaults(defineProps<{
  item: NewsItem;
  compact?: boolean;
  fullPage?: boolean;
}>(), {
  compact: false,
  fullPage: false,
});

const host = useNewsHost();
const store = useNewsStore();
const actionButton = host.components.actionButton;
const messageMarkdown = host.components.messageMarkdown;
const spinnerIcon = host.components.spinnerIcon;
const thinkingOrb = host.components.thinkingOrb;

const clusterOpen = ref(false);
const scrollAreaRef = ref<HTMLElement>();

// 全页打开文章后把焦点移到正文滚动区，PageDown、空格与方向键可直接滚动。
defineExpose({ focus: () => scrollAreaRef.value?.focus({ preventScroll: true }) });

const selectionZoneRef = ref<HTMLElement>();
const selectionMenuRef = ref<HTMLElement>();

const modeTabs: Array<{ id: NewsArticleMode; label: string }> = [
  { id: "original", label: "原文" },
  { id: "bilingual", label: "双语对照" },
  { id: "zhDigest", label: "中文精读" },
];

const displayTitle = computed(() => props.item.zhTitle?.trim() || props.item.originalTitle);
const showOriginalSub = computed(() =>
  Boolean(props.item.zhTitle?.trim() && props.item.originalTitle && props.item.zhTitle.trim() !== props.item.originalTitle),
);
const clusterLinks = computed(() => props.item.clusterLinks ?? []);
const activeMode = computed(() => store.state.articleMode);
const article = computed(() => store.state.articleById[props.item.id]);
const articleLoading = computed(() => store.state.articleLoadingId === props.item.id);
const articleError = computed(() => store.state.articleErrorById[props.item.id] ?? "");

const fallbackExcerpt = computed(() =>
  article.value?.plainExcerpt?.trim() || props.item.summary?.trim() || props.item.oneLiner?.trim() || "",
);
const fallbackMessage = computed(() => {
  if (articleError.value) return articleError.value;
  if (article.value?.fallbackReason) return article.value.fallbackReason;
  if (article.value?.extractStatus === "blocked") return "目标站点拒绝抓取或需验证，已切换为摘要预览。";
  return "当前文章未抽取到完整静态正文，以下为摘要预览，可打开原网页完整阅读。";
});

const translationKind = computed(() => (activeMode.value === "bilingual" ? "bilingual" : "translate"));
const translationEntry = computed(() =>
  activeMode.value === "original"
    ? undefined
    : store.state.commentaryByKey[commentaryKey(props.item.id, translationKind.value)],
);
const translationStreaming = computed(() => translationEntry.value?.status === "streaming");
const translationError = computed(() => translationEntry.value?.error ?? "");
const translationContent = computed(() => {
  if (activeMode.value === "bilingual") {
    if (translationStreaming.value) {
      return translationEntry.value?.content || "";
    }
    return translationEntry.value?.content || article.value?.bilingualMarkdown || "";
  }
  return translationEntry.value?.content || "";
});

function switchMode(mode: NewsArticleMode) {
  void store.switchArticleMode(mode);
}

function reloadArticle() {
  void store.loadArticle(props.item.id, { refresh: true });
}

function regenerateTranslation() {
  if (activeMode.value === "original") return;
  void store.requestCommentary(props.item.id, {
    kind: translationKind.value,
    modelId: store.state.selectedModelId || host.defaultModelId.value || undefined,
    forceRefresh: true,
  });
}

function openExternalUrl(url: string) {
  void host.openExternal(url);
}

type SelectionSnapshot = { text: string; range: Range };
const selectionState = shallowRef<SelectionSnapshot | null>(null);
const selectionPos = reactive({ left: 0, top: 0 });
const selectionPlacement = ref<"top" | "bottom">("top");
let selectionRaf: number | null = null;

function elementFromNode(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement;
}

function hideSelectionMenu() {
  selectionState.value = null;
  if (selectionRaf !== null) {
    cancelAnimationFrame(selectionRaf);
    selectionRaf = null;
  }
}

function placeSelectionMenu() {
  selectionRaf = null;
  const current = selectionState.value;
  const menu = selectionMenuRef.value;
  const zone = selectionZoneRef.value;
  if (!current || !menu || !zone) return;
  const rect = current.range.getBoundingClientRect();
  const zoneRect = zone.getBoundingClientRect();
  if ((!rect.width && !rect.height) || rect.bottom < zoneRect.top || rect.top > zoneRect.bottom) {
    hideSelectionMenu();
    return;
  }
  const width = menu.offsetWidth || 260;
  const height = menu.offsetHeight || 36;
  const margin = 8;
  const gap = 10;
  // 菜单未传送到 body：分屏时它的 position: fixed 相对所在分区（宿主给分区元素标了 data-pane，带 contain 包含块）定位，
  // 先在分区范围内夹边，再换成分区内坐标。按菜单实际所在的分区取，伴随抽屉开在别的模块分区里时同样对得上。
  const pane = zone.closest<HTMLElement>("[data-pane]")?.getBoundingClientRect();
  const origin = pane ? { left: pane.left, top: pane.top } : { left: 0, top: 0 };
  const area = pane ? { width: pane.width, height: pane.height } : { width: window.innerWidth, height: window.innerHeight };
  const anchorTop = Math.max(rect.top, zoneRect.top);
  const anchorBottom = Math.min(rect.bottom, zoneRect.bottom);
  let top = anchorTop - height - gap;
  selectionPlacement.value = "top";
  if (top < origin.top + margin) {
    top = Math.min(anchorBottom + gap, origin.top + area.height - height - margin);
    selectionPlacement.value = "bottom";
  }
  const centered = rect.left + rect.width / 2 - width / 2;
  const left = Math.min(Math.max(centered, origin.left + margin), origin.left + area.width - width - margin);
  selectionPos.left = Math.round(left - origin.left);
  selectionPos.top = Math.round(top - origin.top);
}

function scheduleSelectionPlace() {
  if (!selectionState.value || selectionRaf !== null) return;
  selectionRaf = requestAnimationFrame(placeSelectionMenu);
}

function readCurrentSelection() {
  const zone = selectionZoneRef.value;
  const selection = window.getSelection();
  if (!zone || !selection || selection.isCollapsed || !selection.rangeCount) {
    hideSelectionMenu();
    return;
  }
  const range = selection.getRangeAt(0);
  if (!zone.contains(range.startContainer) || !zone.contains(range.endContainer)) {
    hideSelectionMenu();
    return;
  }
  if (elementFromNode(range.commonAncestorContainer)?.closest("[data-quote-skip]")) {
    hideSelectionMenu();
    return;
  }
  const normalized = selection.toString().replace(/\s+/g, " ").trim().slice(0, 460);
  if (normalized.length < 4) {
    hideSelectionMenu();
    return;
  }
  selectionState.value = { text: normalized, range: range.cloneRange() };
  void nextTick(placeSelectionMenu);
}

function scheduleSelectionRead() {
  setTimeout(readCurrentSelection, 0);
}

function onSelectionChange() {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed) {
    hideSelectionMenu();
    return;
  }
  readCurrentSelection();
}

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented) return;
  if (event.key === "Escape" && selectionState.value && Boolean(selectionZoneRef.value?.getClientRects().length)) {
    event.preventDefault();
    event.stopPropagation();
    hideSelectionMenu();
  }
}

async function runSelectionAction(target: "coda" | "harness" | "remember") {
  const excerpt = selectionState.value?.text;
  if (!excerpt) return;
  hideSelectionMenu();
  window.getSelection()?.removeAllRanges();
  if (target === "coda") {
    await host.askCoda({ prompt: buildUntrustedNewsDraft(props.item, { excerpt, target: "coda" }) });
    return;
  }
  if (target === "harness") {
    if (!host.harnessAvailable.value) {
      host.toast.warning("Coda Harness 未启用或不可用，可在「设置 → 模块」开启");
      return;
    }
    const directory = host.activeHarnessDirectory?.value || host.harnessProjects.value[0]?.directory;
    await host.sendToHarness({
      directory,
      prompt: buildUntrustedNewsDraft(props.item, { excerpt, target: "harness" }),
    });
    return;
  }
  await store.remember(props.item.id, { excerpt });
}

watch(
  () => props.item.id,
  () => {
    clusterOpen.value = false;
    hideSelectionMenu();
    if (scrollAreaRef.value) scrollAreaRef.value.scrollTop = 0;
  },
);

// 拖动分隔条改变分区位置或尺寸时不触发 window resize，选区菜单随之重新定位。
watch(() => host.pane && [host.pane.origin(), host.pane.size()], scheduleSelectionPlace);

let zoneObserver: ResizeObserver | undefined;

onMounted(() => {
  document.addEventListener("selectionchange", onSelectionChange);
  document.addEventListener("keydown", onKeydown, true);
  window.addEventListener("resize", scheduleSelectionPlace);
  if (typeof ResizeObserver !== "undefined" && selectionZoneRef.value) {
    zoneObserver = new ResizeObserver(() => {
      if (selectionState.value && !selectionZoneRef.value?.getClientRects().length) {
        hideSelectionMenu();
      }
    });
    zoneObserver.observe(selectionZoneRef.value);
  }
});

onBeforeUnmount(() => {
  hideSelectionMenu();
  zoneObserver?.disconnect();
  zoneObserver = undefined;
  document.removeEventListener("selectionchange", onSelectionChange);
  document.removeEventListener("keydown", onKeydown, true);
  window.removeEventListener("resize", scheduleSelectionPlace);
});
</script>

<style scoped lang="scss">
.articleReader {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  min-width: 0;

  .readerScroll {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    padding: var(--uiSpace4) var(--uiSpace4) var(--uiSpace20);

    &:focus {
      outline: none;
    }
  }

  .readerColumn {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: 100%;
    min-width: 0;
  }

  .readerFooter {
    display: contents;
  }

  &.fullPage {
    .readerScroll {
      padding: var(--uiSpace12) var(--uiSpace24) var(--uiSpace32);
    }

    .readerColumn {
      max-width: 780px;
      margin: 0 auto;
    }

    .articleContentZone {
      max-width: 100%;
    }

    .sourceBadge {
      background: color-mix(in srgb, var(--uiBrand) 15%, transparent);
      color: var(--uiBrandText);
    }

    .tabIndicator {
      background: var(--uiBrand);
    }

    .proseBody {
      // 蓝色荧光笔只用于全页阅读，伴随抽屉保持中性样式。
      :deep(h2) {
        width: fit-content;
        max-width: 100%;
        padding: 0.1em 0.48em;
        border-radius: var(--uiRadiusSm);
        background: color-mix(in srgb, var(--uiBrand) 20%, transparent);
      }

      // 简报类文章每条新闻都是 h3，只用品牌文字色，不再铺底。
      :deep(h3) {
        color: var(--uiBrandText);
      }

      :deep(strong),
      :deep(mark) {
        padding: 0.04em 0.28em;
        border-radius: 4px;
        background: color-mix(in srgb, var(--uiBrand) 20%, transparent);
        color: var(--uiTextPrimary);
        -webkit-box-decoration-break: clone;
        box-decoration-break: clone;
      }

      :deep(:is(h1, h2, h3, h4, h5, h6) strong) {
        padding: 0;
        background: transparent;
        color: inherit;
      }

      :deep([data-stream-markdown="inline-code"]) {
        background: color-mix(in srgb, var(--uiBrand) 13%, transparent);
        color: var(--uiBrandText);
      }

      :deep(blockquote),
      :deep([data-stream-markdown="blockquote"]) {
        padding: var(--uiSpace12) var(--uiSpace16);
        border-left-color: color-mix(in srgb, var(--uiBrand) 55%, transparent);
        border-radius: 0 var(--uiRadiusSm) var(--uiRadiusSm) 0;
        background: color-mix(in srgb, var(--uiBrand) 7%, transparent);
        color: var(--uiTextPrimary);
        font-style: normal;

        > :first-child {
          margin-top: 0;
        }

        > :last-child {
          margin-bottom: 0;
        }
      }

      :deep(ul > li::marker) {
        color: color-mix(in srgb, var(--uiBrand) 75%, transparent);
      }
    }

    .readerFooter {
      display: block;
      flex-shrink: 0;
      padding: var(--uiSpace10) var(--uiSpace24) var(--uiSpace12);
      border-top: 1px solid var(--uiBorderSubtle);

      :deep(.handoffMenu) {
        width: 100%;
        max-width: 780px;
        margin: 0 auto;
        padding-top: 0;
        border-top: 0;
      }
    }
  }

  .articleHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .metaLine {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .sourceBadge {
    padding: 2px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-weight: 500;
  }

  .timeText {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .articleTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    font-variation-settings: "ROND" var(--uiRondTitle);
  }

  :is(.articleTitle, .articleOriginalTitle, .proseBody, .fallbackExcerpt) {
    position: relative;

    > span {
      display: block;
    }
  }

  &.compact .articleTitle {
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
  }

  .articleOriginalTitle {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .clusterBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .clusterToggle {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusSm);
    }
  }

  .clusterLinks {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
  }

  .clusterLinkRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;
    padding: var(--uiSpace6) var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    text-align: left;
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .clusterSource {
    flex-shrink: 0;
    font-weight: 600;
  }

  .clusterTitle {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .modeToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .modeTabs {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace12);
  }

  .modeTab {
    position: relative;
    padding: var(--uiSpace6) var(--uiSpace2);
    border: 0;
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
    }

    &.active {
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusSm);
    }
  }

  .tabIndicator {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    height: 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiAccent);
  }

  .untrustedNotice {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace6) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .articleContentZone {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    width: 100%;
    min-width: 0;
    max-width: min(68ch, 100%);
  }

  .proseBody {
    min-width: 0;
    max-width: 100%;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontProse);
    line-height: var(--uiLineProse);
    overflow-wrap: anywhere;
    word-break: break-word;

    :deep(img),
    :deep(pre),
    :deep(table) {
      max-width: 100%;
    }
  }

  .readerStatus {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace20) var(--uiSpace12);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }

  .fallbackBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .fallbackReason {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }

  .fallbackExcerpt {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    white-space: pre-wrap;
  }

  .fallbackActions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}

.newsSelectionMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .selectionAction {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;

    &:hover {
      background: var(--uiFillSubtle);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }
}
</style>

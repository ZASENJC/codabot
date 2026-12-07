<template>
  <teleport to="body">
    <transition name="sciPopover">
      <div
        v-if="visible && detail"
        ref="popoverRef"
        class="citationPopover"
        data-placement="bottom"
        role="dialog"
        aria-label="文献引文回看"
        :style="boxStyle"
        @mouseenter="emit('keepOpen')"
        @mouseleave="emit('scheduleClose')">
      <header class="popoverHead">
        <div class="headTitleRow">
          <span class="citeKeyBadge tabularNums">@{{ detail.citeKey }}</span>
          <span v-if="excerpt?.year" class="yearBadge tabularNums">{{ excerpt.year }}</span>
          <span v-if="excerpt?.venue" class="venueBadge" :title="excerpt.venue">{{ excerpt.venue }}</span>
        </div>
        <h4 class="paperTitle">{{ displayTitle }}</h4>
        <p v-if="authorsText" class="authorsLine">{{ authorsText }}</p>
      </header>

      <div class="locatorRow">
        <label class="locatorLabel" for="citationLocatorInput">页码/定位</label>
        <input
          id="citationLocatorInput"
          v-model="locatorDraft"
          type="text"
          class="locatorInput"
          placeholder="如 p. 12 或 pp. 12-14"
          @keydown.enter.prevent="applyLocator" />
        <button
          type="button"
          class="locatorSaveBtn"
          :disabled="locatorDraft.trim() === detail.locator.trim()"
          @click="applyLocator">
          更新
        </button>
      </div>

      <div class="excerptBody">
        <div v-if="loading" class="excerptState">
          <component :is="spinnerIcon" :size="14" class="spin" />
          <span>正在加载原文页摘录…</span>
        </div>
        <div v-else-if="loadError" class="excerptState error">{{ loadError }}</div>
        <template v-else-if="excerpt">
          <div class="excerptMeta">
            <span v-if="requestedPage" class="pagePill tabularNums">
              {{ excerpt.matchedPage ? `第 ${requestedPage} 页原文` : `未命中第 ${requestedPage} 页（回退摘要/首页）` }}
            </span>
            <span v-else class="pagePill">{{ excerpt.hasFulltext ? "全文首段摘录" : "题录摘要" }}</span>
            <span v-if="excerpt.totalPages > 0" class="totalPages tabularNums">共 {{ excerpt.totalPages }} 页</span>
          </div>
          <p class="excerptText">{{ excerpt.excerpt }}</p>
        </template>
      </div>

      <footer class="popoverFoot">
        <button
          v-if="resolvedSlug"
          type="button"
          class="openPaperBtn"
          @click="emit('openPaperPage', resolvedSlug, requestedPage)">
          <icon-book :size="13" aria-hidden="true" />
          <span>{{ requestedPage ? `在文献栏打开第 ${requestedPage} 页` : "在文献栏查看原文" }}</span>
          <icon-arrow-up-right :size="13" aria-hidden="true" />
        </button>
      </footer>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconArrowUpRight, IconBook } from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type SciencePaper, type SciencePaperExcerpt } from "../../../api";
import { parseCitationLocatorPages, type CitationHoverDetail } from "./citationExtension";
import { useScienceHost } from "../../../host";

const { components: { spinnerIcon } } = useScienceHost();

const props = defineProps<{
  visible: boolean;
  directory: string;
  detail: CitationHoverDetail | null;
  papers: readonly SciencePaper[];
}>();

const emit = defineEmits<{
  keepOpen: [];
  scheduleClose: [];
  updateLocator: [pos: number, locator: string];
  openPaperPage: [slug: string, page?: number];
}>();

const popoverRef = ref<HTMLElement>();
const loading = ref(false);
const loadError = ref("");
const excerpt = ref<SciencePaperExcerpt | null>(null);
const locatorDraft = ref("");
const cache = new Map<string, SciencePaperExcerpt>();

const matchedPaper = computed(() => {
  const key = props.detail?.citeKey.toLowerCase();
  if (!key) return null;
  return props.papers.find(p => p.citeKey?.toLowerCase() === key || p.slug.toLowerCase() === key) ?? null;
});

const requestedPages = computed(() => parseCitationLocatorPages(props.detail?.locator ?? ""));
const requestedPage = computed(() => requestedPages.value.page);
const resolvedSlug = computed(() => excerpt.value?.slug ?? matchedPaper.value?.slug ?? "");
const displayTitle = computed(() => excerpt.value?.title ?? matchedPaper.value?.title ?? `@${props.detail?.citeKey ?? ""}`);
const authorsText = computed(() => {
  const list = excerpt.value?.authors ?? matchedPaper.value?.authors ?? [];
  if (!list.length) return "";
  return list.length > 3 ? `${list.slice(0, 3).join(", ")} 等` : list.join(", ");
});

const boxStyle = computed(() => {
  const rect = props.detail?.rect;
  if (!rect || typeof window === "undefined") return {};
  const width = 360;
  const maxLeft = Math.max(12, window.innerWidth - width - 12);
  const left = Math.min(Math.max(12, rect.left), maxLeft);
  const showAbove = rect.bottom + 280 > window.innerHeight && rect.top > 240;
  const top = showAbove ? Math.max(12, rect.top - 260) : Math.min(window.innerHeight - 160, rect.bottom + 8);
  return { left: `${Math.round(left)}px`, top: `${Math.round(top)}px` };
});

let loadController: AbortController | undefined;
let requestSeq = 0;

onBeforeUnmount(() => {
  requestSeq += 1;
  loadController?.abort();
  loadController = undefined;
});

watch(
  () => [props.visible, props.directory, props.detail?.citeKey, props.detail?.locator] as const,
  async ([visible, dir, citeKey, locator]) => {
    const seq = ++requestSeq;
    loadController?.abort();
    loadController = undefined;
    locatorDraft.value = locator ?? "";
    if (!visible || !dir || !citeKey) {
      loading.value = false;
      return;
    }
    const { page, pageEnd } = parseCitationLocatorPages(locator ?? "");
    const cacheKey = `${dir}::${citeKey.toLowerCase()}::${page ?? 0}::${pageEnd ?? 0}`;
    const cached = cache.get(cacheKey);
    if (cached) {
      excerpt.value = cached;
      loadError.value = "";
      loading.value = false;
      return;
    }

    const ctrl = new AbortController();
    loadController = ctrl;
    excerpt.value = null;
    loading.value = true;
    loadError.value = "";
    try {
      const res = await scienceApi.getPaperExcerpt(
        dir,
        { citeKey, page, pageEnd },
        ctrl.signal,
      );
      cache.set(cacheKey, res);
      if (seq !== requestSeq || !props.visible || props.directory !== dir) return;
      const curKey = props.detail?.citeKey?.toLowerCase();
      const curPages = parseCitationLocatorPages(props.detail?.locator ?? "");
      if (
        curKey !== citeKey.toLowerCase()
        || curPages.page !== page
        || curPages.pageEnd !== pageEnd
      ) {
        return;
      }
      excerpt.value = res;
    } catch (err) {
      if (seq !== requestSeq || (err as { name?: string })?.name === "AbortError") return;
      loadError.value = scienceErrorMessage(err, "加载文献页摘录失败");
    } finally {
      if (seq === requestSeq) {
        loading.value = false;
      }
    }
  },
  { immediate: true },
);

function applyLocator() {
  if (!props.detail) return;
  emit("updateLocator", props.detail.pos, locatorDraft.value.trim());
}
</script>

<style scoped lang="scss">
.citationPopover {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: 360px;
  max-width: calc(100vw - var(--uiSpace24));
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowModal);
  color: var(--uiTextPrimary);

  .popoverHead {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);

    .headTitleRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace4);

      .citeKeyBadge {
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
      }

      .yearBadge,
      .venueBadge {
        max-width: 180px;
        overflow: hidden;
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .paperTitle {
      margin: 0;
      font-family: var(--uiFontSerif);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 600;
    }

    .authorsLine {
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
    }
  }

  .locatorRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace4) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    .locatorLabel {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    .locatorInput {
      flex: 1;
      min-width: 0;
      height: 24px;
      padding: 0 var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      outline: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      // 与 textInput 一致：无描边，聚焦只换底板（D64）。
      &:focus {
        background: var(--uiInputFocusBg);
      }
    }

    .locatorSaveBtn {
      height: 24px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;

      &:disabled {
        opacity: 0.45;
        cursor: default;
      }

      &:hover:not(:disabled) {
        background: var(--uiBrandContainer);
      }
    }
  }

  .excerptBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    max-height: 180px;
    overflow-y: auto;
    padding: var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgSurface);
    border: 1px solid var(--uiBorderSubtle);

    .excerptState {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);

      &.error {
        color: var(--uiDangerText);
      }
    }

    .excerptMeta {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6);

      .pagePill {
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 500;
      }

      .totalPages {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
      }
    }

    .excerptText {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }
  }

  .popoverFoot {
    display: flex;
    justify-content: flex-end;

    .openPaperBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 28px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: var(--uiBrandContainer);
      }

      &:active {
        transform: scale(0.96);
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }

  .spin {
    animation: citationSpin 0.9s linear infinite;
  }
}

@keyframes citationSpin {
  to { transform: rotate(360deg); }
}
</style>

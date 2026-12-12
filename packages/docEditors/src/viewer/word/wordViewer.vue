<template>
  <docShell
    :title="displayTitle"
    :readOnly="true"
    :showUndoRedo="false"
    :showSave="false"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :defaultRightOpen="false"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <div class="wordViewerBar">
        <span class="wordBadge">{{ formatBadge }}</span>
        <span class="wordCountMeta">{{ blocks.length }} / {{ totalBlocks }} 块</span>
        <button
          type="button"
          class="wvBtn"
          :class="{ active: viewMode === 'paper' }"
          @click="viewMode = viewMode === 'paper' ? 'flow' : 'paper'"
        >
          {{ viewMode === "paper" ? "纸张宽度" : "流式宽度" }}
        </button>
        <div class="wvSearchBox">
          <input
            v-model="searchQuery"
            type="search"
            class="wvSearchInput"
            placeholder="检索正文…"
            aria-label="检索 Word 文档"
            @keydown.enter.prevent="runSearch"
          />
          <span v-if="searchHitIds.size > 0" class="wvSearchCount">{{ searchHitIds.size }} 处</span>
        </div>
      </div>
    </template>

    <template #rightSidebar>
      <div class="wordViewerSidebar">
        <h4 class="sidebarHeading">文档大纲</h4>
        <ul v-if="outline.length" class="outlineList">
          <li v-for="item in outline" :key="item.blockId">
            <button
              type="button"
              class="outlineBtn"
              :style="{ paddingLeft: `${(item.level - 1) * 12 + 8}px` }"
              @click="scrollToBlock(item.blockId)"
            >
              {{ item.title }}
            </button>
          </li>
        </ul>
        <p v-else class="sidebarEmpty">暂无标题大纲</p>

        <template v-if="comments.length">
          <h4 class="sidebarHeading">批注（{{ comments.length }}）</h4>
          <ul class="commentList">
            <li v-for="thread in comments" :key="thread.id" class="commentItem" :class="{ resolved: thread.resolved }">
              <div class="commentHead">
                <strong>{{ thread.root.author || "作者" }}</strong>
                <span v-if="thread.resolved" class="resolvedBadge">已解决</span>
              </div>
              <p class="commentText">{{ thread.root.text }}</p>
              <div v-for="rep in thread.replies" :key="rep.id" class="commentReply">
                <strong>{{ rep.author || "回复" }}：</strong>{{ rep.text }}
              </div>
            </li>
          </ul>
        </template>
      </div>
    </template>

    <div ref="stageRef" class="wordViewerStage" :data-mode="viewMode">
      <div v-if="loadError" class="wvState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="wvBtn" @click="openAndLoad">重试</button>
      </div>
      <div v-else-if="loading && !blocks.length" class="wvState">正在加载 Word 文档…</div>
      <article v-else class="wordSheet" :style="sheetWidthStyle">
        <div v-if="roundtripBlockers.length" class="wvNoticeBanner" role="note">
          文档包含只读保护内容：{{ roundtripBlockers.join("、") }}
        </div>
        <template v-for="(blk, index) in blocks" :key="blk.id">
          <component
            :is="headingTag(blk)"
            v-if="blk.type === 'paragraph'"
            :data-block-id="blk.id"
            :data-block-index="index"
            class="wvPara"
            :class="{ hit: searchHitIds.has(blk.id), listPara: Boolean(blk.listInfo) }"
            :style="paragraphStyle(blk)"
          >
            <span v-if="blk.listInfo" class="listBullet" aria-hidden="true">
              {{ listMarkerFor(blk.id, blk.listInfo.ordered) }}
            </span>
            <template v-for="(inl, i) in blk.inlines" :key="i">
              <span v-if="inl.type === 'run'" :style="runInlineStyle(inl.style)">{{ inl.text }}</span>
              <a
                v-else-if="inl.type === 'hyperlink'"
                class="wvLink"
                :href="safeHref(inl.href)"
                target="_blank"
                rel="noopener noreferrer"
              >
                {{ inlinePlainText(inl.children) }}
              </a>
              <img
                v-else-if="inl.type === 'image' && assetUrls[inl.assetId]"
                class="wvImage"
                :src="assetUrls[inl.assetId]"
                :alt="inl.alt || '图片'"
                :style="imageStyle(inl.widthEmu, inl.heightEmu)"
              />
              <ins v-else-if="inl.type === 'revisionIns'" class="wvIns" :title="`${inl.author} 插入`">
                {{ inlinePlainText(inl.children) }}
              </ins>
              <del v-else-if="inl.type === 'revisionDel'" class="wvDel" :title="`${inl.author} 删除`">
                {{ inlinePlainText(inl.children) }}
              </del>
              <br v-else-if="inl.type === 'lineBreak'" />
              <span v-else-if="inl.type === 'tab'" class="wvTab">&emsp;</span>
            </template>
          </component>

          <div v-else-if="blk.type === 'table'" :data-block-id="blk.id" :data-block-index="index" class="wvTableWrap">
            <table class="wvTable">
              <tbody>
                <tr v-for="(row, rIdx) in blk.rows" :key="rIdx" :class="{ headerRow: row.isHeader }">
                  <template v-for="(cell, cIdx) in row.cells" :key="cIdx">
                    <td
                      v-if="cell.vMerge !== 'continue'"
                      :colspan="cell.gridSpan > 1 ? cell.gridSpan : undefined"
                      :rowspan="cellRowspan(blk.rows, rIdx, cIdx)"
                      :style="cell.shading ? { backgroundColor: `#${cell.shading}` } : undefined"
                    >
                      <p v-for="child in cell.blocks" :key="child.id" class="wvCellPara">
                        <template v-if="child.type === 'paragraph'">
                          <template v-for="(cinl, ci) in child.inlines" :key="ci">
                            <span v-if="cinl.type === 'run'" :style="runInlineStyle(cinl.style)">{{ cinl.text }}</span>
                            <a
                              v-else-if="cinl.type === 'hyperlink'"
                              class="wvLink"
                              :href="safeHref(cinl.href)"
                              target="_blank"
                              rel="noopener noreferrer"
                            >{{ inlinePlainText(cinl.children) }}</a>
                            <img
                              v-else-if="cinl.type === 'image' && assetUrls[cinl.assetId]"
                              class="wvImage"
                              :src="assetUrls[cinl.assetId]"
                              :alt="cinl.alt || '图片'"
                              :style="imageStyle(cinl.widthEmu, cinl.heightEmu)"
                            />
                            <br v-else-if="cinl.type === 'lineBreak'" />
                          </template>
                        </template>
                      </p>
                    </td>
                  </template>
                </tr>
              </tbody>
            </table>
          </div>

          <div v-else-if="blk.type === 'contentControl'" :data-block-id="blk.id" :data-block-index="index" class="wvSdtBox">
            <span v-if="blk.alias || blk.tag" class="wvSdtTag">{{ blk.alias || blk.tag }}</span>
            <p v-for="child in blk.children" :key="child.id" class="wvPara">
              {{ child.type === "paragraph" ? inlinePlainText(child.inlines) : "" }}
            </p>
          </div>

          <hr v-else-if="blk.type === 'pageBreak'" :data-block-id="blk.id" class="wvPageBreak" />

          <div v-else-if="blk.type === 'preservedOpaque'" :data-block-id="blk.id" :data-block-index="index" class="wvOpaqueCard">
            <span class="wvOpaqueBadge">只读保留块 · {{ blk.reason }}</span>
            <p v-if="blk.fallbackText" class="wvOpaqueFallback">{{ blk.fallbackText }}</p>
          </div>
        </template>

        <div v-if="hasMore" class="wvLoadMore">
          <button type="button" class="wvBtn" :disabled="loadingMore" @click="loadMoreBlocks">
            {{ loadingMore ? "正在加载…" : `加载后续内容（剩余 ${totalBlocks - blocks.length} 块）` }}
          </button>
        </div>
      </article>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import { docShell } from "../../core/index";
import { useDocHost } from "../../host";
import type {
  DocSource,
  WordBlock,
  WordBlocksRangeResult,
  WordCommentThread,
  WordInline,
  WordMetaRangeResult,
  WordOutlineEntry,
  WordPageSetup,
  WordRunStyle,
} from "../../types";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
  }>(),
  { title: "" },
);

const emit = defineEmits<{ ready: [] }>();
const host = useDocHost();
const sessionId = ref("");
const format = ref("docx");
const loading = ref(false);
const loadingMore = ref(false);
const loadError = ref("");
const viewMode = ref<"flow" | "paper">("paper");
const blocks = ref<WordBlock[]>([]);
const totalBlocks = ref(0);
const hasMore = ref(false);
const outline = ref<WordOutlineEntry[]>([]);
const comments = ref<WordCommentThread[]>([]);
const roundtripBlockers = ref<string[]>([]);
const pageSetup = ref<WordPageSetup | null>(null);
const searchQuery = ref("");
const searchHitIds = ref(new Set<string>());
const assetUrls = reactive<Record<string, string>>({});

let activeAbort: AbortController | null = null;
let openSeq = 0;

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).at(-1) || "Word 文档";
  }
  return "Word 文档";
});
const formatBadge = computed(() => format.value.toUpperCase());
const sheetWidthStyle = computed(() => {
  if (viewMode.value !== "paper" || !pageSetup.value) return undefined;
  const px = Math.round((pageSetup.value.widthTwips / 1440) * 96);
  return { maxWidth: `${Math.max(540, Math.min(1120, px))}px` };
});

function headingTag(blk: Extract<WordBlock, { type: "paragraph" }>): string {
  if (blk.headingLevel && blk.headingLevel >= 1 && blk.headingLevel <= 6) {
    return `h${blk.headingLevel}`;
  }
  return "p";
}

function paragraphStyle(blk: Extract<WordBlock, { type: "paragraph" }>): Record<string, string> {
  const style: Record<string, string> = {};
  if (blk.align && blk.align !== "left") {
    style.textAlign = blk.align;
  }
  const leftPx = Math.round(((blk.indent?.leftTwips ?? 0) / 1440) * 96);
  const listOffset = blk.listInfo ? (blk.listInfo.ilvl + 1) * 18 : 0;
  if (leftPx + listOffset > 0) {
    style.paddingLeft = `${Math.min(180, leftPx + listOffset)}px`;
  }
  return style;
}

function runInlineStyle(st?: WordRunStyle): Record<string, string> | undefined {
  if (!st) return undefined;
  const css: Record<string, string> = {};
  if (st.bold) css.fontWeight = "600";
  if (st.italic) css.fontStyle = "italic";
  const deco: string[] = [];
  if (st.underline) deco.push("underline");
  if (st.strike) deco.push("line-through");
  if (deco.length) css.textDecoration = deco.join(" ");
  if (st.color && /^[0-9A-Fa-f]{6}$/.test(st.color)) css.color = `#${st.color}`;
  if (st.fontSizeHalfPt && st.fontSizeHalfPt > 0) css.fontSize = `${Math.max(10, Math.min(48, st.fontSizeHalfPt / 2))}pt`;
  if (st.code) {
    css.fontFamily = "var(--uiFontMono, monospace)";
    css.background = "var(--uiFillSubtle)";
    css.padding = "0 4px";
    css.borderRadius = "3px";
  }
  return css;
}

function imageStyle(widthEmu: number, heightEmu: number): Record<string, string> {
  const wPx = Math.round(widthEmu / 9525);
  const hPx = Math.round(heightEmu / 9525);
  return {
    maxWidth: "100%",
    width: wPx > 0 ? `${Math.min(720, wPx)}px` : "auto",
    height: hPx > 0 ? "auto" : "auto",
  };
}

function safeHref(href: string): string {
  return /^(https?:|mailto:|#)/i.test(href) ? href : "#";
}

function inlinePlainText(inlines: WordInline[]): string {
  return inlines
    .map(inl => {
      if (inl.type === "run") return inl.text;
      if (inl.type === "hyperlink" || inl.type === "revisionIns") return inlinePlainText(inl.children);
      if (inl.type === "revisionDel") return inlinePlainText(inl.children);
      if (inl.type === "tab") return "\t";
      if (inl.type === "lineBreak") return "\n";
      return "";
    })
    .join("");
}

function revokeAssetUrls() {
  for (const key of Object.keys(assetUrls)) {
    const url = assetUrls[key];
    if (url) URL.revokeObjectURL(url);
    delete assetUrls[key];
  }
}

const stageRef = ref<HTMLElement | null>(null);

const orderedCounters = computed(() => {
  const map = new Map<string, number>();
  const running = new Map<string, number>();
  for (const blk of blocks.value) {
    if (blk.type === "paragraph" && blk.listInfo?.ordered) {
      const key = `${blk.listInfo.numId}:${blk.listInfo.ilvl}`;
      const next = (running.get(key) ?? 0) + 1;
      running.set(key, next);
      map.set(blk.id, next);
    } else if (blk.type !== "paragraph" || !blk.listInfo) {
      running.clear();
    }
  }
  return map;
});

function listMarkerFor(blockId: string, ordered: boolean): string {
  if (!ordered) return "•";
  return `${orderedCounters.value.get(blockId) ?? 1}.`;
}

function cellRowspan(rows: Array<{ cells: Array<{ gridSpan: number; vMerge: string }> }>, rIdx: number, cIdx: number): number | undefined {
  const row = rows[rIdx];
  const cell = row?.cells[cIdx];
  if (!row || !cell || cell.vMerge !== "restart") return undefined;
  let colCursor = 0;
  for (let i = 0; i < cIdx; i += 1) {
    colCursor += Math.max(1, row.cells[i]?.gridSpan || 1);
  }
  let span = 1;
  for (let nr = rIdx + 1; nr < rows.length; nr += 1) {
    let cur = 0;
    let matched = false;
    for (const c of rows[nr]!.cells) {
      if (cur === colCursor) {
        matched = c.vMerge === "continue";
        break;
      }
      cur += Math.max(1, c.gridSpan || 1);
    }
    if (matched) span += 1;
    else break;
  }
  return span > 1 ? span : undefined;
}

async function hydrateBlockAssets(list: WordBlock[], sid: string, signal: AbortSignal) {
  const needed = new Set<string>();
  const scanInlines = (inlines: WordInline[]) => {
    for (const inl of inlines) {
      if (inl.type === "image" && !assetUrls[inl.assetId]) needed.add(inl.assetId);
      else if (inl.type === "hyperlink" || inl.type === "revisionIns" || inl.type === "revisionDel") {
        scanInlines(inl.children);
      }
    }
  };
  const scanBlock = (blk: WordBlock) => {
    if (blk.type === "paragraph") {
      scanInlines(blk.inlines);
    } else if (blk.type === "table") {
      for (const row of blk.rows) {
        for (const cell of row.cells) {
          cell.blocks.forEach(scanBlock);
        }
      }
    } else if (blk.type === "contentControl") {
      blk.children.forEach(scanBlock);
    }
  };
  list.forEach(scanBlock);
  for (const assetId of needed) {
    if (signal.aborted) return;
    try {
      const blob = await host.transport.fetchAsset(sid, assetId, signal);
      if (signal.aborted) return;
      assetUrls[assetId] = URL.createObjectURL(blob);
    } catch {
      // 安全拦截或缺失资源静默跳过
    }
  }
}

async function closeSession() {
  const sid = sessionId.value;
  sessionId.value = "";
  activeAbort?.abort();
  activeAbort = null;
  revokeAssetUrls();
  if (sid) {
    await host.transport.close(sid, { preview: true, force: true }).catch(() => {});
  }
}

async function openAndLoad() {
  const seq = ++openSeq;
  await closeSession();
  if (seq !== openSeq) return;
  loadingMore.value = false;
  pendingLoad = undefined;
  loading.value = true;
  loadError.value = "";
  blocks.value = [];
  totalBlocks.value = 0;
  hasMore.value = false;
  outline.value = [];
  comments.value = [];
  roundtripBlockers.value = [];
  searchHitIds.value = new Set();

  const controller = new AbortController();
  activeAbort = controller;
  try {
    const opened = await host.transport.open(props.source, { signal: controller.signal, preview: true });
    if (seq !== openSeq || controller.signal.aborted) {
      await host.transport.close(opened.sessionId, { preview: true, force: true }).catch(() => {});
      return;
    }
    sessionId.value = opened.sessionId;
    format.value = opened.format || "docx";

    const [rangeData, metaData] = await Promise.all([
      host.transport.readRange<WordBlocksRangeResult>(
        { sessionId: opened.sessionId, range: { kind: "wordBlocks", startIndex: 0, limit: 120 } },
        controller.signal,
      ) as Promise<WordBlocksRangeResult>,
      host.transport.readRange<WordMetaRangeResult>(
        { sessionId: opened.sessionId, range: { kind: "wordMeta" } },
        controller.signal,
      ) as Promise<WordMetaRangeResult>,
    ]);
    if (seq !== openSeq || controller.signal.aborted) return;

    blocks.value = rangeData.blocks ?? [];
    totalBlocks.value = rangeData.totalBlocks ?? blocks.value.length;
    hasMore.value = Boolean(rangeData.hasMore);
    comments.value = metaData.comments ?? rangeData.comments ?? [];
    outline.value = metaData.outline ?? [];
    pageSetup.value = metaData.pageSetup ?? rangeData.pageSetup ?? null;
    roundtripBlockers.value = metaData.roundtripBlockers ?? [];
    void hydrateBlockAssets(blocks.value, opened.sessionId, controller.signal);
    emit("ready");
  } catch (err) {
    if (controller.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "无法打开 Word 文档";
  } finally {
    if (seq === openSeq) loading.value = false;
  }
}

let pendingLoad: Promise<void> | undefined;

function loadMoreBlocks() {
  if (!sessionId.value || !hasMore.value) return;
  return pendingLoad ??= fetchMoreBlocks();
}

async function fetchMoreBlocks() {
  loadingMore.value = true;
  const signal = activeAbort?.signal;
  try {
    const res = (await host.transport.readRange<WordBlocksRangeResult>(
      {
        sessionId: sessionId.value,
        range: { kind: "wordBlocks", startIndex: blocks.value.length, limit: 150 },
      },
      signal,
    )) as WordBlocksRangeResult;
    if (signal?.aborted) return;
    const extra = res.blocks ?? [];
    blocks.value = [...blocks.value, ...extra];
    totalBlocks.value = res.totalBlocks ?? blocks.value.length;
    hasMore.value = Boolean(res.hasMore);
    if (signal) void hydrateBlockAssets(extra, sessionId.value, signal);
  } finally {
    if (!signal?.aborted) {
      loadingMore.value = false;
      pendingLoad = undefined;
    }
  }
}

let jumpSeq = 0;
async function locateBlock(id: string, index: number) {
  const jump = ++jumpSeq;
  const signal = activeAbort?.signal;
  if (!signal || signal.aborted || index < 0 || index >= totalBlocks.value) return false;
  while (blocks.value.length <= index && hasMore.value) {
    const length = blocks.value.length;
    await loadMoreBlocks();
    if (signal.aborted || jump !== jumpSeq || blocks.value.length <= length) return false;
  }
  await nextTick();
  if (signal.aborted || jump !== jumpSeq || blocks.value[index]?.id !== id) return false;
  return scrollToBlock(id);
}

defineExpose({ locateBlock });

async function runSearch() {
  const q = searchQuery.value.trim();
  if (!q || !sessionId.value) {
    searchHitIds.value = new Set();
    return;
  }
  try {
    const res = await host.transport.search({ sessionId: sessionId.value, query: q, maxHits: 200 });
    const ids = new Set<string>();
    for (const m of res.matches ?? []) {
      if (typeof m.blockId === "string") ids.add(m.blockId);
    }
    searchHitIds.value = ids;
    const first = [...ids][0];
    if (first) scrollToBlock(first);
  } catch {
    // 忽略搜索错误
  }
}

function scrollToBlock(blockId: string) {
  const el = stageRef.value?.querySelector<HTMLElement>(`[data-block-id="${CSS.escape(blockId)}"]`);
  el?.scrollIntoView({ block: "center" });
  return Boolean(el);
}

function openExternal() {
  if (props.source.kind === "workspaceFile") {
    void host.openExternally(props.source.path, props.source.directory);
  }
}

watch(
  () => JSON.stringify(props.source),
  () => {
    void openAndLoad();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  openSeq += 1;
  void closeSession();
});
</script>

<style scoped lang="scss">
.wordViewerBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  flex-wrap: wrap;

  .wordBadge {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 6px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBrandTint, rgba(37, 99, 235, 0.12));
    color: var(--uiBrandText, var(--uiBrand));
  }

  .wordCountMeta {
    font-size: 12px;
    color: var(--uiTextSecondary);
  }

  .wvBtn {
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;

    &.active {
      border-color: var(--uiBrand);
      color: var(--uiBrandText, var(--uiBrand));
    }
  }

  .wvSearchBox {
    display: inline-flex;
    align-items: center;
    gap: 6px;

    .wvSearchInput {
      width: 156px;
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font-size: 12px;
    }

    .wvSearchCount {
      font-size: 11px;
      color: var(--uiTextSecondary);
    }
  }
}

.wordViewerSidebar {
  padding: var(--uiSpace12);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);

  .sidebarHeading {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--uiTextSecondary);
  }

  .sidebarEmpty {
    margin: 0;
    font-size: 12px;
    color: var(--uiTextTertiary);
  }

  .outlineList,
  .commentList {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .outlineBtn {
    width: 100%;
    text-align: left;
    border: 0;
    background: transparent;
    color: var(--uiTextPrimary);
    font-size: 12px;
    padding: 4px 6px;
    border-radius: var(--uiRadiusSm);
    cursor: pointer;

    &:hover {
      background: var(--uiFillSubtle);
    }
  }

  .commentItem {
    padding: 8px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    font-size: 12px;

    &.resolved {
      opacity: 0.65;
    }

    .commentHead {
      display: flex;
      justify-content: space-between;
      margin-bottom: 4px;
    }

    .resolvedBadge {
      font-size: 11px;
      color: var(--uiSuccessIcon);
    }

    .commentText {
      margin: 0;
      color: var(--uiTextPrimary);
    }

    .commentReply {
      margin-top: 6px;
      padding-left: 8px;
      border-left: 2px solid var(--uiBorderSubtle);
      color: var(--uiTextSecondary);
    }
  }
}

.wordViewerStage {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: var(--uiSpace20);
  background: var(--uiBgCanvas);

  .wvState {
    margin: 48px auto;
    text-align: center;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }

  .wordSheet {
    margin: 0 auto;
    padding: 32px 40px;
    background: var(--uiBgElevated);
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusMd);
    line-height: 1.75;
    color: var(--uiTextPrimary);
    font-size: 14px;
  }

  .wvNoticeBanner {
    margin-bottom: 16px;
    padding: 8px 12px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiWarningTint, rgba(234, 179, 8, 0.14));
    color: var(--uiTextPrimary);
    font-size: 12px;
  }

  .wvPara {
    margin: 0 0 10px;
    word-break: break-word;

    &.hit {
      background: var(--uiWarningTint, rgba(250, 204, 21, 0.25));
      border-radius: 3px;
    }

    .listBullet {
      margin-right: 6px;
      color: var(--uiTextSecondary);
    }
  }

  .wvLink {
    color: var(--uiBrandText, var(--uiBrand));
    text-decoration: underline;
  }

  .wvImage {
    display: inline-block;
    border-radius: var(--uiRadiusSm);
    margin: 6px 0;
  }

  .wvIns {
    text-decoration: underline;
    background: var(--uiDiffAddTint);
    padding: 0 2px;
  }

  .wvDel {
    text-decoration: line-through;
    background: var(--uiDiffDelTint);
    padding: 0 2px;
  }

  .wvTableWrap {
    overflow-x: auto;
    margin: 12px 0;

    .wvTable {
      width: 100%;
      border-collapse: collapse;
      font-size: 13px;

      td {
        border: 1px solid var(--uiBorderSubtle);
        padding: 6px 10px;
        vertical-align: top;
      }

      .headerRow td {
        font-weight: 600;
        background: var(--uiFillSubtle);
      }

      .wvCellPara {
        margin: 0;
      }
    }
  }

  .wvSdtBox {
    margin: 10px 0;
    padding: 10px 12px;
    border: 1px dashed var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);

    .wvSdtTag {
      display: inline-block;
      font-size: 11px;
      color: var(--uiTextSecondary);
      margin-bottom: 4px;
    }
  }

  .wvPageBreak {
    border: 0;
    border-top: 1px dashed var(--uiBorderSubtle);
    margin: 20px 0;
  }

  .wvOpaqueCard {
    margin: 12px 0;
    padding: 10px 14px;
    border-radius: var(--uiRadiusSm);
    border: 1px solid var(--uiBorderSubtle);
    background: var(--uiFillSubtle);

    .wvOpaqueBadge {
      font-size: 11px;
      font-weight: 600;
      color: var(--uiTextSecondary);
    }

    .wvOpaqueFallback {
      margin: 6px 0 0;
      font-size: 12px;
      color: var(--uiTextPrimary);
      white-space: pre-wrap;
    }
  }

  .wvLoadMore {
    text-align: center;
    margin-top: 16px;
  }
}
</style>

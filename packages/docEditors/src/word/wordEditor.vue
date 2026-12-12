<template>
  <docShell
    :title="displayTitle"
    :dirty="dirty"
    :readOnly="readOnly"
    :showUndoRedo="false"
    :showSave="false"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :defaultRightOpen="defaultSidebarOpen"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <wordToolbar
        :readOnly="readOnly || conflict"
        :dirty="dirty"
        :saving="saving"
        :canUndo="canUndo"
        :canRedo="canRedo"
        :trackChanges="trackChanges"
        :viewMode="viewMode"
        :activeHeading="activeHeading"
        :activeMarks="activeMarks"
        @undo="runUndoRedo('undo')"
        @redo="runUndoRedo('redo')"
        @heading="setHeading"
        @format="toggleFormat"
        @align="setAlign"
        @insertTable="insertTable"
        @insertImage="insertImageFile"
        @toggleTrackChanges="toggleTrackChanges"
        @toggleViewMode="viewMode = viewMode === 'paper' ? 'flow' : 'paper'"
        @exportDocx="exportAsFormat('docx')"
        @exportPdf="exportAsFormat('pdf')"
        @save="saveInPlace()"
      />
    </template>

    <template #rightSidebar>
      <wordReviewRail
        :readOnly="readOnly || conflict"
        :outline="outline"
        :revisions="revisions"
        :comments="comments"
        @jumpToBlock="scrollToBlock"
        @resolveRevision="(revId, action) => reviewChanges({ revId }, action)"
        @resolveAllRevisions="action => reviewChanges({ all: true }, action)"
        @addComment="addCommentOnActiveBlock"
        @replyComment="replyComment"
        @resolveComment="resolveComment"
      />
    </template>

    <div ref="stageRef" class="wordEditorStage" :data-mode="viewMode" @keydown="onEditorKeydown">
      <div v-if="conflict" class="wordBanner warning" role="alert">
        <span>修订与本地输入冲突，已暂停写入。请先复制需要保留的内容，载入后会替换当前正文。</span>
        <button type="button" class="bannerBtn" :disabled="recovering" @click="syncAfterBackup">已备份，载入会话正文</button>
      </div>
      <div v-if="!conflict && externalChangeBanner" class="wordBanner warning" role="status">
        <span>磁盘文件已被外部程序修改，建议重新载入或导出副本。</span>
        <div class="bannerActions">
          <button type="button" class="bannerBtn" @click="exportAsDocx">导出副本</button>
          <button type="button" class="bannerBtn" @click="openAndLoad">重新载入</button>
        </div>
      </div>
      <div v-if="!conflict && lossyConfirmBlockers.length" class="wordBanner warning" role="alert">
        <span>原文档存在可能无法完全无损往返的特性（{{ lossyConfirmBlockers.join("、") }}），可确认仍覆盖保存或另存导出副本。</span>
        <div class="bannerActions">
          <button type="button" class="bannerBtn" @click="exportAsDocx">导出副本</button>
          <button type="button" class="bannerBtn" @click="saveInPlace(true)">仍原位保存</button>
        </div>
      </div>
      <div v-if="isTemplate" class="wordBanner info" role="note">
        <span>当前打开的是 Word 模板（.dotx），建议导出或另存为 .docx 副本使用。</span>
        <button type="button" class="bannerBtn" @click="exportAsDocx">导出为 .docx</button>
      </div>
      <div v-if="readOnly && format === 'doc'" class="wordBanner info" role="note">
        <span>旧版二进制 .doc 仅支持只读预览，可导出升级为标准 .docx 后编辑。</span>
        <button type="button" class="bannerBtn" @click="exportAsDocx">升级导出 .docx</button>
      </div>
      <div v-if="roundtripBlockers.length" class="wordBanner subtle" role="note">
        <span>部分复杂对象（{{ roundtripBlockers.join("、") }}）已以只读保护块原样保留，编辑其余段落不会丢失原格式。</span>
      </div>

      <div v-if="loadError" class="wordState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="bannerBtn" @click="openAndLoad">重试</button>
      </div>
      <div v-else-if="loading" class="wordState">正在加载原生 Word 编辑器…</div>
      <div v-else class="wordPaper" :style="paperWidthStyle">
        <component :is="editorContentComponent" v-if="editorContentComponent && editorInstance" :editor="editorInstance" class="wordProseHost" />
        <div v-if="hasMore && !conflict" class="loadMoreFooter">
          <button type="button" class="bannerBtn" :disabled="loadingMore" @click="loadMoreBlocks">
            {{ loadingMore ? "正在加载…" : `继续加载后续段落（已载入 ${blocks.length} / ${totalBlocks} 块）` }}
          </button>
        </div>
      </div>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, shallowRef, watch, type Component } from "vue";
import { createImeGuard, docShell } from "../core/index";
import { useDocHost } from "../host";
import {
  DocApiError,
  type DocEvent,
  type DocOp,
  type DocSource,
  type WordBlock,
  type WordBlocksRangeResult,
  type WordCommentThread,
  type WordInline,
  type WordMetaRangeResult,
  type WordOutlineEntry,
  type WordPageSetup,
  type WordRevisionMeta,
} from "../types";
import {
  blocksToPmDoc,
  buildCanonicalBlockSignatures,
  canonicalBlockSignature,
  computeWordOpsDiff,
  pmDocToBlocks,
  type PmNodeJson,
} from "./docIrBridge";
import { buildWordTiptapExtensions } from "./extensions/index";
import wordReviewRail from "./wordReviewRail.vue";
import wordToolbar from "./wordToolbar.vue";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    defaultPaperMode?: boolean;
    defaultSidebarOpen?: boolean;
  }>(),
  { title: "", defaultPaperMode: true, defaultSidebarOpen: true },
);

const emit = defineEmits<{
  dirtyChange: [dirty: boolean];
}>();

const host = useDocHost();
const stageRef = ref<HTMLElement | null>(null);

const sessionId = ref("");
const sessionVersion = ref(0);
const format = ref("docx");
const readOnly = ref(false);
const dirty = ref(false);
const saving = ref(false);
const canUndo = ref(false);
const canRedo = ref(false);
const trackChanges = ref(false);
const isTemplate = ref(false);
const viewMode = ref<"flow" | "paper">(props.defaultPaperMode ? "paper" : "flow");
const loading = ref(false);
const loadingMore = ref(false);
const loadError = ref("");
const externalChangeBanner = ref(false);
const conflict = ref(false);
const recovering = ref(false);
const lossyConfirmBlockers = ref<string[]>([]);

const blocks = ref<WordBlock[]>([]);
const totalBlocks = ref(0);
const hasMore = ref(false);
const outline = ref<WordOutlineEntry[]>([]);
const revisions = ref<WordRevisionMeta[]>([]);
const comments = ref<WordCommentThread[]>([]);
const roundtripBlockers = ref<string[]>([]);
const pageSetup = ref<WordPageSetup | null>(null);

const activeHeading = ref(0);
const activeMarks = reactive({
  bold: false,
  italic: false,
  underline: false,
  strike: false,
  code: false,
});

const editorContentComponent = shallowRef<Component | null>(null);
const editorInstance = shallowRef<any>(null);
const assetUrls = reactive<Record<string, string>>({});

const imeGuard = createImeGuard();
let activeAbort: AbortController | null = null;
let unsubscribeEvents: (() => void) | null = null;
let detachIme: (() => void) | undefined;
let syncingFromBackend = false;
let localPatchInFlight = 0;
let localEditSeq = 0;
let incomingVersion: number | undefined;
let editorBaselineSigs = new Map<string, string>();
let openSeq = 0;
let patchTimer: ReturnType<typeof setTimeout> | null = null;
let autoSaveTimer: ReturnType<typeof setTimeout> | null = null;
let activeTxId = "";
let lastEditingBlockId: string | null = null;
let txSeq = 0;

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).at(-1) || "Word 文档";
  }
  return "Word 文档";
});

const paperWidthStyle = computed(() => {
  if (viewMode.value !== "paper" || !pageSetup.value) return undefined;
  const px = Math.round((pageSetup.value.widthTwips / 1440) * 96);
  return { maxWidth: `${Math.max(560, Math.min(1080, px))}px` };
});

watch(dirty, val => emit("dirtyChange", val));

function revokeAssets() {
  for (const k of Object.keys(assetUrls)) {
    const u = assetUrls[k];
    if (u) URL.revokeObjectURL(u);
    delete assetUrls[k];
  }
}

async function hydrateAssets(list: WordBlock[], sid: string, signal?: AbortSignal) {
  const needed = new Set<string>();
  const scanInlines = (inlines: WordInline[]) => {
    for (const inl of inlines) {
      if (inl.type === "image" && !assetUrls[inl.assetId]) {
        needed.add(inl.assetId);
      } else if (inl.type === "hyperlink" || inl.type === "revisionIns" || inl.type === "revisionDel") {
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
  for (const aid of needed) {
    if (signal?.aborted) return;
    try {
      const blob = await host.transport.fetchAsset(sid, aid, signal);
      if (signal?.aborted) return;
      assetUrls[aid] = URL.createObjectURL(blob);
    } catch {
      // 安全拦截资源忽略
    }
  }
}

function updateToolbarState() {
  const ed = editorInstance.value;
  if (!ed) return;
  activeMarks.bold = Boolean(ed.isActive("bold"));
  activeMarks.italic = Boolean(ed.isActive("italic"));
  activeMarks.underline = Boolean(ed.isActive("underline"));
  activeMarks.strike = Boolean(ed.isActive("strike"));
  activeMarks.code = Boolean(ed.isActive("code"));
  let h = 0;
  for (const lvl of [1, 2, 3]) {
    if (ed.isActive("heading", { level: lvl })) {
      h = lvl;
      break;
    }
  }
  activeHeading.value = h;
}

function activeBlockIdAtSelection(): string | null {
  const ed = editorInstance.value;
  if (!ed) return blocks.value[0]?.id ?? null;
  const { $from } = ed.state.selection;
  for (let d = $from.depth; d >= 1; d -= 1) {
    const node = $from.node(d);
    if (typeof node.attrs?.blockId === "string" && node.attrs.blockId) {
      return node.attrs.blockId;
    }
  }
  return blocks.value[0]?.id ?? null;
}

function pauseForConflict() {
  conflict.value = true;
  dirty.value = true;
  if (patchTimer) clearTimeout(patchTimer);
  if (autoSaveTimer) clearTimeout(autoSaveTimer);
  patchTimer = autoSaveTimer = null;
}

async function syncAfterBackup() {
  const editor = editorInstance.value;
  if (!editor || !conflict.value || recovering.value) return;
  if (incomingVersion !== undefined || imeGuard.active || localPatchInFlight || loadingMore.value || saving.value) {
    host.notify("请先结束输入或等待当前操作完成", "warning");
    return;
  }
  recovering.value = true;
  editor.setEditable(false, false);
  try {
    await refreshBlocksAndMeta();
  } catch {
    if (editor === editorInstance.value) {
      pauseForConflict();
      host.notify("同步失败，请稍后重新载入会话正文", "warning");
    }
  } finally {
    if (editor === editorInstance.value) {
      recovering.value = false;
      editor.setEditable(!readOnly.value, false);
    }
  }
}

function scheduleDocDiffSync() {
  if (conflict.value || readOnly.value || syncingFromBackend || imeGuard.active) return;
  if (patchTimer) clearTimeout(patchTimer);
  if (!activeTxId) activeTxId = `typing:${++txSeq}`;
  patchTimer = setTimeout(() => {
    patchTimer = null;
    void flushEditorDiff();
  }, 380);
}

function snapshotEditorBaselineSigs() {
  const ed = editorInstance.value;
  if (!ed) return;
  const baselineMap = new Map(blocks.value.map(b => [b.id, b]));
  const normalized = pmDocToBlocks(ed.getJSON() as PmNodeJson, baselineMap);
  editorBaselineSigs = buildCanonicalBlockSignatures(normalized);
}

async function flushEditorDiff() {
  const ed = editorInstance.value;
  if (conflict.value || !ed || !sessionId.value || readOnly.value || syncingFromBackend) return;
  if (localPatchInFlight > 0) {
    // 已有本地提交在途，顺延至本次提交完成后以最新 sessionVersion 计算增量
    scheduleDocDiffSync();
    return;
  }
  const baselineMap = new Map(blocks.value.map(b => [b.id, b]));
  const nextBlocks = pmDocToBlocks(ed.getJSON() as PmNodeJson, baselineMap);
  const ops = computeWordOpsDiff(blocks.value, nextBlocks, editorBaselineSigs);
  if (ops.length === 0) return;

  const tx = activeTxId || `edit:${++txSeq}`;
  await applyBackendOps(ops, tx, false);
  scheduleAutoSave();
}

function scheduleAutoSave() {
  if (conflict.value || readOnly.value || isTemplate.value) return;
  if (autoSaveTimer) clearTimeout(autoSaveTimer);
  autoSaveTimer = setTimeout(() => {
    autoSaveTimer = null;
    if (dirty.value && !saving.value) {
      void saveInPlace();
    }
  }, 2000);
}

function collectPmTopBlockEntries(
  parent: any,
  contentStartPos: number,
  out: Array<{ pos: number; node: any }>,
) {
  parent.forEach((child: any, offset: number) => {
    const pos = contentStartPos + offset;
    const typeName = child.type?.name;
    if (typeName === "bulletList" || typeName === "orderedList") {
      child.forEach((li: any, liOffset: number) => {
        collectPmTopBlockEntries(li, pos + 1 + liOffset + 1, out);
      });
    } else if (typeName === "blockquote") {
      collectPmTopBlockEntries(child, pos + 1, out);
    } else if (
      typeName === "paragraph"
      || typeName === "heading"
      || typeName === "codeBlock"
      || typeName === "table"
      || typeName === "contentControl"
      || typeName === "wordPageBreak"
      || typeName === "horizontalRule"
      || typeName === "preservedOpaque"
    ) {
      out.push({ pos, node: child });
    }
  });
}

function reconcileEditorBlockIds() {
  const ed = editorInstance.value;
  if (!ed) return;
  const doc = ed.state?.doc;
  if (!doc) return;
  const entries: Array<{ pos: number; node: any }> = [];
  collectPmTopBlockEntries(doc, 0, entries);
  // 仅当 PM 展开后的顶层块总数与后端块列表严格 1:1 对齐时回填，防止结构偏移错位覆写
  if (entries.length !== blocks.value.length) return;
  const tr = ed.state.tr;
  let changed = false;
  for (let i = 0; i < entries.length; i += 1) {
    const entry = entries[i]!;
    const target = blocks.value[i];
    if (!target || !entry.node.attrs || !("blockId" in entry.node.attrs)) continue;
    if (entry.node.attrs.blockId !== target.id) {
      tr.setNodeMarkup(entry.pos, undefined, { ...entry.node.attrs, blockId: target.id });
      changed = true;
    }
  }
  if (changed) {
    syncingFromBackend = true;
    try {
      tr.setMeta("addToHistory", false);
      ed.view.dispatch(tr);
    } finally {
      syncingFromBackend = false;
    }
  }
}

async function applyBackendOps(ops: DocOp[], transaction?: string, reloadAfter = true) {
  if (conflict.value || !sessionId.value) return;
  if (incomingVersion !== undefined) {
    host.notify("正在接收文档更新，请稍后重试", "warning");
    return;
  }
  const seq = openSeq;
  const insertedCount = ops.reduce(
    (sum, o) => sum + (o.op === "word.insertBlocks" && Array.isArray(o.blocks) ? o.blocks.length : 0),
    0,
  );
  const deletedCount = ops.reduce(
    (sum, o) => sum + (o.op === "word.deleteBlocks" && Array.isArray(o.blockIds) ? o.blockIds.length : 0),
    0,
  );
  const editSeqBeforePatch = localEditSeq;
  localPatchInFlight += 1;
  try {
    const res = await host.transport.patch({
      sessionId: sessionId.value,
      sessionVersion: sessionVersion.value,
      transaction,
      ops,
    });
    if (seq !== openSeq || conflict.value) return;
    sessionVersion.value = Math.max(sessionVersion.value, res.sessionVersion);
    dirty.value = res.dirty;
    canUndo.value = res.canUndo;
    canRedo.value = res.canRedo;
    if (reloadAfter) {
      await refreshBlocksAndMeta();
    } else {
      for (const op of ops) {
        if (op.op === "word.replaceBlock" && op.block && typeof op.blockId === "string") {
          editorBaselineSigs.set(op.blockId, canonicalBlockSignature(op.block as WordBlock));
        } else if (op.op === "word.deleteBlocks" && Array.isArray(op.blockIds)) {
          for (const delId of op.blockIds) {
            if (typeof delId === "string") editorBaselineSigs.delete(delId);
          }
        }
      }
      const exactLoadedCount = Math.max(1, blocks.value.length + insertedCount - deletedCount);
      await refreshBlocksOnly(false, exactLoadedCount);
      if (insertedCount > 0 && editSeqBeforePatch === localEditSeq) {
        reconcileEditorBlockIds();
        snapshotEditorBaselineSigs();
      }
    }
  } catch (err) {
    if (seq !== openSeq) return;
    if (err instanceof DocApiError && err.code === "SESSION_VERSION") {
      const version = err.data?.currentSessionVersion;
      if (typeof version === "number") sessionVersion.value = Math.max(sessionVersion.value, version);
      pauseForConflict();
      return;
    }
    if (conflict.value) return;
    host.notify(err instanceof Error ? err.message : "Word 编辑提交失败", "danger");
    await refreshBlocksAndMeta();
  } finally {
    if (seq === openSeq) localPatchInFlight = Math.max(0, localPatchInFlight - 1);
  }
}

async function refreshBlocksOnly(syncEditorDom: boolean, exactLoadedTarget?: number) {
  if (!sessionId.value) return;
  const seq = openSeq;
  const version = sessionVersion.value;
  const editSeq = localEditSeq;
  const targetCount = !syncEditorDom && exactLoadedTarget !== undefined
    ? exactLoadedTarget
    : Math.max(120, blocks.value.length, exactLoadedTarget ?? 0);
  const loaded: WordBlock[] = [];
  let startIndex = 0;
  let lastRes: WordBlocksRangeResult | null = null;
  // 按后端单次上限 500 分页拉取，防止超过 500 块的长文档被截断
  while (loaded.length < targetCount) {
    const batchLimit = Math.min(500, targetCount - loaded.length);
    const res = (await host.transport.readRange<WordBlocksRangeResult>({
      sessionId: sessionId.value,
      range: { kind: "wordBlocks", startIndex, limit: batchLimit },
    })) as WordBlocksRangeResult;
    if (seq !== openSeq || version !== sessionVersion.value) return;
    lastRes = res;
    const chunk = res.blocks ?? [];
    loaded.push(...chunk);
    startIndex += chunk.length;
    if (!res.hasMore || chunk.length === 0) break;
  }
  if (conflict.value && !recovering.value) return;
  blocks.value = loaded;
  totalBlocks.value = lastRes?.totalBlocks ?? loaded.length;
  hasMore.value = Boolean(lastRes?.hasMore);
  comments.value = lastRes?.comments ?? [];
  revisions.value = lastRes?.revisions ?? [];
  trackChanges.value = Boolean(lastRes?.trackChangesEnabled);
  roundtripBlockers.value = lastRes?.roundtripBlockers ?? [];
  await hydrateAssets(blocks.value, sessionId.value);
  if (seq !== openSeq || version !== sessionVersion.value || (conflict.value && !recovering.value)) return;
  if (syncEditorDom && editorInstance.value) {
    if (editSeq !== localEditSeq || patchTimer || imeGuard.active) {
      pauseForConflict();
      return;
    }
    syncingFromBackend = true;
    try {
      editorInstance.value.commands.setContent(blocksToPmDoc(blocks.value), { emitUpdate: false });
      snapshotEditorBaselineSigs();
      if (recovering.value) conflict.value = false;
    } finally {
      syncingFromBackend = false;
    }
  }
}

async function refreshBlocksAndMeta() {
  if (!sessionId.value) return;
  const seq = openSeq;
  const version = sessionVersion.value;
  await refreshBlocksOnly(true);
  if (seq !== openSeq || version !== sessionVersion.value || conflict.value) return;
  const meta = (await host.transport.readRange<WordMetaRangeResult>({
    sessionId: sessionId.value,
    range: { kind: "wordMeta" },
  })) as WordMetaRangeResult;
  if (seq !== openSeq || version !== sessionVersion.value || conflict.value) return;
  outline.value = meta.outline ?? [];
  comments.value = meta.comments ?? comments.value;
  revisions.value = meta.revisions ?? revisions.value;
  pageSetup.value = meta.pageSetup ?? pageSetup.value;
  isTemplate.value = Boolean(meta.isTemplate);
}

async function destroyEditor() {
  if (patchTimer) {
    clearTimeout(patchTimer);
    patchTimer = null;
  }
  if (autoSaveTimer) {
    clearTimeout(autoSaveTimer);
    autoSaveTimer = null;
  }
  detachIme?.();
  detachIme = undefined;
  unsubscribeEvents?.();
  unsubscribeEvents = null;
  if (editorInstance.value) {
    editorInstance.value.destroy();
    editorInstance.value = null;
  }
  const sid = sessionId.value;
  sessionId.value = "";
  localPatchInFlight = 0;
  editorBaselineSigs.clear();
  activeAbort?.abort();
  activeAbort = null;
  revokeAssets();
  if (sid) {
    await host.transport.close(sid, { force: true }).catch(() => {});
  }
}

async function openAndLoad() {
  const seq = ++openSeq;
  await destroyEditor();
  if (seq !== openSeq) return;
  conflict.value = recovering.value = false;
  incomingVersion = undefined;
  loading.value = true;
  loadError.value = "";
  externalChangeBanner.value = false;

  const controller = new AbortController();
  activeAbort = controller;
  try {
    const [opened, tiptap] = await Promise.all([
      host.transport.open(props.source, controller.signal),
      host.loadTiptap(),
    ]);
    if (seq !== openSeq || controller.signal.aborted) {
      await host.transport.close(opened.sessionId).catch(() => {});
      return;
    }
    sessionId.value = opened.sessionId;
    sessionVersion.value = opened.sessionVersion;
    format.value = opened.format || "docx";
    readOnly.value = !opened.capabilities.canEditInPlace;
    dirty.value = opened.dirty;
    canUndo.value = opened.canUndo;
    canRedo.value = opened.canRedo;

    await refreshBlocksAndMeta();
    if (seq !== openSeq || controller.signal.aborted) return;

    const core = tiptap.core as Record<string, any>;
    const vue3 = tiptap.vue3 as Record<string, any>;
    editorContentComponent.value = vue3.EditorContent as Component;
    const EditorCtor = core.Editor;
    const extensions = buildWordTiptapExtensions(tiptap, aid => assetUrls[aid] || "");

    const ed = new EditorCtor({
      editable: !readOnly.value,
      extensions,
      content: blocksToPmDoc(blocks.value),
      onUpdate: () => {
        if (!syncingFromBackend) {
          localEditSeq += 1;
          if (incomingVersion !== undefined) pauseForConflict();
          dirty.value = true;
          lastEditingBlockId = activeBlockIdAtSelection();
          scheduleDocDiffSync();
        }
      },
      onSelectionUpdate: () => {
        const curBlockId = activeBlockIdAtSelection();
        if (curBlockId !== lastEditingBlockId) {
          activeTxId = "";
          lastEditingBlockId = curBlockId;
        }
        updateToolbarState();
      },
    });
    editorInstance.value = ed;
    snapshotEditorBaselineSigs();
    updateToolbarState();

    unsubscribeEvents = host.transport.subscribe((event: DocEvent) => {
      if (event.sessionId !== sessionId.value) return;
      if (event.type === "changed") {
        if (event.sessionVersion > sessionVersion.value) {
          if (localPatchInFlight > 0 && event.origin === "human") {
            // 本面板在途 patch 广播先于 HTTP 响应抵达：仅推进版本号，不触发 setContent 重置光标
            sessionVersion.value = event.sessionVersion;
            dirty.value = true;
            return;
          }
          sessionVersion.value = event.sessionVersion;
          dirty.value = true;
          canUndo.value = true;
          if (conflict.value || imeGuard.active || patchTimer || localPatchInFlight || loadingMore.value) {
            pauseForConflict();
            return;
          }
          // 刷新期间用户又开始输入时，不可用旧正文和新版本号生成补丁。
          incomingVersion = event.sessionVersion;
          void refreshBlocksAndMeta().catch(() => {
            if (seq === openSeq) pauseForConflict();
          }).finally(() => {
            if (seq === openSeq && incomingVersion === event.sessionVersion) incomingVersion = undefined;
          });
        }
      } else if (event.type === "externalChange") {
        externalChangeBanner.value = true;
      } else if (event.type === "saved" && !conflict.value && !patchTimer && !imeGuard.active) {
        dirty.value = false;
      }
    });
  } catch (err) {
    if (controller.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "打开 Word 文档失败";
  } finally {
    if (seq === openSeq) loading.value = false;
  }
}

watch(stageRef, el => {
  detachIme?.();
  detachIme = undefined;
  if (!el) return;
  const detachGuard = imeGuard.attach(el);
  const onCompositionEnd = () => {
    scheduleDocDiffSync();
  };
  el.addEventListener("compositionend", onCompositionEnd);
  detachIme = () => {
    detachGuard();
    el.removeEventListener("compositionend", onCompositionEnd);
  };
});

function onEditorKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  const mod = event.metaKey || event.ctrlKey;
  if (!mod) return;
  const key = event.key.toLowerCase();
  if (key === "z" && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void runUndoRedo(event.shiftKey ? "redo" : "undo");
  } else if (key === "y" && !event.shiftKey && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void runUndoRedo("redo");
  } else if (key === "s" && !event.shiftKey && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void saveInPlace();
  }
}

async function runUndoRedo(action: "undo" | "redo") {
  if (!sessionId.value || readOnly.value) return;
  if (patchTimer) {
    clearTimeout(patchTimer);
    patchTimer = null;
    await flushEditorDiff();
  }
  activeTxId = "";
  await applyBackendOps([{ op: action }], undefined, true);
}

function setHeading(level: number) {
  const ed = editorInstance.value;
  if (!ed) return;
  if (level >= 1 && level <= 6) {
    ed.chain().focus().toggleHeading({ level }).run();
  } else {
    ed.chain().focus().setParagraph().run();
  }
  updateToolbarState();
}

function toggleFormat(kind: "bold" | "italic" | "underline" | "strike" | "code") {
  const ed = editorInstance.value;
  if (!ed) return;
  const chain = ed.chain().focus();
  if (kind === "bold") chain.toggleBold().run();
  else if (kind === "italic") chain.toggleItalic().run();
  else if (kind === "underline") chain.toggleUnderline?.().run();
  else if (kind === "strike") chain.toggleStrike().run();
  else if (kind === "code") chain.toggleCode().run();
  updateToolbarState();
}

function setAlign(align: "left" | "center" | "right" | "justify") {
  const ed = editorInstance.value;
  if (!ed) return;
  ed.chain().focus().setTextAlign?.(align)?.run();
}

function insertTable() {
  const ed = editorInstance.value;
  if (!ed) return;
  ed.chain().focus().insertTable?.({ rows: 3, cols: 3, withHeaderRow: true })?.run();
}

async function insertImageFile(file: File) {
  const bid = activeBlockIdAtSelection();
  if (!bid || !sessionId.value) return;
  const buf = await file.arrayBuffer();
  const bytes = new Uint8Array(buf);
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) bin += String.fromCharCode(bytes[i]!);
  const base64 = btoa(bin);
  await applyBackendOps(
    [
      {
        op: "word.insertImage",
        blockId: bid,
        assetBytesBase64: base64,
        alt: file.name,
      },
    ],
    `img:${++txSeq}`,
    true,
  );
}

async function toggleTrackChanges() {
  await applyBackendOps(
    [{ op: "word.setTrackChanges", enabled: !trackChanges.value }],
    `tc:${++txSeq}`,
    true,
  );
}

async function reviewChanges(target: { revId: number } | { all: true }, action: "accept" | "reject") {
  const editor = editorInstance.value;
  if (!editor || conflict.value || readOnly.value || !sessionId.value) return;
  if ("revId" in target && (!Number.isSafeInteger(target.revId) || target.revId < 0 ||
      revisions.value.filter(rev => rev.revId === target.revId).length !== 1)) {
    host.notify("修订编号缺失、重复或超出范围，无法安全处理单条修订", "warning");
    return;
  }
  // 接受或拒绝后要重载正文，不能覆盖仍在防抖或组字的本地输入。
  if (incomingVersion !== undefined || imeGuard.active || patchTimer || localPatchInFlight || loadingMore.value || saving.value) {
    host.notify("请等当前编辑同步完成后再处理修订", "warning");
    return;
  }
  editor.setEditable(false, false);
  try {
    await applyBackendOps([{ op: "word.resolveRevision", ...target, action }], `rev:${++txSeq}`, true);
  } finally {
    if (editorInstance.value === editor) editor.setEditable(!readOnly.value, false);
  }
}

async function addCommentOnActiveBlock(text: string) {
  const bid = activeBlockIdAtSelection();
  if (!bid) return;
  await applyBackendOps(
    [{ op: "word.addComment", startBlockId: bid, text }],
    `cmt:${++txSeq}`,
    true,
  );
}

async function replyComment(commentId: number, text: string) {
  await applyBackendOps(
    [{ op: "word.replyComment", commentId, text }],
    `cmt:${++txSeq}`,
    true,
  );
}

async function resolveComment(commentId: number, resolved: boolean) {
  await applyBackendOps(
    [{ op: "word.resolveComment", commentId, resolved }],
    `cmt:${++txSeq}`,
    true,
  );
}

async function loadMoreBlocks() {
  if (incomingVersion !== undefined || conflict.value || !sessionId.value || loadingMore.value || !hasMore.value) return;
  const seq = openSeq;
  const editSeq = localEditSeq;
  loadingMore.value = true;
  try {
    const res = (await host.transport.readRange<WordBlocksRangeResult>({
      sessionId: sessionId.value,
      range: { kind: "wordBlocks", startIndex: blocks.value.length, limit: 150 },
    })) as WordBlocksRangeResult;
    if (seq !== openSeq || conflict.value) return;
    const extra = res.blocks ?? [];
    blocks.value = [...blocks.value, ...extra];
    totalBlocks.value = res.totalBlocks ?? blocks.value.length;
    hasMore.value = Boolean(res.hasMore);
    await hydrateAssets(extra, sessionId.value);
    if (seq !== openSeq || conflict.value) return;
    if (imeGuard.active || patchTimer || editSeq !== localEditSeq) {
      pauseForConflict();
      return;
    }
    if (editorInstance.value) {
      syncingFromBackend = true;
      try {
        editorInstance.value.commands.setContent(blocksToPmDoc(blocks.value), { emitUpdate: false });
        snapshotEditorBaselineSigs();
      } finally {
        syncingFromBackend = false;
      }
    }
  } finally {
    loadingMore.value = false;
  }
}

async function saveInPlace(acceptLossy = false) {
  if (conflict.value || !sessionId.value || readOnly.value || saving.value) return;
  if (patchTimer) {
    clearTimeout(patchTimer);
    patchTimer = null;
    await flushEditorDiff();
  }
  if (conflict.value) return;
  saving.value = true;
  try {
    const saved = await host.transport.save({ sessionId: sessionId.value, mode: "inPlace", acceptLossy });
    if (!conflict.value && !patchTimer && !imeGuard.active) dirty.value = false;
    externalChangeBanner.value = false;
    lossyConfirmBlockers.value = [];
    if (saved.backupWarning) {
      host.notify(saved.backupWarning, "warning");
    }
  } catch (err) {
    if (err instanceof DocApiError && err.code === "ESTALE") {
      externalChangeBanner.value = true;
      host.notify("磁盘文件已被外部程序修改，请重新载入或导出副本", "warning");
    } else if (err instanceof DocApiError && err.code === "LOSSY_ROUNDTRIP_BLOCKED") {
      const data = err.data as { blockers?: string[] } | undefined;
      lossyConfirmBlockers.value = Array.isArray(data?.blockers) && data.blockers.length
        ? data.blockers
        : ["复杂版式对象"];
      host.notify("文档包含不可无损特性，请在上方横幅确认原位覆盖或导出副本", "warning");
    } else {
      host.notify(err instanceof Error ? err.message : "保存 Word 文档失败", "danger");
    }
  } finally {
    saving.value = false;
  }
}

function exportAsDocx() {
  return exportAsFormat("docx");
}

async function exportAsFormat(format: "docx" | "pdf") {
  if (!sessionId.value) return;
  if (patchTimer) {
    clearTimeout(patchTimer);
    patchTimer = null;
    await flushEditorDiff();
  }
  if (conflict.value) {
    host.notify("当前正文含未同步的输入，请先处理冲突", "warning");
    return;
  }
  try {
    const res = await host.transport.exportDoc({ sessionId: sessionId.value, format });
    if (res.blob) {
      const url = URL.createObjectURL(res.blob);
      const a = document.createElement("a");
      a.href = url;
      const stem = displayTitle.value.replace(/\.[^.]+$/, "") || "document";
      a.download = `${stem}.${format}`;
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      host.notify(`已导出 .${format} 文件`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : `导出 .${format} 失败`, "danger");
  }
}

function scrollToBlock(blockId: string) {
  const el = stageRef.value?.querySelector<HTMLElement>(`[data-block-id="${CSS.escape(blockId)}"]`);
  if (el) el.scrollIntoView({ block: "center" });
  else host.notify(hasMore.value ? "请先在正文底部加载更多段落" : "未找到对应段落", "warning");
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
  void destroyEditor();
});

defineExpose({
  save: saveInPlace,
});
</script>

<style scoped lang="scss">
.wordEditorStage {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 20px;
  background: var(--uiBgCanvas);
  display: flex;
  flex-direction: column;
  gap: 12px;

  .bannerActions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .wordBanner {
    max-width: 920px;
    width: 100%;
    margin: 0 auto;
    padding: 8px 12px;
    border-radius: var(--uiRadiusSm);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;

    &.warning {
      background: var(--uiWarningTint, rgba(234, 179, 8, 0.16));
      color: var(--uiTextPrimary);
    }

    &.info {
      background: var(--uiBrandTint, rgba(37, 99, 235, 0.1));
      color: var(--uiTextPrimary);
    }

    &.subtle {
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
    }
  }

  .bannerBtn {
    height: 24px;
    padding: 0 10px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;
    flex-shrink: 0;
  }

  .wordState {
    margin: 64px auto;
    text-align: center;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }

  .wordPaper {
    width: 100%;
    margin: 0 auto;
    padding: 36px 44px;
    box-sizing: border-box;
    background: var(--uiBgElevated);
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusMd);
    min-height: 540px;

    :deep(.ProseMirror) {
      outline: none;
      line-height: 1.75;
      font-size: 14px;
      color: var(--uiTextPrimary);

      p {
        margin: 0 0 10px;
      }

      h1, h2, h3, h4, h5, h6 {
        margin: 18px 0 8px;
        line-height: 1.35;
      }

      table {
        width: 100%;
        border-collapse: collapse;
        margin: 12px 0;

        td, th {
          border: 1px solid var(--uiBorderSubtle);
          padding: 6px 10px;
          vertical-align: top;
        }

        th {
          background: var(--uiFillSubtle);
          font-weight: 600;
        }
      }

      .wordOpaqueNode {
        margin: 10px 0;
        padding: 10px 12px;
        border: 1px solid var(--uiBorderSubtle);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
        user-select: none;

        .wordOpaqueBadge {
          font-size: 11px;
          font-weight: 600;
          color: var(--uiTextSecondary);
        }

        .wordOpaquePreview {
          margin: 6px 0 0;
          font-size: 12px;
          white-space: pre-wrap;
        }
      }

      .wordContentControl {
        margin: 8px 0;
        padding: 8px 12px;
        border: 1px dashed var(--uiBorderSubtle);
        border-radius: var(--uiRadiusSm);
      }

      .wordPageBreak {
        border: 0;
        border-top: 1px dashed var(--uiBorderSubtle);
        margin: 18px 0;
      }

      .wordTrackIns {
        text-decoration: underline;
        background: var(--uiDiffAddTint);
      }

      .wordTrackDel {
        text-decoration: line-through;
        background: var(--uiDiffDelTint);
      }

      .wordCommentHighlight {
        background: var(--uiWarningTint);
      }

      .wordAnchorAtom {
        display: inline-block;
        width: 0;
        height: 0;
        overflow: hidden;
      }
    }
  }

  .loadMoreFooter {
    margin-top: 20px;
    text-align: center;
  }
}
</style>

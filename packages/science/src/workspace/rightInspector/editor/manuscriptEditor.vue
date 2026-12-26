<template>
  <div class="manuscriptEditorRoot" :class="{ maximized }">
    <!-- 顶部格式工具栏 -->
    <div class="editorToolbar" role="toolbar" aria-label="文稿格式工具栏">
      <div class="toolbarGroup">
        <button
          type="button"
          class="toolBtn"
          :class="{ active: outlineOpen }"
          :aria-pressed="outlineOpen"
          title="大纲导航"
          @mousedown.prevent
          @click="outlineOpen = !outlineOpen">
          <icon-list-tree :size="15" aria-hidden="true" />
          <span class="btnLabel">大纲</span>
        </button>

        <template v-if="!effectiveSourceMode">
          <span class="toolSep" aria-hidden="true" />
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('heading', { level: 1 }) }"
            title="一级标题"
            @mousedown.prevent
            @click="runCmd('h1')">
            H1
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('heading', { level: 2 }) }"
            title="二级标题"
            @mousedown.prevent
            @click="runCmd('h2')">
            H2
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('heading', { level: 3 }) }"
            title="三级标题"
            @mousedown.prevent
            @click="runCmd('h3')">
            H3
          </button>
          <span class="toolSep" aria-hidden="true" />
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('bold') }"
            title="加粗"
            @mousedown.prevent
            @click="runCmd('bold')">
            <icon-bold :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('italic') }"
            title="斜体"
            @mousedown.prevent
            @click="runCmd('italic')">
            <icon-italic :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('highlight') }"
            title="高亮"
            @mousedown.prevent
            @click="runCmd('highlight')">
            <icon-highlight :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('superscript') }"
            title="上标"
            @mousedown.prevent
            @click="runCmd('superscript')">
            <icon-superscript :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('subscript') }"
            title="下标"
            @mousedown.prevent
            @click="runCmd('subscript')">
            <icon-subscript :size="14" aria-hidden="true" />
          </button>
          <span class="toolSep" aria-hidden="true" />
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('bulletList') }"
            title="无序列表"
            @mousedown.prevent
            @click="runCmd('bullet')">
            <icon-list :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('orderedList') }"
            title="有序列表"
            @mousedown.prevent
            @click="runCmd('ordered')">
            <icon-list-numbers :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            :class="{ active: editor?.isActive('blockquote') }"
            title="引用块"
            @mousedown.prevent
            @click="runCmd('quote')">
            <icon-quote :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            title="插入表格"
            @mousedown.prevent
            @click="runCmd('table')">
            <icon-table :size="14" aria-hidden="true" />
          </button>
          <span class="toolSep" aria-hidden="true" />
          <button
            type="button"
            class="toolBtn"
            title="插入行内公式 ($...$)"
            @mousedown.prevent
            @click="insertMathNode(false)">
            <icon-math :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            title="插入块级公式 ($$...$$)"
            @mousedown.prevent
            @click="insertMathNode(true)">
            <icon-sum :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolChipBtn"
            title="输入 [@ 插入工作区文献引文"
            @mousedown.prevent
            @click="triggerCitationPicker">
            <icon-at :size="13" aria-hidden="true" />
            <span>引文</span>
          </button>
          <span class="toolSep" aria-hidden="true" />
          <button
            type="button"
            class="toolBtn"
            title="撤销"
            @mousedown.prevent
            @click="runCmd('undo')">
            <icon-arrow-back-up :size="14" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="toolBtn"
            title="重做"
            @mousedown.prevent
            @click="runCmd('redo')">
            <icon-arrow-forward-up :size="14" aria-hidden="true" />
          </button>
        </template>
      </div>

      <div class="toolbarRight">
        <span
          v-if="effectiveSourceOnly"
          class="sourceOnlyTag"
          :title="forceSourceOnly ? '非 Markdown 文稿默认以源码直编以保留原始字符；如需富文本排版请先另存为 .md 副本' : '正文包含图片、脚注、引用定义或原生 HTML，已启用源码保护以防富文本序列化丢内容'">
          {{ forceSourceOnly ? "源码直编" : "源码保护" }}
        </span>
        <button
          v-else
          type="button"
          class="toolChipBtn"
          :class="{ active: sourceMode }"
          :aria-pressed="sourceMode"
          title="在所见即所得富文本与 Markdown 源码之间切换"
          @click="toggleSourceMode">
          <icon-code :size="13" aria-hidden="true" />
          <span>{{ sourceMode ? "富文本" : "源码" }}</span>
        </button>
      </div>
    </div>

    <!-- AI 修改建议汇总审阅条 -->
    <transition name="sciPanelDown">
      <div v-if="pendingSuggestions.length" class="suggestionsBanner" role="region" aria-label="AI 修改建议审阅">
        <div class="bannerMain">
          <span class="bannerBadge tabularNums">
            <icon-git-compare :size="14" aria-hidden="true" />
            <span>{{ pendingSuggestions.length }} 条待审阅修改建议</span>
          </span>
          <span v-if="driftedSuggestions.length" class="driftWarn tabularNums">
            （其中 {{ driftedSuggestions.length }} 条与当前正文存在冲突）
          </span>
        </div>

        <div class="bannerActions">
          <button
            v-if="anchoredSuggestions.length"
            type="button"
            class="bannerBtn"
            @click="stepSuggestion(-1)">
            上一条
          </button>
          <button
            v-if="anchoredSuggestions.length"
            type="button"
            class="bannerBtn"
            @click="stepSuggestion(1)">
            下一条
          </button>
          <button
            v-if="driftedSuggestions.length"
            type="button"
            class="bannerBtn"
            @click="showDriftedDrawer = !showDriftedDrawer">
            {{ showDriftedDrawer ? "收起冲突" : "查看冲突" }}
          </button>
          <button
            v-if="panelSuggestions.length"
            type="button"
            class="bannerBtn"
            @click="showSourceSuggestions = !showSourceSuggestions">
            {{ showSourceSuggestions ? "收起建议" : "查看建议" }}
          </button>
          <button
            v-if="anchoredSuggestions.length && editable !== false && !loading"
            type="button"
            class="bannerBtn accept"
            @click="acceptAllAnchored">
            全部接受
          </button>
          <button
            type="button"
            class="bannerBtn reject"
            @click="rejectAllPending">
            全部拒绝
          </button>
          <slot name="suggestionActions" />
        </div>
      </div>
    </transition>

    <!-- 建议对照面板：源码模式列出全部可定位建议；富文本模式只列跨段落、表格、链接等无法内联标注、改按 Markdown 源码定位的建议 -->
    <transition name="sciPanelDown">
      <div
        v-if="showSourceSuggestions && panelSuggestions.length"
        ref="suggestionsPanelRef"
        class="sourceSuggestionsPanel"
        role="region"
        aria-label="待审建议对照">
        <div
          v-for="item in panelSuggestions"
          :key="item.id"
          :data-suggestion-id="item.id"
          class="sourceSuggestionCard"
          :class="{ active: activeSuggestionId === item.id }">
          <div class="sourceSuggestionHead">
            <span class="sourceBadge">{{ sourceBadgeLabel(item.source) }}</span>
            <span class="sourceRationale" :title="item.rationale">{{ item.rationale }}</span>
            <div class="sourceCardBtns">
              <button v-if="effectiveSourceMode" type="button" class="miniBtn" @click="focusSourceSuggestion(item.id)">定位</button>
              <button
                v-if="editable !== false && !loading"
                type="button"
                class="miniBtn accept"
                @click="acceptSingleSourceSuggestion(item.id)">
                接受
              </button>
              <button
                type="button"
                class="miniBtn danger"
                @click="emit('resolveSuggestions', [item.id], 'rejected')">
                拒绝
              </button>
            </div>
          </div>
          <div class="sourceCompare">
            <div class="diffCol old"><strong>原文：</strong>{{ item.originalText }}</div>
            <div class="diffCol new"><strong>建议改写：</strong>{{ item.replacement.trim() ? item.replacement : "（建议删除此段）" }}</div>
          </div>
        </div>
      </div>
    </transition>

    <!-- 冲突（未命中正文）建议回退卡片列表 -->
    <transition name="sciPanelDown">
      <div v-if="showDriftedDrawer && driftedSuggestions.length" class="driftedPanel">
        <div v-for="item in driftedSuggestions" :key="item.id" class="driftedCard">
          <div class="driftedHead">
            <span class="driftTag">
              {{ ambiguousSuggestionIds.has(item.id) ? "存在多处相同原文 · 无法唯一定位" : "正文已变更 · 需人工核对" }}
            </span>
            <span class="driftRationale">{{ item.rationale }}</span>
            <div class="driftBtns">
              <button type="button" class="miniBtn" @click="copyReplacement(item.replacement)">复制建议</button>
              <button type="button" class="miniBtn danger" @click="emit('resolveSuggestions', [item.id], 'rejected')">拒绝</button>
            </div>
          </div>
          <div class="driftedCompare">
            <div class="diffCol old"><strong>原记录：</strong>{{ item.originalText }}</div>
            <div class="diffCol new"><strong>建议改写：</strong>{{ item.replacement }}</div>
          </div>
        </div>
      </div>
    </transition>

    <!-- 主编辑区（左侧可选大纲 + 右侧编辑器） -->
    <div class="editorWorkspace" :class="{ withOutline: outlineOpen }">
      <transition name="sciSlideX">
        <aside v-if="outlineOpen" class="outlineRail" aria-label="文稿大纲导航">
          <header class="outlineHead">
            <span class="outlineTitle">大纲导航</span>
            <span class="outlineCount tabularNums">{{ outlineHeadings.length }}</span>
          </header>
          <ul v-if="outlineHeadings.length" class="outlineList">
            <li v-for="(h, idx) in outlineHeadings" :key="`${h.pos}-${idx}`">
              <button
                type="button"
                class="outlineItem"
                :style="{ paddingLeft: `${(h.level - 1) * 12 + 10}px` }"
                :title="h.text"
                @click="scrollToHeading(h)">
                <span class="headingLevel tabularNums">H{{ h.level }}</span>
                <span class="headingText">{{ h.text }}</span>
              </button>
            </li>
          </ul>
          <p v-else class="outlineEmpty">添加一级至四级标题后将在此自动生成大纲目录</p>
        </aside>
      </transition>

      <div ref="surfaceWrapRef" class="editorMainPane">
        <textarea
          v-if="effectiveSourceMode"
          :key="`${directory}\0${path}`"
          ref="sourceAreaRef"
          :value="modelValue"
          :readonly="Boolean(loading) || editable === false"
          class="markdownSourceArea"
          spellcheck="false"
          aria-label="文稿源码编辑"
          @input="onSourceInput"
          @keydown.meta.s.prevent="emit('save')"
          @keydown.ctrl.s.prevent="emit('save')" />

        <div
          v-else
          ref="tiptapScrollRef"
          class="tiptapScroll"
          @pointerup="scheduleSelectionSync"
          @keyup="scheduleSelectionSync">
          <div class="writingMeasure">
            <editor-content v-if="editor" :editor="editor" class="scienceProseContent" />
          </div>
        </div>
      </div>
    </div>

    <citationPickerMenu
      ref="citationPickerRef"
      :visible="citationPicker.open"
      :query="citationPicker.query"
      :papers="papers"
      :coords="citationPicker.coords"
      v-model:highlightIndex="citationPicker.highlightIndex"
      @select="onSelectCitationPaper" />

    <citationPopover
      :visible="citationHover.open"
      :directory="directory"
      :detail="citationHover.detail"
      :papers="papers"
      @keepOpen="cancelHoverClose"
      @scheduleClose="scheduleHoverClose"
      @updateLocator="onUpdateCitationLocator"
      @openPaperPage="onOpenPaperFromPopover" />

    <editorSelectionMenu
      :visible="selectionBar.open"
      :rect="selectionBar.rect"
      :selectedText="selectionBar.selectedText"
      @rewrite="onTriggerRewrite"
      @roundtableCritique="onTriggerRoundtable"
      @quote="onTriggerQuote" />
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import type { Editor as CoreEditor } from "@tiptap/core";
import { Editor, EditorContent } from "@tiptap/vue-3";
import Highlight from "@tiptap/extension-highlight";
import { TaskItem, TaskList } from "@tiptap/extension-list";
import Subscript from "@tiptap/extension-subscript";
import Superscript from "@tiptap/extension-superscript";
import { TableKit } from "@tiptap/extension-table";
import { Markdown } from "@tiptap/markdown";
import StarterKit from "@tiptap/starter-kit";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconAt,
  IconBold,
  IconCode,
  IconGitCompare,
  IconHighlight,
  IconItalic,
  IconList,
  IconListNumbers,
  IconListTree,
  IconMath,
  IconQuote,
  IconSubscript,
  IconSum,
  IconSuperscript,
  IconTable,
} from "@tabler/icons-vue";
import type { ManuscriptSuggestion, SciencePaper } from "../../../api";
import { useScienceHost } from "../../../host";
import citationPickerMenu from "./citationPickerMenu.vue";
import citationPopover from "./citationPopover.vue";
import editorSelectionMenu from "./editorSelectionMenu.vue";
import {
  formatPandocCitation,
  scienceCitationExtension,
  type CitationHoverDetail,
} from "./citationExtension";
import { blockMathExtension, inlineMathExtension } from "./mathExtension";
import { hasUnsupportedRichMarkdown } from "./markdownSupport";
import {
  buildDocTextMap,
  matchSuggestionInDoc,
  matchSuggestionInText,
  suggestionDiffExtension,
  suggestionDiffPluginKey,
} from "./suggestionDiffExtension";

type OutlineHeading = {
  level: number;
  text: string;
  pos: number;
  line?: number;
};

const { toast, appMode, pane, writeClipboardText } = useScienceHost();
// 选区工具条是显示类状态：分屏时 Science 在屏上就保留（不论是否活动分区），单屏时等同于 Science 在前台。
const pageVisible = () => pane?.isVisible() ?? (!appMode || appMode.value === "science");

const props = withDefaults(defineProps<{
  directory: string;
  path: string;
  modelValue: string;
  papers: readonly SciencePaper[];
  suggestions: readonly ManuscriptSuggestion[];
  maximized?: boolean;
  sourceMode: boolean;
  editable?: boolean;
  loading?: boolean;
  forceSourceOnly?: boolean;
}>(), {
  editable: true,
  loading: false,
  forceSourceOnly: false,
});

const hasLossyMarkdown = computed(() =>
  !props.forceSourceOnly && hasUnsupportedRichMarkdown(props.modelValue),
);
const effectiveSourceOnly = computed(() => Boolean(props.forceSourceOnly || hasLossyMarkdown.value));
const effectiveSourceMode = computed(() => Boolean(effectiveSourceOnly.value || props.sourceMode));

const emit = defineEmits<{
  "update:modelValue": [value: string];
  "update:sourceMode": [value: boolean];
  save: [];
  acceptSuggestions: [ids: string[]];
  resolveSuggestions: [ids: string[], status: "accepted" | "rejected"];
  openPaperPage: [slug: string, page?: number];
  requestRewrite: [payload: { selectedText: string; instruction: string; contextBefore?: string; contextAfter?: string }];
  requestRoundtableCritique: [payload: { selectedText: string }];
  quoteSelection: [payload: { text: string; comment?: string }];
}>();

const editor = shallowRef<Editor>();
const surfaceWrapRef = ref<HTMLElement>();
const tiptapScrollRef = ref<HTMLElement>();
const sourceAreaRef = ref<HTMLTextAreaElement>();
const suggestionsPanelRef = ref<HTMLElement>();
const citationPickerRef = ref<InstanceType<typeof citationPickerMenu>>();

const outlineOpen = ref(Boolean(props.maximized));
const showDriftedDrawer = ref(false);
const showSourceSuggestions = ref(true);
const activeSuggestionId = ref<string | null>(null);
const outlineHeadings = ref<OutlineHeading[]>([]);

let lastEmittedMd = props.modelValue;
let suppressDocUpdate = false;
let serializeErrorNotified = false;
let hoverCloseTimer: ReturnType<typeof setTimeout> | undefined;
let selectionSyncTimer: ReturnType<typeof setTimeout> | undefined;
let selectionScrollFrame: number | null = null;

const citationPicker = reactive<{
  open: boolean;
  query: string;
  from: number;
  to: number;
  coords: { left: number; top: number };
  highlightIndex: number;
}>({
  open: false,
  query: "",
  from: 0,
  to: 0,
  coords: { left: 0, top: 0 },
  highlightIndex: 0,
});

const citationHover = reactive<{
  open: boolean;
  pinned: boolean;
  detail: CitationHoverDetail | null;
}>({
  open: false,
  pinned: false,
  detail: null,
});

const selectionBar = reactive<{
  open: boolean;
  selectedText: string;
  contextBefore: string;
  contextAfter: string;
  rect: { left: number; top: number; width: number; bottom: number } | null;
}>({
  open: false,
  selectedText: "",
  contextBefore: "",
  contextAfter: "",
  rect: null,
});

const pendingSuggestions = computed(() =>
  props.suggestions.filter(item => item.status === "pending"),
);

const suggestionMatchMap = computed(() => {
  const map = new Map<string, { matched: boolean; ambiguous: boolean; viaSource?: boolean; start?: number; end?: number }>();
  const source = props.modelValue;
  if (effectiveSourceMode.value) {
    for (const item of pendingSuggestions.value) {
      const res = matchSuggestionInText(source, item);
      map.set(item.id, {
        matched: res.matched,
        ambiguous: Boolean(res.ambiguous),
        start: res.start,
        end: res.end,
      });
    }
    return map;
  }
  const current = editor.value;
  if (!current) {
    for (const item of pendingSuggestions.value) {
      map.set(item.id, { matched: false, ambiguous: false });
    }
    return map;
  }
  const docMap = buildDocTextMap(current.state.doc);
  for (const item of pendingSuggestions.value) {
    const res = matchSuggestionInDoc(docMap, item);
    if (res.matched) {
      map.set(item.id, { matched: true, ambiguous: false });
      continue;
    }
    // 建议原文取自 Markdown 源码，跨段落、表格、链接等在富文本里没有对应的连续文字，改按源码定位，两边都找不到才算冲突。
    const inSource = matchSuggestionInText(source, item);
    map.set(item.id, {
      matched: inSource.matched,
      ambiguous: Boolean(res.ambiguous || inSource.ambiguous),
      viaSource: inSource.matched,
    });
  }
  return map;
});

const anchoredSuggestions = computed(() =>
  pendingSuggestions.value.filter(item => suggestionMatchMap.value.get(item.id)?.matched),
);

const panelSuggestions = computed(() =>
  effectiveSourceMode.value
    ? anchoredSuggestions.value
    : anchoredSuggestions.value.filter(item => suggestionMatchMap.value.get(item.id)?.viaSource),
);

const ambiguousSuggestionIds = computed(() => {
  const ids = new Set<string>();
  for (const [id, st] of suggestionMatchMap.value.entries()) {
    if (!st.matched && st.ambiguous) ids.add(id);
  }
  return ids;
});

const driftedSuggestions = computed(() => {
  const anchoredIds = new Set(anchoredSuggestions.value.map(item => item.id));
  return pendingSuggestions.value.filter(item => !anchoredIds.has(item.id));
});

watch(
  () => props.maximized,
  max => {
    if (max) outlineOpen.value = true;
  },
);

function serializeEditor(instance: CoreEditor): string | null {
  try {
    const md = instance.getMarkdown();
    serializeErrorNotified = false;
    return md;
  } catch {
    return null;
  }
}

function refreshOutline() {
  if (effectiveSourceMode.value || !editor.value) {
    const headings: OutlineHeading[] = [];
    let inFence = false;
    const lines = props.modelValue.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const trimmed = lines[i]!.trim();
      if (trimmed.startsWith("```") || trimmed.startsWith("~~~")) {
        inFence = !inFence;
        continue;
      }
      if (inFence) continue;
      const m = /^(#{1,4})\s+(.+)$/.exec(trimmed);
      if (m) headings.push({ level: m[1]!.length, text: m[2]!.trim(), pos: i, line: i + 1 });
    }
    outlineHeadings.value = headings;
    return;
  }

  const headings: OutlineHeading[] = [];
  editor.value.state.doc.descendants((node, pos) => {
    if (node.type.name === "heading") {
      const level = Number(node.attrs.level ?? 1);
      const text = node.textContent.trim();
      if (text && level >= 1 && level <= 4) {
        headings.push({ level, text, pos });
      }
    }
  });
  outlineHeadings.value = headings;
}

function syncDiffDecorations() {
  const current = editor.value;
  if (!current) return;
  const tr = current.state.tr.setMeta(suggestionDiffPluginKey, {
    suggestions: [...props.suggestions],
    activeId: activeSuggestionId.value,
  });
  current.view.dispatch(tr);
}

function clearSelectionBar() {
  selectionBar.open = false;
  selectionBar.selectedText = "";
  selectionBar.contextBefore = "";
  selectionBar.contextAfter = "";
  selectionBar.rect = null;
}

function updateCitationAutocomplete(instance: CoreEditor) {
  const { state, view } = instance;
  const { selection } = state;
  if (!selection.empty) {
    citationPicker.open = false;
    return;
  }
  const $from = selection.$from;
  if ($from.parent.type.spec.code) {
    citationPicker.open = false;
    return;
  }
  const textBefore = $from.parent.textBetween(0, $from.parentOffset, undefined, "\ufffc");
  const match = /(?:^|\s)\[@([^\s@＠\]]*)$/.exec(textBefore);
  if (!match) {
    citationPicker.open = false;
    return;
  }
  const query = match[1] ?? "";
  const triggerLen = `[@${query}`.length;
  const to = selection.from;
  const from = to - triggerLen;
  const coords = view.coordsAtPos(to);
  citationPicker.query = query;
  citationPicker.from = from;
  citationPicker.to = to;
  citationPicker.coords = { left: coords.left, top: coords.bottom };
  citationPicker.highlightIndex = 0;
  citationPicker.open = true;
}

function syncSelectionMenu() {
  const current = editor.value;
  if (!current || effectiveSourceMode.value) {
    clearSelectionBar();
    return;
  }
  const { state, view } = current;
  if (state.selection.empty) {
    clearSelectionBar();
    return;
  }
  const docMap = buildDocTextMap(state.doc);
  const { from, to } = state.selection;
  let startIdx = -1;
  let endIdx = -1;
  for (let i = 0; i < docMap.posAt.length; i++) {
    const pStart = docMap.posAt[i]!;
    const pEnd = docMap.endPosAt[i]!;
    if (pEnd > from && pStart < to) {
      if (startIdx < 0) startIdx = i;
      endIdx = i + 1;
    }
  }
  const selectedText = startIdx >= 0 && endIdx > startIdx
    ? docMap.text.slice(startIdx, endIdx).trim()
    : state.doc.textBetween(from, to, "\n").trim();
  if (!selectedText || selectedText.length < 2) {
    clearSelectionBar();
    return;
  }

  const startCoord = view.coordsAtPos(from);
  const endCoord = view.coordsAtPos(to);
  const left = Math.min(startCoord.left, endCoord.left);
  const right = Math.max(startCoord.right, endCoord.right);
  const top = Math.min(startCoord.top, endCoord.top);
  const bottom = Math.max(startCoord.bottom, endCoord.bottom);
  selectionBar.selectedText = selectedText;
  selectionBar.contextBefore = startIdx > 0 ? docMap.text.slice(Math.max(0, startIdx - 48), startIdx) : "";
  selectionBar.contextAfter = endIdx >= 0 ? docMap.text.slice(endIdx, Math.min(docMap.text.length, endIdx + 48)) : "";
  selectionBar.rect = {
    left,
    top,
    width: Math.max(24, right - left),
    bottom,
  };
  selectionBar.open = true;
}

function scheduleSelectionSync() {
  if (selectionSyncTimer) clearTimeout(selectionSyncTimer);
  selectionSyncTimer = setTimeout(syncSelectionMenu, 40);
}

function cancelHoverClose() {
  if (hoverCloseTimer) {
    clearTimeout(hoverCloseTimer);
    hoverCloseTimer = undefined;
  }
}

function scheduleHoverClose() {
  cancelHoverClose();
  if (citationHover.pinned) return;
  hoverCloseTimer = setTimeout(() => {
    citationHover.open = false;
  }, 180);
}

function buildEditor() {
  editor.value?.destroy();
  editor.value = undefined;
  serializeErrorNotified = false;
  if (props.loading || effectiveSourceMode.value) {
    refreshOutline();
    return;
  }

  const instance = new Editor({
    editable: props.editable !== false,
    extensions: [
      StarterKit.configure({
        link: { openOnClick: false },
      }),
      Markdown.configure({ markedOptions: { gfm: true } }),
      TaskList,
      TaskItem.configure({ nested: true }),
      TableKit,
      Highlight,
      Superscript,
      Subscript,
      inlineMathExtension,
      blockMathExtension,
      scienceCitationExtension.configure({
        getPapers: () => props.papers,
        onHoverEnter: detail => {
          cancelHoverClose();
          citationHover.pinned = false;
          citationHover.detail = detail;
          citationHover.open = true;
        },
        onHoverLeave: () => {
          scheduleHoverClose();
        },
        onClick: detail => {
          cancelHoverClose();
          citationHover.pinned = true;
          citationHover.detail = detail;
          citationHover.open = true;
        },
      }),
      suggestionDiffExtension.configure({
        canAccept: () => props.editable !== false && !props.loading,
        onAccept: suggestionId => {
          acceptSingleSuggestion(suggestionId);
        },
        onReject: suggestion => {
          emit("resolveSuggestions", [suggestion.id], "rejected");
        },
        onFocus: suggestion => {
          activeSuggestionId.value = suggestion.id;
          syncDiffDecorations();
        },
      }),
    ],
    content: props.modelValue || "",
    contentType: "markdown",
    editorProps: {
      attributes: {
        class: "scienceTipTapProse",
        "aria-label": "论文文稿富文本编辑器",
      },
      handleKeyDown: (_view, event) => {
        // 只认 ⌘S / Ctrl+S：⇧⌘S / Ctrl+Shift+S 是 TipTap 的删除线，不能被保存截走。
        if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "s") {
          event.preventDefault();
          emit("save");
          return true;
        }
        if (citationPicker.open) {
          const list = citationPickerRef.value?.filteredPapers ?? [];
          if (event.key === "ArrowDown" && list.length) {
            event.preventDefault();
            citationPicker.highlightIndex = (citationPicker.highlightIndex + 1) % list.length;
            return true;
          }
          if (event.key === "ArrowUp" && list.length) {
            event.preventDefault();
            citationPicker.highlightIndex = (citationPicker.highlightIndex - 1 + list.length) % list.length;
            return true;
          }
          if ((event.key === "Enter" || event.key === "Tab") && list.length) {
            event.preventDefault();
            const chosen = list[citationPicker.highlightIndex];
            if (chosen) onSelectCitationPaper(chosen);
            return true;
          }
          if (event.key === "Escape") {
            event.preventDefault();
            citationPicker.open = false;
            return true;
          }
        }
        return false;
      },
    },
    onUpdate: ({ editor: cur }) => {
      if (suppressDocUpdate) return;
      const md = serializeEditor(cur);
      if (md === null) {
        if (!serializeErrorNotified) {
          serializeErrorNotified = true;
          toast.error("Markdown 序列化异常，已保留上一次内容以防格式丢失，建议切换至源码模式编辑");
        }
        return;
      }
      lastEmittedMd = md;
      emit("update:modelValue", md);
      refreshOutline();
      updateCitationAutocomplete(cur);
    },
    onSelectionUpdate: ({ editor: cur }) => {
      updateCitationAutocomplete(cur);
      scheduleSelectionSync();
    },
  });

  editor.value = instance;
  lastEmittedMd = props.modelValue;
  refreshOutline();
  syncDiffDecorations();
}

onMounted(() => {
  buildEditor();
  document.addEventListener("pointerdown", onGlobalPointerDown, true);
  document.addEventListener("focusin", onGlobalFocusIn, true);
  window.addEventListener("scroll", onEditorScroll, true);
  window.addEventListener("resize", onEditorScroll);
});

onBeforeUnmount(() => {
  cancelHoverClose();
  if (selectionSyncTimer) clearTimeout(selectionSyncTimer);
  if (selectionScrollFrame !== null) {
    cancelAnimationFrame(selectionScrollFrame);
    selectionScrollFrame = null;
  }
  document.removeEventListener("pointerdown", onGlobalPointerDown, true);
  document.removeEventListener("focusin", onGlobalFocusIn, true);
  window.removeEventListener("scroll", onEditorScroll, true);
  window.removeEventListener("resize", onEditorScroll);
  editor.value?.destroy();
});

function repositionSelectionBar() {
  selectionScrollFrame = null;
  if (!selectionBar.open) return;
  const current = editor.value;
  if (!current || effectiveSourceMode.value || current.state.selection.empty || !pageVisible()) {
    clearSelectionBar();
    return;
  }
  const { from, to } = current.state.selection;
  const startCoord = current.view.coordsAtPos(from);
  const endCoord = current.view.coordsAtPos(to);
  const top = Math.min(startCoord.top, endCoord.top);
  const bottom = Math.max(startCoord.bottom, endCoord.bottom);
  const left = Math.min(startCoord.left, endCoord.left);
  const right = Math.max(startCoord.right, endCoord.right);
  const scrollBox = tiptapScrollRef.value?.getBoundingClientRect();
  if (scrollBox && (bottom < scrollBox.top || top > scrollBox.bottom)) {
    clearSelectionBar();
    return;
  }
  selectionBar.rect = {
    left,
    top,
    width: Math.max(24, right - left),
    bottom,
  };
}

function onEditorScroll() {
  if (!selectionBar.open || selectionScrollFrame !== null) return;
  selectionScrollFrame = requestAnimationFrame(repositionSelectionBar);
}

function onGlobalPointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (!target) return;
  if (citationHover.open && !target.closest(".citationPopover") && !target.closest(".scienceCitationChip")) {
    citationHover.pinned = false;
    citationHover.open = false;
  }
  if (citationPicker.open && !target.closest(".citationPickerMenu")) {
    citationPicker.open = false;
  }
  if (selectionBar.open && !target.closest(".editorSelectionMenu") && !editor.value?.view.dom.contains(target)) {
    clearSelectionBar();
  }
}

function onGlobalFocusIn(event: FocusEvent) {
  if (!selectionBar.open) return;
  const target = event.target as HTMLElement | null;
  if (!target) return;
  if (!target.closest(".editorSelectionMenu") && !editor.value?.view.dom.contains(target)) {
    clearSelectionBar();
  }
}

watch(pageVisible, visible => {
  if (!visible) clearSelectionBar();
});

watch(
  () => [props.directory, props.path, props.loading, effectiveSourceMode.value] as const,
  ([nextDir, nextPath], oldVal) => {
    clearSelectionBar();
    citationPicker.open = false;
    citationHover.open = false;
    if (!oldVal || oldVal[0] !== nextDir || oldVal[1] !== nextPath) {
      activeSuggestionId.value = null;
    }
    buildEditor();
  },
);

watch(
  () => props.editable,
  next => {
    // 切换可编辑状态不是改动：默认会触发 update，把刚打开的原文重排并标成未保存。
    editor.value?.setEditable(next !== false, false);
    syncDiffDecorations();
  },
);

watch(
  () => props.modelValue,
  next => {
    if (next === lastEmittedMd) {
      refreshOutline();
      return;
    }
    lastEmittedMd = next;
    if (!props.loading && !effectiveSourceMode.value && editor.value) {
      suppressDocUpdate = true;
      editor.value.commands.setContent(next || "", { contentType: "markdown" });
      suppressDocUpdate = false;
      syncDiffDecorations();
    }
    refreshOutline();
  },
);

watch(
  () => [props.suggestions, activeSuggestionId.value] as const,
  () => {
    syncDiffDecorations();
  },
  { deep: true },
);

function onSourceInput(event: Event) {
  const val = (event.target as HTMLTextAreaElement).value;
  lastEmittedMd = val;
  emit("update:modelValue", val);
  refreshOutline();
}

function toggleSourceMode() {
  if (effectiveSourceOnly.value) return;
  emit("update:sourceMode", !props.sourceMode);
}

function sourceBadgeLabel(source?: string): string {
  if (source === "roundtable") return "圆桌审校";
  if (source === "mcp") return "MCP 建议";
  if (source === "bot") return "Coda 建议";
  return "AI 修改建议";
}

function runCmd(cmd: string) {
  const cur = editor.value;
  if (!cur) return;
  const chain = cur.chain().focus();
  if (cmd === "h1") chain.toggleHeading({ level: 1 }).run();
  else if (cmd === "h2") chain.toggleHeading({ level: 2 }).run();
  else if (cmd === "h3") chain.toggleHeading({ level: 3 }).run();
  else if (cmd === "bold") chain.toggleBold().run();
  else if (cmd === "italic") chain.toggleItalic().run();
  else if (cmd === "highlight") chain.toggleHighlight().run();
  else if (cmd === "superscript") chain.toggleSuperscript().run();
  else if (cmd === "subscript") chain.toggleSubscript().run();
  else if (cmd === "bullet") chain.toggleBulletList().run();
  else if (cmd === "ordered") chain.toggleOrderedList().run();
  else if (cmd === "quote") chain.toggleBlockquote().run();
  else if (cmd === "table") chain.insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run();
  else if (cmd === "undo") chain.undo().run();
  else if (cmd === "redo") chain.redo().run();
}

function insertMathNode(displayMode: boolean) {
  const cur = editor.value;
  if (!cur) return;
  const { from, to } = cur.state.selection;
  const selected = from < to ? cur.state.doc.textBetween(from, to, " ") : "";
  cur.chain().focus().insertContent({
    type: displayMode ? "blockMath" : "inlineMath",
    attrs: { latex: selected || (displayMode ? "y = \\beta_0 + \\beta_1 x + \\varepsilon" : "x_i") },
  }).run();
}

function triggerCitationPicker() {
  const cur = editor.value;
  if (!cur) return;
  cur.chain().focus().insertContent("[@").run();
  void nextTick(() => updateCitationAutocomplete(cur));
}

function onSelectCitationPaper(paper: SciencePaper) {
  const cur = editor.value;
  if (!cur) return;
  const citeKey = paper.citeKey || paper.slug;
  cur.chain()
    .focus()
    .deleteRange({ from: citationPicker.from, to: citationPicker.to })
    .insertContent([
      { type: "scienceCitation", attrs: { citeKey, locator: "" } },
      { type: "text", text: " " },
    ])
    .run();
  citationPicker.open = false;
}

function onUpdateCitationLocator(pos: number, locator: string) {
  const cur = editor.value;
  if (!cur) return;
  cur.chain().focus().setNodeSelection(pos).updateAttributes("scienceCitation", { locator }).run();
  if (citationHover.detail) {
    citationHover.detail = { ...citationHover.detail, locator };
  }
}

function onOpenPaperFromPopover(slug: string, page?: number) {
  citationHover.pinned = false;
  citationHover.open = false;
  emit("openPaperPage", slug, page);
}

function scrollToHeading(h: OutlineHeading) {
  if (effectiveSourceMode.value) {
    const area = sourceAreaRef.value;
    if (!area || !h.line) return;
    const total = Math.max(1, props.modelValue.split(/\r?\n/).length);
    area.scrollTop = Math.round(((h.line - 1) / total) * area.scrollHeight);
    area.focus();
    return;
  }
  const cur = editor.value;
  if (!cur) return;
  cur.chain().focus().setTextSelection(h.pos + 1).scrollIntoView().run();
}

function focusSourceSuggestion(suggestionId: string) {
  const suggestion = pendingSuggestions.value.find(item => item.id === suggestionId);
  if (!suggestion) return;
  const matched = matchSuggestionInText(props.modelValue, suggestion);
  if (!matched.matched) {
    toast.warning(
      matched.ambiguous
        ? "文稿中存在多处相同原文，无法唯一定位，请手动核对"
        : "该建议对应原文已被修改，无法在当前源码中定位",
    );
    return;
  }
  activeSuggestionId.value = suggestionId;
  const area = sourceAreaRef.value;
  if (!area) return;
  const before = props.modelValue.slice(0, matched.start);
  const lineIndex = before.split(/\r?\n/).length - 1;
  const totalLines = Math.max(1, props.modelValue.split(/\r?\n/).length);
  area.focus();
  area.setSelectionRange(matched.start, matched.end);
  area.scrollTop = Math.max(0, Math.round((lineIndex / totalLines) * area.scrollHeight) - area.clientHeight / 3);
}

// 把按源码改好的全文写回；富文本模式同步重载编辑器，未改动部分保持原 Markdown 写法。
function commitSourceText(nextText: string) {
  lastEmittedMd = nextText;
  const cur = editor.value;
  if (!effectiveSourceMode.value && cur) {
    suppressDocUpdate = true;
    try {
      cur.commands.setContent(nextText, { contentType: "markdown" });
    } finally {
      suppressDocUpdate = false;
    }
  }
  emit("update:modelValue", nextText);
}

// 在同一份源码上从后往前替换，重叠的建议留待下次处理。
function replaceInSource(items: readonly ManuscriptSuggestion[]) {
  const targets = items
    .map(item => ({ item, anchor: matchSuggestionInText(props.modelValue, item) }))
    .filter(x => x.anchor.matched)
    .sort((a, b) => b.anchor.start - a.anchor.start);
  let text = props.modelValue;
  const acceptedIds: string[] = [];
  let prevStart = Number.POSITIVE_INFINITY;
  for (const { item, anchor } of targets) {
    if (anchor.end > prevStart) continue;
    text = `${text.slice(0, anchor.start)}${item.replacement}${text.slice(anchor.end)}`;
    prevStart = anchor.start;
    acceptedIds.push(item.id);
  }
  return { text, acceptedIds, matchedIds: new Set(targets.map(x => x.item.id)) };
}

function acceptSingleSourceSuggestion(suggestionId: string) {
  if (props.editable === false || props.loading) return;
  const suggestion = pendingSuggestions.value.find(item => item.id === suggestionId);
  if (!suggestion) return;
  const matched = matchSuggestionInText(props.modelValue, suggestion);
  if (!matched.matched) {
    toast.warning(
      matched.ambiguous
        ? "文稿中存在多处相同原文，无法唯一定位，请先手动核对或补充上下文"
        : "该建议对应原文已被修改，请先核对冲突内容",
    );
    return;
  }
  const nextText = `${props.modelValue.slice(0, matched.start)}${suggestion.replacement}${props.modelValue.slice(matched.end)}`;
  commitSourceText(nextText);
  emit("acceptSuggestions", [suggestion.id]);
}

function acceptSingleSuggestion(suggestionId: string) {
  const cur = editor.value;
  if (!cur || props.editable === false || props.loading || effectiveSourceMode.value) return;
  const suggestion = pendingSuggestions.value.find(item => item.id === suggestionId);
  if (!suggestion) return;
  const docMap = buildDocTextMap(cur.state.doc);
  const matched = matchSuggestionInDoc(docMap, suggestion);
  if (!matched.matched) {
    toast.warning(
      matched.ambiguous
        ? "文稿中存在多处相同原文，无法唯一定位，请先手动核对或补充上下文"
        : "该建议对应原文已被修改，请先核对冲突内容",
    );
    return;
  }
  const targetRange = { from: matched.from, to: matched.to };
  const chain = cur.chain().focus().deleteRange(targetRange);
  if (suggestion.replacement) {
    chain.insertContentAt(targetRange.from, suggestion.replacement, { contentType: "markdown" });
  }
  chain.run();
  emit("acceptSuggestions", [suggestion.id]);
}

function acceptAllAnchored() {
  if (props.editable === false || props.loading) return;
  let remaining = anchoredSuggestions.value;
  const acceptedIds: string[] = [];
  let needsSource = effectiveSourceMode.value;
  if (panelSuggestions.value.length) {
    const replaced = replaceInSource(remaining);
    if (replaced.acceptedIds.length) commitSourceText(replaced.text);
    acceptedIds.push(...replaced.acceptedIds);
    // 源码里能定位但因重叠跳过的不再按富文本匹配，免得改到别处相同的文字。
    remaining = remaining.filter(item => !replaced.matchedIds.has(item.id));
    // 新内容带图片、脚注等富文本存不下的写法时即将转入源码保护，其余建议留到那时处理。
    needsSource ||= hasUnsupportedRichMarkdown(replaced.text);
  }
  const cur = editor.value;
  if (needsSource || !cur) {
    if (acceptedIds.length) emit("acceptSuggestions", acceptedIds);
    return;
  }
  const docMap = buildDocTextMap(cur.state.doc);
  const targets = remaining
    .map(item => ({ item, anchor: matchSuggestionInDoc(docMap, item) }))
    .filter(x => x.anchor.matched)
    .sort((a, b) => b.anchor.from - a.anchor.from);

  let prevStart = Number.POSITIVE_INFINITY;
  for (const { item, anchor } of targets) {
    if (anchor.to > prevStart) continue;
    const chain = cur.chain().deleteRange({ from: anchor.from, to: anchor.to });
    if (item.replacement) {
      chain.insertContentAt(anchor.from, item.replacement, { contentType: "markdown" });
    }
    chain.run();
    prevStart = anchor.from;
    acceptedIds.push(item.id);
  }
  if (acceptedIds.length) {
    emit("acceptSuggestions", acceptedIds);
  }
}

function rejectAllPending() {
  const ids = pendingSuggestions.value.map(item => item.id);
  if (ids.length) emit("resolveSuggestions", ids, "rejected");
}

function stepSuggestion(delta: number) {
  const list = anchoredSuggestions.value;
  if (!list.length) return;
  const idx = list.findIndex(item => item.id === activeSuggestionId.value);
  const nextIdx = idx < 0 ? 0 : (idx + delta + list.length) % list.length;
  const chosen = list[nextIdx]!;
  if (effectiveSourceMode.value) {
    focusSourceSuggestion(chosen.id);
    return;
  }
  activeSuggestionId.value = chosen.id;
  syncDiffDecorations();
  const inPanel = Boolean(suggestionMatchMap.value.get(chosen.id)?.viaSource);
  if (inPanel) showSourceSuggestions.value = true;
  void nextTick(() => {
    const el = (inPanel ? suggestionsPanelRef : tiptapScrollRef).value?.querySelector<HTMLElement>(`[data-suggestion-id="${chosen.id}"]`);
    el?.scrollIntoView({ behavior: "smooth", block: "center" });
  });
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

async function copyReplacement(text: string) {
  try {
    if (isLinux && writeClipboardText) await writeClipboardText(text);
    else await navigator.clipboard.writeText(text);
    toast.success("已复制建议文本");
  } catch {
    toast.error("复制失败");
  }
}

function onTriggerRewrite(instruction: string) {
  const text = selectionBar.selectedText;
  const contextBefore = selectionBar.contextBefore;
  const contextAfter = selectionBar.contextAfter;
  clearSelectionBar();
  if (!text) return;
  emit("requestRewrite", { selectedText: text, instruction, contextBefore, contextAfter });
}

function onTriggerRoundtable() {
  const text = selectionBar.selectedText;
  clearSelectionBar();
  if (!text) return;
  emit("requestRoundtableCritique", { selectedText: text });
}

function onTriggerQuote(comment?: string) {
  const text = selectionBar.selectedText;
  clearSelectionBar();
  if (!text) return;
  emit("quoteSelection", { text, ...(comment?.trim() ? { comment: comment.trim() } : {}) });
}

function insertMarkdownAtEnd(markdown: string) {
  const cur = editor.value;
  const trimmed = markdown.trim();
  if (!trimmed) return;
  if (effectiveSourceMode.value || !cur) {
    const base = props.modelValue.trimEnd();
    const next = base ? `${base}\n\n${trimmed}\n` : `${trimmed}\n`;
    lastEmittedMd = next;
    emit("update:modelValue", next);
    return;
  }
  if (cur.isEmpty) {
    cur.commands.setContent(trimmed, { contentType: "markdown" });
    cur.commands.focus("end");
    return;
  }
  const endPos = cur.state.doc.content.size;
  cur.chain()
    .focus("end")
    .insertContentAt(endPos, `\n\n${trimmed}\n`, { contentType: "markdown" })
    .scrollIntoView()
    .run();
}

function insertCitationAtCursor(citeKey: string, locator?: string) {
  const md = formatPandocCitation(citeKey, locator);
  const cur = editor.value;
  if (effectiveSourceMode.value || !cur) {
    insertMarkdownAtEnd(md);
    return;
  }
  cur.chain()
    .focus()
    .insertContent([
      { type: "scienceCitation", attrs: { citeKey, locator: locator ?? "" } },
      { type: "text", text: " " },
    ])
    .run();
}

defineExpose({
  insertMarkdownAtEnd,
  insertCitationAtCursor,
  refreshOutline,
});
</script>

<style scoped lang="scss">
.manuscriptEditorRoot {
  display: flex;
  flex-direction: column;
  flex: 1;
  width: 100%;
  min-height: 0;
  overflow: hidden;

  .editorToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    padding: var(--uiSpace6) var(--uiSpace12);
    border-top: 1px solid var(--uiBorderSubtle);
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: transparent;

    .toolbarGroup {
      display: flex;
      align-items: center;
      gap: 2px;
      flex: 1;
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;

      &::-webkit-scrollbar {
        display: none;
      }
    }

    .toolbarRight {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex-shrink: 0;
    }

    .toolSep {
      flex-shrink: 0;
      width: 1px;
      height: 14px;
      margin: 0 var(--uiSpace4);
      background: var(--uiBorderSubtle);
    }

    .toolBtn,
    .toolChipBtn {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      flex-shrink: 0;
      height: 26px;
      padding: 0 7px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:active {
        transform: scale(0.94);
      }

      // 切换按钮选中用 fillStrong + 主文字（规则 2，D69），不用品牌色。
      &.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }
    }

    .toolChipBtn {
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
    }

    .sourceOnlyTag {
      display: inline-flex;
      align-items: center;
      height: 24px;
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }
  }

  .suggestionsBanner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    padding: var(--uiSpace6) var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: var(--uiSuccessTint);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);

    .bannerMain {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace6);

      .bannerBadge {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        color: var(--uiSuccessText);
        font-weight: 600;
      }

      .driftWarn {
        color: var(--uiWarningText);
      }
    }

    .bannerActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace4);

      .bannerBtn {
        height: 24px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillDefault);
        }

        &:active {
          transform: scale(0.96);
        }

        &.accept {
          background: var(--uiSuccessIcon);
          color: #fff;
        }

        &.reject {
          background: var(--uiDangerTint);
          color: var(--uiDangerText);
        }
      }
    }
  }

  .sourceSuggestionsPanel {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    max-height: 210px;
    overflow-y: auto;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: transparent;

    .sourceSuggestionCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace8);
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      font-size: var(--uiFontCaption);

      &.active {
        border-color: var(--uiSuccessIcon);
        box-shadow: 0 0 0 1px var(--uiSuccessIcon);
      }

      .sourceSuggestionHead {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .sourceBadge {
          flex-shrink: 0;
          padding: 1px var(--uiSpace6);
          border-radius: var(--uiRadiusFull);
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
          font-weight: 600;
        }

        .sourceRationale {
          flex: 1;
          min-width: 0;
          color: var(--uiTextSecondary);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .sourceCardBtns {
          display: flex;
          flex-shrink: 0;
          gap: var(--uiSpace4);

          .miniBtn {
            height: 22px;
            padding: 0 var(--uiSpace8);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontCaption);
            cursor: pointer;

            &.accept {
              background: var(--uiSuccessIcon);
              color: #fff;
            }

            &.danger {
              background: var(--uiDangerTint);
              color: var(--uiDangerText);
            }
          }
        }
      }

      .sourceCompare {
        display: grid;
        grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
        gap: var(--uiSpace6);

        .diffCol {
          padding: var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          line-height: 1.45;
          word-break: break-word;

          &.old {
            background: var(--uiDangerTint);
          }

          &.new {
            background: var(--uiSuccessTint);
          }
        }
      }
    }
  }

  .driftedPanel {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    max-height: 180px;
    overflow-y: auto;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: var(--uiWarningTint);

    .driftedCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      font-size: var(--uiFontCaption);

      .driftedHead {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .driftTag {
          color: var(--uiWarningText);
          font-weight: 600;
        }

        .driftRationale {
          flex: 1;
          min-width: 0;
          color: var(--uiTextSecondary);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .driftBtns {
          display: flex;
          gap: var(--uiSpace4);

          .miniBtn {
            height: 22px;
            padding: 0 var(--uiSpace8);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontCaption);
            cursor: pointer;

            &.danger {
              background: var(--uiDangerTint);
              color: var(--uiDangerText);
            }
          }
        }
      }

      .driftedCompare {
        display: grid;
        grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
        gap: var(--uiSpace6);

        .diffCol {
          padding: var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          line-height: 1.45;
          word-break: break-word;

          &.old {
            background: var(--uiDangerTint);
          }

          &.new {
            background: var(--uiSuccessTint);
          }
        }
      }
    }
  }

  .editorWorkspace {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;

    .outlineRail {
      display: flex;
      flex-direction: column;
      flex-shrink: 0;
      width: 204px;
      border-right: 1px solid var(--uiBorderSubtle);
      background: transparent;
      overflow: hidden;

      .outlineHead {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: var(--uiSpace8) var(--uiSpace10);
        border-bottom: 1px solid var(--uiBorderSubtle);

        .outlineTitle {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 600;
        }

        .outlineCount {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
        }
      }

      .outlineList {
        flex: 1;
        margin: 0;
        padding: var(--uiSpace6) 0;
        list-style: none;
        overflow-y: auto;

        .outlineItem {
          display: flex;
          align-items: baseline;
          gap: var(--uiSpace6);
          width: 100%;
          padding: var(--uiSpace4) var(--uiSpace10);
          border: 0;
          background: transparent;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          text-align: left;
          cursor: pointer;

          &:hover {
            background: var(--uiFillSubtle);
            color: var(--uiTextPrimary);
          }

          .headingLevel {
            flex-shrink: 0;
            color: var(--uiTextTertiary);
            font-family: var(--uiFontMono);
            font-size: 10px;
          }

          .headingText {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }
      }

      .outlineEmpty {
        margin: 0;
        padding: var(--uiSpace12);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: 1.5;
      }
    }

    .editorMainPane {
      display: flex;
      flex: 1;
      min-width: 0;
      min-height: 0;
      overflow: hidden;

      .markdownSourceArea {
        flex: 1;
        width: 100%;
        height: 100%;
        padding: var(--uiSpace16);
        border: 0;
        outline: none;
        resize: none;
        background: transparent;
        color: var(--uiTextPrimary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);
        caret-color: var(--uiBrand);
      }

      .tiptapScroll {
        flex: 1;
        min-width: 0;
        overflow-y: auto;
        padding: var(--uiSpace16);

        .writingMeasure {
          width: 100%;
          margin: 0 auto;
        }
      }
    }
  }

  &.maximized {
    .editorWorkspace .editorMainPane .tiptapScroll {
      padding: var(--uiSpace24) var(--uiSpace32);

      .writingMeasure {
        max-width: 760px;
      }
    }

    .editorWorkspace .outlineRail {
      width: 236px;
    }
  }

  .scienceProseContent {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontProse);
    line-height: var(--uiLineProse);

    :deep(.ProseMirror) {
      min-height: 360px;
      outline: none;

      > :first-child {
        margin-top: 0;
      }

      h1,
      h2 {
        font-family: var(--uiFontSerif);
        font-weight: 600;
        letter-spacing: -0.012em;
        margin: var(--uiSpace16) 0 var(--uiSpace8);
      }

      h1 { font-size: var(--uiFontHeading); line-height: var(--uiLineHeading); }
      h2 { font-size: var(--uiFontTitle); line-height: var(--uiLineTitle); }

      h3,
      h4 {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        margin: var(--uiSpace12) 0 var(--uiSpace6);
      }

      p {
        margin: 0 0 var(--uiSpace10);
      }

      blockquote {
        margin: var(--uiSpace10) 0;
        padding: var(--uiSpace6) var(--uiSpace12);
        border-left: 3px solid var(--uiBorderDefault);
        background: var(--uiFillSubtle);
        border-radius: 0 var(--uiRadiusSm) var(--uiRadiusSm) 0;
        font-family: var(--uiFontSerif);
        color: var(--uiTextSecondary);
      }

      ul,
      ol {
        margin: 0 0 var(--uiSpace10);
        padding-left: var(--uiSpace20);
      }

      table {
        width: 100%;
        border-collapse: collapse;
        margin: var(--uiSpace12) 0;
        font-size: var(--uiFontBodySm);
      }

      th,
      td {
        padding: var(--uiSpace6) var(--uiSpace8);
        border: 1px solid var(--uiBorderSubtle);
        text-align: left;
      }

      th {
        background: var(--uiFillSubtle);
        font-weight: 600;
      }

      code {
        padding: 1px 4px;
        border-radius: 4px;
        background: var(--uiFillSubtle);
        font-family: var(--uiFontMono);
        font-size: 0.9em;
      }

      pre {
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        overflow-x: auto;
      }

      mark {
        padding: 0 2px;
        border-radius: 3px;
        background: var(--uiWarningTint);
      }

      .scienceCitationChip {
        display: inline-flex;
        align-items: center;
        padding: 0 var(--uiSpace6);
        margin: 0 2px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: 0.88em;
        font-weight: 500;
        line-height: 1.5;
        cursor: pointer;
        user-select: none;
        vertical-align: baseline;

        &:hover {
          background: var(--uiBrandContainer);
        }
      }

      .scienceInlineMath {
        display: inline-flex;
        align-items: center;
        padding: 0 3px;
        border-radius: 4px;
        cursor: pointer;

        &:hover {
          background: var(--uiFillSubtle);
        }
      }

      .scienceBlockMath {
        margin: var(--uiSpace12) 0;
        padding: var(--uiSpace10) var(--uiSpace12);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
        text-align: center;
        cursor: pointer;

        &:hover {
          background: var(--uiFillDefault);
        }
      }

      .mathEmpty {
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
      }

      .mathEditBox {
        display: inline-flex;
        width: 100%;

        .mathSourceInput {
          width: 100%;
          min-width: 160px;
          padding: 3px 6px;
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
      }

      .scienceDiffDel {
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
        text-decoration: line-through;
        border-radius: 3px;

        &.active {
          outline: 2px solid var(--uiDangerIcon);
        }
      }

      .scienceDiffWidget {
        display: inline-flex;
        flex-direction: column;
        gap: 4px;
        max-width: 100%;
        margin: 4px 0 4px 6px;
        padding: var(--uiSpace6) var(--uiSpace8);
        border: 1px solid var(--uiSuccessIcon);
        border-radius: var(--uiRadiusSm);
        background: var(--uiSuccessTint);
        vertical-align: middle;

        &.active {
          box-shadow: 0 0 0 2px var(--uiBrandContainer);
        }

        .diffInsText {
          color: var(--uiSuccessText);
          font-size: var(--uiFontBodySm);
          line-height: 1.5;
          white-space: pre-wrap;
        }

        .diffMetaRow {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          gap: var(--uiSpace6);
          font-size: var(--uiFontCaption);

          .diffSourceBadge {
            padding: 1px 6px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            color: var(--uiBrandText);
            font-weight: 600;
          }

          .diffRationale {
            flex: 1;
            min-width: 120px;
            color: var(--uiTextSecondary);
          }

          .diffActionBtn {
            height: 22px;
            padding: 0 var(--uiSpace8);
            border: 0;
            border-radius: var(--uiRadiusFull);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            cursor: pointer;

            &.accept {
              background: var(--uiSuccessIcon);
              color: #fff;
            }

            &.reject {
              background: var(--uiBgElevated);
              color: var(--uiDangerText);
            }
          }
        }
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}
</style>

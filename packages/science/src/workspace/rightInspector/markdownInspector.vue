<template>
  <section class="markdownInspector" :aria-busy="loading">
    <div v-if="!item" class="emptyInspector">
      <icon-notes :size="36" class="emptyIcon" aria-hidden="true" />
      <p class="emptyTitle">未选择知识卡或文稿</p>
      <p class="emptyDesc">在左栏选择「知识卡片」或「文稿」，即可在所见即所得富文本中写作、输入 [@ 插入文献引文并审阅 AI 修改建议。</p>
    </div>

    <div v-else-if="loadError" class="errorState" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ loadError }}</span>
      <actionButton variant="secondary" size="compact" compactTouch @click="loadFile">重试</actionButton>
    </div>

    <template v-else>
      <header class="docHeader">
        <div class="docTopRow">
          <div class="docTitleBox" :title="item.path">
            <h3 class="docTitle">{{ parsed.frontmatter?.title || item.title || item.slug }}</h3>
            <span class="docPath">{{ item.path }}</span>
          </div>

          <div class="docActions">
            <button
              v-if="item.kind === 'knowledge' && !item.workspaceFile"
              type="button"
              class="pinBtn"
              :class="{ pinned: isPinned }"
              :aria-pressed="isPinned"
              @click="emit('togglePin', { kind: 'knowledge', id: item.path, path: item.path, title: parsed.frontmatter?.title || item.title || item.slug })">
              <icon-pin :size="13" aria-hidden="true" />
              <span>{{ isPinned ? "已固定" : "固定" }}</span>
            </button>

            <button
              v-if="!readOnlyOriginal"
              type="button"
              class="pinBtn"
              :disabled="!isCurrentDocLoaded"
              title="以此文稿为底本启动标红标黄审校或三审三校"
              @click="emit('openOcrWorkflow', item.path)">
              <icon-scan :size="13" aria-hidden="true" />
              <span>三审三校</span>
            </button>

            <div v-if="!item.workspaceFile" ref="exportMenuWrapRef" class="exportMenuWrap">
              <button
                type="button"
                class="pinBtn"
                :class="{ active: exportMenuOpen }"
                :disabled="!isCurrentDocLoaded || exportingFormat !== null || applyingTrackChanges"
                aria-haspopup="menu"
                :aria-expanded="exportMenuOpen"
                title="导出为 .docx / 修订版 .docx / .doc / .rtf / .tex / .html / .md / .txt"
                @click="exportMenuOpen = !exportMenuOpen">
                <icon-download :size="13" aria-hidden="true" />
                <span>{{ exportingFormat === "docxTrackChanges" ? "导出修订…" : exportingFormat ? `导出 ${exportingFormat.toUpperCase()}…` : "导出" }}</span>
              </button>
              <transition name="sciPopover">
                <div v-if="exportMenuOpen" class="exportDropdown" data-placement="bottom" role="menu" aria-label="选择导出格式">
                  <button
                    v-for="opt in exportFormatOptions"
                    :key="opt.format"
                    type="button"
                    class="exportOption"
                    role="menuitem"
                    @click="exportAs(opt.format)">
                    <span class="exportLabel">{{ opt.label }}</span>
                    <span class="exportExt">{{ opt.extLabel }}</span>
                  </button>
                </div>
              </transition>
            </div>

            <actionButton
              v-if="!readOnlyOriginal"
              variant="ink"
              size="compact"
              compactTouch
              :loading="saving"
              :disabled="!isCurrentDocLoaded || !dirty || saving || applyingTrackChanges"
              @click="saveFile">
              <icon-device-floppy v-if="!saving" :size="13" aria-hidden="true" />
              <span>{{ dirty ? "保存" : "已保存" }}</span>
            </actionButton>
          </div>
        </div>

        <transition name="sciPanelDown" mode="out-in">
          <div v-if="editMode === 'ole2Upgrade'" key="ole2" class="compatOriginBanner" role="status">
            <span class="compatText">旧版 .doc 格式，建议转换为 .md 或升级为 .docx 以支持样式保留与 Word 修订</span>
            <div class="bannerBtnGroup">
              <button type="button" class="convertMdBtn" :disabled="!isCurrentDocLoaded || saving || upgradingDocx || applyingTrackChanges" @click="convertOriginalToMarkdown">
                转为 .md
              </button>
              <button
                type="button"
                class="convertMdBtn"
                :disabled="!isCurrentDocLoaded || saving || upgradingDocx || applyingTrackChanges"
                @click="upgradeToDocx">
                {{ upgradingDocx ? "升级中…" : "升级为 .docx" }}
              </button>
            </div>
          </div>

          <div v-else-if="readOnlyOriginal" key="readonly" class="compatOriginBanner" role="status">
            <span class="compatText">
              {{ lossyBlockers.length ? `原稿包含${lossyBlockers.join("、")}，为避免丢失原生内容已设为只读；转换副本后可编辑` : item.workspaceFile ? (editableTargetPath ? "只读预览，转换副本后可在文稿中编辑" : "只读预览") : "只读原件，转换后可编辑" }}
            </span>
            <div class="bannerBtnGroup">
              <button v-if="!item.workspaceFile || editableTargetPath" type="button" class="convertMdBtn" :disabled="!isCurrentDocLoaded || saving || upgradingDocx || applyingTrackChanges" @click="convertOriginalToMarkdown">
                转为 .md
              </button>
              <button v-if="!item.workspaceFile" type="button" class="convertMdBtn" :disabled="!isCurrentDocLoaded || saving || upgradingDocx || applyingTrackChanges" @click="upgradeToDocx">
                {{ upgradingDocx ? "转换中…" : "转为 .docx" }}
              </button>
            </div>
          </div>

          <div v-else-if="isNonMarkdownSource" key="sourceOnly" class="compatOriginBanner" role="status">
            <span class="compatText">非 Markdown 文稿默认以源码直编以保留原始字符；如需富文本排版，可另存为 .md 副本</span>
            <button type="button" class="convertMdBtn" :disabled="!isCurrentDocLoaded || saving || upgradingDocx || applyingTrackChanges" @click="convertOriginalToMarkdown">
              {{ saving ? "另存中…" : "另存为 .md 副本" }}
            </button>
          </div>

          <div v-else-if="hasLossyRichMarkdown" key="lossyMarkdown" class="compatOriginBanner" role="status">
            <span class="compatText">当前正文包含图片、脚注、链接引用定义或原生 HTML，已自动启用源码保护以防富文本切换丢内容</span>
          </div>
        </transition>

        <!-- YAML Frontmatter 溯源徽章栏 -->
        <div v-if="hasProvenance" class="provenanceBar" aria-label="来源溯源信息">
          <span v-if="createdAtText" class="provTag tabularNums">
            <icon-clock :size="12" aria-hidden="true" />
            <span>{{ createdAtText }}</span>
          </span>
          <span v-if="voteSummaryText" class="provTag info">
            <icon-gavel :size="12" aria-hidden="true" />
            <span>{{ voteSummaryText }}</span>
          </span>
          <span
            v-for="seat in seatBadges"
            :key="`${seat.roleName}:${seat.modelId}`"
            class="provTag">
            {{ seat.roleName }} · {{ seat.modelId }}
          </span>
          <button
            v-for="paperSlug in citedPapers"
            :key="paperSlug"
            type="button"
            class="citedPaperChip"
            :title="`点击在文献对照中打开 ${paperSlug}`"
            @click="emit('openPaper', paperSlug)">
            <icon-book :size="12" aria-hidden="true" />
            <span>{{ paperSlug }}</span>
          </button>
        </div>
      </header>

      <div class="docBody">
        <manuscriptEditor
          ref="editorRef"
          v-model="editableBody"
          v-model:sourceMode="sourceMode"
          :directory="directory"
          :path="item.path"
          :papers="papers"
          :suggestions="suggestions"
          :maximized="maximized"
          :loading="loading"
          :editable="!loading && !readOnlyOriginal && !loadError && !applyingTrackChanges"
          :forceSourceOnly="forceSourceOnlyEditor"
          @save="saveFile()"
          @acceptSuggestions="onAcceptSuggestions"
          @resolveSuggestions="onResolveSuggestions"
          @openPaperPage="(slug, page) => emit('openPaper', slug, page)"
          @requestRewrite="handleRequestRewrite"
          @requestRoundtableCritique="payload => emit('requestRoundtableCritique', { path: item!.path, ...payload })"
          @quoteSelection="payload => emit('quoteSelection', { path: item!.path, kind: item!.kind, title: parsed.frontmatter?.title || item!.title || item!.slug, text: payload.text, ...(payload.comment ? { comment: payload.comment } : {}) })">
          <template #suggestionActions>
            <button
              v-if="isDocxExt && !readOnlyOriginal"
              type="button"
              class="wordTrackBtn"
              :disabled="!isCurrentDocLoaded || applyingTrackChanges || saving"
              title="将待审建议以 Word 原生修订与批注写回当前 .docx"
              @click="applyTrackChangesToWord">
              {{ applyingTrackChanges ? "写入修订中…" : "写入 Word 修订" }}
            </button>
            <button
              v-else
              type="button"
              class="wordTrackBtn"
              :disabled="!isCurrentDocLoaded || exportingFormat !== null || saving || applyingTrackChanges"
              title="导出带 Word 原生修订与批注的 .docx 副本"
              @click="exportAs('docxTrackChanges')">
              {{ exportingFormat === "docxTrackChanges" ? "导出修订中…" : "导出 Word 修订" }}
            </button>
          </template>
        </manuscriptEditor>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconAlertCircle, IconBook, IconClock, IconDeviceFloppy, IconDownload, IconGavel, IconNotes, IconPin, IconScan } from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type ManuscriptEditMode,
  type ManuscriptExportFormat,
  type ManuscriptSuggestion,
  type PinnedReference,
  type ScienceMarkdownItem,
  type SciencePaper,
} from "../../api";
import { formatScienceTime, parseMarkdownFrontmatter, splitRawFrontmatter } from "../../format";
import { useScienceHost } from "../../host";
import { hasUnsupportedRichMarkdown } from "./editor/markdownSupport";
import manuscriptEditor from "./editor/manuscriptEditor.vue";

const {
  toast,
  components: { actionButton },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  item: ScienceMarkdownItem | null;
  papers: readonly SciencePaper[];
  pinnedRefs: readonly PinnedReference[];
  maximized?: boolean;
}>();

const emit = defineEmits<{
  togglePin: [refItem: PinnedReference];
  openPaper: [slug: string, page?: number];
  openOcrWorkflow: [path: string];
  switchDocument: [item: ScienceMarkdownItem];
  requestRewrite: [payload: { path: string; selectedText: string; instruction: string; contextBefore?: string; contextAfter?: string }];
  requestRoundtableCritique: [payload: { path: string; selectedText: string }];
  quoteSelection: [payload: { path: string; kind: "knowledge" | "manuscript"; title: string; text: string; comment?: string }];
  saved: [];
}>();

const editorRef = ref<InstanceType<typeof manuscriptEditor>>();
const loading = ref(false);
const loadedPath = ref("");
const saving = ref(false);
const loadError = ref("");
const sourceMode = ref(false);
const frontmatterPrefix = ref("");
const bodyContent = ref("");
const savedFullContent = ref("");
const revision = ref<string | undefined>();
const readOnlyOriginal = ref(false);
const editMode = ref<ManuscriptEditMode>("text");
const sourceFormat = ref("");
const lossyBlockers = ref<string[]>([]);
const editableTargetPath = ref("");
const exportMenuOpen = ref(false);
const exportingFormat = ref<ManuscriptExportFormat | null>(null);
const applyingTrackChanges = ref(false);
const upgradingDocx = ref(false);
const exportMenuWrapRef = ref<HTMLElement>();
const suggestions = ref<ManuscriptSuggestion[]>([]);
let controller: AbortController | undefined;
let suggestionsController: AbortController | undefined;
let loadSeq = 0;
let suggestionsSeq = 0;
const pendingInserts = ref<string[]>([]);

const nonMarkdownSourceExts = new Set(["txt", "text", "tex", "latex", "rst", "adoc", "asciidoc", "org"]);

const markdownExts = new Set(["md", "markdown", "mdx"]);

// 按源码显示的纯文本；「其他文件」还包括代码、数据等任意文本。
function isPlainSource(format: string, mode?: ManuscriptEditMode): boolean {
  const ext = format.toLowerCase();
  return nonMarkdownSourceExts.has(ext)
    || Boolean(props.item?.workspaceFile && mode === "text" && !markdownExts.has(ext));
}

const exportFormatOptions: readonly { format: ManuscriptExportFormat; label: string; extLabel: string }[] = [
  { format: "docx", label: "Word 文档", extLabel: ".docx" },
  { format: "docxTrackChanges", label: "Word 修订版", extLabel: ".docx" },
  { format: "doc", label: "Word 兼容版", extLabel: ".doc" },
  { format: "rtf", label: "RTF 富文本", extLabel: ".rtf" },
  { format: "tex", label: "学术 LaTeX", extLabel: ".tex" },
  { format: "html", label: "网页单文件", extLabel: ".html" },
  { format: "md", label: "Markdown 原文", extLabel: ".md" },
  { format: "txt", label: "纯文本", extLabel: ".txt" },
];

const isDocxExt = computed(() => /^(docx|docm)$/i.test(sourceFormat.value));
const isCurrentDocLoaded = computed(() =>
  Boolean(props.item && !loading.value && !loadError.value && loadedPath.value === props.item.path),
);
const isNonMarkdownSource = computed(() => Boolean(loadedPath.value) && isPlainSource(sourceFormat.value, editMode.value));
const hasLossyRichMarkdown = computed(() =>
  !isNonMarkdownSource.value && !readOnlyOriginal.value && hasUnsupportedRichMarkdown(bodyContent.value),
);
const forceSourceOnlyEditor = computed(() => isNonMarkdownSource.value || hasLossyRichMarkdown.value);

const fullContent = computed(() => `${frontmatterPrefix.value}${bodyContent.value}`);
const editableBody = computed({
  get: () => bodyContent.value,
  set: (val: string) => {
    bodyContent.value = val;
  },
});

const dirty = computed(() => fullContent.value !== savedFullContent.value);
const parsed = computed(() => parseMarkdownFrontmatter(fullContent.value));

const isPinned = computed(() =>
  Boolean(props.item && props.pinnedRefs.some(refItem => refItem.kind === "knowledge" && refItem.id === props.item!.path)),
);

const createdAtText = computed(() => {
  const raw = parsed.value.frontmatter?.createdAt ?? props.item?.createdAt;
  return raw ? formatScienceTime(raw) : "";
});

const voteSummaryText = computed(() => parsed.value.frontmatter?.voteSummary ?? props.item?.voteSummary ?? "");
const seatBadges = computed(() => parsed.value.frontmatter?.seats ?? props.item?.seats ?? []);
const citedPapers = computed(() => {
  const fromYaml = parsed.value.frontmatter?.citedPapers ?? [];
  const fromItem = props.item?.citedPapers ?? [];
  return [...new Set([...fromYaml, ...fromItem])];
});

const hasProvenance = computed(() =>
  Boolean(createdAtText.value || voteSummaryText.value || seatBadges.value.length || citedPapers.value.length),
);

watch(
  () => [props.directory, props.item?.path, Boolean(props.item?.workspaceFile)] as const,
  ([, path]) => {
    exportMenuOpen.value = false;
    controller?.abort();
    suggestionsController?.abort();
    frontmatterPrefix.value = "";
    bodyContent.value = "";
    savedFullContent.value = "";
    revision.value = undefined;
    readOnlyOriginal.value = false;
    editMode.value = "text";
    sourceFormat.value = "";
    lossyBlockers.value = [];
    editableTargetPath.value = "";
    suggestions.value = [];
    loadError.value = "";
    loadedPath.value = "";
    sourceMode.value = false;
    pendingInserts.value = [];
    suggestionsSeq += 1;
    if (path) {
      loading.value = true;
      void loadFile();
    } else {
      loadSeq += 1;
      loading.value = false;
    }
  },
  { immediate: true },
);

function onDocPointerDown(event: PointerEvent) {
  if (!exportMenuOpen.value) return;
  const target = event.target as Node | null;
  if (target && exportMenuWrapRef.value?.contains(target)) return;
  exportMenuOpen.value = false;
}

onMounted(() => {
  document.addEventListener("pointerdown", onDocPointerDown);
});

onBeforeUnmount(() => {
  document.removeEventListener("pointerdown", onDocPointerDown);
  controller?.abort();
  suggestionsController?.abort();
});

async function loadFile() {
  if (!props.item) return;
  const seq = ++loadSeq;
  if (props.directory.startsWith("guidePreview://")) {
    const previewMd = [
      "# 表 2 消融实验三席位共识结论卡",
      "",
      "> 来源：三席位异构多模型圆桌 · 匿名互评投票 3 / 3 赞成",
      "",
      "## 核心发现",
      "- 在 48 篇 Zotero 精读文献与跨模态对齐基准对照下，异步批处理使检索校准误差下降 18.4%（$p < 0.01$）。",
      "- 已关联科研绘图脚本与 SHA-256 指纹留痕，确保实验图表与论文正文完全溯源一致。",
    ].join("\n");
    const split = splitRawFrontmatter(previewMd);
    frontmatterPrefix.value = split.prefix;
    bodyContent.value = split.body;
    savedFullContent.value = previewMd;
    revision.value = "3";
    readOnlyOriginal.value = false;
    editMode.value = "text";
    sourceFormat.value = "md";
    lossyBlockers.value = [];
    sourceMode.value = false;
    editableTargetPath.value = "";
    suggestions.value = [];
    loadedPath.value = props.item.path;
    loading.value = false;
    loadError.value = "";
    return;
  }
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  loadError.value = "";
  try {
    const res: Awaited<ReturnType<typeof scienceApi.readKnowledge>> = props.item.workspaceFile
      ? await scienceApi.readWorkspaceFile(props.directory, props.item.path, controller.signal)
      : await scienceApi.readKnowledge(props.directory, props.item.path, controller.signal);
    if (seq !== loadSeq) return;
    const isNonMdText = isPlainSource(res.sourceFormat ?? "", res.editMode);
    if (isNonMdText) {
      frontmatterPrefix.value = "";
      bodyContent.value = res.content;
      sourceMode.value = true;
    } else {
      const split = splitRawFrontmatter(res.content);
      frontmatterPrefix.value = split.prefix;
      bodyContent.value = split.body;
      sourceMode.value = !res.readOnlyOriginal && hasUnsupportedRichMarkdown(split.body);
    }
    savedFullContent.value = res.content;
    revision.value = res.revision;
    readOnlyOriginal.value = Boolean(res.readOnlyOriginal);
    editMode.value = res.editMode ?? (res.readOnlyOriginal ? "readOnly" : "text");
    sourceFormat.value = res.sourceFormat ?? "";
    lossyBlockers.value = res.lossyBlockers ?? [];
    editableTargetPath.value = res.editableTargetPath ?? "";
    loadedPath.value = props.item.path;
    void loadSuggestions();
    if (pendingInserts.value.length) {
      const queued = pendingInserts.value.splice(0, pendingInserts.value.length);
      await nextTick();
      for (const md of queued) {
        editorRef.value?.insertMarkdownAtEnd(md);
      }
    }
  } catch (error) {
    if (isAbortError(error) || seq !== loadSeq) return;
    loadError.value = scienceErrorMessage(error, "读取文稿文件失败");
  } finally {
    if (seq === loadSeq) {
      loading.value = false;
    }
  }
}

async function loadSuggestions() {
  const targetDir = props.directory;
  const targetPath = props.item?.path;
  if (!targetPath || !targetDir || props.item?.workspaceFile || targetDir.startsWith("guidePreview://")) {
    suggestionsSeq += 1;
    suggestions.value = [];
    return;
  }
  const seq = ++suggestionsSeq;
  suggestionsController?.abort();
  suggestionsController = new AbortController();
  try {
    const res = await scienceApi.listManuscriptSuggestions(
      targetDir,
      targetPath,
      false,
      suggestionsController.signal,
    );
    if (seq !== suggestionsSeq || props.directory !== targetDir || props.item?.path !== targetPath) return;
    suggestions.value = res.suggestions;
  } catch (error) {
    if (isAbortError(error) || seq !== suggestionsSeq) return;
    suggestions.value = [];
  }
}

async function onAcceptSuggestions(ids: string[]) {
  if (!props.item || !ids.length || applyingTrackChanges.value) return;
  await nextTick();
  if (dirty.value) {
    const ok = await saveFile(true);
    if (!ok) {
      toast.error("文稿保存失败，已取消标记建议状态；请先解决保存问题后再试");
      return;
    }
  }
  await onResolveSuggestions(ids, "accepted");
}

async function onResolveSuggestions(ids: string[], status: "accepted" | "rejected") {
  if (!props.item || !ids.length || applyingTrackChanges.value) return;
  const targetDir = props.directory;
  const targetPath = props.item.path;
  try {
    await scienceApi.resolveManuscriptSuggestions({
      directory: targetDir,
      path: targetPath,
      ids,
      status,
    });
    if (props.directory === targetDir && props.item?.path === targetPath) {
      const resolvedSet = new Set(ids);
      suggestions.value = suggestions.value.filter(item => !resolvedSet.has(item.id));
    }
    if (status === "accepted") toast.success(`已接受 ${ids.length} 条修改建议`);
    else toast.info(`已拒绝 ${ids.length} 条修改建议`);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "更新修改建议状态失败"));
  }
}

async function convertOriginalToMarkdown(): Promise<boolean> {
  if (!isCurrentDocLoaded.value || !props.item || saving.value || applyingTrackChanges.value) return false;
  const targetPath = editableTargetPath.value || `manuscript/${props.item.slug || "manuscript"}.md`;
  saving.value = true;
  const snapshot = fullContent.value;
  try {
    await scienceApi.saveKnowledge({
      directory: props.directory,
      path: targetPath,
      content: snapshot,
      createOnly: true,
    });
    savedFullContent.value = snapshot;
    toast.success(`已另存为可编辑文稿「${targetPath}」`);
    emit("saved");
    emit("switchDocument", {
      path: targetPath,
      slug: targetPath.replace(/^manuscript\//, "").replace(/\.md$/i, ""),
      title: parsed.value.frontmatter?.title || props.item.title || props.item.slug,
      kind: "manuscript",
      format: "md",
    });
    return true;
  } catch (error) {
    toast.error(scienceErrorMessage(error, "转为可编辑 .md 失败"));
    return false;
  } finally {
    saving.value = false;
  }
}

async function saveFile(silent = false): Promise<boolean> {
  if (!isCurrentDocLoaded.value || !props.item || saving.value || applyingTrackChanges.value) return false;
  // 「其他文件」只读，保存快捷键不生成副本。
  if (props.item.workspaceFile) return false;
  if (readOnlyOriginal.value) {
    return convertOriginalToMarkdown();
  }
  if (!dirty.value) return true;
  saving.value = true;
  const targetDir = props.directory;
  const targetPath = props.item.path;
  const snapshotLoadSeq = loadSeq;
  const snapshot = fullContent.value;
  try {
    const res = await scienceApi.saveKnowledge({
      directory: targetDir,
      path: targetPath,
      content: snapshot,
      expectedRevision: revision.value,
    });
    if (props.directory === targetDir && props.item?.path === targetPath && loadSeq === snapshotLoadSeq) {
      savedFullContent.value = snapshot;
      revision.value = res.revision;
    }
    if (res.backupPath) {
      if (!silent) toast.success("已保存至原文件（首次写入已自动留存原件备份）");
    } else if (!silent) {
      toast.success("已保存至本地工作区");
    }
    emit("saved");
    return true;
  } catch (error) {
    toast.error(scienceErrorMessage(error, "保存文稿文件失败"));
    return false;
  } finally {
    saving.value = false;
  }
}

async function applyTrackChangesToWord() {
  if (!isCurrentDocLoaded.value || !props.item || applyingTrackChanges.value || saving.value || !isDocxExt.value || readOnlyOriginal.value) return;
  const targetDir = props.directory;
  const targetPath = props.item.path;
  const snapshotContent = fullContent.value;
  const snapshotRevision = revision.value;
  const snapshotLoadSeq = loadSeq;
  applyingTrackChanges.value = true;
  try {
    const res = await scienceApi.applyManuscriptTrackChanges({
      directory: targetDir,
      path: targetPath,
      content: snapshotContent,
      expectedRevision: snapshotRevision,
      markResolved: true,
    });
    emit("saved");
    toast.success(`已将 ${res.appliedCount} 条 AI 修改建议以 Word 原生修订与批注写入原稿`);
    if (props.directory !== targetDir || props.item?.path !== targetPath || loadSeq !== snapshotLoadSeq) {
      return;
    }
    if (fullContent.value === snapshotContent) {
      await loadFile();
    } else {
      revision.value = res.revision;
      void loadSuggestions();
    }
  } catch (error) {
    toast.error(scienceErrorMessage(error, "写入 Word 原生修订失败"));
  } finally {
    applyingTrackChanges.value = false;
  }
}

async function upgradeToDocx(): Promise<boolean> {
  if (!isCurrentDocLoaded.value || !props.item || upgradingDocx.value || saving.value || applyingTrackChanges.value) return false;
  upgradingDocx.value = true;
  try {
    const res = await scienceApi.upgradeManuscriptToDocx({
      directory: props.directory,
      path: props.item.path,
      content: fullContent.value,
    });
    toast.success(`已升级为原生 Word 文稿「${res.path}」（原文件已留存备份）`);
    emit("saved");
    emit("switchDocument", res.item);
    return true;
  } catch (error) {
    toast.error(scienceErrorMessage(error, "升级为 .docx 失败"));
    return false;
  } finally {
    upgradingDocx.value = false;
  }
}

async function exportAs(format: ManuscriptExportFormat) {
  if (!isCurrentDocLoaded.value || !props.item || exportingFormat.value || applyingTrackChanges.value) return;
  const targetDir = props.directory;
  const targetPath = props.item.path;
  const snapshotContent = fullContent.value;
  exportMenuOpen.value = false;
  exportingFormat.value = format;
  try {
    const res = await scienceApi.exportManuscript({
      directory: targetDir,
      path: targetPath,
      format,
      content: snapshotContent,
    });
    const binary = atob(res.contentBase64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    const blob = new Blob([bytes], { type: res.mimeType });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = res.filename;
    link.style.display = "none";
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    if (format === "docxTrackChanges" && res.trackChangesCount) {
      toast.success(`已生成含 ${res.trackChangesCount} 条 Word 修订与批注的「${res.filename}」`);
    } else {
      toast.success(`已生成导出文件「${res.filename}」`);
    }
  } catch (error) {
    toast.error(scienceErrorMessage(error, `导出 .${format} 失败`));
  } finally {
    exportingFormat.value = null;
  }
}

function handleRequestRewrite(payload: {
  selectedText: string;
  instruction: string;
  contextBefore?: string;
  contextAfter?: string;
}) {
  if (!props.item) return;
  if (readOnlyOriginal.value) {
    toast.info(props.item.workspaceFile ? "「其他文件」只读，请先转为文稿副本再使用 AI 改写" : "请先点击上方「转为 .md」或「转为 .docx」后再使用 AI 改写");
    return;
  }
  emit("requestRewrite", { path: props.item.path, ...payload });
}

function insertMarkdown(markdown: string) {
  if (loading.value || !editorRef.value) {
    pendingInserts.value.push(markdown);
    return;
  }
  editorRef.value.insertMarkdownAtEnd(markdown);
}

defineExpose({
  isDirty: () => dirty.value,
  flushSave: () => (dirty.value ? saveFile(true) : Promise.resolve()),
  reloadSuggestions: loadSuggestions,
  insertMarkdown,
});
</script>

<style scoped lang="scss">
.markdownInspector {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;

  .emptyInspector {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    flex: 1;
    padding: var(--uiSpace32) var(--uiSpace20);
    text-align: center;

    .emptyIcon { color: var(--uiTextTertiary); margin-bottom: var(--uiSpace12); }
    .emptyTitle { margin: 0 0 var(--uiSpace6); font-size: var(--uiFontTitleSm); font-weight: 600; }
    .emptyDesc { margin: 0; max-width: 340px; color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
  }

  .errorState {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin: var(--uiSpace16);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
  }

  .docHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace10) var(--uiSpace16);

    .docTopRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .docTitleBox {
        display: flex;
        flex-direction: column;
        gap: 2px;
        min-width: 0;

        .docTitle {
          margin: 0;
          font-family: var(--uiFontSerif);
          font-size: var(--uiFontTitle);
          line-height: var(--uiLineTitle);
          font-weight: 600;
          letter-spacing: -0.012em;
          text-wrap: balance;
        }

        .docPath {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-family: var(--uiFontMono);
          font-variant-numeric: tabular-nums slashed-zero;
        }
      }

      .docActions {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);

        .pinBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          height: 26px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.96); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &.pinned,
          &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.55; cursor: not-allowed; }
        }

        .exportMenuWrap {
          position: relative;

          .exportDropdown {
            position: absolute;
            top: calc(100% + 6px);
            right: 0;
            transform-origin: top right;
            z-index: var(--uiZPopover);
            display: flex;
            flex-direction: column;
            gap: 2px;
            min-width: 172px;
            padding: var(--uiSpace4);
            border-radius: var(--uiRadiusMd);
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);

            .exportOption {
              display: flex;
              align-items: center;
              justify-content: space-between;
              gap: var(--uiSpace10);
              height: 28px;
              padding: 0 var(--uiSpace8);
              border: 0;
              border-radius: var(--uiRadiusSm);
              background: transparent;
              color: var(--uiTextPrimary);
              font-size: var(--uiFontCaption);
              cursor: pointer;
              text-align: left;

              &:hover { background: var(--uiFillDefault); }

              .exportExt {
                font-family: var(--uiFontMono);
                color: var(--uiTextTertiary);
              }
            }
          }
        }
      }
    }

    .compatOriginBanner {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontCaption);
      line-height: 1.45;

      .compatText {
        flex: 1;
        min-width: 180px;
      }

      .bannerBtnGroup {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;
      }

      .convertMdBtn {
        flex-shrink: 0;
        height: 24px;
        padding: 0 var(--uiSpace10);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        box-shadow: none;
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 600;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover:not(:disabled) { background: var(--uiBrandTint); }
        &:active:not(:disabled) { transform: scale(0.96); }
        &:disabled { opacity: 0.5; cursor: not-allowed; }
      }
    }

    .provenanceBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace6);

      .provTag {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);

        &.info {
          background: var(--uiInfoTint);
          color: var(--uiInfoText);
        }
      }

      .tabularNums { font-variant-numeric: tabular-nums; }

      .citedPaperChip {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        cursor: pointer;

        &:hover { background: var(--uiBrandContainer); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }
    }
  }

  .docBody {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;

    .wordTrackBtn {
      height: 24px;
      padding: 0 var(--uiSpace8);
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

      &:hover:not(:disabled) { background: var(--uiBrandContainer); }
      &:active:not(:disabled) { transform: scale(0.96); }
      &:disabled { opacity: 0.55; cursor: not-allowed; }
    }
  }
}
</style>

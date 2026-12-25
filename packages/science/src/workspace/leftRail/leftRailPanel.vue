<template>
  <aside class="leftRail" aria-label="文献与知识脉络">
    <header
      class="railHeader"
      :class="{ reserveLeft: reserveLeft && !showCollapseButton }">
      <div class="headerLeading">
        <button
          v-if="showCollapseButton"
          type="button"
          class="railIconBtn"
          aria-label="收起左栏"
          :title="collapseTitle"
          @click="emit('collapse')">
          <icon-layout-sidebar :size="16" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="railIconBtn"
          aria-label="返回论文工作区入口"
          title="返回工作区入口"
          @click="emit('exitWorkspace')">
          <icon-arrow-left :size="16" aria-hidden="true" />
        </button>
      </div>
      <div class="workspaceTitleBox" :title="`${tree?.title || fallbackTitle}\n${directory}`">
        <span class="workspaceTitle">{{ tree?.title || fallbackTitle }}</span>
      </div>
      <div class="headerBtns">
        <button
          type="button"
          class="railIconBtn"
          :disabled="loading"
          aria-label="刷新目录树"
          title="刷新工作区"
          @click="emit('refresh')">
          <icon-refresh :size="15" :class="{ spin: loading }" aria-hidden="true" />
        </button>
      </div>
    </header>

    <!-- 固定参考上下文（Pinned References） -->
    <transition name="sciPanelDown">
      <section v-if="pinnedRefs.length" class="pinnedBar" aria-label="已固定的参考上下文">
        <div class="pinnedHeader">
          <span class="pinnedTitle">
            <icon-pin :size="13" aria-hidden="true" />
            <span>已固定参考 ({{ pinnedRefs.length }})</span>
          </span>
          <button type="button" class="clearPinnedBtn" @click="emit('clearPinned')">清空</button>
        </div>
        <div class="pinnedChips">
          <div v-for="refItem in pinnedRefs" :key="`${refItem.kind}:${refItem.id}`" class="pinnedChip">
            <button type="button" class="chipFocus" @click="openPinnedItem(refItem)">
              <icon-book v-if="refItem.kind === 'paper'" :size="12" aria-hidden="true" />
              <icon-notes v-else :size="12" aria-hidden="true" />
              <span class="chipText">{{ refItem.title }}</span>
            </button>
            <button
              type="button"
              class="chipUnpin"
              :aria-label="`取消固定 ${refItem.title}`"
              @click="emit('togglePin', refItem)">
              <icon-x :size="11" aria-hidden="true" />
            </button>
          </div>
        </div>
      </section>
    </transition>

    <div class="railScroll" :aria-busy="loading">
      <!-- 1. 文献库 -->
      <section class="treeGroup" aria-label="文献库">
        <div class="groupHeader">
          <span class="groupTitle">
            <span>文献</span>
            <span v-if="tree?.literature.length" class="groupCount tabularNums">{{ tree.literature.length }}</span>
          </span>
          <div class="groupActions">
            <button
              type="button"
              class="groupIconBtn"
              aria-label="OCR 审校工作流"
              title="OCR 审校工作流"
              @click="emit('openOcrWorkflow')">
              <icon-scan :size="14" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="groupIconBtn"
              aria-label="课题文献雷达"
              title="课题文献雷达"
              @click="radarOpen = true">
              <icon-radar :size="14" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="miniPillBtn"
              title="导入文献（公开信源 / Zotero / 本地 PDF）"
              @click="importOpen = true">
              <icon-plus :size="12" aria-hidden="true" />
              <span>导入</span>
            </button>
          </div>
        </div>

        <p v-if="!tree?.literature.length" class="groupEmpty">暂无文献，点击右上「导入」添加 PDF 或题录。</p>

        <ul v-else class="assetList">
          <li
            v-for="paper in tree.literature"
            :key="paper.slug"
            class="assetRow"
            :class="{ active: activeKind === 'paper' && activeId === paper.slug }">
            <button
              type="button"
              class="pinCheck"
              :class="{ checked: isPinned('paper', paper.slug) }"
              :aria-pressed="isPinned('paper', paper.slug)"
              :aria-label="`固定文献 ${paper.title} 作为参考`"
              title="固定为研讨参考上下文"
              @click.stop="emit('togglePin', { kind: 'paper', id: paper.slug, slug: paper.slug, title: paper.title })">
              <transition name="sciCheckPop">
                <icon-check v-if="isPinned('paper', paper.slug)" :size="11" aria-hidden="true" />
              </transition>
            </button>
            <button type="button" class="rowMainBtn" :title="paper.title" @click="emit('selectPaper', paper.slug)">
              <span class="rowTitle">{{ paper.title }}</span>
              <span class="rowSub">
                <span v-if="paper.authors.length" class="subAuthor">{{ paper.authors[0] }}</span>
                <span v-if="paper.year" class="tabularNums">{{ paper.year }}</span>
                <span class="statusInline" :data-status="paper.parseStatus">
                  <span class="statusDot" aria-hidden="true" />
                  <span>{{ statusLabel(paper.parseStatus) }}</span>
                </span>
              </span>
            </button>
          </li>
        </ul>
      </section>

      <!-- 2. 知识卡片 -->
      <section class="treeGroup" aria-label="知识卡片">
        <div class="groupHeader">
          <span class="groupTitle">
            <span>知识卡</span>
            <span v-if="tree?.knowledge.length" class="groupCount tabularNums">{{ tree.knowledge.length }}</span>
          </span>
          <div class="groupActions">
            <button
              type="button"
              class="groupIconBtn"
              aria-label="新建知识卡片"
              title="新建笔记"
              @click="createNote('knowledge')">
              <icon-plus :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>

        <p v-if="!tree?.knowledge.length" class="groupEmpty">尚无知识卡，可在研讨回复右上角一键沉淀。</p>

        <ul v-else class="assetList">
          <li
            v-for="card in tree.knowledge"
            :key="card.path"
            class="assetRow"
            :class="{ active: activeKind === 'markdown' && activeId === card.path }">
            <button
              type="button"
              class="pinCheck"
              :class="{ checked: isPinned('knowledge', card.path) }"
              :aria-pressed="isPinned('knowledge', card.path)"
              :aria-label="`固定知识卡 ${card.title} 作为参考`"
              title="固定为研讨参考上下文"
              @click.stop="emit('togglePin', { kind: 'knowledge', id: card.path, path: card.path, title: card.title })">
              <transition name="sciCheckPop">
                <icon-check v-if="isPinned('knowledge', card.path)" :size="11" aria-hidden="true" />
              </transition>
            </button>
            <button type="button" class="rowMainBtn" :title="card.path" @click="emit('selectMarkdown', card)">
              <span class="rowTitle">
                <icon-sparkles v-if="card.path.endsWith('topicSeed.md')" :size="12" class="seedIcon" aria-hidden="true" />
                <span>{{ card.title || card.slug }}</span>
              </span>
              <span v-if="card.updatedAt" class="rowSub">
                <span class="tabularNums">{{ formatScienceTime(card.updatedAt) }}</span>
              </span>
            </button>
          </li>
        </ul>
      </section>

      <!-- 3. 图表与文稿 -->
      <section class="treeGroup" aria-label="科研图表与文稿">
        <div class="groupHeader">
          <span class="groupTitle">
            <span>图表与文稿</span>
            <span v-if="figuresAndManuscriptsCount" class="groupCount tabularNums">{{ figuresAndManuscriptsCount }}</span>
          </span>
          <div class="groupActions">
            <input
              ref="manuscriptFileInput"
              type="file"
              multiple
              class="srOnlyInput"
              :accept="readableFileAccept"
              @change="onImportManuscriptFiles" />
            <button
              type="button"
              class="groupIconBtn"
              :disabled="importingManuscript"
              aria-label="导入多格式文稿"
              title="导入多格式文稿（.doc/.docx/.rtf/.odt/.pdf/.tex/.md/.txt/.html 等）"
              @click="manuscriptFileInput?.click()">
              <component :is="spinnerIcon" v-if="importingManuscript" :size="14" class="spin" />
              <icon-file-upload v-else :size="14" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="groupIconBtn"
              aria-label="新建论文文稿"
              title="新建文稿"
              @click="createNote('manuscript')">
              <icon-plus :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>

        <p v-if="!figuresAndManuscriptsCount" class="groupEmpty">
          图表版本与文稿草稿将自动归档至此。
        </p>

        <ul v-else class="assetList">
          <li
            v-for="fig in tree?.figures"
            :key="fig.figId"
            class="assetRow"
            :class="{ active: activeKind === 'figure' && activeId === fig.figId }">
            <span class="itemTypeIcon" aria-hidden="true"><icon-chart-line :size="15" /></span>
            <button type="button" class="rowMainBtn" :title="fig.title || fig.figId" @click="emit('selectFigure', fig.figId)">
              <span class="rowTitle">{{ fig.title || fig.figId }}</span>
              <span class="rowSub">
                <span class="versionLabel tabularNums">{{ fig.currentVersion }}</span>
                <span class="integrityInline" :data-integrity="fig.integrityStatus" :title="integrityTitle(fig.integrityStatus)">
                  <span class="integrityDot" aria-hidden="true" />
                  <span>{{ integrityShort(fig.integrityStatus) }}</span>
                </span>
              </span>
            </button>
          </li>

          <li
            v-for="doc in tree?.manuscripts"
            :key="doc.path"
            class="assetRow"
            :class="{ active: activeKind === 'markdown' && activeId === doc.path }">
            <span class="itemTypeIcon" aria-hidden="true"><icon-file-text :size="15" /></span>
            <button type="button" class="rowMainBtn" :title="doc.path" @click="emit('selectMarkdown', doc)">
              <span class="rowTitle">{{ doc.title || doc.slug }}</span>
              <span class="rowSub">
                <span class="subFileName">{{ doc.path.replace(/^manuscript\//, "") }}</span>
              </span>
            </button>
          </li>
        </ul>
      </section>

      <!-- 4. 用户自己的文件（只读） -->
      <otherFilesGroup
        :directory="directory"
        :refreshKey="tree"
        :activePath="activeKind === 'markdown' ? activeId : null"
        @select="item => emit('selectMarkdown', item)" />
    </div>

    <importPaperModal v-model="importOpen" :directory="directory" @imported="onImportedPaper" />
    <topicRadarModal v-model="radarOpen" :directory="directory" @imported="onImportedPaper" />
  </aside>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  IconArrowLeft,
  IconBook,
  IconChartLine,
  IconCheck,
  IconFileText,
  IconFileUpload,
  IconLayoutSidebar,
  IconNotes,
  IconPin,
  IconPlus,
  IconRadar,
  IconRefresh,
  IconScan,
  IconSparkles,
  IconX,
} from "@tabler/icons-vue";
import { readableFileAccept } from "@coda/contracts/documentFormats";
import {
  scienceApi,
  scienceErrorMessage,
  type PaperParseStatus,
  type PinnedReference,
  type ScienceMarkdownItem,
  type SciencePaper,
  type ScienceWorkspaceTree,
} from "../../api";
import { formatScienceTime, sanitizeFolderSlug } from "../../format";
import { useScienceHost } from "../../host";
import importPaperModal from "./importPaperModal.vue";
import otherFilesGroup from "./otherFilesGroup.vue";
import topicRadarModal from "./topicRadarModal.vue";

const { appShortcutHint, confirmDialog, toast, components: { spinnerIcon } } = useScienceHost();

const collapseTitle = computed(() => {
  const hint = appShortcutHint?.("toggleSidebar");
  return hint ? `收起左栏 (${hint})` : "收起左栏";
});

const props = defineProps<{
  directory: string;
  tree: ScienceWorkspaceTree | null;
  loading?: boolean;
  pinnedRefs: readonly PinnedReference[];
  activeKind?: "paper" | "markdown" | "figure" | null;
  activeId?: string | null;
  reserveLeft?: boolean;
  showCollapseButton?: boolean;
}>();

const emit = defineEmits<{
  exitWorkspace: [];
  collapse: [];
  refresh: [];
  togglePin: [refItem: PinnedReference];
  clearPinned: [];
  selectPaper: [slug: string];
  selectMarkdown: [item: ScienceMarkdownItem];
  selectFigure: [figId: string];
  openOcrWorkflow: [];
}>();

const importOpen = ref(false);
const radarOpen = ref(false);
const manuscriptFileInput = ref<HTMLInputElement>();
const importingManuscript = ref(false);

const fallbackTitle = computed(() => props.directory.split(/[\\/]/).filter(Boolean).at(-1) || "论文工作区");
const figuresAndManuscriptsCount = computed(() => (props.tree?.figures.length ?? 0) + (props.tree?.manuscripts.length ?? 0));

function isPinned(kind: PinnedReference["kind"], id: string): boolean {
  return props.pinnedRefs.some(item => item.kind === kind && item.id === id);
}

function statusLabel(status: PaperParseStatus): string {
  if (status === "ready") return "已解析";
  if (status === "ocrRunning") return "OCR 中";
  return "仅题录";
}

function integrityShort(status: "verified" | "modified" | "missing"): string {
  if (status === "verified") return "数据一致";
  if (status === "modified") return "数据已变更";
  return "源数据缺失";
}

function integrityTitle(status: "verified" | "modified" | "missing"): string {
  if (status === "verified") return "源数据 SHA-256 哈希一致";
  if (status === "modified") return "源数据自该版本生成后已发生变更";
  return "源数据文件缺失";
}

function openPinnedItem(refItem: PinnedReference) {
  if (refItem.kind === "paper") {
    emit("selectPaper", refItem.slug || refItem.id);
    return;
  }
  const found = [...(props.tree?.knowledge ?? []), ...(props.tree?.manuscripts ?? [])]
    .find(item => item.path === (refItem.path || refItem.id));
  if (found) emit("selectMarkdown", found);
}

function onImportedPaper(paper?: SciencePaper) {
  emit("refresh");
  if (paper?.slug) emit("selectPaper", paper.slug);
}

const directCreateManuscriptExts = new Set([
  "md",
  "markdown",
  "txt",
  "text",
  "tex",
  "latex",
  "docx",
  "rtf",
  "html",
  "htm",
]);

async function createNote(kind: "knowledge" | "manuscript") {
  const result = await confirmDialog
    .prompt(
      kind === "knowledge" ? "请输入新知识卡片标题" : "请输入新文稿名称（可带扩展名）",
      kind === "knowledge" ? "新建知识卡片" : "新建论文文稿",
      {
        inputPlaceholder:
          kind === "knowledge"
            ? "例如：内生性工具变量备选汇总"
            : "例如：section2.md 或 journalDraft.docx（支持 .md/.docx/.tex/.rtf/.html/.txt）",
        confirmButtonText: "创建",
        cancelButtonText: "取消",
        inputValidator: value => Boolean(value?.trim()) || "标题不能为空",
      },
    )
    .catch(() => null);
  if (!result) return;
  const rawInput = result.value.trim();
  let title = rawInput;
  let ext = "md";
  if (kind === "manuscript") {
    const dotIdx = rawInput.lastIndexOf(".");
    if (dotIdx > 0 && dotIdx < rawInput.length - 1) {
      const candidateExt = rawInput.slice(dotIdx + 1).trim().toLowerCase();
      if (directCreateManuscriptExts.has(candidateExt)) {
        ext = candidateExt;
        title = rawInput.slice(0, dotIdx).trim() || "manuscript";
      }
    }
  }
  const slug = sanitizeFolderSlug(title);
  const path = `${kind}/${slug}.${ext}`;
  const template = kind === "knowledge"
    ? `---\ntitle: "${title.replaceAll("\"", "\\\"")}"\ncreatedAt: "${new Date().toISOString()}"\n---\n\n# ${title}\n\n`
    : `# ${title}\n\n`;
  try {
    await scienceApi.saveKnowledge({
      directory: props.directory,
      path,
      content: template,
      createOnly: true,
    });
    emit("refresh");
    emit("selectMarkdown", {
      path,
      slug,
      title,
      kind,
      format: ext,
      nativeRich: kind === "manuscript" && ["docx", "rtf", "html", "htm"].includes(ext),
    });
  } catch (error) {
    toast.error(scienceErrorMessage(error, "创建文稿失败"));
  }
}

function readFileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = raw.indexOf(",");
      resolve(commaIdx >= 0 ? raw.slice(commaIdx + 1) : raw);
    };
    reader.onerror = () => reject(reader.error ?? new Error("读取本地文件失败"));
    reader.readAsDataURL(file);
  });
}

async function onImportManuscriptFiles(event: Event) {
  const input = event.target as HTMLInputElement | null;
  const files = input?.files ? Array.from(input.files) : [];
  if (!files.length || importingManuscript.value) return;
  importingManuscript.value = true;
  let lastImported: ScienceMarkdownItem | null = null;
  try {
    for (const file of files) {
      const contentBase64 = await readFileBase64(file);
      const res = await scienceApi.importManuscript({
        directory: props.directory,
        filename: file.name,
        contentBase64,
      });
      lastImported = res.item;
      toast.success(`已导入文稿「${res.item.title || res.item.slug}」（${res.sourceFormat.toUpperCase()}）`);
    }
    if (lastImported) {
      emit("refresh");
      emit("selectMarkdown", lastImported);
    }
  } catch (error) {
    toast.error(scienceErrorMessage(error, "导入文稿失败"));
  } finally {
    importingManuscript.value = false;
    if (input) input.value = "";
  }
}
</script>

<style scoped lang="scss">
.leftRail {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;
  height: 100%;
  min-height: 0;
  background: transparent;
  color: var(--uiTextPrimary);

  .railHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    box-sizing: border-box;
    height: 44px;
    padding: var(--uiSpace4) var(--railPadX, var(--uiSpace8)) 0 var(--railPadX, var(--uiSpace8));

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) + 28px + var(--uiSpace2));
    }

    .headerLeading {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      flex-shrink: 0;
    }

    .workspaceTitleBox {
      display: flex;
      align-items: center;
      flex: 1;
      min-width: 0;

      .workspaceTitle {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        letter-spacing: -0.006em;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .headerBtns {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      flex-shrink: 0;
    }

    .railIconBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 28px;
      height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active:not(:disabled) { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .pinnedBar {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    margin: 0 var(--railPadX, var(--uiSpace8)) var(--uiSpace4);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .pinnedHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      color: var(--uiTextSecondary);

      .pinnedTitle {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        font-weight: 600;
        color: var(--uiBrandText);
      }

      .clearPinnedBtn {
        border: 0;
        padding: var(--uiSpace2) var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        cursor: pointer;

        &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }
    }

    .pinnedChips {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);

      .pinnedChip {
        display: inline-flex;
        align-items: center;
        max-width: 100%;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        box-shadow: none;

        .chipFocus {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          min-width: 0;
          height: 22px;
          padding: 0 var(--uiSpace6) 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &:focus-visible { outline: none; background: var(--uiFocusPlate); }

          .chipText {
            max-width: 136px;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .chipUnpin {
          display: inline-grid;
          place-items: center;
          width: 18px;
          height: 18px;
          margin-right: 2px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;

          &:hover { background: var(--uiDangerTint); color: var(--uiDangerText); }
          &:focus-visible { outline: none; background: var(--uiDangerTintHover); color: var(--uiDangerText); }
        }
      }
    }
  }

  .railScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace8) var(--railPadX, var(--uiSpace8)) var(--uiSpace16);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace20);
  }

  .treeGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .groupHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6);
      padding: 0 var(--uiSpace6);

      .groupTitle {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 600;
        white-space: nowrap;

        .groupCount {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
        }
      }

      .groupActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace2);
        flex-shrink: 0;
      }

      .srOnlyInput {
        display: none;
      }

      .groupIconBtn {
        display: grid;
        place-items: center;
        width: 24px;
        height: 24px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        &:active { transform: scale(0.94); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      }

      .miniPillBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 24px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover { background: var(--uiFillStrong); }
        &:active { transform: scale(0.96); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }
    }

    .groupEmpty {
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .assetList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      margin: 0;
      padding: 0;
      list-style: none;

      .assetRow {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace8);
        padding: var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillSubtle); }
        &:has(.rowMainBtn:focus-visible) { background: var(--uiFillDefault); }
        &.active {
          background: var(--uiFillDefault);

          .rowTitle {
            font-weight: 600;
          }
        }

        .pinCheck {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          flex-shrink: 0;
          width: 15px;
          height: 15px;
          margin-top: 2px;
          padding: 0;
          border: 0;
          border-radius: 4px;
          background: transparent;
          box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
          color: var(--uiOnAccent);
          cursor: pointer;
          transition:
            background-color var(--uiDurationInstant) var(--uiEaseStandard),
            box-shadow var(--uiDurationInstant) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover { box-shadow: inset 0 0 0 1.5px var(--uiTextSecondary); }
          &:active { transform: scale(0.92); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); }
          &.checked {
            background: var(--uiAccent);
            box-shadow: none;
          }
        }

        .itemTypeIcon {
          flex-shrink: 0;
          margin-top: 2px;
          color: var(--uiTextTertiary);
        }

        .rowMainBtn {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace2);
          flex: 1;
          min-width: 0;
          padding: 0;
          border: 0;
          background: transparent;
          color: inherit;
          text-align: left;
          cursor: pointer;

          &:focus-visible { outline: none; }

          .rowTitle {
            display: -webkit-box;
            -webkit-line-clamp: 2;
            -webkit-box-orient: vertical;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBodySm);
            line-height: 1.4;
            font-weight: 500;
            overflow: hidden;
            overflow-wrap: anywhere;

            .seedIcon {
              display: inline-block;
              vertical-align: -2px;
              margin-right: var(--uiSpace4);
              color: var(--uiBrandText);
            }
          }

          .rowSub {
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: var(--uiSpace6);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);

            .tabularNums { font-variant-numeric: tabular-nums; }

            .subAuthor,
            .subFileName {
              max-width: 120px;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .statusInline,
            .integrityInline {
              display: inline-flex;
              align-items: center;
              gap: var(--uiSpace4);
            }

            .statusDot,
            .integrityDot {
              width: 6px;
              height: 6px;
              border-radius: var(--uiRadiusFull);
              flex-shrink: 0;
            }

            .statusInline {
              &[data-status="ready"] {
                color: var(--uiSuccessText);
                .statusDot { background: var(--uiSuccessIcon); }
              }
              &[data-status="ocrRunning"] {
                color: var(--uiInfoText);
                .statusDot { background: var(--uiInfoIcon); }
              }
              &[data-status="metadataOnly"] {
                color: var(--uiWarningText);
                .statusDot { background: var(--uiWarningIcon); }
              }
            }

            .versionLabel {
              font-family: var(--uiFontMono);
              font-variant-numeric: tabular-nums slashed-zero;
              color: var(--uiTextSecondary);
            }

            .integrityInline {
              &[data-integrity="verified"] {
                color: var(--uiSuccessText);
                .integrityDot { background: var(--uiSuccessIcon); }
              }
              &[data-integrity="modified"] {
                color: var(--uiWarningText);
                .integrityDot { background: var(--uiWarningIcon); }
              }
              &[data-integrity="missing"] {
                color: var(--uiDangerText);
                .integrityDot { background: var(--uiDangerIcon); }
              }
            }
          }
        }
      }
    }
  }
}

.spin {
  animation: scienceSpin 1s linear infinite;
}

@keyframes scienceSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .spin { animation: none; }
}
</style>

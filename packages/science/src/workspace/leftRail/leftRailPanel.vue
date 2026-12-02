<template>
  <aside class="leftRail" aria-label="文献与知识脉络">
    <header class="railHeader">
      <button
        type="button"
        class="railIconBtn"
        aria-label="返回论文工作区入口"
        title="切换或返回工作区入口"
        @click="emit('exitWorkspace')">
        <icon-arrow-left :size="16" aria-hidden="true" />
      </button>
      <div class="workspaceTitleBox" :title="directory">
        <span class="workspaceTitle">{{ tree?.title || fallbackTitle }}</span>
        <span class="workspacePath">{{ shortenDirectoryPath(directory) }}</span>
      </div>
      <button
        type="button"
        class="railIconBtn"
        :disabled="loading"
        aria-label="刷新目录树"
        title="刷新工作区目录"
        @click="emit('refresh')">
        <icon-refresh :size="15" :class="{ spin: loading }" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="railIconBtn"
        aria-label="收起左栏"
        title="收起左栏"
        @click="emit('collapse')">
        <icon-layout-sidebar-left-collapse :size="16" aria-hidden="true" />
      </button>
    </header>

    <!-- 固定参考上下文（Pinned References） -->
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

    <div class="railScroll" :aria-busy="loading">
      <!-- 1. 文献库 literature/ -->
      <section class="treeGroup" aria-label="文献库">
        <div class="groupHeader">
          <span class="groupTitle">文献库 (literature/)</span>
          <div class="groupActions">
            <button type="button" class="miniPillBtn" @click="emit('openOcrWorkflow')">
              <icon-scan :size="13" aria-hidden="true" />
              <span>审校</span>
            </button>
            <button type="button" class="miniPillBtn" @click="radarOpen = true">
              <icon-radar :size="13" aria-hidden="true" />
              <span>雷达</span>
            </button>
            <button type="button" class="miniPillBtn brand" @click="importOpen = true">
              <icon-plus :size="13" aria-hidden="true" />
              <span>导入文献</span>
            </button>
          </div>
        </div>

        <p v-if="!tree?.literature.length" class="groupEmpty">暂无文献，点击「导入文献」入库公开信源、Zotero 或本地 PDF。</p>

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
              <icon-check v-if="isPinned('paper', paper.slug)" :size="11" aria-hidden="true" />
            </button>
            <button type="button" class="rowMainBtn" @click="emit('selectPaper', paper.slug)">
              <span class="rowTitle">{{ paper.title }}</span>
              <span class="rowSub">
                <span v-if="paper.authors.length">{{ paper.authors[0] }}</span>
                <span v-if="paper.year" class="tabularNums">{{ paper.year }}</span>
                <span class="statusBadge" :data-status="paper.parseStatus">
                  {{ statusLabel(paper.parseStatus) }}
                </span>
              </span>
            </button>
          </li>
        </ul>
      </section>

      <!-- 2. 知识卡片 knowledge/ -->
      <section class="treeGroup" aria-label="知识卡片">
        <div class="groupHeader">
          <span class="groupTitle">知识卡片 (knowledge/)</span>
          <div class="groupActions">
            <button type="button" class="miniPillBtn" @click="createNote('knowledge')">
              <icon-plus :size="13" aria-hidden="true" />
              <span>新建笔记</span>
            </button>
          </div>
        </div>

        <p v-if="!tree?.knowledge.length" class="groupEmpty">尚无知识卡片，可在研讨回复右上角点击「沉淀至知识库」。</p>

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
              <icon-check v-if="isPinned('knowledge', card.path)" :size="11" aria-hidden="true" />
            </button>
            <button type="button" class="rowMainBtn" @click="emit('selectMarkdown', card)">
              <span class="rowTitle">
                <icon-sparkles v-if="card.path.endsWith('topicSeed.md')" :size="12" class="seedIcon" aria-hidden="true" />
                <span>{{ card.title || card.slug }}</span>
              </span>
              <span class="rowSub">
                <span class="monoSlug">{{ card.path }}</span>
                <span v-if="card.updatedAt" class="tabularNums">{{ formatScienceTime(card.updatedAt) }}</span>
              </span>
            </button>
          </li>
        </ul>
      </section>

      <!-- 3. 科研图表与文稿 figures/ & manuscript/ -->
      <section class="treeGroup" aria-label="科研图表与文稿">
        <div class="groupHeader">
          <span class="groupTitle">图表与文稿 (figures/ &amp; manuscript/)</span>
          <div class="groupActions">
            <button type="button" class="miniPillBtn" @click="createNote('manuscript')">
              <icon-plus :size="13" aria-hidden="true" />
              <span>新建文稿</span>
            </button>
          </div>
        </div>

        <p v-if="!tree?.figures.length && !tree?.manuscripts.length" class="groupEmpty">
          图表留痕版本与文稿草稿将自动归档至此。
        </p>

        <ul v-else class="assetList">
          <li
            v-for="fig in tree.figures"
            :key="fig.figId"
            class="assetRow"
            :class="{ active: activeKind === 'figure' && activeId === fig.figId }">
            <span class="itemTypeIcon" aria-hidden="true"><icon-chart-line :size="15" /></span>
            <button type="button" class="rowMainBtn" @click="emit('selectFigure', fig.figId)">
              <span class="rowTitle">{{ fig.title || fig.figId }}</span>
              <span class="rowSub">
                <span class="versionPill tabularNums">{{ fig.currentVersion }}</span>
                <span class="integrityDot" :data-integrity="fig.integrityStatus" :title="integrityTitle(fig.integrityStatus)" />
                <span>{{ integrityShort(fig.integrityStatus) }}</span>
              </span>
            </button>
          </li>

          <li
            v-for="doc in tree.manuscripts"
            :key="doc.path"
            class="assetRow"
            :class="{ active: activeKind === 'markdown' && activeId === doc.path }">
            <span class="itemTypeIcon" aria-hidden="true"><icon-file-text :size="15" /></span>
            <button type="button" class="rowMainBtn" @click="emit('selectMarkdown', doc)">
              <span class="rowTitle">{{ doc.title || doc.slug }}</span>
              <span class="rowSub">
                <span class="monoSlug">{{ doc.path }}</span>
              </span>
            </button>
          </li>
        </ul>
      </section>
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
  IconLayoutSidebarLeftCollapse,
  IconNotes,
  IconPin,
  IconPlus,
  IconRadar,
  IconRefresh,
  IconScan,
  IconSparkles,
  IconX,
} from "@tabler/icons-vue";
import {
  scienceApi,
  scienceErrorMessage,
  type PaperParseStatus,
  type PinnedReference,
  type ScienceMarkdownItem,
  type SciencePaper,
  type ScienceWorkspaceTree,
} from "../../api";
import { formatScienceTime, sanitizeFolderSlug, shortenDirectoryPath } from "../../format";
import { useScienceHost } from "../../host";
import importPaperModal from "./importPaperModal.vue";
import topicRadarModal from "./topicRadarModal.vue";

const { confirmDialog, toast } = useScienceHost();

const props = defineProps<{
  directory: string;
  tree: ScienceWorkspaceTree | null;
  loading?: boolean;
  pinnedRefs: readonly PinnedReference[];
  activeKind?: "paper" | "markdown" | "figure" | null;
  activeId?: string | null;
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

const fallbackTitle = computed(() => props.directory.split(/[\\/]/).filter(Boolean).at(-1) || "论文工作区");

function isPinned(kind: PinnedReference["kind"], id: string): boolean {
  return props.pinnedRefs.some(item => item.kind === kind && item.id === id);
}

function statusLabel(status: PaperParseStatus): string {
  if (status === "ready") return "ready";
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

async function createNote(kind: "knowledge" | "manuscript") {
  const result = await confirmDialog
    .prompt(
      kind === "knowledge" ? "请输入新知识卡片标题" : "请输入新文稿草稿名称",
      kind === "knowledge" ? "新建知识卡片" : "新建论文草稿",
      {
        inputPlaceholder: kind === "knowledge" ? "例如：内生性工具变量备选汇总" : "例如：section2-literature-review",
        confirmButtonText: "创建",
        cancelButtonText: "取消",
        inputValidator: value => Boolean(value?.trim()) || "标题不能为空",
      },
    )
    .catch(() => null);
  if (!result) return;
  const title = result.value.trim();
  const slug = sanitizeFolderSlug(title);
  const path = `${kind}/${slug}.md`;
  const template = kind === "knowledge"
    ? `---\ntitle: "${title.replaceAll("\"", "\\\"")}"\ncreatedAt: "${new Date().toISOString()}"\n---\n\n# ${title}\n\n`
    : `# ${title}\n\n`;
  try {
    await scienceApi.saveKnowledge({
      directory: props.directory,
      path,
      content: template,
    });
    emit("refresh");
    emit("selectMarkdown", { path, slug, title, kind });
  } catch (error) {
    toast.error(scienceErrorMessage(error, "创建 Markdown 文件失败"));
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
  background: var(--uiBgSurface);
  color: var(--uiTextPrimary);

  .railHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    height: 48px;
    padding: 0 var(--uiSpace8);

    .workspaceTitleBox {
      display: flex;
      flex-direction: column;
      flex: 1;
      min-width: 0;

      .workspaceTitle {
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 600;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .workspacePath {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-family: var(--uiFontMono);
        font-variant-numeric: tabular-nums slashed-zero;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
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

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .pinnedBar {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    margin: 0 var(--uiSpace8) var(--uiSpace4);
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
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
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
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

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

          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }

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
    padding: var(--uiSpace12) var(--uiSpace8) var(--uiSpace16);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
  }

  .treeGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .groupHeader {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace4) var(--uiSpace6);
      padding: 0 var(--uiSpace4);

      .groupTitle {
        flex: 1 1 auto;
        min-width: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .groupActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        flex-shrink: 0;
      }

      .miniPillBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace2);
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
        cursor: pointer;

        &.brand {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &.brand:hover { background: var(--uiBrandTintStrong); color: var(--uiBrandText); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      }
    }

    .groupEmpty {
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace8);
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
        gap: var(--uiSpace6);
        padding: var(--uiSpace6);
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
          width: 16px;
          height: 16px;
          margin-top: 2px;
          padding: 0;
          border: 0;
          border-radius: 4px;
          background: transparent;
          box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
          color: var(--uiTextOnBrand);
          cursor: pointer;

          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
          &.checked {
            background: var(--uiBrand);
            box-shadow: none;
          }
        }

        .itemTypeIcon {
          flex-shrink: 0;
          margin-top: 2px;
          color: var(--uiTextSecondary);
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
            display: flex;
            align-items: center;
            gap: var(--uiSpace4);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            font-weight: 500;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;

            .seedIcon {
              flex-shrink: 0;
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
            .monoSlug {
              font-family: var(--uiFontMono);
              font-variant-numeric: tabular-nums slashed-zero;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
              max-width: 120px;
            }

            .statusBadge {
              padding: 0 var(--uiSpace6);
              border-radius: var(--uiRadiusFull);
              font-size: var(--uiFontCaption);

              &[data-status="ready"] {
                background: var(--uiSuccessTint);
                color: var(--uiSuccessText);
              }
              &[data-status="ocrRunning"] {
                background: var(--uiInfoTint);
                color: var(--uiInfoText);
              }
              &[data-status="metadataOnly"] {
                background: var(--uiWarningTint);
                color: var(--uiWarningText);
              }
            }

            .versionPill {
              padding: 0 var(--uiSpace6);
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillDefault);
              color: var(--uiTextSecondary);
              font-family: var(--uiFontMono);
              font-variant-numeric: tabular-nums slashed-zero;
            }

            .integrityDot {
              width: 7px;
              height: 7px;
              border-radius: var(--uiRadiusFull);

              &[data-integrity="verified"] { background: var(--uiSuccessIcon); }
              &[data-integrity="modified"] { background: var(--uiWarningIcon); }
              &[data-integrity="missing"] { background: var(--uiDangerIcon); }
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

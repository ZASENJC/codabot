<template>
  <main class="scienceEntryPage" :aria-busy="loadingProjects">
    <header class="entryHeader">
      <div class="brandBlock">
        <scienceBrandMark :size="36" />
        <h1 class="entryTitle">Coda for Science</h1>
      </div>

      <div class="headerActions">
        <actionButton
          variant="secondary"
          size="medium"
          compactTouch
          :loading="openingFolder"
          :disabled="busy"
          @click="openExistingWorkspace">
          <icon-folder-open v-if="!openingFolder" :size="16" aria-hidden="true" />
          <span>打开已有工作区</span>
        </actionButton>

        <actionButton
          variant="ink"
          size="medium"
          compactTouch
          :disabled="busy"
          @click="createDialogOpen = true">
          <icon-plus :size="16" aria-hidden="true" />
          <span>新建论文工作区</span>
        </actionButton>
      </div>
    </header>

    <div class="entryMetaStrip" aria-label="文献来源与收件箱快捷入口">
      <button
        type="button"
        class="metaPill"
        :class="{ connected: displayZoteroStatus?.detected }"
        aria-haspopup="dialog"
        @click="zoteroDrawerOpen = true">
        <span class="statusDot" aria-hidden="true" />
        <icon-books :size="14" aria-hidden="true" />
        <span v-if="displayZoteroStatus?.detected" class="pillLabel">
          Zotero 只读已连接
          <template v-if="displayZoteroStatus.itemCount !== undefined"> · {{ displayZoteroStatus.itemCount }} 条</template>
        </span>
        <span v-else class="pillLabel">Zotero 只读未连接</span>
      </button>

      <button
        type="button"
        class="metaPill"
        aria-haspopup="dialog"
        @click="feedDrawerOpen = true">
        <icon-inbox :size="14" aria-hidden="true" />
        <span class="pillLabel">信源订阅收件箱</span>
      </button>
    </div>

    <section class="entryContent" aria-label="最近论文工作区">
      <div class="sectionBar">
        <h2 class="sectionHeading">最近论文工作区</h2>
        <div class="sectionRight">
          <span v-if="displayProjects.length" class="countBadge">{{ displayProjects.length }} 个工作区</span>
          <actionButton variant="ghost" size="compact" compactTouch :loading="loadingProjects" @click="loadProjects">
            <icon-refresh v-if="!loadingProjects" :size="15" aria-hidden="true" />
            <span>刷新</span>
          </actionButton>
        </div>
      </div>

      <div v-if="projectsError" class="errorState" role="alert">
        <icon-alert-circle :size="18" class="errorIcon" aria-hidden="true" />
        <span class="errorText">{{ projectsError }}</span>
        <actionButton variant="secondary" size="medium" compactTouch @click="loadProjects">重试</actionButton>
      </div>

      <div v-else-if="!loadingProjects && !displayProjects.length" class="emptyState">
        <div class="emptyHeroMark">
          <scienceBrandMark :size="48" />
        </div>
        <h3 class="emptyTitle">尚无论文工作区</h3>
        <p class="emptyDesc">
          每篇论文或研究课题拥有独立的本地文件夹，文献全文、Markdown 结论卡与绘图版本留痕均透明存储于本地。
        </p>
        <div class="emptyActions">
          <actionButton variant="ink" size="medium" compactTouch @click="createDialogOpen = true">
            <icon-plus :size="16" aria-hidden="true" />
            <span>新建论文工作区</span>
          </actionButton>
          <actionButton variant="secondary" size="medium" compactTouch @click="openExistingWorkspace">
            <icon-folder-open :size="16" aria-hidden="true" />
            <span>打开已有工作区</span>
          </actionButton>
        </div>
      </div>

      <div v-else class="projectsGrid" role="list" aria-label="论文工作区卡片列表">
        <article
          v-for="(project, idx) in displayProjects"
          :key="project.directory"
          class="projectCard"
          :class="{ missing: project.missing, opening: enteringDirectory === project.directory }"
          :style="{ '--staggerIndex': Math.min(idx, 9) }"
          role="listitem">
          <button
            type="button"
            class="cardPrimaryTrigger"
            :disabled="busy"
            :aria-busy="enteringDirectory === project.directory"
            @click="enterProject(project)">
            <div class="cardTop">
              <div class="cardTitleRow">
                <h3 class="cardTitle">{{ project.title || project.name || shortenDirectoryPath(project.directory) }}</h3>
                <span v-if="project.missing" class="missingBadge">
                  <icon-alert-triangle :size="13" aria-hidden="true" />
                  <span>目录缺失</span>
                </span>
              </div>
              <span class="cardPath" :title="project.directory">{{ shortenDirectoryPath(project.directory) }}</span>
            </div>

            <p v-if="project.topicSeed" class="cardSeed">{{ project.topicSeed }}</p>

            <div class="cardStats">
              <span class="statMetrics">
                文献 {{ project.literatureCount }} · 知识卡 {{ project.knowledgeCount }} · 图表 {{ project.figureCount }}
              </span>
              <span class="statTime">{{ formatScienceTime(project.updatedAt) }}</span>
            </div>
          </button>

          <button
            type="button"
            class="removeBtn"
            :disabled="busy"
            :aria-label="`从列表移除 ${project.title}`"
            title="从列表移除（不删除本地文件夹）"
            @click.stop="removeProject(project)">
            <icon-trash :size="15" aria-hidden="true" />
          </button>
        </article>
      </div>
    </section>

    <createProjectDialog v-model="createDialogOpen" @created="onProjectCreated" />
    <feedInboxDrawer v-model="feedDrawerOpen" :projects="projects" @imported="loadProjects" />
    <zoteroDrawer
      v-model="zoteroDrawerOpen"
      :projects="projects"
      :initialStatus="zoteroStatus"
      @synced="loadProjects"
      @statusUpdated="zoteroStatus = $event" />
  </main>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useRoute } from "vue-router";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconBooks,
  IconFolderOpen,
  IconInbox,
  IconPlus,
  IconRefresh,
  IconTrash,
} from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type ScienceProjectSummary, type ZoteroStatus } from "../api";
import { formatScienceTime, shortenDirectoryPath } from "../format";
import { useScienceHost } from "../host";
import createProjectDialog from "./createProjectDialog.vue";
import feedInboxDrawer from "./feedInboxDrawer.vue";
import scienceBrandMark from "./scienceBrandMark.vue";
import zoteroDrawer from "./zoteroDrawer.vue";

const {
  selectDirectory,
  acquireLease,
  releaseLease,
  toast,
  confirmDialog,
  components: { actionButton },
} = useScienceHost();

const emit = defineEmits<{ enterWorkspace: [project: ScienceProjectSummary] }>();

const route = useRoute();
const isGuidePreview = computed(() => route.query.guidePreview === "1");
const previewScienceProjects: ScienceProjectSummary[] = [
  {
    directory: "~/Science/crossModalAlignment",
    title: "Cross-Modal Evidence Alignment",
    topicSeed: "多模态跨基准消融对照、PDF 三审 OCR 校对与异构三席位圆桌推演",
    literatureCount: 48,
    knowledgeCount: 16,
    figureCount: 6,
    updatedAt: Date.now() - 25 * 60_000,
  },
  {
    directory: "~/Science/contextCalibration",
    title: "Long-Context Retrieval Calibration",
    topicSeed: "长上下文召回校准实验曲线与可复现绘图指纹归档",
    literatureCount: 31,
    knowledgeCount: 11,
    figureCount: 4,
    updatedAt: Date.now() - 3 * 3600_000,
  },
  {
    directory: "~/Science/chartLineage",
    title: "Reproducible Chart Lineage",
    topicSeed: "统计显著性检验、Python 绘图脚本 Diff 与 SHA-256 资产溯源",
    literatureCount: 24,
    knowledgeCount: 9,
    figureCount: 5,
    updatedAt: Date.now() - 22 * 3600_000,
  },
];

const projects = ref<ScienceProjectSummary[]>([]);
const loadingProjects = ref(false);
const projectsError = ref("");
const zoteroStatus = ref<ZoteroStatus | null>(null);
const displayProjects = computed(() =>
  projects.value.length ? projects.value : isGuidePreview.value ? previewScienceProjects : [],
);
const displayZoteroStatus = computed<ZoteroStatus | null>(() =>
  zoteroStatus.value?.detected
    ? zoteroStatus.value
    : isGuidePreview.value
      ? { detected: true, itemCount: 48 }
      : zoteroStatus.value,
);
const createDialogOpen = ref(false);
const feedDrawerOpen = ref(false);

defineExpose({
  openCreateDialog: () => {
    if (!busy.value) createDialogOpen.value = true;
  },
});
const zoteroDrawerOpen = ref(false);
const openingFolder = ref(false);
const enteringDirectory = ref("");

const busy = computed(() => openingFolder.value || Boolean(enteringDirectory.value));
let lifetime = new AbortController();

onMounted(() => {
  void loadProjects();
  void loadZoteroStatus();
});

onBeforeUnmount(() => {
  lifetime.abort();
});

async function loadProjects() {
  loadingProjects.value = true;
  projectsError.value = "";
  try {
    const list = await scienceApi.listProjects(lifetime.signal);
    projects.value = list;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    projectsError.value = scienceErrorMessage(error, "读取论文工作区列表失败");
  } finally {
    loadingProjects.value = false;
  }
}

async function loadZoteroStatus() {
  try {
    zoteroStatus.value = await scienceApi.getZoteroStatus(undefined, lifetime.signal);
  } catch {
    // 非阻断探测失败时保持未连接态
  }
}

async function enterProject(project: ScienceProjectSummary) {
  if (busy.value) return;
  if (project.missing) {
    const relocate = await confirmDialog
      .confirm(`论文工作区「${project.title}」的原文件夹不存在，是否重新选择文件夹打开？`, "工作区目录缺失", {
        confirmButtonText: "重新选择目录",
        cancelButtonText: "取消",
        type: "warning",
      })
      .then(() => true, () => false);
    if (!relocate) return;
    await openExistingWorkspace();
    return;
  }

  enteringDirectory.value = project.directory;
  let leaseAcquired = false;
  try {
    const leased = await acquireLease(project.directory);
    if (!leased) return;
    leaseAcquired = true;
    const opened = await scienceApi.openProject(project.directory, lifetime.signal);
    emit("enterWorkspace", opened);
  } catch (error) {
    if (leaseAcquired) await releaseLease().catch(() => {});
    toast.error(scienceErrorMessage(error, "无法打开论文工作区，请重试"));
  } finally {
    enteringDirectory.value = "";
  }
}

async function openExistingWorkspace() {
  if (busy.value) return;
  openingFolder.value = true;
  let leaseAcquired = false;
  try {
    const dir = await selectDirectory();
    if (!dir) return;
    const leased = await acquireLease(dir);
    if (!leased) return;
    leaseAcquired = true;
    const opened = await scienceApi.openProject(dir, lifetime.signal);
    emit("enterWorkspace", opened);
  } catch (error) {
    if (leaseAcquired) await releaseLease().catch(() => {});
    toast.error(scienceErrorMessage(error, "打开已有论文工作区失败"));
  } finally {
    openingFolder.value = false;
  }
}

async function onProjectCreated(project: ScienceProjectSummary) {
  enteringDirectory.value = project.directory;
  try {
    const leased = await acquireLease(project.directory);
    if (!leased) {
      await loadProjects();
      return;
    }
    emit("enterWorkspace", project);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "进入新建工作区失败"));
    await loadProjects();
  } finally {
    enteringDirectory.value = "";
  }
}

async function removeProject(project: ScienceProjectSummary) {
  if (busy.value) return;
  const confirmed = await confirmDialog
    .confirm(
      `确定将「${project.title}」从最近工作区列表中移除？本地文件夹中的文献、Markdown 笔记与绘图版本不会被删除。`,
      "从列表移除工作区",
      { confirmButtonText: "移除", cancelButtonText: "取消", type: "warning" },
    )
    .then(() => true, () => false);
  if (!confirmed) return;

  try {
    await scienceApi.removeProject(project.directory);
    projects.value = projects.value.filter(item => item.directory !== project.directory);
    toast.success("已从列表移除");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "移除失败"));
  }
}
</script>

<style scoped lang="scss">
.scienceEntryPage {
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  overflow-x: hidden;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding:
    calc(var(--uiSpace24) + var(--windowInsetTop, 0px))
    max(var(--uiSpace24), var(--windowInsetRight, 0px))
    calc(var(--uiSpace48) + env(safe-area-inset-bottom))
    max(var(--uiSpace24), var(--windowInsetLeft, 0px), var(--modeSwitchRailOffset, 0px));
  color: var(--uiTextPrimary);

  .entryHeader {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace16);
    width: min(100%, 1160px);
    margin: 0 auto var(--uiSpace12);

    .brandBlock {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      min-width: 0;

      .entryTitle {
        margin: 0;
        font-family: var(--uiFontDisplayFamily);
        font-size: var(--uiFontHeading);
        line-height: var(--uiLineHeading);
        font-weight: 600;
        letter-spacing: -0.018em;
        text-wrap: balance;
      }
    }

    .headerActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);
    }
  }

  .entryMetaStrip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    width: min(100%, 1160px);
    margin: 0 auto var(--uiSpace24);

    .metaPill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      font-variant-numeric: tabular-nums;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:active:not(:disabled) {
        transform: scale(0.97);
      }

      .statusDot {
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiWarningIcon);
        flex-shrink: 0;
      }

      .pillLabel {
        white-space: nowrap;
      }

      &.connected {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);

        .statusDot {
          background: var(--uiSuccessIcon);
        }

        &:hover {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
        }
      }

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }
    }
  }

  .entryContent {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: min(100%, 1160px);
    margin: 0 auto;
    flex: 1 0 auto;

    .sectionBar {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);

      .sectionHeading {
        margin: 0;
        font-size: var(--uiFontTitle);
        line-height: var(--uiLineTitle);
        font-weight: 600;
        letter-spacing: -0.012em;
        text-wrap: balance;
      }

      .sectionRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);

        .countBadge {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          font-variant-numeric: tabular-nums;
        }
      }
    }

    .errorState {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      padding: var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);

      .errorIcon { flex-shrink: 0; color: var(--uiDangerIcon); }
      .errorText { flex: 1; font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
    }

    .emptyState {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      padding: var(--uiSpace64) var(--uiSpace24);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: none;
      text-align: center;

      .emptyHeroMark {
        display: inline-flex;
        margin-bottom: var(--uiSpace16);
      }

      .emptyTitle {
        margin: 0 0 var(--uiSpace8);
        font-size: var(--uiFontTitle);
        line-height: var(--uiLineTitle);
        font-weight: 600;
        letter-spacing: -0.012em;
        text-wrap: balance;
      }

      .emptyDesc {
        max-width: 520px;
        margin: 0 0 var(--uiSpace24);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
        text-wrap: pretty;
      }

      .emptyActions {
        display: flex;
        flex-wrap: wrap;
        justify-content: center;
        gap: var(--uiSpace12);
      }
    }

    .projectsGrid {
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
      gap: var(--uiSpace12);

      .projectCard {
        position: relative;
        display: flex;
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: none;
        animation:
          sciCardRise var(--uiDurationSpringGentle) var(--uiSpringGentle) calc(var(--staggerIndex, 0) * 36ms) both,
          sciCardFade var(--uiDurationSlow) var(--uiEaseOutExpo) calc(var(--staggerIndex, 0) * 36ms) both;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationSpringGentle) var(--uiSpringGentle);

        &:hover {
          background: var(--uiBgElevated);
          transform: translateY(-3px);
        }

        &:active {
          transform: scale(0.985);
          transition-duration: var(--uiDurationInstant);
        }

        .cardPrimaryTrigger {
          display: flex;
          flex-direction: column;
          justify-content: space-between;
          gap: var(--uiSpace12);
          width: 100%;
          padding: var(--uiSpace16);
          padding-right: var(--uiSpace48);
          border: 0;
          border-radius: inherit;
          background: transparent;
          color: inherit;
          text-align: left;
          cursor: pointer;

          &:focus-visible {
            outline: none;
            background: var(--uiFillSubtle);
          }

          &:disabled {
            opacity: 0.6;
            cursor: not-allowed;
          }
        }

        .cardTop {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          min-width: 0;

          .cardTitleRow {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
          }

          .cardTitle {
            margin: 0;
            font-size: var(--uiFontTitleSm);
            line-height: var(--uiLineTitleSm);
            font-weight: 600;
            letter-spacing: -0.006em;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .missingBadge {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            flex-shrink: 0;
            padding: var(--uiSpace2) var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiWarningTint);
            color: var(--uiWarningText);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }

          .cardPath {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            font-family: var(--uiFontMono);
            font-variant-numeric: tabular-nums slashed-zero;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .cardSeed {
          margin: 0;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          display: -webkit-box;
          -webkit-line-clamp: 2;
          -webkit-box-orient: vertical;
          overflow: hidden;
        }

        .cardStats {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-variant-numeric: tabular-nums;

          .statMetrics {
            min-width: 0;
          }

          .statTime {
            margin-left: auto;
            color: var(--uiTextTertiary);
            white-space: nowrap;
          }
        }

        .removeBtn {
          position: absolute;
          top: var(--uiSpace12);
          right: var(--uiSpace12);
          display: grid;
          place-items: center;
          width: 28px;
          height: 28px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          opacity: 0;
          transition:
            opacity var(--uiDurationFast) var(--uiEaseStandard),
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:active:not(:disabled) {
            transform: scale(0.94);
          }

          &:hover {
            background: var(--uiDangerTint);
            color: var(--uiDangerText);
          }

          &:focus-visible {
            opacity: 1;
            outline: none;
            background: var(--uiDangerTintHover);
            color: var(--uiDangerText);
          }
        }

        &:hover .removeBtn,
        &:focus-within .removeBtn {
          opacity: 1;
        }

        // 窄宽度：不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）；粗指针照旧按媒体查询。
        @media (max-width: 640px) {
          :where(:root:not(.moduleSplit)) & .removeBtn {
            opacity: 1;
          }
        }
        @container codaPane (max-width: 640px) {
          .removeBtn {
            opacity: 1;
          }
        }
        @media (pointer: coarse) {
          .removeBtn {
            opacity: 1;
          }
        }
      }
    }
  }
}

// 不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）。
@media (max-width: 640px) {
  :where(:root:not(.moduleSplit)) .scienceEntryPage {
    padding-right: max(var(--uiSpace16), var(--windowInsetRight, 0px));
    padding-left: max(var(--uiSpace16), var(--windowInsetLeft, 0px), var(--modeSwitchRailOffset, 0px));
  }
}

@container codaPane (max-width: 640px) {
  .scienceEntryPage {
    padding-right: max(var(--uiSpace16), var(--windowInsetRight, 0px));
    padding-left: max(var(--uiSpace16), var(--windowInsetLeft, 0px), var(--modeSwitchRailOffset, 0px));
  }
}

@keyframes sciCardRise {
  from { transform: translateY(10px); }
  to { transform: translateY(0); }
}

@keyframes sciCardFade {
  from { opacity: 0; }
  to { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .scienceEntryPage .entryMetaStrip .metaPill,
  .scienceEntryPage .entryContent .projectsGrid .projectCard,
  .scienceEntryPage .entryContent .projectsGrid .projectCard .removeBtn {
    animation: none;
    transition: none;
  }
}
</style>

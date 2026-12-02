<template>
  <main class="scienceEntryPage" :aria-busy="loadingProjects">
    <header class="entryHeader">
      <div class="brandBlock">
        <div class="brandIconWrap" aria-hidden="true">
          <icon-flask :size="22" />
        </div>
        <div class="brandText">
          <h1 class="entryTitle">Coda for Science</h1>
          <p class="entrySubtitle">一论文一独立工作区 · 本地 Markdown 透明知识库 · 异构多模型圆桌</p>
        </div>
      </div>

      <div class="headerActions">
        <button
          type="button"
          class="zoteroPill"
          :class="{ connected: zoteroStatus?.detected }"
          aria-haspopup="dialog"
          @click="zoteroDrawerOpen = true">
          <span class="statusDot" aria-hidden="true" />
          <icon-books :size="15" aria-hidden="true" />
          <span v-if="zoteroStatus?.detected">
            Zotero 只读已连接
            <template v-if="zoteroStatus.itemCount !== undefined"> · {{ zoteroStatus.itemCount }} 条</template>
          </span>
          <span v-else>Zotero 只读未连接 · 指定路径</span>
        </button>

        <actionButton variant="secondary" size="medium" compactTouch @click="feedDrawerOpen = true">
          <icon-inbox :size="16" aria-hidden="true" />
          <span>信源订阅收件箱</span>
        </actionButton>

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
          variant="primary"
          size="medium"
          compactTouch
          :disabled="busy"
          @click="createDialogOpen = true">
          <icon-plus :size="16" aria-hidden="true" />
          <span>新建论文工作区</span>
        </actionButton>
      </div>
    </header>

    <section v-if="!isStandaloneApp" class="scopeNotice" aria-label="工作区模式说明">
      <icon-info-circle :size="16" class="noticeIcon" aria-hidden="true" />
      <span class="noticeText">
        Science 坚持「一论文一独立工作区」，不提供无工作区自由闲聊；日常泛读、跨课题早报与随想请切回 Coda Bot 进行。
      </span>
      <button type="button" class="noticeAction" @click="exitToBot">
        <span>返回 Coda Bot</span>
        <icon-arrow-right :size="14" aria-hidden="true" />
      </button>
    </section>

    <section class="entryContent" aria-label="最近论文工作区">
      <div class="sectionBar">
        <h2 class="sectionHeading">最近论文工作区</h2>
        <div class="sectionRight">
          <span v-if="projects.length" class="countBadge">{{ projects.length }} 个工作区</span>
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

      <div v-else-if="!loadingProjects && !projects.length" class="emptyState">
        <div class="emptyHeroIcon" aria-hidden="true">
          <icon-microscope :size="40" stroke="1.25" />
        </div>
        <h3 class="emptyTitle">尚无论文工作区</h3>
        <p class="emptyDesc">
          每篇论文或研究课题拥有独立的本地文件夹，文献全文、Markdown 结论卡与绘图版本留痕均透明存储于本地。
        </p>
        <div class="emptyActions">
          <actionButton variant="primary" size="medium" compactTouch @click="createDialogOpen = true">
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
          v-for="project in projects"
          :key="project.directory"
          class="projectCard"
          :class="{ missing: project.missing, opening: enteringDirectory === project.directory }"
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
              <span class="statChip">
                <icon-book :size="13" aria-hidden="true" />
                <span>文献 {{ project.literatureCount }}</span>
              </span>
              <span class="statChip">
                <icon-notes :size="13" aria-hidden="true" />
                <span>知识卡 {{ project.knowledgeCount }}</span>
              </span>
              <span class="statChip">
                <icon-chart-line :size="13" aria-hidden="true" />
                <span>图表 {{ project.figureCount }}</span>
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
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowRight,
  IconBook,
  IconBooks,
  IconChartLine,
  IconFlask,
  IconFolderOpen,
  IconInbox,
  IconInfoCircle,
  IconMicroscope,
  IconNotes,
  IconPlus,
  IconRefresh,
  IconTrash,
} from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type ScienceProjectSummary, type ZoteroStatus } from "../api";
import { formatScienceTime, shortenDirectoryPath } from "../format";
import { useScienceHost } from "../host";
import createProjectDialog from "./createProjectDialog.vue";
import feedInboxDrawer from "./feedInboxDrawer.vue";
import zoteroDrawer from "./zoteroDrawer.vue";

const {
  isStandaloneApp,
  exitToBot,
  selectDirectory,
  acquireLease,
  releaseLease,
  toast,
  confirmDialog,
  components: { actionButton },
} = useScienceHost();

const emit = defineEmits<{ enterWorkspace: [project: ScienceProjectSummary] }>();

const projects = ref<ScienceProjectSummary[]>([]);
const loadingProjects = ref(false);
const projectsError = ref("");
const zoteroStatus = ref<ZoteroStatus | null>(null);
const createDialogOpen = ref(false);
const feedDrawerOpen = ref(false);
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
  min-height: var(--appHeight);
  padding:
    calc(var(--uiSpace24) + var(--windowInsetTop, 0px))
    max(var(--uiSpace24), var(--windowInsetRight, 0px))
    calc(var(--uiSpace64) + var(--uiSpace48))
    max(var(--uiSpace24), var(--windowInsetLeft, 0px));
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);

  .entryHeader {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace16);
    width: min(100%, 1160px);
    margin: 0 auto var(--uiSpace20);

    .brandBlock {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      min-width: 0;

      .brandIconWrap {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 44px;
        height: 44px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }

      .brandText {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;

        .entryTitle {
          margin: 0;
          font-size: var(--uiFontHeading);
          line-height: var(--uiLineHeading);
          font-weight: 600;
        }

        .entrySubtitle {
          margin: 0;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }
      }
    }

    .headerActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);

      .zoteroPill {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        height: 32px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        .statusDot {
          width: 7px;
          height: 7px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiWarningIcon);
        }

        &.connected {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
          .statusDot { background: var(--uiSuccessIcon); }
        }

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &.connected:hover { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      }
    }
  }

  .scopeNotice {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    width: min(100%, 1160px);
    margin: 0 auto var(--uiSpace20);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .noticeIcon {
      flex-shrink: 0;
      color: var(--uiInfoIcon);
    }

    .noticeText {
      flex: 1 1 260px;
      min-width: 0;
    }

    .noticeAction {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiBrandText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillStrong); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    }
  }

  .entryContent {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: min(100%, 1160px);
    margin: 0 auto;
    flex: 1;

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
      }

      .sectionRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);

        .countBadge {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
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
      .errorText { flex: 1; font-size: var(--uiFontBodySm); }
    }

    .emptyState {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      padding: var(--uiSpace64) var(--uiSpace24);
      border-radius: var(--uiRadiusLg);
      background: var(--uiBgSurface);
      text-align: center;

      .emptyHeroIcon {
        display: grid;
        place-items: center;
        width: 72px;
        height: 72px;
        margin-bottom: var(--uiSpace16);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
      }

      .emptyTitle {
        margin: 0 0 var(--uiSpace8);
        font-size: var(--uiFontTitle);
        line-height: var(--uiLineTitle);
        font-weight: 600;
      }

      .emptyDesc {
        max-width: 520px;
        margin: 0 0 var(--uiSpace24);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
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
      gap: var(--uiSpace16);

      .projectCard {
        position: relative;
        display: flex;
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: var(--uiShadowNode);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiBgElevated);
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
          gap: var(--uiSpace8);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-variant-numeric: tabular-nums;

          .statChip {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            padding: var(--uiSpace2) var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillSubtle);
          }

          .statTime {
            margin-left: auto;
            color: var(--uiTextTertiary);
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
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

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

        @media (max-width: 640px), (pointer: coarse) {
          .removeBtn {
            opacity: 1;
          }
        }
      }
    }
  }
}

@media (max-width: 640px) {
  .scienceEntryPage {
    padding-inline: var(--uiSpace16);
  }
}
</style>

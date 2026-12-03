<template>
  <teleport to="body">
    <transition name="drawerSlide">
      <div v-if="visible" class="scienceDrawerOverlay" @click.self="visible = false">
        <aside
          class="scienceDrawerPanel"
          role="dialog"
          aria-modal="true"
          aria-label="信源订阅收件箱"
          @keydown.esc.stop="visible = false">
          <header class="drawerHeader">
            <span class="drawerBadge" aria-hidden="true"><icon-inbox :size="16" /></span>
            <div class="drawerTitleGroup">
              <h2 class="drawerTitle">信源订阅收件箱</h2>
              <p class="drawerSubtitle">拉取公开合规学术源最新稿件，一键导入目标论文工作区</p>
            </div>
            <button type="button" class="closeBtn" aria-label="关闭信源订阅收件箱" @click="visible = false">
              <icon-x :size="16" aria-hidden="true" />
            </button>
          </header>

          <section class="feedControls">
            <div class="sourcePills" role="radiogroup" aria-label="选择学术信源">
              <button
                v-for="src in literatureSourceOptions"
                :key="src.id"
                type="button"
                class="sourcePill"
                role="radio"
                :aria-checked="selectedSource === src.id"
                @click="selectedSource = src.id">
                {{ src.label }}
              </button>
            </div>

            <div class="filterInputs">
              <textInput
                v-model="categoryInput"
                clearable
                :placeholder="currentSourceMeta.categoryPlaceholder"
                aria-label="分类或期刊" />
              <textInput
                v-model="queryInput"
                clearable
                placeholder="关键词过滤（可选）"
                aria-label="关键词过滤"
                @keydown.enter.prevent="fetchFeed" />
            </div>

            <div class="targetRow">
              <selectBox
                v-if="projects.length"
                v-model="targetDirectory"
                class="targetSelect"
                placeholder="选择导入的目标工作区"
                ariaLabel="选择导入的目标论文工作区">
                <selectOption
                  v-for="proj in projects"
                  :key="proj.directory"
                  :label="proj.title"
                  :value="proj.directory" />
              </selectBox>
              <span v-else class="noProjectHint">暂无工作区，请先新建论文工作区后再导入</span>

              <actionButton
                variant="ink"
                size="medium"
                compactTouch
                :loading="loading"
                @click="fetchFeed">
                <icon-refresh v-if="!loading" :size="16" aria-hidden="true" />
                <span>拉取最新稿件</span>
              </actionButton>
            </div>
          </section>

          <div class="drawerBody" :aria-busy="loading">
            <div v-if="errorMsg" class="errorBanner" role="alert">
              <icon-alert-circle :size="16" aria-hidden="true" />
              <span>{{ errorMsg }}</span>
            </div>

            <div v-else-if="!items.length && !loading" class="emptyBox">
              <icon-inbox :size="40" stroke="1.25" class="emptyIcon" aria-hidden="true" />
              <p class="emptyTitle">{{ hasFetched ? "未拉取到符合条件的新稿件" : "选择学术信源并点击拉取" }}</p>
              <p class="emptyDesc">仅使用官方公开 API 合规拉取（arXiv / bioRxiv / medRxiv / PubMed / OpenAlex）。</p>
            </div>

            <ul v-else class="feedList" aria-label="拉取的文献列表">
              <li v-for="item in items" :key="item.id" class="feedItem">
                <div class="itemTop">
                  <div class="itemBadges">
                    <span class="sourceBadge">{{ item.source }}</span>
                    <span v-if="item.category" class="metaBadge">{{ item.category }}</span>
                    <span v-if="item.isOpenAccess" class="oaBadge">OA</span>
                    <span v-if="item.publishedAt || item.year" class="dateText">{{ item.publishedAt || item.year }}</span>
                  </div>
                  <actionButton
                    variant="secondary"
                    size="compact"
                    compactTouch
                    :disabled="!targetDirectory || importingIds.has(item.id)"
                    :loading="importingIds.has(item.id)"
                    @click="importPaper(item)">
                    <icon-download v-if="!importingIds.has(item.id)" :size="13" aria-hidden="true" />
                    <span>{{ importedIds.has(item.id) ? "已导入" : "导入工作区" }}</span>
                  </actionButton>
                </div>

                <h4 class="itemTitle">{{ item.title }}</h4>
                <p v-if="item.authors.length" class="itemAuthors">
                  {{ item.authors.slice(0, 4).join(", ") }}{{ item.authors.length > 4 ? ` 等 ${item.authors.length} 位作者` : "" }}
                </p>
                <p v-if="item.abstractText" class="itemAbstract">{{ item.abstractText }}</p>
                <div class="itemFooter">
                  <span v-if="item.doi" class="doiText">DOI: {{ item.doi }}</span>
                  <span v-else-if="item.arxivId" class="doiText">arXiv: {{ item.arxivId }}</span>
                  <span v-else-if="item.pmid" class="doiText">PMID: {{ item.pmid }}</span>
                </div>
              </li>
            </ul>
          </div>
        </aside>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconAlertCircle, IconDownload, IconInbox, IconRefresh, IconX } from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type PublicLiteratureItem, type ScienceProjectSummary } from "../api";
import { useScienceHost } from "../host";
import { literatureSourceOptions, type LiteratureSource } from "../presets";

const {
  toast,
  components: { actionButton, selectBox, selectOption, textInput },
} = useScienceHost();

const visible = defineModel<boolean>({ default: false });
const props = defineProps<{ projects: readonly ScienceProjectSummary[] }>();
const emit = defineEmits<{ imported: [directory: string] }>();

const selectedSource = ref<LiteratureSource>("arxiv");
const categoryInput = ref("");
const queryInput = ref("");
const targetDirectory = ref("");
const loading = ref(false);
const hasFetched = ref(false);
const errorMsg = ref("");
const items = ref<PublicLiteratureItem[]>([]);
const importingIds = ref(new Set<string>());
const importedIds = ref(new Set<string>());
let activeController: AbortController | undefined;

const currentSourceMeta = computed(
  () => literatureSourceOptions.find(item => item.id === selectedSource.value) ?? literatureSourceOptions[0]!,
);

watch(
  () => props.projects,
  list => {
    if (!targetDirectory.value || !list.some(item => item.directory === targetDirectory.value)) {
      targetDirectory.value = list[0]?.directory ?? "";
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => activeController?.abort());

async function fetchFeed() {
  if (loading.value) return;
  activeController?.abort();
  activeController = new AbortController();
  loading.value = true;
  errorMsg.value = "";
  hasFetched.value = true;
  try {
    const res = await scienceApi.fetchFeed(
      {
        source: selectedSource.value,
        category: categoryInput.value.trim() || undefined,
        query: queryInput.value.trim() || undefined,
        limit: 25,
        directory: targetDirectory.value || undefined,
      },
      activeController.signal,
    );
    items.value = res.items;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    errorMsg.value = scienceErrorMessage(error, "拉取信源失败，请检查网络连接或参数");
  } finally {
    loading.value = false;
  }
}

async function importPaper(item: PublicLiteratureItem) {
  if (!targetDirectory.value || importingIds.value.has(item.id)) return;
  importingIds.value.add(item.id);
  try {
    await scienceApi.importLiterature({
      directory: targetDirectory.value,
      source: "public",
      item,
      runOcr: false,
    });
    importedIds.value.add(item.id);
    toast.success("已导入至论文工作区");
    emit("imported", targetDirectory.value);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "导入文献失败"));
  } finally {
    importingIds.value.delete(item.id);
  }
}
</script>

<style scoped lang="scss">
.scienceDrawerOverlay {
  --drawerInsetY: max(var(--uiSpace16), env(safe-area-inset-top, 0px), env(safe-area-inset-bottom, 0px));
  --drawerInsetX: var(--uiSpace16);
  position: fixed;
  inset: 0;
  z-index: var(--uiZModeOverlay);
  display: flex;
  justify-content: flex-end;
  box-sizing: border-box;
  padding: var(--drawerInsetY) max(var(--drawerInsetX), env(safe-area-inset-right, 0px)) var(--drawerInsetY) max(var(--drawerInsetX), env(safe-area-inset-left, 0px));
  background: var(--uiScrim);
}

:global(html.windowsWindow) .scienceDrawerOverlay {
  --drawerInsetY: max(var(--uiSpace16), var(--windowInsetTop, 0px));
}

@media (max-width: 720px) {
  .scienceDrawerOverlay {
    --drawerInsetY: max(var(--uiSpace16), var(--windowInsetTop, 0px), env(safe-area-inset-top, 0px), env(safe-area-inset-bottom, 0px));
  }
}

.scienceDrawerPanel {
  display: flex;
  flex-direction: column;
  width: min(560px, 100%);
  height: 100%;
  border-radius: var(--uiRadiusLg);
  overflow: hidden;
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
  color: var(--uiTextPrimary);

  .drawerHeader {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace10);
    flex-shrink: 0;
    padding: var(--uiSpace20) var(--uiSpace20) var(--uiSpace16);

    .drawerBadge {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      width: 28px;
      height: 28px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiInfoTint);
      color: var(--uiInfoIcon);
    }

    .drawerTitleGroup {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;
    }

    .drawerTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
      line-height: var(--uiLineTitle);
      font-weight: 600;
      letter-spacing: -0.012em;
    }

    .drawerSubtitle {
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .closeBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 28px;
      height: 28px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition:
        background-color var(--uiDurationInstant) var(--uiEaseStandard),
        color var(--uiDurationInstant) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    }
  }

  .feedControls {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    flex-shrink: 0;
    margin: 0 var(--uiSpace20);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim);

    .sourcePills {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .sourcePill {
        height: 28px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:active:not(:disabled) { transform: scale(0.96); }

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        &[aria-checked="true"] {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }
      }
    }

    .filterInputs {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--uiSpace8);
    }

    .targetRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);

      .targetSelect {
        flex: 1;
        min-width: 0;
      }

      .noProjectHint {
        flex: 1;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }
    }
  }

  .drawerBody {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16) var(--uiSpace20) var(--uiSpace20);
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .errorBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .emptyBox {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: var(--uiSpace32) var(--uiSpace16);
    text-align: center;

    .emptyIcon {
      color: var(--uiTextTertiary);
      margin-bottom: var(--uiSpace12);
    }

    .emptyTitle {
      margin: 0 0 var(--uiSpace6);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      line-height: var(--uiLineTitleSm);
      font-weight: 600;
    }

    .emptyDesc {
      max-width: 340px;
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .feedList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    margin: 0;
    padding: 0;
    list-style: none;

    .feedItem {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding: var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: var(--uiSurfaceRim);

      .itemTop {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
      }

      .itemBadges {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace6);

        .sourceBadge,
        .metaBadge,
        .oaBadge {
          padding: var(--uiSpace2) var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;
        }

        .sourceBadge { background: var(--uiInfoTint); color: var(--uiInfoText); }
        .metaBadge { background: var(--uiFillDefault); color: var(--uiTextSecondary); }
        .oaBadge { background: var(--uiSuccessTint); color: var(--uiSuccessText); }

        .dateText {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          font-variant-numeric: tabular-nums;
        }
      }

      .itemTitle {
        margin: 0;
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
      }

      .itemAuthors {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }

      .itemAbstract {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        display: -webkit-box;
        -webkit-line-clamp: 3;
        -webkit-box-orient: vertical;
        overflow: hidden;
      }

      .itemFooter {
        display: flex;
        align-items: center;
        gap: var(--uiSpace12);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-family: var(--uiFontMono);
        font-variant-numeric: tabular-nums slashed-zero;
      }
    }
  }
}

.drawerSlide-enter-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo);
  .scienceDrawerPanel { transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle); }
}

.drawerSlide-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
  .scienceDrawerPanel { transition: transform var(--uiDurationFast) var(--uiEaseExit); }
}

.drawerSlide-enter-from,
.drawerSlide-leave-to {
  opacity: 0;
  .scienceDrawerPanel { transform: translateX(24px); }
}

@media (prefers-reduced-motion: reduce) {
  .drawerSlide-enter-active,
  .drawerSlide-leave-active,
  .drawerSlide-enter-active .scienceDrawerPanel,
  .drawerSlide-leave-active .scienceDrawerPanel {
    transition: none;
  }
}
</style>

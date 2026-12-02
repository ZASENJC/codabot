<template>
  <teleport to="body">
    <transition name="drawerSlide">
      <div v-if="visible" class="scienceDrawerOverlay" @click.self="visible = false">
        <aside
          class="scienceDrawerPanel"
          role="dialog"
          aria-modal="true"
          aria-label="本机 Zotero 只读浏览"
          @keydown.esc.stop="visible = false">
          <header class="drawerHeader">
            <div class="drawerTitleGroup">
              <span class="drawerTitle">本机 Zotero 只读文献库</span>
              <span class="drawerSubtitle">以只读快照读取分类、题录与已抓取 PDF（不锁库、不改原库）</span>
            </div>
            <button type="button" class="closeBtn" aria-label="关闭 Zotero 抽屉" @click="visible = false">
              <icon-x :size="16" aria-hidden="true" />
            </button>
          </header>

          <section class="zoteroConfig">
            <div class="pathRow">
              <textInput
                v-model="dataDirInput"
                size="small"
                clearable
                placeholder="默认自动探测（如 ~/Zotero），或手动指定路径"
                aria-label="Zotero 数据目录路径"
                @keydown.enter.prevent="reloadAll" />
              <actionButton variant="secondary" size="medium" compactTouch :disabled="loading" @click="browseZoteroDir">
                浏览
              </actionButton>
              <actionButton variant="secondary" size="medium" compactTouch :loading="loading" @click="reloadAll">
                探测
              </actionButton>
            </div>

            <div class="statusLine">
              <span class="statusPill" :class="status?.detected ? 'ok' : 'idle'">
                <span class="statusDot" aria-hidden="true" />
                <span v-if="status?.detected">
                  已连接：{{ status.dataDir || "本地接口" }}
                  <template v-if="status.itemCount !== undefined"> · {{ status.itemCount }} 条题录</template>
                </span>
                <span v-else>{{ status?.message || "未检测到本机 Zotero 数据目录" }}</span>
              </span>
            </div>

            <div v-if="status?.detected" class="filterRow">
              <selectBox
                v-model="selectedCollection"
                size="small"
                class="collectionSelect"
                placeholder="全部分类"
                ariaLabel="按 Zotero 分类过滤"
                @change="loadItems">
                <selectOption label="全部分类" value="" />
                <selectOption
                  v-for="col in collections"
                  :key="col.key"
                  :label="col.itemCount !== undefined ? `${col.name} (${col.itemCount})` : col.name"
                  :value="col.key" />
              </selectBox>
              <textInput
                v-model="queryText"
                size="small"
                clearable
                placeholder="搜索题录标题 / 作者 / DOI…"
                aria-label="搜索 Zotero 题录"
                @keydown.enter.prevent="loadItems" />
            </div>

            <div v-if="status?.detected" class="syncRow">
              <selectBox
                v-if="projects.length"
                v-model="targetDirectory"
                size="small"
                class="targetSelect"
                placeholder="选择同步至论文工作区"
                ariaLabel="选择同步目标论文工作区">
                <selectOption
                  v-for="proj in projects"
                  :key="proj.directory"
                  :label="proj.title"
                  :value="proj.directory" />
              </selectBox>
              <span v-else class="noProjectHint">暂无工作区，请先新建后再同步</span>
              <actionButton
                variant="ink"
                size="medium"
                compactTouch
                :loading="syncing"
                :disabled="!selectedKeys.size || !targetDirectory || syncing"
                @click="syncSelected">
                同步所选 ({{ selectedKeys.size }})
              </actionButton>
            </div>
          </section>

          <div class="drawerBody" :aria-busy="loading">
            <div v-if="errorMsg" class="errorBanner" role="alert">
              <icon-alert-circle :size="15" aria-hidden="true" />
              <span>{{ errorMsg }}</span>
            </div>
            <div v-else-if="!items.length && !loading" class="emptyBox">
              <icon-books :size="36" class="emptyIcon" aria-hidden="true" />
              <p class="emptyTitle">{{ status?.detected ? "当前分类暂无匹配题录" : "尚未连接到 Zotero 库" }}</p>
              <p class="emptyDesc">可指定包含 zotero.sqlite 的目录，或在运行 Zotero 7 时开启本地读取。</p>
            </div>
            <ul v-else class="zoteroList" aria-label="Zotero 题录列表">
              <li
                v-for="item in items"
                :key="item.key"
                class="zoteroItem"
                :class="{ selected: selectedKeys.has(item.key) }"
                @click="toggleSelection(item.key)">
                <span class="checkBox" :class="{ checked: selectedKeys.has(item.key) }" aria-hidden="true">
                  <icon-check v-if="selectedKeys.has(item.key)" :size="12" aria-hidden="true" />
                </span>
                <div class="itemMain">
                  <div class="itemHead">
                    <span class="itemTitle">{{ item.title }}</span>
                    <span class="pdfPill" :class="{ ready: item.hasPdf }">
                      {{ item.hasPdf ? "本地 PDF 就绪" : "仅题录" }}
                    </span>
                  </div>
                  <div class="itemMeta">
                    <span v-if="item.authors.length">{{ item.authors.slice(0, 3).join(", ") }}</span>
                    <span v-if="item.year" class="tabularNums">{{ item.year }}</span>
                    <span v-if="item.venue">{{ item.venue }}</span>
                    <span v-if="item.doi" class="monoTag">{{ item.doi }}</span>
                  </div>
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
import { onBeforeUnmount, ref, watch } from "vue";
import { IconAlertCircle, IconBooks, IconCheck, IconX } from "@tabler/icons-vue";
import {
  scienceApi,
  scienceErrorMessage,
  type ScienceProjectSummary,
  type ZoteroCollection,
  type ZoteroItem,
  type ZoteroStatus,
} from "../api";
import { useScienceHost } from "../host";

const {
  selectDirectory,
  toast,
  components: { actionButton, selectBox, selectOption, textInput },
} = useScienceHost();

const visible = defineModel<boolean>({ default: false });
const props = defineProps<{
  projects: readonly ScienceProjectSummary[];
  initialStatus?: ZoteroStatus | null;
}>();
const emit = defineEmits<{
  synced: [directory: string];
  statusUpdated: [status: ZoteroStatus];
}>();

const dataDirInput = ref("");
const status = ref<ZoteroStatus | null>(null);
const collections = ref<ZoteroCollection[]>([]);
const selectedCollection = ref("");
const queryText = ref("");
const items = ref<ZoteroItem[]>([]);
const selectedKeys = ref(new Set<string>());
const targetDirectory = ref("");
const loading = ref(false);
const syncing = ref(false);
const errorMsg = ref("");
let controller: AbortController | undefined;

watch(
  () => props.projects,
  list => {
    if (!targetDirectory.value || !list.some(item => item.directory === targetDirectory.value)) {
      targetDirectory.value = list[0]?.directory ?? "";
    }
  },
  { immediate: true },
);

watch(
  visible,
  open => {
    if (!open) return;
    if (props.initialStatus && !status.value) {
      status.value = props.initialStatus;
      if (props.initialStatus.dataDir && !dataDirInput.value) {
        dataDirInput.value = props.initialStatus.dataDir;
      }
    }
    void reloadAll();
  },
);

onBeforeUnmount(() => controller?.abort());

async function browseZoteroDir() {
  const dir = await selectDirectory();
  if (!dir) return;
  dataDirInput.value = dir;
  await reloadAll();
}

async function reloadAll() {
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  errorMsg.value = "";
  selectedKeys.value.clear();
  try {
    const dir = dataDirInput.value.trim() || undefined;
    const nextStatus = await scienceApi.getZoteroStatus(dir, controller.signal);
    status.value = nextStatus;
    emit("statusUpdated", nextStatus);
    if (nextStatus.dataDir && !dir) {
      dataDirInput.value = nextStatus.dataDir;
    }
    if (!nextStatus.detected) {
      collections.value = [];
      items.value = [];
      return;
    }
    const [cols, fetchedItems] = await Promise.all([
      scienceApi.getZoteroCollections(dataDirInput.value.trim() || undefined, controller.signal),
      scienceApi.getZoteroItems(
        {
          dataDir: dataDirInput.value.trim() || undefined,
          collectionKey: selectedCollection.value || undefined,
          query: queryText.value.trim() || undefined,
        },
        controller.signal,
      ),
    ]);
    collections.value = cols;
    items.value = fetchedItems;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    errorMsg.value = scienceErrorMessage(error, "读取本机 Zotero 库失败");
  } finally {
    loading.value = false;
  }
}

async function loadItems() {
  if (!status.value?.detected) return;
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  errorMsg.value = "";
  try {
    items.value = await scienceApi.getZoteroItems(
      {
        dataDir: dataDirInput.value.trim() || undefined,
        collectionKey: selectedCollection.value || undefined,
        query: queryText.value.trim() || undefined,
      },
      controller.signal,
    );
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    errorMsg.value = scienceErrorMessage(error, "检索 Zotero 题录失败");
  } finally {
    loading.value = false;
  }
}

function toggleSelection(key: string) {
  if (selectedKeys.value.has(key)) selectedKeys.value.delete(key);
  else selectedKeys.value.add(key);
}

async function syncSelected() {
  if (!selectedKeys.value.size || !targetDirectory.value || syncing.value) return;
  syncing.value = true;
  try {
    const res = await scienceApi.syncZoteroItems({
      directory: targetDirectory.value,
      dataDir: dataDirInput.value.trim() || undefined,
      itemKeys: [...selectedKeys.value],
      runOcr: false,
    });
    toast.success(`已从 Zotero 同步 ${res.imported.length} 篇文献`);
    selectedKeys.value.clear();
    emit("synced", targetDirectory.value);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "同步 Zotero 文献失败"));
  } finally {
    syncing.value = false;
  }
}
</script>

<style scoped lang="scss">
.scienceDrawerOverlay {
  position: fixed;
  inset: 0;
  z-index: var(--uiZModeOverlay);
  display: flex;
  justify-content: flex-end;
  background: var(--uiScrim);
}

.scienceDrawerPanel {
  display: flex;
  flex-direction: column;
  width: min(560px, 100vw);
  height: 100%;
  padding-top: var(--windowInsetTop, 0px);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
  color: var(--uiTextPrimary);

  .drawerHeader {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16) var(--uiSpace20) var(--uiSpace12);

    .drawerTitleGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }

    .drawerTitle {
      font-size: var(--uiFontTitle);
      line-height: var(--uiLineTitle);
      font-weight: 600;
      letter-spacing: -0.012em;
    }

    .drawerSubtitle {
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

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
    }
  }

  .zoteroConfig {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12) var(--uiSpace20);
    background: var(--uiFillSubtle);

    .pathRow,
    .filterRow,
    .syncRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
    }

    .collectionSelect,
    .targetSelect {
      flex: 1;
      min-width: 0;
    }

    .noProjectHint {
      flex: 1;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
    }

    .statusLine {
      display: flex;
      align-items: center;

      .statusPill {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        padding: var(--uiSpace4) var(--uiSpace12);
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        .statusDot {
          width: 7px;
          height: 7px;
          border-radius: var(--uiRadiusFull);
        }

        &.ok {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
          .statusDot { background: var(--uiSuccessIcon); }
        }

        &.idle {
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          .statusDot { background: var(--uiWarningIcon); }
        }
      }
    }
  }

  .drawerBody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16) var(--uiSpace20);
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
  }

  .emptyBox {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: var(--uiSpace48) var(--uiSpace16);
    text-align: center;

    .emptyIcon { color: var(--uiTextTertiary); margin-bottom: var(--uiSpace12); }
    .emptyTitle { margin: 0 0 var(--uiSpace4); font-size: var(--uiFontTitleSm); font-weight: 600; }
    .emptyDesc { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontLabel); }
  }

  .zoteroList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    margin: 0;
    padding: 0;
    list-style: none;

    .zoteroItem {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace12);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillSubtle); }
      &.selected { background: var(--uiBrandTint); }

      .checkBox {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 16px;
        height: 16px;
        margin-top: 2px;
        border-radius: 4px;
        box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);

        &.checked {
          background: var(--uiBrand);
          box-shadow: none;
          color: var(--uiTextOnBrand);
        }
      }

      .itemMain {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        flex: 1;
        min-width: 0;

        .itemHead {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: var(--uiSpace8);

          .itemTitle {
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            font-weight: 600;
          }

          .pdfPill {
            flex-shrink: 0;
            padding: var(--uiSpace2) var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);

            &.ready {
              background: var(--uiSuccessTint);
              color: var(--uiSuccessText);
            }
          }
        }

        .itemMeta {
          display: flex;
          flex-wrap: wrap;
          gap: var(--uiSpace8);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);

          .tabularNums { font-variant-numeric: tabular-nums; }
          .monoTag { font-family: var(--uiFontMono); font-variant-numeric: tabular-nums slashed-zero; color: var(--uiTextTertiary); }
        }
      }
    }
  }
}

.drawerSlide-enter-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseEnter);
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

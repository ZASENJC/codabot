<template>
  <teleport to="body" :disabled="docked">
    <transition name="botDocDrawerFade">
      <div
        v-show="!minimized"
        class="botDocDrawerBackdrop"
        :class="{ docked }"
        role="presentation"
        @mousedown.self="emit('close')"
      >
        <aside
          class="botDocDrawerPanel"
          ref="panel"
          :role="docked ? 'region' : 'dialog'"
          :aria-modal="docked ? undefined : true"
          :aria-label="`预览 ${fileName}`"
        >
          <header class="botDocDrawerHeader">
            <div class="drawerTitleGroup">
              <icon-file-description :size="16" class="drawerIcon" aria-hidden="true" />
              <span class="drawerTitle" :title="file.absolutePath || file.path">{{ fileName }}</span>
            </div>
            <div class="drawerActions">
              <actionButton
                variant="secondary"
                size="compact"
                compactTouch
                aria-label="用系统默认应用打开"
                title="用系统默认应用打开"
                :loading="openingExternal"
                @click="openWithSystemApp"
              >
                <icon-external-link :size="13" aria-hidden="true" />
                <span class="externalLabel">系统打开</span>
              </actionButton>
              <actionButton
                v-if="canOpenInWork"
                variant="secondary"
                size="compact"
                compactTouch
                :loading="openingInWork"
                @click="openInWork"
              >
                <icon-layout-dashboard :size="13" aria-hidden="true" />
                <span>在 Work 中编辑</span>
              </actionButton>
              <actionButton v-if="canDock" variant="secondary" size="compact" compactTouch
                :aria-pressed="docked" @click="emit('toggleDock')">
                <icon-layout-columns :size="14" aria-hidden="true" />
                {{ docked ? "展开预览" : "并排阅读" }}
              </actionButton>
              <button
                type="button"
                class="drawerCloseBtn"
                aria-label="关闭文档预览"
                @click="emit('close')"
              >
                <icon-x :size="16" aria-hidden="true" />
              </button>
            </div>
          </header>

          <div ref="body" class="botDocDrawerBody">
            <component
              :is="viewerComponent"
              v-if="viewerComponent && !minimized"
              ref="viewer"
              :initialPage="initialPage"
              @ready="onReady"
              :key="`${docSource.directory}:${docSource.path}`"
              :source="docSource"
              :title="fileName"
              @loaded="onLoaded"
              @pageChange="onPageChange"
              @cellChange="onCellChange"
            />
            <div v-else-if="loadError" class="drawerState" role="alert">
              <span>{{ loadError }}</span>
            </div>
            <div v-else class="drawerState">
              <span>正在加载文档预览器…</span>
            </div>
          </div>
          <docQuestion
            v-if="appendDraft && viewerComponent"
            ref="question"
            :file="file"
            @locate="locate"
            @minimize="emit('minimize')"
            :appendDraft="appendDraft"
            @applied="emit('applied', $event)"
          />
        </aside>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import type { DocReference } from "./docQuestion";
import { IconExternalLink, IconFileDescription, IconLayoutColumns, IconLayoutDashboard, IconX } from "@tabler/icons-vue";
import type { ExcelCellDetail } from "@coda/doc-editors";
import router from "@/router";
import docQuestion from "./docQuestion.vue";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { workbenchAvailable } from "@/lib/appMode";
import { openDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import { loadDocViewer } from "@/lib/docHost";
import { generalSettings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";

const props = defineProps<{
  file: ResolvedDialogFile;
  minimized: boolean;
  canDock: boolean;
  docked: boolean;
  appendDraft?: (prompt: string) => Promise<boolean>;
}>();

const emit = defineEmits<{
  close: [];
  toggleDock: [];
  applied: [propose: boolean];
  minimize: [];
  navigate: [file: ResolvedDialogFile];
}>();

const panel = ref<HTMLElement>();
const body = ref<HTMLElement>();
const question = ref<InstanceType<typeof docQuestion>>();

watch(body, (viewer, _, onCleanup) => {
  if (!viewer) return;
  const captureSelection = () => question.value?.captureSelection(viewer);
  document.addEventListener("selectionchange", captureSelection);
  onCleanup(() => document.removeEventListener("selectionchange", captureSelection));
});

type ViewerComponent = Awaited<ReturnType<typeof loadDocViewer>>["docViewer"];
const viewer = ref<InstanceType<ViewerComponent>>();
const initialPage = ref(1);
const totalPages = ref(0);
let ready = false;
let pending: DocReference | undefined;
let jumpSeq = 0;

watch([() => props.file.absolutePath, () => props.minimized], () => {
  jumpSeq++;
  ready = false;
  totalPages.value = 0;
  if (props.minimized || pending?.file.absolutePath !== props.file.absolutePath) pending = undefined;
  initialPage.value = pending?.page ?? 1;
  question.value?.resetLocation();
}, { flush: "sync" });

function onLoaded(count: number) {
  totalPages.value = count;
  ready = true;
  question.value?.setPage(Math.min(count, initialPage.value));
  if (pending?.page && pending.page > count) toast.warning("原文页数已变化，请重新核对引用");
  pending = undefined;
}

function onReady() {
  ready = true;
  if (pending) void locate(pending);
}

async function locate(source: DocReference) {
  const seq = ++jumpSeq;
  if (props.file.absolutePath !== source.file.absolutePath) {
    pending = source;
    emit("navigate", source.file);
    return;
  }
  if (!ready) {
    pending = source;
    initialPage.value = source.page ?? 1;
    return;
  }
  pending = undefined;
  const target = viewer.value;
  if (!target) return;
  try {
    if (source.page && source.page <= totalPages.value) {
      target.scrollToPage(source.page);
      return;
    }
    if (source.cell && await target.locateCell(source.cell)) return;
    if (source.blocks && source.blockIndex !== undefined &&
        await target.locateBlock(source.blocks[0]!, source.blockIndex)) return;
    if (!source.cell && !source.blocks && !source.page) return;
  } catch {
    // 跳转失败不丢弃引用，允许对照原摘录。
  }
  if (seq === jumpSeq) toast.warning("未找到原引用位置，文件可能已变化，请核对摘录");
}

function onPageChange(page: number) {
  question.value?.setPage(page);
}

function onCellChange(cell: ExcelCellDetail | null, name: string) {
  question.value?.setCell(cell, name);
}

const workspaceStore = useWorkspaceStore();
const viewerComponent = shallowRef<ViewerComponent>();
const loadError = ref("");
const openingExternal = ref(false);
const openingInWork = ref(false);

const fileName = computed(() => {
  const path = props.file?.path || "";
  return path.split(/[\\/]/).filter(Boolean).at(-1) || "文档预览";
});

const docSource = computed(() => ({
  kind: "workspaceFile" as const, directory: props.file.directory, path: props.file.path,
}));

const canOpenInWork = computed(() =>
  Boolean(props.file?.directory && workbenchAvailable.value && generalSettings.value.workCanvasVisible),
);

async function ensureViewerLoaded() {
  if (viewerComponent.value !== undefined) return;
  loadError.value = "";
  try {
    const mod = await loadDocViewer();
    viewerComponent.value = mod.docViewer;
  } catch (error) {
    loadError.value = error instanceof Error ? error.message : "加载文档预览器失败";
  }
}

watch(
  () => props.file,
  next => {
    if (next) void ensureViewerLoaded();
  },
  { immediate: true },
);

async function openWithSystemApp() {
  if (!props.file || openingExternal.value) return;
  openingExternal.value = true;
  try {
    await openDialogFile(props.file);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "无法使用系统应用打开该文档");
  } finally {
    openingExternal.value = false;
  }
}

async function openInWork() {
  if (!props.file || openingInWork.value) return;
  openingInWork.value = true;
  try {
    await workspaceStore.openProject(props.file.directory, props.file.directory);
    emit("close");
    await router.push("/workbench");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "无法在 Work 中打开此工作区");
  } finally {
    openingInWork.value = false;
  }
}

function onKeydown(event: KeyboardEvent) {
  if (props.minimized || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
  if (typeof document !== "undefined" && document.querySelector(".pptSlideshowOverlay")) return;
  if (props.docked && !panel.value?.contains(event.target as Node)) return;
  if (event.key === "Escape" && props.file) {
    event.preventDefault();
    emit("close");
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));
</script>

<style scoped lang="scss">
.botDocDrawerBackdrop {
  position: fixed;
  inset: 0;
  z-index: var(--uiZNotification);
  display: flex;
  justify-content: flex-end;
  background: var(--uiScrim);
}

.botDocDrawerBackdrop.docked {
  position: absolute;
  z-index: var(--uiZFloatingPanel);
  margin-inline-start: auto;
  width: var(--docWidth);
  background: var(--uiBgSurface);

  .botDocDrawerPanel {
    width: 100%;
    box-shadow: none;
    border-inline-start: 1px solid var(--uiBorderSubtle);
  }
}

.botDocDrawerPanel {
  width: min(1080px, 96vw);
  height: 100%;
  display: flex;
  flex-direction: column;
  background: var(--uiBgSurface);
  box-shadow: var(--uiShadowModal);
}

.botDocDrawerHeader {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: calc(var(--uiSpace10) + var(--windowInsetTop, 0px)) var(--uiSpace16) var(--uiSpace10);
  background: var(--uiBgElevated);

  .drawerTitleGroup {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    .drawerIcon {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
    }

    .drawerTitle {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontBodySm);
      font-weight: 600;
      color: var(--uiTextPrimary);
    }
  }

  .drawerActions {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .drawerCloseBtn {
    width: 28px;
    height: 28px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover, &:focus-visible {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }
  }
}

.botDocDrawerBody {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;

  // 抽屉标题已显示文件名，把工具栏空间留给搜索和翻页。
  :deep(.docToolbar) {
    overflow-x: auto;
    .docTitle { display: none; }
    .toolbarGroup { min-width: max-content; }
  }

  :deep(.wordSheet) {
    -webkit-user-select: text;
    user-select: text;
  }

  .drawerState {
    margin: auto;
    font-size: var(--uiFontBodySm);
    color: var(--uiTextSecondary);
  }
}

@media (max-width: 640px) {
  .botDocDrawerPanel { width: 100vw; }
  .botDocDrawerHeader {
    flex-wrap: wrap;
    gap: var(--uiSpace4);
    .drawerActions { margin-inline-start: auto; gap: var(--uiSpace4); }
    .externalLabel { display: none; }
  }
}

.botDocDrawerFade-enter-active,
.botDocDrawerFade-leave-active {
  transition: opacity var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);
}

.botDocDrawerFade-enter-from,
.botDocDrawerFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .botDocDrawerFade-enter-active, .botDocDrawerFade-leave-active { transition: none; }
}
</style>

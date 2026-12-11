<template>
  <teleport to="body">
    <transition name="botDocDrawerFade">
      <div
        v-if="file"
        class="botDocDrawerBackdrop"
        role="presentation"
        @mousedown.self="emit('close')"
      >
        <aside
          class="botDocDrawerPanel"
          role="dialog"
          aria-modal="true"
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
                :loading="openingExternal"
                @click="openWithSystemApp"
              >
                <icon-external-link :size="13" aria-hidden="true" />
                <span>用系统默认应用打开</span>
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

          <div class="botDocDrawerBody">
            <component
              :is="viewerComponent"
              v-if="viewerComponent && docSource"
              :key="`${docSource.directory}:${docSource.path}`"
              :source="docSource"
              :title="fileName"
            />
            <div v-else-if="loadError" class="drawerState" role="alert">
              <span>{{ loadError }}</span>
            </div>
            <div v-else class="drawerState">
              <span>正在加载文档预览器…</span>
            </div>
          </div>
        </aside>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Component } from "vue";
import { IconExternalLink, IconFileDescription, IconLayoutDashboard, IconX } from "@tabler/icons-vue";
import router from "@/router";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { workbenchAvailable } from "@/lib/appMode";
import { openDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import { loadDocViewer } from "@/lib/docHost";
import { generalSettings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";

const props = defineProps<{
  file?: ResolvedDialogFile;
}>();

const emit = defineEmits<{
  close: [];
}>();

const workspaceStore = useWorkspaceStore();
const viewerComponent = shallowRef<Component>();
const loadError = ref("");
const openingExternal = ref(false);
const openingInWork = ref(false);

const fileName = computed(() => {
  const path = props.file?.path || "";
  return path.split(/[\\/]/).filter(Boolean).at(-1) || "文档预览";
});

const docSource = computed(() =>
  props.file
    ? { kind: "workspaceFile" as const, directory: props.file.directory, path: props.file.path }
    : null,
);

const canOpenInWork = computed(() =>
  Boolean(props.file?.directory && workbenchAvailable.value && generalSettings.value.workCanvasVisible),
);

async function ensureViewerLoaded() {
  if (viewerComponent.value !== undefined) return;
  loadError.value = "";
  try {
    const mod = await loadDocViewer();
    viewerComponent.value = mod.docViewer as Component;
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
  if (event.defaultPrevented) return;
  if (typeof document !== "undefined" && document.querySelector(".pptSlideshowOverlay")) return;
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

.botDocDrawerPanel {
  width: min(860px, 92vw);
  height: 100%;
  display: flex;
  flex-direction: column;
  background: var(--uiBgSurface);
  border-left: 1px solid var(--uiBorderSubtle);
  box-shadow: var(--uiShadowModal);
}

.botDocDrawerHeader {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: var(--uiSpace10) var(--uiSpace16);
  border-bottom: 1px solid var(--uiBorderSubtle);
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
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover {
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

  .drawerState {
    margin: auto;
    font-size: var(--uiFontBodySm);
    color: var(--uiTextSecondary);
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
</style>

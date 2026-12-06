<template>
  <aside
    class="harnessSidebar"
    :class="{ floating }"
    :style="floating ? undefined : { width: `${width}px`, flexBasis: `${width}px` }"
    aria-label="Harness 侧边栏">
    <div
      v-if="!floating"
      class="resizeHandle"
      role="separator"
      aria-orientation="vertical"
      aria-label="调整侧边栏宽度"
      tabindex="0"
      :aria-valuemin="minWidth"
      :aria-valuemax="maxWidth"
      :aria-valuenow="width"
      @pointerdown="startResize"
      @keydown="resizeByKey" />
    <header class="sidebarHeader">
      <div class="sidebarTabs" role="tablist" aria-label="侧边栏内容">
        <button
          v-if="memoryAvailable"
          type="button"
          role="tab"
          class="sidebarTab"
          :class="{ active: tab === 'memory' }"
          :aria-selected="tab === 'memory'"
          @click="emit('update:tab', 'memory')">
          <icon-brain :size="14" aria-hidden="true" /><span>工程记忆</span>
        </button>
        <button
          v-if="remoteTerminalEnabled"
          type="button"
          role="tab"
          class="sidebarTab"
          :class="{ active: tab === 'remote' }"
          :aria-selected="tab === 'remote'"
          @click="emit('update:tab', 'remote')">
          <icon-server :size="14" aria-hidden="true" /><span>远程终端</span>
        </button>
        <button
          v-if="remoteTerminalEnabled"
          type="button"
          role="tab"
          class="sidebarTab"
          :class="{ active: tab === 'files' }"
          :aria-selected="tab === 'files'"
          @click="emit('update:tab', 'files')">
          <icon-folder :size="14" aria-hidden="true" /><span>远端文件</span>
        </button>
      </div>
      <button v-if="!floating" type="button" class="sidebarClose" aria-label="关闭侧边栏" @click="emit('close')">
        <icon-x :size="16" aria-hidden="true" />
      </button>
    </header>
    <div v-if="tab === 'memory' && memoryAvailable" class="sidebarBody memoryBody">
      <slot name="memory" />
    </div>
    <div v-if="remoteTerminalEnabled" v-show="tab === 'remote'" class="sidebarBody remoteBody">
      <remotePanel />
    </div>
    <div v-if="remoteTerminalEnabled && filesOpened" v-show="tab === 'files'" class="sidebarBody remoteBody">
      <fileBrowser :active="tab === 'files'" />
    </div>
  </aside>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { IconBrain, IconFolder, IconServer, IconX } from "@tabler/icons-vue";
import fileBrowser from "./files/fileBrowser.vue";
import { fileRevealRequest } from "./files/fileReveal";
import remotePanel from "./remotePanel.vue";
import { remoteTerminalEnabled, type SidebarTab } from "./remoteSession";

const props = defineProps<{ tab: SidebarTab; memoryAvailable: boolean; floating?: boolean }>();
const emit = defineEmits<{ "update:tab": [tab: SidebarTab]; close: [] }>();

// 远端文件标签首次打开后保持挂载，切走再回来不丢失目录与选择。
const filesOpened = ref(props.tab === "files");
watch(() => props.tab, tab => { if (tab === "files") filesOpened.value = true; });
// 远程终端里点开目录或「在远端文件中显示」：切到「远端文件」标签，由文件栏取走请求。
watch(fileRevealRequest, request => { if (request) emit("update:tab", "files"); });

const widthKey = "codaHarnessSidebarWidth";
const minWidth = 300;
const maxWidth = 720;
const defaultWidth = 380;

function loadWidth() {
  const saved = Number(localStorage.getItem(widthKey));
  return Number.isFinite(saved) && saved >= minWidth && saved <= maxWidth ? saved : defaultWidth;
}

const width = ref(loadWidth());
let dragStartX = 0;
let dragStartWidth = 0;

function setWidth(value: number) {
  width.value = Math.min(maxWidth, Math.max(minWidth, Math.round(value)));
}

function persistWidth() {
  try { localStorage.setItem(widthKey, String(width.value)); } catch { /* 存储不可用时只在本次生效。 */ }
}

// 侧边栏在右侧：手柄向左拖动变宽。
function onMove(event: PointerEvent) {
  setWidth(dragStartWidth + dragStartX - event.clientX);
}

function stopResize() {
  window.removeEventListener("pointermove", onMove);
  window.removeEventListener("pointerup", stopResize);
  window.removeEventListener("pointercancel", stopResize);
  document.body.style.userSelect = "";
  persistWidth();
}

function startResize(event: PointerEvent) {
  dragStartX = event.clientX;
  dragStartWidth = width.value;
  document.body.style.userSelect = "none";
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);
}

function resizeByKey(event: KeyboardEvent) {
  const step = event.shiftKey ? 48 : 16;
  if (event.key === "ArrowLeft") setWidth(width.value + step);
  else if (event.key === "ArrowRight") setWidth(width.value - step);
  else return;
  event.preventDefault();
  persistWidth();
}

onBeforeUnmount(stopResize);
</script>

<style lang="scss" scoped>
.harnessSidebar {
  position: relative;
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  min-height: 0;
  overflow: hidden;

  &.floating {
    width: 100%;
    height: min(68vh, 560px);
  }

  .resizeHandle {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 1;
    width: 6px;
    cursor: col-resize;
    touch-action: none;

    &:hover { background: var(--uiFillDefault); }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .sidebarHeader {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    height: 32px;
    padding-left: var(--uiSpace8);
  }

  .sidebarTabs {
    display: inline-flex;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
  }

  .sidebarTab {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 24px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontLabel);
    font-weight: 600;
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiBgNode);
      color: var(--uiTextPrimary);
    }
  }

  .sidebarClose {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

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

  .sidebarBody {
    flex: 1;
    min-height: 0;
    padding-left: var(--uiSpace8);
  }

  .memoryBody {
    padding-bottom: var(--uiSpace16);
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .remoteBody {
    display: flex;
    flex-direction: column;
  }
}
</style>

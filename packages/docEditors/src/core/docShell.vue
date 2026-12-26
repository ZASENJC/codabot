<template>
  <div ref="shellRef" class="docShell" :class="{ isNarrow: narrowScreen }" tabindex="0" @keydown="onKeydown">
    <header class="docToolbar">
      <div class="toolbarGroup toolbarLeading">
        <button
          v-if="$slots.leftSidebar"
          type="button"
          class="toolBtn"
          :aria-pressed="leftOpen"
          title="切换左侧栏"
          @click="leftOpen = !leftOpen"
        >
          <icon-layout-sidebar-left-collapse v-if="leftOpen" :size="16" />
          <icon-layout-sidebar-left-expand v-else :size="16" />
        </button>
        <span class="docTitle" :title="title">{{ title }}</span>
        <span v-if="dirty" class="dirtyDot" title="存在未保存改动" />
        <span v-if="readOnly" class="readonlyBadge">只读</span>
      </div>

      <div class="toolbarGroup toolbarCenter">
        <slot name="toolbarCenter" />
      </div>

      <div class="toolbarGroup toolbarTrailing">
        <button
          v-if="showUndoRedo"
          type="button"
          class="toolBtn"
          :disabled="!canUndo || readOnly"
          :title="`撤销 (${undoShortcut})`"
          @click="$emit('undo')"
        >
          <icon-arrow-back-up :size="16" />
        </button>
        <button
          v-if="showUndoRedo"
          type="button"
          class="toolBtn"
          :disabled="!canRedo || readOnly"
          :title="`重做 (${redoShortcut})`"
          @click="$emit('redo')"
        >
          <icon-arrow-forward-up :size="16" />
        </button>
        <button
          v-if="showZoom"
          type="button"
          class="toolBtn"
          title="缩小 (-)"
          @click="$emit('zoomOut')"
        >
          <icon-zoom-out :size="16" />
        </button>
        <span v-if="showZoom" class="zoomLabel">{{ Math.round(zoom * 100) }}%</span>
        <button
          v-if="showZoom"
          type="button"
          class="toolBtn"
          title="放大 (+)"
          @click="$emit('zoomIn')"
        >
          <icon-zoom-in :size="16" />
        </button>
        <button
          v-if="showSave && !readOnly"
          type="button"
          class="toolBtn primaryBtn"
          :disabled="saving || !dirty"
          :title="`保存 (${saveShortcut})`"
          @click="$emit('save')"
        >
          <icon-device-floppy :size="15" />
          <span>{{ saving ? "保存中…" : "保存" }}</span>
        </button>
        <button
          v-if="showOpenExternal"
          type="button"
          class="toolBtn"
          title="用系统默认应用打开"
          @click="$emit('openExternal')"
        >
          <icon-external-link :size="16" />
        </button>
        <button
          v-if="$slots.rightSidebar"
          type="button"
          class="toolBtn"
          :aria-pressed="rightOpen"
          title="切换右侧栏"
          @click="rightOpen = !rightOpen"
        >
          <icon-layout-sidebar-right-collapse v-if="rightOpen" :size="16" />
          <icon-layout-sidebar-right-expand v-else :size="16" />
        </button>
      </div>
    </header>

    <div class="docBody">
      <aside v-if="$slots.leftSidebar && leftOpen" class="docSidebar leftSidebar">
        <slot name="leftSidebar" />
      </aside>
      <main class="docStage">
        <slot />
      </main>
      <aside v-if="$slots.rightSidebar && rightOpen" class="docSidebar rightSidebar">
        <slot name="rightSidebar" />
      </aside>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconDeviceFloppy,
  IconExternalLink,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLayoutSidebarRightCollapse,
  IconLayoutSidebarRightExpand,
  IconZoomIn,
  IconZoomOut,
} from "@tabler/icons-vue";
import { hasDocHost, useDocHost } from "../host";
import { createImeGuard } from "./imeGuard";

const props = withDefaults(
  defineProps<{
    title?: string;
    dirty?: boolean;
    saving?: boolean;
    readOnly?: boolean;
    canUndo?: boolean;
    canRedo?: boolean;
    showUndoRedo?: boolean;
    showSave?: boolean;
    showZoom?: boolean;
    showOpenExternal?: boolean;
    zoom?: number;
    defaultLeftOpen?: boolean;
    defaultRightOpen?: boolean;
  }>(),
  {
    title: "文档",
    dirty: false,
    saving: false,
    readOnly: false,
    canUndo: false,
    canRedo: false,
    showUndoRedo: true,
    showSave: true,
    showZoom: false,
    showOpenExternal: true,
    zoom: 1,
    defaultLeftOpen: false,
    defaultRightOpen: false,
  },
);

const emit = defineEmits<{
  save: [];
  undo: [];
  redo: [];
  search: [];
  zoomIn: [];
  zoomOut: [];
  openExternal: [];
}>();

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const undoShortcut = isLinux ? "Ctrl+Z" : "Ctrl/Cmd+Z";
const redoShortcut = isLinux ? "Ctrl+Shift+Z" : "Ctrl/Cmd+Shift+Z";
const saveShortcut = isLinux ? "Ctrl+S" : "Ctrl/Cmd+S";
const narrowScreen = computed(() => (hasDocHost() ? useDocHost().viewport.narrowScreen.value : false));
const leftOpen = ref(props.defaultLeftOpen && !narrowScreen.value);
const rightOpen = ref(props.defaultRightOpen && !narrowScreen.value);
const shellRef = ref<HTMLElement | null>(null);
const imeGuard = createImeGuard();
let detachIme: (() => void) | undefined;

watch(narrowScreen, isNarrow => {
  if (isNarrow) {
    leftOpen.value = false;
    rightOpen.value = false;
  }
});

function isNativeFormControl(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

function onKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  const mod = event.metaKey || event.ctrlKey;
  if (!mod) return;
  const key = event.key.toLowerCase();
  if (key === "s") {
    event.preventDefault();
    if (!props.readOnly && props.dirty && !props.saving) emit("save");
  } else if (key === "z") {
    // 工具栏或对话框内的原生输入框保留浏览器撤销/重做，不影响 Word/Excel 的 contentEditable 正文
    if (isNativeFormControl(event.target)) return;
    event.preventDefault();
    if (event.shiftKey) {
      if (!props.readOnly && props.canRedo) emit("redo");
    } else if (!props.readOnly && props.canUndo) {
      emit("undo");
    }
  } else if (key === "f") {
    event.preventDefault();
    emit("search");
  } else if (key === "=" || key === "+") {
    if (props.showZoom) {
      event.preventDefault();
      emit("zoomIn");
    }
  } else if (key === "-") {
    if (props.showZoom) {
      event.preventDefault();
      emit("zoomOut");
    }
  }
}

onMounted(() => {
  if (shellRef.value) detachIme = imeGuard.attach(shellRef.value);
});

onBeforeUnmount(() => {
  detachIme?.();
});
</script>

<style scoped lang="scss">
.docShell {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);
  outline: none;

  .docToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 40px;
    padding: 4px 12px;
    background: var(--uiBgSurface);
    border-bottom: 1px solid var(--uiBorderSubtle);
    flex-shrink: 0;

    .toolbarGroup {
      display: flex;
      align-items: center;
      gap: 6px;
      min-width: 0;

      &.toolbarLeading {
        flex: 0 1 auto;
        max-width: 220px;
      }

      &.toolbarCenter {
        flex: 1 1 auto;
        justify-content: center;
      }

      &.toolbarTrailing {
        flex-shrink: 0;
      }
    }

    .docTitle {
      font-size: 13px;
      font-weight: 500;
      color: var(--uiTextPrimary);
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
      max-width: 180px;
    }

    .dirtyDot {
      width: 6px;
      height: 6px;
      border-radius: 50%;
      background: var(--uiBrand);
      flex-shrink: 0;
    }

    .readonlyBadge {
      font-size: 11px;
      padding: 1px 6px;
      border-radius: 999px;
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      flex-shrink: 0;
    }

    .zoomLabel {
      font-size: 12px;
      color: var(--uiTextSecondary);
      min-width: 40px;
      text-align: center;
      font-variant-numeric: tabular-nums;
    }

    .toolBtn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: 4px;
      height: 28px;
      min-width: 28px;
      padding: 0 7px;
      border: 1px solid transparent;
      border-radius: 6px;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      &.primaryBtn {
        background: var(--uiInkFill);
        color: var(--uiTextOnInk);
        padding: 0 10px;

        &:hover:not(:disabled) {
          background: var(--uiInkFillPressed);
        }
      }
    }
  }

  .docBody {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;

    .docSidebar {
      width: 240px;
      flex-shrink: 0;
      background: var(--uiBgSurface);
      overflow-y: auto;
      padding: 10px;

      &.leftSidebar {
        border-right: 1px solid var(--uiBorderSubtle);
      }

      &.rightSidebar {
        border-left: 1px solid var(--uiBorderSubtle);
      }
    }

    .docStage {
      flex: 1;
      min-width: 0;
      min-height: 0;
      overflow: auto;
    }
  }

  &.isNarrow {
    .docToolbar .docTitle {
      max-width: 140px;
    }

    .docBody .docSidebar {
      width: 100%;
      position: absolute;
      inset: 40px 0 0;
      z-index: 20;
    }
  }
}
</style>

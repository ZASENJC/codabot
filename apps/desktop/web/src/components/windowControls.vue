<template>
  <teleport :to="modalDialogHost || defaultHost" :disabled="!modalDialogHost && !defaultHost">
    <div v-if="!maximized" class="windowTopResize electrobun-webkit-app-region-no-drag" aria-hidden="true">
      <span class="resizeCorner left" @pointerdown="startResize('topLeft', $event)" />
      <span class="resizeEdge" @pointerdown="startResize('top', $event)" />
      <span class="resizeCorner right" @pointerdown="startResize('topRight', $event)" />
    </div>
    <div class="windowControls electrobun-webkit-app-region-no-drag" :class="{ inactive: !focused }" role="group" aria-label="窗口控制">
      <button type="button" class="controlButton" aria-label="最小化" title="最小化" @click="sendAction('minimize')">
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
          <rect x="1" y="4.5" width="8" height="1" fill="currentColor" />
        </svg>
      </button>
      <button
        type="button"
        class="controlButton"
        :aria-label="maximized ? '向下还原' : '最大化'"
        :title="maximized ? '向下还原' : '最大化'"
        @click="sendAction('toggleMaximize')">
        <svg v-if="maximized" width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
          <path d="M2.5 2.5V1.5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" stroke="currentColor" />
          <rect x="0.5" y="2.5" width="7" height="7" rx="1" stroke="currentColor" />
        </svg>
        <svg v-else width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
          <rect x="0.5" y="0.5" width="9" height="9" rx="1" stroke="currentColor" />
        </svg>
      </button>
      <button type="button" class="controlButton closeButton" aria-label="关闭" title="关闭" @click="sendAction('close')">
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
          <path d="M1 1l8 8M9 1L1 9" stroke="currentColor" />
        </svg>
      </button>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef, watchEffect } from "vue";
import { useZIndex } from "element-plus";

const maximized = ref(false);
const focused = ref(typeof document !== "undefined" ? document.hasFocus() : true);
const defaultHost = shallowRef<HTMLElement | null>(null);
// 原生 <dialog>.showModal() 进入浏览器顶层并使其外部节点 inert；动态挂入顶层模态 dialog 内保持窗口按钮可点。
const modalDialogHost = shallowRef<HTMLDialogElement | null>(null);
const modalStack: HTMLDialogElement[] = [];
const { currentZIndex } = useZIndex();
let dialogObserver: MutationObserver | undefined;

function sendToHost(payload: Record<string, unknown>) {
  const bridge = (window as Window & { __electrobunSendToHost?: (message: unknown) => void }).__electrobunSendToHost;
  bridge?.(payload);
}

function sendAction(action: "minimize" | "toggleMaximize" | "close" | "sync") {
  sendToHost({ type: "windowControl", action });
}

function startResize(edge: "top" | "topLeft" | "topRight", event: PointerEvent) {
  if (event.button !== 0 || !event.isPrimary) return;
  event.preventDefault();
  sendToHost({ type: "windowControl", action: "resize", edge });
}

function isModalDialogOpen(dialog: HTMLDialogElement) {
  if (!dialog.isConnected || !dialog.hasAttribute("open")) return false;
  try { return dialog.matches(":modal"); }
  catch { return false; }
}

function removeFromModalStack(dialog: HTMLDialogElement) {
  const index = modalStack.indexOf(dialog);
  if (index >= 0) modalStack.splice(index, 1);
}

function pushModalDialog(dialog: HTMLDialogElement) {
  removeFromModalStack(dialog);
  if (isModalDialogOpen(dialog)) modalStack.push(dialog);
}

function collectDialogs(node: Node, bucket: HTMLDialogElement[]) {
  if (node instanceof HTMLDialogElement) bucket.push(node);
  if (node instanceof Element || node instanceof DocumentFragment) {
    const nested = node.querySelectorAll<HTMLDialogElement>("dialog");
    for (let index = 0; index < nested.length; index++) bucket.push(nested[index]!);
  }
}

function commitModalStack() {
  for (let index = modalStack.length - 1; index >= 0; index--) {
    const existing = modalStack[index];
    if (!existing || !isModalDialogOpen(existing)) {
      modalStack.splice(index, 1);
    }
  }
  const topDialog = modalStack.length > 0 ? modalStack[modalStack.length - 1]! : null;
  if (modalDialogHost.value !== topDialog) modalDialogHost.value = topDialog;
}

function handleDialogMutations(records: MutationRecord[]) {
  for (let recordIndex = 0; recordIndex < records.length; recordIndex++) {
    const record = records[recordIndex]!;
    if (record.type === "attributes" && record.target instanceof HTMLDialogElement) {
      if (record.oldValue === null) pushModalDialog(record.target);
      else if (!record.target.hasAttribute("open")) removeFromModalStack(record.target);
      continue;
    }
    if (record.type === "childList") {
      const removed: HTMLDialogElement[] = [];
      for (let index = 0; index < record.removedNodes.length; index++) {
        collectDialogs(record.removedNodes[index]!, removed);
      }
      for (let index = 0; index < removed.length; index++) removeFromModalStack(removed[index]!);
      const added: HTMLDialogElement[] = [];
      for (let index = 0; index < record.addedNodes.length; index++) {
        collectDialogs(record.addedNodes[index]!, added);
      }
      for (let index = 0; index < added.length; index++) {
        if (isModalDialogOpen(added[index]!)) pushModalDialog(added[index]!);
      }
    }
  }
  commitModalStack();
}

function initModalDialogHost() {
  modalStack.length = 0;
  const initialDialogs = document.querySelectorAll<HTMLDialogElement>("dialog[open]");
  for (let index = 0; index < initialDialogs.length; index++) {
    pushModalDialog(initialDialogs[index]!);
  }
  commitModalStack();
}

function onWindowState(event: Event) {
  const detail = (event as CustomEvent<{ maximized?: unknown }>).detail;
  if (detail && typeof detail.maximized === "boolean") {
    maximized.value = detail.maximized;
  }
}

function onFocus() {
  focused.value = true;
}

function onBlur() {
  focused.value = false;
}

watchEffect(() => {
  document.documentElement.classList.toggle("windowMaximized", maximized.value);
});

watchEffect(() => {
  document.documentElement.style.setProperty("--uiZWindowControls", String(Math.max(2200, currentZIndex.value + 20)));
});

onMounted(() => {
  defaultHost.value = document.getElementById("windowChrome") ?? document.body;
  initModalDialogHost();
  dialogObserver = new MutationObserver(handleDialogMutations);
  dialogObserver.observe(document.body, {
    attributes: true,
    attributeFilter: ["open"],
    attributeOldValue: true,
    childList: true,
    subtree: true,
  });
  window.addEventListener("coda:window-state", onWindowState);
  window.addEventListener("focus", onFocus);
  window.addEventListener("blur", onBlur);
  sendAction("sync");
});

onBeforeUnmount(() => {
  dialogObserver?.disconnect();
  dialogObserver = undefined;
  modalStack.length = 0;
  window.removeEventListener("coda:window-state", onWindowState);
  window.removeEventListener("focus", onFocus);
  window.removeEventListener("blur", onBlur);
  document.documentElement.classList.remove("windowMaximized");
  document.documentElement.style.removeProperty("--uiZWindowControls");
});
</script>

<style scoped lang="scss">
// 未最大化时在窗口最上沿保留 4px 缩放热区（含左上角、顶边与右上角）。
.windowTopResize {
  position: fixed;
  top: 0;
  right: 0;
  left: 0;
  z-index: calc(var(--uiZWindowControls) + 1);
  display: flex;
  height: 4px;

  .resizeCorner {
    width: 12px;
    height: 100%;

    &.left { cursor: nwse-resize; }
    &.right { cursor: nesw-resize; }
  }

  .resizeEdge {
    flex: 1;
    height: 100%;
    cursor: ns-resize;
  }
}

.windowControls {
  position: fixed;
  top: 0;
  right: 0;
  z-index: var(--uiZWindowControls);
  display: flex;
  align-items: stretch;
  height: var(--windowInsetTop);
  color: var(--uiTextSecondary);
  user-select: none;

  &.inactive {
    color: var(--uiTextTertiary);
  }

  .controlButton {
    display: grid;
    place-items: center;
    width: 46px;
    height: 100%;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: inherit;
    cursor: default;
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:active {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }

    &.closeButton {
      &:hover {
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
      }

      &:active {
        background: var(--uiBrandFillPressed);
        color: var(--uiTextOnBrand);
      }
    }
  }
}
</style>

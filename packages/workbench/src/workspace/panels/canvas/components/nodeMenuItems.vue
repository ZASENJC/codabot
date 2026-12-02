<template>
  <li class="nodeMenuItems" role="none">
    <div ref="menuList" class="menuEntries" role="menu" @keydown.stop="handleKeydown" @click.stop @mouseleave="onMenuLeave">
      <template v-for="item in items" :key="item.id">
        <button
          v-if="item.type"
          type="button"
          class="menuButton"
          :class="{ active: activeKey === item.id }"
          role="menuitem"
          :title="item.label"
          @focus="activeKey = item.id"
          @mouseenter="focusItem($event, item.id, item)"
          @pointermove="onItemPointerMove($event, item.id, item)"
          @click="emit('select', item.type)">
          <component :is="nodeByType.get(item.type)?.icon ?? IconBox" class="menuIcon" :size="15" />
          <span class="menuLabel">{{ item.label }}</span>
        </button>
        <el-popover
          v-else
          :visible="openGroupId === item.id"
          trigger="hover"
          role="menu"
          placement="right-start"
          :fallbackPlacements="['left-start', 'right-end', 'left-end']"
          :width="220"
          :offset="8"
          popperClass="nodeChildMenu"
          :showArrow="false"
          :showAfter="0"
          :hideAfter="150"
          :persistent="false"
          :triggerKeys="[]"
          :appendTo="menuHost ?? appendTo"
          :popperStyle="{ padding: '6px', maxWidth: 'calc(100vw - 16px)' }"
          @update:visible="visible => updateVisible(item.id, visible)">
          <template #reference>
            <button
              type="button"
              class="menuButton"
              :class="{ expanded: openGroupId === item.id, active: activeKey === item.id }"
              role="menuitem"
              aria-haspopup="menu"
              :aria-expanded="openGroupId === item.id"
              :title="item.label"
              @focus="activeKey = item.id"
              @mouseenter="focusItem($event, item.id, item)"
              @pointermove="onItemPointerMove($event, item.id, item)"
              @click="openGroup(item.id)">
              <component :is="openGroupId === item.id ? IconFolderOpen : IconFolder" class="menuIcon" :size="15" aria-hidden="true" />
              <span class="menuLabel">{{ item.label }}</span>
              <icon-chevron-right class="nextIcon" :size="14" />
            </button>
          </template>
          <ul class="childMenu" role="none" @mouseenter="clearGroupTimer" @pointermove="clearGroupTimer">
            <nodeMenuItems
              :ref="instance => setChildMenu(item.id, instance)"
              :items="item.children ?? []"
              :nodes="nodes"
              @select="emit('select', $event)"
              @close="closeGroup(item.id)" />
          </ul>
        </el-popover>
      </template>
      <template v-if="uploadDisabled !== undefined">
        <el-divider />
        <button
          type="button"
          class="menuButton"
          :class="{ active: activeKey === uploadItemKey }"
          role="menuitem"
          :disabled="uploadDisabled"
          @focus="activeKey = uploadItemKey"
          @mouseenter="focusItem($event, uploadItemKey)"
          @pointermove="onItemPointerMove($event, uploadItemKey)"
          @click="emit('upload')">
          <icon-upload class="menuIcon" :size="15" />
          <span class="menuLabel">上传</span>
        </button>
      </template>
    </div>
  </li>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, type Component, type ComponentPublicInstance } from "vue";
import { IconBox, IconChevronRight, IconFolder, IconFolderOpen, IconUpload } from "@tabler/icons-vue";
import type { NodeMenuItem } from "@coda/contracts/nodeMenu";

const props = withDefaults(defineProps<{
  items: NodeMenuItem[];
  nodes: { type: string; label: string; icon: Component }[];
  appendTo?: HTMLElement;
  uploadDisabled?: boolean;
}>(), { uploadDisabled: undefined });
const emit = defineEmits<{ select: [type: string]; upload: []; close: [] }>();
const uploadItemKey = "__upload__";
const menuList = ref<HTMLElement>();
const menuHost = shallowRef<HTMLElement>();
const openGroupId = ref<string>();
const activeKey = ref<string>();
const childMenus = new Map<string, { focusFirst: (keyboard?: boolean) => void; hasKeyboardFocus: () => boolean; closeSubmenu: () => void }>();
let keyboardNavigation = false;
let groupTimer: ReturnType<typeof setTimeout> | undefined;
let lastPointer: { x: number; y: number } | undefined;
const nodeByType = computed(() => new Map(props.nodes.map(node => [node.type, node])));

onMounted(() => {
  // ACT: 挂到直接父浮层，避开列表滚动裁剪，也让三级菜单保持父层的悬浮状态。
  menuHost.value = menuList.value?.closest<HTMLElement>(".el-popper") ?? props.appendTo;
});

onBeforeUnmount(clearGroupTimer);

function clearGroupTimer() {
  if (groupTimer !== undefined) {
    clearTimeout(groupTimer);
    groupTimer = undefined;
  }
}

function closeSubmenu() {
  clearGroupTimer();
  openGroupId.value = undefined;
  if (!menuList.value?.contains(document.activeElement)) activeKey.value = undefined;
  childMenus.forEach(child => child.closeSubmenu());
}

function menuButtons() {
  return Array.from(menuList.value?.querySelectorAll<HTMLButtonElement>(":scope > button:not(:disabled)") ?? []);
}

function focusButton(button?: HTMLButtonElement) {
  button?.focus({ preventScroll: true });
  button?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function focusFirst(keyboard = false) {
  keyboardNavigation = keyboard;
  focusButton(menuButtons()[0]);
}

function setChildMenu(id: string, instance: Element | ComponentPublicInstance | null) {
  if (instance) childMenus.set(id, instance as unknown as { focusFirst: (keyboard?: boolean) => void; hasKeyboardFocus: () => boolean; closeSubmenu: () => void });
  else childMenus.delete(id);
}

function updateVisible(id: string, visible: boolean) {
  if (visible) {
    openGroupId.value = id;
    activeKey.value = id;
  } else if (openGroupId.value === id && !childMenus.get(id)?.hasKeyboardFocus()) {
    openGroupId.value = undefined;
    if (activeKey.value === id && !menuList.value?.contains(document.activeElement)) activeKey.value = undefined;
  }
}

function hasKeyboardFocus(): boolean {
  if (menuList.value?.contains(document.activeElement)) return keyboardNavigation;
  return [...childMenus.values()].some(child => child.hasKeyboardFocus());
}

async function focusItem(event: MouseEvent, key: string, item?: NodeMenuItem) {
  const button = event.currentTarget as HTMLButtonElement;
  keyboardNavigation = false;
  activeKey.value = key;
  clearGroupTimer();
  const nextGroupId = item && !item.type ? item.id : undefined;
  if (!openGroupId.value || openGroupId.value === nextGroupId) {
    openGroupId.value = nextGroupId;
  } else {
    groupTimer = setTimeout(() => {
      groupTimer = undefined;
      openGroupId.value = nextGroupId;
    }, 80);
  }
  await nextTick();
  focusButton(button);
}

function onItemPointerMove(event: PointerEvent, key: string, item?: NodeMenuItem) {
  if (lastPointer && lastPointer.x === event.clientX && lastPointer.y === event.clientY) return;
  lastPointer = { x: event.clientX, y: event.clientY };
  if (activeKey.value !== key) void focusItem(event, key, item);
}

function onMenuLeave() {
  if (!openGroupId.value && !menuList.value?.contains(document.activeElement)) activeKey.value = undefined;
}

async function openGroup(id: string, keyboard = false) {
  clearGroupTimer();
  activeKey.value = id;
  openGroupId.value = id;
  await nextTick();
  childMenus.get(id)?.focusFirst(keyboard);
}

async function closeGroup(id: string) {
  clearGroupTimer();
  keyboardNavigation = true;
  openGroupId.value = undefined;
  // ACT: 等子浮层释放焦点后再返回父项，避免 Element Plus 恢复旧焦点。
  await nextTick();
  focusButton(menuButtons()[props.items.findIndex(item => item.id === id)]);
}

function handleKeydown(event: KeyboardEvent) {
  clearGroupTimer();
  keyboardNavigation = true;
  const buttons = menuButtons();
  const index = buttons.indexOf(event.target as HTMLButtonElement);
  const item = props.items[index];
  if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
    event.preventDefault();
    openGroupId.value = undefined;
    const nextIndex = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
      : event.key === "ArrowDown" ? (index + 1) % buttons.length : (index + buttons.length - 1) % buttons.length;
    focusButton(buttons[nextIndex]);
    return;
  }
  if (event.key === "ArrowRight" && item && !item.type) {
    event.preventDefault();
    void openGroup(item.id, true);
    return;
  }
  if (event.key === "ArrowLeft" || event.key === "Escape") {
    event.preventDefault();
    if (openGroupId.value) closeGroup(openGroupId.value);
    else emit("close");
    return;
  }
  if (event.key === "Tab") emit("close");
}

defineExpose({ focusFirst, hasKeyboardFocus, closeSubmenu });
</script>

<style lang="scss" scoped>
.nodeMenuItems {
  list-style: none;
  min-width: 180px;

  .menuEntries {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: min(480px, calc(100dvh - 100px));
    overflow-y: auto;
    overscroll-behavior: contain;

    :deep(.el-divider--horizontal) {
      width: auto;
      margin: var(--uiSpace4) var(--uiMenuItemPaddingX);
      border-top-color: var(--uiBorderSubtle);
    }

    .menuButton {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-width: 180px;
      max-width: 300px;
      min-height: 34px;
      margin: 0;
      border: 0;
      border-radius: var(--uiRadiusMd);
      padding: 6px var(--uiMenuItemPaddingX);
      background: transparent;
      box-shadow: none;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: left;
      cursor: pointer;

      &:focus-visible {
        outline: none;
      }

      // D53 单激活互斥：唯一 activeKey 驱动中性底板高亮，不并存 hover 与 expanded 双高亮。
      &.active:not(:disabled) {
        outline: none;
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        background: transparent;
        color: var(--uiTextDisabled);
        cursor: not-allowed;
      }

      .menuIcon,
      .nextIcon {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      .menuLabel {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }
}

.childMenu {
  margin: 0;
  padding: 0;
  list-style: none;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
}

:global(.nodeChildMenu.el-fade-in-linear-enter-active),
:global(.nodeChildMenu.el-fade-in-linear-leave-active) {
  transition: opacity var(--uiDurationFast) var(--uiEaseOutExpo);
}

:global(.nodeChildMenu.el-fade-in-linear-leave-active) {
  pointer-events: none;
}

:global(.nodeChildMenu::before) {
  content: "";
  position: absolute;
  top: 0;
  bottom: 0;
  width: 8px;
}

:global(.nodeChildMenu[data-popper-placement^="right"]::before) {
  right: 100%;
}

:global(.nodeChildMenu[data-popper-placement^="left"]::before) {
  left: 100%;
}
</style>

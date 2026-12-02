<template>
  <selectionHandle
    v-if="!singleGroupSelected"
    ref="selectionHandleRef"
    @start="startSelectionConnection"
    @release="(event, nodes) => openMenu(event, true, [], undefined, nodes)" />
  <selectionHandle
    v-for="group in groups"
    :key="group.id"
    ref="groupHandleRefs"
    :nodes="[group]"
    @start="startSelectionConnection"
    @release="(event, nodes) => openMenu(event, true, [], undefined, nodes)" />
  <el-dropdown
    ref="menu"
    trigger="contextmenu"
    virtualTriggering
    :virtualRef="menuAnchor"
    placement="bottom-start"
    popperClass="nodeMenuPopper"
    :showArrow="false"
    :showTimeout="0"
    :hideTimeout="0"
    :hideOnClick="false"
    @command="handleCommand"
    @visibleChange="onMenuVisibleChange">
    <template #dropdown>
      <el-dropdown-menu
        ref="menuList"
        class="nodeMenu"
        @focus.self="menuLevel === 'nodes' && nodeMenuItemsRef?.focusFirst()"
        :aria-label="menuLevel === 'selection' ? '选区操作' : menuLevel === 'arrange' ? '整理选中节点' : menuLevel === 'actions' ? '操作菜单' : '添加节点'">
        <template v-if="menuLevel === 'selection'">
          <el-dropdown-item command="duplicateSelection" :icon="IconCopyPlus" :disabled="selectionBusy || deleting || !selectedNodes.length">
            创建副本
          </el-dropdown-item>
          <el-dropdown-item command="arrange" :icon="IconLayoutGrid" :disabled="!canArrangeSelection">
            <span>整理选中节点</span>
            <icon-chevron-right class="nextIcon" :size="14" />
          </el-dropdown-item>
          <el-dropdown-item
            command="deleteSelection"
            :icon="IconTrash"
            :disabled="selectionBusy || deleting || !selectedNodes.some((node) => node.deletable !== false)">
            {{ deleting ? "删除中…" : `删除选中节点（${selectedNodes.length}）` }}
          </el-dropdown-item>
        </template>
        <template v-else-if="menuLevel === 'arrange'">
          <el-dropdown-item command="selection" :icon="IconChevronLeft">返回选区操作</el-dropdown-item>
          <el-divider />
          <el-dropdown-item command="horizontal" :icon="IconLayoutColumns" :disabled="!canArrangeSelection">水平排列</el-dropdown-item>
          <el-dropdown-item command="vertical" :icon="IconLayoutRows" :disabled="!canArrangeSelection">垂直排列</el-dropdown-item>
          <el-dropdown-item command="grid" :icon="IconLayoutGrid" :disabled="!canArrangeSelection">宫格排列</el-dropdown-item>
        </template>
        <template v-else-if="menuLevel === 'actions'">
          <el-dropdown-item command="upload" :icon="IconUpload" :disabled="!uploadFiles" @mouseenter="scheduleCloseNodesMenu" @pointermove="scheduleCloseNodesMenu">上传</el-dropdown-item>
          <el-dropdown-item
            command="nodes"
            :icon="IconPlus"
            :class="{ expanded: nodesMenuVisible }"
            aria-haspopup="menu"
            :aria-expanded="nodesMenuVisible"
            @mouseenter="openNodesMenu"
            @pointermove="openNodesMenu"
            @keydown.right.stop.prevent="openNodesMenu($event, true)">
            <span ref="nodesTriggerSpan">添加节点</span>
            <icon-chevron-right class="nextIcon" :size="14" />
          </el-dropdown-item>
          <el-divider @mouseenter="scheduleCloseNodesMenu" />
          <el-dropdown-item command="undo" :icon="IconArrowBackUp" :disabled="!canUndo" @mouseenter="scheduleCloseNodesMenu" @pointermove="scheduleCloseNodesMenu">撤销</el-dropdown-item>
          <el-dropdown-item command="redo" :icon="IconArrowForwardUp" :disabled="!canRedo" @mouseenter="scheduleCloseNodesMenu" @pointermove="scheduleCloseNodesMenu">重做</el-dropdown-item>
          <el-divider @mouseenter="scheduleCloseNodesMenu" />
          <el-dropdown-item command="paste" :icon="IconClipboard" :disabled="!pasteNode || pasting" @mouseenter="scheduleCloseNodesMenu" @pointermove="scheduleCloseNodesMenu">
            {{ pasting ? "粘贴中…" : "粘贴" }}
          </el-dropdown-item>
          <el-popover
            :visible="nodesMenuVisible"
            virtualTriggering
            :virtualRef="nodesItemElement"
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
            :appendTo="menuContainer"
            :popperStyle="{ padding: '6px', maxWidth: 'calc(100vw - 16px)' }"
            @afterLeave="onNodesMenuAfterLeave">
            <ul class="childMenu" role="none" @mouseenter="clearCloseNodesTimer" @pointermove="clearCloseNodesTimer">
              <li v-if="!menuItems.length" class="emptyNodeItem" role="menuitem" aria-disabled="true">
                {{ pendingHandle || pendingGroup.length ? "没有可连接的节点" : "没有可显示的节点" }}
              </li>
              <nodeMenuItems
                v-else
                ref="nodeMenuItemsRef"
                :items="menuItems"
                :nodes="filteredNodes"
                :appendTo="menuContainer"
                @select="handleCommand"
                @close="closeNodesMenu(true)" />
            </ul>
          </el-popover>
        </template>
        <template v-else>
          <el-dropdown-item disabled>添加节点</el-dropdown-item>
          <el-dropdown-item v-if="!menuItems.length" disabled>{{ pendingHandle || pendingGroup.length ? "没有可连接的节点" : "没有可显示的节点" }}</el-dropdown-item>
          <nodeMenuItems
            ref="nodeMenuItemsRef"
            :items="menuItems"
            :nodes="filteredNodes"
            :appendTo="menuContainer"
            :uploadDisabled="!uploadFiles"
            @select="handleCommand"
            @upload="handleCommand('upload')"
            @close="menu?.handleClose()" />
        </template>
      </el-dropdown-menu>
    </template>
  </el-dropdown>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, type Component } from "vue";
import { useVueFlow, type ConnectingHandle, type GraphNode, type HandleType } from "@vue-flow/core";
import { isTypeCompatible, newCard, useNodeEvent, validateConnection, type NodeHandle } from "@coda/nodes-scaffold/runtime";
import { ElMessage } from "element-plus";
import type { DropdownInstance } from "element-plus";
import selectionHandle from "./selectionHandle.vue";
import nodeMenuItems from "./nodeMenuItems.vue";
import { filterNodeMenu, resolveNodeMenu } from "@coda/contracts/nodeMenu";
import { getSelectionConnections } from "../selectionConnections";
import { getSelectionRoots, getSelectionTree } from "../selectionNodes";
import { arrangeSelection } from "../arrangeSelection";
import {
  IconClipboard,
  IconCopyPlus,
  IconTrash,
  IconBox,
  IconUpload,
  IconPlus,
  IconArrowBackUp,
  IconArrowForwardUp,
  IconChevronLeft,
  IconChevronRight,
  IconLayoutColumns,
  IconLayoutRows,
  IconLayoutGrid,
} from "@tabler/icons-vue";
import { useHost } from "../../../../host";

const { generalSettings } = useHost();

const { remoteNodes = [], pasteNode, uploadFiles, canUndo = false, canRedo = false, selectionBusy = false, batchHistory } = defineProps<{
  remoteNodes?: { type: string; label: string }[];
  pasteNode?: (position: { x: number; y: number }) => Promise<boolean>;
  uploadFiles?: (position: { x: number; y: number }) => void;
  canUndo?: boolean;
  canRedo?: boolean;
  selectionBusy?: boolean;
  batchHistory?: (action: () => Promise<void>) => Promise<void>;
}>();
const emit = defineEmits<{ history: []; undo: []; redo: []; duplicateSelection: [] }>();
type DropdownPopper = DropdownInstance & {
  popperRef?: {
    hide?: () => void;
    popperRef?: {
      popperInstanceRef?: {
        forceUpdate?: () => void;
      };
    };
  };
};
const menu = ref<DropdownInstance>();
const menuList = ref<{ $el: HTMLElement }>();
const menuVisible = ref(false);
const nodesMenuVisible = ref(false);
const nodesTriggerSpan = ref<HTMLElement>();
const nodesItemElement = computed(() => nodesTriggerSpan.value?.closest<HTMLElement>(".el-dropdown-menu__item") ?? undefined);
const nodeMenuItemsRef = ref<InstanceType<typeof nodeMenuItems>>();
const menuContainer = computed(() => menuList.value?.$el.closest<HTMLElement>(".el-dropdown__popper") ?? undefined);
const menuLevel = ref<"actions" | "nodes" | "selection" | "arrange">("actions");
const selectedNodes = shallowRef<GraphNode[]>([]);
const deleting = ref(false);
const pasting = ref(false);
const anchorRect = shallowRef(new DOMRect());
const menuAnchor = { getBoundingClientRect: () => anchorRect.value };
let openRequestId = 0;
let closeNodesTimer: ReturnType<typeof setTimeout> | undefined;
let resetSubmenuTimer: ReturnType<typeof setTimeout> | undefined;
const flow = useVueFlow();
const { addNodes, screenToFlowCoordinate, onPaneContextMenu, onSelectionContextMenu, onPaneClick, onMoveStart } = flow;
let nodePosition = { x: 0, y: 0 };
type DraggedHandle = { node: GraphNode; id: string; type: HandleType; start: ConnectingHandle };
const pendingHandle = shallowRef<DraggedHandle>();
const pendingGroup = shallowRef<GraphNode[]>([]);
const selectionHandleRef = ref<InstanceType<typeof selectionHandle>>();
const groupHandleRefs = ref<InstanceType<typeof selectionHandle>[]>([]);
const groups = computed(() => flow.getNodes.value.filter(node => node.type === "canvasGroup" && !node.hidden));
const singleGroupSelected = computed(() => flow.getSelectedNodes.value.length === 1 && flow.getSelectedNodes.value[0]?.type === "canvasGroup");
const canArrangeSelection = computed(() => {
  const nodes = getSelectionRoots(selectedNodes.value, flow.getNodes.value);
  return !selectionBusy && !deleting.value && nodes.length > 1
    && nodes.every(node => flow.findNode(node.id) === node && node.draggable !== false
      && Number.isFinite(node.dimensions.width) && node.dimensions.width > 0
      && Number.isFinite(node.dimensions.height) && node.dimensions.height > 0);
});
const filteredNodes = computed(() => {
  const nodes = remoteNodes.map(node => ({
    ...node,
    icon: (flow.nodeTypes?.value?.[node.type] as { icon?: Component } | undefined)?.icon ?? IconBox,
  }));
  if (pendingGroup.value.length) {
    if (!flow.nodesConnectable.value || pendingGroup.value.some(node => flow.findNode(node.id) !== node || node.connectable === false)) return [];
    return nodes.filter(node => {
      const targets = (flow.nodeTypes?.value?.[node.type] as { handles?: NodeHandle[] } | undefined)?.handles?.filter(handle => handle.type === "target") ?? [];
      return pendingGroup.value.every(source => (source.data.handles as NodeHandle[] | undefined)?.some(output =>
        output.type === "source" && targets.some(input => isTypeCompatible(output.dataType, input.dataType))));
    });
  }
  const handle = pendingHandle.value;
  if (!handle) return nodes;
  if (flow.findNode(handle.node.id) !== handle.node || !flow.nodesConnectable.value || handle.node.connectable === false) return [];
  const port = (handle.node.data.handles as NodeHandle[] | undefined)?.find((item) => item.id === handle.id && item.type === handle.type);
  if (!port) return [];
  return nodes.filter((node) => {
    const handles = (flow.nodeTypes?.value?.[node.type] as { handles?: NodeHandle[] } | undefined)?.handles;
    return handles?.some((item) => item.type !== port.type && isTypeCompatible(port.dataType, item.dataType));
  });
});

const menuItems = computed(() => filterNodeMenu(
  resolveNodeMenu(generalSettings.value.nodeMenu, remoteNodes),
  new Set(filteredNodes.value.map(node => node.type)),
));

function syncMenuPosition() {
  (menu.value as DropdownPopper | undefined)?.popperRef?.popperRef?.popperInstanceRef?.forceUpdate?.();
}

function clearCloseNodesTimer() {
  if (closeNodesTimer !== undefined) {
    clearTimeout(closeNodesTimer);
    closeNodesTimer = undefined;
  }
}

function clearSubmenuResetTimer() {
  if (resetSubmenuTimer !== undefined) {
    clearTimeout(resetSubmenuTimer);
    resetSubmenuTimer = undefined;
  }
}

function resetSubmenus() {
  clearCloseNodesTimer();
  clearSubmenuResetTimer();
  nodesMenuVisible.value = false;
  nodeMenuItemsRef.value?.closeSubmenu();
}

async function openNodesMenu(event?: Event, keyboard = false) {
  if (!menuVisible.value || menuLevel.value !== "actions") return;
  clearCloseNodesTimer();
  const opened = nodesMenuVisible.value;
  nodesMenuVisible.value = true;
  if (keyboard) {
    await nextTick();
    nodeMenuItemsRef.value?.focusFirst(true);
  } else if (opened && event?.type === "mouseenter") {
    nodeMenuItemsRef.value?.closeSubmenu();
  }
}

function scheduleCloseNodesMenu() {
  clearCloseNodesTimer();
  if (!nodesMenuVisible.value) return;
  closeNodesTimer = setTimeout(() => {
    closeNodesTimer = undefined;
    nodesMenuVisible.value = false;
    nodeMenuItemsRef.value?.closeSubmenu();
  }, 80);
}

async function closeNodesMenu(restoreFocus = false) {
  clearCloseNodesTimer();
  nodesMenuVisible.value = false;
  nodeMenuItemsRef.value?.closeSubmenu();
  if (!restoreFocus) return;
  await nextTick();
  nodesItemElement.value?.focus({ preventScroll: true });
}

function onNodesMenuAfterLeave() {
  if (!menuVisible.value || nodesMenuVisible.value || document.activeElement !== nodesItemElement.value) return;
  const hovered = menuList.value?.$el.querySelector<HTMLElement>(":scope > .el-dropdown-menu__item:hover:not(.is-disabled)");
  (hovered ?? menuList.value?.$el)?.focus({ preventScroll: true });
}

async function onMenuVisibleChange(visible: boolean) {
  menuVisible.value = visible;
  if (!visible) {
    clearCloseNodesTimer();
    clearSubmenuResetTimer();
    resetSubmenuTimer = setTimeout(() => {
      resetSubmenuTimer = undefined;
      if (!menuVisible.value) resetSubmenus();
    }, 150);
    return clearConnection();
  }
  clearSubmenuResetTimer();
  await nextTick();
  syncMenuPosition();
  if (menuLevel.value === "nodes") nodeMenuItemsRef.value?.focusFirst();
}

function clearSelectionHandles() {
  selectionHandleRef.value?.clear();
  groupHandleRefs.value.forEach(handle => handle.clear());
}

function clearConnection() {
  if (pendingHandle.value) {
    pendingHandle.value = undefined;
    flow.endConnection();
  }
  if (pendingGroup.value.length) {
    pendingGroup.value = [];
    clearSelectionHandles();
  }
}

function startSelectionConnection() {
  clearConnection();
  clearSelectionHandles();
  menu.value?.handleClose();
}

onBeforeUnmount(() => {
  openRequestId++;
  resetSubmenus();
  clearConnection();
});
flow.onConnectStart(() => {
  pendingHandle.value = undefined;
  clearConnection();
  menu.value?.handleClose();
});

flow.onConnectEnd((event) => {
  const handle = flow.connectionStartHandle.value;
  if (!handle || flow.connectionStatus.value === "valid" || !event || event.type === "touchcancel") return;
  const node = flow.findNode(handle.nodeId);
  if (!node || handle.id == null) return;
  const point = "changedTouches" in event ? event.changedTouches[0] : event;
  if (!point) return;
  const target = document.elementFromPoint(point.clientX, point.clientY);
  if (!target?.classList.contains("vue-flow__pane") || !flow.vueFlowRef.value?.contains(target)) return;
  void openMenu(event, true, [], { node, id: handle.id, type: handle.type, start: { ...handle } });
});

async function openMenu(event: MouseEvent | TouchEvent, nodesOnly = false, selection: GraphNode[] = [], handle?: DraggedHandle, group: GraphNode[] = []) {
  event.preventDefault();
  event.stopPropagation();
  const point = "changedTouches" in event ? event.changedTouches[0] : event;
  if (!point) return;
  const { clientX, clientY } = point;
  const requestId = ++openRequestId;
  emit("history");
  resetSubmenus();
  (menu.value as DropdownPopper | undefined)?.popperRef?.hide?.();
  menu.value?.handleClose();
  clearConnection();
  await nextTick();
  if (requestId !== openRequestId || !menu.value || (handle && flow.findNode(handle.node.id) !== handle.node)) return;
  pendingHandle.value = handle;
  pendingGroup.value = group;
  selectedNodes.value = [...selection];
  menuLevel.value = selection.length ? "selection" : nodesOnly ? "nodes" : "actions";
  nodePosition = screenToFlowCoordinate({ x: clientX, y: clientY });
  anchorRect.value = new DOMRect(clientX, clientY, 0, 0);
  if (handle) {
    const bounds = flow.vueFlowRef.value!.getBoundingClientRect();
    // ACT: VueFlow 在释放后清空拖线；菜单期间复用其预览，避免创建临时节点或边。
    flow.startConnection(handle.start, { x: clientX - bounds.left, y: clientY - bounds.top });
  }
  await nextTick();
  if (requestId !== openRequestId || !menu.value) return;
  syncMenuPosition();
  menu.value.handleOpen();
}

onPaneContextMenu(openMenu);
onSelectionContextMenu(({ event, nodes }) => openMenu(event, false, nodes));
onPaneClick(() => menu.value?.handleClose());
onMoveStart(() => menu.value?.handleClose());
flow.onNodeContextMenu(() => {
  clearConnection();
  menu.value?.handleClose();
});
defineExpose({ openMenu, deleteSelection, addNode });

async function addNode(type: string, position: { x: number; y: number }) {
  clearConnection();
  emit("history");
  nodePosition = { ...position };
  await handleCommand(type);
}

async function handleCommand(command: unknown) {
  if (command === "nodes") {
    void openNodesMenu(undefined, true);
    return;
  }
  if (command === "actions" || command === "selection" || command === "arrange") {
    if (command === "arrange" && !canArrangeSelection.value) return;
    menuLevel.value = command;
    await nextTick();
    menuList.value?.$el.focus();
    return;
  }
  if (command === "duplicateSelection") {
    if (selectionBusy || deleting.value || !selectedNodes.value.length) return;
    menu.value?.handleClose();
    emit("duplicateSelection");
    return;
  }
  if (command === "upload") {
    menu.value?.handleClose();
    uploadFiles?.({ ...nodePosition });
    return;
  }
  if (command === "undo" || command === "redo") {
    if (command === "undo" ? !canUndo : !canRedo) return;
    menu.value?.handleClose();
    if (command === "undo") emit("undo");
    else emit("redo");
    return;
  }
  if (batchHistory) {
    try {
      await batchHistory(() => runCommand(command));
    } catch (error) {
      // 菜单设了 hideOnClick=false，平时由 runCommand 关闭；未进入命令就失败时在此收起，避免与工作台列表重叠。
      clearConnection();
      menu.value?.handleClose();
      ElMessage.error(error instanceof Error ? error.message : "工作台操作失败");
    }
    return;
  }
  await runCommand(command);
}

async function runCommand(command: unknown) {
  if (command === "horizontal" || command === "vertical" || command === "grid") {
    if (!canArrangeSelection.value) return;
    arrangeSelection(flow, selectedNodes.value, command);
    menu.value?.handleClose();
    return;
  }
  if (command === "paste") {
    if (!pasteNode || pasting.value) return;
    pasting.value = true;
    try {
      if (await pasteNode({ ...nodePosition })) menu.value?.handleClose();
    } finally {
      pasting.value = false;
    }
    return;
  }
  if (command === "deleteSelection") {
    await deleteSelection();
    return;
  }
  const node = filteredNodes.value.find((option) => option.type === command);
  if (!node) return;
  const handle = pendingHandle.value;
  const group = pendingGroup.value;
  if (handle && flow.findNode(handle.node.id) !== handle.node) return;
  if (group.some(source => flow.findNode(source.id) !== source)) return;
  const id = crypto.randomUUID();
  addNodes(newCard({ id, type: node.type, position: { ...nodePosition }, data: { label: node.label } }));
  if (!handle && !group.length) {
    flow.removeSelectedElements();
    flow.nodesSelectionActive.value = false;
    const created = flow.findNode(id);
    if (created) flow.addSelectedNodes([created]);
    return menu.value?.handleClose();
  }
  // ACT: 远端节点挂载后才注册端口，沿用工作台工具的 nextTick 等待方式。
  await nextTick();
  const created = flow.findNode(id);
  if (group.length) {
    if (!created) return;
    const connections = flow.nodesConnectable.value
      ? getSelectionConnections(group, created, flow.getNodes.value, flow.getEdges.value)
      : undefined;
    if (connections) {
      flow.addEdges(connections);
      flow.removeSelectedElements();
      flow.nodesSelectionActive.value = false;
      clearConnection();
      menu.value?.handleClose();
    } else {
      flow.removeNodes(id, true);
      flow.removeSelectedElements();
      flow.addSelectedNodes(group);
      flow.nodesSelectionActive.value = true;
      ElMessage.warning("该节点的接收规则不允许整组选中节点连接");
    }
    return;
  }
  if (!handle) return;
  if (!created || flow.findNode(handle.node.id) !== handle.node) {
    clearConnection();
    return menu.value?.handleClose();
  }
  const sourceNode = handle.type === "source" ? handle.node : created;
  const targetNode = handle.type === "target" ? handle.node : created;
  const connection = (created.data.handles as NodeHandle[] | undefined)
    ?.filter((item) => item.type !== handle.type)
    .map((item) => ({
      source: sourceNode.id,
      target: targetNode.id,
      sourceHandle: handle.type === "source" ? handle.id : item.id,
      targetHandle: handle.type === "target" ? handle.id : item.id,
    }))
    .find(
      (item) =>
        flow.nodesConnectable.value &&
        sourceNode.connectable !== false &&
        targetNode.connectable !== false &&
        validateConnection(item, { sourceNode, targetNode, nodes: flow.getNodes.value, edges: flow.getEdges.value })
    );
  if (connection) flow.addEdges(connection);
  else ElMessage.warning("节点已创建，但没有兼容的端口可连接");
  clearConnection();
  menu.value?.handleClose();
}

async function deleteSelection(selection = selectedNodes.value) {
  if (selectionBusy || deleting.value) return;
  const nodes = getSelectionTree(selection.filter(node => node.deletable !== false), flow.getNodes.value).reverse();
  const nodeIds = new Set(nodes.filter(node => node.deletable !== false).map(node => node.id));
  deleting.value = true;
  try {
    for (const node of nodes) {
      if (node.deletable === false || flow.findNode(node.id) !== node) continue;
      if (flow.getNodes.value.some(item => item.parentNode === node.id && !nodeIds.has(item.id))) throw new Error("分组中存在不可删除的节点");
      if (flow.getConnectedEdges(node.id).some((edge) => edge.deletable === false)) throw new Error("节点存在不可删除的连接");
    }
    for (const node of nodes) {
      if (node.deletable === false || flow.findNode(node.id) !== node) continue;
      await useNodeEvent(node.id, flow).emit("delete");
      if (flow.getNodes.value.some(item => item.parentNode === node.id)) throw new Error("分组内容已变化，请重新删除");
      if (flow.findNode(node.id) === node) flow.removeNodes(node.id, true);
    }
    menu.value?.handleClose();
  } catch (error) {
    const message = (error as { response?: { data?: { message?: string } } })?.response?.data?.message;
    ElMessage.error(message || (error instanceof Error ? error.message : "删除选中节点失败"));
  } finally {
    selectedNodes.value = selectedNodes.value.filter((node) => flow.findNode(node.id) === node);
    deleting.value = false;
  }
}
</script>

<style lang="scss" scoped>
.nodeMenu {
  min-width: 180px;

  :deep(.el-divider--horizontal) {
    width: auto;
    margin: var(--uiSpace4) var(--uiMenuItemPaddingX);
    border-top-color: var(--uiBorderSubtle);
  }

  // D53 单激活互斥：指针悬停其他项时，旧焦点项与已展开父项不并存高亮。
  &:has(.el-dropdown-menu__item:hover:not(.is-disabled)) {
    :deep(.el-dropdown-menu__item:not(:hover):not(.is-disabled)) {
      background-color: transparent !important;
      color: var(--uiTextPrimary) !important;
    }
  }

  &:not(:has(.el-dropdown-menu__item:hover:not(.is-disabled):not(.expanded), .el-dropdown-menu__item:focus-visible:not(.expanded))) {
    :deep(.el-dropdown-menu__item.expanded) {
      background-color: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }
  }

  .nextIcon {
    margin-left: auto;
  }
}

.childMenu {
  margin: 0;
  padding: 0;
  list-style: none;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);

  .emptyNodeItem {
    padding: 6px var(--uiMenuItemPaddingX);
    color: var(--uiTextDisabled);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    cursor: not-allowed;
    user-select: none;
  }
}

:global(.nodeMenuPopper.el-zoom-in-top-enter-active),
:global(.nodeMenuPopper.el-zoom-in-top-leave-active) {
  transition: opacity var(--uiDurationFast) var(--uiEaseOutExpo);
  transform: none;
}

:global(.nodeMenuPopper.el-zoom-in-top-enter-from),
:global(.nodeMenuPopper.el-zoom-in-top-leave-active) {
  opacity: 0;
  transform: none;
}

:global(.nodeMenuPopper.el-zoom-in-top-leave-active) {
  pointer-events: none;
}
</style>

<template>
  <div class="treeNode" role="none">
    <div
      class="treeRow"
      :class="{
        isSelected,
        isDragging,
        dropBefore: activeDropType === 'before',
        dropAfter: activeDropType === 'after',
        dropInner: activeDropType === 'inner',
      }"
      :style="{ paddingInlineStart: `${depth * 16 + 8}px` }"
      role="treeitem"
      tabindex="0"
      :aria-expanded="isDirectory ? expanded : undefined"
      :aria-selected="isSelected"
      :draggable="canDrag"
      @click="handleClick"
      @keydown="handleKeydown"
      @dragstart="onDragStart"
      @dragover="onDragOver"
      @dragleave="onDragLeave"
      @drop="onDrop"
      @dragend="onDragEnd">
      <icon-chevron-right
        v-if="isDirectory && hasChildren"
        class="expandIcon"
        :class="{ expanded }"
        :size="14"
        aria-hidden="true" />
      <span v-else class="expandSpacer" aria-hidden="true" />
      <span class="treeItem">
        <component
          v-if="isDirectory"
          :is="expanded && hasChildren ? IconFolderOpen : IconFolder"
          class="nodeIcon"
          :size="18"
          aria-hidden="true" />
        <icon-file v-else class="nodeIcon" :size="18" aria-hidden="true" />
        <span class="treeLabel" :title="node.label">{{ node.label }}</span>
        <span v-if="dirtyKeys.has(node.key)" class="dirtyMark" aria-hidden="true" />
      </span>
    </div>
    <div v-if="isDirectory && hasChildren && expanded" class="treeChildren" role="group">
      <skillTreeNode
        v-for="child in node.children"
        :key="child.key"
        :node="child"
        :depth="depth + 1"
        :selectedKey="selectedKey"
        :dirtyKeys="dirtyKeys"
        :draggable="draggable"
        :allowDrag="allowDrag"
        :allowDrop="allowDrop"
        :draggingNode="draggingNode"
        :dropTargetKey="dropTargetKey"
        :dropType="dropType"
        @select="emit('select', $event)"
        @dragStart="emit('dragStart', $event)"
        @dragUpdate="(key, type) => emit('dragUpdate', key, type)"
        @dragEnd="emit('dragEnd')"
        @nodeDrop="(dragging, target, type) => emit('nodeDrop', dragging, target, type)" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconChevronRight, IconFile, IconFolder, IconFolderOpen } from "@tabler/icons-vue";

export type SkillTreeDropType = "before" | "after" | "inner";

export interface SkillTreeNodeData {
  key: string;
  label: string;
  type: "file" | "directory";
  children?: SkillTreeNodeData[];
}

const props = withDefaults(defineProps<{
  node: SkillTreeNodeData;
  depth?: number;
  selectedKey: string;
  dirtyKeys: Set<string>;
  draggable?: boolean;
  allowDrag?: (node: SkillTreeNodeData) => boolean;
  allowDrop?: (dragging: SkillTreeNodeData, target: SkillTreeNodeData, type: SkillTreeDropType) => boolean;
  draggingNode?: SkillTreeNodeData | null;
  dropTargetKey?: string | null;
  dropType?: SkillTreeDropType | null;
}>(), {
  depth: 0,
  draggable: false,
  draggingNode: null,
  dropTargetKey: null,
  dropType: null,
});

const emit = defineEmits<{
  select: [node: SkillTreeNodeData];
  dragStart: [node: SkillTreeNodeData];
  dragUpdate: [targetKey: string | null, dropType: SkillTreeDropType | null];
  dragEnd: [];
  nodeDrop: [dragging: SkillTreeNodeData, target: SkillTreeNodeData, dropType: SkillTreeDropType];
}>();

const expanded = ref(true);
const isDirectory = computed(() => props.node.type === "directory");
const hasChildren = computed(() => !!props.node.children?.length);
const isSelected = computed(() => !isDirectory.value && props.selectedKey === props.node.key);
const canDrag = computed(() => props.draggable && (!props.allowDrag || props.allowDrag(props.node)));
const isDragging = computed(() => props.draggingNode?.key === props.node.key);
const activeDropType = computed(() => (props.dropTargetKey === props.node.key ? props.dropType : null));

function canDrop(dragging: SkillTreeNodeData, target: SkillTreeNodeData, type: SkillTreeDropType) {
  return props.allowDrop ? props.allowDrop(dragging, target, type) : false;
}

function handleClick() {
  if (isDirectory.value) {
    if (hasChildren.value) expanded.value = !expanded.value;
    return;
  }
  emit("select", props.node);
}

function handleKeydown(event: KeyboardEvent) {
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    handleClick();
    return;
  }
  if (event.key === "ArrowLeft" && isDirectory.value && hasChildren.value && expanded.value) {
    event.preventDefault();
    expanded.value = false;
    return;
  }
  if (event.key === "ArrowRight" && isDirectory.value && hasChildren.value && !expanded.value) {
    event.preventDefault();
    expanded.value = true;
  }
}

function resolveDropType(event: DragEvent, target: SkillTreeNodeData, dragging: SkillTreeNodeData): SkillTreeDropType | null {
  const row = event.currentTarget as HTMLElement | null;
  if (!row) return null;
  const rect = row.getBoundingClientRect();
  const ratio = rect.height > 0 ? (event.clientY - rect.top) / rect.height : 0.5;
  let candidate: SkillTreeDropType;
  if (ratio < 0.25) candidate = "before";
  else if (ratio > 0.75) candidate = "after";
  else if (canDrop(dragging, target, "inner")) candidate = "inner";
  else candidate = ratio < 0.5 ? "before" : "after";
  return canDrop(dragging, target, candidate) ? candidate : null;
}

function onDragStart(event: DragEvent) {
  if (!canDrag.value) {
    event.preventDefault();
    return;
  }
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", props.node.key);
  }
  emit("dragStart", props.node);
}

function onDragOver(event: DragEvent) {
  const dragging = props.draggingNode;
  if (!props.draggable || !dragging) return;
  const resolved = resolveDropType(event, props.node, dragging);
  if (resolved) {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    if (props.dropTargetKey !== props.node.key || props.dropType !== resolved) {
      emit("dragUpdate", props.node.key, resolved);
    }
  } else if (props.dropTargetKey === props.node.key) {
    emit("dragUpdate", null, null);
  }
}

function onDragLeave(event: DragEvent) {
  const row = event.currentTarget as HTMLElement | null;
  const related = event.relatedTarget as Node | null;
  if (row && related && row.contains(related)) return;
  if (props.dropTargetKey === props.node.key) emit("dragUpdate", null, null);
}

function onDrop(event: DragEvent) {
  const dragging = props.draggingNode;
  if (!props.draggable || !dragging) return;
  event.preventDefault();
  event.stopPropagation();
  const resolved = resolveDropType(event, props.node, dragging);
  emit("dragEnd");
  if (resolved) emit("nodeDrop", dragging, props.node, resolved);
}

function onDragEnd() {
  emit("dragEnd");
}
</script>

<style scoped lang="scss">
.treeNode {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.treeRow {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-height: 28px;
  padding-block: var(--uiSpace4);
  padding-inline-end: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextPrimary);
  cursor: pointer;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
  }

  &:focus {
    outline: none;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  &.isSelected {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);

    .nodeIcon {
      color: var(--uiBrandText);
    }
  }

  &.isDragging {
    opacity: 0.45;
  }

  &.dropInner {
    background: var(--uiBrandTintStrong);
    color: var(--uiBrandText);

    .nodeIcon {
      color: var(--uiBrandText);
    }
  }

  &.dropBefore::before,
  &.dropAfter::after {
    content: "";
    position: absolute;
    inset-inline: var(--uiSpace6);
    height: 2px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    pointer-events: none;
  }

  &.dropBefore::before {
    top: 0;
  }

  &.dropAfter::after {
    bottom: 0;
  }

  .expandIcon {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.expanded {
      transform: rotate(90deg);
    }
  }

  .expandSpacer {
    flex-shrink: 0;
    width: 14px;
    height: 14px;
  }

  .treeItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    flex: 1;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;

    .nodeIcon {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
    }

    .treeLabel {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .dirtyMark {
      flex-shrink: 0;
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningIcon);
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    min-height: 44px;
  }
}

.treeChildren {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}
</style>

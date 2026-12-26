<template>
  <div class="fileRows" role="grid" aria-label="远端文件列表">
    <slot />
    <div
      v-for="entry in entries"
      :key="entry.name"
      class="fileRow"
      :class="{ selected: selectedSet.has(entry.name), dropTarget: dropDir === joinRemote(path, entry.name) }"
      role="row"
      :aria-selected="selectedSet.has(entry.name)"
      :data-dir-name="entry.kind === 'dir' ? entry.name : undefined"
      draggable="true"
      @click="emit('select', entry, $event)"
      @dblclick="emit('open', entry)"
      @contextmenu.prevent.stop="emit('menu', entry, $event)"
      @dragstart="emit('dragout', entry, $event)">
      <span class="fileIcon" :data-kind="iconKind(entry)" aria-hidden="true">
        <component :is="iconOf(entry)" :size="15" />
      </span>
      <span class="fileName" :title="entry.target ? `${entry.name} → ${entry.target}` : entry.name">
        {{ entry.name }}<em v-if="entry.target" class="fileTarget"> → {{ entry.target }}</em>
      </span>
      <span class="fileSize">{{ entry.kind === "dir" ? "" : formatSize(entry.size) }}</span>
      <span class="fileTime">{{ formatMtime(entry.mtime) }}</span>
    </div>
    <p v-if="!entries.length && (path || loading)" class="fileEmpty">{{ path ? "此目录为空" : "正在读取…" }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconFile, IconFileText, IconFileZip, IconFolder, IconLink, IconPhoto } from "@tabler/icons-vue";
import type { HarnessRemoteFileEntry } from "@coda/contracts/harnessRemote";
import { formatMtime, formatSize, iconKind, joinRemote, type FileIconKind } from "./filesFormat";

const props = defineProps<{
  entries: HarnessRemoteFileEntry[];
  selected: string[];
  /** 已读到的目录；第一次读取完成前为空。 */
  path: string;
  loading: boolean;
  dropDir: string;
}>();
const emit = defineEmits<{
  select: [entry: HarnessRemoteFileEntry, event: MouseEvent];
  open: [entry: HarnessRemoteFileEntry];
  menu: [entry: HarnessRemoteFileEntry, event: MouseEvent];
  dragout: [entry: HarnessRemoteFileEntry, event: DragEvent];
}>();

const selectedSet = computed(() => new Set(props.selected));
const icons: Record<FileIconKind, unknown> = { dir: IconFolder, link: IconLink, image: IconPhoto, archive: IconFileZip, text: IconFileText, file: IconFile };
const iconOf = (entry: HarnessRemoteFileEntry) => icons[iconKind(entry)];
</script>

<style lang="scss" scoped>
.fileRows {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .fileRow {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    height: 26px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    cursor: default;
    user-select: none;

    &:hover {
      background: var(--uiFillSubtle);
    }

    &.selected {
      background: var(--uiFillDefault);
    }

    &.dropTarget {
      background: var(--uiBrandContainer);
    }
  }

  .fileIcon {
    display: grid;
    flex-shrink: 0;
    place-items: center;
    color: var(--uiTextSecondary);

    &[data-kind="dir"] {
      color: var(--uiTextPrimary);
    }
  }

  .fileName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fileTarget {
    color: var(--uiTextTertiary);
    font-style: normal;
  }

  .fileSize,
  .fileTime {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    text-align: right;
    white-space: nowrap;
  }

  .fileSize {
    width: 56px;
  }

  .fileTime {
    width: 84px;
  }

  .fileEmpty {
    margin: var(--uiSpace16) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }
}
</style>

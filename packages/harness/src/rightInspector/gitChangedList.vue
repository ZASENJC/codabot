<template>
  <div class="changedListPane" :class="{ inPopover }">
    <div class="paneSubHeader">
      <span>变更文件</span>
      <span class="countBadge tabularNums">{{ entries.length }}</span>
      <span v-if="truncated" class="truncatedTag">已截断</span>
    </div>
    <ul class="changedList" role="listbox" aria-label="Git 变更文件列表">
      <li
        v-for="entry in entries"
        :key="entry.path"
        class="changedItem"
        :class="{ active: selectedPath === entry.path }">
        <button
          type="button"
          class="changedMain"
          role="option"
          :aria-selected="selectedPath === entry.path"
          :title="entry.oldPath ? `${entry.oldPath} → ${entry.path}` : entry.path"
          @click="emit('select', entry.path)">
          <span class="statusBadge" :data-tone="gitEntryBadge(entry, scope).tone">{{ gitEntryBadge(entry, scope).code }}</span>
          <span class="fileInfo">
            <span class="fileName">{{ splitFilePath(entry.path).name }}</span>
            <span v-if="splitFilePath(entry.path).dir" class="fileDir" dir="ltr">{{ splitFilePath(entry.path).dir }}</span>
          </span>
          <span class="entryStat tabularNums">
            <template v-if="entry.binary">
              <span class="binTag">BIN</span>
            </template>
            <template v-else-if="entry.added !== null && entry.added !== undefined">
              <span v-if="entry.added > 0" class="addCount">+{{ entry.added }}</span>
              <span v-if="(entry.removed ?? 0) > 0" class="delCount">-{{ entry.removed }}</span>
            </template>
            <span v-else-if="entry.untracked" class="untrackedTag">新增</span>
          </span>
        </button>
        <gitEntryActions
          v-if="!readonly"
          class="rowActions"
          :entry="entry"
          :scope="scope"
          :disabled="busy"
          @act="(action, target) => emit('act', action, target)" />
        <button
          v-if="entry.worktreeStatus !== 'D' && entry.indexStatus !== 'D'"
          type="button"
          class="openFileBtn"
          :aria-label="`在文件中编辑 ${entry.path}`"
          title="在「文件」页打开编辑"
          @click.stop="emit('openFile', entry.path)">
          <icon-file-code :size="13" aria-hidden="true" />
        </button>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import { IconFileCode } from "@tabler/icons-vue";
import { splitFilePath } from "../format";
import { gitEntryBadge, type GitDiffScope, type GitFileAction, type GitStatusEntry } from "../gitApi";
import gitEntryActions from "./gitEntryActions.vue";

defineProps<{
  entries: readonly GitStatusEntry[];
  selectedPath: string | null;
  scope: GitDiffScope;
  truncated?: boolean;
  inPopover?: boolean;
  readonly?: boolean;
  busy?: boolean;
}>();

const emit = defineEmits<{
  select: [path: string];
  openFile: [path: string];
  act: [action: GitFileAction, entry: GitStatusEntry];
}>();
</script>

<style scoped lang="scss">
.changedListPane {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
  min-height: 0;
  height: 100%;
  overflow: hidden;

  &.inPopover {
    height: auto;
    max-height: min(62vh, 420px);
  }

  .paneSubHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    padding: var(--uiSpace2) var(--uiSpace6);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-weight: 600;

    .countBadge { font-weight: 500; }

    .truncatedTag {
      margin-left: auto;
      padding: 1px var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
  }

  .changedList {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-height: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
    overscroll-behavior: contain;

    .changedItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace2);
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      // 操作按钮只在指到或键盘进入该行时出现，平时把宽度留给文件名与增删数。
      .rowActions { display: none; }

      &:hover .rowActions,
      &:focus-within .rowActions { display: inline-flex; }

      &:hover .changedMain .entryStat,
      &:focus-within .changedMain .entryStat { display: none; }

      @media (pointer: coarse) {
        .rowActions { display: inline-flex; }
      }

      &:hover {
        background: var(--uiFillSubtle);

        .openFileBtn { opacity: 1; }
      }

      &:focus-within .openFileBtn { opacity: 1; }

      &.active {
        background: var(--uiFillDefault);

        .fileName { font-weight: 600; }
        .openFileBtn { opacity: 1; }
      }

      .changedMain {
        display: flex;
        flex: 1;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
        padding: var(--uiSpace6) var(--uiSpace8);
        border: 0;
        border-radius: inherit;
        background: transparent;
        color: var(--uiTextPrimary);
        text-align: left;
        cursor: pointer;

        &:focus-visible { outline: none; background: var(--uiFillStrong); }

        .statusBadge {
          display: inline-grid;
          place-items: center;
          flex-shrink: 0;
          width: 18px;
          height: 18px;
          border-radius: 5px;
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          font-weight: 600;

          &[data-tone="add"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
          &[data-tone="mod"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
          &[data-tone="del"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
          &[data-tone="ren"] { background: var(--uiInfoTint); color: var(--uiInfoText); }
          &[data-tone="err"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
        }

        .fileInfo {
          display: flex;
          flex: 1;
          flex-direction: column;
          min-width: 0;

          .fileName {
            overflow: hidden;
            font-size: var(--uiFontLabel);
            line-height: 16px;
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .fileDir {
            overflow: hidden;
            color: var(--uiTextTertiary);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);
            line-height: 14px;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .entryStat {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          font-weight: 600;

          .addCount { color: var(--uiDiffAddText); }
          .delCount { color: var(--uiDiffDelText); }

          .binTag,
          .untrackedTag {
            color: var(--uiTextTertiary);
            font-weight: 500;
          }
        }
      }

      .openFileBtn {
        display: grid;
        place-items: center;
        flex-shrink: 0;
        width: 24px;
        height: 24px;
        margin-right: var(--uiSpace4);
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        opacity: 0;
        cursor: pointer;
        transition:
          opacity var(--uiDurationFast) var(--uiEaseStandard),
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);

        @media (pointer: coarse) { opacity: 1; }

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}
</style>

<template>
  <span class="gitEntryActions">
    <button
      v-if="canDiscard"
      type="button"
      class="entryActionBtn danger"
      :disabled="disabled"
      :aria-label="entry.untracked ? `删除新文件 ${entry.path}` : `放弃 ${entry.path} 的修改`"
      :title="entry.untracked ? '删除新文件' : '放弃修改'"
      @click.stop="emit('act', 'discard', entry)">
      <icon-trash v-if="entry.untracked" :size="13" aria-hidden="true" />
      <icon-arrow-back-up v-else :size="13" aria-hidden="true" />
    </button>
    <button
      v-if="canUnstage"
      type="button"
      class="entryActionBtn"
      :disabled="disabled"
      :aria-label="`取消暂存 ${entry.path}`"
      title="取消暂存"
      @click.stop="emit('act', 'unstage', entry)">
      <icon-minus :size="13" aria-hidden="true" />
    </button>
    <button
      v-if="canStage"
      type="button"
      class="entryActionBtn"
      :disabled="disabled"
      :aria-label="`暂存 ${entry.path}`"
      title="暂存"
      @click.stop="emit('act', 'stage', entry)">
      <icon-plus :size="13" aria-hidden="true" />
    </button>
  </span>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconArrowBackUp, IconMinus, IconPlus, IconTrash } from "@tabler/icons-vue";
import type { GitDiffScope, GitFileAction, GitStatusEntry } from "../gitApi";

// 单个变更文件的暂存、取消暂存与放弃，按当前范围只列能做的。合并冲突与嵌套仓库（路径以 / 结尾）留给终端处理。
const props = defineProps<{
  entry: GitStatusEntry;
  scope: GitDiffScope;
  disabled?: boolean;
}>();

const emit = defineEmits<{ act: [action: GitFileAction, entry: GitStatusEntry] }>();

const canStage = computed(() => {
  const { entry, scope } = props;
  return scope !== "staged" && !entry.conflicted && (entry.unstaged || entry.untracked) && !entry.path.endsWith("/");
});
const canUnstage = computed(() => props.scope !== "unstaged" && props.entry.staged);
const canDiscard = computed(() => canStage.value && Boolean(props.entry.revision) && /[?MDT]/.test(props.entry.worktreeStatus));
</script>

<style scoped lang="scss">
.gitEntryActions {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace2);

  .entryActionBtn {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
    &.danger:hover:not(:disabled) { color: var(--uiDangerText); }
  }
}
</style>

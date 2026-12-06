<template>
  <popoverPanel
    v-if="visible"
    v-model:visible="open"
    trigger="click"
    placement="bottom-start"
    :offset="6"
    :width="340"
    :popperStyle="{ padding: '10px' }"
    panelLabel="远端工作树">
    <template #reference>
      <button type="button" class="treeChip" :class="{ open }" :title="chipTitle" :aria-label="`切换远端工作树，当前 ${currentName}`">
        <icon-git-branch :size="12" aria-hidden="true" />
        <span class="chipName">{{ currentName }}</span>
        <span v-if="newCount" class="newDot" :title="`${newCount} 个新工作树`" aria-hidden="true" />
        <icon-chevron-down :size="12" aria-hidden="true" />
      </button>
    </template>

    <div class="treePanel">
      <div class="panelHead">
        <span class="panelTitle">远端工作树</span>
        <span class="headMeta">{{ worktrees.length }} 个</span>
        <button type="button" class="iconButton" aria-label="重新列出远端工作树" title="重新列出" :disabled="loading" @click="refresh">
          <icon-refresh :size="14" :class="{ spinning: loading }" aria-hidden="true" />
        </button>
      </div>
      <p v-if="loadError" class="notice danger" role="alert">{{ loadError }}</p>

      <div v-if="pending" class="confirmBox" role="group" aria-label="确认切换工作树">
        <p class="confirmTitle">切换到 {{ worktreeName(pending) }}？</p>
        <p class="confirmPath" dir="ltr">{{ pending.path }}</p>
        <ul class="confirmList">
          <li>本机工程 {{ localName }} 改为该工作树的内容（含未提交的改动），内容相同的文件不重新传输</li>
          <li>被覆盖或删除的本机文件移入回收目录，可在「回收站」恢复；被忽略的构建缓存（如 target/、node_modules/）保留</li>
          <li>本机 git 跟到同一分支与提交：只移动 HEAD，不改工作区文件</li>
          <li>之后新开的远端终端默认进入该工作树</li>
        </ul>
        <p v-if="blockedText" class="notice" role="status">{{ blockedText }}</p>
        <div class="confirmActions">
          <button type="button" class="rowButton" :disabled="Boolean(busy)" @click="pending = null">取消</button>
          <button type="button" class="rowButton primary strong" :disabled="Boolean(busy) || Boolean(blockedText)" @click="confirm">
            {{ busy === "switch" ? "切换中…" : "切换" }}
          </button>
        </div>
      </div>

      <div v-else class="treeList" role="list">
        <button
          v-for="item in worktrees"
          :key="item.path"
          type="button"
          role="listitem"
          class="treeRow"
          :class="{ current: item.current }"
          :disabled="item.current || item.prunable"
          :data-path="item.path"
          :title="item.prunable ? '该工作树的目录已不存在' : item.current ? '正在同步' : `切换到 ${item.path}`"
          @click="pick(item)">
          <span class="rowLine">
            <span class="treeName">{{ worktreeName(item) }}</span>
            <span v-if="item.current" class="rowBadge brand">当前</span>
            <span v-if="item.main" class="rowBadge">主工作树</span>
            <span v-if="item.isNew" class="rowBadge fresh">新</span>
            <span v-if="item.locked" class="rowBadge">已锁定</span>
            <span v-if="item.prunable" class="rowBadge">目录已删除</span>
          </span>
          <span class="rowMeta" dir="ltr">{{ worktreeLocation(item, mainPath) }}</span>
        </button>
        <p v-if="!worktrees.length" class="emptyText">没有列出工作树</p>
      </div>

      <p class="footNote">切换只改变同步的远端目录，本机始终是同一个工程文件夹。</p>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconChevronDown, IconGitBranch, IconRefresh } from "@tabler/icons-vue";
import type { HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { listWorktrees, syncErrorText } from "./syncApi";
import { baseName, worktreeLocation, worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import { useWorktreeSwitch } from "./worktreeSwitch";

const props = defineProps<{ status: HarnessSyncStatus }>();
const { components: { popoverPanel } } = useHost();
const store = useSyncStore();
const { busy, switchTo } = useWorktreeSwitch();

const open = ref(false);
const pending = ref<HarnessSyncWorktree | null>(null);
const loading = ref(false);
const loadError = ref("");

const id = computed(() => props.status.binding.bindingId);
const worktrees = computed(() => props.status.worktrees);
const current = computed(() => worktrees.value.find(item => item.current));
// 只有一个工作树时没有可切换的；切换过（记下了主工作树）则一直显示，便于看清当前同步的是哪个
const visible = computed(() => worktrees.value.length > 1 || Boolean(props.status.binding.repoRoot));
const newCount = computed(() => worktrees.value.filter(item => item.isNew && !item.prunable).length);
const mainPath = computed(() => worktrees.value.find(item => item.main)?.path ?? props.status.binding.repoRoot);
const currentName = computed(() => (current.value ? worktreeName(current.value) : props.status.remoteHead?.branch ?? baseName(props.status.binding.remotePath)));
const chipTitle = computed(() => `正在同步远端工作树 ${props.status.binding.remotePath}${newCount.value ? `；有 ${newCount.value} 个新工作树` : ""}`);
const localName = computed(() => baseName(props.status.binding.localDirectory));

// 后端同样会拦：这里提前说明原因并禁用按钮。当前工作树已被删除时没有地方可推，后端不拦，这里也不拦
const blockedText = computed(() => {
  if (!current.value) return "";
  const { counts, binding } = props.status;
  const parts: string[] = [];
  if (counts.pendingPush && binding.delivery !== "live") parts.push(`${counts.pendingPush} 个本机改动未推回远端`);
  if (counts.conflicts) parts.push(`${counts.conflicts} 个冲突未解决`);
  if (counts.pendingReview) parts.push(`${counts.pendingReview} 个待审改动`);
  return parts.length ? `还有${parts.join("、")}，请先处理再切换。` : "";
});

async function refresh() {
  loading.value = true;
  loadError.value = "";
  try {
    const result = await listWorktrees(id.value);
    store.apply({ ...props.status, worktrees: result.worktrees });
  } catch (error) {
    loadError.value = syncErrorText(error, "列出远端工作树失败");
  } finally {
    loading.value = false;
  }
}

function pick(item: HarnessSyncWorktree) {
  if (!item.current && !item.prunable) pending.value = item;
}

async function confirm() {
  const target = pending.value;
  if (!target || blockedText.value) return;
  if (await switchTo(id.value, target)) {
    pending.value = null;
    open.value = false;
  }
}

watch(open, value => {
  if (value) void refresh();
  else pending.value = null;
});

// 新工作树提示的「切换过去」：打开菜单并直接进入该工作树的确认
watch(store.worktreePick, request => {
  if (!request || request.bindingId !== id.value) return;
  store.worktreePick.value = null;
  open.value = true;
  const target = request.path ? worktrees.value.find(item => item.path === request.path) : undefined;
  if (target) pick(target);
}, { immediate: true });
</script>

<style scoped lang="scss">
@use "./syncStyle" as *;

.treeChip {
  @include chipButton;
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  max-width: 200px;
  height: 20px;
  padding: 0 var(--uiSpace6);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);

  &.open { background: var(--uiFillStrong); }

  .chipName {
    overflow: hidden;
    font-family: var(--uiFontMono);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.newDot {
  flex-shrink: 0;
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandText);
}

.treePanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  max-height: min(520px, 70vh);
  overflow-y: auto;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.panelHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);

  .panelTitle {
    font-size: var(--uiFontLabel);
    font-weight: 600;
  }

  .headMeta {
    flex: 1;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}

.iconButton {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.spinning {
  animation: treeSpin 0.9s linear infinite;
}

@keyframes treeSpin {
  to {
    transform: rotate(360deg);
  }
}

.notice {
  margin: 0;
  @include noticeBox("Warning");

  &.danger {
    @include noticeBox("Danger");
  }
}

.treeList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.treeRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
  padding: var(--uiSpace4) var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover:not(:disabled),
  &:focus-visible {
    outline: none;
    background: var(--uiFillSubtle);
  }

  &:disabled {
    cursor: default;
  }

  &.current {
    background: var(--uiFillSubtle);
  }
}

.rowLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
}

.treeName {
  overflow: hidden;
  font-family: var(--uiFontMono);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rowBadge {
  flex-shrink: 0;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  &.brand {
    background: var(--uiBrandTintStrong);
    color: var(--uiBrandText);
  }

  &.fresh {
    background: var(--uiInfoTint);
    color: var(--uiInfoText);
  }
}

.rowMeta {
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.confirmBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.confirmTitle {
  margin: 0;
  font-weight: 600;
}

.confirmPath {
  margin: 0;
  overflow-wrap: anywhere;
  color: var(--uiTextTertiary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}

.confirmList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding-left: var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.confirmActions {
  display: flex;
  justify-content: flex-end;
  gap: var(--uiSpace6);
}

.rowButton {
  flex-shrink: 0;
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &.primary {
    color: var(--uiBrandText);
  }

  &.strong {
    background: var(--uiBrandTintStrong);
    font-weight: 600;
  }

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }
}

.emptyText,
.footNote {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}
</style>

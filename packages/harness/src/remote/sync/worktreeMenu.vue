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
      <button type="button" class="treeChip" :class="{ open }" :title="chipTitle" :aria-label="`远端工作树，当前 ${currentName}`">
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
        <button
          type="button"
          class="iconButton"
          aria-label="在新工作树中开发"
          title="在新工作树中开发…"
          :disabled="Boolean(projectBusy) || Boolean(busy)"
          @click="startCreate">
          <icon-plus :size="14" aria-hidden="true" />
        </button>
        <button type="button" class="iconButton" aria-label="重新列出远端工作树" title="重新列出" :disabled="loading" @click="refresh">
          <icon-refresh :size="14" :class="{ spinning: loading }" aria-hidden="true" />
        </button>
      </div>
      <p v-if="loadError" class="notice danger" role="alert">{{ loadError }}</p>

      <form v-if="creating" class="confirmBox" aria-label="在新工作树中开发" @submit.prevent="create">
        <p class="confirmTitle">在新工作树中开发</p>
        <label class="field">
          <span class="fieldLabel">分支</span>
          <input
            ref="branchInput"
            v-model.trim="draftBranch"
            class="fieldInput"
            dir="ltr"
            spellcheck="false"
            autocomplete="off"
            placeholder="如 feat/login"
            aria-label="分支名" />
        </label>
        <label class="field">
          <span class="fieldLabel">起点</span>
          <input
            v-model.trim="draftBase"
            class="fieldInput"
            dir="ltr"
            spellcheck="false"
            autocomplete="off"
            :placeholder="basePlaceholder"
            aria-label="新分支的起点（分支或提交）" />
        </label>
        <ul class="confirmList">
          <li>
            远端与本机都放在主工作树旁的
            <code dir="ltr">{{ siblingText }}</code>
          </li>
          <li>远端已有该分支就检出它，没有就从起点新建；本机检出同一分支与提交</li>
          <li>新工作树成为工程列表里单独的工程，有自己的同步与会话；当前工程 {{ localName }} 不受影响</li>
        </ul>
        <label class="checkRow">
          <input v-model="draftTerminal" type="checkbox" />
          <span>建好后在新工作树里新开远端终端</span>
        </label>
        <p v-if="draftProblem" class="notice" role="status">{{ draftProblem }}</p>
        <div class="confirmActions">
          <button type="button" class="rowButton" :disabled="Boolean(projectBusy)" @click="creating = false">取消</button>
          <button type="submit" class="rowButton primary strong" :disabled="Boolean(projectBusy) || !draftBranch || Boolean(draftProblem)">
            {{ projectBusy ? "建立中…" : "新建并打开" }}
          </button>
        </div>
      </form>

      <div v-else-if="pendingOpen" class="confirmBox" role="group" aria-label="确认开成新工程">
        <p class="confirmTitle">把 {{ worktreeName(pendingOpen) }} 开成新工程？</p>
        <p class="confirmPath" dir="ltr">{{ pendingOpen.path }}</p>
        <ul class="confirmList">
          <li>
            本机在主工作树旁的
            <code dir="ltr">{{ openSiblingText }}</code>
            建立{{ pendingOpen.branch ? "同一分支" : "同一提交" }}的工作树，远端目录不变
          </li>
          <li>远端未提交的改动会同步到本机；新工程出现在工程列表里，有自己的同步与会话</li>
          <li>当前工程 {{ localName }} 不受影响</li>
        </ul>
        <div class="confirmActions">
          <button type="button" class="rowButton" :disabled="Boolean(projectBusy)" @click="pendingOpen = null">取消</button>
          <button type="button" class="rowButton primary strong" :disabled="Boolean(projectBusy)" @click="openExisting">
            {{ projectBusy ? "建立中…" : "打开" }}
          </button>
        </div>
      </div>

      <div v-else-if="pending" class="confirmBox" role="group" aria-label="确认改为同步该工作树">
        <p class="confirmTitle">让 {{ localName }} 改为同步 {{ worktreeName(pending) }}？</p>
        <p class="confirmPath" dir="ltr">{{ pending.path }}</p>
        <ul class="confirmList">
          <li>本机文件夹 {{ localName }} 的内容换成该工作树（含未提交的改动），内容相同的文件不重新传输</li>
          <li>被覆盖或删除的本机文件移入回收目录，可在「回收站」恢复；被忽略的构建缓存（如 target/、node_modules/）保留</li>
          <li>本机 git 跟到同一分支与提交：只移动 HEAD，不改工作区文件</li>
          <li>之后新开的远端终端默认进入该工作树</li>
        </ul>
        <p v-if="blockedText" class="notice" role="status">{{ blockedText }}</p>
        <div class="confirmActions">
          <button type="button" class="rowButton" :disabled="Boolean(busy)" @click="pending = null">取消</button>
          <button type="button" class="rowButton primary strong" :disabled="Boolean(busy) || Boolean(blockedText)" @click="confirm">
            {{ busy === "switch" ? "切换中…" : "改为同步它" }}
          </button>
        </div>
      </div>

      <div v-else class="treeList" role="list">
        <div v-for="item in worktrees" :key="item.path" role="listitem" class="treeItem" :class="{ current: item.current }">
          <button
            type="button"
            class="treeRow"
            :disabled="item.current || item.prunable"
            :data-path="item.path"
            :title="rowTitle(item)"
            @click="pick(item)">
            <span class="rowLine">
              <span class="treeName">{{ worktreeName(item) }}</span>
              <span v-if="item.current" class="rowBadge brand">当前</span>
              <span v-if="item.main" class="rowBadge">主工作树</span>
              <span v-if="item.isNew" class="rowBadge fresh">新</span>
              <span v-if="item.locked" class="rowBadge">已锁定</span>
              <span v-if="terminalCount(item)" class="rowBadge" :title="`本机打开的终端里有 ${terminalCount(item)} 个在这个工作树`">终端 {{ terminalCount(item) }}</span>
              <span v-if="item.prunable" class="rowBadge">目录已删除</span>
            </span>
            <span class="rowMeta" dir="ltr">{{ worktreeLocation(item, mainPath) }}</span>
          </button>
          <button
            v-if="projectOf(item)"
            type="button"
            class="rowButton projectButton"
            :data-open-project="item.path"
            :title="`切到工程 ${projectOf(item)!.binding.localDirectory}`"
            :disabled="Boolean(projectBusy)"
            @click="enterBound(item)">
            切到工程
          </button>
          <button
            v-else-if="!item.current && !item.main && !item.prunable"
            type="button"
            class="rowButton projectButton"
            :data-new-project="item.path"
            :title="`在本机另建同一分支的文件夹，作为工程列表里的新工程；与 ${localName} 各自同步与会话，互不影响`"
            :disabled="Boolean(projectBusy)"
            @click="pendingOpen = item">
            开成新工程
          </button>
        </div>
        <p v-if="!worktrees.length" class="emptyText">没有列出工作树</p>
      </div>

      <p class="footNote">点一行：让当前工程 {{ localName }} 改为同步那个工作树（同一个本机文件夹，文件随之替换）。「开成新工程」：本机另建文件夹，与 {{ localName }} 互不影响。</p>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconChevronDown, IconGitBranch, IconPlus, IconRefresh } from "@tabler/icons-vue";
import type { HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { listWorktrees, syncErrorText } from "./syncApi";
import { baseName, branchProblem, samePath, worktreeDirName, worktreeLocation, worktreeName } from "./syncFormat";
import { useRemoteSession } from "../remoteSession";
import { useTerminalTrees } from "../terminalTree";
import { useSyncStore } from "./syncStore";
import { useWorktreeProject } from "./worktreeProject";
import { useWorktreeSwitch } from "./worktreeSwitch";

const props = defineProps<{ status: HarnessSyncStatus }>();
const { components: { popoverPanel } } = useHost();
const store = useSyncStore();
const session = useRemoteSession();
const trees = useTerminalTrees();
const { busy, switchTo } = useWorktreeSwitch();
const { busy: projectBusy, enter, open: openProject } = useWorktreeProject();

const open = ref(false);
const pending = ref<HarnessSyncWorktree | null>(null);
const pendingOpen = ref<HarnessSyncWorktree | null>(null);
const loading = ref(false);
const loadError = ref("");
// 新建工作树的表单
const creating = ref(false);
const draftBranch = ref("");
const draftBase = ref("");
const draftTerminal = ref(true);
const branchInput = ref<HTMLInputElement>();

const id = computed(() => props.status.binding.bindingId);
const hostId = computed(() => props.status.binding.hostId);
const worktrees = computed(() => props.status.worktrees);
const current = computed(() => worktrees.value.find(item => item.current));
// 远端是 git 仓库（列得出工作树）或切换过工作树时显示：菜单同时是「在新工作树中开发」的入口
const visible = computed(() => worktrees.value.length > 0 || Boolean(props.status.binding.repoRoot));
const newCount = computed(() => worktrees.value.filter(item => item.isNew && !item.prunable && !projectOf(item)).length);
const mainPath = computed(() => worktrees.value.find(item => item.main)?.path ?? props.status.binding.repoRoot);
const currentName = computed(() => (current.value ? worktreeName(current.value) : props.status.remoteHead?.branch ?? baseName(props.status.binding.remotePath)));
const chipTitle = computed(() => `${currentName.value}\n当前工程 ${localName.value} 正在同步远端工作树 ${props.status.binding.remotePath}${newCount.value ? `；有 ${newCount.value} 个新工作树` : ""}`);
const localName = computed(() => baseName(props.status.binding.localDirectory));
const repoName = computed(() => baseName(mainPath.value ?? props.status.binding.remotePath));
const siblingText = computed(() => `${repoName.value}.worktrees/${worktreeDirName(draftBranch.value) || "<分支名>"}/`);
const openSiblingText = computed(() => {
  const item = pendingOpen.value;
  const name = item?.branch ? worktreeDirName(item.branch) : baseName(item?.path ?? "");
  return `${props.status.binding.worktreeOf ? baseName(props.status.binding.worktreeOf.localMain) : localName.value}.worktrees/${name}/`;
});
const basePlaceholder = computed(() => `缺省：${current.value?.branch ?? props.status.remoteHead?.branch ?? "当前提交"}`);
const draftProblem = computed(() => branchProblem(draftBranch.value) || (draftBase.value && !/^[A-Za-z0-9._/~^-]+$/.test(draftBase.value) ? "起点只能是分支名或提交号" : ""));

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

function rowTitle(item: HarnessSyncWorktree) {
  if (item.prunable) return "该工作树的目录已不存在";
  if (item.current) return `当前工程 ${localName.value} 正在同步它\n${item.path}`;
  return `点击：让当前工程 ${localName.value} 改为同步它（本机文件随之替换，先确认）\n${item.path}`;
}

// 本机打开的终端各在哪个工作树（按 Agent 报的目录、会话目录或起始目录判断）
const terminalTrees = computed(() => session.terminals.value.filter(item => item.hostId === hostId.value && item.status !== "ended").map(item => trees.treeOf(item)?.worktree?.path).filter(Boolean));
const terminalCount = (item: HarnessSyncWorktree) => terminalTrees.value.filter(path => path && samePath(path, item.path)).length;

/** 已开成另一个工程的工作树（同主机、同远端目录、不是本绑定）。 */
function projectOf(item: HarnessSyncWorktree) {
  const bound = store.boundAt(hostId.value, item.path);
  return bound && bound.binding.bindingId !== id.value && !samePath(bound.binding.localDirectory, props.status.binding.localDirectory) ? bound : undefined;
}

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

function startCreate() {
  pending.value = null;
  pendingOpen.value = null;
  creating.value = true;
  void nextTick(() => branchInput.value?.focus());
}

async function create() {
  if (!draftBranch.value || draftProblem.value) return;
  const request = { branch: draftBranch.value, ...(draftBase.value ? { base: draftBase.value } : {}) };
  if (await openProject(id.value, request, draftTerminal.value)) {
    creating.value = false;
    open.value = false;
  }
}

async function openExisting() {
  const target = pendingOpen.value;
  if (!target) return;
  if (await openProject(id.value, { path: target.path }, false)) {
    pendingOpen.value = null;
    open.value = false;
  }
}

async function enterBound(item: HarnessSyncWorktree) {
  const bound = projectOf(item);
  if (!bound) return;
  open.value = false;
  await enter(bound.binding.localDirectory, hostId.value);
}

watch(open, value => {
  if (value) void refresh();
  else {
    pending.value = null;
    pendingOpen.value = null;
    creating.value = false;
    draftBranch.value = "";
    draftBase.value = "";
  }
});

// 提示里的「改为同步它」「开成新工程」「新建工作树」：打开菜单并直接进入对应的确认
watch(store.worktreePick, request => {
  if (!request || request.bindingId !== id.value) return;
  store.worktreePick.value = null;
  open.value = true;
  if (request.action === "create") {
    startCreate();
    return;
  }
  const target = request.path ? worktrees.value.find(item => item.path === request.path) : undefined;
  if (!target) return;
  if (request.action === "project") pendingOpen.value = target;
  else pick(target);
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
  max-width: 160px;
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
    background: var(--uiFocusPlate);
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
    background: var(--uiBrandContainer);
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
    background: var(--uiBrandContainer);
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

.treeItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  border-radius: var(--uiRadiusSm);

  &.current {
    background: var(--uiFillSubtle);
  }

  .treeRow {
    flex: 1;
  }

  .projectButton {
    opacity: 0;
  }

  &:hover .projectButton,
  &:focus-within .projectButton,
  .projectButton:focus-visible {
    opacity: 1;
  }
}

@media (hover: none) {
  .treeItem .projectButton {
    opacity: 1;
  }
}

.field {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.fieldLabel {
  flex-shrink: 0;
  width: 32px;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.fieldInput {
  @include fieldInput;
  flex: 1;
  min-width: 0;
  height: 26px;
  font-family: var(--uiFontMono);
}

.confirmList code {
  font-family: var(--uiFontMono);
  overflow-wrap: anywhere;
}

.checkRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  cursor: pointer;
}
</style>

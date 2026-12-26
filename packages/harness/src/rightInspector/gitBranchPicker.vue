<template>
  <div class="branchPickerWrap">
    <popoverPanel
      v-model:visible="popoverOpen"
      trigger="click"
      :placement="placement"
      :offset="6"
      :width="292"
      :popperStyle="{ padding: '8px' }"
      panelLabel="切换 Git 分支"
      @afterEnter="onOpened">
      <template #reference>
        <button
          type="button"
          class="branchTriggerBtn"
          :class="[variant, { open: popoverOpen, hasChanges: (changedCount ?? 0) > 0 }]"
          :disabled="busy"
          :title="tooltip || `Git 分支：${branch || 'HEAD'}（点击切换分支）`"
          :aria-label="`切换 Git 分支，当前 ${branch || 'HEAD'}`">
          <component :is="spinnerIcon" v-if="busy" :size="13" class="spin" />
          <icon-git-branch v-else :size="13" aria-hidden="true" />
          <span class="branchText">{{ branch || "HEAD" }}</span>
          <span v-if="(ahead ?? 0) > 0" class="syncDelta tabularNums">↑{{ ahead }}</span>
          <span v-if="(behind ?? 0) > 0" class="syncDelta tabularNums">↓{{ behind }}</span>
          <span v-if="variant === 'stage' && (changedCount ?? 0) > 0" class="changePill tabularNums">{{ changedCount }}</span>
          <icon-chevron-down :size="12" class="branchChevron" aria-hidden="true" />
        </button>
      </template>

      <div class="branchPopoverBody">
        <div class="branchSearchRow">
          <textInput
            ref="filterRef"
            v-model="filterQuery"
            size="small"
            clearable
            placeholder="筛选分支或输入新分支名…"
            aria-label="筛选分支或输入新分支名"
            @keydown.enter.prevent="onEnterSearch" />
          <button
            type="button"
            class="popIconBtn"
            :disabled="loading"
            aria-label="刷新分支列表"
            title="刷新分支列表"
            @click="loadBranches">
            <icon-refresh :size="13" :class="{ spin: loading }" aria-hidden="true" />
          </button>
        </div>

        <div v-if="loading && !branches.length" class="branchState">
          <component :is="spinnerIcon" :size="14" class="spin" />
          <span>正在读取分支…</span>
        </div>
        <p v-else-if="loadError" class="branchError" role="alert">{{ loadError }}</p>
        <div v-else class="branchScroll" role="listbox" aria-label="Git 分支列表">
          <template v-if="localBranches.length">
            <div class="branchSectionLabel">本地分支</div>
            <button
              v-for="item in localBranches"
              :key="`local:${item.name}`"
              type="button"
              role="option"
              class="branchItem"
              :class="{ current: item.current, occupied: item.inOtherWorktree }"
              :disabled="busy || item.inOtherWorktree"
              :aria-selected="item.current"
              :title="item.inOtherWorktree ? `${item.name}（已在其他 worktree 检出）` : item.name"
              @click="switchTo(item.name, false)">
              <icon-git-branch :size="14" class="itemIcon" aria-hidden="true" />
              <span class="itemName">{{ item.name }}</span>
              <span v-if="item.inOtherWorktree" class="itemTag">其他工作树</span>
              <icon-check v-else-if="item.current" :size="14" class="itemCheck" aria-hidden="true" />
            </button>
          </template>

          <template v-if="remoteBranches.length">
            <div class="branchSectionLabel">远程分支</div>
            <button
              v-for="item in remoteBranches"
              :key="`remote:${item.name}`"
              type="button"
              role="option"
              class="branchItem"
              :disabled="busy"
              :title="`检出并跟踪远程分支 ${item.name}`"
              @click="switchTo(item.name, false)">
              <icon-git-branch :size="14" class="itemIcon" aria-hidden="true" />
              <span class="itemName">{{ item.name }}</span>
              <span class="itemTag">远程</span>
            </button>
          </template>

          <p v-if="remoteTruncated" class="branchHint">
            远端分支较多，仅展示最近提交的前 500 条
          </p>

          <p v-if="!localBranches.length && !remoteBranches.length && !canCreateBranch" class="branchEmpty">
            {{ filterQuery.trim() ? "没有匹配的分支" : "暂无可切换分支" }}
          </p>

          <button
            v-if="canCreateBranch"
            type="button"
            class="branchItem createItem"
            :disabled="busy"
            @click="switchTo(trimmedQuery, true)">
            <icon-plus :size="14" class="itemIcon" aria-hidden="true" />
            <span class="itemName">创建并切换到「{{ trimmedQuery }}」</span>
          </button>
        </div>

        <div v-if="showDiffLink && (changedCount ?? 0) > 0" class="branchFooter">
          <button
            type="button"
            class="branchFooterBtn"
            @click="onOpenDiff">
            <icon-git-compare :size="14" aria-hidden="true" />
            <span>查看 {{ changedCount }} 个未提交变更</span>
          </button>
        </div>
      </div>
    </popoverPanel>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import {
  IconCheck,
  IconChevronDown,
  IconGitBranch,
  IconGitCompare,
  IconPlus,
  IconRefresh,
} from "@tabler/icons-vue";
import {
  checkoutGitBranch,
  fetchGitBranches,
  isAbortError,
  type GitBranchEntry,
} from "../gitApi";
import { useHost } from "../host";

const {
  leaseClientId,
  toast,
  components: { spinnerIcon, popoverPanel, textInput },
} = useHost();

const props = withDefaults(defineProps<{
  directory: string;
  branch: string;
  changedCount?: number;
  ahead?: number;
  behind?: number;
  tooltip?: string;
  placement?: "bottom-start" | "bottom-end";
  variant?: "stage" | "inspector";
  showDiffLink?: boolean;
  isGuidePreview?: boolean;
  beforeCheckout?: () => Promise<boolean>;
}>(), {
  placement: "bottom-end",
  variant: "stage",
  showDiffLink: false,
});

const emit = defineEmits<{
  switched: [branch: string];
  openDiff: [];
}>();

const popoverOpen = ref(false);
const filterQuery = ref("");
const filterRef = ref<{ focus?: () => void }>();
const branches = ref<GitBranchEntry[]>([]);
const remoteTruncated = ref(false);
const loading = ref(false);
const checking = ref(false);
const switching = ref(false);
const busy = computed(() => switching.value || checking.value);
const loadError = ref("");
let loadAbort: AbortController | undefined;

const trimmedQuery = computed(() => filterQuery.value.trim());
const normalizedQuery = computed(() => trimmedQuery.value.toLowerCase());

const localNameSet = computed(() => new Set(branches.value.filter(item => item.kind === "local").map(item => item.name)));

const localBranches = computed(() => {
  const q = normalizedQuery.value;
  return branches.value.filter(item => item.kind === "local" && (!q || item.name.toLowerCase().includes(q)));
});

const remoteBranches = computed(() => {
  const q = normalizedQuery.value;
  return branches.value.filter(item => {
    if (item.kind !== "remote") return false;
    // 未主动筛选时隐藏已有同名本地分支的远端条目，保持列表整洁。
    if (!q) {
      const slash = item.name.indexOf("/");
      const short = slash > 0 ? item.name.slice(slash + 1) : item.name;
      if (localNameSet.value.has(short)) return false;
    }
    return !q || item.name.toLowerCase().includes(q);
  });
});

function isPlausibleBranchName(raw: string): boolean {
  if (!raw || raw.length > 120 || raw === "HEAD" || raw === "@") return false;
  if (/^[-./]|[./]$|\.\.|@\{|\/\/|\\|[\s~^:?*[]/.test(raw)) return false;
  return !raw.split("/").some(seg => !seg || seg.startsWith(".") || seg.endsWith(".lock"));
}

const canCreateBranch = computed(() => {
  if (props.isGuidePreview || loading.value || Boolean(loadError.value)) return false;
  const candidate = trimmedQuery.value;
  return isPlausibleBranchName(candidate) && !localNameSet.value.has(candidate);
});

async function loadBranches() {
  if (!props.directory) return;
  if (props.isGuidePreview) {
    branches.value = [
      { name: "dev", kind: "local", current: true },
      { name: "main", kind: "local", current: false },
      { name: "feat/harness-three-column", kind: "local", current: false },
    ];
    remoteTruncated.value = false;
    loadError.value = "";
    return;
  }
  loadAbort?.abort();
  const controller = new AbortController();
  loadAbort = controller;
  loading.value = true;
  loadError.value = "";
  try {
    const res = await fetchGitBranches(props.directory, controller.signal);
    if (controller.signal.aborted) return;
    branches.value = res.branches;
    remoteTruncated.value = Boolean(res.remoteTruncated);
  } catch (error) {
    if (isAbortError(error)) return;
    loadError.value = error instanceof Error ? error.message : "读取分支列表失败";
  } finally {
    if (loadAbort === controller) loading.value = false;
  }
}

async function switchTo(targetBranch: string, create: boolean) {
  if (!targetBranch || busy.value) return;
  if (!create && targetBranch === props.branch) {
    popoverOpen.value = false;
    return;
  }
  if (props.isGuidePreview) {
    popoverOpen.value = false;
    return;
  }
  const targetDir = props.directory;
  if (props.beforeCheckout) {
    checking.value = true;
    let ok = false;
    try {
      ok = await props.beforeCheckout();
    } finally {
      checking.value = false;
    }
    if (!ok || targetDir !== props.directory) return;
  }
  switching.value = true;
  try {
    const result = await checkoutGitBranch(targetDir, targetBranch, {
      create,
      lease: leaseClientId?.(),
    });
    popoverOpen.value = false;
    toast.success(result.created ? `已创建并切换至分支 ${result.branch}` : `已切换至分支 ${result.branch}`);
    emit("switched", result.branch);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "切换分支失败");
  } finally {
    switching.value = false;
  }
}

function onEnterSearch() {
  if (loading.value || Boolean(loadError.value)) return;
  const firstLocal = localBranches.value.find(item => !item.inOtherWorktree);
  if (firstLocal && firstLocal.name.toLowerCase() === normalizedQuery.value) {
    void switchTo(firstLocal.name, false);
    return;
  }
  if (localBranches.value.length === 1 && !localBranches.value[0]!.inOtherWorktree) {
    void switchTo(localBranches.value[0]!.name, false);
    return;
  }
  if (canCreateBranch.value && !localBranches.value.length && !remoteBranches.value.length) {
    void switchTo(trimmedQuery.value, true);
  }
}

function onOpened() {
  filterRef.value?.focus?.();
}

function onOpenDiff() {
  popoverOpen.value = false;
  emit("openDiff");
}

watch(popoverOpen, visible => {
  if (visible) {
    filterQuery.value = "";
    void loadBranches();
  } else {
    loadAbort?.abort();
  }
});

watch(
  () => props.directory,
  () => {
    popoverOpen.value = false;
    branches.value = [];
    remoteTruncated.value = false;
    loadError.value = "";
  },
);

onBeforeUnmount(() => {
  loadAbort?.abort();
});
</script>

<style scoped lang="scss">
.branchPickerWrap {
  display: inline-flex;
  align-items: center;
  min-width: 0;
  max-width: 100%;

  :deep(.popoverTrigger) {
    min-width: 0;
    max-width: 100%;
  }

  .branchTriggerBtn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    max-width: 100%;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &.stage {
      height: 26px;
      padding: 0 var(--uiSpace8) 0 var(--uiSpace10);

      &.hasChanges { color: var(--uiTextPrimary); }

      // 顶栏很窄时只留图标与改动数，分支名在悬停提示里
      @container (max-width: 480px) {
        padding: 0 var(--uiSpace8);

        .branchText,
        .branchChevron { display: none; }
      }
    }

    &.inspector {
      max-width: 196px;
      height: 24px;
      padding: 0 var(--uiSpace6) 0 var(--uiSpace8);
      color: var(--uiTextPrimary);
    }

    &:hover:not(:disabled),
    &.open {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      opacity: 0.6;
      cursor: progress;
    }

    &.open .branchChevron {
      transform: rotate(180deg);
    }

    // 放不下时只截断分支名，图标与计数不压扁
    > :not(.branchText) { flex-shrink: 0; }

    .branchText {
      max-width: 120px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .syncDelta {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    .changePill {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-width: 16px;
      height: 16px;
      padding: 0 4px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-family: var(--uiFontSans);
      font-size: 11px;
      font-weight: 600;
    }

    .branchChevron {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      transition: transform var(--uiDurationFast) var(--uiEaseStandard);
    }
  }
}

.branchPopoverBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  color: var(--uiTextPrimary);
  -webkit-user-select: none;
  user-select: none;

  .branchSearchRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);

    .popIconBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 26px;
      height: 26px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .branchState,
  .branchEmpty {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace6);
    margin: 0;
    padding: var(--uiSpace14) var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .branchHint {
    margin: var(--uiSpace4) 0 0;
    padding: var(--uiSpace4) var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: 11px;
  }

  .branchError {
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
  }

  .branchScroll {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: min(50vh, 320px);
    overflow-y: auto;
    overscroll-behavior: contain;

    .branchSectionLabel {
      padding: var(--uiSpace4) var(--uiSpace8) var(--uiSpace2);
      color: var(--uiTextTertiary);
      font-size: 11px;
      font-weight: 600;
    }

    .branchItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-height: 30px;
      padding: var(--uiSpace4) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      text-align: left;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &.current {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      &.occupied,
      &:disabled {
        opacity: 0.52;
        cursor: not-allowed;
      }

      &.createItem {
        margin-top: var(--uiSpace4);
        color: var(--uiBrandText);
        font-family: var(--uiFontSans);
        font-weight: 500;

        &:hover:not(:disabled) {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }
      }

      .itemIcon {
        flex-shrink: 0;
        color: currentColor;
        opacity: 0.72;
      }

      .itemName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .itemTag {
        flex-shrink: 0;
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextTertiary);
        font-family: var(--uiFontSans);
        font-size: 11px;
      }

      .itemCheck {
        flex-shrink: 0;
        color: var(--uiBrand);
      }
    }
  }

  .branchFooter {
    padding-top: var(--uiSpace6);
    border-top: 1px solid var(--uiBorderSubtle);

    .branchFooterBtn {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      height: 30px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;

      &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    }
  }
}

.tabularNums { font-variant-numeric: tabular-nums; }
.spin { animation: harnessBranchSpin 0.9s linear infinite; }

@keyframes harnessBranchSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .spin { animation: none; }
}
</style>

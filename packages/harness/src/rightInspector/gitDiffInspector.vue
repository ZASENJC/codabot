<template>
  <section
    class="gitDiffInspector"
    :class="{ splitMode: showSplitPane, isResizing: dirDock.isResizing.value }"
    aria-label="Git 变更与代码 Diff 审阅">
    <!-- 顶部摘要条：分支、统计、范围切换与刷新 -->
    <header class="gitSummaryBar">
      <div class="summaryLeft">
        <gitBranchPicker
          v-if="status?.isRepo"
          :directory="directory"
          :branch="status.branch || 'HEAD'"
          :ahead="status.ahead"
          :behind="status.behind"
          :tooltip="branchTooltip"
          variant="inspector"
          placement="bottom-start"
          :isGuidePreview="isGuidePreview"
          :beforeCheckout="beforeCheckout"
          @switched="onBranchSwitched" />
        <span v-else class="branchPill muted">
          <icon-git-branch :size="13" aria-hidden="true" />
          <span>Git</span>
        </span>
        <span v-if="status?.isRepo && status.entries.length" class="totalDiffStat tabularNums">
          <span class="addCount">+{{ status.totalAdded }}</span>
          <span class="delCount">-{{ status.totalRemoved }}</span>
        </span>
      </div>
      <div class="summaryRight">
        <div v-if="status?.isRepo" class="scopeSwitch" role="radiogroup" aria-label="变更范围筛选">
          <button
            v-for="opt in scopeOptions"
            :key="opt.id"
            type="button"
            class="scopeBtn"
            role="radio"
            :aria-checked="scope === opt.id"
            :class="{ active: scope === opt.id }"
            @click="setScope(opt.id)">
            {{ opt.label }}
          </button>
        </div>
        <button
          type="button"
          class="toolIconBtn"
          :disabled="loadingStatus"
          aria-label="刷新 Git 状态"
          title="刷新 Git 状态"
          @click="loadStatus(true)">
          <icon-refresh :size="14" :class="{ spin: loadingStatus }" aria-hidden="true" />
        </button>
        <button
          v-if="showSplitPane && status?.isRepo && filteredEntries.length"
          type="button"
          class="toolIconBtn"
          :class="{ active: !dirDock.dirCollapsed.value }"
          :aria-pressed="!dirDock.dirCollapsed.value"
          :aria-label="dirDock.dirCollapsed.value ? '展开右侧变更文件目录' : '收起右侧变更文件目录'"
          :title="dirDock.dirCollapsed.value ? '展开变更文件目录' : '收起变更文件目录'"
          @click="dirDock.toggleCollapsed">
          <icon-list :size="15" class="dirToggleIcon" aria-hidden="true" />
        </button>
      </div>
    </header>

    <div v-if="statusError" class="gitStateBox error" role="alert">
      <icon-alert-circle :size="20" aria-hidden="true" />
      <p class="stateTitle">{{ statusError }}</p>
      <actionButton variant="secondary" size="compact" @click="loadStatus(true)">重试</actionButton>
    </div>

    <div v-else-if="loadingStatus && !status" class="gitStateBox">
      <component :is="spinnerIcon" :size="18" class="spin" />
      <span>正在读取 Git 状态…</span>
    </div>

    <div v-else-if="status && !status.isRepo" class="gitStateBox">
      <icon-git-branch-deleted :size="26" stroke="1.4" aria-hidden="true" />
      <p class="stateTitle">{{ status.gitAvailable ? "当前目录不是 Git 仓库" : (status.reason || "未检测到 git 命令") }}</p>
      <p class="stateSub">打开包含 `.git` 的代码工程后，可在此直接审阅工作区与暂存区的行级 Diff。</p>
    </div>

    <div v-else-if="status && !filteredEntries.length" class="gitStateBox">
      <icon-checks :size="26" stroke="1.5" class="okIcon" aria-hidden="true" />
      <p class="stateTitle">{{ emptyEntriesTitle }}</p>
      <p class="stateSub">当工作区或 Agent 修改代码后，变更文件与行级 Diff 会实时汇总至此。</p>
    </div>

    <div v-else-if="status" ref="gitContentRef" class="gitContent">
      <!-- 选中文件的统一 Diff 卡片（宽屏在左，窄屏全幅展示） -->
      <div class="diffViewerPane">
        <div v-if="selectedEntry" class="diffCard">
          <div class="diffCardHead">
            <div class="diffHeadLeft">
              <div v-if="!showSplitPane" class="diffPickerWrap">
                <popoverPanel
                  v-model:visible="filePickerOpen"
                  trigger="click"
                  placement="bottom-start"
                  :offset="6"
                  :width="312"
                  :popperStyle="{ padding: '8px' }"
                  panelLabel="切换变更文件">
                  <template #reference>
                    <button
                      type="button"
                      class="diffFilePickerBtn"
                      :class="{ open: filePickerOpen }"
                      :aria-label="`切换变更文件，当前 ${selectedEntry.path}，共 ${filteredEntries.length} 个`"
                      :title="selectedEntry.oldPath ? `${selectedEntry.oldPath} → ${selectedEntry.path}` : selectedEntry.path">
                      <span class="statusBadge" :data-tone="gitEntryBadge(selectedEntry, scope).tone">
                        {{ gitEntryBadge(selectedEntry, scope).code }}
                      </span>
                      <span class="pickerFileName">{{ splitFilePath(selectedEntry.path).name }}</span>
                      <span class="pickerCount tabularNums">{{ filteredEntries.length }}</span>
                      <icon-chevron-down :size="13" class="pickerChevron" aria-hidden="true" />
                    </button>
                  </template>
                  <gitChangedList
                    inPopover
                    :entries="filteredEntries"
                    :selectedPath="selectedPath"
                    :scope="scope"
                    :truncated="status.truncated"
                    :readonly="isGuidePreview"
                    :busy="acting"
                    @act="actOnEntry"
                    @select="onSelectFromPopover"
                    @openFile="onOpenFileFromPopover" />
                </popoverPanel>
              </div>
              <template v-else>
                <span class="headStatusBadge" :data-tone="gitEntryBadge(selectedEntry, scope).tone">
                  {{ gitEntryBadge(selectedEntry, scope).code }}
                </span>
                <span
                  v-if="selectedEntry.oldPath"
                  class="diffHeadOld"
                  dir="ltr"
                  :title="`${selectedEntry.oldPath} → ${selectedEntry.path}`">
                  {{ selectedEntry.oldPath }} →
                </span>
                <span
                  class="diffHeadName"
                  :title="selectedEntry.oldPath ? `${selectedEntry.oldPath} → ${selectedEntry.path}` : selectedEntry.path">
                  {{ splitFilePath(selectedEntry.path).name }}
                </span>
                <span
                  v-if="splitFilePath(selectedEntry.path).dir"
                  class="diffHeadDir"
                  dir="ltr"
                  :title="selectedEntry.path">
                  {{ splitFilePath(selectedEntry.path).dir }}
                </span>
              </template>
            </div>
            <div class="diffHeadMeta">
              <span v-if="diffPayload && !diffPayload.binary" class="diffCounts tabularNums">
                <span class="addCount">+{{ diffPayload.added }}</span>
                <span class="delCount">-{{ diffPayload.removed }}</span>
              </span>
              <gitEntryActions
                v-if="!isGuidePreview"
                :entry="selectedEntry"
                :scope="scope"
                :disabled="acting"
                @act="actOnEntry" />
              <button
                v-if="selectedEntry.worktreeStatus !== 'D' && selectedEntry.indexStatus !== 'D'"
                type="button"
                class="toolIconBtn"
                aria-label="在文件页编辑"
                title="在「文件」页打开编辑"
                @click="emit('openFile', selectedEntry.path)">
                <icon-file-code :size="14" aria-hidden="true" />
              </button>
              <button
                v-if="diffPayload?.diff"
                type="button"
                class="toolIconBtn"
                aria-label="复制 Diff"
                title="复制 Diff"
                @click="copyCurrentDiff">
                <icon-copy :size="14" aria-hidden="true" />
              </button>
            </div>
          </div>

          <div v-if="loadingDiff" class="diffNotice">
            <component :is="spinnerIcon" :size="16" class="spin" />
            <span>正在加载差异…</span>
          </div>
          <div v-else-if="diffError" class="diffNotice error" role="alert">
            <span>{{ diffError }}</span>
          </div>
          <div v-else-if="diffPayload?.binary" class="diffNotice">
            <span>二进制文件变更，暂不展示文本行级差异。</span>
          </div>
          <div v-else-if="!displayItems.length" class="diffNotice">
            <span>{{ emptyDiffNotice }}</span>
          </div>
          <div v-else ref="diffScrollRef" class="diffScroll" data-harness-quote-root tabindex="0" :aria-label="`${selectedEntry.path} 代码变更`">
            <template v-for="item in displayItems" :key="item.key">
              <div v-if="item.kind === 'gap'" class="diffGapRow">
                <div class="diffGapGroup">
                  <button
                    v-if="item.expandable"
                    type="button"
                    class="diffGapBtn"
                    :title="`展开全部 ${item.count} 行未改动代码`"
                    @click="expandGapAll(item.id, item.count)">
                    +{{ item.count }} 行
                  </button>
                  <span v-else class="diffGapStatic">省略 {{ item.count }} 行</span>
                  <div v-if="item.expandable && item.count > 10 && item.position === 'between'" class="diffStepStack">
                    <button
                      type="button"
                      class="diffStepBtn"
                      title="向下展开 10 行"
                      aria-label="向下展开 10 行"
                      @click="expandGapStep(item.id, 'top', item.count)">
                      +10
                    </button>
                    <button
                      type="button"
                      class="diffStepBtn"
                      title="向上展开 10 行"
                      aria-label="向上展开 10 行"
                      @click="expandGapStep(item.id, 'bottom', item.count)">
                      +10
                    </button>
                  </div>
                  <button
                    v-else-if="item.expandable && item.count > 10"
                    type="button"
                    class="diffStepSingleBtn"
                    :title="item.position === 'top' ? '向上展开 10 行' : '向下展开 10 行'"
                    :aria-label="item.position === 'top' ? '向上展开 10 行' : '向下展开 10 行'"
                    @click="expandGapStep(item.id, item.position === 'top' ? 'bottom' : 'top', item.count)">
                    +10
                  </button>
                </div>
              </div>
              <div v-else class="diffCodeRow" :class="item.row.kind">
                <span class="lineNo tabularNums">{{ item.row.kind === "del" ? (item.row.oldLine ?? "") : (item.row.newLine ?? "") }}</span>
                <span class="lineText"><span v-if="item.row.kind !== 'context'" class="srOnly">{{ item.row.kind === "add" ? "新增：" : "删除：" }}</span><template v-for="(seg, segIdx) in item.row.segments" :key="segIdx"><mark v-if="seg.strong" :class="item.row.kind === 'add' ? 'markAdd' : 'markDel'">{{ seg.text }}</mark><template v-else>{{ seg.text }}</template></template><template v-if="!item.row.segments.length || (item.row.segments.length === 1 && item.row.segments[0]!.text === '')">&#8203;</template></span>
              </div>
            </template>
            <div v-if="diffPayload?.truncated" class="diffTruncatedFoot">
              差异内容较长，已截断至前 2500 行 / 512 KiB。
            </div>
          </div>
        </div>
      </div>

      <!-- 宽屏模式下右侧可拖拽调节宽度的变更文件目录（支持收起）；窄屏时收起至上方弹层 -->
      <template v-if="showSplitPane">
        <div
          class="dirResizer"
          :class="{ active: dirDock.isResizing.value, isCollapsed: dirDock.dirCollapsed.value }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整右侧变更文件目录宽度（双击恢复默认）"
          :aria-valuemin="dirDock.minDirWidth"
          :aria-valuemax="dirDock.maxDirWidth.value"
          :aria-valuenow="dirDock.dirWidth.value"
          :aria-hidden="dirDock.dirCollapsed.value || undefined"
          :tabindex="dirDock.dirCollapsed.value ? -1 : 0"
          title="拖拽调整目录宽度，双击恢复默认"
          @pointerdown="dirDock.onResizerPointerDown"
          @pointermove="dirDock.onResizerPointerMove"
          @pointerup="dirDock.finishResize"
          @pointercancel="dirDock.finishResize"
          @lostpointercapture="dirDock.finishResize()"
          @dblclick="dirDock.resetWidth"
          @keydown="dirDock.onResizerKeydown" />
        <aside
          ref="changedDockRef"
          class="changedDockWrap"
          :class="{ isCollapsed: dirDock.dirCollapsed.value }"
          :style="dirDock.dockStyle.value"
          :inert="dirDock.dirCollapsed.value || undefined"
          :aria-hidden="dirDock.dirCollapsed.value || undefined"
          aria-label="变更文件目录">
          <div class="changedDockInner">
            <gitChangedList
              :entries="filteredEntries"
              :selectedPath="selectedPath"
              :scope="scope"
              :truncated="status.truncated"
              :readonly="isGuidePreview"
              :busy="acting"
              @act="actOnEntry"
              @select="selectEntry"
              @openFile="emit('openFile', $event)" />
          </div>
        </aside>
      </template>
    </div>

    <!-- 有已暂存内容时才显示提交区 -->
    <form v-if="stagedCount && !isGuidePreview" class="commitArea" @submit.prevent="commitStaged">
      <pre v-if="commitError" class="commitError" role="alert">{{ commitError }}</pre>
      <div class="commitRow">
        <textInput
          v-model="commitMessage"
          class="commitInput"
          size="small"
          :maxlength="2000"
          :disabled="acting"
          placeholder="提交说明"
          aria-label="提交说明" />
        <actionButton
          variant="ink"
          size="small"
          nativeType="submit"
          :loading="committing"
          :disabled="acting || !commitMessage.trim()"
          :title="`提交 ${stagedCount}${status?.truncated ? '+' : ''} 个已暂存的文件到 ${status?.branch || 'HEAD'}`">
          提交 {{ stagedCount }}{{ status?.truncated ? "+" : "" }}
        </actionButton>
      </div>
    </form>

    <selectionQuoteMenu
      :root="diffScrollRef"
      :active="active !== false && !isGuidePreview"
      :contextKey="`${selectedPath}\0${scope}`"
      :describe="describeSelection"
      @quote="(item, done) => emit('quote', item, done)" />
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconChecks,
  IconChevronDown,
  IconCopy,
  IconFileCode,
  IconGitBranch,
  IconGitBranchDeleted,
  IconList,
  IconRefresh,
} from "@tabler/icons-vue";
import { splitFilePath } from "../format";
import {
  commitGitStaged,
  fetchGitDiff,
  fetchGitStatus,
  gitEntryBadge,
  isAbortError,
  parseUnifiedDiffHunks,
  runGitFileAction,
  type DiffCodeRow,
  type GitDiffPayload,
  type GitDiffScope,
  type GitFileAction,
  type GitStatusEntry,
  type GitStatusPayload,
} from "../gitApi";
import { useHost, type HarnessQuoteItem } from "../host";
import selectionQuoteMenu from "../rows/selectionQuoteMenu.vue";
import gitBranchPicker from "./gitBranchPicker.vue";
import gitChangedList from "./gitChangedList.vue";
import gitEntryActions from "./gitEntryActions.vue";
import { useDirDock } from "./useDirDock";

export type GitSummary = {
  isRepo: boolean;
  branch: string;
  changedCount?: number;
  prefix?: string;
  repoRoot?: string;
};

const scopeOptions: readonly { id: GitDiffScope; label: string }[] = [
  { id: "all", label: "全部" },
  { id: "staged", label: "暂存" },
  { id: "unstaged", label: "未暂存" },
];

const previewStatus: GitStatusPayload = {
  isRepo: true,
  gitAvailable: true,
  branch: "dev",
  upstream: "origin/dev",
  ahead: 1,
  behind: 0,
  detached: false,
  unborn: false,
  prefix: "",
  truncated: false,
  totalAdded: 38,
  totalRemoved: 6,
  entries: [
    {
      path: "crates/codaRuntime/src/routes/fetchModels.rs",
      indexStatus: " ",
      worktreeStatus: "M",
      staged: false,
      unstaged: true,
      untracked: false,
      conflicted: false,
      added: 38,
      removed: 6,
      binary: false,
    },
    {
      path: "packages/harness/src/harnessPage.vue",
      indexStatus: "M",
      worktreeStatus: " ",
      staged: true,
      unstaged: false,
      untracked: false,
      conflicted: false,
      added: 14,
      removed: 2,
      binary: false,
    },
  ],
};

const previewDiffText = `--- a/crates/codaRuntime/src/routes/fetchModels.rs
+++ b/crates/codaRuntime/src/routes/fetchModels.rs
@@ -41,4 +41,6 @@
 let inferred = compat::resolve(id);
-out.push(json!({ "id": id }));
+if let Some(cw) = compat::contextWindow(entry) {
+  model.insert("contextWindow".into(), json!(cw));
+}
 out.push(Value::Object(model));
`;

const {
  remote,
  useWorkspaceFiles,
  toast,
  confirmDialog,
  leaseClientId,
  components: { spinnerIcon, actionButton, popoverPanel, textInput },
} = useHost();

const props = defineProps<{
  directory: string;
  active?: boolean;
  maximized?: boolean;
  wideSplit?: boolean;
  isGuidePreview?: boolean;
  beforeCheckout?: () => Promise<boolean>;
  /** 放弃修改前核对有没有回合在跑；返回 false 表示已提示原因、不要继续。 */
  beforeDiscard?: () => boolean;
}>();

const emit = defineEmits<{
  openFile: [path: string];
  statusSummary: [summary: GitSummary];
  branchSwitched: [branch: string];
  /** 放弃修改或提交（钩子可能改写文件）之后，工作区文件可能已变。 */
  filesChanged: [];
  quote: [item: HarnessQuoteItem, done?: (accepted: boolean) => void];
}>();

const gitContentRef = ref<HTMLElement>();
const changedDockRef = ref<HTMLElement>();
const dirDock = useDirDock({ containerRef: gitContentRef, dockRef: changedDockRef, resizerWidth: 10 });

const status = ref<GitStatusPayload | null>(null);
const loadingStatus = ref(false);
const statusError = ref("");
const scope = ref<GitDiffScope>("all");
const selectedPath = ref<string | null>(null);
const filePickerOpen = ref(false);

const maxContextReadBytes = 512 * 1024;
type GapExpansion = { fromTop: number; fromBottom: number };
// 两处改动之间省略的未改动行。start / end 是新文件行号，加 offset 得到旧文件行号。
type DiffGap = { id: string; start: number; end: number; offset: number; position: "top" | "between" | "bottom" };
type DisplayDiffItem =
  | { kind: "gap"; key: string; id: string; count: number; position: "top" | "between" | "bottom"; expandable: boolean }
  | { kind: "code"; key: string; row: DiffCodeRow };

const diffPayload = ref<GitDiffPayload | null>(null);
const sourceLines = ref<string[] | null>(null);
const gapExpansions = ref<Record<string, GapExpansion>>({});
const loadingDiff = ref(false);
const diffError = ref("");
const diffScrollRef = ref<HTMLElement>();

let statusAbort: AbortController | undefined;
let diffAbort: AbortController | undefined;
let statusSeq = 0;
let diffSeq = 0;

const showSplitPane = computed(() => Boolean(props.maximized || props.wideSplit));

const filteredEntries = computed(() => {
  const list = status.value?.entries ?? [];
  if (scope.value === "staged") return list.filter(item => item.staged || item.conflicted);
  if (scope.value === "unstaged") return list.filter(item => item.unstaged || item.untracked || item.conflicted);
  return list;
});

const selectedEntry = computed(() =>
  filteredEntries.value.find(item => item.path === selectedPath.value) ?? null,
);

const parsedHunks = computed(() => (diffPayload.value?.diff ? parseUnifiedDiffHunks(diffPayload.value.diff) : []));

const canExpandContext = computed(() => {
  const entry = selectedEntry.value;
  if (!entry || !sourceLines.value) return false;
  if (entry.worktreeStatus === "D" || entry.indexStatus === "D") return false;
  // 仅查看暂存区且同文件同时存在未暂存改动时，工作区行号可能与暂存版本不一致，不展开工作区原文。
  if (scope.value === "staged" && entry.unstaged) return false;
  return true;
});

function expandGapStep(id: string, side: "top" | "bottom", remaining: number) {
  const step = Math.min(10, remaining);
  if (step <= 0) return;
  const current = gapExpansions.value[id] ?? { fromTop: 0, fromBottom: 0 };
  gapExpansions.value = {
    ...gapExpansions.value,
    [id]: side === "top"
      ? { ...current, fromTop: current.fromTop + step }
      : { ...current, fromBottom: current.fromBottom + step },
  };
}

function expandGapAll(id: string, remaining: number) {
  if (remaining <= 0) return;
  const current = gapExpansions.value[id] ?? { fromTop: 0, fromBottom: 0 };
  gapExpansions.value = {
    ...gapExpansions.value,
    [id]: { ...current, fromTop: current.fromTop + remaining },
  };
}

function pushContextSlice(out: DisplayDiffItem[], lines: readonly string[], startLine: number, endLine: number, offset: number, keyPrefix: string) {
  const safeStart = Math.max(1, startLine);
  const safeEnd = Math.min(lines.length, endLine);
  for (let lineNo = safeStart; lineNo <= safeEnd; lineNo++) {
    out.push({
      kind: "code",
      key: `${keyPrefix}-${lineNo}`,
      row: {
        kind: "context",
        newLine: lineNo,
        oldLine: lineNo + offset,
        segments: [{ text: lines[lineNo - 1] ?? "" }],
      },
    });
  }
}

const diffGaps = computed(() => {
  const gaps = new Map<string, DiffGap>();
  const add = (gap: DiffGap) => {
    if (gap.end >= gap.start) gaps.set(gap.id, gap);
  };
  const hunks = parsedHunks.value;
  let prevNewEnd = 0;
  let offset = 0;
  hunks.forEach((hunk, index) => {
    const firstNew = hunk.newCount > 0 ? hunk.newStart : (hunk.newStart > 0 ? hunk.newStart + 1 : 0);
    const firstOld = hunk.oldCount > 0 ? hunk.oldStart : hunk.oldStart + 1;
    add({ id: index ? `between-${index}` : "top", start: prevNewEnd + 1, end: firstNew - 1, offset: firstOld - firstNew, position: index ? "between" : "top" });
    const lastNew = hunk.newCount > 0 ? hunk.newStart + hunk.newCount - 1 : hunk.newStart;
    const lastOld = hunk.oldCount > 0 ? hunk.oldStart + hunk.oldCount - 1 : hunk.oldStart;
    if (lastNew > prevNewEnd) prevNewEnd = lastNew;
    offset = lastOld - lastNew;
  });
  if (canExpandContext.value && sourceLines.value && !diffPayload.value?.truncated && prevNewEnd > 0) {
    add({ id: "bottom", start: prevNewEnd + 1, end: sourceLines.value.length, offset, position: "bottom" });
  }
  return gaps;
});

const displayItems = computed<DisplayDiffItem[]>(() => {
  const lines = canExpandContext.value ? sourceLines.value : null;
  const items: DisplayDiffItem[] = [];

  const pushGap = (gap: DiffGap | undefined) => {
    if (!gap) return;
    const { id, start, end, offset, position } = gap;
    if (!lines) {
      items.push({ kind: "gap", key: `gap-${id}`, id, count: end - start + 1, position, expandable: false });
      return;
    }
    const exp = gapExpansions.value[id] ?? { fromTop: 0, fromBottom: 0 };
    const topEnd = Math.min(end, start + exp.fromTop - 1);
    if (exp.fromTop > 0) {
      pushContextSlice(items, lines, start, topEnd, offset, `exp-${id}-top`);
    }
    const remStart = start + exp.fromTop;
    const remEnd = end - exp.fromBottom;
    if (remStart <= remEnd) {
      items.push({
        kind: "gap",
        key: `gap-${id}`,
        id,
        count: remEnd - remStart + 1,
        position,
        expandable: true,
      });
    }
    if (exp.fromBottom > 0) {
      const botStart = Math.max(remStart, remEnd + 1);
      if (botStart <= end) {
        pushContextSlice(items, lines, botStart, end, offset, `exp-${id}-bot`);
      }
    }
  };

  parsedHunks.value.forEach((hunk, hIdx) => {
    pushGap(diffGaps.value.get(hIdx ? `between-${hIdx}` : "top"));
    hunk.rows.forEach((row, rIdx) => items.push({ kind: "code", key: `h${hIdx}-r${rIdx}`, row }));
  });
  pushGap(diffGaps.value.get("bottom"));
  return items;
});

// 选中的代码按整行引用：首行是路径与行号，含增删时保留 +/- 标记。
function describeSelection(range: Range) {
  const entry = selectedEntry.value;
  const box = diffScrollRef.value;
  if (!entry || !box) return;
  const rows = displayItems.value.flatMap((item, index) => {
    const text = box.children[index]?.querySelector(".lineText");
    if (item.kind !== "code" || !text || !range.intersectsNode(text)) return [];
    // 选到下一行开头时那一行没有选中内容，不算在内。
    const clipped = document.createRange();
    clipped.selectNodeContents(text);
    if (range.compareBoundaryPoints(Range.START_TO_START, clipped) > 0) clipped.setStart(range.startContainer, range.startOffset);
    if (range.compareBoundaryPoints(Range.END_TO_END, clipped) < 0) clipped.setEnd(range.endContainer, range.endOffset);
    return clipped.toString() ? [item.row] : [];
  });
  if (!rows.length) return;
  const kept = rows.filter(row => row.kind !== "del");
  const numbers = (kept.length ? kept.map(row => row.newLine) : rows.map(row => row.oldLine)).filter(line => line !== undefined);
  const lines = numbers.length > 1 ? `${numbers[0]}-${numbers.at(-1)}` : `${numbers[0]}`;
  const path = kept.length ? entry.path : entry.oldPath ?? entry.path;
  const marked = rows.some(row => row.kind !== "context");
  const code = rows.map(row => (marked ? { add: "+", del: "-", context: " " }[row.kind] : "") + rowText(row));
  return {
    text: [`${path}:${lines}${kept.length ? "" : "（已删除，旧文件行号）"}`, ...code].join("\n"),
    source: `引用自变更 ${splitFilePath(path).name}:${lines}`,
  };
}

const rowText = (row: DiffCodeRow) => row.segments.map(seg => seg.text).join("");

// 当前可见的第一行未改动或删除的代码。它们的旧文件行号在改动继续时不变，用来对回阅读位置。
function readingAnchor() {
  const box = diffScrollRef.value;
  if (!box?.scrollTop) return;
  const boxTop = box.getBoundingClientRect().top;
  for (const [index, item] of displayItems.value.entries()) {
    if (item.kind !== "code" || item.row.oldLine === undefined) continue;
    const top = (box.children[index]?.getBoundingClientRect().top ?? 0) - boxTop;
    if (top >= 0) return { line: item.row.oldLine, text: rowText(item.row), top };
  }
}

async function restoreReading(anchor: ReturnType<typeof readingAnchor>) {
  if (!anchor) return;
  await nextTick();
  const box = diffScrollRef.value;
  const index = displayItems.value.findIndex(item => item.kind === "code" && item.row.oldLine === anchor.line && rowText(item.row) === anchor.text);
  const row = index < 0 ? undefined : box?.children[index];
  if (box && row) box.scrollTop += row.getBoundingClientRect().top - box.getBoundingClientRect().top - anchor.top;
}

// 同一文件重读后有变化：已展开且仍未改动的行按旧文件行号与内容对到新的空隙里。
function replaceDiff(data: GitDiffPayload, lines: string[] | null) {
  const anchor = readingAnchor();
  const shown = new Map<number, string>();
  for (const gap of diffGaps.value.values()) {
    const exp = gapExpansions.value[gap.id];
    if (!exp || !sourceLines.value) continue;
    for (let line = gap.start; line <= gap.end; line++) {
      if (line < gap.start + exp.fromTop || line > gap.end - exp.fromBottom) shown.set(line + gap.offset, sourceLines.value[line - 1] ?? "");
    }
  }
  diffPayload.value = data;
  sourceLines.value = lines;
  const next: Record<string, GapExpansion> = {};
  if (shown.size && lines) {
    for (const { id, start, end, offset } of diffGaps.value.values()) {
      const kept = (line: number) => shown.has(line + offset) && shown.get(line + offset) === lines[line - 1];
      let fromTop = 0;
      while (start + fromTop <= end && kept(start + fromTop)) fromTop++;
      let fromBottom = 0;
      while (end - fromBottom >= start + fromTop && kept(end - fromBottom)) fromBottom++;
      if (fromTop || fromBottom) next[id] = { fromTop, fromBottom };
    }
  }
  gapExpansions.value = next;
  void restoreReading(anchor);
}

const branchTooltip = computed(() => {
  if (!status.value?.isRepo) return "";
  const parts = [`分支：${status.value.branch || "HEAD"}`];
  if (status.value.upstream) parts.push(`上游：${status.value.upstream}`);
  if (status.value.detached) parts.push("处于分离头指针状态");
  return parts.join("\n");
});

const emptyEntriesTitle = computed(() => {
  if (scope.value === "staged") return "暂存区没有已暂存改动";
  if (scope.value === "unstaged") return "工作区没有未暂存改动";
  return "工作区干净，暂无未提交改动";
});

const emptyDiffNotice = computed(() => {
  const entry = selectedEntry.value;
  if (entry?.oldPath && scope.value !== "unstaged") {
    return `已重命名（${entry.oldPath} → ${entry.path}），文件内容无文本差异。`;
  }
  return "当前筛选范围下该文件无文本差异。";
});

function emitSummary(payload: GitStatusPayload | null) {
  emit("statusSummary", {
    isRepo: Boolean(payload?.isRepo),
    branch: payload?.branch || "",
    changedCount: payload ? (payload.summaryOnly ? undefined : payload.entries.length) : 0,
    prefix: payload?.prefix,
    repoRoot: payload?.repoRoot,
  });
}

async function loadSourceLines(dir: string, path: string, signal: AbortSignal): Promise<string[] | null> {
  const entry = filteredEntries.value.find(item => item.path === path);
  if (entry && (entry.worktreeStatus === "D" || entry.indexStatus === "D" || entry.binary)) return null;
  try {
    const text = await useWorkspaceFiles(dir).readText(path, maxContextReadBytes, signal);
    if (text.includes("\0")) return null;
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    if (lines.length > 1 && lines.at(-1) === "") lines.pop();
    return lines;
  } catch {
    return null;
  }
}

async function loadDiffFor(path: string | null) {
  diffAbort?.abort();
  diffError.value = "";
  // 正在看的文件重读时不显示加载占位，内容没变就不动，变了保留阅读位置与仍有效的展开。
  const shown = diffPayload.value;
  const quiet = Boolean(shown && shown.path === path && shown.scope === scope.value);
  if (!quiet) gapExpansions.value = {};
  if (!path || !props.directory) {
    diffPayload.value = null;
    sourceLines.value = null;
    loadingDiff.value = false;
    return;
  }
  if (props.isGuidePreview) {
    diffPayload.value = {
      path,
      scope: scope.value,
      untracked: false,
      binary: false,
      truncated: false,
      added: 3,
      removed: 1,
      diff: previewDiffText,
    };
    sourceLines.value = null;
    loadingDiff.value = false;
    return;
  }
  const dir = props.directory;
  const currentScope = scope.value;
  const entry = filteredEntries.value.find(item => item.path === path);
  const oldPath = currentScope !== "unstaged" ? (entry?.oldPath || undefined) : undefined;
  const controller = new AbortController();
  diffAbort = controller;
  const seq = ++diffSeq;
  loadingDiff.value = !quiet;
  try {
    const [data, fileLines] = await Promise.all([
      fetchGitDiff(dir, path, currentScope, controller.signal, oldPath),
      loadSourceLines(dir, path, controller.signal),
    ]);
    if (seq !== diffSeq || dir !== props.directory || path !== selectedPath.value) return;
    const lines = data.binary ? null : fileLines;
    if (!quiet) {
      diffPayload.value = data;
      sourceLines.value = lines;
    } else if (JSON.stringify(data) !== JSON.stringify(diffPayload.value) || lines?.join("\n") !== sourceLines.value?.join("\n")) {
      replaceDiff(data, lines);
    }
  } catch (error) {
    if (isAbortError(error) || seq !== diffSeq || dir !== props.directory) return;
    diffError.value = error instanceof Error ? error.message : "读取 Diff 失败";
    diffPayload.value = null;
    sourceLines.value = null;
  } finally {
    if (seq === diffSeq) loadingDiff.value = false;
  }
}

async function loadStatus(reloadDiff = false) {
  const dir = props.directory;
  if (!dir) {
    status.value = null;
    selectedPath.value = null;
    diffPayload.value = null;
    emitSummary(null);
    return;
  }
  if (props.isGuidePreview) {
    status.value = previewStatus;
    emitSummary(previewStatus);
    selectedPath.value = previewStatus.entries[0]?.path ?? null;
    await loadDiffFor(selectedPath.value);
    return;
  }
  statusAbort?.abort();
  const controller = new AbortController();
  statusAbort = controller;
  const seq = ++statusSeq;
  loadingStatus.value = true;
  statusError.value = "";
  try {
    const data = await fetchGitStatus(dir, controller.signal);
    if (seq !== statusSeq || dir !== props.directory) return;
    status.value = data;
    emitSummary(data);
    const list = filteredEntries.value;
    if (!list.length) {
      selectedPath.value = null;
      diffPayload.value = null;
    } else if (!selectedPath.value || !list.some(item => item.path === selectedPath.value)) {
      selectedPath.value = list[0]!.path;
      await loadDiffFor(selectedPath.value);
    } else if (reloadDiff) {
      await loadDiffFor(selectedPath.value);
    }
  } catch (error) {
    if (isAbortError(error) || seq !== statusSeq || dir !== props.directory) return;
    statusError.value = error instanceof Error ? error.message : "读取 Git 状态失败";
    emitSummary(null);
  } finally {
    if (seq === statusSeq) loadingStatus.value = false;
  }
}

function selectEntry(path: string) {
  if (selectedPath.value === path && diffPayload.value?.path === path) return;
  selectedPath.value = path;
  void loadDiffFor(path);
}

function onSelectFromPopover(path: string) {
  filePickerOpen.value = false;
  selectEntry(path);
}

function onOpenFileFromPopover(path: string) {
  filePickerOpen.value = false;
  emit("openFile", path);
}

function onBranchSwitched(branch: string) {
  emit("branchSwitched", branch);
  void loadStatus(true);
}

const acting = ref(false);
const committing = ref(false);
const commitError = ref("");
const commitDrafts = reactive(new Map<string, string>());
const commitMessage = computed({
  get: () => commitDrafts.get(props.directory) ?? "",
  set: value => void commitDrafts.set(props.directory, value),
});
const stagedCount = computed(() => status.value?.entries.filter(entry => entry.staged).length ?? 0);

function discardPrompt(entry: GitStatusEntry) {
  const name = entry.path;
  if (entry.untracked) return { title: "删除新文件", confirm: "删除", text: `「${name}」是还没加入 Git 的新文件，放弃它就是删除这个文件。会尽量移到系统回收站；没有可用的回收站时直接删除，无法恢复。` };
  const base = entry.staged ? "已暂存的内容" : "上次提交的内容";
  if (entry.worktreeStatus === "D") return { title: "放弃修改", confirm: "恢复文件", text: `「${name}」已从磁盘删除，放弃这处修改会按${base}恢复它。` };
  return { title: "放弃修改", confirm: "放弃修改", text: `「${name}」会恢复成${base}，未暂存的修改将丢失，无法恢复。` };
}

async function actOnEntry(action: GitFileAction, entry: GitStatusEntry) {
  const dir = props.directory;
  if (!dir || acting.value) return;
  acting.value = true;
  try {
    if (action === "discard") {
      if (props.beforeDiscard && !props.beforeDiscard()) return;
      const prompt = discardPrompt(entry);
      const confirmed = await confirmDialog
        .confirm(prompt.text, prompt.title, { type: "warning", confirmButtonText: prompt.confirm, cancelButtonText: "取消" })
        .catch(() => null);
      // 确认期间可能有新回合开始或切了工程。
      if (!confirmed || dir !== props.directory || (props.beforeDiscard && !props.beforeDiscard())) return;
    }
    const result = await runGitFileAction(dir, action, entry, leaseClientId?.());
    if (action === "discard") toast.success(entry.untracked ? (result.trashed ? "已删除，通常可在回收站找回" : "已删除") : "已放弃修改");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "处理 Git 改动失败");
  } finally {
    acting.value = false;
  }
  if (dir !== props.directory) return;
  if (action === "discard") emit("filesChanged");
  void loadStatus(true);
}

async function commitStaged() {
  const dir = props.directory;
  const message = commitMessage.value.trim();
  if (!dir || !message || acting.value) return;
  acting.value = true;
  committing.value = true;
  commitError.value = "";
  try {
    const { commit } = await commitGitStaged(dir, message, status.value?.stagedRevision ?? "", leaseClientId?.());
    commitDrafts.delete(dir);
    toast.success(commit ? `已提交 ${commit}` : "已提交");
  } catch (error) {
    if (dir === props.directory) commitError.value = error instanceof Error ? error.message : "提交失败";
  } finally {
    acting.value = false;
    committing.value = false;
  }
  if (dir !== props.directory) return;
  emit("filesChanged");
  void loadStatus(true);
}

function setScope(nextScope: GitDiffScope) {
  if (scope.value === nextScope) return;
  scope.value = nextScope;
  const list = filteredEntries.value;
  if (!list.length) {
    selectedPath.value = null;
    diffPayload.value = null;
    return;
  }
  if (!selectedPath.value || !list.some(item => item.path === selectedPath.value)) {
    selectedPath.value = list[0]!.path;
  }
  void loadDiffFor(selectedPath.value);
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

async function copyCurrentDiff() {
  const text = diffPayload.value?.diff;
  if (!text) return;
  try {
    if (isLinuxWindow && remote?.writeClipboard) await remote.writeClipboard(text);
    else await navigator.clipboard.writeText(text);
    toast.success("已复制 Diff 内容");
  } catch {
    toast.error("复制失败，请手动选中复制");
  }
}

watch(
  () => props.directory,
  () => {
    statusAbort?.abort();
    diffAbort?.abort();
    statusSeq++;
    diffSeq++;
    loadingStatus.value = false;
    loadingDiff.value = false;
    statusError.value = "";
    diffError.value = "";
    commitError.value = "";
    filePickerOpen.value = false;
    selectedPath.value = null;
    diffPayload.value = null;
    sourceLines.value = null;
    gapExpansions.value = {};
    status.value = null;
    if (props.active || props.isGuidePreview) {
      void loadStatus(true);
    }
  },
  { immediate: true },
);

watch(
  () => props.active,
  isActive => {
    if (!isActive) {
      filePickerOpen.value = false;
      return;
    }
    if (props.directory) {
      void loadStatus(true);
    }
  },
);

watch(showSplitPane, wide => {
  if (wide) filePickerOpen.value = false;
});

onBeforeUnmount(() => {
  statusAbort?.abort();
  diffAbort?.abort();
});

defineExpose({
  refresh: () => loadStatus(true),
});
</script>

<style scoped lang="scss">
.gitDiffInspector {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  overflow: hidden;

  .gitSummaryBar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace10) var(--uiSpace8);

    .summaryLeft,
    .summaryRight {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
    }

    .summaryLeft {
      flex: 1;
    }

    .branchPill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      max-width: 180px;
      height: 24px;
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      font-weight: 500;

      &.muted { color: var(--uiTextTertiary); }

      .branchName {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .syncDelta {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
      }
    }

    .totalDiffStat {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex-shrink: 0;
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      font-weight: 600;
    }

    .scopeSwitch {
      display: inline-flex;
      align-items: center;
      padding: 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      -webkit-user-select: none;
      user-select: none;

      .scopeBtn {
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &.active {
          background: var(--uiBgElevated);
          color: var(--uiTextPrimary);
          box-shadow: none;
        }
      }
    }
  }

  .commitArea {
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10) var(--uiSpace10);

    .commitError {
      max-height: 140px;
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace10);
      overflow: auto;
      border-radius: var(--uiRadiusSm);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .commitRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
    }

    .commitInput {
      flex: 1;
      min-width: 0;
    }
  }

  .gitStateBox {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace24);
    color: var(--uiTextSecondary);
    text-align: center;

    &.error { color: var(--uiDangerText); }
    .okIcon { color: var(--uiSuccessIcon); }
    .stateTitle { margin: 0; color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 600; }
    .stateSub { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); line-height: var(--uiLineCaption); max-width: 280px; }
  }

  .gitContent {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace10);
    min-height: 0;
    padding: 0 var(--uiSpace10) var(--uiSpace10);
    overflow: hidden;
  }

  &.splitMode .gitContent {
    flex-direction: row;
    gap: 0;

    .diffViewerPane {
      flex: 1 1 auto;
    }

    .dirResizer {
      position: relative;
      flex: 0 0 10px;
      width: 10px;
      cursor: col-resize;
      touch-action: none;
      transition:
        width var(--uiDurationSlow) var(--uiEaseOutExpo),
        flex-basis var(--uiDurationSlow) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseStandard);

      &::after {
        position: absolute;
        top: 50%;
        left: 50%;
        width: 3px;
        height: 32px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiTextTertiary);
        opacity: 0;
        transform: translate(-50%, -50%) scaleY(0.7);
        transition:
          opacity var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationFast) var(--uiEaseStandard),
          background-color var(--uiDurationFast) var(--uiEaseStandard);
        content: "";
      }

      &:hover::after,
      &:focus-visible::after,
      &.active::after {
        opacity: 0.72;
        transform: translate(-50%, -50%) scaleY(1);
      }

      &.active::after {
        opacity: 1;
        background: var(--uiAccent);
      }

      &:focus-visible { outline: none; }

      &.isCollapsed {
        flex-basis: 0;
        width: 0;
        opacity: 0;
        pointer-events: none;
      }
    }

    .changedDockWrap {
      flex: 0 0 auto;
      width: var(--dirDockWidth, 236px);
      min-width: 0;
      min-height: 0;
      overflow: hidden;
      transition:
        width var(--uiDurationSlow) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseStandard);

      &.isCollapsed {
        width: 0 !important;
        opacity: 0;
        pointer-events: none;
      }

      .changedDockInner {
        width: var(--dirDockWidth, 236px);
        height: 100%;
        min-height: 0;
      }
    }
  }

  &.isResizing {
    -webkit-user-select: none;
    user-select: none;

    .gitContent .dirResizer,
    .gitContent .changedDockWrap {
      transition: none;
    }
  }

  .diffViewerPane {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    overflow: hidden;

    .diffCard {
      display: flex;
      flex: 1;
      flex-direction: column;
      min-width: 0;
      min-height: 0;
      overflow: hidden;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgNode);
      box-shadow: none;

      .diffCardHead {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        flex-shrink: 0;
        padding: var(--uiSpace6) var(--uiSpace10);
        background: var(--uiFillSubtle);

        .diffHeadLeft {
          display: flex;
          flex: 1;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;

          .diffPickerWrap {
            display: flex;
            align-items: center;
            min-width: 0;
            max-width: 100%;

            :deep(.popoverTrigger) {
              min-width: 0;
              max-width: 100%;
            }
          }

          .diffFilePickerBtn {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace6);
            min-width: 0;
            max-width: 100%;
            height: 26px;
            padding: 0 var(--uiSpace8) 0 var(--uiSpace4);
            border: 0;
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontCaption);
            cursor: pointer;
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover { background: var(--uiFillStrong); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); }
            &.open {
              background: var(--uiFillStrong);

              .pickerChevron { transform: rotate(180deg); }
            }

            .statusBadge {
              display: inline-grid;
              place-items: center;
              flex-shrink: 0;
              width: 17px;
              height: 17px;
              border-radius: 4px;
              font-family: var(--uiFontMono);
              font-size: var(--uiFontCaption);
              font-weight: 600;

              &[data-tone="add"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
              &[data-tone="mod"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
              &[data-tone="del"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
              &[data-tone="ren"] { background: var(--uiInfoTint); color: var(--uiInfoText); }
              &[data-tone="err"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
            }

            .pickerFileName {
              flex: 1;
              min-width: 0;
              overflow: hidden;
              font-family: var(--uiFontMono);
              font-weight: 500;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .pickerCount {
              flex-shrink: 0;
              padding: 0 var(--uiSpace4);
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillSubtle);
              color: var(--uiTextSecondary);
              font-size: 11px;
              font-weight: 600;
              line-height: 16px;
            }

            .pickerChevron {
              flex-shrink: 0;
              color: var(--uiTextSecondary);
              transition: transform var(--uiDurationFast) var(--uiEaseStandard);
            }
          }

          .headStatusBadge {
            display: inline-grid;
            place-items: center;
            flex-shrink: 0;
            width: 17px;
            height: 17px;
            border-radius: 4px;
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);
            font-weight: 600;

            &[data-tone="add"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
            &[data-tone="mod"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
            &[data-tone="del"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
            &[data-tone="ren"] { background: var(--uiInfoTint); color: var(--uiInfoText); }
            &[data-tone="err"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
          }

          .diffHeadName {
            flex-shrink: 0;
            max-width: 65%;
            overflow: hidden;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBodySm);
            font-weight: 600;
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .diffHeadOld,
          .diffHeadDir {
            min-width: 0;
            overflow: hidden;
            color: var(--uiTextTertiary);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .diffHeadOld {
            max-width: 32%;
          }
        }

        .diffHeadMeta {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;

          .diffCounts {
            display: inline-flex;
            gap: var(--uiSpace6);
            margin-right: var(--uiSpace4);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);
            font-weight: 600;
          }
        }
      }

      .diffNotice {
        display: flex;
        flex: 1;
        align-items: center;
        justify-content: center;
        gap: var(--uiSpace8);
        padding: var(--uiSpace20);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);

        &.error { color: var(--uiDangerText); }
      }

      .diffScroll {
        flex: 1;
        min-height: 0;
        padding: var(--uiSpace8) 0;
        overflow-y: auto;
        overflow-x: hidden;
        overscroll-behavior: contain;
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: 20px;
        font-variant-numeric: tabular-nums slashed-zero;

        &:focus-visible { outline: none; }

        .diffGapRow {
          position: relative;
          display: flex;
          align-items: center;
          justify-content: center;
          margin: var(--uiSpace8) 0;
          padding: 0 var(--uiSpace12);
          -webkit-user-select: none;
          user-select: none;

          &:first-child { margin-top: var(--uiSpace2); }
          &:last-child { margin-bottom: var(--uiSpace2); }

          &::before {
            position: absolute;
            top: 50%;
            right: 0;
            left: 0;
            height: 1px;
            background: var(--uiBorderSubtle);
            content: "";
          }

          .diffGapGroup {
            position: relative;
            z-index: 1;
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            padding: 0 var(--uiSpace6);
            background: var(--uiBgNode);
          }

          .diffGapBtn,
          .diffGapStatic {
            display: inline-flex;
            align-items: center;
            justify-content: center;
            height: 24px;
            padding: 0 var(--uiSpace12);
            border: 0;
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillSubtle);
            color: var(--uiTextSecondary);
            font-family: var(--uiFontSans);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            line-height: 1;
            white-space: nowrap;
          }

          .diffGapBtn {
            cursor: pointer;
            transition:
              background-color var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          }

          .diffStepStack {
            display: flex;
            flex-direction: column;
            gap: 2px;
          }

          .diffStepBtn,
          .diffStepSingleBtn {
            display: inline-flex;
            align-items: center;
            justify-content: center;
            border: 0;
            border-radius: 5px;
            background: var(--uiFillSubtle);
            color: var(--uiTextSecondary);
            font-family: var(--uiFontMono);
            font-size: 11px;
            font-weight: 500;
            line-height: 1;
            cursor: pointer;
            transition:
              background-color var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          }

          .diffStepBtn {
            min-width: 34px;
            height: 18px;
            padding: 0 var(--uiSpace6);
          }

          .diffStepSingleBtn {
            min-width: 36px;
            height: 24px;
            padding: 0 var(--uiSpace8);
            border-radius: var(--uiRadiusSm);
          }
        }

        .diffCodeRow {
          display: flex;
          align-items: flex-start;
          width: 100%;
          min-width: 0;
          box-sizing: border-box;
          padding: 1px var(--uiSpace12) 1px var(--uiSpace8);

          &.add {
            background: var(--uiDiffAddTint);
            color: var(--uiDiffAddText);

            .lineNo {
              color: var(--uiDiffAddText);
              opacity: 0.68;
            }
          }

          &.del {
            background: var(--uiDiffDelTint);
            color: var(--uiDiffDelText);

            .lineNo {
              color: var(--uiDiffDelText);
              opacity: 0.68;
            }
          }

          &.context {
            color: var(--uiTextPrimary);
          }

          .lineNo {
            flex-shrink: 0;
            min-width: 44px;
            box-sizing: border-box;
            padding-right: var(--uiSpace10);
            color: var(--uiTextTertiary);
            text-align: right;
            opacity: 0.68;
            -webkit-user-select: none;
            user-select: none;
          }

          .lineText {
            flex: 1;
            min-width: 0;
            white-space: pre-wrap;
            overflow-wrap: anywhere;
            word-break: break-word;
            tab-size: 2;

            .srOnly {
              position: absolute;
              width: 1px;
              height: 1px;
              overflow: hidden;
              clip-path: inset(50%);
              white-space: nowrap;
            }

            mark {
              padding: 0 1px;
              border-radius: 3px;
              color: inherit;
              -webkit-box-decoration-break: clone;
              box-decoration-break: clone;

              &.markAdd { background: var(--uiDiffAddStrong); }
              &.markDel { background: var(--uiDiffDelStrong); }
            }
          }
        }

        .diffTruncatedFoot {
          padding: var(--uiSpace8) var(--uiSpace12);
          color: var(--uiTextTertiary);
          font-family: var(--uiFontSans);
          font-size: var(--uiFontCaption);
        }
      }
    }
  }

  .addCount { color: var(--uiDiffAddText); }
  .delCount { color: var(--uiDiffDelText); }

  .toolIconBtn {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
    &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  }

  .dirToggleIcon { transform: scaleX(-1); }

  .tabularNums { font-variant-numeric: tabular-nums; }
  .spin { animation: harnessGitSpin 0.9s linear infinite; }
}

@keyframes harnessGitSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .gitDiffInspector {
    .gitContent .dirResizer,
    .gitContent .changedDockWrap { transition: none; }
    .spin { animation: none; }
  }
}
</style>

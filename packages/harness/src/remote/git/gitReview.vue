<template>
  <modalDialog :modelValue="Boolean(request)" title="审阅 Git 改动" width="900px" :closeOnClickModal="false" @update:modelValue="(value: boolean) => { if (!value) close(); }">
    <div class="review">
      <header class="head">
        <div class="headInfo">
          <span class="root" dir="ltr" :title="status?.root ?? request?.path">{{ status?.root ?? request?.path }}</span>
          <span v-if="status" class="branch" dir="ltr">{{ branchText }}</span>
        </div>
        <button type="button" class="chip" :disabled="loading" @click="refresh">{{ loading ? "读取中…" : "刷新" }}</button>
      </header>

      <p v-if="error" class="notice" role="alert">{{ error }}</p>
      <p v-else-if="status?.truncated" class="notice" role="status">改动过多，仅显示前 {{ status.entries.length }} 项。</p>

      <div v-if="status" class="body">
        <nav class="list" aria-label="改动文件">
          <p v-if="!status.entries.length" class="empty">工作树干净，没有改动。</p>
          <section v-for="group in visibleGroups" :key="group.id" class="group">
            <h3 class="groupTitle">{{ group.title }}<span class="groupCount">{{ group.rows.length }}</span></h3>
            <button v-for="row in group.rows" :key="row.key" type="button" class="row" :class="{ active: row.key === selectedKey }" @click="select(row)">
              <span class="letter" :data-letter="row.letter" :title="letterTitle(row.letter)">{{ row.letter }}</span>
              <span class="path" dir="ltr" :title="rowTitle(row)">
                <span v-if="row.entry.origPath" class="orig">{{ row.entry.origPath }} → </span>{{ row.entry.path }}
              </span>
              <span class="counts" dir="ltr">{{ countText(row.counts) }}</span>
            </button>
          </section>
        </nav>

        <section class="viewer" aria-label="差异内容">
          <p v-if="!selected" class="empty">选择左侧文件查看差异。</p>
          <p v-else-if="diffLoading" class="empty">读取差异…</p>
          <p v-else-if="diffError" class="notice" role="alert">{{ diffError }}</p>
          <template v-else-if="diff">
            <p v-if="diff.binary" class="empty">二进制文件，无法展示差异</p>
            <p v-else-if="!rendered.lines.length" class="empty">没有可展示的文本差异（可能仅修改了文件权限）。</p>
            <pre v-else class="diffText" dir="ltr"><span v-for="(line, index) in rendered.lines" :key="index" class="dl" :data-kind="line.kind">{{ line.text }}</span></pre>
            <p v-if="diff.truncated" class="foot">差异超过 512 KiB，已截断；请在远端用 git 查看完整内容。</p>
            <p v-if="rendered.clipped" class="foot">差异行数过多，仅显示前 {{ diffLinesMax }} 行。</p>
          </template>
        </section>
      </div>
      <p v-else-if="loading" class="empty">正在读取远端仓库状态…</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="close">关闭</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import type { HarnessRemoteGitDiff, HarnessRemoteGitStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { getGitDiff, getGitStatus, gitErrorText } from "./gitApi";
import { classifyDiff, countText, diffLinesMax, groupEntries, letterTitle, type GitRow } from "./gitDiffText";
import { onGitReviewRequest, type GitReviewRequest } from "./gitEntry";

// 远端 git 审阅窗口（只读）：左侧按分组列出改动文件，右侧以纯文本展示所选文件的统一差异。
const { components: { modalDialog, actionButton } } = useHost();

const request = ref<GitReviewRequest | null>(null);
const status = ref<HarnessRemoteGitStatus | null>(null);
const loading = ref(false);
const error = ref("");
const selected = ref<GitRow | null>(null);
const diff = ref<HarnessRemoteGitDiff | null>(null);
const diffLoading = ref(false);
const diffError = ref("");
// 过期响应保护：每次刷新或切换文件递增，旧请求返回后丢弃。
let statusTurn = 0;
let diffTurn = 0;
let unregister: (() => void) | undefined;

const selectedKey = computed(() => selected.value?.key ?? "");
const groups = computed(() => groupEntries(status.value?.entries ?? []));
const visibleGroups = computed(() => [
  { id: "staged", title: "已暂存", rows: groups.value.staged },
  { id: "unstaged", title: "未暂存", rows: groups.value.unstaged },
  { id: "untracked", title: "未跟踪", rows: groups.value.untracked },
].filter(group => group.rows.length));
const rendered = computed(() => classifyDiff(diff.value?.text ?? ""));

const branchText = computed(() => {
  const current = status.value;
  if (!current) return "";
  const name = current.detached ? `分离的 HEAD${current.head ? `（${current.head}）` : ""}` : (current.branch ?? "（尚无提交）");
  const parts = [name];
  if (current.upstream) parts.push(`↔ ${current.upstream}`, `↑${current.ahead ?? 0} ↓${current.behind ?? 0}`);
  else if (!current.detached) parts.push("无上游");
  return parts.join("  ");
});

const rowTitle = (row: GitRow) => (row.entry.origPath ? `${row.entry.origPath} → ${row.entry.path}` : row.entry.path);

async function refresh() {
  const current = request.value;
  if (!current) return;
  const turn = ++statusTurn;
  loading.value = true;
  error.value = "";
  try {
    const result = await getGitStatus(current.hostId, current.path);
    if (turn !== statusTurn) return;
    status.value = result;
    keepSelection();
  } catch (failure) {
    if (turn !== statusTurn) return;
    status.value = null;
    clearSelection();
    error.value = gitErrorText(failure, "读取远端 Git 状态失败");
  } finally {
    if (turn === statusTurn) loading.value = false;
  }
}

/** 刷新后若所选文件仍在列表中则重新读取其差异，否则清空选择。 */
function keepSelection() {
  const key = selected.value?.key;
  const all = Object.values(groups.value).flat();
  const same = key ? all.find(row => row.key === key) : undefined;
  if (same) void select(same);
  else clearSelection();
}

function clearSelection() {
  diffTurn++;
  selected.value = null;
  diff.value = null;
  diffError.value = "";
  diffLoading.value = false;
}

async function select(row: GitRow) {
  const current = status.value;
  if (!current || !request.value) return;
  const turn = ++diffTurn;
  selected.value = row;
  diff.value = null;
  diffError.value = "";
  diffLoading.value = true;
  try {
    const result = await getGitDiff(request.value.hostId, {
      path: current.root,
      file: row.entry.path,
      ...(row.group === "staged" && row.entry.origPath ? { origPath: row.entry.origPath } : {}),
      staged: row.group === "staged",
      untracked: row.group === "untracked",
    });
    if (turn === diffTurn) diff.value = result;
  } catch (failure) {
    if (turn === diffTurn) diffError.value = gitErrorText(failure, "读取差异失败");
  } finally {
    if (turn === diffTurn) diffLoading.value = false;
  }
}

function close() {
  statusTurn++;
  clearSelection();
  request.value = null;
  status.value = null;
  error.value = "";
  loading.value = false;
}

onMounted(() => {
  unregister = onGitReviewRequest(next => {
    close();
    request.value = next;
    void refresh();
  });
});
onBeforeUnmount(() => unregister?.());
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

.review {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.headInfo {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
}

.root {
  overflow: hidden;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontBodySm);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.branch { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
.chip { @include chipButton; }
.notice { @include noticeBox("Warning"); margin: 0; }
.empty { margin: var(--uiSpace16) 0; color: var(--uiTextSecondary); text-align: center; font-size: var(--uiFontBodySm); }
.foot { margin: var(--uiSpace4) 0 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }

.body {
  display: grid;
  grid-template-columns: minmax(220px, 300px) minmax(0, 1fr);
  gap: var(--uiSpace8);
  height: 56vh;
  min-height: 260px;
}

.list,
.viewer {
  min-width: 0;
  overflow: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
}

.list { display: flex; flex-direction: column; padding: var(--uiSpace4); }
.viewer { padding: var(--uiSpace6); }

.groupTitle {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: var(--uiSpace6) var(--uiSpace6) var(--uiSpace2);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: normal;
}

.groupCount { padding: 0 var(--uiSpace4); border-radius: var(--uiRadiusFull); background: var(--uiFillDefault); }

.row {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  width: 100%;
  padding: var(--uiSpace4) var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &.active { background: var(--uiFillDefault); font-weight: 600; }
}

.letter {
  flex: 0 0 16px;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-align: center;

  &[data-letter="A"], &[data-letter="?"] { color: var(--uiDiffAddText); }
  &[data-letter="D"], &[data-letter="U"] { color: var(--uiDiffDelText); }
}

.path {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orig { color: var(--uiTextTertiary); }
.counts { flex-shrink: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }

.diffText {
  min-width: max-content;
  margin: 0;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}

.dl {
  display: block;
  min-height: 1.5em;
  line-height: 1.5;
  white-space: pre;

  &[data-kind="add"] { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
  &[data-kind="del"] { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
  &[data-kind="hunk"] { color: var(--uiBrandText, var(--uiTextSecondary)); background: var(--uiBrandContainer); }
  &[data-kind="meta"] { color: var(--uiTextTertiary); }
}
</style>

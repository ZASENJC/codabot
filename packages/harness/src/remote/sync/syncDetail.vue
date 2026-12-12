<template>
  <modalDialog
    :modelValue="Boolean(status)"
    :title="`同步详情 · ${status?.hostAlias ?? ''}:${status?.binding.remotePath ?? ''}`"
    width="640px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) store.detail.value = null; }">
    <div v-if="status && tab" class="detail">
      <div class="tabs" role="tablist" aria-label="同步详情">
        <button v-for="item in tabs" :key="item.key" type="button" role="tab" class="tabItem" :class="{ active: tab === item.key }" :aria-selected="tab === item.key" @click="switchTab(item.key)">
          {{ item.label }}<span v-if="item.count" class="tabCount">{{ item.count }}</span>
        </button>
      </div>
      <p v-if="loadError" class="notice" role="status">{{ loadError }}</p>

      <section v-else-if="tab === 'push'" class="pane">
        <div class="paneHead">
          <p class="paneHint">本机改动不会自动推到远端。点「推回远端」时先把远端改动同步到本机、检查冲突，再推回。</p>
          <button type="button" class="chip primary" :disabled="Boolean(busy) || !pending?.pushes.length" @click="pushBack">推回远端</button>
        </div>
        <ul v-if="pending?.pushes.length" class="rows">
          <li v-for="item in pending.pushes" :key="item.relPath" class="rowBlock">
            <button type="button" class="rowMain" @click="toggleDiff('push', item.relPath)">
              <span class="kindTag" :data-kind="item.kind">{{ kindTexts[item.kind] }}</span>
              <span class="rowPath" dir="ltr">{{ item.relPath }}</span>
              <span class="rowMeta">{{ item.size !== undefined ? formatBytes(item.size) : "" }} {{ formatTime(item.at) }}</span>
            </button>
            <diffView v-if="openKey === `push:${item.relPath}` && diff" :diff="diff" />
            <p v-else-if="openKey === `push:${item.relPath}` && diffBusy" class="paneHint">读取对比…</p>
          </li>
        </ul>
        <p v-else class="empty">没有待推回的本机改动。</p>
        <p v-if="pending?.truncated" class="paneHint">列表已截断，仅显示前一部分。</p>
      </section>

      <section v-else-if="tab === 'review'" class="pane">
        <div class="paneHead">
          <p class="paneHint">远端改动了可执行配置或 Agent 指令文件；确认前本机构建和 Agent 会提示风险。</p>
          <button type="button" class="chip primary" :disabled="Boolean(busy) || !pending?.reviews.length" @click="approveItems(pending?.reviews ?? [], true)">全部确认</button>
        </div>
        <template v-if="pending?.reviews.length">
        <template v-for="group in reviewGroups" :key="group.key">
        <div v-if="group.title" class="groupHead">
          <span class="groupTitle" :title="group.hint">{{ group.title }} · {{ group.items.length }}</span>
          <button v-if="reviewGroups.length > 1" type="button" class="chip" :disabled="Boolean(busy)" @click="approveItems(group.items)">确认这 {{ group.items.length }} 项</button>
        </div>
        <ul class="rows">
          <li v-for="item in group.items" :key="item.relPath" class="rowBlock">
            <div class="rowMain">
              <button type="button" class="rowToggle" @click="toggleDiff('review', item.relPath)">
                <span class="kindTag" :data-kind="item.kind">{{ item.category === "exec" ? "可执行配置" : "Agent 指令" }}</span>
                <span class="rowPath" dir="ltr">{{ item.relPath }}</span>
                <span class="rowMeta">{{ kindTexts[item.kind] }} {{ formatTime(item.at) }}</span>
              </button>
              <button type="button" class="chip" :disabled="Boolean(busy)" @click="approveItems([item])">确认</button>
            </div>
            <diffView v-if="openKey === `review:${item.relPath}` && diff" :diff="diff" />
            <p v-else-if="openKey === `review:${item.relPath}` && diffBusy" class="paneHint">读取对比…</p>
          </li>
        </ul>
        </template>
        </template>
        <p v-else class="empty">没有待审的改动。</p>
      </section>

      <section v-else-if="tab === 'conflict'" class="pane">
        <div class="paneHead">
          <p class="paneHint">冲突的远端版本保存在同步目录之外，不会被构建工具扫到；本机工作树保留本机版本。</p>
          <button v-if="remoteNewer.length > 1" type="button" class="chip primary" :disabled="Boolean(busy)" @click="takeRemoteNewer">采纳远端较新的 {{ remoteNewer.length }} 项</button>
        </div>
        <ul v-if="conflicts.length" class="rows">
          <li v-for="item in conflicts" :key="item.relPath" class="rowBlock">
            <button type="button" class="rowMain" @click="toggleDiff('conflict', item.relPath)">
              <span class="kindTag" data-kind="modified">{{ reasonTexts[item.reason] }}</span>
              <span class="rowPath" dir="ltr">{{ item.relPath }}</span>
              <span class="rowMeta">{{ formatTime(item.at) }}</span>
            </button>
            <p v-if="origins[item.relPath]" class="originLine">
              <span class="originSide">本机 {{ localText(origins[item.relPath]) }}<span v-if="newerSide(origins[item.relPath]) === 'local'" class="newerTag">较新</span></span>
              <span class="originSide" :title="remoteTitle(origins[item.relPath])">远端 {{ remoteText(origins[item.relPath]) }}<span v-if="newerSide(origins[item.relPath]) === 'remote'" class="newerTag">较新</span></span>
            </p>
            <template v-if="openKey === `conflict:${item.relPath}`">
              <p v-if="closestText(origins[item.relPath])" class="closestLine" :title="closestTitle(origins[item.relPath])">{{ closestText(origins[item.relPath]) }}</p>
              <diffView v-if="diff" :diff="diff" />
              <p v-else-if="diffBusy" class="paneHint">读取对比…</p>
              <div class="rowActions">
                <button type="button" class="chip" :class="{ primary: newerSide(origins[item.relPath]) !== 'remote' }" :disabled="Boolean(busy)" @click="settle(item.relPath, 'keepLocal')">保留本机</button>
                <button type="button" class="chip" :class="{ primary: newerSide(origins[item.relPath]) === 'remote' }" :disabled="Boolean(busy)" @click="settle(item.relPath, 'takeRemote')">采纳远端</button>
                <button type="button" class="chip" :disabled="Boolean(busy)" title="已在本机手动合并完成" @click="settle(item.relPath, 'resolved')">手动合并完成</button>
              </div>
            </template>
          </li>
        </ul>
        <p v-else class="empty">没有冲突。</p>
      </section>

      <section v-else class="pane">
        <p class="paneHint">被覆盖或删除的旧版本默认保留 7 天，可按批次恢复。</p>
        <ul v-if="trash.length" class="rows">
          <li v-for="item in trash" :key="item.batchId" class="rowBlock">
            <div class="rowMain">
              <div class="trashInfo">
                <span class="rowPath">{{ item.side === "local" ? "本机" : "远端" }} · {{ trashReasons[item.reason] }} · {{ item.files }} 个文件（{{ formatBytes(item.bytes) }}）</span>
                <span class="rowMeta">{{ formatTime(item.at) }} · {{ item.samples.slice(0, 3).join("、") }}</span>
              </div>
              <button type="button" class="chip" :disabled="Boolean(busy)" @click="restore(item.batchId)">恢复</button>
            </div>
          </li>
        </ul>
        <p v-else class="empty">回收目录为空。</p>
      </section>

      <p v-if="status.merges.count" class="mergeNote" :title="mergeTitle">自动合并 {{ status.merges.count }}：两端改动不重叠，已合并（旧版本在回收站）</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="store.detail.value = null">关闭</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type {
  HarnessSyncChangeKind,
  HarnessSyncConflict,
  HarnessSyncConflictOrigin,
  HarnessSyncConflictReason,
  HarnessSyncDiff,
  HarnessSyncPending,
  HarnessSyncReviewItem,
  HarnessSyncTrashBatch,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import diffView from "./diffView.vue";
import { approveReview, getConflictOrigins, getDiff, getPending, handoff, isNotReady, listConflicts, listTrash, resolveConflict, restoreTrash, syncErrorText } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { formatBytes, formatTime } from "./syncFormat";
import { useSyncStore, type DetailTab } from "./syncStore";

const { toast, confirmDialog, components: { modalDialog, actionButton } } = useHost();
const store = useSyncStore();
const { busy, run } = useSyncAction();

const kindTexts: Record<HarnessSyncChangeKind, string> = { added: "新增", modified: "修改", deleted: "删除" };
const reasonTexts: Record<HarnessSyncConflictReason, string> = {
  bothModified: "两端都改了",
  modifiedDeleted: "一端改一端删",
  caseCollision: "大小写冲突",
  unicodeCollision: "Unicode 冲突",
  invalidName: "文件名非法",
};
const trashReasons = { overwrite: "被覆盖", delete: "被删除", initial: "初始化覆盖" } as const;

const bindingId = computed(() => store.detail.value?.bindingId ?? "");
const tab = computed<DetailTab | undefined>(() => store.detail.value?.tab);
const status = computed(() => store.bindings.value[bindingId.value]);
const pending = ref<HarnessSyncPending | null>(null);
const conflicts = ref<HarnessSyncConflict[]>([]);
const origins = ref<Record<string, HarnessSyncConflictOrigin>>({});
const trash = ref<HarnessSyncTrashBatch[]>([]);
const loadError = ref("");
const openKey = ref("");
const diff = ref<HarnessSyncDiff | null>(null);
const diffBusy = ref(false);
let loadSeq = 0;
let diffSeq = 0;

const mergeTitle = computed(() =>
  (status.value?.merges.recent ?? []).slice(-5).reverse().map((item) => `${item.relPath} +${item.added} −${item.removed}（${formatTime(item.at)}）`).join("\n"),
);

const tabs = computed(() => [
  { key: "push" as const, label: "待推回", count: status.value?.counts.pendingPush ?? 0 },
  { key: "review" as const, label: "待审", count: status.value?.counts.pendingReview ?? 0 },
  { key: "conflict" as const, label: "冲突", count: status.value?.counts.conflicts ?? 0 },
  { key: "trash" as const, label: "回收站", count: 0 },
]);

async function load() {
  const id = bindingId.value;
  const current = tab.value;
  if (!id || !current) return;
  const seq = ++loadSeq;
  try {
    if (current === "push" || current === "review") {
      const next = await getPending(id);
      if (seq !== loadSeq || bindingId.value !== id || tab.value !== current) return;
      pending.value = next;
    } else if (current === "conflict") {
      const next = await listConflicts(id);
      if (seq !== loadSeq || bindingId.value !== id || tab.value !== current) return;
      conflicts.value = next;
      void loadOrigins(id, seq, next);
    } else {
      const next = await listTrash(id);
      if (seq !== loadSeq || bindingId.value !== id || tab.value !== current) return;
      trash.value = next;
    }
    loadError.value = "";
  } catch (error) {
    if (seq !== loadSeq || bindingId.value !== id || tab.value !== current) return;
    loadError.value = isNotReady(error) ? "同步功能尚未就绪" : syncErrorText(error, "读取失败");
  }
}

function switchTab(next: DetailTab) {
  store.detail.value = { bindingId: bindingId.value, tab: next };
}

// 打开、切换绑定或页签时收起对比；切换绑定时清空旧列表并推进请求序号，丢弃过期响应。
watch([bindingId, tab], ([nextId, nextTab], [prevId] = ["", undefined]) => {
  diffSeq += 1;
  openKey.value = "";
  diff.value = null;
  diffBusy.value = false;
  if (nextId !== prevId) {
    loadSeq += 1;
    pending.value = null;
    conflicts.value = [];
    origins.value = {};
    trash.value = [];
    loadError.value = "";
  }
  if (nextId && nextTab) void load();
}, { immediate: true });
watch(() => JSON.stringify(status.value?.counts), () => { if (bindingId.value && tab.value) void load(); });

async function toggleDiff(source: "review" | "conflict" | "push", relPath: string) {
  const id = bindingId.value;
  const key = `${source}:${relPath}`;
  if (openKey.value === key) {
    diffSeq += 1;
    openKey.value = "";
    diff.value = null;
    diffBusy.value = false;
    return;
  }
  const seq = ++diffSeq;
  openKey.value = key;
  diff.value = null;
  diffBusy.value = true;
  try {
    const result = await getDiff(id, { relPath, source });
    if (seq === diffSeq && bindingId.value === id && openKey.value === key) diff.value = result;
  } catch (error) {
    if (seq === diffSeq && bindingId.value === id && openKey.value === key) {
      toast.error(syncErrorText(error, "读取对比失败"));
      openKey.value = "";
    }
  } finally {
    if (seq === diffSeq) diffBusy.value = false;
  }
}

async function pushBack() {
  const result = await run("push", () => handoff(bindingId.value, { to: "remote" }), "推回远端失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, bindingId.value, result);
  if (result.conflicts.length) switchTab("conflict");
  else toast.success(`已推回 ${result.pushed} 个文件${result.verified ? "，两端已核对一致" : ""}`);
  void load();
}

// 远端是 git 仓库时按「远端已提交 / 未提交」分组，可以一组一次确认（已提交且本机 git 已取到的不会进待审）
const reviewGroups = computed(() => {
  const list = pending.value?.reviews ?? [];
  const head = pending.value?.remoteHead;
  if (!head || !list.some(item => item.committed !== undefined)) return [{ key: "all", title: "", hint: "", items: list }];
  const at = `${head.branch ?? "分离 HEAD"}@${head.commit.slice(0, 7)}`;
  return [
    { key: "committed", title: `远端已提交（${at}）`, hint: "内容是远端这个提交里的版本，本机 git 还没有从 origin 等取到它", items: list.filter(item => item.committed) },
    { key: "uncommitted", title: "远端未提交的改动", hint: "远端工作区里还没提交的改动", items: list.filter(item => !item.committed) },
  ].filter(group => group.items.length);
});

async function approveItems(list: HarnessSyncReviewItem[], expectEmpty = false) {
  if (!list.length) return;
  const id = bindingId.value;
  const items = list.map(item => ({ relPath: item.relPath, version: item.version }));
  const result = await run("approve", () => approveReview(id, { items }), "确认失败");
  if (!result) return;
  store.apply(result.status);
  if (result.stale.length || (expectEmpty && result.status.counts.pendingReview > 0)) {
    toast.warning("内容已变化，请重新查看");
    if (bindingId.value === id) {
      diffSeq += 1;
      openKey.value = "";
      diff.value = null;
      diffBusy.value = false;
    }
  }
  if (bindingId.value === id) await load();
}

async function settle(relPath: string, action: "keepLocal" | "takeRemote" | "resolved") {
  const result = await run("conflict", () => resolveConflict(bindingId.value, { relPath, action }), "处理冲突失败");
  if (!result) return;
  store.apply(result);
  diffSeq += 1;
  openKey.value = "";
  diff.value = null;
  diffBusy.value = false;
  await load();
}

// —— 冲突两端的来历：修改时间、远端是否已提交、本机版本最接近的远端提交；只是提示，读不到不影响处理 ——
async function loadOrigins(id: string, seq: number, listItems: HarnessSyncConflict[]) {
  const relPaths = listItems.map(item => item.relPath).slice(0, 30);
  if (!relPaths.length) {
    if (seq === loadSeq && bindingId.value === id && tab.value === "conflict") origins.value = {};
    return;
  }
  try {
    const list = await getConflictOrigins(id, { relPaths });
    if (seq === loadSeq && bindingId.value === id && tab.value === "conflict") {
      origins.value = Object.fromEntries(list.map(item => [item.relPath, item]));
    }
  } catch {
    if (seq === loadSeq && bindingId.value === id && tab.value === "conflict") origins.value = {};
  }
}

const shortCommit = (commit: string) => commit.slice(0, 7);

/** 远端版本的时间：已提交用提交时间，否则用文件修改时间。 */
function remoteTime(origin?: HarnessSyncConflictOrigin) {
  return origin?.remoteCommitted && origin.remoteCommit ? origin.remoteCommit.at : origin?.remoteAt;
}

/** 两端时间相差超过 1 分钟才标「较新」（两台机器的时钟可能有细微误差）。 */
function newerSide(origin?: HarnessSyncConflictOrigin): "local" | "remote" | "" {
  const remoteAt = remoteTime(origin);
  if (!origin?.localAt || !remoteAt || Math.abs(origin.localAt - remoteAt) < 60_000) return "";
  return origin.localAt > remoteAt ? "local" : "remote";
}

function localText(origin: HarnessSyncConflictOrigin) {
  return origin.localAt ? `修改于 ${formatTime(origin.localAt)}` : "已删除";
}

function remoteText(origin: HarnessSyncConflictOrigin) {
  if (origin.remoteAt === undefined && !origin.remoteCommitted) return "已删除";
  if (origin.remoteCommitted && origin.remoteCommit) {
    const at = origin.remoteBranch ? `${origin.remoteBranch}@${shortCommit(origin.remoteCommit.commit)}` : shortCommit(origin.remoteCommit.commit);
    return `已提交 ${at} · ${formatTime(origin.remoteCommit.at)}`;
  }
  const changed = origin.remoteAt ? `修改于 ${formatTime(origin.remoteAt)}` : "";
  return origin.remoteCommitted === false ? `未提交 · ${changed}` : changed;
}

function remoteTitle(origin: HarnessSyncConflictOrigin) {
  return origin.remoteCommitted && origin.remoteCommit ? origin.remoteCommit.subject : "";
}

function closestText(origin?: HarnessSyncConflictOrigin) {
  const closest = origin?.closest;
  if (!closest) return "";
  const ref = `远端提交 ${shortCommit(closest.commit.commit)}（${formatTime(closest.commit.at)}）`;
  const head = closest.changedLines === 0 ? `本机版本与${ref}完全相同` : `本机版本最接近${ref}，相差 ${closest.changedLines} 行`;
  const later = origin?.remoteCommit && origin.remoteCommit.commit !== closest.commit.commit && origin.remoteCommit.at > closest.commit.at;
  return later ? `${head}；远端之后又提交过，本机像是旧版本` : head;
}

function closestTitle(origin?: HarnessSyncConflictOrigin) {
  const closest = origin?.closest;
  return closest ? `${closest.commit.subject}\n比对了远端最近 ${closest.compared} 个提交版本` : "";
}

const remoteNewer = computed(() => conflicts.value.filter(item => newerSide(origins.value[item.relPath]) === "remote"));

async function takeRemoteNewer() {
  const list = remoteNewer.value.map(item => item.relPath);
  const confirmed = await confirmDialog
    .confirm(`这 ${list.length} 个文件远端的版本较新，改为远端版本；本机版本移入回收站，保留 7 天。`, "采纳远端较新的版本", { confirmButtonText: "采纳远端", cancelButtonText: "取消" })
    .catch(() => null);
  if (!confirmed) return;
  const result = await run("conflict", async () => {
    let last = null as Awaited<ReturnType<typeof resolveConflict>> | null;
    for (const relPath of list) last = await resolveConflict(bindingId.value, { relPath, action: "takeRemote" });
    return last;
  }, "处理冲突失败");
  if (result) store.apply(result);
  openKey.value = "";
  diff.value = null;
  await load();
  if (result) toast.success(`已采纳远端 ${list.length} 项，本机版本在回收站`);
}

async function restore(batchId: string) {
  const result = await run("restore", () => restoreTrash(bindingId.value, { batchId }), "恢复失败");
  if (!result) return;
  toast.success(`已恢复 ${result.restored} 个文件`);
  await load();
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.detail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 240px;
  max-height: 62vh;
  overflow-y: auto;
}

.tabs {
  display: flex;
  gap: var(--uiSpace4);
}

.tabItem {
  @include chipButton;
  height: 26px;

  &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
  .tabCount { padding: 0 var(--uiSpace4); border-radius: var(--uiRadiusFull); background: var(--uiFillDefault); font-size: var(--uiFontCaption); }
}

.mergeNote { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }

.pane { display: flex; flex-direction: column; gap: var(--uiSpace8); }

.paneHead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.paneHint { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.empty { margin: var(--uiSpace16) 0; color: var(--uiTextSecondary); text-align: center; font-size: var(--uiFontBodySm); }
.notice { @include noticeBox("Warning"); margin: 0; }

.rows { display: flex; flex-direction: column; gap: var(--uiSpace2); margin: 0; padding: 0; list-style: none; }

.groupHead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);

  .groupTitle { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-weight: 600; }
}
.rowBlock { display: flex; flex-direction: column; gap: var(--uiSpace4); padding: var(--uiSpace4) 0; }

.rowMain,
.rowToggle {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace4) var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
}

button.rowMain, .rowToggle { cursor: pointer; &:hover { background: var(--uiFillSubtle); } &:focus-visible { outline: none; background: var(--uiFocusPlate); } }

.rowPath { flex: 1; min-width: 0; overflow: hidden; font-family: var(--uiFontMono); font-size: var(--uiFontCaption); text-overflow: ellipsis; white-space: nowrap; }
.rowMeta { flex-shrink: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.trashInfo { display: flex; flex: 1; flex-direction: column; gap: var(--uiSpace2); min-width: 0; .rowPath { flex: none; } }

.kindTag {
  flex-shrink: 0;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  &[data-kind="added"] { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
  &[data-kind="deleted"] { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
}

.rowActions { display: flex; flex-wrap: wrap; gap: var(--uiSpace6); }

.originLine {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4) var(--uiSpace12);
  margin: 0;
  padding: 0 var(--uiSpace6);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}
.originSide { display: inline-flex; align-items: center; gap: var(--uiSpace4); }
.newerTag { padding: 0 var(--uiSpace6); border-radius: var(--uiRadiusFull); background: var(--uiBrandTint); color: var(--uiBrandText); }
.closestLine { margin: 0; padding: 0 var(--uiSpace6); color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
.chip { @include chipButton; }
</style>

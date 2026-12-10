<template>
  <!-- 状态条上方的提示：每条一块，固定两行、宽度随内容，排满一行再换行；完整说明放在标题与按钮的悬停提示里。
       需要处理才能继续的（出错、暂停）排在前面；关闭类操作（不再提示、忽略、暂不、关闭、收起）一律是右上角的 ×。 -->
  <div v-if="hasAny" class="syncAlerts">
    <alertBlock v-if="status.state === 'error' || status.error" tone="danger" :icon="IconAlertCircle" title="同步出错" :meta="status.error ?? ''" urgent />

    <alertBlock
      v-if="status.pause?.kind === 'burst' && status.pause.burst"
      tone="warn"
      :icon="IconPlayerPause"
      :title="`改动较多：${burstShort(status.pause.burst)}`"
      :tip="burstTip"
      urgent>
      <template v-if="excluding">
        <input v-model.trim="excludeRule" class="ruleInput" spellcheck="false" placeholder="如 dist/" aria-label="排除规则" title="排除规则，如 dist/" @keydown.enter="excludeRule && exclude()" />
        <button type="button" class="chip primary" :disabled="Boolean(busy) || !excludeRule" @click="exclude">排除</button>
        <button type="button" class="chip" @click="excluding = false">取消</button>
      </template>
      <template v-else>
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('continue')">{{ busy === "continue" ? "同步中…" : "继续同步" }}</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" title="把这批改动所在目录加入排除规则，再同步其余改动" @click="startExclude">排除…</button>
        <button type="button" class="chip danger" :disabled="Boolean(busy)" :title="undoTip" @click="resolve('undo')">跳过这批</button>
      </template>
    </alertBlock>

    <alertBlock
      v-else-if="status.pause?.kind === 'head'"
      tone="warn"
      :icon="IconGitBranch"
      :title="headText"
      tip="分支切换或历史改写会让两端内容大幅变化，先选以哪一端为准：以远端为准会立即把远端内容同步到本机（本机被覆盖的版本进回收站）；以本机为准会把本机的差异列入待推回，不改动远端"
      urgent>
      <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('preferRemote')">{{ busy === "preferRemote" ? "同步中…" : "以远端为准同步" }}</button>
      <button type="button" class="chip" :disabled="Boolean(busy)" @click="resolve('preferLocal')">以本机为准</button>
    </alertBlock>

    <alertBlock v-else-if="status.pause && status.pause.kind !== 'user'" tone="warn" :icon="IconPlayerPause" title="同步已暂停" :meta="status.pause.message">
      <button v-if="status.pause.kind === 'attention'" type="button" class="chip" @click="store.openDetail(id, status.counts.conflicts ? 'conflict' : 'review')">查看</button>
    </alertBlock>

    <alertBlock
      v-if="build"
      :tone="build.phase === 'failed' ? 'danger' : 'info'"
      :icon="IconHammer"
      :title="buildTitles[build.phase]"
      :meta="build.message"
      :closeLabel="build.phase === 'done' || build.phase === 'failed' ? '关闭' : ''"
      @close="store.setRecord(store.buildProgress, id, undefined)" />

    <alertBlock
      v-if="handoffResult"
      :tone="handoffResult.conflicts.length ? 'warn' : 'info'"
      :icon="IconArrowsExchange"
      :title="handoffTitle"
      :meta="`推送 ${handoffResult.pushed} · 拉取 ${handoffResult.pulled} · ${formatDuration(handoffResult.durationMs)}`"
      closeLabel="关闭"
      @close="store.setRecord(store.lastHandoff, id, undefined)">
      <button v-if="handoffResult.conflicts.length" type="button" class="chip primary" @click="store.openDetail(id, 'conflict')">处理冲突</button>
    </alertBlock>

    <!-- 正在看的终端不在当前工程同步的工作树里：说清两边各在哪，给出跟过去的办法。文案写工程名，不用「本工程」「左侧」 -->
    <alertBlock
      v-if="away"
      :icon="IconTerminal2"
      :title="`终端在 ${away.label}`"
      :tip="awayTip"
      :meta="`${projectName} 同步 ${syncedName}`"
      closeLabel="不再提示"
      @close="dismissAway">
      <button v-if="away.own" type="button" class="chip primary" :title="`切到工程 ${away.own.binding.localDirectory}`" @click="enterOwn">切到 {{ baseName(away.own.binding.localDirectory) }}</button>
      <template v-else>
        <button v-if="!away.worktree.main" type="button" class="chip primary" :title="`在本机另建同一分支的文件夹，与 ${projectName} 互不影响`" @click="store.pickWorktree(id, away.worktree.path, 'project')">开成新工程…</button>
        <button type="button" class="chip" :title="`让 ${projectName} 改为同步 ${away.label}（会换掉 ${projectName} 的本机文件，先确认）`" @click="store.pickWorktree(id, away.worktree.path, 'switch')">改为同步…</button>
      </template>
    </alertBlock>

    <alertBlock
      v-if="newWorktrees.length"
      :icon="IconGitBranch"
      :title="newWorktrees.length === 1 ? `新工作树 ${worktreeName(newWorktrees[0]!)}` : `${newWorktrees.length} 个新工作树`"
      :tip="newWorktreesTip"
      :meta="newWorktrees.length === 1 ? '' : newWorktrees.map(worktreeName).join('、')"
      closeLabel="忽略这些新工作树"
      @close="!worktreeBusy && dismiss(id, newWorktrees.map(item => item.path))">
      <template v-if="newWorktrees.length === 1">
        <button type="button" class="chip primary" :title="`在本机另建同一分支的文件夹，与 ${projectName} 互不影响`" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'project')">开成新工程…</button>
        <button type="button" class="chip" :title="`让 ${projectName} 改为同步它（会换掉 ${projectName} 的本机文件，先确认）`" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'switch')">改为同步…</button>
      </template>
      <button v-else type="button" class="chip primary" @click="store.pickWorktree(id)">选择…</button>
    </alertBlock>

    <!-- 两端改动只检测、不自动同步：远端有改动或新提交时提示，由主人点「同步到本机」 -->
    <alertBlock
      v-if="showIncoming"
      :icon="IconCloudDownload"
      :title="incomingTitle"
      :tip="incomingTip"
      :meta="incomingMeta"
      closeLabel="暂不同步"
      @close="store.setRecord(store.hiddenIncoming, id, incomingKey(status))">
      <button type="button" class="chip primary" :disabled="Boolean(busy)" :title="syncInTip" @click="syncIn">{{ busy === "syncIn" || busy === "history" ? "同步中…" : "同步到本机" }}</button>
    </alertBlock>

    <alertBlock
      v-if="showPush"
      :icon="IconCloudUpload"
      :title="`本机 ${status.counts.pendingPush} 处改动未推回`"
      tip="本机改动不会自动推到远端。推回时先把远端改动同步到本机、检查冲突，再推回"
      closeLabel="暂不推回"
      @close="store.setRecord(store.hiddenPush, id, pushKey(status))">
      <button type="button" class="chip" @click="store.openDetail(id, 'push')">查看</button>
      <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="pushOut">{{ busy === "push" ? "推回中…" : "推回远端" }}</button>
    </alertBlock>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconAlertCircle, IconArrowsExchange, IconCloudDownload, IconCloudUpload, IconGitBranch, IconHammer, IconPlayerPause, IconTerminal2 } from "@tabler/icons-vue";
import type { HarnessSyncBurst, HarnessSyncPauseAction, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import alertBlock from "./alertBlock.vue";
import { handoff, pullHistory, resolvePause } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { useRemoteSession } from "../remoteSession";
import { useTerminalTrees } from "../terminalTree";
import { baseName, formatBytes, formatDuration, incomingKey, pathWithin, pushKey, samePath, worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import { useWorktreeProject } from "./worktreeProject";
import { useWorktreeSwitch } from "./worktreeSwitch";

const props = defineProps<{ status: HarnessSyncStatus }>();
const { toast } = useHost();
const store = useSyncStore();
const { busy, run } = useSyncAction();
const { busy: worktreeBusy, dismiss } = useWorktreeSwitch();
const { enter } = useWorktreeProject();
const session = useRemoteSession();
const trees = useTerminalTrees();

const id = computed(() => props.status.binding.bindingId);
const build = computed(() => store.buildProgress.value[id.value]);
const handoffResult = computed(() => store.lastHandoff.value[id.value]);
const excluding = ref(false);
const excludeRule = ref("");
// 已在别的工程中打开的工作树不再提示
const newWorktrees = computed(() => props.status.worktrees.filter(item => item.isNew && !item.prunable && !store.boundAt(props.status.binding.hostId, item.path)));

// 当前工程的名字：本机一侧就是工程本身（或其子目录）时用工程目录名，否则用本机文件夹名。
const projectName = computed(() => {
  const workspace = store.workspaceDirectory.value;
  return baseName(workspace && pathWithin(props.status.binding.localDirectory, workspace) ? workspace : props.status.binding.localDirectory);
});
const syncedName = computed(() => {
  const current = props.status.worktrees.find(item => item.current);
  return current ? worktreeName(current) : props.status.remoteHead?.branch ?? baseName(props.status.binding.remotePath);
});

// 正在看的终端所在的工作树与本绑定同步的不同（只看同一仓库里列得出的工作树；在家目录等别处的不提示）。
// 「不再提示」按终端与工作树记，终端换到别的工作树时重新提示。
const dismissedAway = ref(new Set<string>());
const away = computed(() => {
  const terminal = session.activeTerminal.value;
  if (!terminal || terminal.hostId !== props.status.binding.hostId) return undefined;
  const tree = trees.treeOf(terminal);
  const worktree = tree?.worktree;
  if (!tree || !worktree || trees.inSynced(tree, props.status) || !props.status.worktrees.some(item => samePath(item.path, worktree.path))) return undefined;
  const key = `${terminal.terminalId}|${worktree.path}`;
  if (dismissedAway.value.has(key)) return undefined;
  return { key, label: tree.label, worktree, own: trees.projectOf(props.status.binding.hostId, worktree, props.status) };
});

const awayTip = computed(() => {
  const item = away.value;
  if (!item) return "";
  const own = item.own ? `（工程 ${baseName(item.own.binding.localDirectory)}）` : "";
  const current = store.workspaceDirectory.value && pathWithin(props.status.binding.localDirectory, store.workspaceDirectory.value);
  return `这个终端在 ${item.label}${own}，${current ? "当前工程" : "工程"} ${projectName.value} 同步的是 ${syncedName.value}`;
});

const newWorktreesTip = computed(() => `远端新建了工作树 ${newWorktrees.value.map(worktreeName).join("、")}：可以开成新工程（本机建同一分支的文件夹，各自同步与会话），或让 ${projectName.value} 改为同步它`);

function dismissAway() {
  if (away.value) dismissedAway.value = new Set([...dismissedAway.value, away.value.key]);
}

async function enterOwn() {
  const own = away.value?.own;
  if (own) await enter(own.binding.localDirectory, own.binding.hostId);
}

// 检测在跑时才提示待同步的改动：停止、暂停或未连接时不提示（停下来的原因由别的提示或状态条说明）
const watching = computed(() => !["paused", "offline", "initializing"].includes(props.status.state));
const showIncoming = computed(() => watching.value
  && Boolean(props.status.counts.incoming || props.status.newRemoteCommits)
  && store.hiddenIncoming.value[id.value] !== incomingKey(props.status));
const showPush = computed(() => watching.value && props.status.counts.pendingPush > 0 && store.hiddenPush.value[id.value] !== pushKey(props.status));

const incomingTitle = computed(() => {
  const { counts, newRemoteCommits } = props.status;
  const parts = [counts.incoming ? `${counts.incoming} 处改动` : "", newRemoteCommits ? `${newRemoteCommits} 个新提交` : ""].filter(Boolean);
  return `远端有 ${parts.join("、")}`;
});
// 第二行：远端在哪个提交上，改动按类别计数
const incomingMeta = computed(() => {
  const { incoming, remoteHead } = props.status;
  const head = remoteHead ? `${remoteHead.branch ?? "分离 HEAD"}@${remoteHead.commit.slice(0, 7)}` : "";
  const kinds = [[incoming.added, "新增"], [incoming.modified, "修改"], [incoming.deleted, "删除"], [incoming.both, "两端都改"]] as const;
  return [head, ...kinds.filter(([count]) => count).map(([count, label]) => `${label} ${count}`)].filter(Boolean).join(" · ");
});
const incomingTip = computed(() => {
  const { incoming, counts, newRemoteCommits } = props.status;
  const lines = ["两端改动不会自动同步，点「同步到本机」才拉取。"];
  if (counts.incoming) lines.push(`远端改动 ${counts.incoming} 处${incoming.bytes ? `（${formatBytes(incoming.bytes)}）` : ""}${incoming.both ? `，其中 ${incoming.both} 处本机也改过，同步时先自动合并，合并不了进冲突` : ""}`);
  if (newRemoteCommits) lines.push(`远端有 ${newRemoteCommits} 个提交本机 git 还没跟上，同步后本机 git 一并跟到远端提交（工作区不动）`);
  if (incoming.samples.length) lines.push("", ...incoming.samples.slice(0, 8));
  if (counts.incoming > 8) lines.push("…");
  return lines.join("\n");
});
const syncInTip = computed(() => (props.status.counts.incoming
  ? "把远端改动同步到本机并核对两端一致；被覆盖的本机版本先进回收站，两端都改了的先自动合并，合并不了进冲突"
  : "取入远端提交；本机落后时让本机 git 跟到远端提交（工作区不动）"));

const hasAny = computed(() => {
  const status = props.status;
  const pausedCard = status.pause && status.pause.kind !== "user";
  return Boolean(away.value || status.state === "error" || status.error || pausedCard || newWorktrees.value.length || showIncoming.value || showPush.value || build.value || handoffResult.value);
});

// 标题只写做了什么、多少个文件；大小、目录与示例放悬停提示
function burstShort(burst: HarnessSyncBurst) {
  return `远端${burst.kind === "add" ? "变更" : "删除"} ${burst.files} 个文件`;
}

const burstTip = computed(() => {
  const pause = props.status.pause;
  const burst = pause?.burst;
  if (!pause || !burst) return "";
  const lines = [pause.message, burstText(burst)];
  if (burst.samples.length) lines.push("", ...burst.samples.slice(0, 5));
  return lines.join("\n");
});

const buildTitles = { syncing: "构建前同步中", sending: "正在发送构建", done: "构建已发送", failed: "构建已停止" } as const;

const handoffTitle = computed(() => {
  const result = handoffResult.value;
  if (!result) return "";
  if (result.conflicts.length) return `${result.conflicts.length} 个冲突待处理`;
  return result.verified ? "两端已核对一致" : "两端尚未核对一致";
});

function burstText(burst: HarnessSyncBurst) {
  const action = burst.kind === "add" ? "新增或变更" : "删除";
  return `远端 ${burst.dir ? `${burst.dir} ` : ""}${action} ${burst.files} 个文件（${formatBytes(burst.bytes)}）`;
}

const headText = computed(() => {
  const head = props.status.pause?.head;
  if (!head) return props.status.pause?.message ?? "";
  const side = head.side === "remote" ? "远端" : "本机";
  const target = head.to?.branch ?? head.to?.commit.slice(0, 7) ?? "新的提交";
  return `${side}切换到 ${target}`;
});

/** 同步到本机：先把远端改动落到本机并核对一致，再让本机 git 跟上远端提交（有冲突时先不动 git，等冲突处理完）。 */
async function syncIn() {
  const files = props.status.counts.incoming;
  if (files) {
    const result = await run("syncIn", () => handoff(id.value, { to: "local" }), "同步到本机失败");
    if (!result) return;
    store.setRecord(store.lastHandoff, id.value, result);
    if (result.conflicts.length) return;
  }
  if (props.status.newRemoteCommits > 0) await pullCommits();
}

async function pushOut() {
  const result = await run("push", () => handoff(id.value, { to: "remote" }), "推回远端失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, id.value, result);
  if (result.conflicts.length) store.openDetail(id.value, "conflict");
  else toast.success(`已推回 ${result.pushed} 个文件${result.verified ? "，两端已核对一致" : ""}`);
}

function startExclude() {
  excludeRule.value = props.status.pause?.burst?.dir ? `${props.status.pause.burst.dir.replace(/\/+$/, "")}/` : "";
  excluding.value = true;
}

// 这批改动还没落到本机，跳过不动任何文件，只是这批不同步
const undoTip = computed(() => (props.status.pause?.burst?.kind === "delete"
  ? "不同步这批删除：本机保留这些文件并记入待推回"
  : "不拉取这批改动，远端再改动时重新提示"));

async function resolve(action: HarnessSyncPauseAction, rules?: string[]) {
  const burst = props.status.pause?.burst;
  const result = await run(action, () => resolvePause(id.value, { action, rules }), "处理失败");
  if (!result) return;
  store.apply(result);
  excluding.value = false;
  if (action === "undo") toast.success(burst?.kind === "delete" ? `已跳过：远端删除的 ${burst.files} 个文件在本机保留，记入待推回` : "已跳过这批，远端再改动时重新提示");
  else if (!result.pause) toast.success(result.counts.conflicts ? `已同步，${result.counts.conflicts} 个冲突待处理` : "已同步到本机");
}

function exclude() {
  return resolve("exclude", [excludeRule.value]);
}

async function pullCommits() {
  const result = await run("history", () => pullHistory(id.value, { direction: "pull" }), "拉取提交失败");
  if (!result) return;
  if (result.followed) toast.success(result.message || `已拉取 ${result.commits} 个提交并跟上`);
  else toast.warning(result.message);
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

// 块与块横排、排满换行；每块的版式见 alertBlock.vue
.syncAlerts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

// 块内第二行的按钮与输入框与块等高（22）
.chip {
  @include chipButton;
  height: 22px;
}

.ruleInput {
  @include fieldInput;
  width: 120px;
  height: 22px;
  padding: 0 var(--uiSpace8);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}
</style>

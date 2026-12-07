<template>
  <!-- 状态条上方的提示：每条一块，固定两行、宽度随内容，排满一行再换行；完整说明放在标题与按钮的悬停提示里。
       需要处理才能继续的（出错、暂停）排在前面；关闭类操作（不再提示、忽略、暂不、关闭、收起）一律是右上角的 ×。 -->
  <div v-if="hasAny" class="syncAlerts">
    <alertBlock v-if="status.state === 'error' || status.error" tone="danger" :icon="IconAlertCircle" title="同步出错" :meta="status.error ?? ''" urgent />

    <alertBlock
      v-if="status.pause?.kind === 'burst' && status.pause.burst"
      tone="warn"
      :icon="IconPlayerPause"
      :title="`已暂停：${burstShort(status.pause.burst)}`"
      :tip="burstTip"
      urgent>
      <template v-if="excluding">
        <input v-model.trim="excludeRule" class="ruleInput" spellcheck="false" placeholder="如 dist/" aria-label="排除规则" title="排除规则，如 dist/" @keydown.enter="excludeRule && exclude()" />
        <button type="button" class="chip primary" :disabled="Boolean(busy) || !excludeRule" @click="exclude">排除</button>
        <button type="button" class="chip" @click="excluding = false">取消</button>
      </template>
      <template v-else>
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('continue')">{{ status.pause.burst.side === "local" ? "继续推送" : "继续同步" }}</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" title="把这批改动所在目录加入排除规则" @click="startExclude">排除…</button>
        <button v-if="status.pause.burst.side !== 'local'" type="button" class="chip danger" :disabled="Boolean(busy)" :title="undoTip" @click="resolve('undo')">撤销本批</button>
      </template>
    </alertBlock>

    <alertBlock
      v-else-if="status.pause?.kind === 'head'"
      tone="warn"
      :icon="IconGitBranch"
      :title="`已暂停：${headText}`"
      tip="分支切换或历史改写会让两端内容大幅变化，已暂停同步，请选择以哪一端为准"
      urgent>
      <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('preferRemote')">以远端为准</button>
      <button type="button" class="chip" :disabled="Boolean(busy)" @click="resolve('preferLocal')">以本机为准</button>
      <button type="button" class="chip" :disabled="Boolean(busy)" @click="resolve('stayPaused')">保持暂停</button>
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

    <alertBlock v-if="status.newRemoteCommits > 0" :icon="IconGitCommit" :title="`远端有 ${status.newRemoteCommits} 个新提交`">
      <button type="button" class="chip" :disabled="Boolean(busy)" title="取入远端提交；本机落后时让本机 git 跟到远端提交（工作区不动）" @click="pullCommits">拉取并跟上</button>
    </alertBlock>

    <alertBlock
      v-if="status.handBackHint && !hintDismissed"
      :icon="IconArrowsExchange"
      title="远端终端在工作"
      tip="当前写者在本机，远端的写入会记为越权写；交回前会先排空两端并核对一致，不会自动交回"
      meta="写者在本机"
      closeLabel="暂不"
      @close="hintDismissed = true">
      <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="handBack">{{ busy === "handBack" ? "交接中…" : "交回远端" }}</button>
    </alertBlock>

    <alertBlock
      v-if="overreachOpen && status.overreach.count > 0"
      tone="warn"
      :icon="IconAlertTriangle"
      :title="`${nonWriterSide}越权写 ${status.overreach.count} 处`"
      :tip="overreachTip"
      :meta="overreachLatest"
      :metaTip="overreachTip"
      metaLtr
      closeLabel="收起"
      @close="overreachOpen = false" />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconArrowsExchange, IconGitBranch, IconGitCommit, IconHammer, IconPlayerPause, IconTerminal2 } from "@tabler/icons-vue";
import type { HarnessSyncBurst, HarnessSyncPauseAction, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import alertBlock from "./alertBlock.vue";
import { handoff, pullHistory, resolvePause } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { useRemoteSession } from "../remoteSession";
import { useTerminalTrees } from "../terminalTree";
import { baseName, formatBytes, formatDuration, pathWithin, samePath, worktreeName } from "./syncFormat";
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
const overreachOpen = defineModel<boolean>("overreachOpen", { default: false });
const hintDismissed = ref(false);
const kindText = { added: "新增", modified: "修改", deleted: "删除" } as const;
const nonWriterSide = computed(() => (props.status.binding.writer === "local" ? "远端" : "本机"));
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

const hasAny = computed(() => {
  const status = props.status;
  const pausedCard = status.pause && status.pause.kind !== "user";
  return Boolean(away.value || status.state === "error" || status.error || pausedCard || newWorktrees.value.length || status.newRemoteCommits > 0 || build.value || handoffResult.value || (status.handBackHint && !hintDismissed.value) || (overreachOpen.value && status.overreach.count > 0));
});

// 标题只写哪一侧、做了什么、多少个文件；大小、目录与示例放悬停提示
function burstShort(burst: HarnessSyncBurst) {
  return `${burst.side === "local" ? "本机" : "远端"}${burst.kind === "add" ? "变更" : "删除"} ${burst.files} 个文件`;
}

const burstTip = computed(() => {
  const pause = props.status.pause;
  const burst = pause?.burst;
  if (!pause || !burst) return "";
  const lines = [pause.message, burstText(burst)];
  if (burst.side === "local") lines.push("这是本机一侧的改动，继续后才会推送到远端");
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

// 越权写：补充写最近一处的路径，完整列表（最近 8 处）放悬停提示
const overreachLatest = computed(() => props.status.overreach.samples.at(-1)?.relPath ?? "");
const overreachTip = computed(() => {
  const { count, samples } = props.status.overreach;
  const head = `自上次交接写者以来，非写者一侧（${nonWriterSide.value}）写入了 ${count} 处，已照常同步`;
  return [head, "", ...samples.slice(-8).map(item => `${item.side === "local" ? "本机" : "远端"} · ${kindText[item.kind]} · ${item.relPath}`)].join("\n");
});

function burstText(burst: HarnessSyncBurst) {
  const action = burst.kind === "add" ? "新增或变更" : "删除";
  return `${burst.side === "local" ? "本机 " : "远端 "}${burst.dir ? `${burst.dir} ` : ""}${action} ${burst.files} 个文件（${formatBytes(burst.bytes)}）`;
}

const headText = computed(() => {
  const head = props.status.pause?.head;
  if (!head) return props.status.pause?.message ?? "";
  const side = head.side === "remote" ? "远端" : "本机";
  const target = head.to?.branch ?? head.to?.commit.slice(0, 7) ?? "新的提交";
  return `${side}切换到 ${target}`;
});

// 提示被忽略后，下一次出现新提示（远端终端再次进入工作）时重新显示。
watch(() => props.status.handBackHint, value => { if (!value) hintDismissed.value = false; });

async function handBack() {
  const result = await run("handBack", () => handoff(id.value, { to: "remote" }), "交回写者失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, id.value, result);
  if (result.writer === "remote") toast.success("写者已交回远端");
  else toast.warning(result.conflicts.length ? "存在未决冲突，写者未交回" : "两端未能核对一致，写者未交回");
}

function startExclude() {
  excludeRule.value = props.status.pause?.burst?.dir ? `${props.status.pause.burst.dir.replace(/\/+$/, "")}/` : "";
  excluding.value = true;
}

// 这批改动在落地前就被搁置，撤销不动任何文件，只是整批不同步
const undoTip = computed(() => (props.status.pause?.burst?.kind === "delete"
  ? "不同步这批删除：本机保留这些文件并记入待推回，同步保持暂停"
  : "不拉取这批改动（远端再改动时照常同步），同步保持暂停"));

async function resolve(action: HarnessSyncPauseAction, rules?: string[]) {
  const result = await run(action, () => resolvePause(id.value, { action, rules }), "处理暂停失败");
  if (!result) return;
  store.apply(result);
  excluding.value = false;
  if (action === "undo") toast.success(result.pause?.message ?? "已撤销本批");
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

<template>
  <div v-if="hasAny" class="syncAlerts">
    <!-- 正在看的终端不在当前工程同步的工作树里：说清两边各在哪，给出跟过去的办法（不自动改文件）。
         「左侧」在左栏收起或中右栏互换时找不到，一律写工程名 -->
    <div v-if="away" class="alertCard info" role="status">
      <p class="alertText">这个终端在 {{ away.label }}<template v-if="away.own">（工程 {{ baseName(away.own.binding.localDirectory) }}）</template>，当前工程 {{ projectName }} 同步的是 {{ syncedName }}</p>
      <p v-if="!away.own" class="alertMeta">
        <template v-if="!away.worktree.main">「开成新工程」在本机另建同一分支的文件夹，与 {{ projectName }} 互不影响；</template>「让 {{ projectName }} 改为同步它」会换掉 {{ projectName }} 的本机文件。
      </p>
      <div class="alertActions">
        <button v-if="away.own" type="button" class="chip primary" :title="away.own.binding.localDirectory" @click="enterOwn">切到工程 {{ baseName(away.own.binding.localDirectory) }}</button>
        <template v-else>
          <button v-if="!away.worktree.main" type="button" class="chip primary" @click="store.pickWorktree(id, away.worktree.path, 'project')">开成新工程…</button>
          <button type="button" class="chip" @click="store.pickWorktree(id, away.worktree.path, 'switch')">让 {{ projectName }} 改为同步它…</button>
        </template>
        <button type="button" class="chip" @click="dismissAway">不再提示</button>
      </div>
    </div>

    <div v-if="status.state === 'error' || status.error" class="alertCard danger" role="alert">
      <p class="alertText">同步出错{{ status.error ? `：${status.error}` : "" }}</p>
    </div>

    <div v-if="status.pause?.kind === 'burst' && status.pause.burst" class="alertCard warn" role="alert">
      <p class="alertText">{{ status.pause.message }}</p>
      <p class="alertMeta">{{ burstText(status.pause.burst) }}</p>
      <p v-if="status.pause.burst.side === 'local'" class="alertMeta">这是本机一侧的改动，继续后才会推送到远端。</p>
      <ul v-if="status.pause.burst.samples.length" class="sampleList">
        <li v-for="item in status.pause.burst.samples.slice(0, 5)" :key="item" dir="ltr">{{ item }}</li>
      </ul>
      <div v-if="excluding" class="excludeRow">
        <input v-model.trim="excludeRule" class="ruleInput" spellcheck="false" placeholder="排除规则，如 dist/" aria-label="排除规则" />
        <button type="button" class="chip primary" :disabled="Boolean(busy) || !excludeRule" @click="exclude">加入</button>
        <button type="button" class="chip" @click="excluding = false">取消</button>
      </div>
      <div v-else class="alertActions">
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('continue')">{{ status.pause.burst.side === "local" ? "继续推送" : "继续同步" }}</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" @click="startExclude">加入排除规则</button>
        <button v-if="status.pause.burst.side !== 'local'" type="button" class="chip danger" :disabled="Boolean(busy)" title="从回收目录恢复本批改动" @click="resolve('undo')">撤销本批</button>
      </div>
    </div>

    <div v-else-if="status.pause?.kind === 'head'" class="alertCard warn" role="alert">
      <p class="alertText">{{ headText }}</p>
      <p class="alertMeta">分支切换或历史改写会让两端内容大幅变化，已暂停同步，请选择以哪一端为准。</p>
      <div class="alertActions">
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('preferRemote')">以远端为准</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" @click="resolve('preferLocal')">以本机为准</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" @click="resolve('stayPaused')">保持暂停</button>
      </div>
    </div>

    <div v-else-if="status.pause && status.pause.kind !== 'user'" class="alertCard warn" role="status">
      <p class="alertText">{{ status.pause.message }}</p>
      <div v-if="status.pause.kind === 'attention'" class="alertActions">
        <button type="button" class="chip" @click="store.openDetail(id, status.counts.conflicts ? 'conflict' : 'review')">查看</button>
      </div>
    </div>

    <div v-if="status.handBackHint && !hintDismissed" class="alertCard info" role="status">
      <p class="alertText">远端终端正在工作，把写者交回远端？</p>
      <p class="alertMeta">当前写者在本机；远端的写入会被记为越权写。交回前会先排空两端并核对一致，不会自动交回。</p>
      <div class="alertActions">
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="handBack">{{ busy === "handBack" ? "交接中…" : "交回远端" }}</button>
        <button type="button" class="chip" @click="hintDismissed = true">暂不</button>
      </div>
    </div>

    <div v-if="overreachOpen && status.overreach.count > 0" class="alertCard warn" role="status">
      <p class="alertText">自上次交接写者以来，非写者一侧（{{ nonWriterSide }}）写入了 {{ status.overreach.count }} 处，已照常同步</p>
      <ul class="sampleList">
        <li v-for="item in status.overreach.samples.slice(-8)" :key="`${item.relPath}-${item.at}`" dir="ltr">{{ item.side === "local" ? "本机" : "远端" }} · {{ kindText[item.kind] }} · {{ item.relPath }}</li>
      </ul>
      <div class="alertActions">
        <button type="button" class="chip" @click="overreachOpen = false">收起</button>
      </div>
    </div>

    <div v-if="newWorktrees.length" class="alertCard info" role="status">
      <p class="alertText">远端新建了工作树 {{ newWorktrees.map(worktreeName).join("、") }}</p>
      <p class="alertMeta">可以开成新工程（本机建同一分支的文件夹，各自同步与会话），或让当前工程 {{ projectName }} 改为同步它。</p>
      <div class="alertActions">
        <template v-if="newWorktrees.length === 1">
          <button type="button" class="chip primary" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'project')">开成新工程…</button>
          <button type="button" class="chip" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'switch')">让 {{ projectName }} 改为同步它…</button>
        </template>
        <button v-else type="button" class="chip primary" @click="store.pickWorktree(id)">选择工作树…</button>
        <button type="button" class="chip" :disabled="Boolean(worktreeBusy)" @click="dismiss(id, newWorktrees.map(item => item.path))">忽略</button>
      </div>
    </div>

    <div v-if="status.newRemoteCommits > 0" class="alertCard info" role="status">
      <p class="alertText">远端有 {{ status.newRemoteCommits }} 个新提交</p>
      <div class="alertActions">
        <button type="button" class="chip" :disabled="Boolean(busy)" title="取入远端提交；本机落后时让本机 git 跟到远端提交（工作区不动）" @click="pullCommits">拉取并跟上</button>
      </div>
    </div>

    <div v-if="build" class="alertCard" :class="build.phase === 'failed' ? 'danger' : 'info'" role="status">
      <p class="alertText">{{ build.message }}</p>
      <div class="alertActions">
        <button v-if="build.phase === 'done' || build.phase === 'failed'" type="button" class="chip" @click="store.setRecord(store.buildProgress, id, undefined)">关闭</button>
      </div>
    </div>

    <div v-if="handoffResult" class="alertCard" :class="handoffResult.conflicts.length ? 'warn' : 'info'" role="status">
      <p class="alertText">
        已推送 {{ handoffResult.pushed }} · 已拉取 {{ handoffResult.pulled }} ·
        {{ handoffResult.verified ? "两端已核对一致" : "尚未核对一致" }}（{{ formatDuration(handoffResult.durationMs) }}）
      </p>
      <p v-if="handoffResult.conflicts.length" class="alertMeta">{{ handoffResult.conflicts.length }} 个冲突需要处理。</p>
      <div class="alertActions">
        <button v-if="handoffResult.conflicts.length" type="button" class="chip primary" @click="store.openDetail(id, 'conflict')">处理冲突</button>
        <button type="button" class="chip" @click="store.setRecord(store.lastHandoff, id, undefined)">关闭</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { HarnessSyncBurst, HarnessSyncPauseAction, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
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

async function resolve(action: HarnessSyncPauseAction, rules?: string[]) {
  const result = await run(action, () => resolvePause(id.value, { action, rules }), "处理暂停失败");
  if (result) { store.apply(result); excluding.value = false; }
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

.syncAlerts {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.alertCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  @include noticeBox("Warning");

  &.danger { @include noticeBox("Danger"); }
  &.info { @include noticeBox("Info"); }
  &.warn { @include noticeBox("Warning"); }
}

.alertText,
.alertMeta {
  margin: 0;
}

.alertText { font-weight: 600; }
.alertMeta { opacity: 0.85; }

.sampleList {
  margin: 0;
  padding-left: var(--uiSpace16);
  font-family: var(--uiFontMono);
}

.alertActions,
.excludeRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
}

.chip { @include chipButton; }

.ruleInput {
  @include fieldInput;
  flex: 1;
  height: 24px;
  min-width: 120px;
  font-family: var(--uiFontMono);
}
</style>

<template>
  <div v-if="hasAny" class="syncAlerts">
    <div v-if="status.state === 'error' || status.error" class="alertCard danger" role="alert">
      <p class="alertText">同步出错{{ status.error ? `：${status.error}` : "" }}</p>
    </div>

    <div v-if="status.pause?.kind === 'burst' && status.pause.burst" class="alertCard warn" role="alert">
      <p class="alertText">{{ status.pause.message }}</p>
      <p class="alertMeta">{{ burstText(status.pause.burst) }}</p>
      <ul v-if="status.pause.burst.samples.length" class="sampleList">
        <li v-for="item in status.pause.burst.samples.slice(0, 5)" :key="item" dir="ltr">{{ item }}</li>
      </ul>
      <div v-if="excluding" class="excludeRow">
        <input v-model.trim="excludeRule" class="ruleInput" spellcheck="false" placeholder="排除规则，如 dist/" aria-label="排除规则" />
        <button type="button" class="chip primary" :disabled="Boolean(busy) || !excludeRule" @click="exclude">加入</button>
        <button type="button" class="chip" @click="excluding = false">取消</button>
      </div>
      <div v-else class="alertActions">
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('continue')">继续同步</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" @click="startExclude">加入排除规则</button>
        <button type="button" class="chip danger" :disabled="Boolean(busy)" title="从回收目录恢复本批改动" @click="resolve('undo')">撤销本批</button>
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

    <div v-if="status.newRemoteCommits > 0" class="alertCard info" role="status">
      <p class="alertText">远端有 {{ status.newRemoteCommits }} 个新提交</p>
      <div class="alertActions">
        <button type="button" class="chip" :disabled="Boolean(busy)" @click="pullCommits">拉取提交历史</button>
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
import { computed, ref } from "vue";
import type { HarnessSyncBurst, HarnessSyncPauseAction, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { pullHistory, resolvePause } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { formatBytes, formatDuration } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const props = defineProps<{ status: HarnessSyncStatus }>();
const { toast } = useHost();
const store = useSyncStore();
const { busy, run } = useSyncAction();

const id = computed(() => props.status.binding.bindingId);
const build = computed(() => store.buildProgress.value[id.value]);
const handoffResult = computed(() => store.lastHandoff.value[id.value]);
const excluding = ref(false);
const excludeRule = ref("");

const hasAny = computed(() => {
  const status = props.status;
  const pausedCard = status.pause && status.pause.kind !== "user";
  return Boolean(status.state === "error" || status.error || pausedCard || status.newRemoteCommits > 0 || build.value || handoffResult.value);
});

function burstText(burst: HarnessSyncBurst) {
  const action = burst.kind === "add" ? "新增或变更" : "删除";
  return `${burst.dir ? `${burst.dir} ` : ""}${action} ${burst.files} 个文件（${formatBytes(burst.bytes)}）`;
}

const headText = computed(() => {
  const head = props.status.pause?.head;
  if (!head) return props.status.pause?.message ?? "";
  const side = head.side === "remote" ? "远端" : "本机";
  const target = head.to?.branch ?? head.to?.commit.slice(0, 7) ?? "新的提交";
  return `${side}切换到 ${target}`;
});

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
  const result = await run("history", () => pullHistory(id.value, { direction: "pull" }), "拉取提交历史失败");
  if (result) toast.success(result.message || `已拉取 ${result.commits} 个提交`);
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

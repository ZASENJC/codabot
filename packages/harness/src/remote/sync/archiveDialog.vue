<template>
  <modalDialog
    :modelValue="Boolean(status)"
    title="归档工作树工程"
    width="520px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) close(); }">
    <div v-if="status && origin" class="archiveDialog">
      <dl class="facts">
        <dt>工程</dt>
        <dd dir="ltr">{{ status.binding.localDirectory }}</dd>
        <dt>分支</dt>
        <dd dir="ltr">{{ status.remoteHead?.branch ?? "（分离）" }}</dd>
        <dt>远端</dt>
        <dd dir="ltr">{{ hostAlias }}:{{ status.binding.remotePath }}</dd>
      </dl>

      <fieldset class="choiceBox">
        <legend>归档范围</legend>
        <label v-for="item in scopes" :key="item.value" class="choiceItem" :class="{ active: scope === item.value }">
          <input v-model="scope" type="radio" name="archiveScope" :value="item.value" :disabled="busy" />
          <span class="choiceTitle">{{ item.title }}</span>
          <span class="choiceHint">{{ item.hint }}</span>
        </label>
      </fieldset>

      <ul class="keepList">
        <li>分支与提交两端都保留，之后可在工作树菜单里重新打开</li>
        <li>本工程的会话并入主工程 {{ parentName }} 的会话列表</li>
        <li>没同步到远端的本机文件（如 .env）移入主工程的 .agent/archive/worktrees/，构建缓存（target/、node_modules/ 等）直接删除</li>
      </ul>

      <p v-if="blockedText" class="notice" role="status">{{ blockedText }}</p>
      <p v-if="remoteDirty" class="notice danger" role="alert">{{ remoteDirty }}</p>
      <p v-else-if="error" class="notice danger" role="alert">{{ error }}</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" :disabled="busy" @click="close">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="busy" :disabled="Boolean(blockedText)" @click="archive">
        {{ remoteDirty ? "存入 stash 并归档" : "归档" }}
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { HarnessSyncArchiveResult, HarnessSyncArchiveScope } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorCode } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { archiveWorktreeProject, syncErrorText } from "./syncApi";
import { baseName } from "./syncFormat";
import { useSyncStore } from "./syncStore";

// 归档工作树工程（设计 §3.4）：只归档本机，或两端归档；分支保留、会话并入主工程，成功后由页面切走并移出工程列表。
const emit = defineEmits<{ archived: [result: HarnessSyncArchiveResult, parentDirectory: string] }>();
const { toast, components: { actionButton, modalDialog } } = useHost();
const store = useSyncStore();
const session = useRemoteSession();

const scope = ref<HarnessSyncArchiveScope>("local");
const busy = ref(false);
const error = ref("");
// 两端归档时远端有未提交改动：后端列出后，主人确认再带 `stashRemote` 重试
const remoteDirty = ref("");

const scopes: { value: HarnessSyncArchiveScope; title: string; hint: string }[] = [
  { value: "local", title: "只归档本机", hint: "删除本机工作树文件夹，远端工作树原样保留，可继续在远端终端里用" },
  { value: "both", title: "两端归档", hint: "本机与远端工作树都删除；远端未提交的改动先存入 git stash，可用 git stash list 找回" },
];

const status = computed(() => {
  const request = store.archiveRequest.value;
  return request ? store.bindings.value[request.bindingId] : undefined;
});
const origin = computed(() => status.value?.binding.worktreeOf);
const parentName = computed(() => baseName(origin.value?.localMain ?? ""));
const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === status.value?.binding.hostId)?.alias ?? "远端");

// 后端同样会拦，这里先说明原因
const blockedText = computed(() => {
  const value = status.value;
  if (!value) return "";
  if (session.hostStates.value[value.binding.hostId]?.status !== "connected") return `需要先连接主机 ${hostAlias.value}：归档前要核对两端已同步。`;
  const parts: string[] = [];
  if (value.counts.pendingPush && value.binding.delivery !== "live") parts.push(`${value.counts.pendingPush} 个本机改动未推回远端`);
  if (value.counts.conflicts) parts.push(`${value.counts.conflicts} 个冲突未解决`);
  if (value.counts.pendingReview) parts.push(`${value.counts.pendingReview} 个待审改动`);
  if (parts.length) return `还有${parts.join("、")}，请先处理再归档。`;
  return value.pause && value.pause.kind !== "user" ? `同步已暂停：${value.pause.message}` : "";
});

function close() {
  if (busy.value) return;
  store.archiveRequest.value = null;
}

async function archive() {
  const value = status.value;
  const parent = origin.value?.localMain;
  if (!value || !parent || busy.value || blockedText.value) return;
  busy.value = true;
  error.value = "";
  try {
    const result = await archiveWorktreeProject(value.binding.bindingId, { scope: scope.value, stashRemote: Boolean(remoteDirty.value) });
    const parts = [result.sessions ? `${result.sessions} 个会话并入 ${parentName.value}` : ""];
    if (result.keptFiles) parts.push(`${result.keptFiles} 个本机文件保留在归档目录`);
    if (result.remoteStash) parts.push("远端改动已存入 git stash");
    toast.success([`已归档工作树 ${result.branch ?? baseName(result.localDirectory)}`, ...parts.filter(Boolean)].join(" · "));
    store.archiveRequest.value = null;
    emit("archived", result, parent);
  } catch (failure) {
    if (errorCode(failure) === "ARCHIVE_REMOTE_DIRTY") remoteDirty.value = syncErrorText(failure, "远端工作树有未提交改动");
    else error.value = syncErrorText(failure, "归档失败");
  } finally {
    busy.value = false;
  }
}

watch(() => store.archiveRequest.value?.bindingId, () => {
  scope.value = "local";
  error.value = "";
  remoteDirty.value = "";
});
watch(scope, () => { remoteDirty.value = ""; });
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.archiveDialog {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  font-size: var(--uiFontBodySm);
}

.facts {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: var(--uiSpace4) var(--uiSpace12);
  margin: 0;

  dt { color: var(--uiTextTertiary); }
  dd { margin: 0; overflow-wrap: anywhere; font-family: var(--uiFontMono); font-size: var(--uiFontCaption); }
}

.choiceBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  margin: 0;
  padding: 0;
  border: 0;

  legend {
    margin-bottom: var(--uiSpace4);
    padding: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }
}

.choiceItem {
  display: grid;
  grid-template-columns: auto 1fr;
  column-gap: var(--uiSpace6);
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  cursor: pointer;

  &.active { background: var(--uiBrandTintStrong); }
  input { grid-row: span 2; align-self: center; }
  .choiceTitle { font-weight: 600; }
  .choiceHint { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
}

.keepList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding-left: var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.notice {
  margin: 0;
  @include noticeBox("Warning");
  &.danger { @include noticeBox("Danger"); }
}
</style>

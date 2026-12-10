<template>
  <modalDialog
    :modelValue="Boolean(request)"
    title="开启同步到本地"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) emit('close'); }">
    <div v-if="request" class="syncDialog">
      <div class="fieldRow">
        <span class="fieldLabel">远端目录（{{ hostAlias }}）</span>
        <div class="dirRow">
          <input v-model.trim="remotePath" class="fieldInput" spellcheck="false" autocomplete="off" aria-label="远端目录" />
          <actionButton variant="secondary" size="small" @click="pickerOpen = true">浏览…</actionButton>
        </div>
      </div>

      <!-- 同步按工程配置：本机端限定在当前工程之内，可以是工程根目录或其中的子目录（不存在时开启同步时新建） -->
      <div class="fieldRow">
        <span class="fieldLabel">本机目录（当前工程内）</span>
        <template v-if="workspaceDirectory">
          <div class="dirRow">
            <span class="localPrefix" :title="workspaceDirectory" dir="ltr">{{ projectName }}/</span>
            <input v-model.trim="localSub" class="fieldInput" spellcheck="false" autocomplete="off" placeholder="留空即工程根目录" aria-label="工程内目录" />
            <actionButton variant="secondary" size="small" @click="localPickerOpen = true">浏览…</actionButton>
          </div>
          <p v-if="localProblem" class="notice danger" role="alert">{{ localProblem }}</p>
          <p v-else-if="overlapText" class="notice danger" role="alert">{{ overlapText }}</p>
          <p v-else class="fieldHint" dir="ltr">{{ localDirectory }}<template v-if="willCreate">（尚不存在，开启同步时新建）</template></p>
        </template>
        <p v-else class="notice" role="status">左侧尚未打开工程。同步只落在当前工程之内，请先打开工程。</p>
      </div>

      <div class="fieldRow">
        <span class="fieldLabel">同步范围</span>
        <filterEditor v-model="filter" :platformMismatch="platformMismatch" />
      </div>

      <section v-if="localDirectory && !localProblem" class="checkBox" aria-live="polite">
        <p v-if="!remotePath" class="checkLine">填写或浏览选择远端目录后自动预检两端目录。</p>
        <p v-else-if="checking" class="checkLine">正在预检两端目录…</p>
        <p v-else-if="notReady" class="notice" role="status">同步功能尚未就绪，暂时无法预检或创建同步。</p>
        <p v-else-if="checkError" class="notice danger" role="alert">{{ checkError }}</p>
        <template v-else-if="preflight">
          <p class="relationLine">{{ relationTexts[preflight.relation] }}</p>
          <div class="sideGrid">
            <div class="sideCard"><span class="sideTitle">本机</span><span>{{ sideText(preflight.local) }}</span></div>
            <div class="sideCard"><span class="sideTitle">远端</span><span>{{ sideText(preflight.remote) }}</span></div>
          </div>
          <div v-if="preflight.gitAlign" class="alignBox">
            <p class="alignTitle">{{ alignTitle }}</p>
            <p class="alignHint">{{ alignHint }}</p>
            <ul class="alignList">
              <li v-for="item in alignRows" :key="item.key" :title="item.samples.join('\n')"><span class="alignCount">{{ item.count }}</span>{{ item.label }}</li>
            </ul>
            <ul v-if="preflight.gitAlign.samples.conflict.length" class="sampleList" aria-label="两端都改了的文件">
              <li v-for="item in preflight.gitAlign.samples.conflict" :key="item" dir="ltr">{{ item }}</li>
            </ul>
            <p v-if="recordText" class="fieldHint">{{ recordText }}</p>
            <p v-if="followText" class="fieldHint">{{ followText }}</p>
            <p v-if="preflight.gitAlign.localAhead" class="notice" role="note">本机 git 有远端没有的提交（或两端已分叉），本机 git 不会跟随远端，这些提交改过的文件可能列为冲突。建议先把本机提交推到远端后再开启。</p>
          </div>
          <div v-else-if="preflight.differences" class="diffSample">
            仅本机 {{ preflight.differences.onlyLocal }} · 仅远端 {{ preflight.differences.onlyRemote }} · 内容不同 {{ preflight.differences.differing }}
            <ul v-if="preflight.differences.samples.length" class="sampleList">
              <li v-for="item in preflight.differences.samples.slice(0, 6)" :key="item" dir="ltr">{{ item }}</li>
            </ul>
          </div>
          <p v-for="item in preflight.warnings" :key="item" class="notice" role="note">{{ item }}</p>
          <p v-if="preflight.lockedBy" class="notice danger" role="alert">该本机目录已被「{{ preflight.lockedBy }}」的同步绑定占用。</p>
          <div v-else-if="preflight.existingBindingId" class="notice" role="status">
            该目录与远端目录已存在同步绑定。
            <button type="button" class="linkButton" @click="openExisting(preflight.existingBindingId)">查看设置</button>
          </div>
          <fieldset v-else-if="preflight.needsChoice" class="choiceBox">
            <legend>两端都有内容且存在差异，请选择初始化方向（无默认，被覆盖的一方会先进入回收目录）</legend>
            <label v-for="item in choices" :key="item.value" class="choiceItem" :class="{ active: initial === item.value }">
              <input v-model="initial" type="radio" name="syncInitial" :value="item.value" />
              <span class="choiceTitle">{{ item.title }}<span v-if="riskText(item.value)" class="choiceRisk">{{ riskText(item.value) }}</span></span>
              <span class="choiceHint">{{ item.hint }}</span>
            </label>
            <p v-if="overwriteWarning" class="notice danger" role="alert">{{ overwriteWarning }}</p>
          </fieldset>
          <p class="modeLine">开启时先按上面的方式对齐一次。之后两端改动只检测、不会自动同步：远端有改动时弹出提示，点「同步到本机」才拉取；本机改动列入「待推回」，点「推回远端」才推送。</p>
        </template>
      </section>

      <div class="fieldRow">
        <span class="fieldLabel">构建预设（可选）</span>
        <presetEditor v-model="presets" />
      </div>
      <p v-if="error" class="notice danger" role="alert">{{ error }}</p>
      <dirTreePicker v-model="pickerOpen" :title="`选择远端目录（${hostAlias}）`" :source="remoteSource" :initialPath="remotePath" @pick="remotePath = $event" />
      <dirTreePicker v-if="projectSource" v-model="localPickerOpen" title="选择本机目录（当前工程内）" :source="projectSource" :initialPath="localRelative" @pick="localSub = $event" />
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('close')">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="creating" :disabled="!canCreate" @click="create">开启同步</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type {
  HarnessSyncBindingInput,
  HarnessSyncBuildPreset,
  HarnessSyncFilter,
  HarnessSyncInitial,
  HarnessSyncPreflight,
  HarnessSyncRelation,
  HarnessSyncSidePreflight,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorCode } from "../remoteApi";
import type { SyncDialogRequest } from "../syncEntry";
import { useRemoteSession } from "../remoteSession";
import dirTreePicker from "../files/dirTreePicker.vue";
import { projectDirSource, projectJoin, projectRelative, remoteDirSource } from "../files/dirSources";
import filterEditor from "./filterEditor.vue";
import presetEditor from "./presetEditor.vue";
import { createBinding, isNotReady, preflightSync, syncErrorText } from "./syncApi";
import { baseName, formatBytes, formatTime, pathWithin, ruleProblems, samePath } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const props = defineProps<{ request: SyncDialogRequest | null }>();
const emit = defineEmits<{ close: [] }>();

const host = useHost();
const { toast, components: { modalDialog, actionButton } } = host;
const session = useRemoteSession();
const store = useSyncStore();

const relationTexts: Record<HarnessSyncRelation, string> = {
  bothEmpty: "两端都是空目录，将直接开始镜像。",
  localEmpty: "本机目录为空，将从远端拉取全部内容。",
  remoteEmpty: "远端目录为空。",
  identical: "两端内容一致。",
  sameCommit: "两端是同一个 git 提交，仅工作区改动不同。",
  differentCommit: "两端 git 提交不同。",
  diverged: "两端内容不同。",
};
const choices: { value: HarnessSyncInitial; title: string; hint: string }[] = [
  { value: "remote", title: "以远端为准", hint: "本机的差异文件被远端版本覆盖，旧版本先进入回收目录。" },
  { value: "local", title: "以本地为准", hint: "远端的差异文件被本机版本覆盖，旧版本先进入远端回收目录。" },
  { value: "merge", title: "双向合并", hint: "只在一端存在的文件互补，两端都改过的文件进入冲突列表由你处理。" },
];

const remotePath = ref("");
const pickerOpen = ref(false);
// 工程内的本机目录：相对工程根，留空即工程根目录
const localSub = ref("");
const localPickerOpen = ref(false);
const filter = ref<HarnessSyncFilter>({ mode: "gitignore", syncEnv: false });
const presets = ref<HarnessSyncBuildPreset[]>([]);
const initial = ref<HarnessSyncInitial | "">("");
const preflight = ref<HarnessSyncPreflight | null>(null);
const checking = ref(false);
const checkError = ref("");
const notReady = ref(false);
const creating = ref(false);
const error = ref("");

// 所选方向会覆盖某端未提交的改动时点名提示（被覆盖的旧版本进回收目录，保留 7 天）
function riskText(choice: HarnessSyncInitial) {
  const diff = preflight.value?.differences;
  if (choice === "remote" && diff?.localDirty.count) return `会覆盖本机 ${diff.localDirty.count} 个未提交改动`;
  if (choice === "local" && diff?.remoteDirty.count) return `会覆盖远端 ${diff.remoteDirty.count} 个未提交改动`;
  return "";
}

const overwriteWarning = computed(() => {
  const diff = preflight.value?.differences;
  const list = (samples: string[], count: number) => `${samples.join("、")}${count > samples.length ? ` 等 ${count} 个` : ""}`;
  if (initial.value === "remote" && diff?.localDirty.count) {
    return `本机有 ${diff.localDirty.count} 个未提交的改动与远端不同，以远端为准会用远端版本覆盖它们（旧版本进回收目录，保留 7 天）：${list(diff.localDirty.samples, diff.localDirty.count)}。不确定时请选「双向合并」，或先在本机提交或 git stash。`;
  }
  if (initial.value === "local" && diff?.remoteDirty.count) {
    return `远端有 ${diff.remoteDirty.count} 个未提交的改动与本机不同，以本地为准会用本机版本覆盖它们（旧版本进远端回收目录，保留 7 天）：${list(diff.remoteDirty.samples, diff.remoteDirty.count)}。不确定时请选「双向合并」。`;
  }
  return "";
});

// 本机端限定在当前工程之内：已存在的目录按 `current` 落点绑定，尚不存在的按 `dedicated` 落点由后端开启时新建。
const workspaceDirectory = computed(() => store.workspaceDirectory.value);
const projectName = computed(() => baseName(workspaceDirectory.value));
const workspaceFiles = host.useWorkspaceFiles(() => workspaceDirectory.value || undefined);
const projectSource = computed(() => (workspaceDirectory.value ? projectDirSource(workspaceFiles, workspaceDirectory.value) : null));
const remoteSource = computed(() => remoteDirSource(props.request?.hostId ?? ""));
const localCheck = computed(() => {
  if (!workspaceDirectory.value) return { relative: "", problem: "" };
  try {
    return { relative: projectRelative(workspaceDirectory.value, localSub.value), problem: "" };
  } catch (failure) {
    return { relative: "", problem: failure instanceof Error ? failure.message : "本机目录无效" };
  }
});
const localRelative = computed(() => localCheck.value.relative);
const localProblem = computed(() => localCheck.value.problem);
const localDirectory = computed(() => (workspaceDirectory.value && !localProblem.value ? projectJoin(workspaceDirectory.value, localRelative.value) : ""));
// 同一本机目录的绑定由预检提示；上下级目录互相包含的另行拦下（后端同样拒绝）
const overlap = computed(() => {
  const dir = localDirectory.value;
  if (!dir) return undefined;
  return store.list.value.find(item => !samePath(item.binding.localDirectory, dir) && (pathWithin(item.binding.localDirectory, dir) || pathWithin(dir, item.binding.localDirectory)));
});
const overlapText = computed(() => {
  const other = overlap.value?.binding.localDirectory;
  if (!other) return "";
  const shown = pathWithin(other, workspaceDirectory.value) ? `${projectName.value}/${projectRelative(workspaceDirectory.value, other)}`.replace(/\/$/, "") : other;
  return `与已有同步目录「${shown}」互相包含，不能嵌套同步，请换一个目录。`;
});
// 按 git 对齐的预计结果：只列有数量的几类，悬停看样本
const alignRows = computed(() => {
  const plan = preflight.value?.gitAlign;
  if (!plan) return [];
  return [
    { key: "pull", count: plan.pull, label: "从远端更新", samples: plan.samples.pull },
    { key: "delete", count: plan.delete, label: "远端已删除，删除本机旧文件（先进回收目录）", samples: plan.samples.delete },
    { key: "keep", count: plan.keep, label: "只有本机改了，保留并列入「待推回」", samples: plan.samples.keep },
    { key: "conflict", count: plan.conflict, label: "两端都改了：能合并的自动合并，其余进冲突", samples: plan.samples.conflict },
    { key: "same", count: plan.same, label: "两端已一致", samples: [] as string[] },
  ].filter(item => item.count > 0);
});
// 远端不是 git 仓库、只靠旧绑定的同步记录对齐时换个说法
const alignTitle = computed(() => (preflight.value?.gitAlign?.remoteHead ? "按 git 对齐" : "按上次同步记录对齐"));
const alignHint = computed(() =>
  preflight.value?.gitAlign?.remoteHead
    ? "远端是 git 仓库：本机里属于远端历史的旧版本直接更新为远端版本，只有本机改了的留在「待推回」，两端都改了的才算冲突。开启时不改动远端。"
    : "这对目录以前同步过：本机仍是上次同步内容的直接更新为远端版本，只有本机改了的留在「待推回」，两端都改了的才算冲突。开启时不改动远端。",
);
const recordText = computed(() => {
  const plan = preflight.value?.gitAlign;
  if (!plan?.recordAt || !plan.byRecord) return "";
  return `其中 ${plan.byRecord} 个按 ${formatTime(plan.recordAt)} 删除的旧绑定留下的同步记录判断（本机仍是当时从远端同步来的内容）。`;
});
const followText = computed(() => {
  const plan = preflight.value?.gitAlign;
  const head = plan?.remoteHead;
  if (!plan?.follow || !head) return "";
  return `对齐后本机 git 跟到远端 ${head.branch ?? "分离 HEAD"}@${head.commit.slice(0, 7)}（远端提交先取入本机）。`;
});
const willCreate = computed(() => preflight.value?.local.exists === false);
const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === props.request?.hostId)?.alias ?? "远端主机");
const platformMismatch = computed(() => {
  const local = preflight.value?.local;
  const remote = preflight.value?.remote;
  if (!local || !remote) return "";
  const differs = (left?: string, right?: string) => Boolean(left && right && left !== right);
  if (!differs(local.os, remote.os) && !differs(local.arch, remote.arch)) return "";
  return `本机 ${local.os ?? "?"}/${local.arch ?? "?"}，远端 ${remote.os ?? "?"}/${remote.arch ?? "?"}`;
});

function sideText(side: HarnessSyncSidePreflight) {
  if (!side.exists) return "目录不存在，将自动创建";
  if (side.empty) return "空目录";
  const parts = [`${side.files} 个文件 · ${formatBytes(side.bytes)}`];
  if (side.isGit) parts.push(`git ${side.head?.branch ?? "游离"}@${side.head?.commit.slice(0, 7) ?? "?"}${side.dirtyFiles ? ` · ${side.dirtyFiles} 处改动` : ""}`);
  return parts.join(" · ");
}

function resetForm(next: SyncDialogRequest) {
  remotePath.value = next.remotePath;
  pickerOpen.value = false;
  localSub.value = "";
  localPickerOpen.value = false;
  filter.value = { mode: "gitignore", syncEnv: false };
  presets.value = [];
  initial.value = "";
  preflight.value = null;
  checkError.value = "";
  notReady.value = false;
  error.value = "";
}

watch(() => props.request, next => { if (next) resetForm(next); });

const cleanFilter = computed<HarnessSyncFilter>(() => {
  if (filter.value.mode !== "custom") return { mode: filter.value.mode, syncEnv: filter.value.mode === "gitignore" ? filter.value.syncEnv === true : undefined };
  return { mode: "custom", rules: (filter.value.rules ?? []).map(item => item.trimEnd()).filter(item => item.trim()) };
});

let checkTimer: ReturnType<typeof setTimeout> | undefined;
let checkSeq = 0;

async function runPreflight() {
  const request = props.request;
  if (!request || !remotePath.value || !localDirectory.value) return;
  const seq = ++checkSeq;
  checking.value = true;
  try {
    const result = await preflightSync({ hostId: request.hostId, remotePath: remotePath.value, localDirectory: localDirectory.value, landing: "current", filter: cleanFilter.value });
    if (seq !== checkSeq) return;
    preflight.value = result;
    checkError.value = "";
    notReady.value = false;
    if (!result.needsChoice) initial.value = "";
  } catch (failure) {
    if (seq !== checkSeq) return;
    preflight.value = null;
    notReady.value = isNotReady(failure);
    checkError.value = notReady.value ? "" : syncErrorText(failure, "预检失败");
  } finally {
    if (seq === checkSeq) checking.value = false;
  }
}

watch(
  () => [props.request, remotePath.value, localDirectory.value, JSON.stringify(cleanFilter.value)] as const,
  () => {
    if (checkTimer) clearTimeout(checkTimer);
    // 两端目录未齐（没打开工程或远端目录为空）时不预检，界面分别提示
    if (!props.request || !remotePath.value || !localDirectory.value) { checkSeq += 1; checking.value = false; preflight.value = null; checkError.value = ""; return; }
    checking.value = true;
    checkTimer = setTimeout(() => void runPreflight(), 350);
  },
);
onBeforeUnmount(() => { if (checkTimer) clearTimeout(checkTimer); });

const cleanPresets = computed(() => presets.value.map(item => ({ ...item, name: item.name.trim(), command: item.command.trim() })).filter(item => item.name || item.command));
const presetsValid = computed(() => cleanPresets.value.every(item => item.name && item.command));
const rulesValid = computed(() => filter.value.mode !== "custom" || !ruleProblems(filter.value.rules).length);

const canCreate = computed(() => {
  const result = preflight.value;
  if (!result || checking.value || creating.value || notReady.value) return false;
  if (result.lockedBy || result.existingBindingId) return false;
  if (result.needsChoice && !initial.value) return false;
  return Boolean(localDirectory.value && !overlap.value && remotePath.value && presetsValid.value && rulesValid.value);
});

function openExisting(bindingId: string) {
  emit("close");
  store.openSettings(bindingId);
}

async function create() {
  const request = props.request;
  if (!request || !canCreate.value) return;
  creating.value = true;
  error.value = "";
  try {
    const input: HarnessSyncBindingInput = {
      hostId: request.hostId,
      remotePath: remotePath.value,
      localDirectory: localDirectory.value,
      // 预检时本机目录还不存在：由后端按独立落点新建（要求新目录或空目录）
      landing: preflight.value?.local.exists === false ? "dedicated" : "current",
      filter: cleanFilter.value,
      buildPresets: cleanPresets.value,
    };
    if (preflight.value?.gitAlign) input.initial = "git";
    else if (preflight.value?.needsChoice && initial.value) input.initial = initial.value;
    const status = await createBinding(input);
    store.apply(status);
    toast.success("已开启同步到本地");
    emit("close");
  } catch (failure) {
    error.value = syncErrorText(failure, "开启同步失败");
    if (errorCode(failure) === "INITIAL_REQUIRED") void runPreflight();
  } finally {
    creating.value = false;
  }
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.syncDialog {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 68vh;
  overflow-y: auto;
}

.fieldRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.fieldInput {
  @include fieldInput;
  flex: 1;
  min-width: 0;
}

.fieldHint {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  word-break: break-all;
}

.dirRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
}

.localPrefix {
  flex-shrink: 1;
  max-width: 40%;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.checkBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontBodySm);

  p { margin: 0; }
}

.checkLine,
.relationLine { color: var(--uiTextSecondary); }

.sideGrid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: var(--uiSpace6);
}

.sideCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  .sideTitle { color: var(--uiTextPrimary); font-weight: 600; }
}

.diffSample {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.sampleList {
  margin: var(--uiSpace4) 0 0;
  padding-left: var(--uiSpace16);
  font-family: var(--uiFontMono);
}

.alignBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);

  .alignTitle { color: var(--uiTextPrimary); font-weight: 600; }
  .alignHint { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
}

.alignList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: 0;
  list-style: none;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  .alignCount {
    display: inline-block;
    min-width: 3.5em;
    margin-right: var(--uiSpace6);
    color: var(--uiTextPrimary);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
}

.modeLine {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.notice {
  @include noticeBox("Warning");
  &.danger { @include noticeBox("Danger"); }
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
    color: var(--uiWarningText);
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

  &.active { background: var(--uiFillStrong); }
  input { grid-row: span 2; align-self: center; }
  .choiceTitle { font-weight: 600; }
  .choiceHint { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
  .choiceRisk { margin-left: var(--uiSpace6); color: var(--uiDangerText); font-size: var(--uiFontCaption); font-weight: 500; }
}

// 设计规范 §11.1 link：主文字 + 35% 下划线，悬停加深，键盘焦点叠品牌色 16% 底板。
.linkButton {
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: inherit;
  font: inherit;
  text-decoration: underline;
  text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
  text-underline-offset: 3px;
  cursor: pointer;

  &:hover { text-decoration-color: currentColor; }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
}
</style>

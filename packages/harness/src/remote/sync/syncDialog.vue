<template>
  <modalDialog
    :modelValue="Boolean(request)"
    title="开启同步到本地"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) emit('close'); }">
    <div v-if="request" class="syncDialog">
      <label class="fieldRow">
        <span class="fieldLabel">远端目录（{{ hostAlias }}）</span>
        <input v-model.trim="remotePath" class="fieldInput" spellcheck="false" autocomplete="off" aria-label="远端目录" />
      </label>

      <div class="fieldRow">
        <span class="fieldLabel">落点</span>
        <div class="landingRow" role="radiogroup" aria-label="落点">
          <button type="button" role="radio" class="landingItem" :class="{ active: landing === 'dedicated' }" :aria-checked="landing === 'dedicated'" @click="landing = 'dedicated'">
            <span class="landingTitle">方式 A：独立本地目录</span>
            <span class="landingHint">新建或指定一个本机目录，镜像后登记为最近工程</span>
          </button>
          <button
            type="button"
            role="radio"
            class="landingItem"
            :class="{ active: landing === 'current' }"
            :aria-checked="landing === 'current'"
            :disabled="!workspaceDirectory"
            :title="workspaceDirectory ? '' : '左侧尚未打开工作区'"
            @click="landing = 'current'">
            <span class="landingTitle">方式 B：当前工作区</span>
            <span class="landingHint">{{ workspaceDirectory ? baseName(workspaceDirectory) : "左侧尚未打开工作区" }}</span>
          </button>
        </div>
        <div v-if="landing === 'dedicated'" class="dirRow">
          <input v-model.trim="dedicatedDirectory" class="fieldInput" spellcheck="false" autocomplete="off" placeholder="本机目录（留空则使用建议目录）" aria-label="本机目录" />
          <actionButton variant="secondary" size="small" :disabled="picking" @click="pickDirectory">选择…</actionButton>
        </div>
        <p v-else class="fieldHint" dir="ltr">{{ workspaceDirectory }}</p>
      </div>

      <div class="fieldRow">
        <span class="fieldLabel">同步范围</span>
        <filterEditor v-model="filter" :platformMismatch="platformMismatch" />
      </div>

      <section class="checkBox" aria-live="polite">
        <p v-if="checking" class="checkLine">正在预检两端目录…</p>
        <p v-else-if="notReady" class="notice" role="status">同步功能尚未就绪，暂时无法预检或创建同步。</p>
        <p v-else-if="checkError" class="notice danger" role="alert">{{ checkError }}</p>
        <template v-else-if="preflight">
          <p class="relationLine">{{ relationTexts[preflight.relation] }}</p>
          <div class="sideGrid">
            <div class="sideCard"><span class="sideTitle">本机</span><span>{{ sideText(preflight.local) }}</span></div>
            <div class="sideCard"><span class="sideTitle">远端</span><span>{{ sideText(preflight.remote) }}</span></div>
          </div>
          <div v-if="preflight.differences" class="diffSample">
            仅本机 {{ preflight.differences.onlyLocal }} · 仅远端 {{ preflight.differences.onlyRemote }} · 内容不同 {{ preflight.differences.differing }}
            <ul v-if="preflight.differences.samples.length" class="sampleList">
              <li v-for="item in preflight.differences.samples.slice(0, 6)" :key="item" dir="ltr">{{ item }}</li>
            </ul>
          </div>
          <p v-for="item in preflight.warnings" :key="item" class="notice" role="note">{{ item }}</p>
          <p v-if="preflight.lockedBy" class="notice danger" role="alert">该目录已被「{{ preflight.lockedBy }}」的同步绑定占用，请换一个目录。</p>
          <div v-else-if="preflight.existingBindingId" class="notice" role="status">
            该目录与远端目录已存在同步绑定。
            <button type="button" class="linkButton" @click="openExisting(preflight.existingBindingId)">查看设置</button>
          </div>
          <fieldset v-else-if="preflight.needsChoice" class="choiceBox">
            <legend>两端都有内容且存在差异，请选择初始化方向（无默认，被覆盖的一方会先进入回收目录）</legend>
            <label v-for="item in choices" :key="item.value" class="choiceItem" :class="{ active: initial === item.value }">
              <input v-model="initial" type="radio" name="syncInitial" :value="item.value" />
              <span class="choiceTitle">{{ item.title }}</span>
              <span class="choiceHint">{{ item.hint }}</span>
            </label>
          </fieldset>
        </template>
      </section>

      <div class="fieldRow">
        <span class="fieldLabel">构建预设（可选）</span>
        <presetEditor v-model="presets" />
      </div>
      <p v-if="error" class="notice danger" role="alert">{{ error }}</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('close')">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="creating" :disabled="!canCreate" @click="create">开启同步</actionButton>
    </template>
    <workspacePicker ref="pickerRef" hideTrigger />
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type {
  HarnessSyncBindingInput,
  HarnessSyncBuildPreset,
  HarnessSyncFilter,
  HarnessSyncInitial,
  HarnessSyncLanding,
  HarnessSyncPreflight,
  HarnessSyncRelation,
  HarnessSyncSidePreflight,
} from "@coda/contracts/harnessRemote";
import { useHost, type WorkspacePickerHandle } from "../../host";
import { errorCode } from "../remoteApi";
import type { SyncDialogRequest } from "../syncEntry";
import { useRemoteSession } from "../remoteSession";
import filterEditor from "./filterEditor.vue";
import presetEditor from "./presetEditor.vue";
import { createBinding, isNotReady, preflightSync, syncErrorText } from "./syncApi";
import { baseName, formatBytes, ruleProblems } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const props = defineProps<{ request: SyncDialogRequest | null }>();
const emit = defineEmits<{ close: [] }>();

const { toast, workspace, components: { modalDialog, actionButton, workspacePicker } } = useHost();
const session = useRemoteSession();
const store = useSyncStore();

const relationTexts: Record<HarnessSyncRelation, string> = {
  bothEmpty: "两端都是空目录，将直接开始镜像。",
  localEmpty: "本机目录为空，将从远端拉取全部内容。",
  remoteEmpty: "远端目录为空。",
  identical: "两端内容一致。",
  sameCommit: "两端是同一个 git 提交，仅工作区改动不同。",
  differentCommit: "两端 git 提交不同，建议先对齐历史再开启同步。",
  diverged: "两端内容已经分叉。",
};
const choices: { value: HarnessSyncInitial; title: string; hint: string }[] = [
  { value: "remote", title: "以远端为准", hint: "本机的差异文件被远端版本覆盖，旧版本先进入回收目录。" },
  { value: "local", title: "以本地为准", hint: "远端的差异文件被本机版本覆盖，旧版本先进入远端回收目录。" },
  { value: "merge", title: "双向合并", hint: "只在一端存在的文件互补，两端都改过的文件进入冲突列表由你处理。" },
];

const pickerRef = ref<WorkspacePickerHandle>();
const picking = computed(() => Boolean(pickerRef.value?.selecting));
const remotePath = ref("");
const landing = ref<HarnessSyncLanding>("dedicated");
const dedicatedDirectory = ref("");
const filter = ref<HarnessSyncFilter>({ mode: "gitignore", syncEnv: false });
const presets = ref<HarnessSyncBuildPreset[]>([]);
const initial = ref<HarnessSyncInitial | "">("");
const preflight = ref<HarnessSyncPreflight | null>(null);
const checking = ref(false);
const checkError = ref("");
const notReady = ref(false);
const creating = ref(false);
const error = ref("");

const workspaceDirectory = computed(() => store.workspaceDirectory.value);
const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === props.request?.hostId)?.alias ?? "远端主机");
const localDirectory = computed(() => (landing.value === "current" ? workspaceDirectory.value : dedicatedDirectory.value));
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

// 远端目录名与工作区目录名一致才认为是同一项目，默认方式 B；否则默认独立目录。
function resetForm(next: SyncDialogRequest) {
  remotePath.value = next.remotePath;
  const workspaceName = workspaceDirectory.value ? baseName(workspaceDirectory.value) : "";
  landing.value = workspaceName && workspaceName === baseName(next.remotePath) ? "current" : "dedicated";
  dedicatedDirectory.value = "";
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
  if (!request || !remotePath.value) return;
  const seq = ++checkSeq;
  checking.value = true;
  try {
    const result = await preflightSync({ hostId: request.hostId, remotePath: remotePath.value, localDirectory: localDirectory.value, landing: landing.value, filter: cleanFilter.value });
    if (seq !== checkSeq) return;
    preflight.value = result;
    checkError.value = "";
    notReady.value = false;
    if (!result.needsChoice) initial.value = "";
    if (landing.value === "dedicated" && !dedicatedDirectory.value && result.suggestedLocalDirectory) dedicatedDirectory.value = result.suggestedLocalDirectory;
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
  () => [props.request, remotePath.value, landing.value, localDirectory.value, JSON.stringify(cleanFilter.value)] as const,
  () => {
    if (checkTimer) clearTimeout(checkTimer);
    if (!props.request) { checkSeq += 1; return; }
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
  return Boolean(localDirectory.value && remotePath.value && presetsValid.value && rulesValid.value);
});

async function pickDirectory() {
  const chosen = await pickerRef.value?.chooseDirectory();
  if (chosen) dedicatedDirectory.value = chosen;
}

function openExisting(bindingId: string) {
  emit("close");
  store.openSettings(bindingId);
}

// 方式 A 新建的目录登记进 Harness 最近工程；失败只提示，不影响同步。
async function registerProject(directory: string) {
  try {
    await workspace.addProject(directory);
  } catch (failure) {
    toast.warning(`同步已开启，但未能把目录加入最近工程：${syncErrorText(failure, "登记失败")}`);
  }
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
      landing: landing.value,
      filter: cleanFilter.value,
      buildPresets: cleanPresets.value,
    };
    if (preflight.value?.needsChoice && initial.value) input.initial = initial.value;
    const status = await createBinding(input);
    store.apply(status);
    if (landing.value === "dedicated") void registerProject(status.binding.localDirectory);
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

.landingRow {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: var(--uiSpace6);
}

.landingItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
  &.active { background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }

  .landingTitle { font-size: var(--uiFontBodySm); font-weight: 600; }
  .landingHint { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
}

.dirRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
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

  &.active { background: var(--uiBrandTintStrong); }
  input { grid-row: span 2; align-self: center; }
  .choiceTitle { font-weight: 600; }
  .choiceHint { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
}

.linkButton {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  cursor: pointer;
}
</style>

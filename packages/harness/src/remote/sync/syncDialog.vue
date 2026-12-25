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

      <section v-if="localDirectory && !localProblem" class="checkBox" aria-live="polite">
        <p v-if="!remotePath" class="checkLine">填写或浏览选择远端目录后自动预检两端目录。</p>
        <p v-else-if="checking" class="checkLine">正在预检两端目录…</p>
        <p v-else-if="notReady" class="notice" role="status">同步功能尚未就绪，暂时无法预检或创建同步。</p>
        <p v-else-if="checkError" class="notice danger" role="alert">{{ checkError }}</p>
        <template v-else-if="preflight">
          <div class="sideGrid">
            <div class="sideCard"><span class="sideTitle">本机</span><span>{{ sideText(preflight.local) }}</span></div>
            <div class="sideCard"><span class="sideTitle">远端</span><span>{{ sideText(preflight.remote) }}</span></div>
          </div>
          <p v-if="preflight.plan === 'blocked'" class="notice danger" role="alert">{{ preflight.problem }}</p>
          <p v-else class="relationLine">{{ planTexts[preflight.plan] }}</p>
          <p v-for="item in preflight.warnings" :key="item" class="notice" role="note">{{ item }}</p>
          <p v-if="preflight.lockedBy" class="notice danger" role="alert">该本机目录已被「{{ preflight.lockedBy }}」的同步绑定占用。</p>
          <div v-else-if="preflight.existingBindingId" class="notice" role="status">
            该目录与远端目录已存在同步绑定。
            <button type="button" class="linkButton" @click="openExisting(preflight.existingBindingId)">查看设置</button>
          </div>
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
  HarnessSyncPlan,
  HarnessSyncPreflight,
  HarnessSyncSidePreflight,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import type { SyncDialogRequest } from "../syncEntry";
import { useRemoteSession } from "../remoteSession";
import dirTreePicker from "../files/dirTreePicker.vue";
import { projectDirSource, projectJoin, projectRelative, remoteDirSource } from "../files/dirSources";
import presetEditor from "./presetEditor.vue";
import { createBinding, isNotReady, preflightSync, syncErrorText } from "./syncApi";
import { baseName, headText, pathWithin, samePath } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const props = defineProps<{ request: SyncDialogRequest | null }>();
const emit = defineEmits<{ close: [] }>();

const host = useHost();
const { toast, components: { modalDialog, actionButton } } = host;
const session = useRemoteSession();
const store = useSyncStore();

const planTexts: Record<Exclude<HarnessSyncPlan, "blocked">, string> = {
  clone: "本机目录为空：开启时新建仓库并检出远端当前的提交。之后两端只交换提交，点按钮才同步，未提交的改动不会传输。",
  adopt: "两端是同一个 Git 仓库：开启时不改动任何文件。之后两端只交换提交，点按钮才同步，未提交的改动不会传输。",
  files: "有一端没有 Git，不能按提交同步，开启时不改动任何文件。开启联调后，选中的终端跑本机命令前会直接同步文件；要按提交同步，两端须是同一个 Git 仓库。",
};

const remotePath = ref("");
const pickerOpen = ref(false);
// 工程内的本机目录：相对工程根，留空即工程根目录
const localSub = ref("");
const localPickerOpen = ref(false);
// 只用于联调直接同步，开启后可在同步设置里改
const filter: HarnessSyncFilter = { mode: "gitignore", syncEnv: false };
const presets = ref<HarnessSyncBuildPreset[]>([]);
const preflight = ref<HarnessSyncPreflight | null>(null);
const checking = ref(false);
const checkError = ref("");
const notReady = ref(false);
const creating = ref(false);
const error = ref("");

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
const willCreate = computed(() => preflight.value?.local.exists === false);
const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === props.request?.hostId)?.alias ?? "远端主机");
function sideText(side: HarnessSyncSidePreflight) {
  if (!side.exists) return "目录不存在，将自动创建";
  if (side.empty) return "空目录";
  if (!side.isGit) return "没有 Git";
  const parts = [side.head ? headText(side.head) : "还没有提交"];
  if (side.dirtyFiles) parts.push(`${side.dirtyFiles} 处未提交的改动`);
  return parts.join(" · ");
}

function resetForm(next: SyncDialogRequest) {
  remotePath.value = next.remotePath;
  pickerOpen.value = false;
  localSub.value = "";
  localPickerOpen.value = false;
  presets.value = [];
  preflight.value = null;
  checkError.value = "";
  notReady.value = false;
  error.value = "";
}

watch(() => props.request, next => { if (next) resetForm(next); });

let checkTimer: ReturnType<typeof setTimeout> | undefined;
let checkSeq = 0;

async function runPreflight() {
  const request = props.request;
  if (!request || !remotePath.value || !localDirectory.value) return;
  const seq = ++checkSeq;
  checking.value = true;
  try {
    const result = await preflightSync({ hostId: request.hostId, remotePath: remotePath.value, localDirectory: localDirectory.value, landing: "current", filter });
    if (seq !== checkSeq) return;
    preflight.value = result;
    checkError.value = "";
    notReady.value = false;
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
  () => [props.request, remotePath.value, localDirectory.value] as const,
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

const canCreate = computed(() => {
  const result = preflight.value;
  if (!result || checking.value || creating.value || notReady.value) return false;
  if (result.plan === "blocked" || result.lockedBy || result.existingBindingId) return false;
  return Boolean(localDirectory.value && !overlap.value && remotePath.value && presetsValid.value);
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
      filter,
      buildPresets: cleanPresets.value,
    };
    const status = await createBinding(input);
    store.apply(status);
    toast.success("已开启同步到本地");
    emit("close");
  } catch (failure) {
    error.value = syncErrorText(failure, "开启同步失败");
    void runPreflight();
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

.notice {
  @include noticeBox("Warning");
  &.danger { @include noticeBox("Danger"); }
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

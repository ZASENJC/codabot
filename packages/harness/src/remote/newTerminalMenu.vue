<template>
  <popoverPanel
    v-model:visible="open"
    trigger="click"
    placement="bottom-end"
    :offset="6"
    :width="288"
    :popperStyle="{ padding: '8px' }"
    panelLabel="新建终端">
    <template #reference>
      <button type="button" class="plusButton" aria-label="新建终端" title="新建终端" aria-haspopup="dialog" :aria-expanded="open" :disabled="opening">
        <icon-plus :size="15" aria-hidden="true" />
      </button>
    </template>

    <div class="newTerminal">
      <template v-if="!creating">
        <div class="spaceList" role="radiogroup" aria-label="工作区">
          <button
            v-for="item in workspaces"
            :key="item.path"
            type="button"
            role="radio"
            class="spaceRow"
            :aria-checked="samePath(item.path, selected)"
            :title="item.path"
            @click="selected = item.path">
            <component :is="kindIcons[item.kind]" :size="15" aria-hidden="true" />
            <span class="spaceName">{{ item.name }}</span>
            <span class="spaceMeta">{{ item.meta }}</span>
            <icon-check class="spaceCheck" :size="14" aria-hidden="true" />
          </button>
        </div>
        <button type="button" class="spaceRow addRow" @click="startCreate">
          <icon-plus :size="15" aria-hidden="true" /><span class="spaceName">新建工作区</span>
        </button>
      </template>

      <div v-else class="createBox">
        <div class="createHead">
          <button type="button" class="backButton" aria-label="返回" title="返回" :disabled="Boolean(busy)" @click="creating = false">
            <icon-chevron-left :size="15" aria-hidden="true" />
          </button>
          <div class="sourceList">
            <button
              v-for="item in repos"
              :key="item.key"
              type="button"
              class="sourceChip"
              :aria-pressed="item.key === repo?.key"
              :title="`在 ${item.name} 新建分支与工作树`"
              :disabled="Boolean(busy)"
              @click="repoKey = item.key">
              <icon-git-branch :size="13" aria-hidden="true" /><span>{{ item.name }}</span>
            </button>
            <button type="button" class="sourceChip" aria-pressed="false" title="选择或新建远端文件夹" :disabled="Boolean(busy)" @click="pickFolder">
              <icon-folder-plus :size="13" aria-hidden="true" /><span>文件夹…</span>
            </button>
          </div>
        </div>
        <label class="branchLine" :title="`从 ${repo?.base} 分出；远端已有同名分支时直接检出`">
          <span class="branchBase">{{ repo?.base }}</span>
          <icon-arrow-right :size="13" aria-hidden="true" />
          <input ref="branchInput" v-model.trim="branch" dir="ltr" spellcheck="false" autocomplete="off" placeholder="feat/login" aria-label="新分支名" :disabled="Boolean(busy)" />
        </label>
        <p v-if="branch && problem" class="problem" role="status">{{ problem }}</p>
        <p v-else class="mirrorLine" title="远端与本机各建一个工作树，并切到对应的新工程">
          <icon-server :size="13" aria-hidden="true" /><icon-arrows-left-right :size="12" aria-hidden="true" /><icon-device-laptop :size="13" aria-hidden="true" />
          <span dir="ltr">{{ repo?.name }}.worktrees/{{ worktreeDirName(branch) || "…" }}</span>
        </p>
      </div>

      <div class="launchGrid" role="group" aria-label="打开">
        <button v-for="item in launchOptions" :key="item.launch" type="button" class="launchTile" :disabled="!ready" :aria-label="`打开 ${item.label}`" @click="launch(item.launch)">
          <component :is="spinnerIcon" v-if="busy && launching === item.launch" :size="20" />
          <launchIcon v-else :launch="item.launch" :size="20" />
          <span>{{ item.short }}</span>
        </button>
      </div>
    </div>
  </popoverPanel>
  <dirTreePicker v-model="pickerOpen" :title="`选择工作区（${host.alias}）`" :source="source" :initialPath="selected === '~' ? undefined : selected" @pick="onPicked" />
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconArrowRight, IconArrowsLeftRight, IconCheck, IconChevronLeft, IconDeviceLaptop, IconFolder, IconFolderPlus, IconGitBranch, IconHome, IconPlus, IconServer } from "@tabler/icons-vue";
import type { HarnessRemoteHost, HarnessRemoteLaunch } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import dirTreePicker from "./files/dirTreePicker.vue";
import { remoteDirSource } from "./files/dirSources";
import launchIcon from "./launchIcon.vue";
import { listWorktrees } from "./sync/syncApi";
import { branchProblem, samePath, worktreeDirName } from "./sync/syncFormat";
import { useSyncStore } from "./sync/syncStore";
import { useWorktreeProject } from "./sync/worktreeProject";
import { recentDirs, rememberDir, reposOf, workspacesOf } from "./workspaces";

// 新建终端：上面选工作区（默认是起始目录所在的那个），下面点程序即打开。
// 新建工作区有两条路：在已同步的仓库里开新分支的工作树（同时成为新工程），或选、建一个远端文件夹。
const props = defineProps<{ host: HarnessRemoteHost; startDirectory: string; opening: boolean }>();
const emit = defineEmits<{ launch: [launch: HarnessRemoteLaunch, cwd: string] }>();
const open = defineModel<boolean>("visible", { required: true });

const { components: { popoverPanel, spinnerIcon } } = useHost();
const store = useSyncStore();
const { busy, open: openProject } = useWorktreeProject();

const kindIcons = { tree: IconGitBranch, folder: IconFolder, home: IconHome };
const launchOptions: { launch: HarnessRemoteLaunch; label: string; short: string }[] = [
  { launch: "shell", label: "Shell", short: "Shell" },
  { launch: "claudeCode", label: "Claude Code", short: "Claude" },
  { launch: "codex", label: "Codex", short: "Codex" },
  { launch: "agy", label: "Antigravity", short: "Agy" },
];

const selected = ref("");
const recent = ref<string[]>([]);
const pickerOpen = ref(false);
const creating = ref(false);
const repoKey = ref("");
const branch = ref("");
const branchInput = ref<HTMLInputElement>();
const launching = ref<HarnessRemoteLaunch>();
let picked = "";

const source = computed(() => remoteDirSource(props.host.hostId));
const bindings = computed(() => store.forHost(props.host.hostId));
const workspaces = computed(() => workspacesOf(props.host, bindings.value, recent.value));
const repos = computed(() => reposOf(bindings.value, store.shownForHost(props.host.hostId)?.binding.bindingId));
const repo = computed(() => repos.value.find(item => item.key === repoKey.value) ?? repos.value[0]);
const problem = computed(() => branchProblem(branch.value));
const ready = computed(() => !props.opening && !busy.value && (!creating.value || Boolean(repo.value && branch.value && !problem.value)));

// 打开时读一次最新的工作树；读不到就沿用已有的列表。
async function refreshTrees() {
  await Promise.all(repos.value.map(async ({ status }) => {
    const id = status.binding.bindingId;
    const result = await listWorktrees(id).catch(() => undefined);
    const latest = store.bindings.value[id];
    if (result && latest) store.apply({ ...latest, worktrees: result.worktrees });
  }));
}

watch(open, value => {
  if (!value) return;
  recent.value = recentDirs(props.host.hostId);
  selected.value = picked || props.startDirectory;
  picked = "";
  creating.value = false;
  branch.value = "";
  void refreshTrees();
});

function startCreate() {
  if (!repos.value.length) {
    pickFolder();
    return;
  }
  creating.value = true;
  void nextTick(() => branchInput.value?.focus());
}

function pickFolder() {
  open.value = false;
  pickerOpen.value = true;
}

// 选好文件夹后回到菜单并选中它，再点程序打开
function onPicked(path: string) {
  rememberDir(props.host.hostId, path);
  picked = path;
  open.value = true;
}

async function launch(kind: HarnessRemoteLaunch) {
  if (!ready.value) return;
  if (!creating.value) {
    open.value = false;
    emit("launch", kind, selected.value);
    return;
  }
  launching.value = kind;
  if (await openProject(repo.value!.status.binding.bindingId, { branch: branch.value }, true, kind)) open.value = false;
}
</script>

<style scoped lang="scss">
@use "./sync/syncStyle" as *;

@mixin plainButton {
  border: 0;
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }
}

.plusButton,
.backButton {
  @include plainButton;
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border-radius: var(--uiRadiusFull);
}

.newTerminal { display: flex; flex-direction: column; gap: var(--uiSpace4); }
.spaceList { display: flex; flex-direction: column; gap: var(--uiSpace2); max-height: min(264px, 40vh); overflow-y: auto; }

.spaceRow {
  @include plainButton;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  font-size: var(--uiFontBodySm);
  text-align: left;

  > svg { flex-shrink: 0; }

  .spaceName { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .spaceMeta { flex: 1 1 0; min-width: 0; overflow: hidden; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); text-overflow: ellipsis; white-space: nowrap; }
  .spaceCheck { visibility: hidden; }

  &[aria-checked="true"] {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    .spaceCheck { visibility: visible; }
  }
}

.createBox { display: flex; flex-direction: column; gap: var(--uiSpace8); }
.createHead { display: flex; align-items: flex-start; gap: var(--uiSpace4); }
.sourceList { display: flex; flex: 1; flex-wrap: wrap; gap: var(--uiSpace4); min-width: 0; }

.sourceChip {
  @include chipButton;
  max-width: 100%;
  height: 28px;

  span { overflow: hidden; text-overflow: ellipsis; }
  &[aria-pressed="true"] { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
}

.branchLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 34px;
  padding: 0 var(--uiSpace10);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextTertiary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontBodySm);

  &:focus-within { background: var(--uiInputFocusBg); }
  > svg { flex-shrink: 0; }
  .branchBase { flex: 0 1 auto; max-width: 40%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  input {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
  }
}

.mirrorLine,
.problem { margin: 0; padding: 0 var(--uiSpace4); font-size: var(--uiFontCaption); }
.problem { color: var(--uiWarningText); }

.mirrorLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  color: var(--uiTextTertiary);

  > svg { flex-shrink: 0; }
  span { margin-left: var(--uiSpace4); overflow: hidden; font-family: var(--uiFontMono); text-overflow: ellipsis; white-space: nowrap; }
}

.launchGrid { display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--uiSpace4); margin-top: var(--uiSpace4); }

.launchTile {
  @include plainButton;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace6);
  height: 60px;
  padding: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontCaption);
  line-height: 1.25;

  &:hover:not(:disabled) { background: var(--uiFillDefault); }
  &:disabled > :first-child { opacity: 0.4; }
}
</style>

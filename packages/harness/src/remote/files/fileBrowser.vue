<template>
  <section ref="rootRef" class="fileBrowser" :class="{ dropOver: Boolean(path) && hoverDir === path }" aria-label="远端文件" data-file-panel @contextmenu.prevent="openMenu(undefined, $event)">
    <!-- 主机选择、未连接与没有主机的空态都在远程面板（终端与文件共用），这里只有已连接时的文件内容 -->
    <template v-if="connected">
      <div class="pathBar">
        <button type="button" class="barButton" aria-label="上一级目录" title="上一级目录" :disabled="!parent" @click="load(parent)">
          <icon-arrow-up :size="15" aria-hidden="true" />
        </button>
        <input
          v-if="editingPath"
          ref="pathInputRef"
          v-model="pathDraft"
          class="pathInput"
          dir="ltr"
          spellcheck="false"
          aria-label="远端路径"
          @keydown.enter.prevent="commitPath"
          @keydown.esc.prevent="editingPath = false"
          @blur="editingPath = false" />
        <nav v-else class="crumbs" aria-label="路径" @click.self="startEditPath">
          <button v-for="crumb in crumbs" :key="crumb.path" type="button" class="crumb" dir="ltr" @click="load(crumb.path)">{{ crumb.label }}</button>
          <span class="crumbFill" @click="startEditPath" />
        </nav>
        <button type="button" class="barButton" :aria-label="showHidden ? '隐藏隐藏文件' : '显示隐藏文件'" :title="showHidden ? '隐藏隐藏文件' : '显示隐藏文件'" :aria-pressed="showHidden" @click="toggleHidden">
          <component :is="showHidden ? IconEye : IconEyeOff" :size="15" aria-hidden="true" />
        </button>
        <button type="button" class="barButton" aria-label="新建文件夹" title="新建文件夹" @click="startCreate">
          <icon-folder-plus :size="15" aria-hidden="true" />
        </button>
        <button type="button" class="barButton" aria-label="刷新" title="刷新" :disabled="loading" @click="load(path)">
          <icon-refresh :size="15" aria-hidden="true" />
        </button>
      </div>

      <p v-if="error" class="panelNotice danger" role="alert">{{ error }}</p>

      <div class="listWrap" tabindex="0" @keydown="onKey" @click.self="selection = []">
        <fileRows :entries="entries" :selected="selection" :path="path" :dropDir="hoverDir" @select="onSelect" @open="openEntry" @menu="openMenu" @dragout="onDragOut">
          <div v-if="creating !== null" class="newRow">
            <icon-folder :size="15" aria-hidden="true" />
            <input
              ref="newInputRef"
              v-model="creating"
              class="newInput"
              spellcheck="false"
              placeholder="新文件夹名称"
              aria-label="新文件夹名称"
              @keydown.enter.prevent="commitCreate"
              @keydown.esc.prevent="creating = null"
              @blur="creating = null" />
          </div>
        </fileRows>
        <p v-if="truncated" class="panelNotice">仅显示前 {{ harnessRemoteFileListMax }} 项，请进入子目录或用路径栏缩小范围</p>
      </div>

      <filePreview
        v-if="previewVisible"
        :hostId="hostId ?? ''"
        :path="previewPath"
        :data="previewData"
        :loading="previewLoading"
        :error="previewError"
        @close="previewHidden = true"
        @open="(path, kind) => hostId && requestFileReveal({ hostId, path, kind })" />

      <ul v-if="transfers.items.value.length" class="transferList" aria-label="传输进度">
        <li v-for="item in transfers.items.value" :key="item.opId" class="transferItem" :data-status="item.status">
          <span class="transferLabel" :title="item.note || item.label">{{ item.label }}</span>
          <span class="transferState">{{ transferState(item) }}</span>
          <button v-if="item.status === 'failed' && item.canRetry" type="button" class="transferButton" title="重试" aria-label="重试" @click="transfers.retry(item.opId)">
            <icon-refresh :size="12" aria-hidden="true" />
          </button>
          <button
            v-if="item.status === 'queued' || item.status === 'running'"
            type="button"
            class="transferButton"
            title="取消"
            aria-label="取消传输"
            @click="transfers.cancel(item.opId)">
            <icon-x :size="12" aria-hidden="true" />
          </button>
          <button v-else-if="item.status !== 'cancelling'" type="button" class="transferButton" title="关闭" aria-label="关闭" @click="transfers.dismiss(item.opId)">
            <icon-x :size="12" aria-hidden="true" />
          </button>
          <span v-if="item.status === 'running'" class="transferBar" aria-hidden="true"><span :style="{ width: `${item.percent}%` }" /></span>
        </li>
      </ul>
      <p class="hintLine">从本机拖入文件即可上传；右键可下载到本机或同步目录。</p>
    </template>

    <!-- 挂到 body：侧栏外框的 transform 与 contain 会让 fixed 改按外框定位，菜单被推出侧栏并裁掉 -->
    <Teleport to="body">
      <div v-if="menu" class="filesMenu" role="menu" :style="menuStyle">
        <template v-if="menu.entry">
          <button v-if="menuSingle?.kind === 'dir' || menuSingle?.kind === 'symlink'" type="button" role="menuitem" class="menuItem" @click="runMenu(() => openEntry(menuSingle!))">打开</button>
          <button type="button" role="menuitem" class="menuItem" @click="runMenu(downloadSelected)">下载到…</button>
          <button v-if="menuSingle?.kind === 'dir'" type="button" role="menuitem" class="menuItem" @click="runMenu(() => syncDir(joinRemote(path, menuSingle!.name)))">同步此目录到本地工作区</button>
          <button v-if="menuSingle?.kind === 'dir'" type="button" role="menuitem" class="menuItem" @click="runMenu(() => reviewGit(joinRemote(path, menuSingle!.name)))">审阅 Git 改动</button>
          <button v-if="menuSingle" type="button" role="menuitem" class="menuItem" @click="runMenu(copyPath)">复制路径</button>
          <button type="button" role="menuitem" class="menuItem danger" @click="runMenu(askDelete)">删除{{ selection.length > 1 ? `（${selection.length} 项）` : "" }}</button>
        </template>
        <template v-else>
          <button type="button" role="menuitem" class="menuItem" @click="runMenu(startCreate)">新建文件夹</button>
          <button type="button" role="menuitem" class="menuItem" @click="runMenu(() => load(path))">刷新</button>
          <button type="button" role="menuitem" class="menuItem" @click="runMenu(() => syncDir(path))">同步当前目录到本地工作区</button>
          <button type="button" role="menuitem" class="menuItem" @click="runMenu(() => reviewGit(path))">审阅 Git 改动</button>
        </template>
      </div>
    </Teleport>

    <modalDialog :modelValue="deleteAsk.open" title="删除远端文件" width="400px" :closeOnClickModal="false" :showClose="!deleteAsk.busy" :closeOnPressEscape="!deleteAsk.busy" @update:modelValue="(open: boolean) => { if (!open && !deleteAsk.busy) closeDeleteAsk(); }">
      <p class="dialogText">将从远端永久删除以下内容（目录会连同其中所有文件），无法恢复：</p>
      <ul class="dialogList"><li v-for="name in deleteAsk.names.slice(0, 6)" :key="name" dir="ltr">{{ name }}</li><li v-if="deleteAsk.names.length > 6">等共 {{ deleteAsk.names.length }} 项</li></ul>
      <template #footer>
        <actionButton variant="ghost" size="small" :disabled="deleteAsk.busy" @click="closeDeleteAsk">取消</actionButton>
        <actionButton variant="danger" size="small" :loading="deleteAsk.busy" @click="confirmDelete">删除</actionButton>
      </template>
    </modalDialog>

    <modalDialog :modelValue="Boolean(overwriteAsk)" title="同名项已存在" width="400px" :closeOnClickModal="false" @update:modelValue="answerOverwrite(false)">
      <p class="dialogText">目标位置已有 {{ overwriteAsk?.count }} 个同名项，覆盖后原内容无法恢复。</p>
      <ul class="dialogList"><li v-for="name in overwriteAsk?.names.slice(0, 6)" :key="name" dir="ltr">{{ name }}</li><li v-if="(overwriteAsk?.names.length ?? 0) > 6">等共 {{ overwriteAsk?.count }} 项</li></ul>
      <template #footer>
        <actionButton variant="ghost" size="small" @click="answerOverwrite(false)">跳过这些</actionButton>
        <actionButton variant="danger" size="small" @click="answerOverwrite(true)">覆盖</actionButton>
      </template>
    </modalDialog>

    <workspacePicker ref="pickerRef" hideTrigger />
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { IconArrowUp, IconEye, IconEyeOff, IconFolder, IconFolderPlus, IconRefresh, IconX } from "@tabler/icons-vue";
import { harnessRemoteFileListMax, type HarnessRemoteFileEntry, type HarnessRemoteFilePreview } from "@coda/contracts/harnessRemote";
import { useHost, type WorkspacePickerHandle } from "../../host";
import { errorCode, errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { requestGitReview } from "../git/gitEntry";
import { requestSyncDialog } from "../syncEntry";
import { dragOut, canDragOut } from "./fileDragOut";
import { useRemoteFileDrop } from "./fileDropTarget";
import { useFileTransfers, type TransferItem } from "./fileTransfers";
import { deleteRemoteFiles, listRemoteFiles, makeRemoteDir, previewRemoteFile } from "./filesApi";
import { fileRevealRequest, requestFileReveal, takeFileReveal, type FileRevealRequest } from "./fileReveal";
import { joinRemote, pathCrumbs } from "./filesFormat";
import fileRows from "./fileRows.vue";
import filePreview from "./filePreview.vue";

const props = defineProps<{ active: boolean }>();

const { remote, toast, components: { modalDialog, actionButton, workspacePicker } } = useHost();
const session = useRemoteSession();

const hiddenKey = "codaHarnessFilesShowHidden";
const previewDelayMs = 150;

const rootRef = ref<HTMLElement>();
const pickerRef = ref<WorkspacePickerHandle>();
const hostId = computed(() => session.selectedHostId.value);
const connected = computed(() => session.selectedState.value?.status === "connected");
// 选择器只列已连接的主机，当前选中的主机始终保留以显示其名称。

const path = ref("");
const parent = ref<string | undefined>();
const entries = ref<HarnessRemoteFileEntry[]>([]);
const truncated = ref(false);
const loading = ref(false);
const error = ref("");
const selection = ref<string[]>([]);
const showHidden = ref(readHidden());
const lastPaths = new Map<string, string>();
let loadSeq = 0;
let anchor = "";

function readHidden() {
  try { return localStorage.getItem(hiddenKey) === "1"; } catch { return false; }
}

const crumbs = computed(() => pathCrumbs(path.value));
const selectedEntries = computed(() => entries.value.filter(entry => selection.value.includes(entry.name)));

async function load(target?: string) {
  const id = hostId.value;
  if (!id) return;
  const seq = ++loadSeq;
  loading.value = true;
  try {
    const result = await listRemoteFiles(id, { path: target, showHidden: showHidden.value });
    if (seq !== loadSeq || id !== hostId.value) return;
    path.value = result.path;
    parent.value = result.parent;
    entries.value = result.entries;
    truncated.value = result.truncated;
    error.value = "";
    lastPaths.set(id, result.path);
    selection.value = selection.value.filter(name => result.entries.some(entry => entry.name === name));
  } catch (failure) {
    if (seq === loadSeq) error.value = errorMessage(failure, "读取远端目录失败");
  } finally {
    if (seq === loadSeq) loading.value = false;
  }
}

function toggleHidden() {
  showHidden.value = !showHidden.value;
  try { localStorage.setItem(hiddenKey, showHidden.value ? "1" : "0"); } catch { /* 存储不可用时只在本次生效。 */ }
  void load(path.value);
}

// ---- 路径栏 ----
const editingPath = ref(false);
const pathDraft = ref("");
const pathInputRef = ref<HTMLInputElement>();

async function startEditPath() {
  pathDraft.value = path.value;
  editingPath.value = true;
  await nextTick();
  pathInputRef.value?.select();
}

function commitPath() {
  editingPath.value = false;
  if (pathDraft.value.trim()) void load(pathDraft.value.trim());
}

// ---- 选择与打开 ----
function onSelect(entry: HarnessRemoteFileEntry, event: MouseEvent) {
  menu.value = null;
  if (event.shiftKey && anchor) {
    const names = entries.value.map(item => item.name);
    const [from, to] = [names.indexOf(anchor), names.indexOf(entry.name)].sort((a, b) => a - b);
    selection.value = names.slice(from, (to ?? from) + 1);
    return;
  }
  anchor = entry.name;
  if (event.ctrlKey || event.metaKey) {
    selection.value = selection.value.includes(entry.name) ? selection.value.filter(name => name !== entry.name) : [...selection.value, entry.name];
  } else {
    selection.value = [entry.name];
  }
}

// 符号链接可能指向目录：先尝试列目录，不是目录再作为文件选中预览。
async function openEntry(entry: HarnessRemoteFileEntry) {
  const target = joinRemote(path.value, entry.name);
  if (entry.kind === "dir") return load(target);
  if (entry.kind !== "symlink") return;
  try {
    const result = await listRemoteFiles(hostId.value, { path: target, showHidden: showHidden.value });
    await load(result.path);
  } catch (failure) {
    if (errorCode(failure) !== "PATH_INVALID") toast.error(errorMessage(failure, "无法打开该链接"));
  }
}

function onKey(event: KeyboardEvent) {
  // 新建、重命名等输入框里的按键（退格删字、Ctrl+A 全选文字）留给输入框，不当作列表操作。
  if (event.target instanceof Element && event.target.closest("input, textarea, [contenteditable]:not([contenteditable='false'])")) return;
  if (event.key === "Enter" && selectedEntries.value.length === 1) void openEntry(selectedEntries.value[0]!);
  else if (event.key === "Backspace" && parent.value) void load(parent.value);
  else if ((event.key === "Delete") && selection.value.length) askDelete();
  else if (event.key === "Escape") { selection.value = []; menu.value = null; }
  else if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "a") selection.value = entries.value.map(entry => entry.name);
  else return;
  event.preventDefault();
}

// ---- 预览 ----
const previewData = ref<HarnessRemoteFilePreview>();
const previewLoading = ref(false);
const previewError = ref("");
const previewHidden = ref(false);
let previewTimer: ReturnType<typeof setTimeout> | undefined;
let previewSeq = 0;

const previewPath = computed(() => {
  const only = selectedEntries.value.length === 1 ? selectedEntries.value[0]! : undefined;
  return only?.kind === "file" ? joinRemote(path.value, only.name) : "";
});
const previewVisible = computed(() => Boolean(previewPath.value) && !previewHidden.value);

watch(previewPath, target => {
  clearTimeout(previewTimer);
  previewHidden.value = false;
  previewData.value = undefined;
  previewError.value = "";
  if (!target) return;
  previewLoading.value = true;
  previewTimer = setTimeout(() => void loadPreview(target), previewDelayMs);
});

async function loadPreview(target: string) {
  const seq = ++previewSeq;
  try {
    const result = await previewRemoteFile(hostId.value, target);
    if (seq === previewSeq) previewData.value = result;
  } catch (failure) {
    if (seq === previewSeq) previewError.value = errorMessage(failure, "预览失败");
  } finally {
    if (seq === previewSeq) previewLoading.value = false;
  }
}

// ---- 传输：上传 / 下载 / 拖出 ----
const overwriteAsk = ref<{ count: number; names: string[]; resolve: (value: boolean) => void } | null>(null);

function askOverwrite(count: number, names: string[]) {
  return new Promise<boolean>(resolve => { overwriteAsk.value = { count, names, resolve }; });
}

function answerOverwrite(value: boolean) {
  overwriteAsk.value?.resolve(value);
  overwriteAsk.value = null;
}

async function pickDirectory() {
  try {
    return (await pickerRef.value?.chooseDirectory()) ?? null;
  } catch (failure) {
    toast.error(errorMessage(failure, "无法打开本机文件夹选择器"));
    return null;
  }
}

const transfers = useFileTransfers(session, { hostId: () => hostId.value, refresh: () => void load(path.value), askOverwrite, pickDirectory });

const transferStates = { queued: "等待中", cancelling: "正在取消…", done: "完成", cancelled: "已取消", failed: "失败" };
const transferState = (item: TransferItem) => item.status === "running" ? `${item.percent}%` : item.note ?? transferStates[item.status];
const drop = useRemoteFileDrop(rootRef, () => path.value, (dir, paths) => void transfers.upload(dir, paths));
const hoverDir = drop.hoverDir;
let stopDrop: (() => void) | undefined;
onMounted(() => { stopDrop = drop.start(); });
onBeforeUnmount(() => { stopDrop?.(); clearTimeout(previewTimer); });

const remotePathsOf = (names: string[]) => names.map(name => joinRemote(path.value, name));

function downloadSelected() {
  void transfers.downloadTo(remotePathsOf(selection.value));
}

// 拖出：宿主支持系统拖拽时先暂存再交给宿主；否则退回为拖出路径文本，并提示使用“下载到…”。
function onDragOut(entry: HarnessRemoteFileEntry, event: DragEvent) {
  if (!selection.value.includes(entry.name)) selection.value = [entry.name];
  const paths = remotePathsOf(selection.value);
  if (!canDragOut()) {
    event.dataTransfer?.setData("text/plain", paths.join("\n"));
    return;
  }
  event.preventDefault();
  const bytes = selectedEntries.value.reduce((sum, item) => sum + (item.kind === "file" ? item.size : 0), 0);
  void dragOut(hostId.value, paths, bytes, transfers);
}

// ---- 新建文件夹与删除 ----
const creating = ref<string | null>(null);
const newInputRef = ref<HTMLInputElement>();

async function startCreate() {
  creating.value = "";
  await nextTick();
  newInputRef.value?.focus();
}

async function commitCreate() {
  const name = (creating.value ?? "").trim();
  creating.value = null;
  if (!name) return;
  if (name.includes("/")) {
    toast.warning("名称不能包含 /");
    return;
  }
  try {
    const made = await makeRemoteDir(hostId.value, joinRemote(path.value, name));
    await load(path.value);
    selection.value = [made.name];
  } catch (failure) {
    toast.error(errorMessage(failure, "新建文件夹失败"));
  }
}

let deleteSeq = 0;
const deleteAsk = reactive({
  open: false,
  busy: false,
  hostId: "",
  dir: "",
  names: [] as string[],
  paths: [] as string[],
});

function closeDeleteAsk() {
  deleteSeq += 1;
  deleteAsk.open = false;
  deleteAsk.busy = false;
  deleteAsk.hostId = "";
  deleteAsk.dir = "";
  deleteAsk.names = [];
  deleteAsk.paths = [];
}

function askDelete() {
  if (deleteAsk.busy || !connected.value || !hostId.value || !path.value || !selection.value.length) return;
  const dir = path.value;
  const names = [...selection.value];
  deleteAsk.hostId = hostId.value;
  deleteAsk.dir = dir;
  deleteAsk.names = names;
  deleteAsk.paths = names.map(name => joinRemote(dir, name));
  deleteAsk.open = true;
}

async function confirmDelete() {
  if (deleteAsk.busy || !deleteAsk.open || !deleteAsk.hostId || !deleteAsk.paths.length) return;
  // 使用弹框打开时冻结的主机与完整远端路径快照，避免切目录或重置后误删新位置。
  const { hostId: targetHostId, dir: targetDir, paths: targetPaths } = deleteAsk;
  const seq = ++deleteSeq;
  deleteAsk.busy = true;
  try {
    const result = await deleteRemoteFiles(targetHostId, targetPaths);
    toast.success(`已删除 ${result.deleted.length} 项`);
    if (seq === deleteSeq) {
      if (hostId.value === targetHostId && path.value === targetDir) selection.value = [];
      closeDeleteAsk();
    }
  } catch (failure) {
    toast.error(errorMessage(failure, "删除失败"));
  } finally {
    if (seq === deleteSeq) deleteAsk.busy = false;
    if (connected.value && hostId.value === targetHostId && path.value === targetDir) void load(targetDir);
  }
}

// ---- 右键菜单与同步入口 ----
const menu = ref<{ x: number; y: number; entry?: HarnessRemoteFileEntry } | null>(null);
const menuSingle = computed(() => (selection.value.length === 1 ? selectedEntries.value[0] : undefined));
const menuStyle = computed(() => ({ left: `${Math.min(menu.value?.x ?? 0, window.innerWidth - 220)}px`, top: `${Math.min(menu.value?.y ?? 0, window.innerHeight - 230)}px` }));

function openMenu(entry: HarnessRemoteFileEntry | undefined, event: MouseEvent) {
  if (!connected.value) return;
  if (entry && !selection.value.includes(entry.name)) selection.value = [entry.name];
  menu.value = { x: event.clientX, y: event.clientY, entry };
}

function runMenu(action: () => unknown) {
  menu.value = null;
  void action();
}

function closeMenuOutside(event: Event) {
  if (menu.value && !(event.target as HTMLElement).closest?.(".filesMenu")) menu.value = null;
}

onMounted(() => document.addEventListener("pointerdown", closeMenuOutside));
onBeforeUnmount(() => document.removeEventListener("pointerdown", closeMenuOutside));

function syncDir(remotePath: string) {
  if (!requestSyncDialog({ hostId: hostId.value, remotePath })) toast.info("同步到本地工作区的功能暂未开放");
}

function reviewGit(remotePath: string) {
  if (!requestGitReview({ hostId: hostId.value, path: remotePath })) toast.info("Git 审阅界面尚未就绪");
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

async function copyPath() {
  const entry = menuSingle.value;
  if (!entry) return;
  const text = joinRemote(path.value, entry.name);
  try {
    if (isLinuxWindow && remote?.writeClipboard) await remote.writeClipboard(text);
    else await navigator.clipboard.writeText(text);
    toast.success("已复制路径");
  } catch {
    toast.error("复制失败");
  }
}

function reset() {
  loadSeq += 1;
  closeDeleteAsk();
  menu.value = null;
  creating.value = null;
  editingPath.value = false;
  if (overwriteAsk.value) answerOverwrite(false);
  path.value = "";
  parent.value = undefined;
  entries.value = [];
  selection.value = [];
  error.value = "";
  loading.value = false;
}

watch([hostId, connected], ([id, ok]) => {
  reset();
  if (id && ok) void load(lastPaths.get(id));
}, { immediate: true });

watch(path, (next, prev) => {
  if (next !== prev) {
    menu.value = null;
    closeDeleteAsk();
  }
});

// 回到本标签时静默刷新，文件可能已在终端里变化；正由终端路径切过来时不刷新旧目录，否则会盖掉要进入的目录。
let revealing = 0;
watch(() => props.active, active => {
  if (!active) {
    menu.value = null;
    closeDeleteAsk();
    return;
  }
  if (!revealing && connected.value && path.value) void load(path.value);
});

// 远程终端里点开的路径（或查看框的「在远端文件中显示」）：切到对应主机，进入目录并选中文件。
async function reveal(request: FileRevealRequest) {
  revealing += 1;
  try {
    await revealIn(request);
  } finally {
    revealing -= 1;
  }
}

async function revealIn(request: FileRevealRequest) {
  if (request.hostId !== hostId.value) {
    session.selectHost(request.hostId);
    await nextTick();
  }
  if (!connected.value) return;
  const cut = request.path.lastIndexOf("/");
  const dir = request.kind === "dir" ? request.path : request.path.slice(0, cut) || "/";
  const name = request.kind === "dir" ? "" : request.path.slice(cut + 1);
  // 隐藏文件只在本次显示，不改记住的偏好。
  if (name.startsWith(".")) showHidden.value = true;
  selection.value = [];
  await load(dir);
  if (!name || !entries.value.some(entry => entry.name === name)) return;
  selection.value = [name];
  anchor = name;
  await nextTick();
  rootRef.value?.querySelector(".fileRow.selected")?.scrollIntoView({ block: "nearest" });
}

watch(fileRevealRequest, () => {
  const request = takeFileReveal();
  if (request) void reveal(request);
}, { immediate: true });
</script>

<style lang="scss" scoped>
.fileBrowser {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
  min-height: 0;
  border-radius: var(--uiRadiusSm);
  overflow: hidden;

  &.dropOver {
    background: var(--uiBrandTint);
  }

  .pathBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .barButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    min-width: 26px;
    height: 26px;
    padding: 0 var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: default;
    }
  }

  .crumbs {
    display: flex;
    flex: 1;
    align-items: center;
    min-width: 0;
    height: 26px;
    padding: 0 var(--uiSpace4);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    overflow-x: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .crumb {
    flex-shrink: 0;
    height: 22px;
    padding: 0 var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontLabel);
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    &:not(:first-child)::before {
      margin-right: var(--uiSpace4);
      color: var(--uiTextTertiary);
      content: "/";
    }
  }

  .crumbFill {
    flex: 1;
    align-self: stretch;
    min-width: 12px;
    cursor: text;
  }

  .pathInput,
  .newInput {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontLabel);

    &:focus {
      outline: none;
      background: var(--uiInputFocusBg);
      box-shadow: none;
    }
  }

  .listWrap {
    flex: 1;
    min-height: 80px;
    overflow-y: auto;
    overscroll-behavior: contain;
    outline: none;
  }

  .newRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    height: 26px;
    padding: 0 var(--uiSpace8);
    color: var(--uiTextSecondary);
  }

  .panelNotice {
    margin: var(--uiSpace4) 0;
    padding: var(--uiSpace6) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }


  .hintLine {
    flex-shrink: 0;
    margin: 0;
    padding: 0 var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .transferList {
    display: flex;
    flex-shrink: 0;
    flex-direction: column;
    gap: var(--uiSpace2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .transferItem {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace4) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontCaption);

    &[data-status="failed"] {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }

  .transferLabel {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .transferState {
    color: var(--uiTextSecondary);
  }

  .transferBar {
    flex-basis: 100%;
    height: 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    overflow: hidden;

    span {
      display: block;
      height: 100%;
      background: var(--uiBrand);
    }
  }

  .transferButton {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: inherit;
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
    }
  }

  .dialogText {
    margin: 0 0 var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }

  .dialogList {
    margin: 0;
    padding-left: var(--uiSpace16);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
  }
}

// 右键菜单经 Teleport 挂在 body 下，样式不能嵌在 .fileBrowser 里。
.filesMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  width: 208px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .menuItem {
    height: 28px;
    padding: 0 var(--uiMenuItemPaddingX);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    text-align: left;
    cursor: pointer;

    &.danger {
      color: var(--uiDangerText);
    }

    &:hover,
    &:focus-visible {
      outline: none;
      background: var(--uiFillSubtle);
    }
  }
}
</style>

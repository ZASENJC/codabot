<template>
  <el-card v-if="visible" class="libraryPanel" shadow="never" :bodyStyle="{ padding: '8px' }" role="region" aria-label="库" @dblclick.stop>
    <div class="libraryToolbar">
      <el-input v-model="searchQuery" class="searchInput" :prefixIcon="IconSearch" placeholder="搜索库" aria-label="搜索库" clearable @keydown.esc.stop="searchQuery = ''" />
      <el-dropdown trigger="click" placement="bottom-end" :showArrow="false" @command="applyFilter">
        <el-button class="toolbarButton" :class="{ activeTool: kindFilter !== 'all' || sourceFilter !== 'all' }" text :icon="IconFilter" title="筛选" aria-label="筛选" />
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item v-for="option in kindOptions" :key="option.value" :command="`kind:${option.value}`">
              <span class="filterOption"><span>{{ option.label }}</span><icon-check v-if="kindFilter === option.value" :size="14" aria-hidden="true" /></span>
            </el-dropdown-item>
            <el-dropdown-item v-for="(option, index) in sourceOptions" :key="option.value" :command="`source:${option.value}`" :divided="index === 0">
              <span class="filterOption"><span>{{ option.label }}</span><icon-check v-if="sourceFilter === option.value" :size="14" aria-hidden="true" /></span>
            </el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
      <el-button v-if="canReveal" class="toolbarButton" text :icon="IconFolderOpen" :title="revealFolderLabel" :aria-label="revealFolderLabel" :disabled="!items.length" @click="revealFolder" />
      <el-button class="toolbarButton" text :icon="IconX" title="关闭库" aria-label="关闭库" @click="visible = false" />
    </div>
    <el-scrollbar class="libraryScroll" maxHeight="min(480px, calc(100cqh - 230px))">
      <p v-if="loadError" class="libraryEmpty" role="alert">{{ loadError }}</p>
      <p v-else-if="!shownItems.length" class="libraryEmpty">{{ loading ? "正在读取库…" : emptyText }}</p>
      <div v-else class="libraryGrid" role="listbox" aria-label="库中的文件" aria-multiselectable="true">
        <div
          v-for="item in shownItems"
          :key="item.path"
          class="libraryItem"
          :class="{ selected: selected.has(item.path) }"
          role="option"
          :aria-selected="selected.has(item.path)"
          :aria-label="item.name"
          :title="itemTitle(item)"
          tabindex="0"
          draggable="true"
          @click="clickItem($event, item)"
          @dblclick.stop="openPreview(item)"
          @dragstart="startDrag($event, item)"
          @contextmenu.prevent.stop="openMenu($event, item)"
          @keydown.enter.prevent="openPreview(item)"
          @keydown.space.prevent="toggleItem(item)">
          <!-- 只给图片加载缩略图：宿主读取会把整个文件载入内存，视频与音频用图标，双击再预览。 -->
          <mentionThumbnail class="itemThumb" :thumbnail="item.kind === 'image' ? { url: item.path, mimeType: item.mimeType } : undefined" :directory="directory">
            <icon-music v-if="item.kind === 'audio'" :size="22" />
            <icon-video v-else-if="item.kind === 'video'" :size="22" />
            <icon-photo v-else :size="22" />
          </mentionThumbnail>
          <span class="selectMark" aria-hidden="true"><icon-check :size="12" /></span>
          <span class="itemName">{{ item.name }}</span>
          <el-button class="itemMore" text :icon="IconDots" title="更多" :aria-label="`更多 ${item.name}`" @click.stop="openMenu($event, item)" />
        </div>
      </div>
    </el-scrollbar>
    <div v-if="selected.size" class="selectionBar" role="toolbar" aria-label="已选文件">
      <span class="selectionCount">已选 {{ selected.size }} 项</span>
      <el-button class="toolbarButton" text :icon="IconFileExport" title="导出到文件夹" aria-label="导出到文件夹" :loading="exporting" @click="exportItems(selectedItems)" />
      <el-button v-if="canReveal && selected.size === 1" class="toolbarButton" text :icon="IconFolderOpen" :title="revealLabel" :aria-label="revealLabel" @click="reveal(selectedItems[0])" />
      <el-button class="toolbarButton" text :icon="IconX" title="取消选择" aria-label="取消选择" @click="selected = new Set()" />
    </div>
    <p v-else-if="truncated" class="libraryNote">只显示最近的 5000 个文件</p>
  </el-card>

  <el-dropdown ref="menu" trigger="contextmenu" virtualTriggering :virtualRef="menuAnchor" placement="bottom-start" :showArrow="false" @command="runMenuCommand">
    <template #dropdown>
      <el-dropdown-menu v-if="menuItem">
        <el-dropdown-item command="preview">{{ menuItem.kind === "image" && imageEditor ? "预览 / 编辑" : "预览" }}</el-dropdown-item>
        <el-dropdown-item command="rename">重命名</el-dropdown-item>
        <el-dropdown-item v-if="menuItem.renamed" command="resetName">恢复默认名称</el-dropdown-item>
        <el-dropdown-item command="export" divided>{{ menuTargets.length > 1 ? `导出所选 ${menuTargets.length} 项` : "导出到文件夹" }}</el-dropdown-item>
        <el-dropdown-item v-if="canReveal" command="reveal">{{ revealLabel }}</el-dropdown-item>
      </el-dropdown-menu>
    </template>
  </el-dropdown>

  <component
    :is="imageEditor"
    v-if="imageEditor && preview?.kind === 'image'"
    :open="true"
    :src="preview.url"
    :title="preview.name"
    :directory="directory"
    :sourcePath="preview.path"
    saveLabel="存入库"
    :onSave="saveEditedLibraryImage"
    :onGridSplit="splitLibraryImage"
    @close="closePreview" />
  <el-image-viewer v-else-if="preview?.kind === 'image'" :urlList="[preview.url]" teleported @close="closePreview" />

  <el-dialog :modelValue="preview?.kind === 'video' || preview?.kind === 'audio'" :title="preview?.name" :width="preview?.kind === 'video' ? '640px' : '420px'" alignCenter appendToBody destroyOnClose @update:modelValue="closePreview">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-video v-if="preview?.kind === 'video'" aria-hidden="true" /><icon-music v-else aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ preview?.name }}</span>
    </template>
    <div v-if="preview" class="libraryPreview">
      <el-alert v-if="previewError" :title="previewError" type="error" :closable="false" showIcon />
      <video v-else-if="preview.kind === 'video'" :key="preview.url" class="previewMedia" :src="preview.url" :aria-label="preview.name" controls playsinline preload="metadata" @error="previewError = '视频无法播放，文件可能已损坏或当前浏览器不支持其编码。'" />
      <audio v-else :key="preview.url" class="previewMedia" :src="preview.url" :aria-label="preview.name" controls preload="metadata" @error="previewError = '音频无法播放，文件可能已损坏或当前浏览器不支持其编码。'" />
      <p v-if="preview.prompt" class="previewPrompt">{{ preview.prompt }}</p>
    </div>
  </el-dialog>

  <workspacePicker ref="folderPicker" hideTrigger />
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { ElMessage, type DropdownInstance } from "element-plus";
import { IconCheck, IconDots, IconFileExport, IconFilter, IconFolderOpen, IconMusic, IconPhoto, IconSearch, IconVideo, IconX } from "@tabler/icons-vue";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import { useCanvasTasks } from "@coda/nodes-scaffold/nodeAi";
import type { WorkbenchLibraryItem, WorkspacePickerHandle } from "../../../../host";
import { useHost } from "../../../../host";
import { onLibraryImported, startLibraryDrag } from "../canvasDrop";

type LibraryEntry = WorkbenchLibraryItem & { mimeType: string };
type KindFilter = "all" | WorkbenchLibraryItem["kind"];
type SourceFilter = "all" | WorkbenchLibraryItem["source"];

const { components: { mentionThumbnail, workspacePicker, imageEditor }, useWorkspaceFiles, hostCapabilities, confirmDialog, saveFile } = useHost();
const props = defineProps<{ directory?: string }>();
const visible = defineModel<boolean>({ default: false });

const items = shallowRef<LibraryEntry[]>([]);
const truncated = ref(false);
const loading = ref(false);
const loadError = ref("");
const searchQuery = ref("");
const kindFilter = ref<KindFilter>("all");
const sourceFilter = ref<SourceFilter>("all");
const selected = ref(new Set<string>());
const exporting = ref(false);
const folderPicker = ref<WorkspacePickerHandle>();
const menu = ref<DropdownInstance>();
const menuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuItem = shallowRef<LibraryEntry>();
const menuTargets = shallowRef<LibraryEntry[]>([]);
const preview = shallowRef<{ path: string; name: string; url: string; kind: LibraryEntry["kind"]; prompt?: string; release(): void }>();
const previewError = ref("");
let anchorPath: string | undefined;
let loadRequest = 0;

const canReveal = hostCapabilities.revealFile;
const platform = navigator.platform;
const revealLabel = /Mac/i.test(platform) ? "在访达中显示" : /Win/i.test(platform) ? "在资源管理器中显示" : "在文件管理器中显示";
const revealFolderLabel = /Mac/i.test(platform) ? "在访达中打开库文件夹" : /Win/i.test(platform) ? "在资源管理器中打开库文件夹" : "打开库文件夹";
const kindOptions: { label: string; value: KindFilter }[] = [
  { label: "全部类型", value: "all" },
  { label: "图片", value: "image" },
  { label: "视频", value: "video" },
  { label: "音频", value: "audio" },
];
const sourceOptions: { label: string; value: SourceFilter }[] = [
  { label: "全部来源", value: "all" },
  { label: "生成", value: "generated" },
  { label: "导入", value: "imported" },
];

const shownItems = computed(() => {
  const query = searchQuery.value.trim().toLocaleLowerCase();
  return items.value.filter(item => (kindFilter.value === "all" || item.kind === kindFilter.value)
    && (sourceFilter.value === "all" || item.source === sourceFilter.value)
    && (!query || [item.name, item.fileName, item.originalName, item.prompt].some(text => text?.toLocaleLowerCase().includes(query))));
});
const selectedItems = computed(() => shownItems.value.filter(item => selected.value.has(item.path)));
const emptyText = computed(() => {
  if (items.value.length) return "没有符合条件的文件";
  return "工作台里生成或导入的图片、视频、音频会自动出现在这里";
});

function files() {
  if (!props.directory) throw new Error("请先打开工程");
  return useWorkspaceFiles(props.directory);
}

function showError(error: unknown, fallback: string) {
  ElMessage.error(error instanceof Error && error.message ? error.message : fallback);
}

async function load() {
  const directory = props.directory;
  const request = ++loadRequest;
  if (!directory || !visible.value) return;
  loading.value = true;
  try {
    const result = await useWorkspaceFiles(directory).listLibrary();
    if (request !== loadRequest) return;
    items.value = result.items.map(item => ({ ...item, mimeType: mentionAssetType(item.path).mimeType }));
    truncated.value = result.truncated;
    loadError.value = "";
    const existing = new Set(items.value.map(item => item.path));
    if ([...selected.value].some(path => !existing.has(path))) selected.value = new Set([...selected.value].filter(path => existing.has(path)));
  } catch (error) {
    if (request === loadRequest) loadError.value = error instanceof Error && error.message ? error.message : "库读取失败";
  } finally {
    if (request === loadRequest) loading.value = false;
  }
}

let reloadTimer: ReturnType<typeof setTimeout> | undefined;
// 生成完成、导入或改名后刷新；短时间内的多次变化合并为一次。
function refresh() {
  clearTimeout(reloadTimer);
  reloadTimer = setTimeout(() => void load(), 300);
}
// 拖入或粘贴到画布的文件记进库后刷新。
const stopImported = onLibraryImported(directory => { if (visible.value && directory === props.directory) refresh(); });
onBeforeUnmount(() => {
  loadRequest++;
  clearTimeout(reloadTimer);
  stopImported();
  closePreview();
});

watch(() => [visible.value, props.directory] as const, ([open], previous) => {
  if (previous && previous[1] !== props.directory) {
    items.value = [];
    selected.value = new Set();
    loadError.value = "";
  }
  if (open) void load();
}, { immediate: true });

// 工作台任务（生成、局部重绘等）完成时库里会多出文件。
const { tasks } = useCanvasTasks();
const finishedTasks = computed(() => tasks.value.filter(task => task.directory === props.directory && task.state === "succeeded").length);
watch(finishedTasks, () => { if (visible.value) refresh(); });

function applyFilter(command: string) {
  const [group, value] = command.split(":");
  if (group === "kind") kindFilter.value = value as KindFilter;
  else sourceFilter.value = value as SourceFilter;
}

function itemTitle(item: LibraryEntry) {
  const lines = [item.name];
  if (item.name !== item.fileName) lines.push(item.fileName);
  lines.push(`${item.source === "generated" ? "生成" : "导入"} · ${formatSize(item.size)}`);
  if (item.prompt) lines.push(item.prompt.length > 200 ? `${item.prompt.slice(0, 200)}…` : item.prompt);
  return lines.join("\n");
}

function formatSize(size: number) {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  if (size < 1024 * 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  return `${(size / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

// 单击选中一项；⌘ / Ctrl 加减选，Shift 连选。
function clickItem(event: MouseEvent, item: LibraryEntry) {
  const next = new Set(selected.value);
  if (event.shiftKey && anchorPath) {
    const list = shownItems.value;
    const from = list.findIndex(entry => entry.path === anchorPath);
    const to = list.findIndex(entry => entry.path === item.path);
    if (from >= 0 && to >= 0) {
      if (!event.metaKey && !event.ctrlKey) next.clear();
      for (const entry of list.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(entry.path);
      selected.value = next;
      return;
    }
  }
  if (event.metaKey || event.ctrlKey) {
    if (next.has(item.path)) next.delete(item.path);
    else next.add(item.path);
  } else if (next.size === 1 && next.has(item.path)) {
    next.clear();
  } else {
    next.clear();
    next.add(item.path);
  }
  anchorPath = item.path;
  selected.value = next;
}

function toggleItem(item: LibraryEntry) {
  const next = new Set(selected.value);
  if (next.has(item.path)) next.delete(item.path);
  else next.add(item.path);
  anchorPath = item.path;
  selected.value = next;
}

// 拖到画布：拖动的是已选中的一项时带上全部已选，画布直接引用这些文件，不复制。
function startDrag(event: DragEvent, item: LibraryEntry) {
  if (!props.directory) return;
  const targets = selected.value.has(item.path) ? selectedItems.value : [item];
  startLibraryDrag(event, props.directory, targets.map(entry => ({ path: entry.path, name: entry.name, mimeType: entry.mimeType })));
}

async function openMenu(event: MouseEvent, item: LibraryEntry) {
  menu.value?.handleClose();
  menuItem.value = item;
  menuTargets.value = selected.value.has(item.path) && selected.value.size > 1 ? selectedItems.value : [item];
  const rect = event.type === "contextmenu" ? new DOMRect(event.clientX, event.clientY, 0, 0) : (event.currentTarget as HTMLElement).getBoundingClientRect();
  menuAnchor.value = { getBoundingClientRect: () => rect };
  await nextTick();
  menu.value?.handleOpen();
}

function runMenuCommand(command: string) {
  const item = menuItem.value;
  if (!item) return;
  if (command === "preview") void openPreview(item);
  else if (command === "rename") void renameItem(item);
  else if (command === "resetName") void saveName(item, "");
  else if (command === "export") void exportItems(menuTargets.value);
  else if (command === "reveal") void reveal(item);
}

async function openPreview(item: LibraryEntry) {
  closePreview();
  previewError.value = "";
  let handle: ReturnType<ReturnType<typeof files>["acquireUrl"]>;
  try {
    handle = files().acquireUrl(item.path, item.mimeType);
  } catch (error) {
    return showError(error, "预览失败");
  }
  try {
    const url = await handle.url;
    preview.value = { path: item.path, name: item.name, url, kind: item.kind, prompt: item.prompt, release: handle.release };
  } catch (error) {
    handle.release();
    showError(error, "文件读取失败");
  }
}

function closePreview() {
  preview.value?.release();
  preview.value = undefined;
}

async function saveEditedLibraryImage(payload: { blob: Blob; workspacePath?: string }) {
  if (!props.directory) return;
  if (!payload.workspacePath) {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    await files().mkdir("assets/edited", true);
    await files().write(`assets/edited/edited-${stamp}-${crypto.randomUUID().slice(0, 6)}.png`, payload.blob, false);
  }
  refresh();
}

async function splitLibraryImage(payload: { tiles: { row: number; column: number; blob: Blob }[] }) {
  if (!props.directory) return;
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  await files().mkdir("assets/edited", true);
  for (const tile of payload.tiles) {
    await files().write(`assets/edited/grid-${stamp}-r${tile.row}c${tile.column}.png`, tile.blob, false);
  }
  refresh();
}

async function renameItem(item: LibraryEntry) {
  const result = await confirmDialog.prompt("库里显示的名称，不会改动工程里的文件", "重命名", {
    inputValue: item.name,
    confirmButtonText: "保存",
    cancelButtonText: "取消",
    inputValidator: value => (value ?? "").trim().length <= 120 || "名称不能超过 120 个字符",
  }).catch(() => undefined);
  if (result) await saveName(item, result.value);
}

async function saveName(item: LibraryEntry, name: string) {
  try {
    await files().renameLibraryItem(item.path, name.trim());
    await load();
  } catch (error) {
    showError(error, "重命名失败");
  }
}

async function reveal(item?: LibraryEntry) {
  if (!item) return;
  try {
    await files().reveal(item.path);
  } catch (error) {
    showError(error, "无法打开文件所在位置");
  }
}

async function revealFolder() {
  const generated = items.value.find(item => item.path.startsWith("assets/generated/"));
  try {
    await files().reveal(generated ? "assets/generated" : "assets");
  } catch (error) {
    showError(error, "无法打开库文件夹");
  }
}

function exportName(item: LibraryEntry) {
  const extension = item.fileName.includes(".") ? item.fileName.split(".").pop()! : "";
  const base = item.name.toLowerCase().endsWith(`.${extension.toLowerCase()}`) ? item.name : `${item.name}.${extension}`;
  return base.replace(/[\\/:*?"<>|\u0000-\u001f]/g, "_");
}

// 本机桌面：选文件夹后由本机服务直接复制（大视频不经页面内存）；其他环境逐个另存。
async function exportItems(targets: LibraryEntry[]) {
  if (!targets.length || exporting.value) return;
  exporting.value = true;
  try {
    if (!canReveal) {
      for (const item of targets) {
        const saved = await saveFile(async () => new Blob([await files().read(item.path)], { type: item.mimeType }), exportName(item));
        if (!saved) break;
      }
      return;
    }
    const folder = await folderPicker.value?.chooseDirectory();
    if (!folder) return;
    const result = await files().exportLibraryItems(targets.map(item => item.path), folder);
    if (result.failed.length) {
      ElMessage.warning(`已导出 ${result.exported.length} 个，${result.failed.length} 个失败：${result.failed[0]!.message}`);
    } else {
      ElMessage.success(`已导出 ${result.exported.length} 个文件`);
    }
  } catch (error) {
    showError(error, "导出失败");
  } finally {
    exporting.value = false;
  }
}

defineExpose({ refresh });
</script>

<style lang="scss" scoped>
// 尺寸按所在分区：高度用 cqh（不分屏时回落到视口）；宽度不能用 cqw（这里最近的宽度容器是会被停靠 Agent 挤窄的画布区），
// 改用宿主在分区上设置的 --paneWidth，不分屏时没有它，照旧按视口。
.libraryPanel {
  width: min(360px, calc(var(--paneWidth, 100vw) - 30px));
  max-height: calc(100cqh - 140px);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  :deep(.el-card__body) {
    display: flex;
    flex-direction: column;
    max-height: inherit;
    box-sizing: border-box;
  }
}

.libraryToolbar,
.selectionBar {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  gap: var(--uiSpace4);
  height: 32px;

  .searchInput {
    flex: 1;
    min-width: 0;
  }

  .toolbarButton {
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    margin: 0;
    padding: 0;

    &.activeTool { color: var(--uiTextPrimary); background: var(--uiFillSubtle); }
  }
}

.libraryToolbar { margin-bottom: var(--uiSpace8); }

.selectionBar {
  margin-top: var(--uiSpace8);
  padding-left: var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);

  .selectionCount {
    flex: 1;
    min-width: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }
}

.libraryScroll { min-height: 0; }

.libraryEmpty,
.libraryNote {
  margin: 0;
  padding: var(--uiSpace12) var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  text-align: center;
}

.libraryNote { padding: var(--uiSpace6) 0 0; }

.libraryGrid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--uiSpace6);
}

.libraryItem {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  cursor: grab;
  outline: none;

  &:hover { background: var(--uiFillSubtle); }
  &:focus-visible { background: var(--uiFocusPlate); }

  .itemThumb {
    width: 100%;
    height: auto;
    aspect-ratio: 1;
    border-radius: var(--uiRadiusSm);
  }

  .selectMark {
    position: absolute;
    top: calc(var(--uiSpace4) + 4px);
    right: calc(var(--uiSpace4) + 4px);
    display: none;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);
  }

  .itemName {
    overflow: hidden;
    padding-right: 20px;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .itemMore {
    position: absolute;
    right: var(--uiSpace2);
    bottom: var(--uiSpace2);
    width: 20px;
    height: 20px;
    margin: 0;
    padding: 0;
    color: var(--uiTextSecondary);
    opacity: 0;
  }

  &:hover .itemMore,
  &:focus-within .itemMore { opacity: 1; }

  &.selected {
    background: var(--uiFillSubtle);

    .itemThumb {
      outline: 2px solid var(--uiInkFill);
      outline-offset: -2px;
    }
    .selectMark { display: flex; }
  }
}

.filterOption {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  min-width: 96px;
}

.libraryPreview {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .previewMedia {
    display: block;
    width: 100%;
    max-height: 60vh;
    border-radius: var(--uiRadiusSm);
  }

  .previewPrompt {
    margin: 0;
    max-height: 96px;
    overflow: auto;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    white-space: pre-wrap;
  }
}
</style>

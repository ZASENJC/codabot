<template>
  <section
    ref="inspectorRef"
    class="fileInspector"
    :class="{ splitMode: showSplitPane, isResizing: dirDock.isResizing.value }"
    aria-label="工作区文件预览与编辑">
    <!-- 文件预览与编辑区（宽屏居左，窄屏全幅展示） -->
    <div class="editorPane">
      <!-- 顶部栏：窄屏左侧目录弹层按钮 + 已打开文件标签栏 + 宽屏收起态右侧目录展开按钮 -->
      <div v-if="openTabs.length || !showSplitPane || dirDock.dirCollapsed.value" class="openTabsBar">
        <div v-if="!showSplitPane" class="dirPopoverAnchor">
          <popoverPanel
            v-model:visible="dirPopoverOpen"
            trigger="click"
            placement="bottom-start"
            :offset="6"
            :width="312"
            :popperStyle="{ padding: '0' }"
            panelLabel="项目文件目录"
            @afterEnter="onDirPopoverOpened">
            <template #reference>
              <button
                type="button"
                class="browseToggleBtn"
                :class="{ active: dirPopoverOpen }"
                aria-label="展开文件目录"
                title="浏览与切换项目文件">
                <icon-folders :size="14" aria-hidden="true" />
                <span>目录</span>
                <icon-chevron-down :size="12" class="toggleChevron" aria-hidden="true" />
              </button>
            </template>
            <fileDirList
              ref="popoverDirRef"
              inPopover
              :currentDirPath="currentDirPath"
              :entries="filteredEntries"
              :activeTabPath="activeTabPath"
              :loadingDir="loadingDir"
              :dirError="dirError"
              :dirFilter="dirFilter"
              :isGuidePreview="isGuidePreview"
              @update:dirFilter="dirFilter = $event"
              @navigateDir="navigateDir"
              @navigateUp="navigateUp"
              @refresh="loadDirectory(currentDirPath)"
              @createItem="createItem"
              @selectEntry="onSelectEntry"
              @openFromFilter="openFromFilter"
              @revealEntry="revealEntry" />
          </popoverPanel>
        </div>
        <div class="tabStrip" role="tablist" aria-label="已打开文件">
          <div
            v-for="tab in openTabs"
            :key="tab.path"
            class="fileTab"
            :class="{ active: tab.path === activeTabPath }">
            <button
              type="button"
              class="fileTabSelect"
              role="tab"
              :aria-selected="tab.path === activeTabPath"
              :title="tab.path"
              @click="activateTab(tab.path)">
              <span v-if="isTabDirty(tab)" class="dirtyDot" title="未保存更改" aria-label="未保存" />
              <span class="fileTabName">{{ splitFilePath(tab.path).name }}</span>
            </button>
            <button
              type="button"
              class="fileTabClose"
              :aria-label="`关闭 ${tab.path}`"
              @click.stop="closeTab(tab.path)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </div>
        </div>
        <button
          v-if="showSplitPane && dirDock.dirCollapsed.value"
          type="button"
          class="toolIconBtn expandDirIconBtn"
          aria-pressed="false"
          aria-label="展开右侧文件目录"
          title="展开右侧文件目录"
          @click="dirDock.setCollapsed(false)">
          <icon-list :size="15" class="dirToggleIcon" aria-hidden="true" />
        </button>
      </div>

      <template v-if="activeTab">
        <div class="editorHeader">
          <div class="editorPathMeta">
            <span class="editorPath" dir="ltr" :title="activeTab.path">{{ activeTab.path }}</span>
            <span v-if="activeTab.kind === 'text'" class="editorStats tabularNums">
              {{ lineCount }} 行<template v-if="activeTab.snapshot"> · {{ activeTab.snapshot.encoding }}</template>
            </span>
          </div>
          <div class="editorActions">
            <actionButton
              v-if="imageEditor && activeTab.kind === 'media' && activeTab.mediaKind === 'image' && activeTab.mediaUrl && !isGuidePreview"
              variant="secondary"
              size="compact"
              compactTouch
              @click="imageEditorOpen = true">
              <icon-edit :size="13" aria-hidden="true" />
              <span>编辑图片</span>
            </actionButton>
            <actionButton
              v-if="activeTab.kind === 'text' && !isGuidePreview"
              :variant="isTabDirty(activeTab) ? 'ink' : 'secondary'"
              size="compact"
              compactTouch
              :loading="activeTab.saving"
              :disabled="!isTabDirty(activeTab) || activeTab.saving || activeTab.loading"
              @click="saveActiveTab">
              <icon-device-floppy v-if="!activeTab.saving" :size="13" aria-hidden="true" />
              <span>{{ isTabDirty(activeTab) ? "保存" : "已保存" }}</span>
            </actionButton>
            <button
              v-if="!isGuidePreview"
              type="button"
              class="toolIconBtn"
              :disabled="activeTab.loading"
              aria-label="重新读取文件"
              title="从磁盘重新读取"
              @click="reloadTab(activeTab)">
              <icon-refresh :size="14" :class="{ spin: activeTab.loading }" aria-hidden="true" />
            </button>
            <button
              v-if="!isGuidePreview"
              type="button"
              class="toolIconBtn"
              aria-label="在文件管理器中定位"
              title="在文件管理器中定位"
              @click="revealEntry(activeTab.path)">
              <icon-folder-share :size="14" aria-hidden="true" />
            </button>
            <button
              v-if="!isGuidePreview"
              type="button"
              class="toolIconBtn"
              aria-label="使用系统默认应用打开"
              title="用系统默认应用打开"
              @click="openExternal(activeTab.path)">
              <icon-external-link :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>

        <div v-if="activeTab.loading" class="editorStatusBox">
          <component :is="spinnerIcon" :size="18" class="spin" />
          <span>正在读取文件…</span>
        </div>

        <div v-else-if="activeTab.error" class="editorStatusBox error" role="alert">
          <icon-alert-circle :size="18" aria-hidden="true" />
          <span>{{ activeTab.error }}</span>
          <actionButton variant="secondary" size="compact" @click="reloadTab(activeTab)">重试</actionButton>
        </div>

        <div v-else-if="activeTab.kind === 'media' && activeTab.mediaUrl" class="mediaPreviewBox">
          <img
            v-if="activeTab.mediaKind === 'image'"
            :src="activeTab.mediaUrl"
            :alt="activeTab.path"
            :role="imageEditor && !isGuidePreview ? 'button' : undefined"
            :tabindex="imageEditor && !isGuidePreview ? 0 : undefined"
            :title="imageEditor && !isGuidePreview ? '点击打开图片编辑器' : activeTab.path"
            class="mediaImage"
            :class="{ isEditable: Boolean(imageEditor && !isGuidePreview) }"
            @click="openActiveImageEditor"
            @keydown.enter.prevent="openActiveImageEditor"
            @keydown.space.prevent="openActiveImageEditor" />
          <video
            v-else-if="activeTab.mediaKind === 'video'"
            :src="activeTab.mediaUrl"
            controls
            class="mediaVideo" />
          <audio
            v-else-if="activeTab.mediaKind === 'audio'"
            :src="activeTab.mediaUrl"
            controls
            class="mediaAudio" />
        </div>

        <div v-else-if="activeTab.kind === 'tooLarge' || activeTab.kind === 'binary'" class="editorStatusBox">
          <icon-file-off :size="24" stroke="1.5" aria-hidden="true" />
          <p class="statusTitle">{{ activeTab.kind === "tooLarge" ? "文件超过 512 KiB 在线编辑上限" : "二进制文件暂不支持文本编辑" }}</p>
          <p class="statusSub">可在系统默认应用或文件管理器中打开查看。</p>
          <div v-if="!isGuidePreview" class="statusBtns">
            <actionButton variant="secondary" size="compact" @click="openExternal(activeTab.path)">系统应用打开</actionButton>
            <actionButton variant="ghost" size="compact" @click="revealEntry(activeTab.path)">访达 / 资源管理器定位</actionButton>
          </div>
        </div>

        <template v-else>
          <div v-if="activeTab.conflict && isTabDirty(activeTab)" class="conflictBar" role="alert">
            <span>{{ activeTab.conflict.missing ? "磁盘上的文件已被删除或移走，你的修改还没保存" : "磁盘上的文件已被改动，你的修改还没保存" }}</span>
            <div class="conflictActions">
              <actionButton
                v-if="activeTab.conflict.disk"
                variant="secondary"
                size="compact"
                :aria-pressed="activeTab.conflict.viewing"
                @click="activeTab.conflict.viewing = !activeTab.conflict.viewing">
                {{ activeTab.conflict.viewing ? "返回编辑" : "查看磁盘版本" }}
              </actionButton>
              <actionButton
                v-if="activeTab.conflict.disk || activeTab.conflict.missing"
                variant="secondary"
                size="compact"
                :loading="activeTab.saving"
                @click="saveTab(activeTab, activeTab.conflict.disk ?? null)">
                {{ activeTab.conflict.missing ? "重新创建" : "覆盖保存" }}
              </actionButton>
              <actionButton
                variant="danger"
                size="compact"
                :disabled="activeTab.saving"
                @click="activeTab.conflict.missing ? closeTab(activeTab.path) : reloadTab(activeTab)">
                放弃我的修改
              </actionButton>
            </div>
          </div>
          <div v-if="conflictDiff" class="conflictDiff">
            <diffView :diff="conflictDiff" />
          </div>
          <div v-show="!conflictDiff" class="codeEditorWrap">
            <div ref="gutterRef" class="lineGutter tabularNums" aria-hidden="true">
              <div v-for="n in lineCount" :key="n" class="gutterLine" :class="{ marked: n === activeTab.line }">{{ n }}</div>
            </div>
            <textarea
              ref="textareaRef"
              :value="activeTab.content"
              class="codeTextarea"
              spellcheck="false"
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              wrap="off"
              :readonly="Boolean(isGuidePreview)"
              :aria-label="`编辑文件 ${activeTab.path}`"
              @input="onEditorInput"
              @scroll="syncGutterScroll"
              @keydown="onEditorKeydown" />
          </div>
        </template>
      </template>

      <div v-else class="editorEmpty">
        <icon-file-code :size="26" stroke="1.4" aria-hidden="true" />
        <p class="emptyTitle">{{ showSplitPane && !dirDock.dirCollapsed.value ? "从右侧目录选择文件预览或编辑" : "选择项目文件预览或编辑" }}</p>
        <p class="emptyHint">支持文本/代码带版本校验保存（Cmd/Ctrl+S）与图片、音视频预览。</p>
        <actionButton
          v-if="!showSplitPane || dirDock.dirCollapsed.value"
          variant="secondary"
          size="compact"
          class="emptyBrowseBtn"
          @click="showSplitPane ? dirDock.setCollapsed(false) : (dirPopoverOpen = true)">
          <icon-folders :size="14" aria-hidden="true" />
          <span>展开文件目录</span>
        </actionButton>
      </div>
    </div>

    <!-- 宽屏模式下右侧可拖拽调节宽度的目录停靠栏（支持收起） -->
    <template v-if="showSplitPane">
      <div
        class="dirResizer"
        :class="{ active: dirDock.isResizing.value, isCollapsed: dirDock.dirCollapsed.value }"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整右侧文件目录宽度（双击恢复默认）"
        :aria-valuemin="dirDock.minDirWidth"
        :aria-valuemax="dirDock.maxDirWidth.value"
        :aria-valuenow="dirDock.dirWidth.value"
        :aria-hidden="dirDock.dirCollapsed.value || undefined"
        :tabindex="dirDock.dirCollapsed.value ? -1 : 0"
        title="拖拽调整目录宽度，双击恢复默认"
        @pointerdown="dirDock.onResizerPointerDown"
        @pointermove="dirDock.onResizerPointerMove"
        @pointerup="dirDock.finishResize"
        @pointercancel="dirDock.finishResize"
        @lostpointercapture="dirDock.finishResize()"
        @dblclick="dirDock.resetWidth"
        @keydown="dirDock.onResizerKeydown" />
      <aside
        ref="dirDockRef"
        class="dirDockWrap"
        :class="{ isCollapsed: dirDock.dirCollapsed.value }"
        :style="dirDock.dockStyle.value"
        :inert="dirDock.dirCollapsed.value || undefined"
        :aria-hidden="dirDock.dirCollapsed.value || undefined"
        aria-label="项目文件目录">
        <div class="dirDockInner">
          <fileDirList
            collapsible
            :currentDirPath="currentDirPath"
            :entries="filteredEntries"
            :activeTabPath="activeTabPath"
            :loadingDir="loadingDir"
            :dirError="dirError"
            :dirFilter="dirFilter"
            :isGuidePreview="isGuidePreview"
            @update:dirFilter="dirFilter = $event"
            @navigateDir="navigateDir"
            @navigateUp="navigateUp"
            @refresh="loadDirectory(currentDirPath)"
            @createItem="createItem"
            @selectEntry="onSelectEntry"
            @openFromFilter="openFromFilter"
            @revealEntry="revealEntry"
            @collapse="dirDock.setCollapsed(true)" />
        </div>
      </aside>
    </template>

    <component
      :is="imageEditor"
      v-if="imageEditor && activeTab?.kind === 'media' && activeTab.mediaKind === 'image' && activeTab.mediaUrl"
      v-model:open="imageEditorOpen"
      :src="activeTab.mediaUrl"
      :title="splitFilePath(activeTab.path).name"
      :directory="directory"
      :sourcePath="activeTab.path"
      :saveLabel="isPngPath(activeTab.path) ? '覆盖保存' : '另存为 PNG'"
      :onSave="saveEditedInspectorImage" />
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import {
  IconAlertCircle,
  IconChevronDown,
  IconDeviceFloppy,
  IconEdit,
  IconExternalLink,
  IconFileCode,
  IconFileOff,
  IconFolderShare,
  IconFolders,
  IconList,
  IconRefresh,
  IconX,
} from "@tabler/icons-vue";
import { mediaKindForPath, splitFilePath } from "../format";
import { useHost, type HarnessTextSnapshot, type HarnessWorkspaceEntry } from "../host";
import diffView from "../remote/sync/diffView.vue";
import { insertTextareaText } from "../rows/composerExpand";
import fileDirList from "./fileDirList.vue";
import { useDirDock } from "./useDirDock";

const maxEditableBytes = 512 * 1024;
const maxOpenTabs = 12;

type OpenFileTab = {
  path: string;
  kind: "text" | "media" | "binary" | "tooLarge";
  content: string;
  savedContent: string;
  snapshot: HarnessTextSnapshot | null;
  mediaKind: "image" | "video" | "audio" | null;
  mediaUrl: string | null;
  releaseMedia?: () => void;
  loading: boolean;
  saving: boolean;
  /** 回合结束或切分支后还没重读过，切到眼前时补读。 */
  stale: boolean;
  /** 保存时发现磁盘内容已不是打开时的版本。disk 是当时读到的磁盘版本，覆盖保存只覆盖这一版。 */
  conflict?: { disk?: HarnessTextSnapshot; missing?: boolean; viewing?: boolean };
  /** 从会话里的「文件:行号」打开时要看的那一行。 */
  line?: number;
  /** 切走时读到的位置。 */
  scrollTop?: number;
  error: string;
};

const {
  useWorkspaceFiles,
  isMediaFile,
  toast,
  confirmDialog,
  components: { spinnerIcon, actionButton, popoverPanel, imageEditor },
} = useHost();

const props = defineProps<{
  directory: string;
  active?: boolean;
  maximized?: boolean;
  wideSplit?: boolean;
  isGuidePreview?: boolean;
}>();

const emit = defineEmits<{ fileSaved: [path: string] }>();

const inspectorRef = ref<HTMLElement>();
const dirDockRef = ref<HTMLElement>();
const dirDock = useDirDock({ containerRef: inspectorRef, dockRef: dirDockRef, resizerWidth: 8 });

const currentDirPath = ref("");
const entries = ref<HarnessWorkspaceEntry[]>([]);
const loadingDir = ref(false);
const dirError = ref("");
const dirFilter = ref("");
const dirPopoverOpen = ref(false);
const popoverDirRef = ref<InstanceType<typeof fileDirList>>();

const openTabs = ref<OpenFileTab[]>([]);
const activeTabPath = ref<string | null>(null);
const imageEditorOpen = ref(false);
const gutterRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();

let dirStale = false;
let dirLoadSeq = 0;
let dirAbort: AbortController | undefined;
const tabLoadSeq = new WeakMap<OpenFileTab, number>();

const showSplitPane = computed(() => Boolean(props.maximized || props.wideSplit));
const activeTab = computed(() => openTabs.value.find(tab => tab.path === activeTabPath.value) ?? null);

const filteredEntries = computed(() => {
  const q = dirFilter.value.trim().toLowerCase();
  const list = q
    ? entries.value.filter(item => item.name.toLowerCase().includes(q) || item.path.toLowerCase().includes(q))
    : entries.value;
  return [...list].sort((a, b) => {
    if (a.type !== b.type) return a.type === "directory" ? -1 : 1;
    return a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
  });
});

const lineCount = computed(() => {
  const tab = activeTab.value;
  if (!tab || tab.kind !== "text") return 1;
  if (!tab.content) return 1;
  let count = 1;
  for (let i = 0; i < tab.content.length; i++) {
    if (tab.content.charCodeAt(i) === 10) count++;
  }
  return count;
});

function isMediaPath(path: string): boolean {
  return isMediaFile(path) || mediaKindForPath(path) !== null;
}

function isPngPath(path: string): boolean {
  return /\.png$/i.test(path);
}

function openActiveImageEditor() {
  if (!imageEditor || props.isGuidePreview) return;
  const tab = activeTab.value;
  if (!tab || tab.kind !== "media" || tab.mediaKind !== "image" || !tab.mediaUrl) return;
  imageEditorOpen.value = true;
}

async function saveEditedInspectorImage(payload: { blob: Blob }) {
  const tab = activeTab.value;
  const dir = props.directory;
  if (!tab || !dir || tab.kind !== "media" || tab.mediaKind !== "image") return;
  const files = useWorkspaceFiles(dir);
  if (isPngPath(tab.path)) {
    await files.write(tab.path, payload.blob, false);
    if (dir !== props.directory) return;
    await loadTabContent(tab, dir);
    emit("fileSaved", tab.path);
    return;
  }
  const { dir: parentDir, name } = splitFilePath(tab.path);
  const baseName = name.replace(/\.[^.]+$/, "") || "image";
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  const nextName = `${baseName}-edited-${stamp}.png`;
  const targetPath = parentDir ? `${parentDir}/${nextName}` : nextName;
  await files.write(targetPath, payload.blob, false);
  if (dir !== props.directory) return;
  emit("fileSaved", targetPath);
  await loadDirectory(currentDirPath.value);
  await openFile(targetPath);
}

function isTabDirty(tab: OpenFileTab): boolean {
  return tab.kind === "text" && tab.content !== tab.savedContent;
}

function releaseTabResources(tab: OpenFileTab) {
  if (tab.releaseMedia) {
    tab.releaseMedia();
    tab.releaseMedia = undefined;
  }
  tab.mediaUrl = null;
}

function clearAllTabs() {
  for (const tab of openTabs.value) releaseTabResources(tab);
  openTabs.value = [];
  activeTabPath.value = null;
}

async function loadDirectory(subPath: string) {
  const dir = props.directory;
  if (!dir) return;
  if (props.isGuidePreview) {
    currentDirPath.value = "";
    dirError.value = "";
    entries.value = [
      { name: "src", path: "src", type: "directory" },
      { name: "Cargo.toml", path: "Cargo.toml", type: "file" },
      { name: "readme.md", path: "readme.md", type: "file" },
    ];
    return;
  }
  dirAbort?.abort();
  const controller = new AbortController();
  dirAbort = controller;
  const seq = ++dirLoadSeq;
  dirStale = false;
  loadingDir.value = true;
  dirError.value = "";
  const files = useWorkspaceFiles(dir);
  try {
    const result = await files.list(subPath, controller.signal);
    if (seq !== dirLoadSeq || dir !== props.directory) return;
    currentDirPath.value = subPath;
    entries.value = result.entries;
  } catch (error) {
    if (controller.signal.aborted || seq !== dirLoadSeq || dir !== props.directory) return;
    dirError.value = error instanceof Error ? error.message : "读取目录失败";
  } finally {
    if (seq === dirLoadSeq) loadingDir.value = false;
  }
}

function navigateDir(path: string) {
  dirFilter.value = "";
  void loadDirectory(path);
}

function navigateUp() {
  if (!currentDirPath.value) return;
  const parts = currentDirPath.value.split("/").filter(Boolean);
  parts.pop();
  navigateDir(parts.join("/"));
}

function onSelectEntry(entry: HarnessWorkspaceEntry) {
  if (entry.type === "directory") {
    navigateDir(entry.path);
    return;
  }
  void openFile(entry.path);
}

function openFromFilter() {
  const q = dirFilter.value.trim();
  if (!q) return;
  const exact = filteredEntries.value.find(item => item.name.toLowerCase() === q.toLowerCase() || item.path.toLowerCase() === q.toLowerCase());
  if (exact) {
    onSelectEntry(exact);
    return;
  }
  if (filteredEntries.value.length === 1) {
    onSelectEntry(filteredEntries.value[0]!);
    return;
  }
  const normalized = q.replace(/\\/g, "/").replace(/^\/+/, "");
  if (normalized) void openFile(normalized);
}

function activateTab(path: string) {
  activeTabPath.value = path;
  imageEditorOpen.value = false;
  dirPopoverOpen.value = false;
}

// 各文件共用一个编辑框：切走时记下读到哪，切回来接着看，不沿用别的文件的位置。
watch(activeTabPath, async (path, previous) => {
  const left = openTabs.value.find(tab => tab.path === previous);
  if (left && textareaRef.value) left.scrollTop = textareaRef.value.scrollTop;
  await nextTick();
  if (!textareaRef.value || activeTabPath.value !== path) return;
  textareaRef.value.scrollTop = activeTab.value?.scrollTop ?? 0;
  syncGutterScroll();
});

function onDirPopoverOpened() {
  popoverDirRef.value?.focusFilter?.();
}

async function loadTabContent(tab: OpenFileTab, dir: string, options?: { quiet?: boolean }) {
  const quiet = Boolean(options?.quiet);
  const seq = (tabLoadSeq.get(tab) ?? 0) + 1;
  tabLoadSeq.set(tab, seq);
  const isStale = () => tabLoadSeq.get(tab) !== seq || dir !== props.directory || !openTabs.value.includes(tab);
  const isUserEditing = () => quiet && (isTabDirty(tab) || tab.saving);

  if (props.isGuidePreview) {
    if (quiet) return;
    tab.kind = "text";
    tab.content = `// Preview: ${tab.path}\npub fn resolveWorkspace() -> bool {\n    true\n}\n`;
    tab.savedContent = tab.content;
    tab.snapshot = { text: tab.content, revision: "preview", encoding: "utf-8" };
    tab.loading = false;
    tab.error = "";
    return;
  }

  tab.stale = false;
  // 静默刷新不置 loading 也不提前释放资源，避免卸载编辑器造成闪烁与阅读位置丢失。
  if (!quiet) {
    tab.loading = true;
    tab.error = "";
    tab.conflict = undefined;
    releaseTabResources(tab);
  }
  const files = useWorkspaceFiles(dir);
  try {
    const mediaKind = mediaKindForPath(tab.path);
    if (mediaKind && isMediaPath(tab.path)) {
      const handle = files.acquireUrl(tab.path);
      try {
        const url = await handle.url;
        if (isStale() || isUserEditing()) {
          handle.release();
          return;
        }
        if (quiet && tab.kind === "media" && tab.mediaKind === mediaKind && tab.mediaUrl === url) {
          handle.release();
          tab.error = "";
          return;
        }
        releaseTabResources(tab);
        tab.kind = "media";
        tab.mediaKind = mediaKind;
        tab.mediaUrl = url;
        tab.releaseMedia = handle.release;
        tab.content = "";
        tab.savedContent = "";
        tab.snapshot = null;
        tab.error = "";
        return;
      } catch (error) {
        handle.release();
        throw error;
      }
    }

    const stat = await files.stat(tab.path);
    if (isStale() || isUserEditing()) return;
    if (stat.size > maxEditableBytes) {
      releaseTabResources(tab);
      tab.kind = "tooLarge";
      tab.content = "";
      tab.savedContent = "";
      tab.snapshot = null;
      tab.error = "";
      return;
    }

    const snapshot = await files.readTextSnapshot(tab.path, { maxBytes: maxEditableBytes });
    if (isStale() || isUserEditing()) return;
    tab.conflict = undefined;
    if (snapshot.text.includes("\0")) {
      releaseTabResources(tab);
      tab.kind = "binary";
      tab.content = "";
      tab.savedContent = "";
      tab.snapshot = null;
      tab.error = "";
      return;
    }

    // 磁盘文本未变化时仅刷新版本快照与基线，不触碰编辑器 DOM。
    if (quiet && tab.kind === "text" && tab.content === snapshot.text) {
      tab.snapshot = snapshot;
      tab.savedContent = snapshot.text;
      tab.error = "";
      return;
    }

    const prevEl = quiet && tab.kind === "text" && activeTabPath.value === tab.path ? textareaRef.value : undefined;
    const prevScrollTop = prevEl?.scrollTop ?? 0;
    const prevScrollLeft = prevEl?.scrollLeft ?? 0;
    const wasFocused = Boolean(prevEl && document.activeElement === prevEl);
    const prevStart = prevEl?.selectionStart ?? 0;
    const prevEnd = prevEl?.selectionEnd ?? 0;
    const prevDir = prevEl?.selectionDirection ?? "none";

    releaseTabResources(tab);
    tab.kind = "text";
    tab.snapshot = snapshot;
    tab.content = snapshot.text;
    tab.savedContent = snapshot.text;
    tab.error = "";

    if (prevEl) {
      await nextTick();
      if (isStale() || isUserEditing() || activeTabPath.value !== tab.path) return;
      const nextEl = textareaRef.value;
      if (nextEl) {
        if (wasFocused) {
          const len = nextEl.value.length;
          nextEl.setSelectionRange(Math.min(prevStart, len), Math.min(prevEnd, len), prevDir);
        }
        nextEl.scrollTop = prevScrollTop;
        nextEl.scrollLeft = prevScrollLeft;
        syncGutterScroll();
      }
    }
  } catch (error) {
    if (isStale() || isUserEditing()) return;
    if (quiet) {
      tab.stale = true;
    } else {
      tab.error = error instanceof Error ? error.message : "读取文件失败";
    }
  } finally {
    if (!quiet && tabLoadSeq.get(tab) === seq) {
      tab.loading = false;
    }
  }
}

/** 滚到指定行（留在上方三分之一处），行号一并标出。 */
async function showLine(tab: OpenFileTab, line: number) {
  tab.line = line;
  await nextTick();
  const editor = textareaRef.value;
  if (!editor || tab.kind !== "text" || activeTabPath.value !== tab.path) return;
  const lineHeight = Number.parseFloat(getComputedStyle(editor).lineHeight);
  if (!lineHeight) return;
  editor.scrollTop = Math.max(0, (line - 1) * lineHeight - editor.clientHeight / 3);
  syncGutterScroll();
}

async function openFile(rawPath: string, line?: number) {
  const dir = props.directory;
  const relPath = rawPath.replace(/\\/g, "/").replace(/^\/+/, "");
  if (!dir || !relPath) return;

  const existing = openTabs.value.find(item => item.path === relPath);
  if (existing) {
    existing.line = line;
    activateTab(existing.path);
    if (existing.error && !isTabDirty(existing) && !existing.loading) await loadTabContent(existing, dir);
    else await refreshTab(existing, true);
    if (line) await showLine(existing, line);
    return;
  }

  if (openTabs.value.length >= maxOpenTabs) {
    const cleanOldest = openTabs.value.find(item => !isTabDirty(item) && item.path !== activeTabPath.value);
    if (cleanOldest) {
      releaseTabResources(cleanOldest);
      openTabs.value = openTabs.value.filter(item => item !== cleanOldest);
    }
  }

  const nextTab: OpenFileTab = {
    path: relPath,
    kind: "text",
    content: "",
    savedContent: "",
    snapshot: null,
    mediaKind: null,
    mediaUrl: null,
    loading: true,
    saving: false,
    stale: false,
    error: "",
  };
  openTabs.value = [...openTabs.value, nextTab];
  activeTabPath.value = relPath;
  dirPopoverOpen.value = false;
  const reactiveTab = openTabs.value.find(item => item.path === relPath);
  if (!reactiveTab) return;
  await loadTabContent(reactiveTab, dir);
  if (line) await showLine(reactiveTab, line);
}

async function reloadTab(tab: OpenFileTab) {
  const dir = props.directory;
  if (!dir) return;
  if (isTabDirty(tab)) {
    const confirmed = await confirmDialog
      .confirm(`「${splitFilePath(tab.path).name}」有未保存的修改，重新读取将放弃这些修改，是否继续？`, "重新读取文件", {
        type: "warning",
        confirmButtonText: "放弃修改并刷新",
        cancelButtonText: "取消",
      })
      .catch(() => null);
    if (!confirmed) return;
  }
  await loadTabContent(tab, dir);
}

async function closeTab(path: string) {
  const tab = openTabs.value.find(item => item.path === path);
  if (!tab) return;
  if (isTabDirty(tab)) {
    const confirmed = await confirmDialog
      .confirm(`「${splitFilePath(tab.path).name}」有未保存的修改，确定放弃并关闭吗？`, "关闭文件", {
        type: "warning",
        confirmButtonText: "放弃并关闭",
        cancelButtonText: "取消",
      })
      .catch(() => null);
    if (!confirmed) return;
  }
  releaseTabResources(tab);
  const idx = openTabs.value.indexOf(tab);
  const nextTabs = openTabs.value.filter(item => item !== tab);
  openTabs.value = nextTabs;
  if (activeTabPath.value === path) {
    activeTabPath.value = nextTabs[Math.min(idx, nextTabs.length - 1)]?.path ?? null;
  }
}

function saveActiveTab() {
  if (activeTab.value?.snapshot) return saveTab(activeTab.value, activeTab.value.snapshot);
}

// base 是要覆盖的磁盘版本，磁盘已不是这一版时后端拒绝；为空表示文件已不在，按新文件写入。
async function saveTab(tab: OpenFileTab, base: HarnessTextSnapshot | null) {
  const dir = props.directory;
  if (!dir || tab.kind !== "text" || !isTabDirty(tab) || tab.saving) return;
  tab.saving = true;
  const files = useWorkspaceFiles(dir);
  const text = tab.content;
  try {
    let saved: HarnessTextSnapshot;
    if (base) {
      saved = { ...base, text, revision: await files.writeTextSnapshot(tab.path, text, base) };
    } else {
      const parent = tab.path.split("/").slice(0, -1).join("/");
      if (parent) await files.mkdir(parent, true);
      await files.write(tab.path, text, true);
      saved = await files.readTextSnapshot(tab.path, { maxBytes: maxEditableBytes });
    }
    if (dir !== props.directory) return;
    tab.snapshot = saved;
    tab.savedContent = saved.text;
    tab.conflict = undefined;
    emit("fileSaved", tab.path);
    toast.success(`已保存 ${splitFilePath(tab.path).name}`);
  } catch (error) {
    if (dir !== props.directory) return;
    // 工程被别处占用也是 409，按错误码区分。连同所在文件夹一起删掉时是 404。
    const code = axios.isAxiosError<{ data?: { code?: string } }>(error) ? error.response?.data?.data?.code : "";
    if (code !== "ESTALE" && code !== "EEXIST" && code !== "ENOENT") {
      toast.error(error instanceof Error ? error.message : "保存文件失败");
      return;
    }
    tab.stale = true;
    if (tab.conflict) toast.error("磁盘上的文件又变了，请重新确认");
    try {
      const disk = await files.readTextSnapshot(tab.path, { maxBytes: maxEditableBytes });
      tab.conflict = { disk, viewing: tab.conflict?.viewing };
    } catch (readError) {
      const missing = axios.isAxiosError(readError) && readError.response?.status === 404;
      tab.conflict = { missing };
      if (!missing) toast.error(readError instanceof Error ? readError.message : "读取磁盘版本失败");
    }
  } finally {
    tab.saving = false;
  }
}

const conflictDiff = computed(() => {
  const tab = activeTab.value;
  const disk = tab?.conflict?.viewing && isTabDirty(tab) ? tab.conflict.disk : undefined;
  if (!tab || !disk) return;
  return { relPath: tab.path, beforeLabel: "磁盘版本", afterLabel: "我的修改", binary: false, truncated: false, before: disk.text, after: tab.content };
});

function onEditorInput(event: Event) {
  const tab = activeTab.value;
  if (!tab || tab.kind !== "text") return;
  tab.content = (event.target as HTMLTextAreaElement).value;
}

function syncGutterScroll() {
  if (gutterRef.value && textareaRef.value) {
    gutterRef.value.scrollTop = textareaRef.value.scrollTop;
  }
}

function onEditorKeydown(event: KeyboardEvent) {
  if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "s") {
    event.preventDefault();
    void saveActiveTab();
    return;
  }
  if (event.key === "Tab" && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey && !props.isGuidePreview) {
    event.preventDefault();
    const el = event.target as HTMLTextAreaElement;
    const tab = activeTab.value;
    if (!tab || tab.kind !== "text") return;
    insertTextareaText(el, "  ");
  }
}

async function createItem(kind: "file" | "directory") {
  const dir = props.directory;
  if (!dir) return;
  dirPopoverOpen.value = false;
  const result = await confirmDialog
    .prompt(
      kind === "file" ? "请输入新文件名（支持子路径，如 src/helper.ts）" : "请输入新文件夹名称",
      kind === "file" ? "新建文件" : "新建文件夹",
      {
        inputPlaceholder: kind === "file" ? "例如：notes.md" : "例如：scripts",
        confirmButtonText: "创建",
        cancelButtonText: "取消",
        inputValidator: value => Boolean(value?.trim()) || "名称不能为空",
      },
    )
    .catch(() => null);
  if (!result) return;
  const cleanName = result.value.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  if (!cleanName) return;
  const targetPath = currentDirPath.value ? `${currentDirPath.value}/${cleanName}` : cleanName;
  const files = useWorkspaceFiles(dir);
  try {
    if (kind === "directory") {
      await files.mkdir(targetPath, true);
      await loadDirectory(currentDirPath.value);
    } else {
      await files.write(targetPath, "", true);
      await loadDirectory(currentDirPath.value);
      await openFile(targetPath);
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "创建失败");
  }
}

async function revealEntry(path: string) {
  const dir = props.directory;
  if (!dir) return;
  try {
    await useWorkspaceFiles(dir).reveal(path);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "无法定位文件");
  }
}

async function openExternal(path: string) {
  const dir = props.directory;
  if (!dir) return;
  try {
    await useWorkspaceFiles(dir).openFile(path);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "无法打开文件");
  }
}

// 补上磁盘上的新内容。有未保存修改、正在读写的标签不动。
// 图片编辑器开着时也不重载：重载会先清空 mediaUrl 卸下编辑器，未保存的版本与进行中的生成随之丢失。
async function refreshTab(tab: OpenFileTab, force = false) {
  const dir = props.directory;
  if (!dir || !(tab.stale || force) || isTabDirty(tab) || tab.loading || tab.saving || imageEditorOpen.value) return;
  // 预览地址在占用期间有缓存，媒体要先释放再读才会更新，因此只在确知过期时重载。
  if (tab.kind === "media") {
    if (tab.stale) await loadTabContent(tab, dir);
    return;
  }
  await loadTabContent(tab, dir, { quiet: true });
}

// 回合结束或切分支后：目录与所有没改过的标签都算过期，正在看的立即重读，其余等切到眼前再读。
async function refreshAfterTurn() {
  if (!props.directory || props.isGuidePreview) return;
  dirStale = true;
  for (const tab of openTabs.value) if (!isTabDirty(tab)) tab.stale = true;
  if (!props.active) return;
  const current = activeTab.value;
  await Promise.all([
    loadDirectory(currentDirPath.value),
    current && current.kind !== "media" ? refreshTab(current) : undefined,
  ]);
}

watch(
  () => props.directory,
  nextDir => {
    dirAbort?.abort();
    clearAllTabs();
    currentDirPath.value = "";
    entries.value = [];
    dirError.value = "";
    dirFilter.value = "";
    dirPopoverOpen.value = false;
    if (nextDir) void loadDirectory("");
  },
  { immediate: true },
);

watch(showSplitPane, wide => {
  if (wide) dirPopoverOpen.value = false;
});

watch(
  () => props.active,
  isActive => {
    if (!isActive) dirPopoverOpen.value = false;
    else if (dirStale) void loadDirectory(currentDirPath.value);
  },
);

watch(
  () => props.active ? activeTab.value : null,
  tab => {
    if (tab) void refreshTab(tab);
  },
);

onBeforeUnmount(() => {
  dirAbort?.abort();
  clearAllTabs();
});

// 只对外提供修改标记。已脏的标签继续输入时，也会生成新的标记。
const dirtyRevision = computed(() => openTabs.value.filter(isTabDirty).length ? Symbol() : undefined);
defineExpose({
  openFile,
  refreshAfterTurn,
  isDirty: () => openTabs.value.some(isTabDirty),
  dirtyRevision,
});
</script>

<style scoped lang="scss">
.fileInspector {
  display: flex;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  overflow: hidden;

  .dirResizer {
    position: relative;
    flex: 0 0 8px;
    width: 8px;
    cursor: col-resize;
    touch-action: none;
    transition: width var(--uiDurationSlow) var(--uiEaseOutExpo), flex-basis var(--uiDurationSlow) var(--uiEaseOutExpo), opacity var(--uiDurationFast) var(--uiEaseStandard);

    &::before {
      position: absolute;
      top: 0;
      bottom: 0;
      left: 50%;
      width: 1px;
      background: var(--uiBorderSubtle);
      transform: translateX(-50%);
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
      content: "";
    }

    &::after {
      position: absolute;
      top: 50%;
      left: 50%;
      width: 3px;
      height: 32px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      opacity: 0;
      transform: translate(-50%, -50%) scaleY(0.7);
      transition:
        opacity var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard),
        background-color var(--uiDurationFast) var(--uiEaseStandard);
      content: "";
    }

    &:hover::after,
    &:focus-visible::after,
    &.active::after {
      opacity: 0.72;
      transform: translate(-50%, -50%) scaleY(1);
    }

    &.active::after {
      opacity: 1;
      background: var(--uiAccent);
    }

    &:focus-visible { outline: none; }

    &.isCollapsed {
      flex-basis: 0;
      width: 0;
      opacity: 0;
      pointer-events: none;
    }
  }

  .dirDockWrap {
    flex: 0 0 auto;
    width: var(--dirDockWidth, 236px);
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    transition:
      width var(--uiDurationSlow) var(--uiEaseOutExpo),
      opacity var(--uiDurationFast) var(--uiEaseStandard);

    &.isCollapsed {
      width: 0 !important;
      opacity: 0;
      pointer-events: none;
    }

    .dirDockInner {
      width: var(--dirDockWidth, 236px);
      height: 100%;
      min-height: 0;
    }
  }

  &.isResizing {
    -webkit-user-select: none;
    user-select: none;

    .dirResizer,
    .dirDockWrap {
      transition: none;
    }
  }

  .editorPane {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    overflow: hidden;

    .openTabsBar {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex-shrink: 0;
      padding: var(--uiSpace8) var(--uiSpace10) var(--uiSpace4);

      .dirPopoverAnchor {
        display: inline-flex;
        align-items: center;
        flex-shrink: 0;
      }

      .browseToggleBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        flex-shrink: 0;
        height: 26px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillStrong); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
        &.active {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);

          .toggleChevron { transform: rotate(180deg); }
        }

        .toggleChevron {
          transition: transform var(--uiDurationFast) var(--uiEaseStandard);
        }
      }

      .expandDirIconBtn {
        margin-left: auto;
      }

      .dirToggleIcon {
        transform: scaleX(-1);
      }

      .tabStrip {
        display: flex;
        flex: 1;
        align-items: center;
        gap: var(--uiSpace4);
        min-width: 0;
        overflow-x: auto;
        scrollbar-width: none;

        &::-webkit-scrollbar { display: none; }

        .fileTab {
          display: inline-flex;
          align-items: center;
          flex-shrink: 0;
          max-width: 168px;
          height: 26px;
          padding-right: 3px;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); font-weight: 600; }

          .fileTabSelect {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            min-width: 0;
            height: 100%;
            padding: 0 var(--uiSpace4) 0 var(--uiSpace8);
            border: 0;
            border-radius: inherit;
            background: transparent;
            color: inherit;
            font: inherit;
            font-size: var(--uiFontCaption);
            cursor: pointer;

            &:focus-visible { outline: none; background: var(--uiFocusPlate); }

            .dirtyDot {
              flex-shrink: 0;
              width: 6px;
              height: 6px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiBrand);
            }

            .fileTabName {
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }
          }

          .fileTabClose {
            display: grid;
            place-items: center;
            flex-shrink: 0;
            width: 18px;
            height: 18px;
            padding: 0;
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextTertiary);
            cursor: pointer;

            &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          }
        }
      }
    }

    .editorHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      flex-shrink: 0;
      padding: var(--uiSpace6) var(--uiSpace10) var(--uiSpace8);

      .editorPathMeta {
        display: flex;
        flex: 1;
        flex-direction: column;
        min-width: 0;

        .editorPath {
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .editorStats {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
        }
      }

      .editorActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        flex-shrink: 0;
      }
    }

    .editorStatusBox {
      display: flex;
      flex: 1;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace8);
      padding: var(--uiSpace24);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      text-align: center;

      &.error { color: var(--uiDangerText); }
      .statusTitle { margin: 0; color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 600; }
      .statusSub { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
      .statusBtns { display: flex; gap: var(--uiSpace8); margin-top: var(--uiSpace4); }
    }

    .mediaPreviewBox {
      display: flex;
      flex: 1;
      align-items: center;
      justify-content: center;
      min-height: 0;
      padding: var(--uiSpace16);
      overflow: auto;

      .mediaImage,
      .mediaVideo {
        max-width: 100%;
        max-height: 100%;
        border-radius: var(--uiRadiusSm);
        box-shadow: none;
      }

      .mediaImage.isEditable {
        cursor: zoom-in;

        &:focus-visible {
          outline: none;
          opacity: 0.88;
        }
      }

      .mediaAudio {
        width: min(100%, 360px);
      }
    }

    .conflictBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6) var(--uiSpace8);
      flex-shrink: 0;
      margin: 0 var(--uiSpace10) var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontCaption);

      .conflictActions {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace4);
      }
    }

    .conflictDiff {
      display: flex;
      flex: 1;
      min-height: 0;
      margin: 0 var(--uiSpace10) var(--uiSpace10);

      :deep(.diffView) { flex: 1; }
      :deep(.diffBody) { max-height: none; }
    }

    .codeEditorWrap {
      display: flex;
      flex: 1;
      min-height: 0;
      margin: 0 var(--uiSpace10) var(--uiSpace10);
      overflow: hidden;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgNode);
      box-shadow: none;

      .lineGutter {
        flex-shrink: 0;
        min-width: 40px;
        padding: var(--uiSpace10) var(--uiSpace8);
        overflow: hidden;
        background: var(--uiFillSubtle);
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);
        font-variant-numeric: tabular-nums slashed-zero;
        text-align: right;
        -webkit-user-select: none;
        user-select: none;

        .gutterLine {
          height: var(--uiLineMono);

          &.marked {
            color: var(--uiTextPrimary);
            font-weight: 600;
          }
        }
      }

      .codeTextarea {
        flex: 1;
        min-width: 0;
        min-height: 0;
        padding: var(--uiSpace10) var(--uiSpace12);
        border: 0;
        outline: none;
        resize: none;
        background: transparent;
        color: var(--uiTextPrimary);
        caret-color: var(--uiBrand);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);
        font-variant-numeric: tabular-nums slashed-zero;
        tab-size: 2;
        white-space: pre;
        overflow: auto;
        overscroll-behavior: contain;
      }
    }

    .editorEmpty {
      display: flex;
      flex: 1;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace24);
      color: var(--uiTextTertiary);
      text-align: center;

      .emptyTitle { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); font-weight: 500; }
      .emptyHint { margin: 0; font-size: var(--uiFontCaption); line-height: var(--uiLineCaption); }
      .emptyBrowseBtn { margin-top: var(--uiSpace4); }
    }
  }

  .toolIconBtn {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
  .spin { animation: harnessFileSpin 0.9s linear infinite; }
}

@keyframes harnessFileSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .fileInspector {
    .dirResizer,
    .dirDockWrap { transition: none; }
    .spin { animation: none; }
  }
}
</style>

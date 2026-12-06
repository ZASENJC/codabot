<template>
  <modalDialog
    v-model="open"
    width="640px"
    :showClose="false"
    alignCenter
    destroyOnClose
    :style="{ padding: '0', overflow: 'hidden' }"
    aria-label="全局快速搜索"
    @opened="focusInput">
    <div class="searchPalette" @keydown="onPaletteKeydown">
      <!-- 顶部搜索栏：左侧分类切换胶囊 + 搜索输入框 + 右侧筛选/刷新按钮 -->
      <div class="paletteHeader">
        <dropdownMenu
          trigger="click"
          placement="bottom-start"
          :offset="6"
          menuLabel="切换搜索分类"
          @command="onSelectCategory">
          <button
            type="button"
            class="categoryTrigger"
            :aria-label="`当前搜索分类：${activeCategoryMeta.label}`">
            <span>{{ activeCategoryMeta.label }}</span>
            <icon-chevron-down :size="14" class="categoryChevron" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem
              v-for="item in categoryOptions"
              :key="item.id"
              :command="item.id"
              :selected="category === item.id">
              {{ item.label }}
            </dropdownItem>
          </template>
        </dropdownMenu>

        <input
          ref="inputRef"
          v-model="query"
          type="text"
          class="paletteInput"
          :placeholder="activeCategoryMeta.placeholder"
          :aria-label="activeCategoryMeta.placeholder"
          autocomplete="off"
          spellcheck="false" />

        <div class="paletteHeaderActions">
          <button
            v-if="query"
            type="button"
            class="headerActionBtn"
            aria-label="清空搜索词"
            title="清空"
            @click="clearQuery">
            <icon-x :size="14" aria-hidden="true" />
          </button>
          <button
            v-if="category === 'conversations' && projects.length > 1"
            type="button"
            class="headerActionBtn"
            :class="{ active: onlyCurrentProject }"
            :aria-pressed="onlyCurrentProject"
            :aria-label="onlyCurrentProject ? '已开启仅当前工程筛选，点击显示全部工程会话' : '仅显示当前工程会话'"
            :title="onlyCurrentProject ? '仅当前工程（点击显示全部）' : '仅显示当前工程会话'"
            @click="onlyCurrentProject = !onlyCurrentProject">
            <icon-filter :size="15" aria-hidden="true" />
          </button>
          <button
            v-else-if="category === 'files' && !isGuidePreview"
            type="button"
            class="headerActionBtn"
            :disabled="loadingFiles"
            aria-label="刷新文件索引"
            title="刷新当前工程文件索引"
            @click="loadFileIndex(true)">
            <icon-refresh :size="15" :class="{ spin: loadingFiles }" aria-hidden="true" />
          </button>
        </div>
      </div>

      <!-- 结果列表 -->
      <div ref="listRef" class="paletteList" role="listbox" :aria-label="`${activeCategoryMeta.label}搜索结果`">
        <div v-if="category === 'files' && loadingFiles && !resultItems.length" class="paletteState">
          <icon-loader-2 :size="16" class="spin" aria-hidden="true" />
          <span>正在扫描当前工程文件…</span>
        </div>
        <div v-else-if="!resultItems.length" class="paletteState">
          <span>{{ emptyMessage }}</span>
        </div>
        <button
          v-for="(item, idx) in resultItems"
          v-else
          :key="item.key"
          type="button"
          role="option"
          class="paletteRow"
          :class="{ isSelected: idx === activeIndex }"
          :aria-selected="idx === activeIndex"
          :data-row-index="idx"
          @pointermove="onRowPointerMove(idx, $event)"
          @click="activateItem(item)">
          <component :is="item.icon" :size="15" class="rowIcon" :class="item.iconTone" aria-hidden="true" />
          <span class="rowMain">
            <span class="rowTitle">{{ item.title }}</span>
            <span v-if="item.projectTag" class="rowProjectTag">
              <icon-folder :size="13" aria-hidden="true" />
              <span>{{ item.projectTag }}</span>
            </span>
            <span v-else-if="item.subtitle" class="rowSubtitle" dir="ltr">{{ item.subtitle }}</span>
          </span>
          <span v-if="item.pinned || item.meta" class="rowTrailingMeta">
            <icon-pinned v-if="item.pinned" :size="12" class="rowPinIcon" aria-label="已置顶" />
            <span v-if="item.meta" class="rowMeta tabularNums" :class="{ badge: item.metaBadge }">
              {{ item.meta }}
            </span>
          </span>
        </button>
      </div>

      <!-- 底部精简操作提示 -->
      <footer class="paletteFooter">
        <div class="footerHints">
          <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
          <span><kbd>↵</kbd> 打开</span>
          <span><kbd>Esc</kbd> 关闭</span>
        </div>
        <span class="footerCount tabularNums">
          <template v-if="category === 'conversations' && onlyCurrentProject">当前工程 · </template>
          {{ resultItems.length }} 项
        </span>
      </footer>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch, type Component } from "vue";
import {
  IconArrowsExchange,
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconBrain,
  IconChevronDown,
  IconCloud,
  IconFileCode,
  IconFilter,
  IconFolder,
  IconFolderPlus,
  IconGitCompare,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLayoutSidebarRightCollapse,
  IconLayoutSidebarRightExpand,
  IconLoader2,
  IconMessageCircle,
  IconMessagePlus,
  IconPhoto,
  IconPinned,
  IconRefresh,
  IconServer,
  IconSettings,
  IconX,
} from "@tabler/icons-vue";
import { formatShortPath, formatShortTime, mediaKindForPath, projectBaseName, splitFilePath } from "./format";
import { useHost, type HarnessAgentHistory, type HarnessProject } from "./host";
import { remoteTerminalEnabled } from "./remote/remoteSession";

export type SearchCategory = "commands" | "files" | "conversations" | "projects";

export type HarnessCommandId =
  | "newChat"
  | "pickDirectory"
  | "refreshSessions"
  | "tabGit"
  | "tabFiles"
  | "tabMemory"
  | "tabRemote"
  | "tabRemoteFiles"
  | "toggleLeft"
  | "toggleRight"
  | "toggleSwap"
  | "toggleMaximize"
  | "openSettings";

type CategoryMeta = {
  id: SearchCategory;
  label: string;
  placeholder: string;
};

const categoryOptions: readonly CategoryMeta[] = [
  { id: "commands", label: "命令", placeholder: "搜索快捷操作与命令…" },
  { id: "files", label: "文件", placeholder: "搜索当前工程文件…" },
  { id: "conversations", label: "会话", placeholder: "搜索会话或工程…" },
  { id: "projects", label: "工程", placeholder: "搜索已添加工程…" },
];

const ignoredScanDirs = new Set([
  ".git",
  "node_modules",
  "target",
  "dist",
  "build",
  ".tauriDev",
  ".coda",
  ".agent",
  ".next",
  ".nuxt",
  ".turbo",
  ".cache",
  "__pycache__",
  ".venv",
]);
const maxScanDepth = 4;
const maxScanFiles = 600;

const previewFiles = [
  "crates/codaRuntime/src/routes/fetchModels.rs",
  "packages/harness/src/harnessPage.vue",
  "packages/harness/src/rightInspector/gitDiffInspector.vue",
  "Cargo.toml",
  "readme.md",
];

const {
  useWorkspaceFiles,
  isMediaFile,
  components: { modalDialog, dropdownMenu, dropdownItem },
} = useHost();

const open = defineModel<boolean>({ default: false });

const props = defineProps<{
  projects: readonly HarnessProject[];
  currentDirectory: string;
  sessionsByDirectory: Readonly<Record<string, readonly HarnessAgentHistory[]>>;
  pinnedSessions?: Readonly<Record<string, readonly string[]>>;
  activeSessionFile?: string;
  isGuidePreview?: boolean;
  leftCollapsed?: boolean;
  rightCollapsed?: boolean;
  inspectorMaximized?: boolean;
  centerRightSwapped?: boolean;
  effectiveNarrow?: boolean;
}>();

const emit = defineEmits<{
  selectSession: [directory: string, file: string];
  selectProject: [directory: string];
  openFile: [path: string];
  runCommand: [command: HarnessCommandId];
}>();

const category = ref<SearchCategory>("conversations");
const query = ref("");
const onlyCurrentProject = ref(false);
const activeIndex = ref(0);
const inputRef = ref<HTMLInputElement>();
const listRef = ref<HTMLElement>();

const indexedDirectory = ref("");
const indexedFiles = ref<string[]>([]);
const loadingFiles = ref(false);
let fileIndexAbort: AbortController | undefined;
let lastPointerX = -1;
let lastPointerY = -1;

const activeCategoryMeta = computed(
  () => categoryOptions.find(item => item.id === category.value) ?? categoryOptions[2]!,
);

const projectNameByDir = computed(() => {
  const map = new Map<string, string>();
  for (const project of props.projects) {
    map.set(project.directory, project.name || projectBaseName(project.directory));
  }
  return map;
});

type PaletteResultItem = {
  key: string;
  icon: Component;
  iconTone?: "media" | "current";
  title: string;
  projectTag?: string;
  subtitle?: string;
  pinned?: boolean;
  meta?: string;
  metaBadge?: boolean;
  run: () => void;
};

const normalizedQuery = computed(() => query.value.trim().toLowerCase());

function matchesTokens(haystack: string, needle: string): boolean {
  if (!needle) return true;
  const lower = haystack.toLowerCase();
  const tokens = needle.split(/\s+/).filter(Boolean);
  return tokens.every(token => lower.includes(token));
}

const commandItems = computed<PaletteResultItem[]>(() => {
  const list: { id: HarnessCommandId; title: string; subtitle: string; keywords: string; icon: Component; shortcut?: string; hidden?: boolean }[] = [
    { id: "newChat", title: "新建对话", subtitle: "在当前工程开始新对话", keywords: "new chat session", icon: IconMessagePlus },
    { id: "pickDirectory", title: "打开项目文件夹…", subtitle: "添加或切换本地代码目录", keywords: "open folder project add", icon: IconFolderPlus },
    { id: "refreshSessions", title: "刷新工程与会话列表", subtitle: "重新读取所有工程的历史对话", keywords: "refresh reload sync", icon: IconRefresh },
    { id: "tabGit", title: "查看 Git 变更与 Diff", subtitle: "切换右侧检视栏至「变更」页", keywords: "git diff status review", icon: IconGitCompare },
    { id: "tabFiles", title: "浏览与编辑工程文件", subtitle: "切换右侧检视栏至「文件」页", keywords: "files code editor", icon: IconFileCode },
    { id: "tabMemory", title: "查看工程记忆", subtitle: "切换右侧检视栏至「记忆」页", keywords: "memory markdown", icon: IconBrain },
    { id: "tabRemote", title: "打开远程终端（VPS）", subtitle: "切换右侧检视栏至「远程」终端页", keywords: "remote vps ssh terminal", icon: IconServer, hidden: !remoteTerminalEnabled || props.isGuidePreview },
    { id: "tabRemoteFiles", title: "浏览远端文件（VPS）", subtitle: "切换右侧检视栏至「远端文件」页", keywords: "remote files sftp sync vps", icon: IconCloud, hidden: !remoteTerminalEnabled || props.isGuidePreview },
    {
      id: "toggleLeft",
      title: props.leftCollapsed ? "展开左侧工程栏" : "收起左侧工程栏",
      subtitle: "切换工程与会话侧栏显示",
      keywords: "sidebar left rail toggle",
      icon: props.leftCollapsed ? IconLayoutSidebarLeftExpand : IconLayoutSidebarLeftCollapse,
    },
    {
      id: "toggleRight",
      title: props.rightCollapsed ? "展开右侧检视栏" : "收起右侧检视栏",
      subtitle: "切换文件、变更与记忆检视栏",
      keywords: "sidebar right inspector toggle",
      icon: props.rightCollapsed ? IconLayoutSidebarRightExpand : IconLayoutSidebarRightCollapse,
    },
    {
      id: "toggleSwap",
      title: props.centerRightSwapped ? "恢复对话居中、检视栏居右" : "互换对话与检视栏位置",
      subtitle: "调整中栏对话与右栏检视顺序",
      keywords: "swap layout exchange",
      icon: IconArrowsExchange,
      hidden: Boolean(props.effectiveNarrow || props.inspectorMaximized),
    },
    {
      id: "toggleMaximize",
      title: props.inspectorMaximized ? "还原三栏视图" : "一键放大代码与变更检视区",
      subtitle: "专注审阅 Diff 与代码编辑",
      keywords: "maximize focus fullscreen",
      icon: props.inspectorMaximized ? IconArrowsMinimize : IconArrowsMaximize,
      shortcut: "⌘⇧M",
      hidden: Boolean(props.effectiveNarrow),
    },
    { id: "openSettings", title: "打开设置", subtitle: "模型、工具与偏好设置", keywords: "settings preferences config", icon: IconSettings },
  ];

  const q = normalizedQuery.value;
  return list
    .filter(item => !item.hidden && matchesTokens(`${item.title} ${item.subtitle} ${item.keywords}`, q))
    .map(item => ({
      key: `cmd:${item.id}`,
      icon: item.icon,
      title: item.title,
      subtitle: item.subtitle,
      meta: item.shortcut,
      metaBadge: Boolean(item.shortcut),
      run: () => emit("runCommand", item.id),
    }));
});

const conversationItems = computed<PaletteResultItem[]>(() => {
  const q = normalizedQuery.value;
  const rows: { dir: string; projectName: string; sess: HarnessAgentHistory; pinned: boolean; ts: number }[] = [];
  for (const project of props.projects) {
    if (onlyCurrentProject.value && project.directory !== props.currentDirectory) continue;
    const list = props.sessionsByDirectory[project.directory] ?? [];
    const pinnedSet = new Set(props.pinnedSessions?.[project.directory] ?? []);
    const projectName = project.name || projectBaseName(project.directory);
    for (const sess of list) {
      if (!matchesTokens(`${sess.name || "未命名对话"} ${projectName} ${project.directory}`, q)) continue;
      const parsedTs = Date.parse(sess.modified || "");
      rows.push({
        dir: project.directory,
        projectName,
        sess,
        pinned: pinnedSet.has(sess.file),
        ts: Number.isFinite(parsedTs) ? parsedTs : 0,
      });
    }
  }
  rows.sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    return b.ts - a.ts;
  });
  return rows.map(row => ({
    key: `conv:${row.dir}::${row.sess.file}`,
    icon: IconMessageCircle,
    iconTone: row.dir === props.currentDirectory && row.sess.file === props.activeSessionFile ? "current" : undefined,
    title: row.sess.name || "未命名对话",
    projectTag: row.projectName,
    pinned: row.pinned,
    meta: formatShortTime(row.sess.modified),
    run: () => emit("selectSession", row.dir, row.sess.file),
  }));
});

const projectItems = computed<PaletteResultItem[]>(() => {
  const q = normalizedQuery.value;
  return props.projects
    .filter(project => matchesTokens(`${project.name} ${project.directory}`, q))
    .map(project => {
      const count = props.sessionsByDirectory[project.directory]?.length ?? 0;
      const isCurrent = project.directory === props.currentDirectory;
      return {
        key: `proj:${project.directory}`,
        icon: IconFolder,
        iconTone: isCurrent ? "current" : undefined,
        title: project.name || projectBaseName(project.directory),
        subtitle: formatShortPath(project.directory),
        meta: isCurrent ? "当前" : (count > 0 ? `${count} 对话` : ""),
        metaBadge: isCurrent,
        run: () => emit("selectProject", project.directory),
      };
    });
});

const fileItems = computed<PaletteResultItem[]>(() => {
  const q = normalizedQuery.value;
  const matched = indexedFiles.value
    .filter(relPath => matchesTokens(relPath, q))
    .slice(0, 120)
    .map(relPath => {
      const parts = splitFilePath(relPath);
      const media = isMediaFile(relPath) || mediaKindForPath(relPath) !== null;
      return {
        key: `file:${relPath}`,
        icon: media ? IconPhoto : IconFileCode,
        iconTone: media ? "media" as const : undefined,
        title: parts.name,
        subtitle: parts.dir || (projectNameByDir.value.get(props.currentDirectory) ?? ""),
        run: () => emit("openFile", relPath),
      };
    });

  const cleanDirect = query.value.trim().replace(/\\/g, "/").replace(/^\/+/, "");
  if (!matched.length && cleanDirect && props.currentDirectory && !props.isGuidePreview) {
    return [{
      key: `file-direct:${cleanDirect}`,
      icon: IconFileCode,
      title: `打开路径：${cleanDirect}`,
      subtitle: projectNameByDir.value.get(props.currentDirectory) ?? "",
      run: () => emit("openFile", cleanDirect),
    }];
  }
  return matched;
});

const resultItems = computed<PaletteResultItem[]>(() => {
  if (category.value === "commands") return commandItems.value;
  if (category.value === "files") return fileItems.value;
  if (category.value === "projects") return projectItems.value;
  return conversationItems.value;
});

const emptyMessage = computed(() => {
  if (query.value.trim()) return `没有匹配的${activeCategoryMeta.value.label}`;
  if (category.value === "conversations") return "暂无历史会话";
  if (category.value === "files") return "当前工程无可索引文件";
  if (category.value === "projects") return "暂无已添加工程";
  return "暂无可用命令";
});

async function loadFileIndex(force = false) {
  const dir = props.currentDirectory;
  if (!dir) {
    indexedDirectory.value = "";
    indexedFiles.value = [];
    return;
  }
  if (props.isGuidePreview) {
    indexedDirectory.value = dir;
    indexedFiles.value = [...previewFiles];
    return;
  }
  if (!force && indexedDirectory.value === dir && indexedFiles.value.length) return;

  fileIndexAbort?.abort();
  const controller = new AbortController();
  fileIndexAbort = controller;
  loadingFiles.value = true;
  const files = useWorkspaceFiles(dir);
  const collected: string[] = [];
  const queue: { path: string; depth: number }[] = [{ path: "", depth: 0 }];
  try {
    while (queue.length && collected.length < maxScanFiles && !controller.signal.aborted) {
      const batch = queue.splice(0, 6);
      const settled = await Promise.allSettled(
        batch.map(async item => ({ item, res: await files.list(item.path, controller.signal) })),
      );
      if (controller.signal.aborted) return;
      for (const entry of settled) {
        if (entry.status !== "fulfilled") continue;
        const { item, res } = entry.value;
        for (const child of res.entries) {
          if (child.type === "directory") {
            if (item.depth + 1 < maxScanDepth && !ignoredScanDirs.has(child.name)) {
              queue.push({ path: child.path, depth: item.depth + 1 });
            }
          } else {
            collected.push(child.path);
            if (collected.length >= maxScanFiles) break;
          }
        }
      }
    }
    if (!controller.signal.aborted && dir === props.currentDirectory) {
      collected.sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" }));
      indexedDirectory.value = dir;
      indexedFiles.value = collected;
    }
  } finally {
    if (fileIndexAbort === controller) loadingFiles.value = false;
  }
}

function focusInput() {
  void nextTick(() => {
    inputRef.value?.focus({ preventScroll: true });
    inputRef.value?.select();
  });
}

function clearQuery() {
  query.value = "";
  focusInput();
}

function onSelectCategory(next: unknown) {
  if (next === "commands" || next === "files" || next === "conversations" || next === "projects") {
    category.value = next;
    activeIndex.value = 0;
    if (next === "files") void loadFileIndex();
    focusInput();
  }
}

function activateItem(item: PaletteResultItem) {
  open.value = false;
  item.run();
}

function onRowPointerMove(index: number, event: PointerEvent) {
  if (event.clientX === lastPointerX && event.clientY === lastPointerY) return;
  lastPointerX = event.clientX;
  lastPointerY = event.clientY;
  activeIndex.value = index;
}

function scrollActiveIntoView() {
  void nextTick(() => {
    const el = listRef.value?.querySelector<HTMLElement>(`[data-row-index="${activeIndex.value}"]`);
    el?.scrollIntoView({ block: "nearest" });
  });
}

function onPaletteKeydown(event: KeyboardEvent) {
  const total = resultItems.value.length;
  if (event.key === "ArrowDown") {
    if (!total) return;
    event.preventDefault();
    activeIndex.value = (activeIndex.value + 1) % total;
    scrollActiveIntoView();
    return;
  }
  if (event.key === "ArrowUp") {
    if (!total) return;
    event.preventDefault();
    activeIndex.value = (activeIndex.value - 1 + total) % total;
    scrollActiveIntoView();
    return;
  }
  if (event.key === "Enter" && !event.isComposing) {
    const target = event.target as HTMLElement | null;
    if (target && target !== inputRef.value && target.closest("button")) return;
    const item = resultItems.value[activeIndex.value];
    if (item) {
      event.preventDefault();
      activateItem(item);
    }
  }
}

watch(open, visible => {
  if (visible) {
    query.value = "";
    activeIndex.value = 0;
    lastPointerX = -1;
    lastPointerY = -1;
    if (category.value === "files") void loadFileIndex();
    focusInput();
  } else {
    fileIndexAbort?.abort();
  }
});

watch([query, category, onlyCurrentProject], () => {
  activeIndex.value = 0;
  if (listRef.value) listRef.value.scrollTop = 0;
});

watch(
  () => resultItems.value.length,
  len => {
    if (activeIndex.value >= len) activeIndex.value = Math.max(0, len - 1);
  },
);

watch(
  () => props.currentDirectory,
  () => {
    indexedDirectory.value = "";
    indexedFiles.value = [];
    if (open.value && category.value === "files") void loadFileIndex(true);
  },
);

onBeforeUnmount(() => {
  fileIndexAbort?.abort();
});
</script>

<style scoped lang="scss">
.searchPalette {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-height: min(76vh, 580px);
  color: var(--uiTextPrimary);
  -webkit-user-select: none;
  user-select: none;

  .paletteHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
    flex-shrink: 0;
    height: 52px;
    padding: 0 var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);

    .categoryTrigger {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex-shrink: 0;
      height: 30px;
      padding: 0 var(--uiSpace10) 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillStrong); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }

      .categoryChevron {
        color: var(--uiTextSecondary);
      }
    }

    .paletteInput {
      flex: 1;
      min-width: 0;
      height: 100%;
      padding: 0;
      border: 0;
      outline: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: var(--uiFontSans);
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);

      &::placeholder {
        color: var(--uiTextTertiary);
      }
    }

    .paletteHeaderActions {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex-shrink: 0;

      .headerActionBtn {
        display: grid;
        place-items: center;
        width: 28px;
        height: 28px;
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
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        &:disabled { opacity: 0.4; cursor: not-allowed; }
        &.active { background: var(--uiBrandTint); color: var(--uiBrandText); }
      }
    }
  }

  .paletteList {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-height: 200px;
    max-height: min(60vh, 470px);
    padding: var(--uiSpace8);
    overflow-y: auto;
    overscroll-behavior: contain;

    .paletteState {
      display: flex;
      flex: 1;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace8);
      min-height: 160px;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontBodySm);
    }

    .paletteRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace10);
      flex-shrink: 0;
      width: 100%;
      min-height: 36px;
      padding: var(--uiSpace6) var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: var(--uiFontSans);
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:focus-visible { outline: none; }

      &.isSelected {
        background: var(--uiFillDefault);
      }

      .rowIcon {
        flex-shrink: 0;
        color: var(--uiTextTertiary);

        &.media { color: var(--uiInfoIcon); }
        &.current { color: var(--uiBrand); }
      }

      .rowMain {
        display: flex;
        flex: 1;
        align-items: center;
        gap: var(--uiSpace8);
        min-width: 0;
        overflow: hidden;

        .rowTitle {
          flex-shrink: 1;
          min-width: 0;
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 500;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .rowProjectTag {
          display: inline-flex;
          align-items: center;
          gap: 4px;
          flex-shrink: 0;
          max-width: 150px;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: 1;

          > span {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .rowSubtitle {
          flex-shrink: 2;
          min-width: 0;
          overflow: hidden;
          color: var(--uiTextTertiary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          line-height: 1;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      .rowTrailingMeta {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;

        .rowPinIcon {
          color: var(--uiTextTertiary);
        }
      }

      .rowMeta {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: 1;
        white-space: nowrap;

        &.badge {
          padding: 3px var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-family: var(--uiFontMono);
          font-size: 11px;
        }
      }
    }
  }

  .paletteFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace10);
    flex-shrink: 0;
    height: 32px;
    padding: 0 var(--uiSpace12);
    border-top: 1px solid var(--uiBorderSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);

    .footerHints {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace12);

      > span {
        display: inline-flex;
        align-items: center;
        gap: 4px;
      }

      kbd {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        min-width: 18px;
        height: 18px;
        padding: 0 4px;
        border-radius: 4px;
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        font-size: 11px;
        line-height: 1;
      }
    }

    .footerCount {
      color: var(--uiTextTertiary);
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
  .spin { animation: harnessSearchSpin 0.9s linear infinite; }
}

@keyframes harnessSearchSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .searchPalette .spin { animation: none; }
}
</style>

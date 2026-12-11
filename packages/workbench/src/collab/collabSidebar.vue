<template>
  <aside class="collabSidebar" :class="{ standalone }" aria-label="协作空间导航">
    <header class="sidebarHeader">
      <button
        type="button"
        class="railIconBtn"
        aria-label="返回 Work 首页"
        title="返回 Work 首页"
        @click="emit('backHome')">
        <icon-arrow-left :size="16" aria-hidden="true" />
      </button>

      <dropdownMenu class="wsMenuHost" placement="bottom-start" menuLabel="切换协作空间" @command="onWorkspaceCommand">
        <button type="button" class="wsSwitchTrigger" :title="workspaceTooltip">
          <span class="wsStatusDot" :class="{ online: workspace.mode === 'online', offline: workspace.offlineReadOnly }" aria-hidden="true" />
          <span class="wsSwitchName">{{ workspace.name }}</span>
          <icon-chevron-down :size="14" class="wsChevron" aria-hidden="true" />
        </button>
        <template #dropdown>
          <dropdownItem
            v-for="ws in workspaces"
            :key="ws.workspaceId"
            :command="`switch:${ws.workspaceId}`"
            :selected="ws.workspaceId === workspace.workspaceId"
            :icon="ws.mode === 'online' ? IconCloud : IconDeviceDesktop">
            {{ ws.name }}
          </dropdownItem>
          <dropdownItem command="setup" divided :icon="IconPlus">
            新建 / 接入协作空间
          </dropdownItem>
        </template>
      </dropdownMenu>

      <button
        type="button"
        class="railIconBtn"
        aria-label="收起导航栏"
        title="收起导航栏"
        @click="emit('collapse')">
        <icon-layout-sidebar-left-collapse :size="16" aria-hidden="true" />
      </button>
    </header>

    <!-- 全局全文检索 -->
    <div class="searchBoxWrap">
      <icon-search :size="14" class="searchIcon" aria-hidden="true" />
      <input
        v-model="searchQuery"
        type="search"
        class="searchInput"
        placeholder="检索文档、手册或待办…"
        aria-label="全局全文检索"
        @input="onSearchInput" />
      <div v-if="searchQuery.trim() && searchResults.length" class="searchResultsPop" role="listbox">
        <button
          v-for="hit in searchResults"
          :key="`${hit.kind}-${hit.id}`"
          type="button"
          class="searchHitItem"
          @click="selectSearchHit(hit)">
          <span class="hitTitle">{{ hit.title }}</span>
          <span class="hitSnippet">{{ hit.kind === "todo" ? "TODO" : hit.docType === "runbook" ? "运维手册" : "文档" }} · {{ hit.snippet }}</span>
        </button>
      </div>
    </div>

    <!-- 四大核心分区导览（D53：2px 呼吸间距，纯底板高亮，严禁左侧竖条） -->
    <nav class="primaryNav" aria-label="业务模块切换">
      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'todos' }"
        @click="emit('selectSection', 'todos')">
        <icon-checklist :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">TODO 便签</span>
        <span v-if="todoCount > 0" class="navBadge">{{ todoCount }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'docs' }"
        @click="emit('selectSection', 'docs')">
        <icon-file-text :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">在线文档</span>
        <span v-if="normalDocs.length > 0" class="navBadge">{{ normalDocs.length }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'opsKb' }"
        @click="emit('selectSection', 'opsKb')">
        <icon-book-2 :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">运维知识库</span>
        <span v-if="pendingKbCount > 0" class="navBadge alert">{{ pendingKbCount }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'surveys' }"
        @click="emit('selectSection', 'surveys')">
        <icon-clipboard-list :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">用户调研</span>
      </button>
    </nav>

    <!-- Space 与多级文档目录树 -->
    <section class="treeSection" aria-label="空间文档目录树">
      <header class="treeHeader">
        <span class="treeTitle">文档目录</span>
        <div v-if="canWrite" class="treeHeaderActions">
          <button type="button" class="miniTreeBtn" title="新建空间分区" aria-label="新建空间分区" @click="emit('createSpace')">
            <icon-folder-plus :size="14" aria-hidden="true" />
          </button>
          <button type="button" class="miniTreeBtn" title="新建文档" aria-label="新建文档" @click="emit('createDoc', activeSpaceId)">
            <icon-file-plus :size="14" aria-hidden="true" />
          </button>
        </div>
      </header>

      <div class="treeScroll">
        <div v-for="sp in spaces" :key="sp.id" class="spaceBlock">
          <div class="spaceRow" @click="toggleSpace(sp.id)">
            <component
              :is="expandedSpaces.has(sp.id) ? IconChevronDown : IconChevronRight"
              :size="13"
              class="spaceChevron"
              aria-hidden="true" />
            <span class="spaceName">{{ sp.name }}</span>
            <span v-if="spaceDocCount(sp.id) > 0" class="spaceCount">{{ spaceDocCount(sp.id) }}</span>
            <button
              v-if="canWrite"
              type="button"
              class="spaceAddBtn"
              title="在此空间新建文档"
              aria-label="在此空间新建文档"
              @click.stop="emit('createDoc', sp.id)">
              <icon-plus :size="13" aria-hidden="true" />
            </button>
          </div>

          <ul v-if="expandedSpaces.has(sp.id) && flatTreeForSpace(sp.id).length" class="docTreeList">
            <li
              v-for="node in flatTreeForSpace(sp.id)"
              :key="node.doc.id"
              class="docTreeItem"
              :class="{ active: activeSection === 'docs' && activeDocId === node.doc.id }"
              :style="{ paddingLeft: `${node.depth * 14 + 22}px` }"
              @click="emit('selectDoc', node.doc.id)">
              <icon-file-text :size="14" class="docTreeIcon" aria-hidden="true" />
              <span class="docTreeTitle">{{ node.doc.title }}</span>
              <button
                v-if="canWrite"
                type="button"
                class="spaceAddBtn"
                title="新建子文档"
                aria-label="新建子文档"
                @click.stop="emit('createDoc', sp.id, node.doc.id)">
                <icon-plus :size="12" aria-hidden="true" />
              </button>
            </li>
          </ul>
        </div>
      </div>
    </section>

    <footer class="sidebarFooter">
      <button
        v-if="canWrite && notionImportEnabled"
        type="button"
        class="navRow"
        @click="emit('openNotionImport')">
        <icon-file-import :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">从 Notion 导入</span>
      </button>
      <button type="button" class="navRow settingsRow" @click="emit('openSettings')">
        <icon-settings :size="16" class="navIcon" aria-hidden="true" />
        <span class="navLabel">空间设置</span>
        <span class="wsRoleTag">{{ workspaceModeLabel }}</span>
      </button>
    </footer>
  </aside>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import {
  IconArrowLeft,
  IconBook2,
  IconChecklist,
  IconChevronDown,
  IconChevronRight,
  IconClipboardList,
  IconCloud,
  IconDeviceDesktop,
  IconFileImport,
  IconFilePlus,
  IconFileText,
  IconFolderPlus,
  IconLayoutSidebarLeftCollapse,
  IconPlus,
  IconSearch,
  IconSettings,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import {
  searchWorkspace,
  type SearchHit,
  type WorkspaceDocument,
  type WorkspaceSpace,
  type WorkspaceSummary,
} from "./api";

export type CollabSection = "todos" | "docs" | "opsKb" | "surveys";

const props = defineProps<{
  workspace: WorkspaceSummary;
  workspaces: WorkspaceSummary[];
  spaces: WorkspaceSpace[];
  docs: WorkspaceDocument[];
  activeSection: CollabSection;
  activeDocId?: string;
  todoCount: number;
  pendingKbCount: number;
  readOnly: boolean;
  standalone?: boolean;
  notionImportEnabled?: boolean;
}>();

const emit = defineEmits<{
  backHome: [];
  collapse: [];
  switchWorkspace: [workspaceId: string];
  openSetup: [];
  selectSection: [section: CollabSection];
  selectDoc: [docId: string];
  selectRunbook: [docId: string];
  selectTodo: [todoId: string];
  createSpace: [];
  createDoc: [spaceId: string, parentId?: string];
  openNotionImport: [];
  openSettings: [];
}>();

const { components: { dropdownMenu, dropdownItem } } = useHost();

const canWrite = computed(() => !props.readOnly && props.workspace.role !== "viewer");
const activeSpaceId = computed(() => props.spaces[0]?.id || "sp-general");
const normalDocs = computed(() => props.docs.filter(d => d.docType !== "runbook"));

const workspaceModeLabel = computed(() => {
  if (props.workspace.offlineReadOnly) return "离线只读";
  return props.workspace.mode === "online" ? "在线" : "本地";
});

const workspaceTooltip = computed(() => {
  const mode = props.workspace.mode === "online" ? "在线 Worker" : "本地目录";
  return `${props.workspace.name} · ${mode} · ${props.workspace.role}`;
});

const expandedSpaces = reactive(new Set<string>());
watch(
  () => props.spaces,
  list => {
    for (const sp of list) expandedSpaces.add(sp.id);
  },
  { immediate: true },
);

function toggleSpace(id: string) {
  if (expandedSpaces.has(id)) expandedSpaces.delete(id);
  else expandedSpaces.add(id);
}

function spaceDocCount(spaceId: string): number {
  return normalDocs.value.filter(d => d.spaceId === spaceId).length;
}

function flatTreeForSpace(spaceId: string): { doc: WorkspaceDocument; depth: number }[] {
  const spaceDocs = normalDocs.value.filter(d => d.spaceId === spaceId);
  const byParent = new Map<string, WorkspaceDocument[]>();
  const docIds = new Set(spaceDocs.map(d => d.id));
  for (const d of spaceDocs) {
    const parentKey = d.parentId && docIds.has(d.parentId) ? d.parentId : "__root__";
    const bucket = byParent.get(parentKey) ?? [];
    bucket.push(d);
    byParent.set(parentKey, bucket);
  }
  const out: { doc: WorkspaceDocument; depth: number }[] = [];
  const walk = (parentKey: string, depth: number) => {
    for (const doc of byParent.get(parentKey) ?? []) {
      out.push({ doc, depth });
      if (depth < 4) walk(doc.id, depth + 1);
    }
  };
  walk("__root__", 0);
  return out;
}

const searchQuery = ref("");
const searchResults = ref<SearchHit[]>([]);
let searchTimer: ReturnType<typeof setTimeout> | undefined;

function onSearchInput() {
  clearTimeout(searchTimer);
  const q = searchQuery.value.trim();
  if (!q) {
    searchResults.value = [];
    return;
  }
  searchTimer = setTimeout(async () => {
    try {
      const res = await searchWorkspace({ workspaceId: props.workspace.workspaceId, q, limit: 12 });
      searchResults.value = res.hits;
    } catch {
      searchResults.value = [];
    }
  }, 220);
}

function selectSearchHit(hit: SearchHit) {
  searchQuery.value = "";
  searchResults.value = [];
  if (hit.kind === "todo") {
    emit("selectTodo", hit.id);
  } else if (hit.docType === "runbook") {
    emit("selectRunbook", hit.id);
  } else {
    emit("selectDoc", hit.id);
  }
}

function onWorkspaceCommand(command: unknown) {
  if (typeof command !== "string") return;
  if (command === "setup") emit("openSetup");
  else if (command.startsWith("switch:")) emit("switchWorkspace", command.slice("switch:".length));
}
</script>

<style scoped lang="scss">
.collabSidebar {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  padding: var(--uiSpace12);
  background: transparent;
  color: var(--uiTextPrimary);

  // 仅独立 Work App 模式在左下角存在悬浮 userMenu，为底部留出避让空隙。
  &.standalone {
    padding-bottom: calc(var(--uiSpace64) + var(--uiSpace12));
  }
}

.sidebarHeader {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 36px;
  flex-shrink: 0;
}

.railIconBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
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
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:active {
    transform: scale(0.95);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.wsMenuHost {
  flex: 1 1 auto;
  min-width: 0;
}

.wsSwitchTrigger {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillSubtle);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.wsStatusDot {
  flex-shrink: 0;
  width: 7px;
  height: 7px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &.online {
    background: var(--uiSuccessIcon);
  }

  &.offline {
    background: var(--uiWarningIcon);
  }
}

.wsSwitchName {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  font-size: var(--uiFontTitleSm);
  font-weight: 600;
  line-height: var(--uiLineTitleSm);
  letter-spacing: -0.006em;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wsChevron {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.searchBoxWrap {
  position: relative;
  flex-shrink: 0;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace10);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .searchInput {
    box-sizing: border-box;
    width: 100%;
    height: 32px;
    padding: 0 var(--uiSpace10) 0 30px;
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    caret-color: var(--uiBrand);
    font: inherit;
    font-size: var(--uiFontLabel);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:hover:not(:focus) {
      background: var(--uiFillStrong);
    }

    &:focus {
      outline: none;
      background: var(--uiBgElevated);
      box-shadow: none;
    }
  }
}

.searchResultsPop {
  position: absolute;
  top: calc(100% + var(--uiSpace6));
  right: 0;
  left: 0;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 280px;
  overflow-y: auto;
  padding: var(--uiSpace6);
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(24px) saturate(160%);
  backdrop-filter: blur(24px) saturate(160%);

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}

.searchHitItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding: var(--uiSpace6) var(--uiMenuItemPaddingX, 9px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }

  .hitTitle {
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
  }

  .hitSnippet {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.primaryNav {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  flex-shrink: 0;
}

.navRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  height: 34px;
  padding: 0 var(--uiMenuItemPaddingX, 9px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 400;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  .navIcon {
    flex-shrink: 0;
  }

  &:hover:not(.active) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  .navLabel {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.navBadge {
  min-width: 18px;
  height: 18px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 18px;
  text-align: center;

  &.alert {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }
}

.treeSection {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-height: 0;
  padding-top: var(--uiSpace4);
}

.treeHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--uiMenuItemPaddingX, 9px);
  flex-shrink: 0;
}

.treeTitle {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  letter-spacing: 0.01em;
}

.treeHeaderActions {
  display: flex;
  gap: var(--uiSpace2);
}

.miniTreeBtn,
.spaceAddBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;
  transition:
    opacity var(--uiDurationFast) var(--uiEaseStandard),
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.treeScroll {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.spaceBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.spaceRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 30px;
  padding: 0 var(--uiSpace6) 0 var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  .spaceChevron {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .spaceName {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .spaceCount {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }

  .spaceAddBtn {
    opacity: 0;
  }

  &:hover {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);

    .spaceAddBtn {
      opacity: 1;
    }
  }

  &:focus-within .spaceAddBtn {
    opacity: 1;
  }

  @media (hover: none), (any-pointer: coarse) {
    .spaceAddBtn {
      opacity: 1;
    }
  }
}

.docTreeList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.docTreeItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 30px;
  padding-right: var(--uiSpace6);
  border-radius: var(--uiRadiusMd);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  .spaceAddBtn {
    opacity: 0;
  }

  &:hover:not(.active) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &:hover .spaceAddBtn,
  &:focus-within .spaceAddBtn {
    opacity: 1;
  }

  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }

  .docTreeIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  &.active .docTreeIcon {
    color: var(--uiTextPrimary);
  }

  .docTreeTitle {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (hover: none), (any-pointer: coarse) {
    .spaceAddBtn {
      opacity: 1;
    }
  }
}

.sidebarFooter {
  flex-shrink: 0;
  padding-top: var(--uiSpace4);
}

.wsRoleTag {
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: 18px;
}
</style>

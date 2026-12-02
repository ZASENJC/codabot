<template>
  <aside class="collabSidebar" aria-label="协作空间导航">
    <div class="sidebarTopRow">
      <button
        type="button"
        class="backHomeBtn"
        aria-label="返回 Work 首页"
        title="返回 Work 首页"
        @click="emit('backHome')">
        <icon-arrow-left :size="16" aria-hidden="true" />
      </button>

      <dropdownMenu placement="bottom-start" menuLabel="切换协作空间" @command="onWorkspaceCommand">
        <button type="button" class="wsSwitchTrigger">
          <div class="wsSwitchInfo">
            <span class="wsSwitchName">{{ workspace.name }}</span>
            <span class="wsSwitchMeta">
              {{ workspace.mode === "online" ? "在线" : "本地" }} · {{ workspace.role }}
              <template v-if="workspace.offlineReadOnly"> · 离线只读</template>
            </span>
          </div>
          <icon-chevron-down :size="14" aria-hidden="true" />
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
    </div>

    <!-- 全局全文检索 -->
    <div class="searchBoxWrap">
      <icon-search :size="14" class="searchIcon" aria-hidden="true" />
      <input
        v-model="searchQuery"
        type="search"
        class="searchInput"
        placeholder="全文检索文档 / Runbook / TODO"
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

    <!-- 四大核心分区导览（D47/D53：相邻项 2px 间距，纯底板高亮，无左侧竖条） -->
    <nav class="primaryNav" aria-label="业务模块切换">
      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'todos' }"
        @click="emit('selectSection', 'todos')">
        <icon-checklist :size="16" aria-hidden="true" />
        <span class="navLabel">TODO 便签</span>
        <span v-if="todoCount > 0" class="navBadge">{{ todoCount }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'docs' }"
        @click="emit('selectSection', 'docs')">
        <icon-file-text :size="16" aria-hidden="true" />
        <span class="navLabel">在线文档</span>
        <span class="navBadge">{{ normalDocs.length }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'opsKb' }"
        @click="emit('selectSection', 'opsKb')">
        <icon-book-2 :size="16" aria-hidden="true" />
        <span class="navLabel">运维知识库</span>
        <span v-if="pendingKbCount > 0" class="navBadge alert">{{ pendingKbCount }}</span>
      </button>

      <button
        type="button"
        class="navRow"
        :class="{ active: activeSection === 'surveys' }"
        @click="emit('selectSection', 'surveys')">
        <icon-clipboard-list :size="16" aria-hidden="true" />
        <span class="navLabel">用户调研</span>
      </button>
    </nav>

    <!-- Space 与多级文档目录树 -->
    <section class="treeSection" aria-label="空间文档目录树">
      <header class="treeHeader">
        <span>文档目录</span>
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
            <component :is="expandedSpaces.has(sp.id) ? IconChevronDown : IconChevronRight" :size="13" aria-hidden="true" />
            <span class="spaceName">{{ sp.name }}</span>
            <button
              v-if="canWrite"
              type="button"
              class="spaceAddBtn"
              title="在此空间新建文档"
              @click.stop="emit('createDoc', sp.id)">
              <icon-plus :size="12" aria-hidden="true" />
            </button>
          </div>

          <ul v-if="expandedSpaces.has(sp.id)" class="docTreeList">
            <li
              v-for="node in flatTreeForSpace(sp.id)"
              :key="node.doc.id"
              class="docTreeItem"
              :class="{ active: activeSection === 'docs' && activeDocId === node.doc.id }"
              :style="{ paddingLeft: `${node.depth * 14 + 12}px` }"
              @click="emit('selectDoc', node.doc.id)">
              <icon-file-text :size="14" class="docTreeIcon" aria-hidden="true" />
              <span class="docTreeTitle">{{ node.doc.title }}</span>
              <button
                v-if="canWrite"
                type="button"
                class="spaceAddBtn"
                title="新建子文档"
                @click.stop="emit('createDoc', sp.id, node.doc.id)">
                <icon-plus :size="11" aria-hidden="true" />
              </button>
            </li>
          </ul>
        </div>
      </div>
    </section>

    <footer class="sidebarFooter">
      <button type="button" class="navRow" @click="emit('openSettings')">
        <icon-settings :size="16" aria-hidden="true" />
        <span class="navLabel">空间设置</span>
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
  IconFilePlus,
  IconFileText,
  IconFolderPlus,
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
}>();

const emit = defineEmits<{
  backHome: [];
  switchWorkspace: [workspaceId: string];
  openSetup: [];
  selectSection: [section: CollabSection];
  selectDoc: [docId: string];
  selectRunbook: [docId: string];
  selectTodo: [todoId: string];
  createSpace: [];
  createDoc: [spaceId: string, parentId?: string];
  openSettings: [];
}>();

const { components: { dropdownMenu, dropdownItem } } = useHost();

const canWrite = computed(() => !props.readOnly && props.workspace.role !== "viewer");
const activeSpaceId = computed(() => props.spaces[0]?.id || "sp-general");
const normalDocs = computed(() => props.docs.filter(d => d.docType !== "runbook"));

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
  width: 268px;
  height: 100%;
  padding: calc(var(--uiSpace12) + var(--windowInsetTop)) var(--uiSpace10, 10px) 114px;
  border-right: 1px solid var(--uiBorderDefault);
  background: var(--uiBgSurface);
  flex-shrink: 0;
}

.sidebarTopRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
}

.backHomeBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 32px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }
}

.wsSwitchTrigger {
  display: flex;
  flex: 1 1 auto;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace6);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace10, 10px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); }
}

.wsSwitchInfo {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.wsSwitchName {
  overflow: hidden;
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wsSwitchMeta {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.searchBoxWrap {
  position: relative;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace10, 10px);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .searchInput {
    box-sizing: border-box;
    width: 100%;
    height: 32px;
    padding: 0 var(--uiSpace10, 10px) 0 30px;
    border: 0;
    border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontLabel);

    &:focus {
      outline: none;
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
    }
  }
}

.searchResultsPop {
  position: absolute;
  top: calc(100% + 4px);
  right: 0;
  left: 0;
  z-index: var(--uiZPopover, 2050);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 280px;
  overflow-y: auto;
  padding: var(--uiSpace6);
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu, var(--uiBgElevated));
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowMenu);
}

.searchHitItem {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: var(--uiSpace6) var(--uiMenuItemPaddingX, 9px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); }

  .hitTitle { font-size: var(--uiFontBodySm); font-weight: 500; }
  .hitSnippet { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
}

.primaryNav {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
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
  text-align: left;
  cursor: pointer;

  &:hover:not(.active) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }

  .navLabel { flex: 1 1 auto; }
}

.navBadge {
  min-width: 18px;
  height: 18px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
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
}

.treeHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--uiMenuItemPaddingX, 9px);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.treeHeaderActions {
  display: flex;
  gap: var(--uiSpace4);
}

.miniTreeBtn,
.spaceAddBtn {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }
}

.treeScroll {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.spaceBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin-bottom: var(--uiSpace6);
}

.spaceRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 28px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); }
  .spaceName { flex: 1 1 auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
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

  &:hover:not(.active) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
  &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); font-weight: 600; }

  .docTreeIcon { flex-shrink: 0; }
  .docTreeTitle { flex: 1 1 auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
}

.sidebarFooter {
  padding-top: var(--uiSpace6);
  border-top: 1px solid var(--uiBorderSubtle);
}
</style>

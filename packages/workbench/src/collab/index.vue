<template>
  <main class="collabRoot" :style="{ '--agentWidth': `${agentVisible ? agentWidth : 0}px` }">
    <div v-if="!activeWorkspace && !loading" class="collabOnboarding">
      <div class="collabBackdrop" aria-hidden="true">
        <bg class="collabTide" />
      </div>
      <section class="onboardingCard">
        <div class="onboardBadge" aria-hidden="true">
          <icon-users-group :size="36" stroke="1.35" />
        </div>
        <h1>Workspace 团队协作空间</h1>
        <p>目前本机尚未登记任何协作空间。你可以先新建离线本地目录，或连接 / 一键部署自建 Cloudflare Worker 协作空间。</p>
        <div class="onboardActions">
          <actionButton variant="secondary" size="medium" @click="router.push('/work')">
            <icon-arrow-left :size="15" aria-hidden="true" />
            <span>返回 Work 首页</span>
          </actionButton>
          <actionButton variant="primary" size="medium" @click="setupVisible = true">
            <icon-plus :size="15" aria-hidden="true" />
            <span>新建或接入协作空间</span>
          </actionButton>
        </div>
      </section>
    </div>

    <div v-else-if="activeWorkspace" class="collabLayout">
      <div v-if="mobileNavOpen" class="mobileScrim" @click="mobileNavOpen = false" />

      <collabSidebar
        class="sidebarHost"
        :class="{ open: mobileNavOpen }"
        :workspace="activeWorkspace"
        :workspaces="workspaces"
        :spaces="spaces"
        :docs="docs"
        :activeSection="activeSection"
        :activeDocId="activeDocId"
        :todoCount="openTodoCount"
        :pendingKbCount="activeWorkspace.pendingKbCount"
        :readOnly="offlineReadOnly"
        @backHome="leaveToWorkHome"
        @switchWorkspace="switchToWorkspace"
        @openSetup="setupVisible = true"
        @selectSection="switchSection"
        @selectDoc="openDoc"
        @selectRunbook="openRunbook"
        @selectTodo="openTodo"
        @createSpace="openCreateSpaceModal"
        @createDoc="openCreateDocModal"
        @openSettings="settingsVisible = true" />

      <section class="collabMain">
        <header class="mainUtilityBar">
          <button
            type="button"
            class="mobileMenuBtn"
            aria-label="展开导航栏"
            @click="mobileNavOpen = !mobileNavOpen">
            <icon-menu-2 :size="18" aria-hidden="true" />
          </button>

          <div v-if="offlineReadOnly" class="offlineBanner" role="status">
            <icon-wifi-off :size="16" aria-hidden="true" />
            <span>当前网络不可达，正在浏览本地只读离线缓存（所有写入操作已禁用）</span>
          </div>
          <span v-else class="utilitySpacer" />

          <button
            v-if="hostCapabilities.agent"
            type="button"
            class="agentToggleBtn"
            :class="{ active: agentVisible }"
            aria-label="打开 Work 浮窗 Agent"
            @click="agentVisible = !agentVisible">
            <icon-sparkles :size="16" aria-hidden="true" />
            <span>Work Agent</span>
          </button>
        </header>

        <div class="moduleViewport">
          <todoBoardView
            v-if="activeSection === 'todos'"
            :workspaceId="activeWorkspace.workspaceId"
            :spaces="spaces"
            :docs="docs"
            :readOnly="offlineReadOnly || activeWorkspace.role === 'viewer'"
            :focusTodoId="focusTodoId"
            @openDoc="openDoc"
            @todosUpdated="onTodosUpdated" />

          <docEditorView
            v-else-if="activeSection === 'docs'"
            ref="docEditorRef"
            :workspaceId="activeWorkspace.workspaceId"
            :workspaceMode="activeWorkspace.mode"
            :workerOrigin="activeWorkspace.workerOrigin"
            :r2Enabled="activeWorkspace.r2Enabled"
            :role="activeWorkspace.role"
            :readOnly="offlineReadOnly"
            :docId="activeDocId"
            :spaces="spaces"
            :todos="todos"
            @updated="onDocUpdated"
            @created="onDocCreated"
            @deleted="onDocDeleted"
            @openTodo="openTodo"
            @createFirstDoc="openCreateDocModal(spaces[0]?.id || 'sp-general')"
            @dirtyChange="docDirty = $event" />

          <opsKbView
            v-else-if="activeSection === 'opsKb'"
            :workspaceId="activeWorkspace.workspaceId"
            :spaces="spaces"
            :role="activeWorkspace.role"
            :readOnly="offlineReadOnly"
            :focusDocId="focusRunbookId"
            @proposalsUpdated="activeWorkspace.pendingKbCount = $event"
            @docsUpdated="refreshDocs" />

          <surveyView
            v-else
            :workspaceId="activeWorkspace.workspaceId"
            :workspaceMode="activeWorkspace.mode"
            :workerOrigin="activeWorkspace.workerOrigin"
            :r2Enabled="activeWorkspace.r2Enabled"
            :role="activeWorkspace.role"
            :readOnly="offlineReadOnly"
            :spaces="spaces"
            @openDoc="openDoc" />
        </div>
      </section>
    </div>

    <userMenu />

    <floatingAgent
      v-if="hostCapabilities.agent"
      v-model="agentVisible"
      @resize="agentWidth = $event" />

    <collabSetupDialog
      v-model="setupVisible"
      @connected="onWorkspaceConnected"
      @openFloatingAgent="agentVisible = true" />

    <workspaceSettingsModal
      v-if="activeWorkspace"
      v-model="settingsVisible"
      :workspace="activeWorkspace"
      :readOnly="offlineReadOnly"
      @workspaceUpdated="onWorkspaceUpdated"
      @removed="onWorkspaceRemoved"
      @imported="reloadCurrentWorkspace" />

    <!-- 新建空间分区弹窗 -->
    <collabModal v-model="createSpaceVisible" title="新建空间分区" width="420px">
      <form class="simpleForm" @submit.prevent="submitCreateSpace">
        <div class="fieldGroup">
          <label class="fieldLabel">分区名称</label>
          <input v-model="newSpaceForm.name" type="text" class="textInput" placeholder="例如：架构设计与 RFC" required />
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel">分区类型</label>
          <select v-model="newSpaceForm.kind" class="textInput">
            <option value="general">综合协作 (general)</option>
            <option value="docs">文档资料 (docs)</option>
            <option value="opsKb">运维知识库 (opsKb)</option>
            <option value="research">用户调研 (research)</option>
          </select>
        </div>
        <div class="modalFooterRow">
          <button type="button" class="secBtn" @click="createSpaceVisible = false">取消</button>
          <button type="submit" class="inkBtn" :disabled="!newSpaceForm.name.trim()">创建分区</button>
        </div>
      </form>
    </collabModal>

    <!-- 新建文档弹窗 -->
    <collabModal v-model="createDocVisible" title="新建协作文档" width="440px">
      <form class="simpleForm" @submit.prevent="submitCreateDoc">
        <div class="fieldGroup">
          <label class="fieldLabel">文档标题</label>
          <input v-model="newDocForm.title" type="text" class="textInput" placeholder="例如：版本发布检查单" required />
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel">所属空间分区</label>
          <select v-model="newDocForm.spaceId" class="textInput">
            <option v-for="sp in spaces" :key="sp.id" :value="sp.id">{{ sp.name }}</option>
          </select>
        </div>
        <div class="modalFooterRow">
          <button type="button" class="secBtn" @click="createDocVisible = false">取消</button>
          <button type="submit" class="inkBtn" :disabled="!newDocForm.title.trim()">创建并打开</button>
        </div>
      </form>
    </collabModal>
  </main>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { IconArrowLeft, IconMenu2, IconPlus, IconSparkles, IconUsersGroup, IconWifiOff } from "@tabler/icons-vue";
import { useHost } from "../host";
import collabSetupDialog from "../home/collabSetupDialog.vue";
import floatingAgent from "../workspace/components/floatingAgent.vue";
import collabModal from "./collabModal.vue";
import collabSidebar, { type CollabSection } from "./collabSidebar.vue";
import docEditorView from "./docEditorView.vue";
import opsKbView from "./opsKbView.vue";
import surveyView from "./surveyView.vue";
import todoBoardView from "./todoBoardView.vue";
import workspaceSettingsModal from "./workspaceSettingsModal.vue";
import {
  createDoc,
  formatWorkspaceError,
  getWorkspaceOverview,
  listDocs,
  listTodos,
  listWorkspaces,
  upsertSpace,
  type WorkspaceDocument,
  type WorkspaceSpace,
  type WorkspaceSpaceKind,
  type WorkspaceSummary,
  type WorkspaceTodo,
} from "./api";

const {
  hostCapabilities,
  pendingWorkspaceId,
  registerCollabLeaveGuard,
  confirmDialog,
  toast,
  components: { actionButton, bg, userMenu },
} = useHost();

const route = useRoute();
const router = useRouter();

const workspaces = ref<WorkspaceSummary[]>([]);
const activeWorkspace = ref<WorkspaceSummary | null>(null);
const spaces = ref<WorkspaceSpace[]>([]);
const docs = ref<WorkspaceDocument[]>([]);
const todos = ref<WorkspaceTodo[]>([]);
const offlineReadOnly = ref(false);
const loading = ref(true);

const activeSection = ref<CollabSection>("todos");
const activeDocId = ref<string | undefined>();
const focusRunbookId = ref<string | undefined>();
const focusTodoId = ref<string | undefined>();

const docEditorRef = ref<InstanceType<typeof docEditorView>>();
const docDirty = ref(false);

const mobileNavOpen = ref(false);
const setupVisible = ref(false);
const settingsVisible = ref(false);
const agentVisible = ref(false);
const agentWidth = ref(0);

const createSpaceVisible = ref(false);
const newSpaceForm = reactive<{ name: string; kind: WorkspaceSpaceKind }>({ name: "", kind: "docs" });

const createDocVisible = ref(false);
const newDocForm = reactive<{ title: string; spaceId: string; parentId?: string }>({ title: "", spaceId: "" });

const routeWorkspaceId = computed(() => {
  const raw = route.params.id;
  const val = Array.isArray(raw) ? raw[0] : raw;
  return typeof val === "string" && val.trim() ? val.trim() : undefined;
});

const openTodoCount = computed(() => todos.value.filter(t => t.status === "todo" || t.status === "doing").length);

async function confirmDiscardIfDirty(): Promise<boolean> {
  const dirty = docEditorRef.value?.hasUnsavedChanges() ?? docDirty.value;
  if (!dirty) return true;
  return confirmDialog.confirm(
    "当前在线文档有未保存的改动，确定放弃修改并离开当前页面吗？",
    "未保存的文档更改",
    { confirmButtonText: "放弃修改并继续", cancelButtonText: "留在当前文档", type: "warning" },
  ).then(() => true, () => false);
}

watch(
  () => pendingWorkspaceId.value,
  targetId => {
    const id = targetId?.trim();
    if (!id) return;
    pendingWorkspaceId.value = undefined;
    if (routeWorkspaceId.value !== id) {
      void router.replace({ path: `/workspace/${encodeURIComponent(id)}`, query: route.query });
    }
  },
  { immediate: true },
);

async function loadWorkspacesAndOverview() {
  loading.value = true;
  try {
    const listRes = await listWorkspaces();
    workspaces.value = listRes.workspaces;

    if (!listRes.workspaces.length) {
      activeWorkspace.value = null;
      spaces.value = [];
      docs.value = [];
      todos.value = [];
      return;
    }

    const targetId = routeWorkspaceId.value;
    if (!targetId) {
      await router.replace(`/workspace/${encodeURIComponent(listRes.workspaces[0]!.workspaceId)}`);
      return;
    }

    const overview = await getWorkspaceOverview({ workspaceId: targetId });
    activeWorkspace.value = overview.workspace;
    spaces.value = overview.spaces;
    offlineReadOnly.value = overview.offlineReadOnly || Boolean(overview.workspace.offlineReadOnly);

    const [docsRes, todosRes] = await Promise.all([
      listDocs({ workspaceId: targetId }).catch(() => ({ docs: [] })),
      listTodos({ workspaceId: targetId }).catch(() => ({ todos: [] })),
    ]);
    docs.value = docsRes.docs;
    todos.value = todosRes.todos;

    const firstNormalDoc = docsRes.docs.find(d => d.docType !== "runbook");
    if (!activeDocId.value || !docsRes.docs.some(d => d.id === activeDocId.value)) {
      activeDocId.value = firstNormalDoc?.id;
    }
    applyRouteQueryDeepLink(docsRes.docs);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载协作空间失败"));
  } finally {
    loading.value = false;
  }
}

function applyRouteQueryDeepLink(currentDocs: WorkspaceDocument[]) {
  const secRaw = Array.isArray(route.query.section) ? route.query.section[0] : route.query.section;
  const docRaw = Array.isArray(route.query.docId) ? route.query.docId[0] : route.query.docId;
  if (typeof secRaw === "string" && ["todos", "docs", "opsKb", "surveys"].includes(secRaw)) {
    activeSection.value = secRaw as CollabSection;
  }
  if (typeof docRaw === "string" && docRaw.trim()) {
    const id = docRaw.trim();
    const targetDoc = currentDocs.find(d => d.id === id);
    if (targetDoc?.docType === "runbook") {
      activeSection.value = "opsKb";
      focusRunbookId.value = id;
    } else {
      activeSection.value = "docs";
      activeDocId.value = id;
    }
  }
}

watch(() => [route.query.section, route.query.docId] as const, () => {
  if (!loading.value) applyRouteQueryDeepLink(docs.value);
});

watch(routeWorkspaceId, () => {
  activeDocId.value = undefined;
  focusTodoId.value = undefined;
  focusRunbookId.value = undefined;
  void loadWorkspacesAndOverview();
}, { immediate: true });

onMounted(() => {
  registerCollabLeaveGuard(confirmDiscardIfDirty);
});

onBeforeUnmount(() => {
  registerCollabLeaveGuard(null);
});

onBeforeRouteLeave(async () => confirmDiscardIfDirty());

async function leaveToWorkHome() {
  if (!await confirmDiscardIfDirty()) return;
  await router.push("/work");
}

async function switchToWorkspace(workspaceId: string) {
  if (workspaceId === activeWorkspace.value?.workspaceId) return;
  if (!await confirmDiscardIfDirty()) return;
  mobileNavOpen.value = false;
  await router.push(`/workspace/${encodeURIComponent(workspaceId)}`);
}

async function switchSection(section: CollabSection) {
  if (activeSection.value === "docs" && section !== "docs") {
    if (!await confirmDiscardIfDirty()) return;
  }
  activeSection.value = section;
  mobileNavOpen.value = false;
}

async function openDoc(docId: string) {
  if (activeSection.value === "docs" && activeDocId.value !== docId) {
    if (!await confirmDiscardIfDirty()) return;
  }
  const target = docs.value.find(d => d.id === docId);
  if (target?.docType === "runbook") {
    focusRunbookId.value = docId;
    activeSection.value = "opsKb";
  } else {
    activeDocId.value = docId;
    activeSection.value = "docs";
  }
  mobileNavOpen.value = false;
}

async function openRunbook(docId: string) {
  if (activeSection.value === "docs") {
    if (!await confirmDiscardIfDirty()) return;
  }
  focusRunbookId.value = docId;
  activeSection.value = "opsKb";
  mobileNavOpen.value = false;
}

async function openTodo(todoId: string) {
  if (activeSection.value === "docs") {
    if (!await confirmDiscardIfDirty()) return;
  }
  focusTodoId.value = todoId;
  activeSection.value = "todos";
  mobileNavOpen.value = false;
}

async function refreshDocs() {
  if (!activeWorkspace.value) return;
  try {
    const res = await listDocs({ workspaceId: activeWorkspace.value.workspaceId });
    docs.value = res.docs;
  } catch {
    // 忽略静默刷新失败。
  }
}

function onDocUpdated(updated: WorkspaceDocument) {
  const idx = docs.value.findIndex(d => d.id === updated.id);
  if (idx >= 0) docs.value.splice(idx, 1, updated);
  else docs.value.unshift(updated);
}

function onDocCreated(created: WorkspaceDocument) {
  docs.value.unshift(created);
  activeDocId.value = created.id;
  activeSection.value = "docs";
}

function onDocDeleted(docId: string) {
  docs.value = docs.value.filter(d => d.id !== docId);
  if (activeDocId.value === docId) {
    activeDocId.value = docs.value.find(d => d.docType !== "runbook")?.id;
  }
}

function onTodosUpdated(list: WorkspaceTodo[]) {
  todos.value = list;
}

function openCreateSpaceModal() {
  newSpaceForm.name = "";
  newSpaceForm.kind = "docs";
  createSpaceVisible.value = true;
}

async function submitCreateSpace() {
  if (!activeWorkspace.value || !newSpaceForm.name.trim()) return;
  try {
    const { space } = await upsertSpace({
      workspaceId: activeWorkspace.value.workspaceId,
      name: newSpaceForm.name.trim(),
      kind: newSpaceForm.kind,
    });
    spaces.value.push(space);
    createSpaceVisible.value = false;
    toast.success(`已新建分区「${space.name}」`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "新建分区失败"));
  }
}

function openCreateDocModal(spaceId: string, parentId?: string) {
  newDocForm.title = "";
  newDocForm.spaceId = spaceId || spaces.value[0]?.id || "sp-general";
  newDocForm.parentId = parentId;
  createDocVisible.value = true;
}

async function submitCreateDoc() {
  if (!activeWorkspace.value || !newDocForm.title.trim()) return;
  try {
    const { doc } = await createDoc({
      workspaceId: activeWorkspace.value.workspaceId,
      spaceId: newDocForm.spaceId || spaces.value[0]?.id || "sp-general",
      ...(newDocForm.parentId ? { parentId: newDocForm.parentId } : {}),
      docType: "doc",
      title: newDocForm.title.trim(),
      contentMd: `# ${newDocForm.title.trim()}\n\n`,
    });
    createDocVisible.value = false;
    onDocCreated(doc);
    toast.success(`已新建文档「${doc.title}」`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "新建文档失败"));
  }
}

function onWorkspaceConnected(workspaceId: string) {
  void router.push(`/workspace/${encodeURIComponent(workspaceId)}`);
}

function onWorkspaceUpdated(updated: WorkspaceSummary) {
  activeWorkspace.value = updated;
  const idx = workspaces.value.findIndex(w => w.workspaceId === updated.workspaceId);
  if (idx >= 0) workspaces.value.splice(idx, 1, updated);
}

function onWorkspaceRemoved(removedId: string) {
  workspaces.value = workspaces.value.filter(w => w.workspaceId !== removedId);
  if (workspaces.value.length) {
    void router.replace(`/workspace/${encodeURIComponent(workspaces.value[0]!.workspaceId)}`);
  } else {
    activeWorkspace.value = null;
  }
}

function reloadCurrentWorkspace() {
  void loadWorkspacesAndOverview();
}
</script>

<style scoped lang="scss">
.collabRoot {
  position: relative;
  width: 100%;
  height: var(--appHeight);
  padding-right: var(--agentWidth, 0px);
  box-sizing: border-box;
  overflow: hidden;
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);
}

.collabOnboarding {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  padding: var(--uiSpace24);
  box-sizing: border-box;

  .collabBackdrop {
    position: absolute;
    inset: 0;
    z-index: 0;
    pointer-events: none;
  }

  .onboardingCard {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
    width: min(500px, 100%);
    padding: var(--uiSpace32) var(--uiSpace24);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
    text-align: center;

    h1 {
      margin: 0;
      font-size: var(--uiFontHeading);
      font-weight: 600;
    }

    p {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .onboardBadge {
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiBrand);
  }

  .onboardActions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace8);
  }
}

.collabLayout {
  display: flex;
  width: 100%;
  height: 100%;
}

.collabMain {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  min-height: 0;
  padding: calc(var(--uiSpace12) + var(--windowInsetTop)) var(--uiSpace20) var(--uiSpace16);
  box-sizing: border-box;
}

.mainUtilityBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace10, 10px);
}

.mobileMenuBtn {
  display: none;
  place-items: center;
  width: 32px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  cursor: pointer;
}

.offlineBanner {
  display: flex;
  flex: 1 1 auto;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.utilitySpacer {
  flex: 1 1 auto;
}

.agentToggleBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;

  &.active {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }
}

.moduleViewport {
  flex: 1 1 auto;
  min-height: 0;
}

.mobileScrim {
  display: none;
}

.simpleForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.textInput {
  box-sizing: border-box;
  width: 100%;
  height: 34px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
}

.modalFooterRow {
  display: flex;
  justify-content: flex-end;
  gap: var(--uiSpace8);
}

.inkBtn,
.secBtn {
  display: inline-flex;
  align-items: center;
  height: 32px;
  padding: 0 var(--uiSpace14, 14px);
  border: 0;
  border-radius: var(--uiRadiusFull);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  cursor: pointer;

  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.inkBtn { background: var(--uiInkFill, var(--uiTextPrimary)); color: var(--uiTextOnInk, var(--uiBgCanvas)); }
.secBtn { background: var(--uiFillDefault); color: var(--uiTextPrimary); }

@media (max-width: 900px) {
  .mobileMenuBtn {
    display: grid;
  }

  .mobileScrim {
    position: fixed;
    inset: 0;
    z-index: 998;
    display: block;
    background: var(--uiScrim);
  }

  .sidebarHost {
    position: fixed;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 999;
    transform: translateX(-100%);
    transition: transform var(--uiDurationBase) var(--uiEaseOutExpo);

    &.open {
      transform: translateX(0);
    }
  }
}
</style>

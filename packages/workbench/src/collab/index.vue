<template>
  <main
    class="collabRoot"
    :class="{ standalone: isStandaloneWorkApp, narrow: effectiveNarrow, isResizing }"
    :style="{ '--agentWidth': `${agentVisible ? agentWidth : 0}px` }">
    <div v-if="!activeWorkspace && !loading" class="collabOnboarding">
      <section class="onboardingCard">
        <div class="onboardBadge" aria-hidden="true">
          <icon-users-group :size="36" stroke="1.25" />
        </div>
        <h1>Workspace 团队协作空间</h1>
        <p>目前本机尚未登记任何协作空间。你可以先新建离线本地目录，或连接 / 一键部署自建 Cloudflare Worker 协作空间。</p>
        <div class="onboardActions">
          <actionButton variant="secondary" size="medium" @click="router.push('/work')">
            <icon-arrow-left :size="15" aria-hidden="true" />
            <span>返回 Work 首页</span>
          </actionButton>
          <actionButton variant="ink" size="medium" @click="setupVisible = true">
            <icon-plus :size="15" aria-hidden="true" />
            <span>新建或接入协作空间</span>
          </actionButton>
        </div>
      </section>
    </div>

    <div v-else-if="activeWorkspace" class="collabLayout">
      <!-- 桌面悬浮圆角左栏 + 隐形列宽拖拽手柄（对齐 Science V2 家族规范） -->
      <template v-if="!effectiveNarrow">
        <div
          v-show="!sidebarCollapsed"
          ref="sidebarDockRef"
          class="sidebarDockWrap"
          :style="{ width: `${sidebarWidth}px` }">
          <collabSidebar
            :workspace="activeWorkspace"
            :workspaces="workspaces"
            :spaces="spaces"
            :docs="docs"
            :activeSection="activeSection"
            :activeDocId="activeDocId"
            :todoCount="openTodoCount"
            :pendingKbCount="activeWorkspace.pendingKbCount"
            :readOnly="offlineReadOnly"
            :standalone="isStandaloneWorkApp"
            :notionImportEnabled="notionImportEnabled"
            @backHome="leaveToWorkHome"
            @collapse="sidebarCollapsed = true"
            @switchWorkspace="switchToWorkspace"
            @openSetup="setupVisible = true"
            @selectSection="switchSection"
            @selectDoc="openDoc"
            @selectRunbook="openRunbook"
            @selectTodo="openTodo"
            @createSpace="openCreateSpaceModal"
            @createDoc="openCreateDocModal"
            @openNotionImport="notionImportVisible = true"
            @openSettings="settingsVisible = true" />
        </div>
        <div
          v-show="!sidebarCollapsed"
          class="columnResizer"
          :class="{ active: isResizing }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整左侧导航栏宽度（双击恢复默认）"
          :aria-valuemin="minSidebarWidth"
          :aria-valuemax="maxSidebarWidth"
          :aria-valuenow="sidebarWidth"
          tabindex="0"
          title="拖拽调整侧栏宽度，双击恢复默认"
          @pointerdown="onResizerPointerDown"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetSidebarWidth"
          @keydown="onResizerKeydown" />
      </template>

      <!-- 窄屏侧滑抽屉 -->
      <div
        v-else-if="mobileNavOpen"
        class="drawerBackdrop"
        role="presentation"
        @click.self="mobileNavOpen = false">
        <div class="drawerSheet" role="dialog" aria-label="协作空间导航抽屉">
          <collabSidebar
            :workspace="activeWorkspace"
            :workspaces="workspaces"
            :spaces="spaces"
            :docs="docs"
            :activeSection="activeSection"
            :activeDocId="activeDocId"
            :todoCount="openTodoCount"
            :pendingKbCount="activeWorkspace.pendingKbCount"
            :readOnly="offlineReadOnly"
            :standalone="false"
            :notionImportEnabled="notionImportEnabled"
            @backHome="leaveToWorkHome"
            @collapse="mobileNavOpen = false"
            @switchWorkspace="switchToWorkspace"
            @openSetup="setupVisible = true"
            @selectSection="switchSection"
            @selectDoc="openDoc"
            @selectRunbook="openRunbook"
            @selectTodo="openTodo"
            @createSpace="openCreateSpaceModal"
            @createDoc="openCreateDocModal"
            @openNotionImport="mobileNavOpen = false; notionImportVisible = true"
            @openSettings="settingsVisible = true" />
        </div>
      </div>

      <section class="collabMain">
        <div v-if="offlineReadOnly" class="offlineBanner" role="status">
          <icon-wifi-off :size="15" aria-hidden="true" />
          <span>当前网络不可达，正在浏览本地只读离线缓存（写入操作已禁用）</span>
        </div>

        <div class="moduleViewport">
          <todoBoardView
            v-if="activeSection === 'todos'"
            :workspaceId="activeWorkspace.workspaceId"
            :spaces="spaces"
            :docs="docs"
            :readOnly="offlineReadOnly || activeWorkspace.role === 'viewer'"
            :focusTodoId="focusTodoId"
            :previewTodos="isGuidePreview && activeWorkspace.workspaceId.startsWith('guidePreview-') ? todos : undefined"
            @openDoc="openDoc"
            @todosUpdated="onTodosUpdated">
            <template v-if="showExpandSidebarBtn" #headerLeading>
              <button
                type="button"
                class="railExpandBtn"
                aria-label="展开导航栏"
                title="展开导航栏"
                @click="expandSidebar">
                <icon-layout-sidebar-left-expand :size="17" aria-hidden="true" />
              </button>
            </template>
            <template v-if="hostCapabilities.agent" #headerTrailing>
              <button
                type="button"
                class="agentToggleBtn"
                :class="{ active: agentVisible }"
                :aria-pressed="agentVisible"
                aria-label="打开或收起 Work 浮窗 Agent"
                @click="agentVisible = !agentVisible">
                <icon-sparkles :size="15" aria-hidden="true" />
                <span>Agent</span>
              </button>
            </template>
          </todoBoardView>

          <docEditorView
            v-else-if="activeSection === 'docs'"
            :key="JSON.stringify([activeWorkspace.workspaceId, activeDocId])"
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
            @openDoc="openDoc"
            @createFirstDoc="openCreateDocModal(spaces[0]?.id || 'sp-general')">
            <template v-if="showExpandSidebarBtn" #headerLeading>
              <button
                type="button"
                class="railExpandBtn"
                aria-label="展开导航栏"
                title="展开导航栏"
                @click="expandSidebar">
                <icon-layout-sidebar-left-expand :size="17" aria-hidden="true" />
              </button>
            </template>
            <template v-if="hostCapabilities.agent" #headerTrailing>
              <button
                type="button"
                class="agentToggleBtn"
                :class="{ active: agentVisible }"
                :aria-pressed="agentVisible"
                aria-label="打开或收起 Work 浮窗 Agent"
                @click="agentVisible = !agentVisible">
                <icon-sparkles :size="15" aria-hidden="true" />
                <span>Agent</span>
              </button>
            </template>
          </docEditorView>

          <opsKbView
            v-else-if="activeSection === 'opsKb'"
            :workspaceId="activeWorkspace.workspaceId"
            :spaces="spaces"
            :role="activeWorkspace.role"
            :readOnly="offlineReadOnly"
            :focusDocId="focusRunbookId"
            @proposalsUpdated="activeWorkspace.pendingKbCount = $event"
            @docsUpdated="refreshDocs">
            <template v-if="showExpandSidebarBtn" #headerLeading>
              <button
                type="button"
                class="railExpandBtn"
                aria-label="展开导航栏"
                title="展开导航栏"
                @click="expandSidebar">
                <icon-layout-sidebar-left-expand :size="17" aria-hidden="true" />
              </button>
            </template>
            <template v-if="hostCapabilities.agent" #headerTrailing>
              <button
                type="button"
                class="agentToggleBtn"
                :class="{ active: agentVisible }"
                :aria-pressed="agentVisible"
                aria-label="打开或收起 Work 浮窗 Agent"
                @click="agentVisible = !agentVisible">
                <icon-sparkles :size="15" aria-hidden="true" />
                <span>Agent</span>
              </button>
            </template>
          </opsKbView>

          <surveyView
            v-else
            :workspaceId="activeWorkspace.workspaceId"
            :workspaceMode="activeWorkspace.mode"
            :workerOrigin="activeWorkspace.workerOrigin"
            :r2Enabled="activeWorkspace.r2Enabled"
            :role="activeWorkspace.role"
            :readOnly="offlineReadOnly"
            :spaces="spaces"
            @openDoc="openDoc">
            <template v-if="showExpandSidebarBtn" #headerLeading>
              <button
                type="button"
                class="railExpandBtn"
                aria-label="展开导航栏"
                title="展开导航栏"
                @click="expandSidebar">
                <icon-layout-sidebar-left-expand :size="17" aria-hidden="true" />
              </button>
            </template>
            <template v-if="hostCapabilities.agent" #headerTrailing>
              <button
                type="button"
                class="agentToggleBtn"
                :class="{ active: agentVisible }"
                :aria-pressed="agentVisible"
                aria-label="打开或收起 Work 浮窗 Agent"
                @click="agentVisible = !agentVisible">
                <icon-sparkles :size="15" aria-hidden="true" />
                <span>Agent</span>
              </button>
            </template>
          </surveyView>
        </div>
      </section>
    </div>

    <userMenu />

    <floatingAgent
      v-if="hostCapabilities.agent && !isGuidePreview"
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
      :notionImportEnabled="notionImportEnabled"
      @workspaceUpdated="onWorkspaceUpdated"
      @removed="onWorkspaceRemoved"
      @imported="reloadCurrentWorkspace"
      @openNotionImport="notionImportVisible = true" />

    <notionImportModal
      v-if="activeWorkspace && notionImportEnabled"
      v-model="notionImportVisible"
      :workspace="activeWorkspace"
      :spaces="spaces"
      :readOnly="offlineReadOnly || activeWorkspace.role === 'viewer'"
      @imported="onNotionImported"
      @openDoc="openDoc" />

    <!-- 新建空间分区弹窗 -->
    <collabModal v-model="createSpaceVisible" title="新建空间分区" width="420px">
      <form class="simpleForm" @submit.prevent="submitCreateSpace">
        <div class="fieldGroup">
          <label class="fieldLabel" for="newSpaceNameInput">分区名称</label>
          <input
            id="newSpaceNameInput"
            v-model="newSpaceForm.name"
            type="text"
            class="textInput"
            placeholder="例如：架构设计与 RFC"
            required />
        </div>
        <div class="fieldGroup">
          <span class="fieldLabel">分区类型</span>
          <div class="kindGrid" role="radiogroup" aria-label="选择分区类型">
            <button
              v-for="item in spaceKindOptions"
              :key="item.value"
              type="button"
              role="radio"
              class="kindOption"
              :class="{ active: newSpaceForm.kind === item.value }"
              :aria-checked="newSpaceForm.kind === item.value"
              @click="newSpaceForm.kind = item.value">
              <span class="kindTitle">{{ item.label }}</span>
              <span class="kindCode">{{ item.value }}</span>
            </button>
          </div>
        </div>
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" @click="createSpaceVisible = false">取消</actionButton>
          <actionButton nativeType="submit" variant="ink" size="medium" :disabled="!newSpaceForm.name.trim()">创建分区</actionButton>
        </div>
      </form>
    </collabModal>

    <!-- 新建文档弹窗 -->
    <collabModal v-model="createDocVisible" title="新建协作文档" width="440px">
      <form class="simpleForm" @submit.prevent="submitCreateDoc">
        <div class="fieldGroup">
          <label class="fieldLabel" for="newDocTitleInput">文档标题</label>
          <input
            id="newDocTitleInput"
            v-model="newDocForm.title"
            type="text"
            class="textInput"
            placeholder="例如：版本发布检查单"
            required />
        </div>
        <div class="fieldGroup">
          <span class="fieldLabel">所属空间分区</span>
          <dropdownMenu placement="bottom-start" menuLabel="选择所属空间分区" @command="onSelectNewDocSpace">
            <button type="button" class="selectTrigger">
              <span>{{ spaceNameById(newDocForm.spaceId) }}</span>
              <icon-chevron-down :size="14" aria-hidden="true" />
            </button>
            <template #dropdown>
              <dropdownItem
                v-for="sp in spaces"
                :key="sp.id"
                :command="sp.id"
                :selected="newDocForm.spaceId === sp.id">
                {{ sp.name }}
              </dropdownItem>
            </template>
          </dropdownMenu>
        </div>
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" @click="createDocVisible = false">取消</actionButton>
          <actionButton nativeType="submit" variant="ink" size="medium" :disabled="!newDocForm.title.trim()">创建并打开</actionButton>
        </div>
      </form>
    </collabModal>
  </main>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { onBeforeRouteLeave, onBeforeRouteUpdate, useRoute, useRouter } from "vue-router";
import {
  IconArrowLeft,
  IconChevronDown,
  IconLayoutSidebarLeftExpand,
  IconPlus,
  IconSparkles,
  IconUsersGroup,
  IconWifiOff,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import collabSetupDialog from "../home/collabSetupDialog.vue";
import floatingAgent from "../workspace/components/floatingAgent.vue";
import collabModal from "./collabModal.vue";
import collabSidebar, { type CollabSection } from "./collabSidebar.vue";
import docEditorView from "./docEditorView.vue";
import notionImportModal from "./notionImportModal.vue";
import opsKbView from "./opsKbView.vue";
import surveyView from "./surveyView.vue";
import todoBoardView from "./todoBoardView.vue";
import workspaceSettingsModal from "./workspaceSettingsModal.vue";
import {
  createDoc,
  formatWorkspaceError,
  getNotionImportPluginEnabled,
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
  appMode,
  useMenuCommand,
  hostCapabilities,
  isStandaloneWorkApp,
  narrowScreen,
  pane,
  pendingWorkspaceId,
  registerCollabLeaveGuard,
  staysInBackground,
  toast,
  components: { actionButton, dropdownItem, dropdownMenu, userMenu },
} = useHost();

const route = useRoute();
const router = useRouter();
const isGuidePreview = computed(() => route.query.guidePreview === "1");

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

const sidebarCollapsed = ref(false);
const mobileNavOpen = ref(false);
const mediaNarrow = ref(false);
const setupVisible = ref(false);
const settingsVisible = ref(false);
const notionImportVisible = ref(false);
const notionImportEnabled = ref(false);
const agentVisible = ref(false);
const agentWidth = ref(0);

// 左侧悬浮导航栏可拖拽宽度（rAF 直写 DOM，与 Science 工作区保持一致手感）。
const sidebarWidthKey = "coda.work.collabSidebarWidth";
const defaultSidebarWidth = 248;
const minSidebarWidth = 208;
const maxSidebarWidth = 360;
const sidebarDockRef = ref<HTMLElement>();
const isResizing = ref(false);

function clampSidebarWidth(value: number) {
  return Math.min(maxSidebarWidth, Math.max(minSidebarWidth, Math.round(value)));
}

function loadSavedSidebarWidth(): number {
  if (typeof localStorage === "undefined") return defaultSidebarWidth;
  try {
    const raw = Number(localStorage.getItem(sidebarWidthKey));
    return Number.isFinite(raw) && raw > 0 ? clampSidebarWidth(raw) : defaultSidebarWidth;
  } catch {
    return defaultSidebarWidth;
  }
}

function saveSidebarWidth(width: number) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(sidebarWidthKey, String(Math.round(width)));
  } catch { /* 忽略配额异常 */ }
}

const sidebarWidth = ref(loadSavedSidebarWidth());
let activeDrag: { pointerId: number; target: HTMLElement; startX: number; startWidth: number; currentWidth: number } | null = null;
let dragRafId: number | null = null;

function flushResizeFrame() {
  dragRafId = null;
  if (!activeDrag) return;
  if (sidebarDockRef.value) sidebarDockRef.value.style.width = `${activeDrag.currentWidth}px`;
  activeDrag.target.setAttribute("aria-valuenow", String(activeDrag.currentWidth));
}

function onResizerPointerDown(event: PointerEvent) {
  if (activeDrag || (event.pointerType === "mouse" && event.button !== 0)) return;
  event.preventDefault();
  const target = event.currentTarget as HTMLElement;
  try { target.setPointerCapture(event.pointerId); } catch { /* 忽略模拟事件 */ }
  activeDrag = {
    pointerId: event.pointerId,
    target,
    startX: event.clientX,
    startWidth: sidebarWidth.value,
    currentWidth: sidebarWidth.value,
  };
  isResizing.value = true;
}

function onResizerPointerMove(event: PointerEvent) {
  if (!activeDrag || event.pointerId !== activeDrag.pointerId) return;
  const next = clampSidebarWidth(activeDrag.startWidth + (event.clientX - activeDrag.startX));
  if (next === activeDrag.currentWidth) return;
  activeDrag.currentWidth = next;
  if (dragRafId === null) dragRafId = requestAnimationFrame(flushResizeFrame);
}

function finishResize(event?: PointerEvent) {
  if (!activeDrag) return;
  if (event && event.pointerId !== activeDrag.pointerId) return;
  if (dragRafId !== null) {
    cancelAnimationFrame(dragRafId);
    dragRafId = null;
  }
  const done = activeDrag;
  activeDrag = null;
  try {
    if (done.target.hasPointerCapture(done.pointerId)) done.target.releasePointerCapture(done.pointerId);
  } catch { /* 忽略已释放指针 */ }
  sidebarWidth.value = done.currentWidth;
  if (sidebarDockRef.value) sidebarDockRef.value.style.width = `${done.currentWidth}px`;
  isResizing.value = false;
  saveSidebarWidth(done.currentWidth);
}

function resetSidebarWidth() {
  sidebarWidth.value = defaultSidebarWidth;
  saveSidebarWidth(defaultSidebarWidth);
}

function onResizerKeydown(event: KeyboardEvent) {
  const step = event.shiftKey ? 40 : 16;
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    const delta = event.key === "ArrowRight" ? step : -step;
    sidebarWidth.value = clampSidebarWidth(sidebarWidth.value + delta);
    saveSidebarWidth(sidebarWidth.value);
  } else if (event.key === "Home" || event.key === "0") {
    event.preventDefault();
    resetSidebarWidth();
  }
}

// 分屏时按所在分区宽度判断（视口媒体查询只反映整个窗口）；单屏时分区就是视口，与媒体查询一致。
const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || (pane ? pane.size().width <= 960 : mediaNarrow.value));
const showExpandSidebarBtn = computed(() => effectiveNarrow.value || sidebarCollapsed.value);

function expandSidebar() {
  if (effectiveNarrow.value) mobileNavOpen.value = true;
  else sidebarCollapsed.value = false;
}

const spaceKindOptions: { value: WorkspaceSpaceKind; label: string }[] = [
  { value: "general", label: "综合协作" },
  { value: "docs", label: "文档资料" },
  { value: "opsKb", label: "运维知识库" },
  { value: "research", label: "用户调研" },
];

const createSpaceVisible = ref(false);
const newSpaceForm = reactive<{ name: string; kind: WorkspaceSpaceKind }>({ name: "", kind: "docs" });

const createDocVisible = ref(false);
const newDocForm = reactive<{ title: string; spaceId: string; parentId?: string }>({ title: "", spaceId: "" });

function spaceNameById(id: string): string {
  return spaces.value.find(sp => sp.id === id)?.name || spaces.value[0]?.name || "综合空间";
}

function onSelectNewDocSpace(command: unknown) {
  if (typeof command === "string") newDocForm.spaceId = command;
}

let unmounted = false;
let loadSeq = 0;
let shownWorkspaceId: string | undefined;

function isOnCollabRoute() {
  return route.path === "/workspace" || route.path.startsWith("/workspace/");
}

const routeWorkspaceId = computed(() => {
  if (!isOnCollabRoute()) return undefined;
  const raw = route.params.id;
  const val = Array.isArray(raw) ? raw[0] : raw;
  return typeof val === "string" && val.trim() ? val.trim() : undefined;
});

const openTodoCount = computed(() => todos.value.filter(t => t.status === "todo" || t.status === "doing").length);

async function confirmDiscardIfDirty(): Promise<boolean> {
  const editor = docEditorRef.value;
  if (!editor) return true;
  return await editor.confirmDiscardIfDirty() && !unmounted && editor === docEditorRef.value;
}

// 页面留在后台时 Coda 发来的请求等回到协作空间再处理；明确要求打开的正是当前空间时重放地址里的深链。
watch(
  [() => pendingWorkspaceId.value, isOnCollabRoute],
  ([targetId, onCollab]) => {
    if (unmounted || !onCollab) return;
    const id = targetId?.trim();
    if (!id) return;
    pendingWorkspaceId.value = undefined;
    if (routeWorkspaceId.value !== id) {
      void router.replace({ path: `/workspace/${encodeURIComponent(id)}`, query: route.query });
    } else if (!loading.value) {
      void applyRouteQueryDeepLink(docs.value);
    }
  },
  { immediate: true },
);

async function loadWorkspacesAndOverview() {
  if (unmounted || !isOnCollabRoute()) return;
  const seq = ++loadSeq;
  shownWorkspaceId = undefined;
  loading.value = true;
  try {
    const listRes = await listWorkspaces();
    if (unmounted || !isOnCollabRoute() || seq !== loadSeq) return;
    workspaces.value = listRes.workspaces;

    if (!listRes.workspaces.length) {
      if (isGuidePreview.value) {
        const now = Date.now();
        const previewWs: WorkspaceSummary = {
          workspaceId: "guidePreview-collab",
          name: "产品设计协作空间",
          mode: "online",
          workerOrigin: "https://work.example.workers.dev",
          role: "owner",
          r2Enabled: true,
          offlineCacheReady: true,
          pendingKbCount: 2,
          docCount: 3,
          todoOpenCount: 4,
          surveyCount: 1,
          updatedAt: now - 15 * 60_000,
        };
        workspaces.value = [previewWs];
        activeWorkspace.value = previewWs;
        spaces.value = [
          { id: "sp-general", name: "综合协作", kind: "general", sortOrder: 0, createdAt: now },
          { id: "sp-docs", name: "产品设计与规范", kind: "docs", sortOrder: 1, createdAt: now },
          { id: "sp-ops", name: "运维知识库", kind: "opsKb", sortOrder: 2, createdAt: now },
        ];
        docs.value = [
          {
            id: "doc-1",
            spaceId: "sp-docs",
            parentId: null,
            docType: "doc",
            title: "v2.0 视觉系统与组件走查清单",
            contentMd: "",
            revision: 14,
            updatedBy: "Coda",
            updatedAt: now - 20 * 60_000,
          },
          {
            id: "doc-2",
            spaceId: "sp-general",
            parentId: null,
            docType: "doc",
            title: "Cloudflare Worker 协作部署架构",
            contentMd: "",
            revision: 7,
            updatedBy: "Coda",
            updatedAt: now - 3 * 3600_000,
          },
          {
            id: "doc-3",
            spaceId: "sp-ops",
            parentId: null,
            docType: "runbook",
            title: "Worker D1 索引重建操作手册",
            contentMd: "",
            revision: 3,
            updatedBy: "Coda",
            updatedAt: now - 8 * 3600_000,
          },
        ];
        todos.value = [
          {
            id: "todo-1",
            spaceId: "sp-docs",
            title: "对齐毛玻璃弹窗与侧栏圆角规范",
            bodyMd: "统一 `--uiMaterialGlass` 模糊参数与光学内边框。",
            status: "todo",
            priority: "high",
            tags: ["视觉", "v2.0"],
            linkedDocId: "doc-1",
            revision: 2,
            sortOrder: 0,
            updatedAt: now - 15 * 60_000,
          },
          {
            id: "todo-2",
            spaceId: "sp-general",
            title: "补充协作空间调研表单导出示例",
            bodyMd: "",
            status: "todo",
            priority: "medium",
            tags: ["调研"],
            revision: 1,
            sortOrder: 1,
            updatedAt: now - 50 * 60_000,
          },
          {
            id: "todo-3",
            spaceId: "sp-general",
            title: "部署团队协作 Cloudflare Worker",
            bodyMd: "启用 R2 附件存储与版本锁校验。",
            status: "doing",
            priority: "urgent",
            tags: ["Cloudflare", "Worker"],
            linkedDocId: "doc-2",
            revision: 4,
            sortOrder: 0,
            updatedAt: now - 10 * 60_000,
          },
          {
            id: "todo-4",
            spaceId: "sp-ops",
            title: "审校知识库运维提案 #12",
            bodyMd: "",
            status: "doing",
            priority: "high",
            tags: ["知识库"],
            linkedDocId: "doc-3",
            revision: 2,
            sortOrder: 1,
            updatedAt: now - 2 * 3600_000,
          },
          {
            id: "todo-5",
            spaceId: "sp-docs",
            title: "完成文档版本锁冲突单测",
            bodyMd: "",
            status: "done",
            priority: "medium",
            tags: ["单测"],
            revision: 3,
            sortOrder: 0,
            updatedAt: now - 4 * 3600_000,
          },
          {
            id: "todo-6",
            spaceId: "sp-general",
            title: "离线本地 SQLite 缓存迁移验证",
            bodyMd: "",
            status: "done",
            priority: "low",
            tags: ["离线"],
            revision: 2,
            sortOrder: 1,
            updatedAt: now - 12 * 3600_000,
          },
        ];
        activeSection.value = "todos";
        offlineReadOnly.value = false;
        loading.value = false;
        return;
      }
      if (docEditorRef.value?.hasUnsavedChanges()) return;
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
    if (unmounted || !isOnCollabRoute() || seq !== loadSeq) return;
    activeWorkspace.value = overview.workspace;
    spaces.value = overview.spaces;
    offlineReadOnly.value = overview.offlineReadOnly || Boolean(overview.workspace.offlineReadOnly);

    const [docsRes, todosRes] = await Promise.all([
      listDocs({ workspaceId: targetId }).catch(() => ({ docs: [] })),
      listTodos({ workspaceId: targetId }).catch(() => ({ todos: [] })),
    ]);
    if (unmounted || !isOnCollabRoute() || seq !== loadSeq) return;
    docs.value = docsRes.docs;
    todos.value = todosRes.todos;

    const firstNormalDoc = docsRes.docs.find(d => d.docType !== "runbook");
    if (!activeDocId.value || (!docsRes.docs.some(d => d.id === activeDocId.value) && !docEditorRef.value?.hasUnsavedChanges())) {
      activeDocId.value = firstNormalDoc?.id;
    }
    shownWorkspaceId = targetId;
    await applyRouteQueryDeepLink(docsRes.docs);
  } catch (err) {
    if (unmounted || !isOnCollabRoute() || seq !== loadSeq) return;
    toast.error(formatWorkspaceError(err, "加载协作空间失败"));
  } finally {
    if (seq === loadSeq) loading.value = false;
  }
}

async function applyRouteQueryDeepLink(currentDocs: WorkspaceDocument[]) {
  const secRaw = Array.isArray(route.query.section) ? route.query.section[0] : route.query.section;
  const docRaw = Array.isArray(route.query.docId) ? route.query.docId[0] : route.query.docId;
  const key = route.fullPath;
  if (loading.value && docEditorRef.value?.hasUnsavedChanges()) return;
  if (typeof docRaw === "string" && docRaw.trim()) {
    const id = docRaw.trim();
    if (id !== activeDocId.value && (!await confirmDiscardIfDirty() || route.fullPath !== key)) return;
    const targetDoc = currentDocs.find(d => d.id === id);
    if (targetDoc?.docType === "runbook") {
      activeSection.value = "opsKb";
      focusRunbookId.value = id;
    } else {
      activeSection.value = "docs";
      activeDocId.value = id;
    }
  } else if (typeof secRaw === "string" && ["todos", "docs", "opsKb", "surveys"].includes(secRaw)) {
    if (secRaw !== activeSection.value && (!await confirmDiscardIfDirty() || route.fullPath !== key)) return;
    activeSection.value = secRaw as CollabSection;
  }
}

// 切到其他一级入口时页面留在后台，useRoute() 指向别处，相关监听一律跳过；切回原地址时深链与空间都没变，原样继续，不重放深链；
// 空间已完整加载（shownWorkspaceId）时也不重新加载，离开时被打断的加载在切回后重来。
const deepLinkKey = () => JSON.stringify([route.query.section, route.query.docId]);
let shownDeepLink = isOnCollabRoute() ? deepLinkKey() : "";

watch(() => [route.query.section, route.query.docId] as const, () => {
  if (unmounted || !isOnCollabRoute() || deepLinkKey() === shownDeepLink) return;
  shownDeepLink = deepLinkKey();
  if (loading.value || routeWorkspaceId.value !== activeWorkspace.value?.workspaceId) return;
  void applyRouteQueryDeepLink(docs.value);
});

watch(routeWorkspaceId, id => {
  if (unmounted || !isOnCollabRoute() || (id && id === shownWorkspaceId)) return;
  if (id && id === activeWorkspace.value?.workspaceId) {
    void loadWorkspacesAndOverview();
    return;
  }
  activeWorkspace.value = null;
  docs.value = [];
  todos.value = [];
  createDocVisible.value = false;
  activeDocId.value = undefined;
  focusTodoId.value = undefined;
  focusRunbookId.value = undefined;
  void loadWorkspacesAndOverview();
}, { immediate: true });

let narrowQuery: MediaQueryList | undefined;
function syncNarrowMedia() {
  if (narrowQuery) mediaNarrow.value = narrowQuery.matches;
}
function onWindowKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && mobileNavOpen.value) mobileNavOpen.value = false;
}

useMenuCommand("toggleSidebar", () => {
  if (appMode.value !== "work" || !isOnCollabRoute()) return;
  if (effectiveNarrow.value) mobileNavOpen.value = !mobileNavOpen.value;
  else sidebarCollapsed.value = !sidebarCollapsed.value;
});

useMenuCommand("new", () => {
  if (appMode.value !== "work" || !isOnCollabRoute()) return;
  if (!activeWorkspace.value || offlineReadOnly.value || activeWorkspace.value.role === "viewer") return;
  openCreateDocModal(spaces.value[0]?.id || "sp-general");
});

async function refreshNotionImportPlugin() {
  const enabled = await getNotionImportPluginEnabled();
  if (unmounted) return;
  notionImportEnabled.value = enabled;
  if (!enabled) {
    notionImportVisible.value = false;
  }
}

function onPluginInstalledEvent(event: Event) {
  const detail = (event as CustomEvent<{ type?: string; name?: string }>).detail;
  if (!detail?.type || detail.type === "tool") {
    void refreshNotionImportPlugin();
  }
}

onMounted(() => {
  registerCollabLeaveGuard(confirmDiscardIfDirty);
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    narrowQuery = window.matchMedia("(max-width: 960px)");
    syncNarrowMedia();
    narrowQuery.addEventListener("change", syncNarrowMedia);
  }
  window.addEventListener("keydown", onWindowKeydown);
  window.addEventListener("coda:plugin-installed", onPluginInstalledEvent);
  void refreshNotionImportPlugin();
});

onBeforeUnmount(() => {
  unmounted = true;
  registerCollabLeaveGuard(null);
  finishResize();
  narrowQuery?.removeEventListener("change", syncNarrowMedia);
  window.removeEventListener("keydown", onWindowKeydown);
  window.removeEventListener("coda:plugin-installed", onPluginInstalledEvent);
});

onBeforeRouteLeave(async to => staysInBackground(to) || confirmDiscardIfDirty());
onBeforeRouteUpdate((to, from) => to.path === from.path || confirmDiscardIfDirty());

async function leaveToWorkHome() {
  await router.push("/work");
}

async function switchToWorkspace(workspaceId: string) {
  if (workspaceId === activeWorkspace.value?.workspaceId) return;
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
  const workspaceId = activeWorkspace.value.workspaceId;
  try {
    const res = await listDocs({ workspaceId });
    if (unmounted || activeWorkspace.value?.workspaceId !== workspaceId) return;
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

async function onDocCreated(created: WorkspaceDocument) {
  onDocUpdated(created);
  if (!await confirmDiscardIfDirty() || unmounted) return;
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
  const workspaceId = activeWorkspace.value.workspaceId;
  const previousEditor = docEditorRef.value;
  const previousSection = activeSection.value;
  try {
    const { doc } = await createDoc({
      workspaceId,
      spaceId: newDocForm.spaceId || spaces.value[0]?.id || "sp-general",
      ...(newDocForm.parentId ? { parentId: newDocForm.parentId } : {}),
      docType: "doc",
      title: newDocForm.title.trim(),
      contentMd: `# ${newDocForm.title.trim()}\n\n`,
    });
    if (unmounted || activeWorkspace.value?.workspaceId !== workspaceId) return;
    createDocVisible.value = false;
    if (previousEditor === docEditorRef.value && previousSection === activeSection.value && isOnCollabRoute()) await onDocCreated(doc);
    else onDocUpdated(doc);
    toast.success(`已新建文档「${doc.title}」`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "新建文档失败"));
  }
}

function onWorkspaceConnected(workspaceId: string) {
  void router.push(`/workspace/${encodeURIComponent(workspaceId)}`);
}

function onWorkspaceUpdated(updated: WorkspaceSummary) {
  if (updated.workspaceId !== activeWorkspace.value?.workspaceId) return;
  activeWorkspace.value = updated;
  const idx = workspaces.value.findIndex(w => w.workspaceId === updated.workspaceId);
  if (idx >= 0) workspaces.value.splice(idx, 1, updated);
}

async function onWorkspaceRemoved(removedId: string) {
  workspaces.value = workspaces.value.filter(w => w.workspaceId !== removedId);
  if (unmounted || !isOnCollabRoute() || activeWorkspace.value?.workspaceId !== removedId) return;
  if (workspaces.value.length) {
    void router.replace(`/workspace/${encodeURIComponent(workspaces.value[0]!.workspaceId)}`);
  } else if (await confirmDiscardIfDirty()) {
    activeWorkspace.value = null;
  }
}

function reloadCurrentWorkspace() {
  void loadWorkspacesAndOverview();
}

function onNotionImported(payload: { workspace: WorkspaceSummary; spaces: WorkspaceSpace[]; firstDocId?: string }) {
  onWorkspaceUpdated(payload.workspace);
  spaces.value = payload.spaces;
  void loadWorkspacesAndOverview();
}
</script>

<style scoped lang="scss">
.collabRoot {
  position: relative;
  display: flex;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight);
  padding:
    max(var(--uiSpace12), var(--windowInsetTop, 0px), var(--windowControlsTop, 0px))
    calc(var(--uiSpace12) + var(--agentWidth, 0px))
    var(--uiSpace12)
    max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
  overflow: hidden;
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);

  &.standalone {
    padding-left: var(--uiSpace12);
  }

  &.narrow {
    padding-right: var(--uiSpace8);
    padding-bottom: var(--uiSpace8);
  }

  &.isResizing {
    cursor: col-resize;
    user-select: none;
  }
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

  .onboardingCard {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
    width: min(480px, 100%);
    padding: var(--uiSpace32) var(--uiSpace24);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: none;
    text-align: center;

    h1 {
      margin: 0;
      font-family: var(--uiFontDisplayFamily);
      font-size: var(--uiFontHeading);
      font-weight: 600;
      line-height: var(--uiLineHeading);
      letter-spacing: -0.018em;
      text-wrap: balance;
    }

    p {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-wrap: pretty;
    }
  }

  .onboardBadge {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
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
  flex: 1;
  min-width: 0;
  min-height: 0;
  width: 100%;
  height: 100%;
}

.sidebarDockWrap {
  flex-shrink: 0;
  min-width: 0;
  height: 100%;
  min-height: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: none;
  contain: layout style;
  overflow: hidden;
}

.columnResizer {
  position: relative;
  z-index: 4;
  flex-shrink: 0;
  width: var(--uiSpace12);
  height: 100%;
  background: transparent;
  cursor: col-resize;
  touch-action: none;
  user-select: none;

  &::after {
    content: "";
    position: absolute;
    top: 50%;
    left: 50%;
    width: 3px;
    height: 36px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBorderControl);
    transform: translate(-50%, -50%) scaleY(0.75);
    opacity: 0;
    pointer-events: none;
    transition:
      opacity var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationFast) var(--uiEaseStandard),
      background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &:hover::after {
    opacity: 0.72;
    transform: translate(-50%, -50%) scaleY(1);
  }

  &.active::after,
  &:focus-visible::after {
    opacity: 1;
    transform: translate(-50%, -50%) scaleY(1.15);
    background: var(--uiAccent);
  }

  &:focus-visible {
    outline: none;
  }

  @media (prefers-reduced-motion: reduce) {
    &::after {
      transition: none;
    }
  }
}

.collabMain {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  min-height: 0;
  padding: 0 var(--uiSpace8);
  box-sizing: border-box;
  contain: layout style;
}

.offlineBanner {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);
  font-weight: 500;

  svg {
    flex-shrink: 0;
    color: var(--uiWarningIcon);
  }
}

.moduleViewport {
  display: flex;
  flex-direction: column;
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
}

.railExpandBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 32px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:active {
    transform: scale(0.97);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.agentToggleBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  flex-shrink: 0;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:hover:not(.active) {
    background: var(--uiFillStrong);
  }

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:active {
    transform: scale(0.97);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

// 抽屉未传送到 body：分屏时相对所在分区铺开，宽度按分区算（cqw，不分屏时回落到视口）。
.drawerBackdrop {
  position: fixed;
  inset: max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) 0 0;
  z-index: var(--uiZModeOverlay);
  display: flex;
  background: var(--uiScrim);

  .drawerSheet {
    width: min(280px, calc(100cqw - var(--uiSpace32)));
    height: 100%;
    background: var(--uiBgSurface);
    box-shadow: var(--uiShadowModal);
    overflow: hidden;
  }
}

.simpleForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.textInput {
  box-sizing: border-box;
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);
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

.kindGrid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace8);
}

.kindOption {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace2);
  padding: var(--uiSpace10) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
    box-shadow: none;

    .kindTitle {
      font-weight: 600;
    }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .kindTitle {
    font-size: var(--uiFontBodySm);
    font-weight: 500;
  }

  .kindCode {
    color: var(--uiTextTertiary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
  }
}

.selectTrigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.modalFooterRow {
  display: flex;
  justify-content: flex-end;
  gap: var(--uiSpace8);
}
</style>

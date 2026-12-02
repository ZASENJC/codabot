<template>
  <section class="todoBoardView" aria-label="TODO 文档便签">
    <header class="moduleHeader">
      <div class="headerTitleGroup">
        <h2 class="moduleTitle">TODO 文档便签</h2>
        <span class="countChip">{{ filteredTodos.length }} 条</span>
      </div>
      <div class="headerControls">
        <div class="viewSegmented" role="tablist" aria-label="TODO 视图切换">
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: viewMode === 'board' }"
            :aria-selected="viewMode === 'board'"
            @click="viewMode = 'board'">
            <icon-layout-columns :size="15" aria-hidden="true" />
            <span>便签看板</span>
          </button>
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: viewMode === 'list' }"
            :aria-selected="viewMode === 'list'"
            @click="viewMode = 'list'">
            <icon-list-check :size="15" aria-hidden="true" />
            <span>清单视图</span>
          </button>
        </div>

        <button
          v-if="!readOnly"
          type="button"
          class="inkBtn"
          @click="openCreateModal">
          <icon-plus :size="15" aria-hidden="true" />
          <span>新建便签</span>
        </button>
      </div>
    </header>

    <div class="filterBar">
      <div class="searchInputWrap">
        <icon-search :size="14" class="searchIcon" aria-hidden="true" />
        <input
          v-model="keyword"
          type="search"
          class="filterInput"
          placeholder="筛选标题、正文、负责人或标签" />
      </div>
      <select v-model="filterSpaceId" class="filterSelect" aria-label="按空间筛选">
        <option value="">全部空间</option>
        <option v-for="sp in spaces" :key="sp.id" :value="sp.id">{{ sp.name }}</option>
      </select>
      <select v-model="filterPriority" class="filterSelect" aria-label="按优先级筛选">
        <option value="">全部优先级</option>
        <option value="urgent">紧急</option>
        <option value="high">高</option>
        <option value="medium">中</option>
        <option value="low">低</option>
      </select>
      <select v-model="filterAssignee" class="filterSelect" aria-label="按负责人筛选">
        <option value="">全部负责人</option>
        <option v-for="name in assigneeOptions" :key="name" :value="name">{{ name }}</option>
      </select>
      <select v-model="filterTag" class="filterSelect" aria-label="按标签筛选">
        <option value="">全部标签</option>
        <option v-for="tag in tagOptions" :key="tag" :value="tag">#{{ tag }}</option>
      </select>
    </div>

    <!-- 快速录入条（回车连续创建） -->
    <form v-if="!readOnly" class="quickAddRow" @submit.prevent="quickCreateTodo">
      <input
        v-model="quickTitle"
        type="text"
        class="quickInput"
        maxlength="160"
        placeholder="输入待办标题后按回车快速连录…" />
      <select v-model="quickPriority" class="filterSelect" aria-label="快速新建优先级">
        <option value="medium">中优先级</option>
        <option value="high">高优先级</option>
        <option value="urgent">紧急</option>
        <option value="low">低优先级</option>
      </select>
      <button type="submit" class="secBtn" :disabled="quickBusy || !quickTitle.trim()">
        <icon-plus :size="15" aria-hidden="true" />
        <span>添加</span>
      </button>
    </form>

    <!-- 看板视图 -->
    <div v-if="viewMode === 'board'" class="kanbanBoard">
      <section
        v-for="col in boardColumns"
        :key="col.status"
        class="kanbanColumn"
        :class="{ dragOver: dragOverStatus === col.status }"
        :aria-label="col.label"
        @dragover.prevent="onDragOver(col.status)"
        @dragleave="onDragLeave(col.status)"
        @drop.prevent="onDropColumn(col.status)">
        <header class="columnHeader">
          <div class="columnTitleRow">
            <span class="columnDot" :data-status="col.status" aria-hidden="true" />
            <h3 class="columnTitle">{{ col.label }}</h3>
          </div>
          <span class="columnCount">{{ todosByStatus(col.status).length }}</span>
        </header>

        <div class="columnCards">
          <article
            v-for="todo in todosByStatus(col.status)"
            :key="todo.id"
            class="todoCard"
            :draggable="!readOnly"
            @dragstart="onDragStart(todo)"
            @dragend="draggingTodo = null; dragOverStatus = null"
            @click="openEditModal(todo)">
            <div class="cardTopRow">
              <span class="priorityBadge" :data-priority="todo.priority">{{ priorityLabel(todo.priority) }}</span>
              <div v-if="!readOnly" class="cardQuickMoves" @click.stop>
                <button
                  v-if="col.status !== 'todo'"
                  type="button"
                  class="miniMoveBtn"
                  title="移回待办"
                  aria-label="移回待办"
                  @click="moveTodoStatus(todo, 'todo')">
                  <icon-arrow-back-up :size="13" aria-hidden="true" />
                </button>
                <button
                  v-if="col.status !== 'doing'"
                  type="button"
                  class="miniMoveBtn"
                  title="标记进行中"
                  aria-label="标记进行中"
                  @click="moveTodoStatus(todo, 'doing')">
                  <icon-player-play :size="13" aria-hidden="true" />
                </button>
                <button
                  v-if="col.status !== 'done'"
                  type="button"
                  class="miniMoveBtn"
                  title="标记已完成"
                  aria-label="标记已完成"
                  @click="moveTodoStatus(todo, 'done')">
                  <icon-check :size="13" aria-hidden="true" />
                </button>
              </div>
            </div>

            <h4 class="cardTitle">{{ todo.title }}</h4>
            <p v-if="todo.bodyMd" class="cardSnippet">{{ stripMarkdown(todo.bodyMd) }}</p>

            <div v-if="todo.tags.length || todo.linkedDocId" class="cardTags">
              <button
                v-if="todo.linkedDocId"
                type="button"
                class="linkedDocChip"
                @click.stop="emit('openDoc', todo.linkedDocId)">
                <icon-file-text :size="12" aria-hidden="true" />
                <span>{{ docTitle(todo.linkedDocId) }}</span>
              </button>
              <span v-for="tag in todo.tags" :key="tag" class="tagChip">#{{ tag }}</span>
            </div>

            <footer class="cardFooter">
              <span v-if="todo.assigneeName" class="metaItem">
                <icon-user :size="12" aria-hidden="true" />
                <span>{{ todo.assigneeName }}</span>
              </span>
              <span v-if="todo.dueAt" class="metaItem" :class="{ overdue: isOverdue(todo) }">
                <icon-calendar :size="12" aria-hidden="true" />
                <span>{{ formatDate(todo.dueAt) }}</span>
              </span>
              <span class="revText">v{{ todo.revision }}</span>
            </footer>
          </article>

          <p v-if="!todosByStatus(col.status).length" class="columnEmpty">暂无{{ col.label }}便签</p>
        </div>
      </section>
    </div>

    <!-- 清单视图 -->
    <div v-else class="listContainer">
      <div v-if="!readOnly && selectedIds.length" class="batchBar">
        <span>已选 {{ selectedIds.length }} 项</span>
        <button type="button" class="secBtn" @click="batchComplete">
          <icon-checks :size="15" aria-hidden="true" />
          <span>批量标记完成</span>
        </button>
        <button type="button" class="ghostBtn" @click="selectedIds = []">取消选择</button>
      </div>

      <div v-if="!filteredTodos.length" class="emptyListCard">
        <icon-checklist :size="32" stroke="1.3" aria-hidden="true" />
        <p>当前筛选条件下没有 TODO 便签</p>
      </div>

      <ul v-else class="todoList">
        <li
          v-for="todo in filteredTodos"
          :key="todo.id"
          class="todoListRow"
          :class="{ done: todo.status === 'done' }">
          <input
            v-if="!readOnly"
            type="checkbox"
            class="rowSelectCheck"
            :checked="selectedIds.includes(todo.id)"
            :aria-label="`选中 ${todo.title}`"
            @change="toggleSelect(todo.id)" />
          <button
            type="button"
            class="statusCheckBtn"
            :class="{ checked: todo.status === 'done' }"
            :disabled="readOnly"
            :aria-label="todo.status === 'done' ? '标记为待办' : '标记为已完成'"
            @click="moveTodoStatus(todo, todo.status === 'done' ? 'todo' : 'done')">
            <icon-check v-if="todo.status === 'done'" :size="13" aria-hidden="true" />
          </button>
          <div class="rowMain" @click="openEditModal(todo)">
            <div class="rowTop">
              <span class="rowTitle">{{ todo.title }}</span>
              <span class="priorityBadge" :data-priority="todo.priority">{{ priorityLabel(todo.priority) }}</span>
              <span class="statusPill">{{ statusLabel(todo.status) }}</span>
              <button
                v-if="todo.linkedDocId"
                type="button"
                class="linkedDocChip"
                @click.stop="emit('openDoc', todo.linkedDocId)">
                <icon-file-text :size="12" aria-hidden="true" />
                <span>{{ docTitle(todo.linkedDocId) }}</span>
              </button>
            </div>
            <div class="rowSub">
              <span v-if="todo.assigneeName">{{ todo.assigneeName }}</span>
              <span v-if="todo.dueAt" :class="{ overdue: isOverdue(todo) }">截止 {{ formatDate(todo.dueAt) }}</span>
              <span v-for="tag in todo.tags" :key="tag">#{{ tag }}</span>
            </div>
          </div>
          <button
            v-if="!readOnly"
            type="button"
            class="rowDeleteBtn"
            aria-label="删除便签"
            @click="confirmDelete(todo)">
            <icon-trash :size="15" aria-hidden="true" />
          </button>
        </li>
      </ul>
    </div>

    <!-- 编辑 / 新建抽屉弹层 -->
    <collabModal
      v-model="editModalVisible"
      :title="editingTodo ? '编辑 TODO 便签' : '新建 TODO 便签'"
      width="620px">
      <form class="editForm" @submit.prevent="saveEdit">
        <div v-if="conflictTodo" class="conflictBox" role="alert">
          <div class="conflictHead">
            <icon-alert-triangle :size="16" aria-hidden="true" />
            <span>版本冲突：远端已更新至 v{{ conflictTodo.revision }}，当前表单保留了你的未保存修改</span>
          </div>
          <div class="conflictPreview">
            <div>
              <strong>远端最新标题：</strong>{{ conflictTodo.title }}（状态：{{ statusLabel(conflictTodo.status) }}）
            </div>
            <pre v-if="conflictTodo.bodyMd" class="conflictRemoteBody">{{ conflictTodo.bodyMd }}</pre>
          </div>
          <div class="conflictActions">
            <button type="button" class="secBtn" @click="applyRemoteTodo">加载远端最新版本</button>
            <button type="button" class="inkBtn" @click="mergeSaveWithRemote">以远端 v{{ conflictTodo.revision }} 为基线保存我的修改</button>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="todoTitleInput">标题</label>
          <input
            id="todoTitleInput"
            v-model="form.title"
            type="text"
            class="textInput"
            maxlength="200"
            :disabled="readOnly"
            required />
        </div>

        <div class="gridTwo">
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoSpaceSelect">所属空间</label>
            <select id="todoSpaceSelect" v-model="form.spaceId" class="textInput" :disabled="readOnly">
              <option v-for="sp in spaces" :key="sp.id" :value="sp.id">{{ sp.name }}</option>
            </select>
          </div>
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoStatusSelect">状态</label>
            <select id="todoStatusSelect" v-model="form.status" class="textInput" :disabled="readOnly">
              <option value="todo">待办</option>
              <option value="doing">进行中</option>
              <option value="done">已完成</option>
              <option value="archived">已归档</option>
            </select>
          </div>
        </div>

        <div class="gridThree">
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoPrioritySelect">优先级</label>
            <select id="todoPrioritySelect" v-model="form.priority" class="textInput" :disabled="readOnly">
              <option value="low">低</option>
              <option value="medium">中</option>
              <option value="high">高</option>
              <option value="urgent">紧急</option>
            </select>
          </div>
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoAssigneeInput">负责人</label>
            <input
              id="todoAssigneeInput"
              v-model="form.assigneeName"
              type="text"
              class="textInput"
              placeholder="输入负责人昵称"
              :disabled="readOnly" />
          </div>
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoDueInput">截止日期</label>
            <input
              id="todoDueInput"
              v-model="form.dueDateStr"
              type="date"
              class="textInput"
              :disabled="readOnly" />
          </div>
        </div>

        <div class="gridTwo">
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoTagsInput">标签（逗号分隔）</label>
            <input
              id="todoTagsInput"
              v-model="form.tagsText"
              type="text"
              class="textInput"
              placeholder="例如：线上告警, 数据库"
              :disabled="readOnly" />
          </div>
          <div class="fieldGroup">
            <label class="fieldLabel" for="todoLinkedDocSelect">关联文档</label>
            <div class="linkedRow">
              <select id="todoLinkedDocSelect" v-model="form.linkedDocId" class="textInput" :disabled="readOnly">
                <option value="">不关联文档</option>
                <option v-for="d in docs" :key="d.id" :value="d.id">{{ d.title }}</option>
              </select>
              <button
                v-if="form.linkedDocId"
                type="button"
                class="secBtn"
                @click="jumpToLinkedDoc">
                打开
              </button>
            </div>
          </div>
        </div>

        <div class="fieldGroup">
          <div class="bodyLabelRow">
            <label class="fieldLabel" for="todoBodyTextarea">详细说明（Markdown）</label>
            <button type="button" class="linkToggle" @click="bodyPreview = !bodyPreview">
              {{ bodyPreview ? "返回编辑" : "预览渲染" }}
            </button>
          </div>
          <div v-if="bodyPreview" class="markdownPreview" v-html="renderedBody" />
          <textarea
            v-else
            id="todoBodyTextarea"
            v-model="form.bodyMd"
            class="textareaInput"
            rows="6"
            placeholder="支持 Markdown 记录上下文、排查步骤与检查清单…"
            :disabled="readOnly" />
        </div>

        <div class="modalFooterRow">
          <button
            v-if="editingTodo && !readOnly"
            type="button"
            class="dangerBtn"
            @click="confirmDelete(editingTodo)">
            <icon-trash :size="15" aria-hidden="true" />
            <span>删除</span>
          </button>
          <span class="spacer" />
          <button type="button" class="secBtn" @click="editModalVisible = false">关闭</button>
          <button v-if="!readOnly" type="submit" class="inkBtn" :disabled="saving || !form.title.trim()">
            <icon-loader-2 v-if="saving" class="spinIcon" :size="15" aria-hidden="true" />
            <span>保存</span>
          </button>
        </div>
      </form>
    </collabModal>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from "vue";
import DOMPurify from "dompurify";
import { marked } from "marked";
import {
  IconAlertTriangle,
  IconArrowBackUp,
  IconCalendar,
  IconCheck,
  IconChecklist,
  IconChecks,
  IconFileText,
  IconLayoutColumns,
  IconListCheck,
  IconLoader2,
  IconPlayerPlay,
  IconPlus,
  IconSearch,
  IconTrash,
  IconUser,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import collabModal from "./collabModal.vue";
import {
  deleteTodo,
  formatWorkspaceError,
  isCasConflictError,
  listTodos,
  upsertTodo,
  type WorkspaceDocument,
  type WorkspaceSpace,
  type WorkspaceTodo,
  type WorkspaceTodoPriority,
  type WorkspaceTodoStatus,
} from "./api";

const props = defineProps<{
  workspaceId: string;
  spaces: WorkspaceSpace[];
  docs: WorkspaceDocument[];
  readOnly: boolean;
  focusTodoId?: string;
}>();

const emit = defineEmits<{
  openDoc: [docId: string];
  todosUpdated: [todos: WorkspaceTodo[]];
}>();

const { confirmDialog, toast } = useHost();

const todos = ref<WorkspaceTodo[]>([]);
const loading = ref(false);
const viewMode = ref<"board" | "list">("board");
const keyword = ref("");
const filterSpaceId = ref("");
const filterPriority = ref("");
const filterAssignee = ref("");
const filterTag = ref("");
const selectedIds = ref<string[]>([]);

const quickTitle = ref("");
const quickPriority = ref<WorkspaceTodoPriority>("medium");
const quickBusy = ref(false);

const draggingTodo = ref<WorkspaceTodo | null>(null);
const dragOverStatus = ref<WorkspaceTodoStatus | null>(null);

const editModalVisible = ref(false);
const editingTodo = ref<WorkspaceTodo | null>(null);
const conflictTodo = ref<WorkspaceTodo | null>(null);
const bodyPreview = ref(false);
const saving = ref(false);

const form = reactive<{
  spaceId: string;
  title: string;
  bodyMd: string;
  status: WorkspaceTodoStatus;
  priority: WorkspaceTodoPriority;
  assigneeName: string;
  dueDateStr: string;
  tagsText: string;
  linkedDocId: string;
  expectedRevision?: number;
}>({
  spaceId: "",
  title: "",
  bodyMd: "",
  status: "todo",
  priority: "medium",
  assigneeName: "",
  dueDateStr: "",
  tagsText: "",
  linkedDocId: "",
});

const boardColumns: { status: WorkspaceTodoStatus; label: string }[] = [
  { status: "todo", label: "待办" },
  { status: "doing", label: "进行中" },
  { status: "done", label: "已完成" },
];

const assigneeOptions = computed(() => {
  const set = new Set<string>();
  for (const t of todos.value) {
    if (t.assigneeName?.trim()) set.add(t.assigneeName.trim());
  }
  return [...set].sort();
});

const tagOptions = computed(() => {
  const set = new Set<string>();
  for (const t of todos.value) {
    for (const tag of t.tags) if (tag.trim()) set.add(tag.trim());
  }
  return [...set].sort();
});

const filteredTodos = computed(() => {
  const q = keyword.value.trim().toLowerCase();
  return todos.value.filter(t => {
    if (filterSpaceId.value && t.spaceId !== filterSpaceId.value) return false;
    if (filterPriority.value && t.priority !== filterPriority.value) return false;
    if (filterAssignee.value && t.assigneeName?.trim() !== filterAssignee.value) return false;
    if (filterTag.value && !t.tags.includes(filterTag.value)) return false;
    if (!q) return true;
    return (
      t.title.toLowerCase().includes(q)
      || t.bodyMd.toLowerCase().includes(q)
      || (t.assigneeName || "").toLowerCase().includes(q)
      || t.tags.some(tag => tag.toLowerCase().includes(q))
    );
  });
});

const renderedBody = computed(() => {
  const raw = marked.parse(form.bodyMd || "*暂无详细说明*", { async: false, gfm: true }) as string;
  return DOMPurify.sanitize(raw);
});

async function loadTodos() {
  if (!props.workspaceId) return;
  loading.value = true;
  try {
    const res = await listTodos({ workspaceId: props.workspaceId });
    todos.value = res.todos;
    emit("todosUpdated", res.todos);
    if (props.focusTodoId) {
      const target = res.todos.find(item => item.id === props.focusTodoId);
      if (target) openEditModal(target);
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载 TODO 列表失败"));
  } finally {
    loading.value = false;
  }
}

onMounted(() => void loadTodos());
watch(() => props.workspaceId, () => void loadTodos());
watch(() => props.focusTodoId, id => {
  if (!id) return;
  const target = todos.value.find(item => item.id === id);
  if (target) openEditModal(target);
});

function todosByStatus(status: WorkspaceTodoStatus) {
  return filteredTodos.value
    .filter(item => item.status === status)
    .sort((a, b) => a.sortOrder - b.sortOrder || b.updatedAt - a.updatedAt);
}

function docTitle(docId: string): string {
  return props.docs.find(d => d.id === docId)?.title || "关联文档";
}

function priorityLabel(p: WorkspaceTodoPriority): string {
  if (p === "urgent") return "紧急";
  if (p === "high") return "高";
  if (p === "medium") return "中";
  return "低";
}

function statusLabel(s: WorkspaceTodoStatus): string {
  if (s === "todo") return "待办";
  if (s === "doing") return "进行中";
  if (s === "done") return "已完成";
  return "已归档";
}

function stripMarkdown(md: string): string {
  return md.replace(/[#>*`[\]()_-]/g, " ").replace(/\s+/g, " ").trim().slice(0, 120);
}

function formatDate(ts: number): string {
  const d = new Date(ts);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function isOverdue(todo: WorkspaceTodo): boolean {
  return Boolean(todo.dueAt && todo.status !== "done" && todo.status !== "archived" && todo.dueAt < Date.now());
}

function replaceTodo(saved: WorkspaceTodo) {
  const idx = todos.value.findIndex(item => item.id === saved.id);
  if (idx >= 0) todos.value.splice(idx, 1, saved);
  else todos.value.unshift(saved);
  emit("todosUpdated", todos.value);
}

async function quickCreateTodo() {
  if (props.readOnly || quickBusy.value) return;
  const title = quickTitle.value.trim();
  const spaceId = filterSpaceId.value || props.spaces[0]?.id || "sp-general";
  if (!title) return;
  quickBusy.value = true;
  try {
    const { todo } = await upsertTodo({
      workspaceId: props.workspaceId,
      spaceId,
      title,
      status: "todo",
      priority: quickPriority.value,
    });
    replaceTodo(todo);
    quickTitle.value = "";
  } catch (err) {
    toast.error(formatWorkspaceError(err, "快速创建 TODO 失败"));
  } finally {
    quickBusy.value = false;
  }
}

function onDragStart(todo: WorkspaceTodo) {
  if (props.readOnly) return;
  draggingTodo.value = todo;
}

function onDragOver(status: WorkspaceTodoStatus) {
  if (draggingTodo.value) dragOverStatus.value = status;
}

function onDragLeave(status: WorkspaceTodoStatus) {
  if (dragOverStatus.value === status) dragOverStatus.value = null;
}

async function onDropColumn(targetStatus: WorkspaceTodoStatus) {
  dragOverStatus.value = null;
  const todo = draggingTodo.value;
  draggingTodo.value = null;
  if (!todo || todo.status === targetStatus || props.readOnly) return;
  await moveTodoStatus(todo, targetStatus);
}

async function moveTodoStatus(todo: WorkspaceTodo, nextStatus: WorkspaceTodoStatus) {
  if (props.readOnly) return;
  try {
    const { todo: updated } = await upsertTodo({
      workspaceId: props.workspaceId,
      id: todo.id,
      spaceId: todo.spaceId,
      title: todo.title,
      status: nextStatus,
      expectedRevision: todo.revision,
    });
    replaceTodo(updated);
  } catch (err) {
    if (isCasConflictError<WorkspaceTodo>(err)) {
      replaceTodo(err.latest);
      toast.warning("该便签刚被其他人修改，已刷新最新状态；请打开后核对再试");
    } else {
      toast.error(formatWorkspaceError(err, "更新状态失败"));
    }
  }
}

function toggleSelect(id: string) {
  if (selectedIds.value.includes(id)) selectedIds.value = selectedIds.value.filter(item => item !== id);
  else selectedIds.value = [...selectedIds.value, id];
}

async function batchComplete() {
  const targets = todos.value.filter(item => selectedIds.value.includes(item.id) && item.status !== "done");
  for (const todo of targets) {
    await moveTodoStatus(todo, "done");
  }
  selectedIds.value = [];
}

function openCreateModal() {
  editingTodo.value = null;
  conflictTodo.value = null;
  bodyPreview.value = false;
  form.spaceId = filterSpaceId.value || props.spaces[0]?.id || "sp-general";
  form.title = "";
  form.bodyMd = "";
  form.status = "todo";
  form.priority = "medium";
  form.assigneeName = "";
  form.dueDateStr = "";
  form.tagsText = "";
  form.linkedDocId = "";
  form.expectedRevision = undefined;
  editModalVisible.value = true;
}

function openEditModal(todo: WorkspaceTodo) {
  editingTodo.value = todo;
  conflictTodo.value = null;
  bodyPreview.value = false;
  form.spaceId = todo.spaceId;
  form.title = todo.title;
  form.bodyMd = todo.bodyMd;
  form.status = todo.status;
  form.priority = todo.priority;
  form.assigneeName = todo.assigneeName || "";
  form.dueDateStr = todo.dueAt ? formatDate(todo.dueAt) : "";
  form.tagsText = todo.tags.join(", ");
  form.linkedDocId = todo.linkedDocId || "";
  form.expectedRevision = todo.revision;
  editModalVisible.value = true;
}

function buildPayload(expectedRevision?: number) {
  const tags = form.tagsText
    .split(/[,，]/)
    .map(s => s.trim())
    .filter(Boolean);
  const dueAt = form.dueDateStr ? new Date(`${form.dueDateStr}T23:59:59`).getTime() : null;
  return {
    workspaceId: props.workspaceId,
    ...(editingTodo.value ? { id: editingTodo.value.id } : {}),
    spaceId: form.spaceId || props.spaces[0]?.id || "sp-general",
    title: form.title.trim(),
    bodyMd: form.bodyMd,
    status: form.status,
    priority: form.priority,
    assigneeName: form.assigneeName.trim() || null,
    tags,
    dueAt,
    linkedDocId: form.linkedDocId || null,
    ...(expectedRevision !== undefined ? { expectedRevision } : {}),
  };
}

async function saveEdit() {
  if (props.readOnly || saving.value || !form.title.trim()) return;
  saving.value = true;
  conflictTodo.value = null;
  try {
    const { todo } = await upsertTodo(buildPayload(editingTodo.value ? form.expectedRevision : undefined));
    replaceTodo(todo);
    editModalVisible.value = false;
    toast.success("已保存 TODO 便签");
  } catch (err) {
    if (isCasConflictError<WorkspaceTodo>(err)) {
      conflictTodo.value = err.latest;
      replaceTodo(err.latest);
    } else {
      toast.error(formatWorkspaceError(err, "保存 TODO 失败"));
    }
  } finally {
    saving.value = false;
  }
}

function applyRemoteTodo() {
  if (!conflictTodo.value) return;
  openEditModal(conflictTodo.value);
}

async function mergeSaveWithRemote() {
  if (!conflictTodo.value || saving.value) return;
  saving.value = true;
  try {
    const { todo } = await upsertTodo(buildPayload(conflictTodo.value.revision));
    replaceTodo(todo);
    conflictTodo.value = null;
    editModalVisible.value = false;
    toast.success("已按远端新基线合并保存");
  } catch (err) {
    if (isCasConflictError<WorkspaceTodo>(err)) {
      conflictTodo.value = err.latest;
    } else {
      toast.error(formatWorkspaceError(err, "合并保存失败"));
    }
  } finally {
    saving.value = false;
  }
}

async function confirmDelete(todo: WorkspaceTodo) {
  const ok = await confirmDialog.confirm(`确定删除 TODO 便签「${todo.title}」吗？`, "删除 TODO", {
    confirmButtonText: "确认删除",
    cancelButtonText: "取消",
    type: "warning",
  }).then(() => true, () => false);
  if (!ok) return;
  try {
    await deleteTodo({
      workspaceId: props.workspaceId,
      todoId: todo.id,
      expectedRevision: todo.revision,
    });
    todos.value = todos.value.filter(item => item.id !== todo.id);
    emit("todosUpdated", todos.value);
    if (editingTodo.value?.id === todo.id) editModalVisible.value = false;
    toast.success("已删除 TODO");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "删除 TODO 失败"));
  }
}

function jumpToLinkedDoc() {
  if (!form.linkedDocId) return;
  const target = form.linkedDocId;
  editModalVisible.value = false;
  emit("openDoc", target);
}
</script>

<style scoped lang="scss">
.todoBoardView {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  height: 100%;
  min-height: 0;
}

.moduleHeader {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
}

.headerTitleGroup {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.moduleTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  letter-spacing: -0.018em;
}

.countChip {
  height: 22px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
  line-height: 22px;
}

.headerControls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.viewSegmented {
  display: inline-flex;
  gap: var(--uiSpace2);
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

.segBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 28px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: var(--uiShadowNode);
  }
}

.filterBar,
.quickAddRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.searchInputWrap {
  position: relative;
  flex: 1 1 220px;
  min-width: 180px;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace12);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .filterInput {
    padding-left: 32px;
  }
}

.filterInput,
.filterSelect,
.quickInput,
.textInput {
  box-sizing: border-box;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &::placeholder {
    color: var(--uiTextTertiary);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  }
}

.filterInput,
.quickInput {
  width: 100%;
}

.quickInput {
  flex: 1 1 260px;
}

.inkBtn,
.secBtn,
.ghostBtn,
.dangerBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace14, 14px);
  border: 0;
  border-radius: var(--uiRadiusFull);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  cursor: pointer;

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.inkBtn {
  background: var(--uiInkFill, var(--uiTextPrimary));
  color: var(--uiTextOnInk, var(--uiBgCanvas));
}

.secBtn {
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);

  &:hover:not(:disabled) { background: var(--uiFillStrong); }
}

.ghostBtn {
  background: transparent;
  color: var(--uiTextSecondary);

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
}

.dangerBtn {
  background: var(--uiDangerTint);
  color: var(--uiDangerText);

  &:hover:not(:disabled) { background: var(--uiDangerTintHover, var(--uiDangerTint)); }
}

.kanbanBoard {
  display: grid;
  grid-template-columns: repeat(3, minmax(240px, 1fr));
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-height: 0;
  overflow-x: auto;
  padding-bottom: var(--uiSpace12);
}

.kanbanColumn {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-height: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.dragOver {
    background: var(--uiBrandTint);
  }
}

.columnHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--uiSpace4);
}

.columnTitleRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.columnDot {
  width: 8px;
  height: 8px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &[data-status="doing"] { background: var(--uiWarningIcon); }
  &[data-status="done"] { background: var(--uiSuccessIcon); }
}

.columnTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitleSm);
  font-weight: 600;
}

.columnCount {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  font-variant-numeric: tabular-nums;
}

.columnCards {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  overflow-y: auto;
  padding: 2px;
}

.todoCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  cursor: pointer;
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    transform: translateY(-2px);
  }
}

.cardTopRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace6);
}

.priorityBadge {
  height: 20px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: 20px;

  &[data-priority="urgent"] {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }

  &[data-priority="high"] {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  &[data-priority="medium"] {
    background: var(--uiInfoTint);
    color: var(--uiInfoText);
  }
}

.cardQuickMoves {
  display: flex;
  gap: var(--uiSpace2);
}

.miniMoveBtn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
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

.cardTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
}

.cardSnippet {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.cardTags {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
}

.linkedDocChip {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  max-width: 180px;
  height: 22px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.tagChip {
  height: 22px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: 22px;
}

.cardFooter {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

.metaItem {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);

  &.overdue {
    color: var(--uiDangerText);
    font-weight: 500;
  }
}

.revText {
  margin-left: auto;
  font-family: var(--uiFontMono);
}

.columnEmpty {
  margin: var(--uiSpace16) 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  text-align: center;
}

.listContainer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.batchBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  font-size: var(--uiFontBodySm);
}

.emptyListCard {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace40);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  color: var(--uiTextTertiary);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
}

.todoList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin: 0;
  padding: 0;
  list-style: none;
}

.todoListRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);

  &.done .rowTitle {
    color: var(--uiTextTertiary);
    text-decoration: line-through;
  }
}

.rowSelectCheck {
  width: 16px;
  height: 16px;
  accent-color: var(--uiBrand);
}

.statusCheckBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 1.5px solid var(--uiBorderControl);
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextOnBrand);
  cursor: pointer;

  &.checked {
    border-color: var(--uiBrand);
    background: var(--uiBrand);
  }
}

.rowMain {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
  cursor: pointer;
}

.rowTop {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.rowTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
}

.statusPill {
  height: 20px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: 20px;
}

.rowSub {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace12);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);

  .overdue {
    color: var(--uiDangerText);
  }
}

.rowDeleteBtn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }
}

.editForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.conflictBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);

  .conflictHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    font-weight: 600;
  }

  .conflictRemoteBody {
    max-height: 120px;
    margin: var(--uiSpace6) 0 0;
    padding: var(--uiSpace8);
    overflow: auto;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
  }

  .conflictActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.textInput {
  width: 100%;
}

.gridTwo {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.gridThree {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.linkedRow {
  display: flex;
  gap: var(--uiSpace6);
}

.bodyLabelRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.linkToggle {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;
}

.textareaInput {
  box-sizing: border-box;
  width: 100%;
  padding: var(--uiSpace10, 10px) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: 1.6;
  resize: vertical;

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  }
}

.markdownPreview {
  min-height: 120px;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  :deep(p:first-child) { margin-top: 0; }
  :deep(p:last-child) { margin-bottom: 0; }
}

.modalFooterRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);

  .spacer { flex: 1; }
}

.spinIcon {
  animation: todoSpin 0.9s linear infinite;
}

@keyframes todoSpin {
  to { transform: rotate(360deg); }
}

@media (max-width: 900px) {
  .kanbanBoard {
    grid-template-columns: 1fr;
  }

  .gridTwo,
  .gridThree {
    grid-template-columns: 1fr;
  }
}
</style>

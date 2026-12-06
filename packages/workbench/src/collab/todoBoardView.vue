<template>
  <section class="todoBoardView" aria-label="TODO 便签">
    <header class="moduleHeader">
      <div class="headerStart">
        <slot name="headerLeading" />
        <h2 class="moduleTitle">TODO 便签</h2>
        <span class="countChip">{{ filteredTodos.length }}</span>
      </div>

      <div class="headerEnd">
        <div class="viewSegmented" role="tablist" aria-label="TODO 视图切换">
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: viewMode === 'board' }"
            :aria-selected="viewMode === 'board'"
            @click="viewMode = 'board'">
            <icon-layout-columns :size="14" aria-hidden="true" />
            <span>看板</span>
          </button>
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: viewMode === 'list' }"
            :aria-selected="viewMode === 'list'"
            @click="viewMode = 'list'">
            <icon-list-check :size="14" aria-hidden="true" />
            <span>清单</span>
          </button>
        </div>

        <actionButton v-if="!readOnly" variant="ink" size="medium" @click="openCreateModal()">
          <icon-plus :size="15" aria-hidden="true" />
          <span>新建便签</span>
        </actionButton>

        <slot name="headerTrailing" />
      </div>
    </header>

    <!-- 紧凑单行筛选条：无原生 select，动态按需展示有效筛选维度 -->
    <div class="filterBar">
      <div class="searchInputWrap">
        <icon-search :size="14" class="searchIcon" aria-hidden="true" />
        <input
          v-model="keyword"
          type="search"
          class="filterInput"
          placeholder="筛选标题、正文、负责人或标签…"
          aria-label="筛选 TODO 便签" />
      </div>

      <div class="filterChips">
        <dropdownMenu placement="bottom-start" menuLabel="按空间筛选" @command="onFilterSpace">
          <button type="button" class="filterPill" :class="{ active: Boolean(filterSpaceId) }">
            <span>{{ activeSpaceLabel }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem command="" :selected="!filterSpaceId">全部空间</dropdownItem>
            <dropdownItem
              v-for="sp in spaces"
              :key="sp.id"
              :command="sp.id"
              :selected="filterSpaceId === sp.id">
              {{ sp.name }}
            </dropdownItem>
          </template>
        </dropdownMenu>

        <dropdownMenu placement="bottom-start" menuLabel="按优先级筛选" @command="onFilterPriority">
          <button type="button" class="filterPill" :class="{ active: Boolean(filterPriority) }">
            <span>{{ activePriorityLabel }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem command="" :selected="!filterPriority">全部优先级</dropdownItem>
            <dropdownItem
              v-for="p in priorityOptions"
              :key="p.value"
              :command="p.value"
              :selected="filterPriority === p.value">
              {{ p.label }}
            </dropdownItem>
          </template>
        </dropdownMenu>

        <dropdownMenu
          v-if="assigneeOptions.length || filterAssignee"
          placement="bottom-start"
          menuLabel="按负责人筛选"
          @command="onFilterAssignee">
          <button type="button" class="filterPill" :class="{ active: Boolean(filterAssignee) }">
            <span>{{ filterAssignee || "负责人" }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem command="" :selected="!filterAssignee">全部负责人</dropdownItem>
            <dropdownItem
              v-for="name in assigneeOptions"
              :key="name"
              :command="name"
              :selected="filterAssignee === name">
              {{ name }}
            </dropdownItem>
          </template>
        </dropdownMenu>

        <dropdownMenu
          v-if="tagOptions.length || filterTag"
          placement="bottom-start"
          menuLabel="按标签筛选"
          @command="onFilterTag">
          <button type="button" class="filterPill" :class="{ active: Boolean(filterTag) }">
            <span>{{ filterTag ? `#${filterTag}` : "标签" }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem command="" :selected="!filterTag">全部标签</dropdownItem>
            <dropdownItem
              v-for="tag in tagOptions"
              :key="tag"
              :command="tag"
              :selected="filterTag === tag">
              #{{ tag }}
            </dropdownItem>
          </template>
        </dropdownMenu>

        <actionButton v-if="hasActiveFilter" variant="ghost" size="small" @click="resetFilters">
          <icon-x :size="13" aria-hidden="true" />
          <span>重置</span>
        </actionButton>
      </div>
    </div>

    <!-- 看板视图：三列自适应均分，无横向滚动条，列内支持就地快速连录 -->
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
            <span class="columnCount">{{ todosByStatus(col.status).length }}</span>
          </div>
          <button
            v-if="!readOnly"
            type="button"
            class="columnAddBtn"
            :aria-label="`在${col.label}中快速添加便签`"
            :title="`快速添加至${col.label}`"
            @click="openInlineQuickAdd(col.status)">
            <icon-plus :size="15" aria-hidden="true" />
          </button>
        </header>

        <!-- 列内联快速连录卡（回车连续创建） -->
        <form
          v-if="!readOnly && quickAddColumn === col.status"
          class="inlineQuickCard"
          @submit.prevent="quickCreateTodo(col.status)">
          <input
            ref="inlineQuickInputRef"
            v-model="quickTitle"
            type="text"
            class="inlineQuickInput"
            maxlength="160"
            placeholder="输入标题后回车连录…"
            @keydown.escape="quickAddColumn = null" />
          <div class="inlineQuickFooter">
            <dropdownMenu placement="bottom-start" menuLabel="选择优先级" @command="onQuickPriority">
              <button type="button" class="miniSelectPill">
                <span class="priorityDot" :data-priority="quickPriority" aria-hidden="true" />
                <span>{{ priorityLabel(quickPriority) }}优先级</span>
                <icon-chevron-down :size="12" aria-hidden="true" />
              </button>
              <template #dropdown>
                <dropdownItem
                  v-for="p in priorityOptions"
                  :key="p.value"
                  :command="p.value"
                  :selected="quickPriority === p.value">
                  {{ p.label }}
                </dropdownItem>
              </template>
            </dropdownMenu>
            <div class="inlineQuickActions">
              <actionButton variant="ghost" size="compact" @click="quickAddColumn = null">取消</actionButton>
              <actionButton
                nativeType="submit"
                variant="ink"
                size="compact"
                :loading="quickBusy"
                :disabled="!quickTitle.trim()">
                添加
              </actionButton>
            </div>
          </div>
        </form>

        <div class="columnCards">
          <article
            v-for="todo in todosByStatus(col.status)"
            :key="todo.id"
            class="todoCard"
            :draggable="!readOnly"
            tabindex="0"
            @dragstart="onDragStart(todo)"
            @dragend="draggingTodo = null; dragOverStatus = null"
            @click="openEditModal(todo)"
            @keydown.enter.prevent="openEditModal(todo)">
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

          <div v-if="!todosByStatus(col.status).length && quickAddColumn !== col.status" class="columnEmpty">
            <span class="columnEmptyText">暂无{{ col.label }}便签</span>
            <button
              v-if="!readOnly"
              type="button"
              class="columnQuickTrigger"
              @click="openInlineQuickAdd(col.status)">
              <icon-plus :size="14" aria-hidden="true" />
              <span>添加便签</span>
            </button>
          </div>
        </div>
      </section>
    </div>

    <!-- 清单视图 -->
    <div v-else class="listContainer">
      <form v-if="!readOnly" class="listQuickAdd" @submit.prevent="quickCreateTodo('todo')">
        <icon-plus :size="15" class="listQuickIcon" aria-hidden="true" />
        <input
          v-model="quickTitle"
          type="text"
          class="listQuickInput"
          maxlength="160"
          placeholder="输入待办标题后按回车快速连录…" />
        <dropdownMenu placement="bottom-end" menuLabel="快速新建优先级" @command="onQuickPriority">
          <button type="button" class="miniSelectPill">
            <span class="priorityDot" :data-priority="quickPriority" aria-hidden="true" />
            <span>{{ priorityLabel(quickPriority) }}</span>
            <icon-chevron-down :size="12" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem
              v-for="p in priorityOptions"
              :key="p.value"
              :command="p.value"
              :selected="quickPriority === p.value">
              {{ p.label }}
            </dropdownItem>
          </template>
        </dropdownMenu>
        <actionButton
          nativeType="submit"
          variant="secondary"
          size="small"
          :loading="quickBusy"
          :disabled="!quickTitle.trim()">
          添加
        </actionButton>
      </form>

      <div v-if="!readOnly && selectedIds.length" class="batchBar">
        <span class="batchCount">已选 {{ selectedIds.length }} 项</span>
        <actionButton variant="ink" size="small" @click="batchComplete">
          <icon-checks :size="14" aria-hidden="true" />
          <span>批量标记完成</span>
        </actionButton>
        <actionButton variant="ghost" size="small" @click="selectedIds = []">取消选择</actionButton>
      </div>

      <div v-if="!filteredTodos.length" class="emptyListCard">
        <icon-checklist :size="40" stroke="1.25" aria-hidden="true" />
        <p>当前筛选条件下没有 TODO 便签</p>
        <actionButton v-if="!readOnly" variant="ink" size="medium" @click="openCreateModal()">
          <icon-plus :size="15" aria-hidden="true" />
          <span>新建第一条便签</span>
        </actionButton>
      </div>

      <ul v-else class="todoListCard">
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
            <div v-if="todo.assigneeName || todo.dueAt || todo.tags.length" class="rowSub">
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
            title="删除便签"
            @click="confirmDelete(todo)">
            <icon-trash :size="15" aria-hidden="true" />
          </button>
        </li>
      </ul>
    </div>

    <!-- 编辑 / 新建弹窗 -->
    <collabModal
      v-model="editModalVisible"
      :title="editingTodo ? '编辑 TODO 便签' : '新建 TODO 便签'"
      width="600px">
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
            <actionButton variant="secondary" size="small" @click="applyRemoteTodo">加载远端最新版本</actionButton>
            <actionButton variant="ink" size="small" @click="mergeSaveWithRemote">以远端 v{{ conflictTodo.revision }} 为基线保存</actionButton>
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
            placeholder="简明描述需要完成的事项"
            :disabled="readOnly"
            required />
        </div>

        <div class="gridTwo">
          <div class="fieldGroup">
            <span class="fieldLabel">所属空间</span>
            <dropdownMenu placement="bottom-start" menuLabel="选择所属空间" @command="onFormSpace">
              <button type="button" class="selectTrigger" :disabled="readOnly">
                <span>{{ spaceNameById(form.spaceId) }}</span>
                <icon-chevron-down :size="14" aria-hidden="true" />
              </button>
              <template #dropdown>
                <dropdownItem
                  v-for="sp in spaces"
                  :key="sp.id"
                  :command="sp.id"
                  :selected="form.spaceId === sp.id">
                  {{ sp.name }}
                </dropdownItem>
              </template>
            </dropdownMenu>
          </div>
          <div class="fieldGroup">
            <span class="fieldLabel">状态</span>
            <dropdownMenu placement="bottom-start" menuLabel="选择状态" @command="onFormStatus">
              <button type="button" class="selectTrigger" :disabled="readOnly">
                <span>{{ statusLabel(form.status) }}</span>
                <icon-chevron-down :size="14" aria-hidden="true" />
              </button>
              <template #dropdown>
                <dropdownItem
                  v-for="st in statusOptions"
                  :key="st.value"
                  :command="st.value"
                  :selected="form.status === st.value">
                  {{ st.label }}
                </dropdownItem>
              </template>
            </dropdownMenu>
          </div>
        </div>

        <div class="gridThree">
          <div class="fieldGroup">
            <span class="fieldLabel">优先级</span>
            <dropdownMenu placement="bottom-start" menuLabel="选择优先级" @command="onFormPriority">
              <button type="button" class="selectTrigger" :disabled="readOnly">
                <span>{{ priorityLabel(form.priority) }}</span>
                <icon-chevron-down :size="14" aria-hidden="true" />
              </button>
              <template #dropdown>
                <dropdownItem
                  v-for="p in priorityOptions"
                  :key="p.value"
                  :command="p.value"
                  :selected="form.priority === p.value">
                  {{ p.label }}
                </dropdownItem>
              </template>
            </dropdownMenu>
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
            <span class="fieldLabel">关联文档</span>
            <div class="linkedRow">
              <dropdownMenu class="linkedMenuHost" placement="bottom-start" menuLabel="选择关联文档" @command="onFormLinkedDoc">
                <button type="button" class="selectTrigger" :disabled="readOnly">
                  <span class="triggerEllipsis">{{ form.linkedDocId ? docTitle(form.linkedDocId) : "不关联文档" }}</span>
                  <icon-chevron-down :size="14" aria-hidden="true" />
                </button>
                <template #dropdown>
                  <dropdownItem command="" :selected="!form.linkedDocId">不关联文档</dropdownItem>
                  <dropdownItem
                    v-for="d in docs"
                    :key="d.id"
                    :command="d.id"
                    :selected="form.linkedDocId === d.id">
                    {{ d.title }}
                  </dropdownItem>
                </template>
              </dropdownMenu>
              <actionButton
                v-if="form.linkedDocId"
                variant="secondary"
                size="medium"
                @click="jumpToLinkedDoc">
                打开
              </actionButton>
            </div>
          </div>
        </div>

        <div class="fieldGroup">
          <div class="bodyLabelRow">
            <label class="fieldLabel" for="todoBodyTextarea">详细说明（Markdown）</label>
            <actionButton variant="link" size="compact" @click="bodyPreview = !bodyPreview">
              {{ bodyPreview ? "返回编辑" : "预览渲染" }}
            </actionButton>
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
          <actionButton
            v-if="editingTodo && !readOnly"
            variant="danger"
            size="medium"
            @click="confirmDelete(editingTodo)">
            <icon-trash :size="15" aria-hidden="true" />
            <span>删除</span>
          </actionButton>
          <span class="spacer" />
          <actionButton variant="secondary" size="medium" @click="editModalVisible = false">关闭</actionButton>
          <actionButton
            v-if="!readOnly"
            nativeType="submit"
            variant="ink"
            size="medium"
            :loading="saving"
            :disabled="!form.title.trim()">
            保存
          </actionButton>
        </div>
      </form>
    </collabModal>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref, watch } from "vue";
import DOMPurify from "dompurify";
import { marked } from "marked";
import {
  IconAlertTriangle,
  IconArrowBackUp,
  IconCalendar,
  IconCheck,
  IconChecklist,
  IconChecks,
  IconChevronDown,
  IconFileText,
  IconLayoutColumns,
  IconListCheck,
  IconPlayerPlay,
  IconPlus,
  IconSearch,
  IconTrash,
  IconUser,
  IconX,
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
  previewTodos?: WorkspaceTodo[];
}>();

const emit = defineEmits<{
  openDoc: [docId: string];
  todosUpdated: [todos: WorkspaceTodo[]];
}>();

const { confirmDialog, toast, components: { actionButton, dropdownItem, dropdownMenu } } = useHost();

const todos = ref<WorkspaceTodo[]>([]);
const loading = ref(false);
const viewMode = ref<"board" | "list">("board");
const keyword = ref("");
const filterSpaceId = ref("");
const filterPriority = ref("");
const filterAssignee = ref("");
const filterTag = ref("");
const selectedIds = ref<string[]>([]);

const quickAddColumn = ref<WorkspaceTodoStatus | null>(null);
const inlineQuickInputRef = ref<HTMLInputElement[] | HTMLInputElement>();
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

const priorityOptions: { value: WorkspaceTodoPriority; label: string }[] = [
  { value: "urgent", label: "紧急" },
  { value: "high", label: "高" },
  { value: "medium", label: "中" },
  { value: "low", label: "低" },
];

const statusOptions: { value: WorkspaceTodoStatus; label: string }[] = [
  { value: "todo", label: "待办" },
  { value: "doing", label: "进行中" },
  { value: "done", label: "已完成" },
  { value: "archived", label: "已归档" },
];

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

const activeSpaceLabel = computed(() => {
  if (!filterSpaceId.value) return "全部空间";
  return props.spaces.find(s => s.id === filterSpaceId.value)?.name || "空间";
});

const activePriorityLabel = computed(() => {
  if (!filterPriority.value) return "优先级";
  return `${priorityLabel(filterPriority.value as WorkspaceTodoPriority)}优先级`;
});

const hasActiveFilter = computed(() =>
  Boolean(keyword.value.trim() || filterSpaceId.value || filterPriority.value || filterAssignee.value || filterTag.value),
);

function resetFilters() {
  keyword.value = "";
  filterSpaceId.value = "";
  filterPriority.value = "";
  filterAssignee.value = "";
  filterTag.value = "";
}

function onFilterSpace(cmd: unknown) { if (typeof cmd === "string") filterSpaceId.value = cmd; }
function onFilterPriority(cmd: unknown) { if (typeof cmd === "string") filterPriority.value = cmd; }
function onFilterAssignee(cmd: unknown) { if (typeof cmd === "string") filterAssignee.value = cmd; }
function onFilterTag(cmd: unknown) { if (typeof cmd === "string") filterTag.value = cmd; }
function onQuickPriority(cmd: unknown) {
  if (cmd === "low" || cmd === "medium" || cmd === "high" || cmd === "urgent") quickPriority.value = cmd;
}
function onFormSpace(cmd: unknown) { if (typeof cmd === "string") form.spaceId = cmd; }
function onFormStatus(cmd: unknown) {
  if (cmd === "todo" || cmd === "doing" || cmd === "done" || cmd === "archived") form.status = cmd;
}
function onFormPriority(cmd: unknown) {
  if (cmd === "low" || cmd === "medium" || cmd === "high" || cmd === "urgent") form.priority = cmd;
}
function onFormLinkedDoc(cmd: unknown) { if (typeof cmd === "string") form.linkedDocId = cmd; }

function spaceNameById(id: string): string {
  return props.spaces.find(s => s.id === id)?.name || props.spaces[0]?.name || "综合空间";
}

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
  if (props.previewTodos || props.workspaceId.startsWith("guidePreview-")) {
    todos.value = props.previewTodos ?? [];
    return;
  }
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

async function openInlineQuickAdd(status: WorkspaceTodoStatus) {
  quickAddColumn.value = status;
  await nextTick();
  const target = Array.isArray(inlineQuickInputRef.value) ? inlineQuickInputRef.value[0] : inlineQuickInputRef.value;
  target?.focus();
}

async function quickCreateTodo(targetStatus: WorkspaceTodoStatus = "todo") {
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
      status: targetStatus,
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

function openCreateModal(defaultStatus: WorkspaceTodoStatus = "todo") {
  editingTodo.value = null;
  conflictTodo.value = null;
  bodyPreview.value = false;
  form.spaceId = filterSpaceId.value || props.spaces[0]?.id || "sp-general";
  form.title = "";
  form.bodyMd = "";
  form.status = defaultStatus;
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
  gap: var(--uiSpace12);
  height: 100%;
  min-width: 0;
  min-height: 0;
}

.moduleHeader {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  min-height: 36px;
  padding-bottom: var(--uiSpace4);
  flex-shrink: 0;
}

.headerStart {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.moduleTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-family: var(--uiFontDisplayFamily);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  letter-spacing: -0.018em;
}

.countChip {
  min-width: 22px;
  height: 22px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 22px;
  text-align: center;
}

.headerEnd {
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
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.filterBar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.searchInputWrap {
  position: relative;
  flex: 1 1 220px;
  max-width: 340px;
  min-width: 180px;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace10);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .filterInput {
    padding-left: 30px;
  }
}

.filterChips {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
}

.filterPill {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
    color: var(--uiTextPrimary);
  }
}

.filterInput,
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

  &:hover:not(:focus, :disabled) {
    background: var(--uiFillStrong);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.kanbanBoard {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
}

.kanbanColumn {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  min-width: 0;
  min-height: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: var(--uiSurfaceRim);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.dragOver {
    background: var(--uiBrandTint);
  }
}

.columnHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: 0 var(--uiSpace4);
  flex-shrink: 0;
}

.columnTitleRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.columnDot {
  flex-shrink: 0;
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
  line-height: var(--uiLineTitleSm);
}

.columnCount {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  font-variant-numeric: tabular-nums;
}

.columnAddBtn {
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
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
    color: var(--uiTextPrimary);
  }
}

.inlineQuickCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace10);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  flex-shrink: 0;
}

.inlineQuickInput {
  box-sizing: border-box;
  width: 100%;
  height: 28px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &::placeholder {
    color: var(--uiTextTertiary);
  }

  &:focus {
    outline: none;
    background: var(--uiFillDefault);
  }
}

.inlineQuickFooter {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace6);
}

.inlineQuickActions {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
}

.miniSelectPill {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  font-weight: 500;
  cursor: pointer;

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.priorityDot {
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &[data-priority="urgent"] { background: var(--uiDangerIcon); }
  &[data-priority="high"] { background: var(--uiWarningIcon); }
  &[data-priority="medium"] { background: var(--uiInfoIcon); }
}

.columnCards {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-height: 0;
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
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  cursor: pointer;
  transition:
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle),
    background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    transform: translateY(-2px);

    .cardQuickMoves {
      opacity: 1;
    }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  &:focus-within .cardQuickMoves {
    opacity: 1;
  }

  @media (hover: none), (any-pointer: coarse) {
    &:hover { transform: none; }
    .cardQuickMoves { opacity: 1; }
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;
    &:hover { transform: none; }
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
  opacity: 0;
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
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

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
    color: var(--uiTextPrimary);
  }
}

.cardTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;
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

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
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
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace24) var(--uiSpace12);
  text-align: center;
}

.columnEmptyText {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
}

.columnQuickTrigger {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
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
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
    color: var(--uiTextPrimary);
  }
}

.listContainer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.listQuickAdd {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace6) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: var(--uiSurfaceRim);
  flex-shrink: 0;

  .listQuickIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .listQuickInput {
    flex: 1 1 auto;
    min-width: 0;
    height: 28px;
    border: 0;
    background: transparent;
    color: var(--uiTextPrimary);
    caret-color: var(--uiBrand);
    font: inherit;
    font-size: var(--uiFontBodySm);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:focus {
      outline: none;
    }
  }
}

.batchBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace10);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  font-size: var(--uiFontBodySm);

  .batchCount {
    color: var(--uiTextSecondary);
    font-variant-numeric: tabular-nums;
  }
}

.emptyListCard {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  padding: var(--uiSpace40);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  color: var(--uiTextTertiary);
  box-shadow: var(--uiSurfaceRim);

  p {
    margin: 0;
    font-size: var(--uiFontBodySm);
  }
}

.todoListCard {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  list-style: none;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  overflow: hidden;
}

.todoListRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12) var(--uiSpace16);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  & + .todoListRow {
    border-top: 1px solid var(--uiBorderSubtle);
  }

  &:hover {
    background: var(--uiFillSubtle);

    .rowDeleteBtn {
      opacity: 1;
    }
  }

  &.done .rowTitle {
    color: var(--uiTextTertiary);
    text-decoration: line-through;
  }
}

.rowSelectCheck {
  width: 16px;
  height: 16px;
  accent-color: var(--uiAccent);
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
  color: var(--uiOnAccent);
  cursor: pointer;

  &.checked {
    border-color: var(--uiAccent);
    background: var(--uiAccent);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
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
  font-variant-numeric: tabular-nums;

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
  opacity: 0;
  cursor: pointer;
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiDangerTint);
    color: var(--uiDangerIcon);
  }

  &:focus-visible {
    opacity: 1;
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  @media (hover: none), (any-pointer: coarse) {
    opacity: 1;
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

  .triggerEllipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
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
  align-items: center;
  gap: var(--uiSpace6);
}

.linkedMenuHost {
  flex: 1 1 auto;
  min-width: 0;
}

.bodyLabelRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.textareaInput {
  box-sizing: border-box;
  width: 100%;
  padding: var(--uiSpace10) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: 1.6;
  resize: vertical;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:focus, :disabled) {
    background: var(--uiFillStrong);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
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

@media (max-width: 780px) {
  .kanbanBoard {
    grid-template-columns: 1fr;
    overflow-y: auto;
  }

  .gridTwo,
  .gridThree {
    grid-template-columns: 1fr;
  }
}
</style>

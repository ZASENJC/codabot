<template>
  <section ref="viewRef" class="docEditorView" aria-label="在线文档编辑器">
    <!-- 无选中文档时的统一顶栏 + 空态卡片 -->
    <template v-if="!doc && !loading">
      <header class="moduleHeader">
        <div class="headerStart">
          <slot name="headerLeading" />
          <h2 class="moduleTitle">在线文档</h2>
        </div>
        <div class="headerEnd">
          <actionButton v-if="canWrite" variant="ink" size="medium" @click="emit('createFirstDoc')">
            <icon-plus :size="15" aria-hidden="true" />
            <span>新建文档</span>
          </actionButton>
          <slot name="headerTrailing" />
        </div>
      </header>

      <div class="emptyDocCard">
        <div class="emptyIconBox" aria-hidden="true">
          <icon-file-text :size="36" stroke="1.25" />
        </div>
        <h3>选择或新建一篇协作文档</h3>
        <p>支持富文本与 Markdown 双模编辑、Mermaid 流程图预览、软锁防撞与历史版本快照恢复。</p>
        <actionButton v-if="canWrite" variant="ink" size="medium" @click="emit('createFirstDoc')">
          <icon-plus :size="15" aria-hidden="true" />
          <span>新建第一篇文档</span>
        </actionButton>
      </div>
    </template>

    <template v-else-if="doc">
      <header class="moduleHeader docHeader">
        <div class="headerStart docHeaderStart">
          <slot name="headerLeading" />
          <div class="docTitleWrap">
            <input
              v-if="isEditing"
              v-model="draftTitle"
              type="text"
              class="docTitleInput"
              aria-label="文档标题"
              placeholder="无标题文档" />
            <h2 v-else class="docTitleHeading">{{ doc.title }}</h2>
            <div class="docMetaRow">
              <span class="metaChip">v{{ doc.revision }}</span>
              <span v-if="doc.docType === 'runbook'" class="metaChip accent">运维手册</span>
              <span v-else-if="doc.docType === 'report'" class="metaChip accent">调研报告</span>
              <span v-if="doc.publicConfig?.enabled && doc.publicSlug" class="metaChip info">已公开分享</span>
              <span v-if="isDirty" class="metaChip dirty">未保存</span>
              <span class="metaText">更新于 {{ formatTime(doc.updatedAt) }} · {{ doc.updatedBy || "本地" }}</span>
            </div>
          </div>
        </div>

        <div class="headerEnd docActionGroup">
          <div class="utilityIcons">
            <button
              type="button"
              class="ghostToolBtn"
              :class="{ active: showOutline }"
              :aria-pressed="showOutline"
              aria-label="目录大纲"
              title="目录大纲"
              @click="showOutline = !showOutline">
              <icon-list-tree :size="16" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="ghostToolBtn"
              aria-label="历史快照"
              title="历史版本快照"
              @click="openHistory">
              <icon-history :size="16" aria-hidden="true" />
            </button>
            <button
              v-if="isDesktop && canWrite"
              type="button"
              class="ghostToolBtn"
              :disabled="docxBusy"
              aria-label="导入 Word 文档"
              title="导入 Word (.docx)"
              @click="triggerDocxImport">
              <icon-upload :size="16" aria-hidden="true" />
            </button>
            <button
              v-if="isDesktop"
              type="button"
              class="ghostToolBtn"
              :disabled="docxBusy"
              aria-label="导出为 Word 文档"
              title="导出 Word (.docx)"
              @click="exportCurrentAsDocx">
              <icon-download :size="16" aria-hidden="true" />
            </button>
            <button
              v-if="isDesktop"
              type="button"
              class="ghostToolBtn"
              :disabled="docxBusy"
              aria-label="导出为 PDF 文档"
              title="导出 PDF (.pdf)"
              @click="exportCurrentAsPdf">
              <icon-file-type-pdf :size="16" aria-hidden="true" />
            </button>
            <button
              v-if="isDesktop"
              type="button"
              class="ghostToolBtn"
              :disabled="docxBusy"
              aria-label="导出为 PPT 演示文稿"
              title="导出 PPT (.pptx)"
              @click="exportCurrentAsPptx">
              <icon-presentation :size="16" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="ghostToolBtn"
              aria-label="公开分享"
              title="公开只读分享"
              @click="openShare">
              <icon-share :size="16" aria-hidden="true" />
            </button>
            <button
              v-if="canWrite"
              type="button"
              class="ghostToolBtn danger"
              aria-label="删除文档"
              title="删除文档"
              @click="confirmDeleteDoc">
              <icon-trash :size="16" aria-hidden="true" />
            </button>
          </div>

          <template v-if="!isEditing">
            <actionButton
              v-if="canWrite"
              variant="ink"
              size="medium"
              :loading="locking"
              @click="enterEditMode(false)">
              <icon-edit :size="15" aria-hidden="true" />
              <span>{{ locking ? "锁定中…" : "编辑" }}</span>
            </actionButton>
          </template>
          <template v-else>
            <actionButton variant="secondary" size="medium" @click="sourceMode = !sourceMode">
              <icon-code :size="15" aria-hidden="true" />
              <span>{{ sourceMode ? "富文本" : "Markdown" }}</span>
            </actionButton>
            <actionButton variant="secondary" size="medium" :disabled="saving || restoring" @click="exitEditMode">退出</actionButton>
            <actionButton
              variant="ink"
              size="medium"
              :loading="saving"
              :disabled="restoring || !draftTitle.trim()"
              @click="saveCurrent">
              <icon-device-floppy :size="15" aria-hidden="true" />
              <span>保存</span>
            </actionButton>
          </template>

          <slot name="headerTrailing" />
        </div>
      </header>

      <!-- 软锁占用提示条 -->
      <div v-if="foreignLock" class="lockNotice" role="status">
        <div class="lockInfo">
          <icon-lock :size="15" aria-hidden="true" />
          <span>
            <strong>{{ foreignLock.holderName }}</strong> 正在编辑此文档（{{ formatRelative(foreignLock.acquiredAt) }} 活跃）
          </span>
        </div>
        <div class="lockActions">
          <actionButton variant="secondary" size="small" @click="reloadDoc">
            <icon-refresh :size="14" aria-hidden="true" />
            <span>刷新最新</span>
          </actionButton>
          <actionButton v-if="canWrite" variant="danger" size="small" @click="forceTakeoverLock">
            <icon-lock :size="14" aria-hidden="true" />
            <span>强制接管</span>
          </actionButton>
        </div>
      </div>

      <!-- 编辑工具栏 -->
      <div v-if="isEditing && !sourceMode" class="editorToolbar" role="toolbar" aria-label="文档格式工具">
        <button type="button" class="toolBtn" title="一级标题" @mousedown.prevent @click="runCmd('h1')">H1</button>
        <button type="button" class="toolBtn" title="二级标题" @mousedown.prevent @click="runCmd('h2')">H2</button>
        <button type="button" class="toolBtn" title="三级标题" @mousedown.prevent @click="runCmd('h3')">H3</button>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolBtn" title="加粗" @mousedown.prevent @click="runCmd('bold')"><icon-bold :size="15" /></button>
        <button type="button" class="toolBtn" title="斜体" @mousedown.prevent @click="runCmd('italic')"><icon-italic :size="15" /></button>
        <button type="button" class="toolBtn" title="高亮" @mousedown.prevent @click="runCmd('highlight')"><icon-highlight :size="15" /></button>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolBtn" title="无序列表" @mousedown.prevent @click="runCmd('bullet')"><icon-list :size="15" /></button>
        <button type="button" class="toolBtn" title="有序列表" @mousedown.prevent @click="runCmd('ordered')"><icon-list-numbers :size="15" /></button>
        <button type="button" class="toolBtn" title="任务列表" @mousedown.prevent @click="runCmd('task')"><icon-checkbox :size="15" /></button>
        <button type="button" class="toolBtn" title="引用块" @mousedown.prevent @click="runCmd('quote')"><icon-quote :size="15" /></button>
        <button type="button" class="toolBtn" title="代码块" @mousedown.prevent @click="runCmd('code')"><icon-code :size="15" /></button>
        <button type="button" class="toolBtn" title="插入表格" @mousedown.prevent @click="runCmd('table')"><icon-table :size="15" /></button>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolChipBtn" @mousedown.prevent @click="insertMermaidTemplate('flowchart')">
          <icon-git-fork :size="14" aria-hidden="true" />
          <span>Mermaid</span>
        </button>
        <button type="button" class="toolChipBtn" @mousedown.prevent @click="triggerImageUpload">
          <icon-photo-plus :size="14" aria-hidden="true" />
          <span>图片</span>
        </button>
        <button type="button" class="toolChipBtn" @mousedown.prevent @click="todoPickerVisible = true">
          <icon-link :size="14" aria-hidden="true" />
          <span>@todo</span>
        </button>
        <button type="button" class="toolChipBtn" :class="{ active: slashOpen }" @mousedown.prevent @click="slashOpen = !slashOpen">
          <span>/ 块菜单</span>
        </button>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolBtn" title="撤销" @mousedown.prevent @click="runCmd('undo')"><icon-arrow-back-up :size="15" /></button>
        <button type="button" class="toolBtn" title="重做" @mousedown.prevent @click="runCmd('redo')"><icon-arrow-forward-up :size="15" /></button>
      </div>

      <!-- 隐藏的图片上传输入与 Word 导入输入 -->
      <input
        ref="imageInputRef"
        type="file"
        accept="image/png,image/jpeg,image/webp,image/gif"
        class="hiddenInput"
        @change="onImageFilePicked" />
      <input
        ref="docxInputRef"
        type="file"
        accept=".docx,application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        class="hiddenInput"
        @change="onDocxFilePicked" />

      <div class="docBodyWorkspace" :class="{ withOutline: showOutline }">
        <div class="docMainColumn">
          <!-- / 快捷块插入菜单 -->
          <div v-if="isEditing && slashOpen" class="slashMenu" role="menu" aria-label="快捷插入块">
            <button
              v-for="item in slashItems"
              :key="item.id"
              type="button"
              role="menuitem"
              class="slashItem"
              @click="applySlashItem(item.id)">
              <span class="slashLabel">{{ item.label }}</span>
              <span class="slashHint">{{ item.hint }}</span>
            </button>
          </div>

          <template v-if="isEditing">
            <textarea
              v-if="sourceMode"
              v-model="draftMd"
              class="markdownSourceArea"
              spellcheck="false"
              aria-label="编辑 Markdown 源码" />
            <div v-else class="tiptapSurface">
              <div class="readingMeasure">
                <editor-content v-if="editor" :editor="editor" class="tiptapContent" />
              </div>
            </div>
          </template>

          <!-- 只读阅读态：居中限宽阅读列 + @todo 链接与内联 Mermaid SVG -->
          <article v-else class="readSurface" @click="onReadArticleClick">
            <div class="readingMeasure">
              <template v-for="(seg, idx) in readSegments" :key="idx">
                <div v-if="seg.kind === 'html'" class="proseContent" v-html="seg.html" />
                <mermaidBlock v-else :code="seg.code" />
              </template>
            </div>
          </article>

          <!-- 编辑态实时 Mermaid 图表预览区 -->
          <div v-if="isEditing && mermaidBlocks.length" class="liveMermaidStrip">
            <h3 class="stripTitle">Mermaid 实时图表预览（{{ mermaidBlocks.length }}）</h3>
            <mermaidBlock v-for="(code, idx) in mermaidBlocks" :key="idx" :code="code" />
          </div>
        </div>

        <aside v-if="showOutline" class="outlineRail" aria-label="文档大纲">
          <h3 class="outlineTitle">目录大纲</h3>
          <ul v-if="outlineHeadings.length" class="outlineList">
            <li
              v-for="(h, idx) in outlineHeadings"
              :key="idx"
              class="outlineItem"
              :style="{ paddingLeft: `${(h.level - 1) * 12 + 8}px` }"
              @click="scrollToHeading(h.text)">
              {{ h.text }}
            </li>
          </ul>
          <p v-else class="outlineEmpty">添加标题（H1–H3）后将自动生成大纲</p>
        </aside>
      </div>
    </template>

    <!-- 409 版本冲突双栏合并弹窗 -->
    <docConflictModal
      v-if="conflictLatest"
      v-model="conflictModalVisible"
      :latest="conflictLatest"
      :localTitle="draftTitle"
      :localMd="draftMd"
      :busy="saving"
      @resolve="handleConflictResolve" />

    <!-- 文档附件原生只读预览弹窗 -->
    <attachmentPreviewModal
      v-model="attachmentPreviewVisible"
      :workspaceId="attachmentPreviewTarget.workspaceId || workspaceId"
      :attachmentId="attachmentPreviewTarget.attachmentId"
      :fileName="attachmentPreviewTarget.fileName" />

    <!-- 历史版本快照抽屉弹窗 -->
    <collabModal v-model="historyVisible" title="历史版本快照" width="840px" wide>
      <div class="historyBody">
        <div v-if="revisionsLoading" class="historyEmpty">正在加载历史快照…</div>
        <div v-else-if="!revisions.length" class="historyEmpty">当前文档暂无历史版本记录</div>
        <div v-else class="historyGrid">
          <ul class="revList">
            <li
              v-for="rev in revisions"
              :key="rev.id"
              class="revItem"
              :class="{ active: selectedRevision?.id === rev.id }"
              @click="selectedRevision = rev">
              <div class="revTop">
                <strong>v{{ rev.revision }}</strong>
                <span>{{ formatTime(rev.createdAt) }}</span>
              </div>
              <div class="revSub">{{ rev.changeSummary || rev.title }}</div>
              <div class="revAuthor">{{ rev.authorName || rev.authorId }}</div>
            </li>
          </ul>
          <div v-if="selectedRevision" class="revDetail">
            <header class="revDetailHead">
              <div class="revDetailTitle">
                <strong>v{{ selectedRevision.revision }} · {{ selectedRevision.title }}</strong>
                <span class="revTime">对比当前 v{{ doc?.revision }}</span>
              </div>
              <actionButton
                v-if="canWrite"
                variant="ink"
                size="small"
                :loading="restoring"
                :disabled="saving"
                @click="restoreSelectedRevision">
                <icon-restore :size="14" aria-hidden="true" />
                <span>恢复为此版本</span>
              </actionButton>
            </header>
            <div class="revDiffLines">
              <div
                v-for="(line, idx) in revisionDiff"
                :key="idx"
                class="diffRow"
                :class="line.kind">
                <span class="linePrefix">{{ line.kind === "del" ? "-" : line.kind === "add" ? "+" : " " }}</span>
                <code>{{ line.text }}</code>
              </div>
            </div>
          </div>
        </div>
      </div>
    </collabModal>

    <!-- 公开分享设置弹窗 -->
    <collabModal v-model="shareVisible" title="公开只读分享设置" width="480px">
      <div v-if="workspaceMode !== 'online'" class="shareOfflineCard">
        <icon-cloud-off :size="20" aria-hidden="true" />
        <p>当前为离线本地协作空间。连接或部署在线 Cloudflare Worker 后，可为单篇文档开启公网只读链接 <code>/p/&lt;slug&gt;</code>、设置访问密码与有效期。</p>
      </div>
      <form v-else class="shareForm" @submit.prevent="saveShareConfig">
        <label class="switchRow">
          <input v-model="shareForm.enabled" type="checkbox" />
          <span>开启公网只读分享（/p/slug）</span>
        </label>
        <div class="fieldGroup">
          <label class="fieldLabel" for="shareSlug">自定义短链标识 (Slug)</label>
          <input
            id="shareSlug"
            v-model="shareForm.publicSlug"
            type="text"
            class="textInput mono"
            placeholder="例如：api-runbook-v1"
            :disabled="!shareForm.enabled || readOnly" />
        </div>
        <div v-if="shareUrl" class="shareUrlBox">
          <span class="shareUrlText">{{ shareUrl }}</span>
          <actionButton variant="secondary" size="small" @click="copyShareUrl">
            <icon-copy :size="14" aria-hidden="true" />
            <span>复制</span>
          </actionButton>
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel" for="sharePass">访问密码（留空则保持当前设置）</label>
          <input
            id="sharePass"
            v-model="shareForm.password"
            type="password"
            class="textInput"
            placeholder="输入新密码以启用或修改保护"
            :disabled="!shareForm.enabled || readOnly" />
          <label v-if="doc?.publicConfig?.passwordProtected" class="switchRow">
            <input v-model="shareForm.clearPassword" type="checkbox" :disabled="readOnly" />
            <span>清除现有访问密码</span>
          </label>
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel" for="shareExpires">过期时间（可选）</label>
          <input
            id="shareExpires"
            v-model="shareForm.expiresDate"
            type="datetime-local"
            class="textInput"
            :disabled="!shareForm.enabled || readOnly" />
        </div>
        <label class="switchRow">
          <input v-model="shareForm.noindex" type="checkbox" :disabled="!shareForm.enabled || readOnly" />
          <span>禁止搜索引擎收录（noindex）</span>
        </label>
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" @click="shareVisible = false">取消</actionButton>
          <actionButton v-if="canWrite" nativeType="submit" variant="ink" size="medium" :loading="shareSaving">
            保存分享配置
          </actionButton>
        </div>
      </form>
    </collabModal>

    <!-- 引用 @todo 弹窗 -->
    <collabModal v-model="todoPickerVisible" title="引用关联 TODO 便签" width="440px">
      <div class="todoPickerList">
        <p v-if="!todos.length" class="pickerEmpty">当前空间暂无 TODO 便签</p>
        <button
          v-for="item in todos"
          :key="item.id"
          type="button"
          class="pickerItem"
          @click="insertTodoMention(item)">
          <span class="pickerTitle">{{ item.title }}</span>
          <span class="pickerMeta">{{ item.status }} · {{ item.priority }}</span>
        </button>
      </div>
    </collabModal>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { Editor, EditorContent } from "@tiptap/vue-3";
import { StarterKit } from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";
import { TaskItem, TaskList } from "@tiptap/extension-list";
import { TableKit } from "@tiptap/extension-table";
import { Image } from "@tiptap/extension-image";
import { Highlight } from "@tiptap/extension-highlight";
import { Superscript } from "@tiptap/extension-superscript";
import { Subscript } from "@tiptap/extension-subscript";
import { TextAlign } from "@tiptap/extension-text-align";
import { FindAndReplace } from "@tiptap/extension-find-and-replace";
import DOMPurify from "dompurify";
import { marked } from "marked";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconBold,
  IconCheckbox,
  IconCloudOff,
  IconCode,
  IconCopy,
  IconDeviceFloppy,
  IconDownload,
  IconEdit,
  IconFileText,
  IconFileTypePdf,
  IconGitFork,
  IconHighlight,
  IconHistory,
  IconItalic,
  IconLink,
  IconList,
  IconListNumbers,
  IconListTree,
  IconLock,
  IconPhotoPlus,
  IconPlus,
  IconPresentation,
  IconQuote,
  IconRefresh,
  IconRestore,
  IconShare,
  IconTable,
  IconTrash,
  IconUpload,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import attachmentPreviewModal from "./attachmentPreviewModal.vue";
import collabModal from "./collabModal.vue";
import docConflictModal from "./docConflictModal.vue";
import mermaidBlock from "./mermaidBlock.vue";
import { computeLineDiff } from "./diffUtils";
import {
  attachmentReadUrl,
  createDoc,
  deleteDoc,
  exportMarkdownAsDocx,
  exportMarkdownAsPdf,
  exportMarkdownAsPptx,
  fileToBase64,
  formatWorkspaceError,
  getDoc,
  importDocxAsMarkdown,
  isCasConflictError,
  listDocRevisions,
  lockDoc,
  restoreDocRevision,
  saveDoc,
  shareDoc,
  unlockDoc,
  uploadAttachment,
  type WorkspaceDocLock,
  type WorkspaceDocRevision,
  type WorkspaceDocument,
  type WorkspaceMode,
  type WorkspaceRole,
  type WorkspaceSpace,
  type WorkspaceTodo,
} from "./api";

const props = defineProps<{
  workspaceId: string;
  workspaceMode: WorkspaceMode;
  workerOrigin?: string;
  r2Enabled: boolean;
  role: WorkspaceRole;
  readOnly: boolean;
  docId?: string;
  spaces: WorkspaceSpace[];
  todos: WorkspaceTodo[];
}>();

const emit = defineEmits<{
  updated: [doc: WorkspaceDocument];
  created: [doc: WorkspaceDocument];
  deleted: [docId: string];
  openTodo: [todoId: string];
  openDoc: [docId: string];
  createFirstDoc: [];
}>();

const { confirmDialog, isDesktop, saveFile, toast, writeClipboardText, pane, components: { actionButton } } = useHost();

const doc = ref<WorkspaceDocument | null>(null);
const loading = ref(false);
const isEditing = ref(false);
const sourceMode = ref(false);
const showOutline = ref(false);
const slashOpen = ref(false);

const draftTitle = ref("");
const draftMd = ref("");
const saving = ref(false);
const locking = ref(false);
const heldLock = ref<WorkspaceDocLock | null>(null);
let lockRenewalTimer: ReturnType<typeof setInterval> | undefined;

const conflictModalVisible = ref(false);
const conflictLatest = ref<WorkspaceDocument | null>(null);

const historyVisible = ref(false);
const attachmentPreviewVisible = ref(false);
const attachmentPreviewTarget = ref({ workspaceId: "", attachmentId: "", fileName: "" });
const revisionsLoading = ref(false);
const revisions = ref<WorkspaceDocRevision[]>([]);
const selectedRevision = ref<WorkspaceDocRevision | null>(null);
const restoring = ref(false);

const shareVisible = ref(false);
const shareSaving = ref(false);
const shareForm = reactive({
  enabled: false,
  publicSlug: "",
  password: "",
  clearPassword: false,
  expiresDate: "",
  noindex: false,
});

const todoPickerVisible = ref(false);
const imageInputRef = ref<HTMLInputElement>();
const docxInputRef = ref<HTMLInputElement>();
const docxBusy = ref(false);

const editor = shallowRef<Editor>();

const canWrite = computed(() => !props.readOnly && props.role !== "viewer");
let editSeq = 0;
const richDirty = ref(false);
watch([draftTitle, draftMd], () => { editSeq++; }, { flush: "sync" });
const isDirty = computed(() => {
  if (!doc.value || !isEditing.value) return false;
  return richDirty.value || draftTitle.value !== doc.value.title || draftMd.value !== doc.value.contentMd;
});

function hasUnsavedChanges() {
  // 例如发出 V2 后又改回原版，此时与旧基线相同，V2 回执后却仍需再保存。
  return isDirty.value || saving.value || conflictModalVisible.value;
}

const foreignLock = computed<WorkspaceDocLock | null>(() => {
  const lock = doc.value?.lock;
  if (!lock || heldLock.value) return null;
  if (lock.expiresAt && lock.expiresAt < Date.now()) return null;
  return lock;
});

const slashItems = [
  { id: "h1", label: "一级标题", hint: "# H1" },
  { id: "h2", label: "二级标题", hint: "## H2" },
  { id: "h3", label: "三级标题", hint: "### H3" },
  { id: "task", label: "任务清单", hint: "- [ ]" },
  { id: "table", label: "表格块", hint: "3×3 表格" },
  { id: "code", label: "代码块", hint: "```" },
  { id: "mermaidFlow", label: "Mermaid 流程图", hint: "flowchart" },
  { id: "mermaidSeq", label: "Mermaid 时序图", hint: "sequence" },
  { id: "image", label: "上传图片附件", hint: "Image" },
  { id: "todo", label: "引用 @todo 便签", hint: "@todo" },
] as const;

const outlineHeadings = computed(() => {
  const source = isEditing.value ? draftMd.value : (doc.value?.contentMd || "");
  const headings: { level: number; text: string }[] = [];
  for (const line of source.split("\n")) {
    const m = line.match(/^(#{1,3})\s+(.+)$/);
    if (m) headings.push({ level: m[1]!.length, text: m[2]!.trim() });
  }
  return headings;
});

const mermaidBlocks = computed(() => {
  const source = isEditing.value ? draftMd.value : (doc.value?.contentMd || "");
  const blocks: string[] = [];
  const re = /```mermaid[ \t]*\r?\n([\s\S]*?)```/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(source)) !== null) {
    if (match[1]?.trim()) blocks.push(match[1].trim());
  }
  return blocks;
});

const readSegments = computed(() => {
  const source = doc.value?.contentMd || "";
  const segments: ({ kind: "html"; html: string } | { kind: "mermaid"; code: string })[] = [];
  const re = /```mermaid[ \t]*\r?\n([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  const pushMarkdown = (mdChunk: string) => {
    if (!mdChunk.trim()) return;
    const rawHtml = marked.parse(mdChunk, { async: false, gfm: true }) as string;
    segments.push({ kind: "html", html: DOMPurify.sanitize(rawHtml) });
  };
  while ((match = re.exec(source)) !== null) {
    pushMarkdown(source.slice(lastIndex, match.index));
    segments.push({ kind: "mermaid", code: match[1]!.trim() });
    lastIndex = match.index + match[0].length;
  }
  pushMarkdown(source.slice(lastIndex));
  if (!segments.length) segments.push({ kind: "html", html: "<p>暂无正文内容</p>" });
  return segments;
});

const revisionDiff = computed(() => {
  if (!selectedRevision.value || !doc.value) return [];
  return computeLineDiff(selectedRevision.value.contentMd || "", doc.value.contentMd || "");
});

const shareUrl = computed(() => {
  if (!props.workerOrigin || !shareForm.publicSlug.trim()) return "";
  return `${props.workerOrigin.replace(/\/+$/, "")}/p/${encodeURIComponent(shareForm.publicSlug.trim())}`;
});

function destroyEditor() {
  editor.value?.destroy();
  editor.value = undefined;
}

function rebuildEditor() {
  destroyEditor();
  if (!isEditing.value || sourceMode.value || !doc.value) return;
  const initialHtml = DOMPurify.sanitize(marked.parse(draftMd.value || "", { async: false, gfm: true }) as string);
  editor.value = new Editor({
    extensions: [
      StarterKit.configure({ link: { openOnClick: false } }),
      Markdown.configure({ markedOptions: { gfm: true } }),
      TaskList,
      TaskItem.configure({ nested: true }),
      TableKit,
      Image.configure({ inline: false }),
      Highlight,
      Superscript,
      Subscript,
      TextAlign.configure({ types: ["heading", "paragraph"] }),
      FindAndReplace,
    ],
    content: initialHtml,
    editable: !props.readOnly,
    editorProps: {
      attributes: {
        class: "collabProseMirror",
        "aria-label": "协作文档富文本编辑器",
      },
      handleKeyDown(_view, event) {
        if (event.key === "/") {
          const selection = editor.value?.state.selection;
          if (selection) {
            const { $from } = selection;
            const before = $from.parent.textContent.slice(0, $from.parentOffset);
            if (!before || before.endsWith(" ")) {
              slashOpen.value = true;
            }
          }
        } else if (event.key === "Escape" && slashOpen.value) {
          slashOpen.value = false;
          return true;
        }
        return false;
      },
    },
    onUpdate({ editor: current }) {
      if (sourceMode.value) return;
      // 仅修改富文本格式时，序列化出的 Markdown 也可能完全相同。
      editSeq++;
      richDirty.value = true;
      try {
        draftMd.value = current.markdown?.serialize(current.getJSON()) ?? current.getText();
      } catch {
        draftMd.value = current.getText();
      }
    },
  });
}

watch([isEditing, sourceMode], () => rebuildEditor());

let disposed = false;
async function loadDocument(targetDocId?: string) {
  await releaseLockIfHeld();
  if (disposed) return;
  isEditing.value = false;
  sourceMode.value = false;
  slashOpen.value = false;
  destroyEditor();
  if (!targetDocId || !props.workspaceId) {
    doc.value = null;
    return;
  }
  loading.value = true;
  try {
    const res = await getDoc({ workspaceId: props.workspaceId, docId: targetDocId });
    if (disposed) return;
    doc.value = res.doc;
    draftTitle.value = res.doc.title;
    draftMd.value = res.doc.contentMd;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载文档失败"));
  } finally {
    loading.value = false;
  }
}

watch(() => [props.workspaceId, props.docId] as const, ([, id]) => {
  void loadDocument(id);
}, { immediate: true });

async function reloadDoc() {
  if (loading.value || locking.value) return;
  if (hasUnsavedChanges() || restoring.value) return toast.warning("请先保存当前修改或退出编辑");
  if (doc.value) await loadDocument(doc.value.id);
}

function stopRenewalTimer() {
  if (lockRenewalTimer) {
    clearInterval(lockRenewalTimer);
    lockRenewalTimer = undefined;
  }
}

function releaseLockIfHeld() {
  stopRenewalTimer();
  const lock = heldLock.value;
  heldLock.value = null;
  if (!lock) return;
  if (doc.value?.lock?.acquiredAt === lock.acquiredAt) doc.value.lock = null;
  return releaseLock(lock);
}

async function releaseLock({ docId, acquiredAt }: WorkspaceDocLock) {
  try {
    await unlockDoc({ workspaceId: props.workspaceId, docId, acquiredAt });
  } catch {
    // 锁释放失败不阻断退出流程。
  }
}

function startLockRenewal({ docId, acquiredAt }: WorkspaceDocLock) {
  stopRenewalTimer();
  lockRenewalTimer = setInterval(() => {
    if (heldLock.value?.acquiredAt !== acquiredAt || doc.value?.id !== docId) return;
    void lockDoc({ workspaceId: props.workspaceId, docId, acquiredAt }).then(({ lock }) => {
      if (heldLock.value?.acquiredAt === acquiredAt) heldLock.value = lock;
    }).catch(() => {
      if (disposed || heldLock.value?.acquiredAt !== acquiredAt) return;
      stopRenewalTimer();
      toast.warning("未能续期编辑锁。草稿仍保留，保存时将核对版本。请确认网络与协作服务版本。");
    });
  }, 25_000);
}

async function enterEditMode(force = false) {
  if (disposed || !doc.value || !canWrite.value || loading.value || locking.value || isEditing.value || restoring.value) return;
  const targetId = doc.value.id;
  locking.value = true;
  try {
    // 刷新最新文档以避免在旧快照上开始编辑。
    const latestRes = await getDoc({ workspaceId: props.workspaceId, docId: targetId });
    if (disposed) return;
    doc.value = latestRes.doc;
    draftTitle.value = latestRes.doc.title;
    draftMd.value = latestRes.doc.contentMd;

    if (props.workspaceMode === "online") {
      const { lock } = await lockDoc({ workspaceId: props.workspaceId, docId: targetId, ...(force ? { force: true } : {}) });
      if (disposed) return releaseLock(lock);
      doc.value = { ...doc.value, lock };
      heldLock.value = lock;
      startLockRenewal(lock);
    }
    richDirty.value = false;
    isEditing.value = true;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "无法进入编辑状态，可能被其他成员锁定"));
  } finally {
    locking.value = false;
  }
}

async function forceTakeoverLock() {
  const ok = await confirmDialog.confirm(
    `确认强制接管「${foreignLock.value?.holderName || "其他成员"}」的编辑锁吗？若对方仍有未保存内容，保存时将触发版本冲突对比。`,
    "强制接管编辑",
    { confirmButtonText: "接管编辑", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (ok) await enterEditMode(true);
}

async function confirmDiscardIfDirty() {
  const seq = editSeq;
  if (hasUnsavedChanges()) {
    const leave = await confirmDialog.confirm("当前文档有未保存的改动，是否放弃修改并继续？", "放弃未保存修改", {
      confirmButtonText: "放弃修改",
      cancelButtonText: "继续编辑",
      type: "warning",
    }).then(() => true, () => false);
    if (!leave) return false;
  }
  return !disposed && seq === editSeq;
}

async function exitEditMode() {
  if (!await confirmDiscardIfDirty() || saving.value || restoring.value) return;
  void releaseLockIfHeld();
  isEditing.value = false;
  sourceMode.value = false;
  slashOpen.value = false;
  destroyEditor();
  if (doc.value) {
    draftTitle.value = doc.value.title;
    draftMd.value = doc.value.contentMd;
  }
}

// 请求在途时仍允许输入。只推进已保存基线，不用旧回执覆盖后续编辑。
function captureDraft() {
  const seq = editSeq;
  const current = doc.value;
  return (saved: WorkspaceDocument) => {
    if (disposed || current !== doc.value || saved.id !== current?.id) return false;
    const unchanged = seq === editSeq;
    doc.value = saved;
    if (unchanged) {
      richDirty.value = false;
      draftTitle.value = saved.title;
      draftMd.value = saved.contentMd;
    }
    emit("updated", saved);
    if (!unchanged) toast.info(`已保存 v${saved.revision}，后续修改仍在草稿中，请再次保存`);
    return unchanged;
  };
}

function latestConflict(err: unknown) {
  if (!isCasConflictError<WorkspaceDocument>(err)) return null;
  const latest = err.latest;
  if (!latest || !doc.value || latest.id !== doc.value.id || latest.spaceId !== doc.value.spaceId
      || !Number.isSafeInteger(latest.revision) || latest.revision < 1
      || typeof latest.title !== "string" || typeof latest.contentMd !== "string") return null;
  return latest;
}

async function saveCurrent(): Promise<boolean> {
  if (!doc.value || !isEditing.value || !canWrite.value || saving.value || restoring.value || conflictModalVisible.value || !draftTitle.value.trim()) return false;
  const accept = captureDraft();
  saving.value = true;
  try {
    const { doc: saved } = await saveDoc({
      workspaceId: props.workspaceId,
      docId: doc.value.id,
      expectedRevision: doc.value.revision,
      title: draftTitle.value.trim(),
      contentMd: draftMd.value,
      contentJson: editor.value ? (editor.value.getJSON() as Record<string, unknown>) : {},
    });
    if (!accept(saved)) return false;
    toast.success(`已保存（v${saved.revision}）`);
    return true;
  } catch (err) {
    if (disposed) return false;
    const latest = latestConflict(err);
    if (latest) {
      conflictLatest.value = latest;
      conflictModalVisible.value = true;
      return false;
    }
    toast.error(formatWorkspaceError(err, "保存文档失败"));
    return false;
  } finally {
    saving.value = false;
  }
}

async function handleConflictResolve(payload: { action: "merge" | "saveCopy" | "loadRemote"; title?: string; contentMd?: string }) {
  if (!doc.value || !conflictLatest.value || saving.value || restoring.value) return;
  if (payload.action === "loadRemote") {
    richDirty.value = false;
    doc.value = conflictLatest.value;
    draftTitle.value = conflictLatest.value.title;
    draftMd.value = conflictLatest.value.contentMd;
    conflictModalVisible.value = false;
    conflictLatest.value = null;
    rebuildEditor();
    emit("updated", doc.value);
    toast.info(`已加载远端最新版本 v${doc.value.revision}`);
    return;
  }
  saving.value = true;
  try {
    if (payload.action === "saveCopy") {
      const { doc: copyDoc } = await createDoc({
        workspaceId: props.workspaceId,
        spaceId: doc.value.spaceId,
        parentId: doc.value.parentId,
        docType: doc.value.docType,
        title: `${payload.title || draftTitle.value} (冲突副本)`,
        contentMd: payload.contentMd ?? draftMd.value,
      });
      if (disposed) return;
      conflictModalVisible.value = false;
      conflictLatest.value = null;
      saving.value = false;
      emit("created", copyDoc);
      toast.success(`已另存为新文档「${copyDoc.title}」`);
      return;
    }
    const accept = captureDraft();
    const { doc: mergedDoc } = await saveDoc({
      workspaceId: props.workspaceId,
      docId: doc.value.id,
      expectedRevision: conflictLatest.value.revision,
      title: payload.title || draftTitle.value,
      contentMd: payload.contentMd ?? draftMd.value,
      contentJson: {},
    });
    conflictModalVisible.value = false;
    conflictLatest.value = null;
    if (!accept(mergedDoc)) return;
    rebuildEditor();
    toast.success(`已合并保存为 v${mergedDoc.revision}`);
  } catch (err) {
    if (disposed) return;
    const latest = latestConflict(err);
    if (latest) {
      conflictLatest.value = latest;
      toast.warning("远端再次更新，已保留合并稿，请核对最新版本后再保存");
    } else {
      toast.error(formatWorkspaceError(err, "冲突处理失败"));
    }
  } finally {
    saving.value = false;
  }
}

async function confirmDeleteDoc() {
  if (!doc.value || !canWrite.value || saving.value || restoring.value || locking.value || loading.value) return;
  if (isEditing.value) return toast.warning("请先退出编辑，再删除文档");
  const target = doc.value;
  const ok = await confirmDialog.confirm(`确定删除文档「${target.title}」吗？`, "删除文档", {
    confirmButtonText: "确认删除",
    cancelButtonText: "取消",
    type: "warning",
  }).then(() => true, () => false);
  if (!ok || disposed || isEditing.value || locking.value || doc.value !== target) return;
  loading.value = true;
  try {
    await deleteDoc({
      workspaceId: props.workspaceId,
      docId: target.id,
      expectedRevision: target.revision,
    });
    toast.success("文档已删除");
    emit("deleted", target.id);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "删除文档失败"));
  } finally {
    loading.value = false;
  }
}

function runCmd(cmd: string) {
  const ed = editor.value;
  if (!ed) return;
  const chain = ed.chain().focus();
  if (cmd === "h1") chain.toggleHeading({ level: 1 }).run();
  else if (cmd === "h2") chain.toggleHeading({ level: 2 }).run();
  else if (cmd === "h3") chain.toggleHeading({ level: 3 }).run();
  else if (cmd === "bold") chain.toggleBold().run();
  else if (cmd === "italic") chain.toggleItalic().run();
  else if (cmd === "highlight") chain.toggleHighlight().run();
  else if (cmd === "bullet") chain.toggleBulletList().run();
  else if (cmd === "ordered") chain.toggleOrderedList().run();
  else if (cmd === "task") chain.toggleTaskList().run();
  else if (cmd === "quote") chain.toggleBlockquote().run();
  else if (cmd === "code") chain.toggleCodeBlock().run();
  else if (cmd === "table") chain.insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run();
  else if (cmd === "undo") chain.undo().run();
  else if (cmd === "redo") chain.redo().run();
}

function insertMermaidTemplate(kind: "flowchart" | "sequence") {
  const snippet = kind === "flowchart"
    ? "```mermaid\nflowchart LR\n  A[请求入口] --> B{鉴权校验}\n  B -->|通过| C[处理业务]\n  B -->|拒绝| D[返回 403]\n```"
    : "```mermaid\nsequenceDiagram\n  User->>Worker: POST /api/v1/docs\n  Worker->>D1: CAS UPDATE revision + 1\n  D1-->>Worker: Updated Row\n  Worker-->>User: 200 OK\n```";
  if (sourceMode.value || !editor.value) {
    draftMd.value = `${draftMd.value.trimEnd()}\n\n${snippet}\n`;
  } else {
    editor.value.chain().focus().insertContent({
      type: "codeBlock",
      attrs: { language: "mermaid" },
      content: [{ type: "text", text: snippet.replace(/^```mermaid\n|\n```$/g, "") }],
    }).run();
  }
}

function triggerImageUpload() {
  if (props.workspaceMode === "online" && !props.r2Enabled) {
    toast.warning("当前在线 Worker 未开通 R2 存储，处于纯文本模式，暂不支持上传图片附件");
    return;
  }
  imageInputRef.value?.click();
}

async function onImageFilePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || !doc.value || !isEditing.value) return;
  const selectedEditor = editor.value;
  try {
    const dataBase64 = await fileToBase64(file);
    const { attachment } = await uploadAttachment({
      workspaceId: props.workspaceId,
      spaceId: doc.value.spaceId,
      ownerType: "doc",
      ownerId: doc.value.id,
      fileName: file.name,
      mime: file.type || "image/png",
      dataBase64,
    });
    if (disposed || !isEditing.value || selectedEditor !== editor.value) return;
    const url = attachmentReadUrl(props.workspaceId, attachment.id);
    if (sourceMode.value || !editor.value) {
      draftMd.value = `${draftMd.value.trimEnd()}\n\n![${attachment.fileName}](${url})\n`;
    } else {
      editor.value.chain().focus().setImage({ src: url, alt: attachment.fileName }).run();
    }
    toast.success("图片已上传并插入文档");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "上传图片失败"));
  }
}

function triggerDocxImport() {
  if (!isDesktop || !canWrite.value || docxBusy.value || !doc.value) return;
  docxInputRef.value?.click();
}

async function onDocxFilePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || !doc.value || docxBusy.value) return;
  if (!file.name.toLowerCase().endsWith(".docx")) {
    toast.warning("仅支持导入标准 .docx 文件");
    return;
  }
  if (file.size > 20 * 1024 * 1024) {
    toast.warning("导入的 Word 文件不能超过 20 MB");
    return;
  }
  docxBusy.value = true;
  try {
    // 先进入编辑态拿写锁，并在已有正文时先让用户确认，避免未确认或加锁失败产生孤儿图片附件
    if (!isEditing.value) {
      await enterEditMode(false);
    }
    if (!isEditing.value) return;

    const existing = draftMd.value.trim();
    if (existing) {
      const ok = await confirmDialog.confirm(
        "当前文档已有正文内容，确认将导入的 Word 内容追加到文档末尾吗？",
        "导入 Word 文档",
        { confirmButtonText: "追加导入", cancelButtonText: "取消", type: "info" },
      ).then(() => true, () => false);
      if (!ok) return;
    }

    const base64 = await fileToBase64(file);
    const imported = await importDocxAsMarkdown(base64);
    let markdown = imported.markdown || "";
    const canUploadAssets = props.workspaceMode === "local" || props.r2Enabled;
    let uploadedCount = 0;
    let skippedAssets = 0;
    for (const asset of imported.assets) {
      const placeholder = `coda-asset://${asset.assetId}`;
      if (!markdown.includes(placeholder)) continue;
      if (!canUploadAssets) {
        skippedAssets += 1;
        markdown = markdown.replaceAll(placeholder, "");
        continue;
      }
      try {
        const { attachment } = await uploadAttachment({
          workspaceId: props.workspaceId,
          spaceId: doc.value.spaceId,
          ownerType: "doc",
          ownerId: doc.value.id,
          fileName: asset.fileName || "image.png",
          mime: asset.mimeType || "image/png",
          dataBase64: asset.dataBase64,
        });
        markdown = markdown.replaceAll(placeholder, attachmentReadUrl(props.workspaceId, attachment.id));
        uploadedCount += 1;
      } catch {
        skippedAssets += 1;
        // 清理失败图片的占位协议链接，避免正文残留损坏的 coda-asset:// 引用
        markdown = markdown.replaceAll(placeholder, "");
      }
    }

    if (existing) {
      draftMd.value = `${draftMd.value.trimEnd()}\n\n${markdown}`;
    } else {
      draftMd.value = markdown;
    }
    rebuildEditor();
    const assetTip = uploadedCount > 0 ? `，已同步 ${uploadedCount} 张图片附件` : "";
    const skipTip = skippedAssets > 0 ? `（跳过 ${skippedAssets} 张未上传图片）` : "";
    toast.success(`已导入 Word 正文（${imported.blockCount} 块）${assetTip}${skipTip}，请核对后保存`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导入 Word 文档失败"));
  } finally {
    docxBusy.value = false;
  }
}

async function exportCurrentAsDocx() {
  if (!isDesktop || !doc.value || docxBusy.value) return;
  docxBusy.value = true;
  try {
    const title = (isEditing.value ? draftTitle.value : doc.value.title).trim() || "未命名文档";
    const markdown = isEditing.value ? draftMd.value : doc.value.contentMd;
    const blob = await exportMarkdownAsDocx({ title, markdown });
    const safeName = title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 80) || "document";
    const saved = await saveFile(blob, `${safeName}.docx`);
    if (saved) toast.success(`已导出 ${safeName}.docx`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出 Word 文档失败"));
  } finally {
    docxBusy.value = false;
  }
}

async function exportCurrentAsPdf() {
  if (!isDesktop || !doc.value || docxBusy.value) return;
  docxBusy.value = true;
  try {
    const title = (isEditing.value ? draftTitle.value : doc.value.title).trim() || "未命名文档";
    const markdown = isEditing.value ? draftMd.value : doc.value.contentMd;
    const blob = await exportMarkdownAsPdf({ title, markdown });
    const safeName = title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 80) || "document";
    const saved = await saveFile(blob, `${safeName}.pdf`);
    if (saved) toast.success(`已导出 ${safeName}.pdf`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出 PDF 文档失败"));
  } finally {
    docxBusy.value = false;
  }
}

async function exportCurrentAsPptx() {
  if (!isDesktop || !doc.value || docxBusy.value) return;
  docxBusy.value = true;
  try {
    const title = (isEditing.value ? draftTitle.value : doc.value.title).trim() || "未命名演示";
    const markdown = isEditing.value ? draftMd.value : doc.value.contentMd;
    const blob = await exportMarkdownAsPptx({ title, markdown });
    const safeName = title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 80) || "presentation";
    const saved = await saveFile(blob, `${safeName}.pptx`);
    if (saved) toast.success(`已导出 ${safeName}.pptx`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出 PPT 演示文稿失败"));
  } finally {
    docxBusy.value = false;
  }
}

function insertTodoMention(item: WorkspaceTodo) {
  todoPickerVisible.value = false;
  const linkMd = `[TODO: ${item.title}](#todo:${item.id})`;
  if (sourceMode.value || !editor.value) {
    draftMd.value = `${draftMd.value}${draftMd.value.endsWith(" ") ? "" : " "}${linkMd}`;
  } else {
    editor.value.chain().focus().insertContent(`<a href="#todo:${item.id}">TODO: ${escapeHtml(item.title)}</a> `).run();
  }
}

function escapeHtml(raw: string): string {
  return raw.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

function applySlashItem(id: string) {
  slashOpen.value = false;
  // 若光标前刚输入了 "/"，先退格清理触发符。
  if (editor.value) {
    const { from } = editor.value.state.selection;
    if (from > 1 && editor.value.state.doc.textBetween(from - 1, from) === "/") {
      editor.value.chain().focus().deleteRange({ from: from - 1, to: from }).run();
    }
  }
  if (id === "mermaidFlow") insertMermaidTemplate("flowchart");
  else if (id === "mermaidSeq") insertMermaidTemplate("sequence");
  else if (id === "image") triggerImageUpload();
  else if (id === "todo") todoPickerVisible.value = true;
  else runCmd(id);
}

function onReadArticleClick(event: MouseEvent) {
  const anchor = (event.target as HTMLElement | null)?.closest("a");
  if (!anchor) return;
  const href = anchor.getAttribute("href") || "";
  if (href.startsWith("#todo:")) {
    event.preventDefault();
    emit("openTodo", href.slice("#todo:".length));
    return;
  }
  if (href.startsWith("#/workspace/")) {
    const [pathPart, queryPart = ""] = href.slice("#/workspace/".length).split("?");
    const linkedWsId = decodeURIComponent(pathPart || "");
    const params = new URLSearchParams(queryPart);
    const linkedDocId = params.get("docId")?.trim();
    if (linkedDocId && (!linkedWsId || linkedWsId === props.workspaceId)) {
      event.preventDefault();
      emit("openDoc", linkedDocId);
    }
    return;
  }
  if (href.includes("/api/workspace/attachments/read")) {
    try {
      const parsed = new URL(href, window.location.origin);
      const attachmentId = parsed.searchParams.get("attachmentId")?.trim() || "";
      const targetWsId = parsed.searchParams.get("workspaceId")?.trim() || props.workspaceId;
      const label = anchor.textContent?.trim() || "附件文档";
      if (
        attachmentId &&
        /\.(pdf|docx|docm|dotx|doc|rtf|odt|xlsx|xlsm|xltx|xlsb|xls|ods|csv|tsv|pptx|pptm|ppsx|ppsm|potx|ppt|pps|pot|odp)$/i.test(
          label,
        )
      ) {
        event.preventDefault();
        attachmentPreviewTarget.value = { workspaceId: targetWsId, attachmentId, fileName: label };
        attachmentPreviewVisible.value = true;
      }
    } catch {
      // 非标准链接交回浏览器默认处理
    }
  }
}

function scrollToHeading(text: string) {
  const root = document.querySelector(".docMainColumn");
  if (!root) return;
  const candidates = root.querySelectorAll("h1, h2, h3");
  for (const el of candidates) {
    if (el.textContent?.trim() === text) {
      el.scrollIntoView({ behavior: "smooth", block: "start" });
      break;
    }
  }
}

async function openHistory() {
  if (!doc.value) return;
  historyVisible.value = true;
  revisionsLoading.value = true;
  try {
    const res = await listDocRevisions({ workspaceId: props.workspaceId, docId: doc.value.id });
    revisions.value = res.revisions;
    selectedRevision.value = res.revisions[0] ?? null;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载历史快照失败"));
  } finally {
    revisionsLoading.value = false;
  }
}

async function restoreSelectedRevision() {
  if (!doc.value || !selectedRevision.value || !canWrite.value || restoring.value || locking.value || loading.value) return;
  if (hasUnsavedChanges()) {
    toast.warning("当前文档有未保存的修改。请先保存，或退出编辑放弃修改后再恢复历史版本。");
    return;
  }
  const accept = captureDraft();
  restoring.value = true;
  try {
    const { doc: restored } = await restoreDocRevision({
      workspaceId: props.workspaceId,
      docId: doc.value.id,
      revisionId: selectedRevision.value.id,
      expectedRevision: doc.value.revision,
    });
    historyVisible.value = false;
    if (!accept(restored)) return;
    rebuildEditor();
    toast.success(`已恢复为新版本 v${restored.revision}`);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "恢复版本失败"));
  } finally {
    restoring.value = false;
  }
}

function openShare() {
  if (!doc.value) return;
  shareForm.enabled = Boolean(doc.value.publicConfig?.enabled);
  shareForm.publicSlug = doc.value.publicSlug || doc.value.id;
  shareForm.password = "";
  shareForm.clearPassword = false;
  shareForm.noindex = Boolean(doc.value.publicConfig?.noindex);
  shareForm.expiresDate = doc.value.publicConfig?.expiresAt
    ? new Date(doc.value.publicConfig.expiresAt).toISOString().slice(0, 16)
    : "";
  shareVisible.value = true;
}

async function saveShareConfig() {
  if (!doc.value || shareSaving.value) return;
  shareSaving.value = true;
  try {
    const expiresAt = shareForm.expiresDate ? new Date(shareForm.expiresDate).getTime() : null;
    const { doc: updated } = await shareDoc({
      workspaceId: props.workspaceId,
      docId: doc.value.id,
      enabled: shareForm.enabled,
      publicSlug: shareForm.publicSlug.trim() || undefined,
      ...(shareForm.password ? { password: shareForm.password } : {}),
      ...(shareForm.clearPassword ? { clearPassword: true } : {}),
      expiresAt,
      noindex: shareForm.noindex,
    });
    if (disposed || !doc.value) return;
    // 分享接口返回的全文可能已被其他窗口修改，不能借此跳过当前草稿的版本检查。
    doc.value.publicConfig = updated.publicConfig;
    doc.value.publicSlug = updated.publicSlug;
    shareVisible.value = false;
    emit("updated", doc.value);
    toast.success(shareForm.enabled ? "已更新公开分享设置" : "已关闭公开分享");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "保存分享配置失败"));
  } finally {
    shareSaving.value = false;
  }
}

async function copyShareUrl() {
  if (!shareUrl.value) return;
  await writeClipboardText(shareUrl.value);
  toast.success("已复制公网只读链接");
}

function formatTime(ts: number): string {
  if (!ts) return "";
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}

function formatRelative(ts: number): string {
  const diffSec = Math.max(1, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return `${diffSec} 秒前`;
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)} 分钟前`;
  return `${Math.floor(diffSec / 3600)} 小时前`;
}

// 协作空间切到其他一级入口时留在后台（宿主标 inert），这时不接管 ⌘S / Ctrl+S。
const viewRef = ref<HTMLElement>();
function onEditorKeydown(event: KeyboardEvent) {
  if (viewRef.value?.closest("[inert]")) return;
  // 分屏时只有活动分区响应窗口级快捷键，另一个分区里的 ⌘S 不能保存这里的文档。
  if (pane && !pane.isActive()) return;
  // 只认 ⌘S / Ctrl+S：⇧⌘S / Ctrl+Shift+S 是 TipTap 的删除线，不能同时触发保存。
  if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "s" && isEditing.value) {
    event.preventDefault();
    void saveCurrent();
  }
}

onMounted(() => window.addEventListener("keydown", onEditorKeydown));
onBeforeUnmount(() => {
  disposed = true;
  window.removeEventListener("keydown", onEditorKeydown);
  destroyEditor();
  void releaseLockIfHeld();
});

defineExpose({
  hasUnsavedChanges,
  confirmDiscardIfDirty,
  saveCurrent,
});
</script>

<style scoped lang="scss">
.docEditorView {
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

.docHeader {
  align-items: flex-start;
}

.headerStart {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.docHeaderStart {
  flex: 1 1 280px;
  align-items: flex-start;
}

.headerEnd {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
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

.emptyDocCard {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  padding: var(--uiSpace40) var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  color: var(--uiTextSecondary);
  box-shadow: none;
  text-align: center;

  .emptyIconBox {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  h3 {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
  }

  p {
    max-width: 440px;
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-wrap: pretty;
  }
}

.lockNotice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);
  flex-shrink: 0;

  .lockInfo {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    svg {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }
  }

  .lockActions {
    display: flex;
    gap: var(--uiSpace6);
  }
}

.docTitleWrap {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.docTitleHeading {
  margin: 0;
  color: var(--uiTextPrimary);
  font-family: var(--uiFontDisplayFamily);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  letter-spacing: -0.018em;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.docTitleInput {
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
  font-size: var(--uiFontTitle);
  font-weight: 600;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:focus) {
    background: var(--uiFillStrong);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
}

.docMetaRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

.metaChip {
  height: 20px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  line-height: 20px;

  &.accent {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-family: var(--uiFontSans);
  }

  &.info {
    background: var(--uiInfoTint);
    color: var(--uiInfoText);
    font-family: var(--uiFontSans);
  }

  &.dirty {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-family: var(--uiFontSans);
  }
}

.utilityIcons {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
}

.ghostToolBtn {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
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

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.danger:hover {
    background: var(--uiDangerTint);
    color: var(--uiDangerIcon);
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

.editorToolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace2);
  padding: var(--uiSpace4) var(--uiSpace6);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: none;
  flex-shrink: 0;
}

.toolBtn,
.toolChipBtn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace4);
  height: 28px;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.toolBtn {
  min-width: 28px;
  padding: 0 var(--uiSpace6);
  font-weight: 600;
}

.toolChipBtn {
  padding: 0 var(--uiSpace8);
}

.toolSep {
  width: 1px;
  height: 16px;
  margin: 0 var(--uiSpace4);
  background: var(--uiBorderSubtle);
}

.hiddenInput {
  display: none;
}

.docBodyWorkspace {
  display: grid;
  grid-template-columns: 1fr;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;

  &.withOutline {
    grid-template-columns: minmax(0, 1fr) 224px;
  }
}

.docMainColumn {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
}

.slashMenu {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
  gap: var(--uiSpace2);
  padding: var(--uiSpace6);
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
}

.slashItem {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  height: 34px;
  padding: 0 var(--uiMenuItemPaddingX, 9px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  &:hover,
  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }

  .slashHint {
    color: var(--uiTextTertiary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
  }
}

.tiptapSurface,
.readSurface,
.markdownSourceArea {
  flex: 1 1 auto;
  min-height: 320px;
  padding: var(--uiSpace24) var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: none;
  box-sizing: border-box;
}

.readingMeasure {
  width: 100%;
  max-width: 780px;
  margin: 0 auto;
}

.markdownSourceArea {
  width: 100%;
  border: 0;
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontBodySm);
  line-height: 1.7;
  resize: none;

  &:focus {
    outline: none;
  }
}

.tiptapContent {
  :deep(.collabProseMirror) {
    min-height: 280px;
    outline: none;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontProse);
    line-height: var(--uiLineProse);
    text-wrap: pretty;
  }

  :deep(h1), :deep(h2), :deep(h3) { margin: 1.15em 0 0.5em; font-weight: 600; letter-spacing: -0.012em; text-wrap: balance; }
  :deep(p) { margin: 0.6em 0; }
  :deep(ul[data-type="taskList"]) { list-style: none; padding-left: 4px; }
  :deep(li[data-type="taskItem"]) { display: flex; align-items: flex-start; gap: 8px; }
  :deep(pre) {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiTerminalBg);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    overflow-x: auto;
  }
  :deep(table) { width: 100%; border-collapse: collapse; margin: var(--uiSpace12) 0; display: block; overflow-x: auto; }
  :deep(th), :deep(td) {
    padding: var(--uiSpace6) var(--uiSpace10);
    border: 1px solid var(--uiBorderSubtle);
    text-align: left;
  }
  :deep(img) { max-width: 100%; border-radius: var(--uiRadiusSm); }
}

.readSurface {
  display: flex;
  flex-direction: column;

  .readingMeasure {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }
}

.proseContent {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontProse);
  line-height: var(--uiLineProse);
  text-wrap: pretty;

  :deep(h1), :deep(h2), :deep(h3) { margin: 1.15em 0 0.5em; font-weight: 600; letter-spacing: -0.012em; text-wrap: balance; }
  :deep(h1:first-child), :deep(h2:first-child), :deep(p:first-child) { margin-top: 0; }
  :deep(p) { margin: 0.6em 0; }
  :deep(a) { color: var(--uiBrandText); text-decoration: none; &:hover { text-decoration: underline; } }
  :deep(pre) {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiTerminalBg);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    overflow-x: auto;
  }
  :deep(table) { width: 100%; border-collapse: collapse; margin: var(--uiSpace12) 0; display: block; overflow-x: auto; }
  :deep(th), :deep(td) { padding: var(--uiSpace6) var(--uiSpace10); border: 1px solid var(--uiBorderSubtle); }
  :deep(img) { max-width: 100%; border-radius: var(--uiRadiusSm); }
}

.liveMermaidStrip {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .stripTitle {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 600;
  }
}

.outlineRail {
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: none;
  overflow-y: auto;
}

.outlineTitle {
  margin: 0 0 var(--uiSpace8);
  padding: 0 var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.outlineList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.outlineItem {
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }
}

.outlineEmpty {
  margin: 0;
  padding: 0 var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.historyGrid {
  display: grid;
  grid-template-columns: 232px minmax(0, 1fr);
  gap: var(--uiSpace12);
  min-height: 360px;
}

.revList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: var(--uiSpace6);
  list-style: none;
  max-height: 440px;
  overflow-y: auto;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.revItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusMd);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) { background: var(--uiFillSubtle); }
  &.active { background: var(--uiFillDefault); }

  .revTop {
    display: flex;
    justify-content: space-between;
    font-size: var(--uiFontLabel);
    font-variant-numeric: tabular-nums;
  }

  .revSub,
  .revAuthor {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.revDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  min-width: 0;
}

.revDetailHead {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);

  .revDetailTitle {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--uiSpace8);
  }

  .revTime {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }
}

.revDiffLines {
  max-height: 380px;
  overflow: auto;
  padding: var(--uiSpace6) 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  font-variant-numeric: tabular-nums slashed-zero;
  line-height: var(--uiLineMono);
}

.diffRow {
  display: grid;
  grid-template-columns: 18px 1fr;
  padding: 1px var(--uiSpace10);

  &.add {
    background: var(--uiDiffAddTint);
    color: var(--uiDiffAddText);
  }

  &.del {
    background: var(--uiDiffDelTint);
    color: var(--uiDiffDelText);
  }
}

.historyEmpty {
  padding: var(--uiSpace24);
  color: var(--uiTextTertiary);
  text-align: center;
}

.shareOfflineCard {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  svg {
    flex-shrink: 0;
    color: var(--uiInfoIcon);
  }

  p { margin: 0; }
}

.shareForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.switchRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  input { accent-color: var(--uiAccent); }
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

  &.mono { font-family: var(--uiFontMono); font-size: var(--uiFontLabel); }

  &:hover:not(:focus, :disabled) { background: var(--uiFillStrong); }
  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.shareUrlBox {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace10);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .shareUrlText {
    overflow: hidden;
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.modalFooterRow {
  display: flex;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

.todoPickerList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 340px;
  overflow-y: auto;
}

.pickerItem {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;

  &:hover,
  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }

  .pickerMeta {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}

.pickerEmpty {
  color: var(--uiTextTertiary);
  text-align: center;
}

// 页面布局：不分屏时按视口，分屏时按所在分区宽度（容器查询，docs/moduleSplitDesign.md §4.3）；传送到 body 的弹窗仍按视口。
@media (max-width: 900px) {
  :where(:root:not(.moduleSplit)) .docBodyWorkspace.withOutline {
    grid-template-columns: 1fr;
  }

  .historyGrid {
    grid-template-columns: 1fr;
  }
}

@container codaPane (max-width: 900px) {
  .docBodyWorkspace.withOutline {
    grid-template-columns: 1fr;
  }
}
</style>

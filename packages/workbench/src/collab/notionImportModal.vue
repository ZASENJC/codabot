<template>
  <collabModal
    :modelValue="modelValue"
    title="从 Notion 导入"
    width="720px"
    :closeOnBackdrop="!importing && !connecting"
    @update:modelValue="onModalToggle">
    <div ref="wizardRef" class="notionWizard">
      <!-- 顶部步骤指示 -->
      <ol class="stepTrack" aria-label="导入步骤">
        <li class="stepItem" :class="{ active: step === 'source', done: step !== 'source' }">
          <span class="stepNum">1</span>
          <span>选择来源</span>
        </li>
        <li class="stepDivider" aria-hidden="true" />
        <li class="stepItem" :class="{ active: step === 'preview', done: step === 'result' }">
          <span class="stepNum">2</span>
          <span>预览与映射</span>
        </li>
        <li class="stepDivider" aria-hidden="true" />
        <li class="stepItem" :class="{ active: step === 'result' }">
          <span class="stepNum">3</span>
          <span>导入完成</span>
        </li>
      </ol>

      <!-- 步骤 1：选择导入轨道（API 直连 / ZIP 导出包） -->
      <div v-if="step === 'source'" class="stageBody">
        <div class="sourceTabs" role="tablist" aria-label="导入方式">
          <button
            type="button"
            role="tab"
            class="sourceTab"
            :class="{ active: sourceMode === 'api' }"
            :aria-selected="sourceMode === 'api'"
            @click="sourceMode = 'api'">
            <icon-plug-connected :size="15" aria-hidden="true" />
            <span>Notion API 直连</span>
          </button>
          <button
            type="button"
            role="tab"
            class="sourceTab"
            :class="{ active: sourceMode === 'zip' }"
            :aria-selected="sourceMode === 'zip'"
            @click="sourceMode = 'zip'">
            <icon-file-zip :size="15" aria-hidden="true" />
            <span>Notion 导出 ZIP</span>
          </button>
        </div>

        <!-- 轨道 A：Notion API 直连 -->
        <form v-if="sourceMode === 'api'" class="sourceCard" @submit.prevent="handleConnectApi">
          <div class="guideBox">
            <div class="guideTitle">3 步获取 Notion Integration Token</div>
            <ol class="guideList">
              <li>
                打开
                <a
                  href="https://www.notion.so/profile/integrations"
                  target="_blank"
                  rel="noopener noreferrer"
                  class="extLink">
                  Notion My integrations
                  <icon-external-link :size="12" aria-hidden="true" />
                </a>
                并新建一个 Internal Integration（开启 <code>Read content</code>），复制 <code>ntn_</code> 令牌。
              </li>
              <li>在 Notion 中打开要迁移的顶层页面或数据库，点击右上角 <code>··· → Connections</code> 连接该集成。</li>
              <li>在下方粘贴令牌并扫描，确认落点后一键导入页面树、数据库、TODO 与图片附件。</li>
            </ol>
          </div>

          <div class="fieldGroup">
            <label class="fieldLabel" for="notionTokenInput">Notion Integration Token</label>
            <input
              id="notionTokenInput"
              v-model="apiToken"
              type="password"
              class="textInput"
              autocomplete="off"
              spellcheck="false"
              placeholder="ntn_... 或 secret_..."
              :disabled="connecting"
              required />
            <p class="securityHint">
              <icon-shield-lock :size="14" aria-hidden="true" />
              <span>令牌仅在本次导入期间驻留本机 Rust 内存，不落盘、不进入 AI 对话，关闭或完成后立即擦除。</span>
            </p>
          </div>

          <div class="stageActions">
            <actionButton
              nativeType="submit"
              variant="ink"
              size="medium"
              :loading="connecting"
              :disabled="!apiToken.trim() || readOnly">
              <icon-search :size="15" aria-hidden="true" />
              <span>连接并扫描 Notion</span>
            </actionButton>
          </div>
        </form>

        <!-- 轨道 B：Notion 导出 ZIP -->
        <div v-else class="sourceCard">
          <div class="guideBox">
            <div class="guideTitle">在 Notion 导出 Markdown &amp; CSV 归档包</div>
            <p class="guideDesc">
              在 Notion 页面或工作区设置中选择 <strong>Export → Markdown &amp; CSV</strong>，勾选
              <code>Include subpages</code> 与 <code>Create folders for subpages</code>。支持直接选择 Notion 下载的外层嵌套
              <code>.zip</code>（单包上限 64 MiB）。
            </p>
          </div>

          <div
            class="dropZone"
            :class="{ dragOver: zipDragOver, hasFile: hasSelectedZip }"
            @dragover.prevent="zipDragOver = true"
            @dragleave.prevent="zipDragOver = false"
            @drop.prevent="onZipDrop">
            <input
              ref="zipInputRef"
              type="file"
              accept=".zip,application/zip"
              hidden
              @change="onZipFileChange" />
            <icon-file-zip :size="26" class="dropIcon" aria-hidden="true" />
            <div v-if="selectedZipName" class="dropTitle">{{ selectedZipName }}</div>
            <div v-else class="dropTitle">拖入 Notion 导出的 .zip 文件，或点击选择</div>
            <div class="dropMeta">
              {{ selectedZipFile ? formatFileSize(selectedZipFile.size) : selectedZipPath ? selectedZipPath : "自动识别嵌套 Export-*.zip、_all.csv 数据库与图片附件" }}
            </div>
            <actionButton
              variant="secondary"
              size="small"
              :disabled="connecting"
              @click="zipInputRef?.click()">
              <span>{{ hasSelectedZip ? "重新选择 .zip" : "选择本地 .zip 文件" }}</span>
            </actionButton>
          </div>

          <div class="stageActions">
            <actionButton
              variant="ink"
              size="medium"
              :loading="connecting"
              :disabled="!hasSelectedZip || readOnly"
              @click="handleInspectZip">
              <icon-scan :size="15" aria-hidden="true" />
              <span>解析并预览内容</span>
            </actionButton>
          </div>
        </div>
      </div>

      <!-- 步骤 2：预览树与导入配置 -->
      <div v-else-if="step === 'preview' && preview" class="stageBody">
        <div class="summaryStrip">
          <div class="summaryMain">
            <span class="sourceBadge">{{ preview.source === "api" ? "API 直连" : "ZIP 归档" }}</span>
            <strong class="summaryName">{{ preview.workspaceName || preview.sourceLabel }}</strong>
            <span class="summaryCounts">
              {{ pageItemCount }} 篇页面 · {{ dbItemCount }} 个数据库
              <template v-if="preview.attachmentCount > 0">· {{ preview.attachmentCount }} 个附件</template>
            </span>
          </div>
          <actionButton variant="secondary" size="small" :disabled="importing" @click="resetToSource">
            <span>更换来源</span>
          </actionButton>
        </div>

        <div v-if="preview.warnings.length" class="warnBanner" role="status">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <div class="warnLines">
            <div v-for="(msg, idx) in preview.warnings" :key="idx">{{ msg }}</div>
          </div>
        </div>

        <!-- 目标分区与重复策略配置 -->
        <section class="configCard">
          <div class="configGrid">
            <div class="fieldGroup">
              <label class="fieldLabel" for="notionTargetSpace">导入目标分区</label>
              <select id="notionTargetSpace" v-model="spaceChoice" class="selectInput" :disabled="importing">
                <option v-if="canCreateSpace" value="__new__">+ 新建专属分区</option>
                <option v-for="sp in spaces" :key="sp.id" :value="sp.id">{{ sp.name }}</option>
              </select>
            </div>

            <div v-if="canCreateSpace && spaceChoice === '__new__'" class="fieldGroup">
              <label class="fieldLabel" for="notionNewSpaceName">新分区名称</label>
              <input
                id="notionNewSpaceName"
                v-model="newSpaceName"
                type="text"
                maxlength="80"
                class="textInput"
                placeholder="例如：Notion 迁移文档"
                :disabled="importing" />
            </div>

            <div class="fieldGroup">
              <label class="fieldLabel" for="notionDupPolicy">重复内容处理</label>
              <select id="notionDupPolicy" v-model="duplicatePolicy" class="selectInput" :disabled="importing">
                <option value="skipExisting">跳过已有（按 Notion ID 去重）</option>
                <option value="updateExisting">更新已有（保留版本历史）</option>
                <option value="createNew">始终新建副本</option>
              </select>
            </div>
          </div>

          <label class="toggleRow">
            <input
              v-model="importAttachments"
              type="checkbox"
              :disabled="importing || !canUploadAttachments" />
            <span>
              同步导入图片与附件
              <template v-if="!canUploadAttachments">（当前在线空间未配置 R2，自动降级为纯文本与外链）</template>
            </span>
          </label>
        </section>

        <!-- 预览条目列表 -->
        <section class="treeCard">
          <header class="treeToolbar">
            <span class="treeHeading">已选择 {{ selectedCount }} / {{ preview.items.length }} 项</span>
            <div class="treeBulkActions">
              <button type="button" class="textBtn" :disabled="importing" @click="selectAllDefault">恢复建议全选</button>
              <button type="button" class="textBtn" :disabled="importing" @click="setAllTargets('doc')">全部设为文档</button>
              <button type="button" class="textBtn" :disabled="importing" @click="setAllTargets('skip')">全部跳过</button>
            </div>
          </header>

          <div v-if="!preview.items.length" class="emptyPreview">
            没有可导入的条目。若使用 API 直连，请先在 Notion 目标页面右上角「··· → Connections」勾选该集成。
          </div>

          <ul v-else class="previewList">
            <li
              v-for="row in previewRows"
              :key="row.item.id"
              class="previewRow"
              :class="{ skipped: targetMap[row.item.id] === 'skip' }">
              <div class="rowInfo" :style="{ paddingLeft: `${row.depth * 18}px` }">
                <icon-table v-if="row.item.kind === 'database'" :size="15" class="itemIcon dbIcon" aria-hidden="true" />
                <icon-file-text v-else :size="15" class="itemIcon" aria-hidden="true" />
                <div class="rowText">
                  <span class="rowTitle" :title="row.item.path">{{ row.item.title }}</span>
                  <span v-if="row.item.kind === 'database'" class="rowMeta">
                    数据库
                    <template v-if="row.item.rowCount > 0">· {{ row.item.rowCount }} 行</template>
                    <template v-if="row.item.columns.length">· {{ row.item.columns.slice(0, 4).join(" / ") }}</template>
                  </span>
                </div>
              </div>
              <select
                v-model="targetMap[row.item.id]"
                class="targetSelect"
                :aria-label="`选择 ${row.item.title} 的导入落点`"
                :disabled="importing">
                <option value="doc">在线文档</option>
                <option value="runbook">运维知识库</option>
                <option v-if="row.item.kind === 'database'" value="todo">TODO 便签</option>
                <option value="skip">跳过</option>
              </select>
            </li>
          </ul>
        </section>

        <div class="stageActions between">
          <span class="progressHint">
            <template v-if="importing">正在从 Notion 读取正文、转存附件并写入协作空间，请勿关闭窗口…</template>
            <template v-else>导入为追加合并模式，不会覆盖或删除协作空间内既有数据。</template>
          </span>
          <actionButton
            variant="ink"
            size="medium"
            :loading="importing"
            :disabled="selectedCount === 0 || readOnly || (spaceChoice === '__new__' && (!canCreateSpace || !newSpaceName.trim()))"
            @click="handleExecuteImport">
            <icon-file-import :size="15" aria-hidden="true" />
            <span>开始导入（{{ selectedCount }} 项）</span>
          </actionButton>
        </div>
      </div>

      <!-- 步骤 3：导入结果报告 -->
      <div v-else-if="step === 'result' && importResult" class="stageBody">
        <div class="resultHero">
          <div class="resultIconWrap" aria-hidden="true">
            <icon-check :size="24" />
          </div>
          <div>
            <h3 class="resultTitle">已完成从 Notion 导入</h3>
            <p class="resultSub">已写入分区「{{ importResult.spaceName }}」，本次会话的临时令牌与缓存已自动清除。</p>
          </div>
        </div>

        <div class="statGrid">
          <div class="statBox">
            <span class="statVal">{{ importResult.docsCreated }}</span>
            <span class="statLabel">新建在线文档</span>
          </div>
          <div class="statBox">
            <span class="statVal">{{ importResult.runbooksCreated + importResult.runbooksUpdated }}</span>
            <span class="statLabel">运维知识库</span>
          </div>
          <div class="statBox">
            <span class="statVal">{{ importResult.todosCreated + importResult.todosUpdated }}</span>
            <span class="statLabel">TODO 便签</span>
          </div>
          <div class="statBox">
            <span class="statVal">{{ importResult.attachmentsUploaded }}</span>
            <span class="statLabel">转存附件</span>
          </div>
        </div>

        <p
          v-if="importResult.docsUpdated > 0 || importResult.docsSkipped > 0 || importResult.todosUpdated > 0 || importResult.todosSkipped > 0"
          class="extraStats">
          同步更新文档 {{ importResult.docsUpdated }} 篇 · 跳过重复文档 {{ importResult.docsSkipped }} 篇 · 更新 TODO {{ importResult.todosUpdated }} 条 · 跳过重复 TODO {{ importResult.todosSkipped }} 条
        </p>

        <div v-if="importResult.warnings.length" class="warnBanner" role="status">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <div class="warnLines">
            <div v-for="(msg, idx) in importResult.warnings" :key="idx">{{ msg }}</div>
          </div>
        </div>

        <div class="stageActions">
          <actionButton variant="secondary" size="medium" @click="closeModal">
            <span>完成</span>
          </actionButton>
          <actionButton
            v-if="importResult.firstDocId"
            variant="ink"
            size="medium"
            @click="openFirstImportedDoc">
            <icon-file-text :size="15" aria-hidden="true" />
            <span>查看首篇导入文档</span>
          </actionButton>
        </div>
      </div>
    </div>
  </collabModal>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import axios from "axios";
import {
  IconAlertTriangle,
  IconCheck,
  IconExternalLink,
  IconFileImport,
  IconFileText,
  IconFileZip,
  IconPlugConnected,
  IconScan,
  IconSearch,
  IconShieldLock,
  IconTable,
} from "@tabler/icons-vue";
import { useHost, type WorkbenchFileDropEvent } from "../host";
import collabModal from "./collabModal.vue";
import {
  abortNotionImport,
  connectNotionApi,
  fileToBase64,
  formatWorkspaceError,
  inspectNotionZip,
  runNotionImport,
  type NotionDuplicatePolicy,
  type NotionImportResult,
  type NotionImportSource,
  type NotionImportTarget,
  type NotionPreviewItem,
  type NotionPreviewResponse,
  type WorkspaceSpace,
  type WorkspaceSummary,
} from "./api";

const maxZipBytes = 64 * 1024 * 1024;

const props = defineProps<{
  modelValue: boolean;
  workspace: WorkspaceSummary;
  spaces: WorkspaceSpace[];
  readOnly: boolean;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  imported: [payload: { workspace: WorkspaceSummary; spaces: WorkspaceSpace[]; firstDocId?: string }];
  openDoc: [docId: string];
}>();

const {
  isDesktop,
  isRemoteConnection,
  toast,
  onFileDrop,
  components: { actionButton },
} = useHost();

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const isLinuxWindow = isDesktop && !isRemoteConnection && isLinux;

const wizardRef = ref<HTMLElement>();
const step = ref<"source" | "preview" | "result">("source");
const sourceMode = ref<NotionImportSource>("api");
const apiToken = ref("");
const zipInputRef = ref<HTMLInputElement>();
const selectedZipFile = ref<File | null>(null);
const selectedZipPath = ref<string | null>(null);
const zipDragOver = ref(false);

const hasSelectedZip = computed(() => Boolean(selectedZipFile.value || selectedZipPath.value));
const selectedZipName = computed(() => {
  if (selectedZipFile.value) return selectedZipFile.value.name;
  if (!selectedZipPath.value) return "";
  return selectedZipPath.value.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean).at(-1) ?? selectedZipPath.value;
});

const connecting = ref(false);
const importing = ref(false);
const preview = ref<NotionPreviewResponse | null>(null);
const importResult = ref<NotionImportResult | null>(null);
const targetMap = reactive<Record<string, NotionImportTarget>>({});

const spaceChoice = ref<string>("__new__");
const newSpaceName = ref("Notion 导入");
const duplicatePolicy = ref<NotionDuplicatePolicy>("skipExisting");
const importAttachments = ref(true);

const canUploadAttachments = computed(
  () => props.workspace.mode === "local" || props.workspace.r2Enabled,
);
const canCreateSpace = computed(
  () =>
    props.workspace.mode === "local"
    || props.workspace.role === "owner"
    || props.workspace.role === "admin",
);

const pageItemCount = computed(
  () => preview.value?.items.filter(i => i.kind === "page").length ?? 0,
);
const dbItemCount = computed(
  () => preview.value?.items.filter(i => i.kind === "database").length ?? 0,
);

const previewRows = computed(() => {
  const items = preview.value?.items ?? [];
  const depthById = new Map<string, number>();
  return items.map(item => {
    const parentDepth = item.parentId ? depthById.get(item.parentId) : undefined;
    const depth = parentDepth === undefined ? 0 : Math.min(parentDepth + 1, 5);
    depthById.set(item.id, depth);
    return { item, depth };
  });
});

const selectedCount = computed(() => {
  const items = preview.value?.items ?? [];
  return items.filter(i => targetMap[i.id] && targetMap[i.id] !== "skip").length;
});

watch(
  () => props.modelValue,
  open => {
    if (open) {
      importAttachments.value = canUploadAttachments.value;
    } else {
      resetLocalState();
    }
  },
);

watch(
  () => props.workspace.workspaceId,
  () => {
    resetLocalState();
  },
);

let stopFileDrop: (() => void) | undefined;
let shellDropPaths: string[] = [];

function isDropHit(event: WorkbenchFileDropEvent): boolean {
  if (!props.modelValue || step.value !== "source" || connecting.value || importing.value || !wizardRef.value) return false;
  const ratio = window.devicePixelRatio || 1;
  const element = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(element && wizardRef.value.contains(element));
}

function handleShellFileDrop(event: WorkbenchFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    zipDragOver.value = false;
    return;
  }
  if (event.phase === "drop") {
    const hit = isDropHit(event);
    const paths = event.paths.length ? event.paths : shellDropPaths;
    shellDropPaths = [];
    zipDragOver.value = false;
    if (!hit || !paths.length) return;
    const droppedPath = paths[0]!;
    if (!droppedPath.toLowerCase().endsWith(".zip")) {
      toast.error("请选择 Notion 导出的 .zip 压缩包");
      return;
    }
    sourceMode.value = "zip";
    selectedZipFile.value = null;
    selectedZipPath.value = droppedPath;
    if (!props.readOnly) void handleInspectZip();
    return;
  }
  zipDragOver.value = isDropHit(event) && sourceMode.value === "zip";
}

onMounted(() => {
  if (isLinuxWindow) {
    stopFileDrop = onFileDrop?.(handleShellFileDrop);
  }
});

onBeforeUnmount(() => {
  stopFileDrop?.();
  stopFileDrop = undefined;
  cleanupSessionInBackground();
});

function cleanupSessionInBackground() {
  const sid = preview.value?.sessionId;
  if (sid && step.value !== "result") {
    void abortNotionImport({ sessionId: sid }).catch(() => {});
  }
  apiToken.value = "";
}

function resetLocalState() {
  cleanupSessionInBackground();
  step.value = "source";
  preview.value = null;
  importResult.value = null;
  selectedZipFile.value = null;
  selectedZipPath.value = null;
  zipDragOver.value = false;
  apiToken.value = "";
  for (const key of Object.keys(targetMap)) delete targetMap[key];
}

function resetToSource() {
  cleanupSessionInBackground();
  preview.value = null;
  step.value = "source";
}

function onModalToggle(open: boolean) {
  if (!open && (connecting.value || importing.value)) return;
  emit("update:modelValue", open);
}

function closeModal() {
  emit("update:modelValue", false);
}

function applyPreview(res: NotionPreviewResponse) {
  preview.value = res;
  for (const key of Object.keys(targetMap)) delete targetMap[key];
  for (const item of res.items) {
    targetMap[item.id] = item.suggestedTarget;
  }
  const suggestedName = res.workspaceName?.trim()
    ? `Notion · ${res.workspaceName.trim()}`
    : "Notion 导入";
  newSpaceName.value = suggestedName.slice(0, 80);
  spaceChoice.value = props.spaces.length > 0
    ? props.spaces[0]!.id
    : (canCreateSpace.value ? "__new__" : "sp-general");
  importAttachments.value = canUploadAttachments.value;
  step.value = "preview";
}

async function handleConnectApi() {
  const token = apiToken.value.trim();
  if (!token || connecting.value) return;
  connecting.value = true;
  try {
    const res = await connectNotionApi({ token });
    // 凭据已交由本机 Rust 内存会话托管，前端立即清空输入框状态
    apiToken.value = "";
    applyPreview(res);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "连接 Notion API 失败"));
  } finally {
    connecting.value = false;
  }
}

function acceptZipFile(file: File | null | undefined) {
  if (!file) return;
  if (!file.name.toLowerCase().endsWith(".zip")) {
    toast.error("请选择 Notion 导出的 .zip 压缩包");
    return;
  }
  if (file.size > maxZipBytes) {
    toast.error("ZIP 体积超过 64 MiB 上限，请按分区拆批导出后导入");
    return;
  }
  selectedZipPath.value = null;
  selectedZipFile.value = file;
}

function onZipFileChange(ev: Event) {
  const input = ev.target as HTMLInputElement;
  acceptZipFile(input.files?.[0]);
  input.value = "";
}

function onZipDrop(ev: DragEvent) {
  zipDragOver.value = false;
  acceptZipFile(ev.dataTransfer?.files?.[0]);
}

async function handleInspectZip() {
  const file = selectedZipFile.value;
  const zipPath = selectedZipPath.value;
  if ((!file && !zipPath) || connecting.value) return;
  connecting.value = true;
  try {
    let res: NotionPreviewResponse;
    if (file) {
      const zipBase64 = await fileToBase64(file);
      res = await inspectNotionZip({ fileName: file.name, zipBase64 });
    } else {
      const fileName = selectedZipName.value || "notionExport.zip";
      const response = await axios.post<{ code?: number; data: NotionPreviewResponse; message?: string }>(
        "/api/workspace/notion/zip/inspect",
        { fileName, zipPath },
        { headers: { "x-coda-workspace": "1" } },
      );
      const body = response.data;
      if (body && typeof body === "object" && "code" in body && typeof body.code === "number" && body.code >= 400) {
        throw new Error(body.message || `请求失败（${body.code}）`);
      }
      res = body.data;
    }
    applyPreview(res);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "解析 Notion ZIP 失败"));
  } finally {
    connecting.value = false;
  }
}

function selectAllDefault() {
  for (const item of preview.value?.items ?? []) {
    targetMap[item.id] = item.suggestedTarget;
  }
}

function setAllTargets(target: NotionImportTarget) {
  for (const item of preview.value?.items ?? []) {
    targetMap[item.id] = target === "todo" && item.kind !== "database" ? "doc" : target;
  }
}

async function handleExecuteImport() {
  const currentPreview = preview.value;
  if (!currentPreview || importing.value || selectedCount.value === 0) return;
  importing.value = true;
  try {
    const selections = currentPreview.items.map((item: NotionPreviewItem) => ({
      id: item.id,
      target: targetMap[item.id] ?? "skip",
    }));
    const res = await runNotionImport({
      workspaceId: props.workspace.workspaceId,
      sessionId: currentPreview.sessionId,
      spaceId: spaceChoice.value === "__new__" ? undefined : spaceChoice.value,
      newSpaceName: spaceChoice.value === "__new__" ? newSpaceName.value.trim() : undefined,
      newSpaceKind: spaceChoice.value === "__new__" ? "docs" : undefined,
      selections,
      importAttachments: importAttachments.value && canUploadAttachments.value,
      duplicatePolicy: duplicatePolicy.value,
    });
    importResult.value = res.result;
    preview.value = null;
    step.value = "result";
    emit("imported", {
      workspace: res.workspace,
      spaces: res.spaces,
      firstDocId: res.result.firstDocId,
    });
    toast.success("Notion 导入完成");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "Notion 导入失败"));
  } finally {
    importing.value = false;
  }
}

function openFirstImportedDoc() {
  const docId = importResult.value?.firstDocId;
  closeModal();
  if (docId) {
    emit("openDoc", docId);
  }
}

function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}
</script>

<style scoped lang="scss">
.notionWizard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.stepTrack {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  margin: 0;
  padding: 0;
  list-style: none;
}

.stepItem {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--uiTextMuted);
  font-size: var(--uiFontCaption);
  font-weight: 500;

  &.active {
    color: var(--uiTextPrimary);
    font-weight: 600;

    .stepNum {
      background: var(--uiBrand);
      color: #fff;
    }
  }

  &.done {
    color: var(--uiTextSecondary);

    .stepNum {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }
  }
}

.stepNum {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: 11px;
  font-weight: 600;
}

.stepDivider {
  flex: 1;
  height: 1px;
  background: var(--uiBorderSubtle);
}

.stageBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.sourceTabs {
  display: inline-grid;
  grid-template-columns: 1fr 1fr;
  gap: 4px;
  padding: 4px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  border: 1px solid var(--uiBorderSubtle);
}

.sourceTab {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 34px;
  padding: 0 var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }
}

.sourceCard,
.configCard,
.treeCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusCard, 16px);
  background: var(--uiBgSurface);
}

.guideBox {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd, 12px);
  background: var(--uiFillSubtle);
}

.guideTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
}

.guideDesc {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: 1.55;

  code {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--uiFillDefault);
    font-size: 11px;
  }
}

.guideList {
  margin: 0;
  padding-left: 18px;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: 1.6;

  code {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--uiFillDefault);
    font-size: 11px;
  }
}

.extLink {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  color: var(--uiBrand);
  text-decoration: none;
  font-weight: 500;

  &:hover {
    text-decoration: underline;
  }
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.textInput,
.selectInput {
  height: 36px;
  padding: 0 12px;
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusSm, 10px);
  background: var(--uiBgCanvas, var(--uiBgSurface));
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &:focus {
    outline: none;
    border-color: var(--uiBrand);
  }
}

.securityHint {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0;
  color: var(--uiTextMuted);
  font-size: var(--uiFontCaption);
}

.dropZone {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 24px 16px;
  border: 1px dashed var(--uiBorderDefault);
  border-radius: var(--uiRadiusMd, 12px);
  background: var(--uiFillSubtle);
  text-align: center;
  transition: border-color var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.dragOver {
    border-color: var(--uiBrand);
    background: var(--uiFillDefault);
  }

  &.hasFile {
    border-style: solid;
  }
}

.dropIcon {
  color: var(--uiTextSecondary);
}

.dropTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  word-break: break-all;
}

.dropMeta {
  color: var(--uiTextMuted);
  font-size: var(--uiFontCaption);
}

.summaryStrip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: 10px 14px;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusMd, 12px);
  background: var(--uiFillSubtle);
}

.summaryMain {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  min-width: 0;
}

.sourceBadge {
  padding: 2px 8px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-size: 11px;
  font-weight: 600;
}

.summaryName {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.summaryCounts {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.warnBanner {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 10px 12px;
  border-radius: var(--uiRadiusSm, 10px);
  background: rgba(217, 119, 6, 0.1);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontCaption);
  line-height: 1.5;

  svg {
    flex-shrink: 0;
    margin-top: 2px;
    color: #d97706;
  }
}

.warnLines {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 96px;
  overflow-y: auto;
}

.configGrid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: var(--uiSpace12);
}

.toggleRow {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  cursor: pointer;
}

.treeToolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.treeHeading {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
}

.treeBulkActions {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
}

.textBtn {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover:not(:disabled) {
    text-decoration: underline;
  }

  &:disabled {
    opacity: 0.45;
    cursor: default;
  }
}

.emptyPreview {
  padding: 20px 12px;
  text-align: center;
  color: var(--uiTextMuted);
  font-size: var(--uiFontBodySm);
}

.previewList {
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 250px;
  margin: 0;
  padding: 0;
  overflow-y: auto;
  list-style: none;
}

.previewRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: 6px 8px;
  border-radius: var(--uiRadiusSm, 10px);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillSubtle);
  }

  &.skipped {
    opacity: 0.5;
  }
}

.rowInfo {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex: 1;
}

.itemIcon {
  flex-shrink: 0;
  color: var(--uiTextSecondary);

  &.dbIcon {
    color: var(--uiBrand);
  }
}

.rowText {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.rowTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.rowMeta {
  color: var(--uiTextMuted);
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.targetSelect {
  flex-shrink: 0;
  height: 28px;
  padding: 0 8px;
  border: 1px solid var(--uiBorderDefault);
  border-radius: 8px;
  background: var(--uiBgCanvas, var(--uiBgSurface));
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontCaption);
}

.stageActions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);

  &.between {
    justify-content: space-between;
  }
}

.progressHint {
  color: var(--uiTextMuted);
  font-size: var(--uiFontCaption);
}

.resultHero {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusCard, 16px);
  background: var(--uiFillSubtle);
}

.resultIconWrap {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 42px;
  height: 42px;
  flex-shrink: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
  color: #fff;
}

.resultTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  font-weight: 600;
}

.resultSub {
  margin: 4px 0 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.statGrid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: var(--uiSpace8);
}

.statBox {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
  padding: 14px 8px;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusMd, 12px);
  background: var(--uiBgSurface);
}

.statVal {
  color: var(--uiTextPrimary);
  font-size: 22px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.statLabel {
  color: var(--uiTextMuted);
  font-size: var(--uiFontCaption);
}

.extraStats {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  text-align: center;
}
</style>

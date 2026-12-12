<template>
  <docShell
    :title="displayTitle"
    :dirty="effectiveDirty"
    :saving="saving"
    :readOnly="readOnly"
    :canUndo="canUndo"
    :canRedo="canRedo"
    :showOpenExternal="source.kind === 'workspaceFile'"
    @save="saveInPlace"
    @undo="runUndo"
    @redo="runRedo"
    @openExternal="openExternally"
  >
    <div ref="bodyRef" class="docPropsBody">
      <div v-if="statusBanner" class="statusBanner" :class="statusBanner.tone">
        <span>{{ statusBanner.message }}</span>
        <button
          v-if="statusBanner.allowReload"
          type="button"
          class="bannerAction"
          @click="reloadSession"
        >
          重新载入
        </button>
      </div>

      <div v-if="loading" class="stateHint">正在打开文档会话…</div>
      <div v-else-if="loadError" class="stateHint errorText">{{ loadError }}</div>

      <div v-else-if="session" class="propsCard">
        <div class="metaHeader">
          <span class="metaChip">{{ session.format.toUpperCase() }}</span>
          <span class="metaText">{{ formatBytes(session.sizeBytes) }}</span>
          <span class="metaText">{{ session.meta.partCount }} 个部件</span>
          <span class="metaText">修订 v{{ session.sessionVersion }}</span>
        </div>

        <p v-if="session.capabilities.readOnlyReason" class="readonlyNotice">
          {{ session.capabilities.readOnlyReason }}
        </p>

        <form class="propsForm" @submit.prevent="saveInPlace">
          <label class="fieldRow">
            <span class="fieldLabel">文档标题</span>
            <input
              v-model="draft.title"
              class="fieldInput"
              type="text"
              :disabled="readOnly"
              placeholder="留空则清除标题"
              @keydown="onFieldKeydown"
              @change="commitField('title')"
            />
          </label>
          <label class="fieldRow">
            <span class="fieldLabel">作者</span>
            <input
              v-model="draft.creator"
              class="fieldInput"
              type="text"
              :disabled="readOnly"
              placeholder="文档作者"
              @keydown="onFieldKeydown"
              @change="commitField('creator')"
            />
          </label>
          <label class="fieldRow">
            <span class="fieldLabel">主题</span>
            <input
              v-model="draft.subject"
              class="fieldInput"
              type="text"
              :disabled="readOnly"
              placeholder="文档主题"
              @keydown="onFieldKeydown"
              @change="commitField('subject')"
            />
          </label>
          <label class="fieldRow">
            <span class="fieldLabel">关键词</span>
            <input
              v-model="draft.keywords"
              class="fieldInput"
              type="text"
              :disabled="readOnly"
              placeholder="以逗号分隔关键词"
              @keydown="onFieldKeydown"
              @change="commitField('keywords')"
            />
          </label>
          <label class="fieldRow">
            <span class="fieldLabel">简介</span>
            <textarea
              v-model="draft.description"
              class="fieldInput fieldTextarea"
              rows="3"
              :disabled="readOnly"
              placeholder="文档说明或摘要"
              @keydown="onFieldKeydown"
              @change="commitField('description')"
            />
          </label>
          <label class="fieldRow">
            <span class="fieldLabel">最后修改者</span>
            <input
              v-model="draft.lastModifiedBy"
              class="fieldInput"
              type="text"
              :disabled="readOnly"
              placeholder="最后修改者"
              @keydown="onFieldKeydown"
              @change="commitField('lastModifiedBy')"
            />
          </label>
        </form>
      </div>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useDocHost } from "../host";
import {
  DocApiError,
  type DocEvent,
  type DocOpenResult,
  type DocProps,
  type DocPropsPatch,
  type DocSource,
} from "../types";
import { createImeGuard } from "./imeGuard";
import docShell from "./docShell.vue";

const props = defineProps<{
  source: DocSource;
  title?: string;
  readOnly?: boolean;
}>();

const host = useDocHost();
const imeGuard = createImeGuard();
const bodyRef = ref<HTMLElement | null>(null);

const loading = ref(false);
const saving = ref(false);
const loadError = ref("");
const session = ref<DocOpenResult | null>(null);
const dirty = ref(false);
const canUndo = ref(false);
const canRedo = ref(false);
const statusBanner = ref<{ message: string; tone: "info" | "warning" | "danger"; allowReload?: boolean } | null>(null);

const draftFields: readonly (keyof DocPropsPatch)[] = [
  "title",
  "creator",
  "subject",
  "keywords",
  "description",
  "lastModifiedBy",
];

const draft = reactive<Record<keyof DocPropsPatch, string>>({
  title: "",
  creator: "",
  subject: "",
  keywords: "",
  description: "",
  lastModifiedBy: "",
});

const readOnly = computed(() => Boolean(props.readOnly) || !session.value?.capabilities.canEditInPlace);
const hasPendingDraft = computed(() => {
  const current = session.value;
  if (!current || readOnly.value) return false;
  return draftFields.some(field => draft[field] !== (current.docProps[field] ?? ""));
});
const effectiveDirty = computed(() => dirty.value || hasPendingDraft.value);
const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split("/").pop() || props.source.path;
  }
  if (props.source.kind === "sciencePaper") {
    return props.source.slug;
  }
  return props.source.attachmentId;
});

let openController: AbortController | null = null;
let unsubscribe: (() => void) | null = null;
let detachIme: (() => void) | undefined;
let openSeq = 0;
let unmounted = false;
let inFlightPatch: Promise<boolean> | null = null;

function collectPendingPatch(current: DocOpenResult): DocPropsPatch | null {
  const patch: DocPropsPatch = {};
  let changed = false;
  for (const field of draftFields) {
    const baseline = current.docProps[field] ?? "";
    if (draft[field] !== baseline) {
      patch[field] = draft[field];
      changed = true;
    }
  }
  return changed ? patch : null;
}

function syncDraft(docProps: DocProps) {
  draft.title = docProps.title ?? "";
  draft.creator = docProps.creator ?? "";
  draft.subject = docProps.subject ?? "";
  draft.keywords = docProps.keywords ?? "";
  draft.description = docProps.description ?? "";
  draft.lastModifiedBy = docProps.lastModifiedBy ?? "";
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

let previewRef = false;

async function closeCurrent(force = true) {
  const sid = session.value?.sessionId;
  session.value = null;
  dirty.value = false;
  canUndo.value = false;
  canRedo.value = false;
  if (!sid) return;
  try {
    await host.transport.close(sid, { force, preview: previewRef });
  } catch {
    // 卸载时忽略关闭错误
  }
}

async function openCurrent() {
  const seq = ++openSeq;
  openController?.abort();
  const controller = new AbortController();
  openController = controller;
  await closeCurrent(true);
  if (unmounted || seq !== openSeq) return;
  loading.value = true;
  loadError.value = "";
  statusBanner.value = null;
  try {
    const preview = Boolean(props.readOnly);
    const opened = await host.transport.open(props.source, { signal: controller.signal, preview });
    if (unmounted || seq !== openSeq) {
      void host.transport.close(opened.sessionId, { force: true, preview }).catch(() => {});
      return;
    }
    previewRef = preview;
    session.value = opened;
    dirty.value = opened.dirty;
    canUndo.value = opened.canUndo;
    canRedo.value = opened.canRedo;
    syncDraft(opened.docProps);
  } catch (error) {
    if (unmounted || seq !== openSeq) return;
    if (error instanceof DOMException && error.name === "AbortError") return;
    loadError.value = error instanceof Error ? error.message : "打开文档失败";
  } finally {
    if (seq === openSeq) loading.value = false;
  }
}

async function reloadSession() {
  await openCurrent();
}

function onFieldKeydown(event: KeyboardEvent) {
  if (imeGuard.shouldBlockKey(event)) {
    event.stopPropagation();
  }
}

function enqueuePatch(run: () => Promise<boolean>): Promise<boolean> {
  const prev = inFlightPatch;
  const task = (async () => {
    if (prev) {
      const ok = await prev;
      if (!ok) return false;
    }
    return run();
  })();
  inFlightPatch = task;
  void task.finally(() => {
    if (inFlightPatch === task) inFlightPatch = null;
  });
  return task;
}

function commitPatch(patch: DocPropsPatch): Promise<boolean> {
  const targetSessionId = session.value?.sessionId;
  if (!targetSessionId || readOnly.value) return Promise.resolve(false);
  return enqueuePatch(async () => {
    const current = session.value;
    if (!current || current.sessionId !== targetSessionId || readOnly.value) return false;
    try {
      const res = await host.transport.patch({
        sessionId: current.sessionId,
        sessionVersion: current.sessionVersion,
        ops: [{ op: "setDocProps", ...patch }],
      });
      if (session.value?.sessionId !== targetSessionId) return false;
      current.sessionVersion = res.sessionVersion;
      current.docProps = res.docProps;
      dirty.value = res.dirty;
      canUndo.value = res.canUndo;
      canRedo.value = res.canRedo;
      syncDraft(res.docProps);
      return true;
    } catch (error) {
      handleActionError(error, "更新文档属性失败");
      return false;
    }
  });
}

async function commitField(field: keyof DocPropsPatch) {
  const current = session.value;
  if (!current || readOnly.value) return;
  if (draft[field] === (current.docProps[field] ?? "")) return;
  await commitPatch({ [field]: draft[field] });
}

async function runUndo() {
  const targetSessionId = session.value?.sessionId;
  if (!targetSessionId || readOnly.value) return;
  await enqueuePatch(async () => {
    const latest = session.value;
    if (!latest || latest.sessionId !== targetSessionId || readOnly.value || !canUndo.value) {
      return false;
    }
    try {
      const res = await host.transport.patch({
        sessionId: latest.sessionId,
        sessionVersion: latest.sessionVersion,
        ops: [{ op: "undo" }],
      });
      if (session.value?.sessionId !== targetSessionId) return false;
      latest.sessionVersion = res.sessionVersion;
      latest.docProps = res.docProps;
      dirty.value = res.dirty;
      canUndo.value = res.canUndo;
      canRedo.value = res.canRedo;
      syncDraft(res.docProps);
      return true;
    } catch (error) {
      handleActionError(error, "撤销失败");
      return false;
    }
  });
}

async function runRedo() {
  const targetSessionId = session.value?.sessionId;
  if (!targetSessionId || readOnly.value) return;
  await enqueuePatch(async () => {
    const latest = session.value;
    if (!latest || latest.sessionId !== targetSessionId || readOnly.value || !canRedo.value) {
      return false;
    }
    try {
      const res = await host.transport.patch({
        sessionId: latest.sessionId,
        sessionVersion: latest.sessionVersion,
        ops: [{ op: "redo" }],
      });
      if (session.value?.sessionId !== targetSessionId) return false;
      latest.sessionVersion = res.sessionVersion;
      latest.docProps = res.docProps;
      dirty.value = res.dirty;
      canUndo.value = res.canUndo;
      canRedo.value = res.canRedo;
      syncDraft(res.docProps);
      return true;
    } catch (error) {
      handleActionError(error, "重做失败");
      return false;
    }
  });
}

async function saveInPlace() {
  if (!session.value || readOnly.value || saving.value) return;
  saving.value = true;
  try {
    // 先等待由输入框失焦 `@change` 触发的在途 patch 完成，避免并发同版本提交触发 409 SESSION_VERSION
    while (inFlightPatch) {
      const ok = await inFlightPatch;
      if (!ok) return;
    }
    const current = session.value;
    if (!current || readOnly.value) return;
    const pending = collectPendingPatch(current);
    if (pending) {
      const ok = await commitPatch(pending);
      if (!ok) return;
    }
    const latest = session.value;
    if (!latest || readOnly.value) return;
    const res = await host.transport.save({
      sessionId: latest.sessionId,
      mode: "inPlace",
    });
    latest.revision = res.revision;
    latest.sizeBytes = res.sizeBytes;
    dirty.value = false;
    canUndo.value = false;
    canRedo.value = false;
    statusBanner.value = null;
    host.notify("文档已保存", "info");
    if (res.backupWarning) {
      host.notify(res.backupWarning, "warning");
    }
  } catch (error) {
    handleActionError(error, "保存文档失败");
  } finally {
    saving.value = false;
  }
}

async function openExternally() {
  if (props.source.kind !== "workspaceFile") return;
  try {
    await host.openExternally(props.source.path, props.source.directory);
  } catch (error) {
    host.notify(error instanceof Error ? error.message : "无法调用系统应用打开", "danger");
  }
}

function handleActionError(error: unknown, fallback: string) {
  if (error instanceof DocApiError) {
    if (error.code === "ESTALE") {
      statusBanner.value = {
        message: error.message || "文件已在外部修改，请重新载入或另存为副本",
        tone: "warning",
        allowReload: true,
      };
      return;
    }
    if (error.code === "SESSION_VERSION") {
      statusBanner.value = {
        message: "文档已被其他面板或 Agent 更新，请重新载入以同步最新版本",
        tone: "info",
        allowReload: true,
      };
      return;
    }
    host.notify(error.message || fallback, "danger");
    return;
  }
  host.notify(error instanceof Error ? error.message : fallback, "danger");
}

async function syncDocPropsFromServer(sessionId: string, expectedVersion: number) {
  try {
    const data = await host.transport.readRange<{ docProps?: DocProps }>({
      sessionId,
      range: { section: "docProps" },
    });
    const current = session.value;
    if (!current || current.sessionId !== sessionId || current.sessionVersion > expectedVersion) {
      return;
    }
    if (data && typeof data === "object" && !(data instanceof ArrayBuffer) && data.docProps) {
      current.docProps = data.docProps;
      syncDraft(data.docProps);
    }
  } catch {
    // 后台刷新失败时保留现有视图，待用户操作或重新载入再同步
  }
}

function handleEvent(event: DocEvent) {
  const current = session.value;
  if (!current || event.sessionId !== current.sessionId) return;
  if (event.type === "changed") {
    if (event.sessionVersion > current.sessionVersion) {
      current.sessionVersion = event.sessionVersion;
      dirty.value = true;
      void syncDocPropsFromServer(current.sessionId, event.sessionVersion);
    }
  } else if (event.type === "closed") {
    session.value = null;
    dirty.value = false;
    canUndo.value = false;
    canRedo.value = false;
    statusBanner.value = {
      message: "文档会话已关闭，可点击重新载入再次打开",
      tone: "info",
      allowReload: true,
    };
  } else if (event.type === "externalChange") {
    statusBanner.value = {
      message: "检测到磁盘上的原文件已被外部程序修改，保存前请先确认是否重新载入",
      tone: "warning",
      allowReload: true,
    };
  } else if (event.type === "workerLost") {
    statusBanner.value = {
      message: "文档解析子进程意外退出，正在自动恢复未保存内容…",
      tone: "warning",
    };
  } else if (event.type === "workerRecovered") {
    statusBanner.value = {
      message: "文档会话已自动恢复，未保存修改已重放",
      tone: "info",
    };
  } else if (event.type === "saved") {
    current.revision = event.revision;
    dirty.value = false;
  }
}

watch(() => props.source, () => {
  void openCurrent();
}, { deep: true });

onMounted(() => {
  if (bodyRef.value) detachIme = imeGuard.attach(bodyRef.value);
  unsubscribe = host.transport.subscribe(handleEvent);
  void openCurrent();
});

onBeforeUnmount(() => {
  unmounted = true;
  openSeq += 1;
  openController?.abort();
  detachIme?.();
  unsubscribe?.();
  void closeCurrent(true);
});
</script>

<style scoped lang="scss">
.docPropsBody {
  max-width: 680px;
  margin: 0 auto;
  padding: 20px 18px;
  display: flex;
  flex-direction: column;
  gap: 14px;

  .statusBanner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 12px;
    border-radius: 8px;
    font-size: 13px;

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .bannerAction {
      padding: 4px 10px;
      border-radius: 6px;
      border: 1px solid currentColor;
      background: transparent;
      color: inherit;
      font-size: 12px;
      cursor: pointer;
      flex-shrink: 0;
    }
  }

  .stateHint {
    padding: 28px 16px;
    text-align: center;
    font-size: 13px;
    color: var(--uiTextSecondary);

    &.errorText {
      color: var(--uiDangerText);
    }
  }

  .propsCard {
    background: var(--uiBgSurface);
    border: 1px solid var(--uiBorderDefault);
    border-radius: 12px;
    padding: 16px 18px;
    display: flex;
    flex-direction: column;
    gap: 14px;

    .metaHeader {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: 10px;
      padding-bottom: 10px;
      border-bottom: 1px solid var(--uiBorderSubtle);

      .metaChip {
        font-size: 11px;
        font-weight: 600;
        padding: 2px 8px;
        border-radius: 6px;
        background: var(--uiBrandContainer);
        color: var(--uiOnBrandContainer);
      }

      .metaText {
        font-size: 12px;
        color: var(--uiTextSecondary);
      }
    }

    .readonlyNotice {
      margin: 0;
      padding: 8px 10px;
      border-radius: 6px;
      background: var(--uiFillSubtle);
      font-size: 12px;
      color: var(--uiTextSecondary);
    }

    .propsForm {
      display: flex;
      flex-direction: column;
      gap: 12px;

      .fieldRow {
        display: flex;
        flex-direction: column;
        gap: 4px;

        .fieldLabel {
          font-size: 12px;
          color: var(--uiTextSecondary);
        }

        .fieldInput {
          width: 100%;
          box-sizing: border-box;
          padding: 7px 10px;
          border-radius: 8px;
          border: 1px solid var(--uiBorderDefault);
          background: var(--uiBgCanvas);
          color: var(--uiTextPrimary);
          font-size: 13px;
          font-family: inherit;

          &:focus {
            outline: none;
            border-color: var(--uiBrand);
          }

          &:disabled {
            opacity: 0.65;
            cursor: not-allowed;
          }
        }

        .fieldTextarea {
          resize: vertical;
          min-height: 68px;
        }
      }
    }
  }
}
</style>

<template>
  <section v-show="visible" class="agent" :class="{ harnessSurface: scope.surface === 'harness' }">
    <agentMenu
      v-if="!props.hideMenu"
      :key="conversationKey"
      :name="name"
      :history="history"
      :sessionFile="sessionFile"
      :parentFile="selectedConversation?.parentFile"
      :subAgents="selectedConversation?.subAgents"
      :currentArchived="currentArchived"
      :currentBusy="currentBusy"
      :runningFiles="runningFiles"
      :unreadFiles="unreadFiles"
      :loading="loading || historyLoading"
      @open-sub-agent="selectConversation"
      @back="backToParent"
      @new-chat="newConversation"
      @history="loadHistory(!initialized)"
      @select="selectConversation"
      @rename="renameConversation"
      @archive="archiveConversation"
      @remove="removeConversation"
      @close="visible = false">
      <template #actions><slot name="menuActions" /></template>
    </agentMenu>
    <conversation
      v-for="item in conversations"
      v-show="item.key === conversationKey"
      :key="item.key"
      :ref="instance => setConversationRef(item, instance)"
      :active="visible && item.key === conversationKey"
      :initialSession="item.session"
      :sessionFile="item.file"
      :subAgents="item.subAgents"
      :disabled="loading || !initialized"
      @session="setSessionFile(item, $event)"
      @event="receiveAgentEvent"
      @sent="updateConversationName(item, $event)"
      @busy="setConversationBusy(item, $event)"
      @forked="openForkedConversation"
      @openSubAgent="selectConversation"
      @settled="emit('turnSettled')" />
  </section>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, nextTick, onBeforeUnmount, ref, watch, type ComponentPublicInstance } from "vue";
import axios from "axios";
import { translate } from "@coda/i18n/vue";
import { toast } from "@/components/ui/toast";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { clientId } from "@/lib/projectLease";
import { harnessSession } from "@/lib/appMode";
import type { AgentConversation, AgentHistory, LiveSubAgent } from "./types";
import type { AgentEvent, AgentSubAgent } from "@coda/contracts/agent/types";
import agentMenu from "./menu.vue";
import conversation from "./conversation.vue";
import type { QuoteReplyItem } from "./conversation/quoteReply";
import { toolActivity } from "./harnessToolMeta";
import { useAgentScope } from "./scope";

const props = defineProps<{ hideMenu?: boolean }>();
export type AgentSessionState = {
  name: string;
  sessionFile?: string;
  parentFile?: string;
  subAgents: AgentSubAgent[];
  history: AgentHistory[];
  runningFiles: string[];
  loading: boolean;
  historyLoading: boolean;
  initialized: boolean;
};
const emit = defineEmits<{ stateChange: [state: AgentSessionState]; turnSettled: [] }>();
const visible = defineModel<boolean>({ default: false });
type OpenConversation = { key: number; name: string; file?: string; parentFile?: string; subAgents: LiveSubAgent[]; archived?: boolean; session: AgentConversation | null };
// ACT: 会话实例保留到工作区关闭，让切换后的回复继续接收流式内容。
const conversations = ref<OpenConversation[]>([]);
const conversationKey = ref(0);
const busyKeys = ref<Set<number>>(new Set());
const unreadFileSet = ref<Set<string>>(new Set());
const unreadFiles = computed(() => [...unreadFileSet.value]);
let resettingDirectory = false;
const selectedConversation = computed(() => conversations.value.find(item => item.key === conversationKey.value));
const runningFiles = computed(() => {
  const active: string[] = [];
  for (const item of conversations.value) {
    if (busyKeys.value.has(item.key)) active.push(item.file || "__draft__");
  }
  return active;
});
// ACT: 新对话是现有自动命名逻辑使用的保留值；仅翻译显示，不改变存储或比较值。
const name = computed(() => {
  const value = selectedConversation.value?.name;
  return value && value !== "新对话" ? value : translate("新对话");
});
const sessionFile = computed(() => selectedConversation.value?.file);
const currentArchived = computed(() => {
  const file = sessionFile.value;
  if (!file) return false;
  return history.value.find(item => item.file === file)?.archived ?? selectedConversation.value?.archived ?? false;
});
const currentBusy = computed(() => {
  void conversationRefSeq.value;
  const key = selectedConversation.value?.key;
  return key !== undefined ? Boolean(conversationRefs.get(key)?.isBusy()) : false;
});
const scope = useAgentScope();
const history = ref<AgentHistory[]>([]);
const loading = ref(false);
const historyLoading = ref(false);
const initialized = ref(false);
let requestId = 0;
let selectingRequest = false;
let nextConversationKey = 0;
const conversationRefs = new Map<number, InstanceType<typeof conversation>>();
const conversationRefSeq = ref(0);
const pendingEvents = new Map<number, AgentEvent[]>();
const archiveToasts = new Map<string, { close(): void }>();

function dismissArchiveToast(file?: string) {
  if (file) {
    const handle = archiveToasts.get(file);
    if (handle) {
      archiveToasts.delete(file);
      handle.close();
    }
    return;
  }
  for (const handle of archiveToasts.values()) {
    handle.close();
  }
  archiveToasts.clear();
}

// 还没有会话文件、没发过消息也不在回复中的对话，即空白的新对话；要开新对话时优先回到它，不再另开一个。
function idleDraft() {
  return conversations.value.find(item =>
    !item.file && !item.parentFile && !busyKeys.value.has(item.key) && !conversationRefs.get(item.key)?.hasMessages());
}

function showConversation(session: AgentConversation | null, activate = true) {
  const existing = session ? conversations.value.find(item => item.file === session.file) : idleDraft();
  if (existing) {
    if (activate) conversationKey.value = existing.key;
    return existing;
  }
  const key = ++nextConversationKey;
  const item = { key, name: session?.name || "新对话", file: session?.file, parentFile: session?.parentFile, subAgents: session?.subAgents ?? [], archived: session?.archived, session };
  conversations.value.push(item);
  if (activate) conversationKey.value = key;
  return conversations.value[conversations.value.length - 1]!;
}

function markUnread(file: string | undefined, unread: boolean) {
  if (!file) return;
  if (unreadFileSet.value.has(file) === unread) return;
  const next = new Set(unreadFileSet.value);
  if (unread) next.add(file);
  else next.delete(file);
  unreadFileSet.value = next;
}

function setConversationBusy(item: OpenConversation, active: boolean) {
  const has = busyKeys.value.has(item.key);
  if (has === active) return;
  const next = new Set(busyKeys.value);
  if (active) {
    next.add(item.key);
    markUnread(item.file, false);
  } else {
    next.delete(item.key);
    if (!resettingDirectory && item.file && !item.parentFile && (!visible.value || item.key !== conversationKey.value)) {
      markUnread(item.file, true);
    }
  }
  busyKeys.value = next;
}

function setConversationRef(item: OpenConversation, instance: Element | ComponentPublicInstance | null) {
  if (!instance) {
    if (conversationRefs.delete(item.key)) conversationRefSeq.value++;
    setConversationBusy(item, false);
    return;
  }
  const view = instance as InstanceType<typeof conversation>;
  if (conversationRefs.get(item.key) !== view) {
    conversationRefs.set(item.key, view);
    conversationRefSeq.value++;
  }
  for (const event of pendingEvents.get(item.key) ?? []) view.receiveEvent(event);
  pendingEvents.delete(item.key);
}

function deliverEvent(item: OpenConversation, event: AgentEvent) {
  const view = conversationRefs.get(item.key);
  if (view) view.receiveEvent(event);
  else {
    const events = pendingEvents.get(item.key) ?? [];
    events.push(event);
    pendingEvents.set(item.key, events);
  }
}

function receiveAgentEvent(event: AgentEvent) {
  if (event.type === "subAgent") {
    const parent = conversations.value.find(item => item.file === event.agent.parentFile);
    if (!parent) return;
    const current = parent.subAgents.find(agent => agent.file === event.agent.file);
    if (current) Object.assign(current, event.agent);
    else parent.subAgents.push(event.agent);
    if (event.agent.status === "running" && !conversations.value.some(item => item.file === event.agent.file)) {
      showConversation({ ...event.agent, parentFile: parent.file, messages: [], running: true }, false);
    }
    return;
  }
  if (event.type === "subAgentEvent") {
    const child = conversations.value.find(item => item.file === event.file);
    const agent = child && conversations.value.find(item => item.file === child.parentFile)?.subAgents.find(agent => agent.file === event.file);
    if (agent?.status === "running") {
      if (event.event.type === "error") Object.assign(agent, { status: "cancelled", result: event.event.message });
      else if (event.event.type === "tool" && event.event.tool.status === "running") agent.activity = toolActivity(event.event.tool);
    }
    if (child) deliverEvent(child, event.event);
    return;
  }
  if (event.type === "report") {
    const parent = conversations.value.find(item => item.file === event.parentFile);
    if (parent) deliverEvent(parent, event);
  }
}

function backToParent() {
  const file = selectedConversation.value?.parentFile;
  if (file) void selectConversation(file);
}

function updateConversationName(item: OpenConversation, prompt: string) {
  if (item.name !== "新对话") return;
  item.name = prompt.slice(0, 80);
  const entry = history.value.find(entry => entry.file === item.file);
  if (entry) entry.name = item.name;
}

function setSessionFile(item: OpenConversation, file: string) {
  item.file = file;
  if (item.parentFile) return;
  if (!history.value.some(entry => entry.file === file)) {
    history.value.unshift({ file, name: item.name, modified: new Date().toISOString(), messageCount: 0 });
  }
}

function openForkedConversation(session: AgentConversation) {
  if (!history.value.some(entry => entry.file === session.file)) {
    history.value.unshift({
      file: session.file,
      name: session.name,
      modified: new Date().toISOString(),
      messageCount: session.messages.length,
      archived: session.archived,
    });
  }
  showConversation(session);
  initialized.value = true;
}

async function newConversation() {
  const directory = scope.directory();
  if (!directory) return toast.warning("请先打开项目");
  // Harness：新对话先只在本页开一个空白草稿，发出第一条消息时才由后端建档并出现在左栏；还没发过的草稿再点新建时直接回到它。
  // 本地切换草稿不发网络请求，不应因后台历史列表刷新或切换旧会话中的读取而被静默拦下。
  if (scope.surface === "harness") {
    if (loading.value && !historyLoading.value) {
      if (!selectingRequest) return;
      requestId++;
      loading.value = false;
      selectingRequest = false;
    }
    showConversation(null);
    initialized.value = true;
    return;
  }
  if (loading.value || historyLoading.value) return;
  const currentRequest = ++requestId;
  loading.value = true;
  try {
    const { data } = await axios.post<{ code: number; data: AgentConversation; message?: string }>("/api/agent/create", {
      directory,
    }, { headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
    if (data.code !== 200) throw new Error(data.message || "新建对话失败");
    if (currentRequest !== requestId) return;
    const session = data.data;
    history.value.unshift({ file: session.file, name: session.name, modified: new Date().toISOString(), messageCount: 0 });
    showConversation(session);
    initialized.value = true;
  } catch (error) {
    if (currentRequest === requestId) toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || "新建对话失败"
      : error instanceof Error ? error.message : "新建对话失败");
  } finally {
    if (currentRequest === requestId) loading.value = false;
  }
}

async function readConversation(directory: string, file: string) {
  const { data } = await axios.get<{ code: number; data: AgentConversation; message?: string }>(clientApi.agentGet.path, {
    params: { directory, sessionFile: file }, headers: { "x-coda-workspace": "1" },
  });
  if (data.code !== 200) throw new Error(data.message || "读取对话失败");
  return data.data;
}

async function loadHistory(openLatest = false) {
  const directory = scope.directory();
  if (!directory || loading.value || historyLoading.value) return;
  const accept = scope.beginHistoryRead?.(directory);
  const currentRequest = ++requestId;
  historyLoading.value = true;
  loading.value = openLatest;
  try {
    const { data } = await axios.get<{ code: number; data: AgentHistory[]; message?: string }>("/api/agent/list", {
      params: { directory }, headers: { "x-coda-workspace": "1" },
    });
    if (data.code !== 200) throw new Error(data.message || "读取历史对话失败");
    if (currentRequest !== requestId) return;
    const rows = accept ? accept(data.data) : data.data;
    if (!rows) return;
    history.value = rows;
    // 首条回复结束前会话可能尚未落盘，仍允许从历史菜单切回。
    for (const item of conversations.value) if (item.file) setSessionFile(item, item.file);
    if (openLatest) {
      if (scope.surface === "harness") {
        // Harness 首次打开或重启后默认停在创建新对话页，不自动打开最近一条历史会话。
        showConversation(null);
      } else {
        const latest = data.data[0];
        const session = latest ? await readConversation(directory, latest.file) : null;
        if (currentRequest !== requestId) return;
        showConversation(session);
      }
      initialized.value = true;
    }
  } catch (error) {
    if (currentRequest === requestId) toast.error(error instanceof Error ? error.message : "读取历史对话失败");
  } finally {
    if (currentRequest === requestId) {
      historyLoading.value = false;
      loading.value = false;
    }
  }
}

async function selectConversation(file: string) {
  const directory = scope.directory();
  if (!directory || loading.value || historyLoading.value) return;
  if (file === sessionFile.value) {
    if (scope.surface === "harness") {
      const key = selectedConversation.value?.key;
      if (key !== undefined) void nextTick(() => conversationRefs.get(key)?.scrollToBottom());
    }
    return;
  }
  const existing = conversations.value.find(item => item.file === file);
  if (existing) {
    if (scope.surface === "harness") conversationRefs.get(existing.key)?.scrollToBottom();
    conversationKey.value = existing.key;
    if (scope.surface === "harness") void nextTick(() => conversationRefs.get(existing.key)?.scrollToBottom());
    return;
  }
  const currentRequest = ++requestId;
  loading.value = true;
  selectingRequest = true;
  try {
    const session = await readConversation(directory, file);
    if (currentRequest !== requestId) return;
    showConversation(session);
    initialized.value = true;
  } catch (error) {
    if (currentRequest === requestId) toast.error(error instanceof Error ? error.message : "读取对话失败");
  } finally {
    if (currentRequest === requestId) {
      loading.value = false;
      selectingRequest = false;
    }
  }
}

async function renameConversation(file: string, value: string) {
  const directory = scope.directory();
  const item = history.value.find(item => item.file === file);
  const nextName = value.trim();
  if (!directory || loading.value || historyLoading.value || (!item && file !== sessionFile.value)) return;
  if (!nextName || nextName.length > 80) return toast.warning("请输入 1–80 个字符的对话名称");
  if (nextName === (file === sessionFile.value ? name.value : item?.name)) return;
  const commit = scope.beginRename?.(directory, file);
  const currentRequest = ++requestId;
  loading.value = true;
  try {
    const { data } = await axios.patch<{ code: number; data: { name: string }; message?: string }>(clientApi.agentRename.path, {
      directory, sessionFile: file, name: nextName,
    }, { headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
    if (data.code !== 200) throw new Error(data.message || "重命名对话失败");
    if (commit && !commit(data.data.name)) return;
    if (currentRequest !== requestId) return;
    if (item) item.name = data.data.name;
    const opened = conversations.value.find(item => item.file === file);
    if (opened) opened.name = data.data.name;
  } catch (error) {
    if (currentRequest === requestId) toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || "重命名对话失败"
      : error instanceof Error ? error.message : "重命名对话失败");
  } finally {
    if (currentRequest === requestId) loading.value = false;
  }
}

async function setSessionArchived(directory: string, file: string, archived: boolean) {
  const { data } = await axios.patch<{ code: number; data: { file: string; archived: boolean }; message?: string }>("/api/agent/archive", {
    directory,
    sessionFile: file,
    archived,
  }, { headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
  if (data.code !== 200) throw new Error(data.message || (archived ? "归档对话失败" : "取消归档失败"));
  return data.data;
}

function applyArchiveState(file: string, archived: boolean) {
  history.value = history.value.map(item => (item.file === file ? { ...item, archived } : item));
  const opened = conversations.value.find(item => item.file === file);
  if (opened) opened.archived = archived;
}

async function archiveConversation(file: string, archived: boolean) {
  const directory = scope.directory();
  if (!directory) return false;
  if (!/^[\w-]+\.jsonl$/.test(file)) {
    toast.error("对话文件名无效");
    return false;
  }
  if (loading.value || historyLoading.value) {
    toast.warning("对话列表正在加载，请稍后再操作");
    return false;
  }
  if (
    archived
    && conversations.value.some(item => (item.file === file || item.parentFile === file) && conversationRefs.get(item.key)?.isBusy())
  ) {
    toast.warning("对话正在进行中，请等待结束后再归档");
    return false;
  }
  const wasCurrent = file === sessionFile.value || file === selectedConversation.value?.parentFile;
  const currentRequest = ++requestId;
  loading.value = true;
  try {
    const result = await setSessionArchived(directory, file, archived);
    if (currentRequest !== requestId) return false;
    applyArchiveState(file, result.archived);
    dismissArchiveToast(file);
    if (result.archived) {
      markUnread(file, false);
      if (wasCurrent) {
        if (scope.surface === "harness") {
          showConversation(null);
          initialized.value = true;
        } else {
          const nextActive = history.value.find(item => item.file !== file && !item.archived);
          if (nextActive) {
            const nextOpened = conversations.value.find(item => item.file === nextActive.file);
            if (nextOpened) {
              conversationKey.value = nextOpened.key;
            } else {
              const session = await readConversation(directory, nextActive.file);
              if (currentRequest !== requestId) return true;
              showConversation(session);
              initialized.value = true;
            }
          } else {
            showConversation(null);
            initialized.value = true;
          }
        }
      }
      const capturedDirectory = directory;
      const handle = toast.archive({
        onUndo: async () => {
          archiveToasts.delete(file);
          try {
            const restored = await setSessionArchived(capturedDirectory, file, false);
            if (scope.directory() !== capturedDirectory) return;
            applyArchiveState(file, restored.archived);
            if (wasCurrent && !currentBusy.value && (scope.surface !== "harness" || !sessionFile.value)) {
              const restoredOpened = conversations.value.find(item => item.file === file);
              if (restoredOpened) {
                conversationKey.value = restoredOpened.key;
              } else {
                void selectConversation(file);
              }
            }
          } catch (error) {
            toast.error(axios.isAxiosError(error)
              ? error.response?.data?.message || "取消归档失败"
              : error instanceof Error ? error.message : "取消归档失败");
            throw error;
          }
        },
        onComplete: () => {
          archiveToasts.delete(file);
        },
      });
      archiveToasts.set(file, handle);
    } else {
      toast.success("已恢复对话");
    }
    return true;
  } catch (error) {
    if (currentRequest === requestId) toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || (archived ? "归档对话失败" : "取消归档失败")
      : error instanceof Error ? error.message : (archived ? "归档对话失败" : "取消归档失败"));
    return false;
  } finally {
    if (currentRequest === requestId) loading.value = false;
  }
}

// 返回会话文件是否已删除。Harness 左栏的列表另行刷新，可能有本页历史里还没有的会话，照样删除；拒绝时给出原因，不悄悄跳过。
async function removeConversation(file: string) {
  const directory = scope.directory();
  if (!directory) return false;
  if (!/^[\w-]+\.jsonl$/.test(file)) {
    toast.error("对话文件名无效");
    return false;
  }
  // Coda for Work 至少保留一个对话；Harness 删光后回到空白新对话。
  if (scope.surface !== "harness" && history.value.length <= 1) return false;
  if (loading.value || historyLoading.value) {
    toast.warning("对话列表正在加载，请稍后再删除");
    return false;
  }
  const opened = conversations.value.find(item => item.file === file);
  if (opened && conversationRefs.get(opened.key)?.isBusy()) {
    toast.warning("对话正在进行中，请等待结束后再删除");
    return false;
  }
  const currentRequest = ++requestId;
  loading.value = true;
  try {
    await useWorkspaceFiles(directory).remove(`.agent/sessions/${file}`);
    if (currentRequest !== requestId) return true;
    dismissArchiveToast(file);
    history.value = history.value.filter(item => item.file !== file);
    markUnread(file, false);
    if (file === sessionFile.value) {
      showConversation(null);
      initialized.value = true;
    }
    conversations.value = conversations.value.filter(item => item.file !== file);
    return true;
  } catch (error) {
    if (currentRequest === requestId) toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || "移除历史对话失败"
      : error instanceof Error ? error.message : "移除历史对话失败");
    return false;
  } finally {
    if (currentRequest === requestId) loading.value = false;
  }
}

function stopAll() {
  for (const view of conversationRefs.values()) {
    if (view.isBusy()) view.stop();
  }
}

watch(() => scope.directory(), directory => {
  // 切换工程前先中止旧工程仍在进行中的对话流，避免释放租约或卸载前产生孤儿写入。
  resettingDirectory = true;
  try {
    stopAll();
    dismissArchiveToast();
    requestId++;
    selectingRequest = false;
    history.value = [];
    conversations.value = [];
    busyKeys.value = new Set();
    unreadFileSet.value = new Set();
    conversationRefs.clear();
    pendingEvents.clear();
    initialized.value = false;
    loading.value = false;
    historyLoading.value = false;
    showConversation(null);
  } finally {
    resettingDirectory = false;
  }
  if (visible.value && directory) void loadHistory(true);
}, { immediate: true });
watch([visible, sessionFile], ([shown, file]) => {
  if (shown && file) markUnread(file, false);
}, { immediate: true });
watch(visible, active => {
  if (active && !initialized.value) void loadHistory(true);
});
// bot 任务卡请求查看 harness 会话：打开面板，等历史加载完成后切到该会话。
// 委派的后续进展不会送到这里，已打开且本页未在发送的同一会话先移除，再重新读取最新内容。
watch(() => [harnessSession.value, initialized.value, loading.value, historyLoading.value] as const, ([request]) => {
  if (scope.kind !== "project" || !request || request.directory !== scope.directory()) return;
  visible.value = true;
  if (!initialized.value || loading.value || historyLoading.value) return;
  harnessSession.value = undefined;
  const opened = conversations.value.find(item => item.file === request.file);
  if (opened && !conversationRefs.get(opened.key)?.isBusy()) conversations.value = conversations.value.filter(item => item !== opened);
  void selectConversation(request.file);
}, { immediate: true });
watch(
  () => ({
    name: name.value,
    sessionFile: sessionFile.value,
    parentFile: selectedConversation.value?.parentFile,
    subAgents: selectedConversation.value?.subAgents ? [...selectedConversation.value.subAgents] : [],
    history: [...history.value],
    runningFiles: [...runningFiles.value],
    loading: loading.value,
    historyLoading: historyLoading.value,
    initialized: initialized.value,
  }),
  state => emit("stateChange", state),
  { immediate: true, deep: true },
);
onBeforeUnmount(() => {
  requestId++;
  dismissArchiveToast();
});
// 宿主扩展点：向当前打开的对话发送一条消息；加载中、没有对话、回复进行中或输入框里有主人未发送的草稿时返回 false。
function send(text: string) {
  const view = conversationRefs.get(conversationKey.value);
  if (!view || loading.value || !initialized.value || view.isBusy() || view.sendBlocked || view.hasDraft() || !text.trim()) return false;
  void view.sendPrompt(text);
  return true;
}
async function fillPrompt(prompt: string, options?: { append?: boolean }): Promise<boolean> {
  const view = conversationRefs.get(conversationKey.value);
  if (!view || loading.value || historyLoading.value || !initialized.value) return false;
  return Boolean(await view.fillPrompt?.(prompt, options));
}
async function addQuote(quote: QuoteReplyItem): Promise<boolean> {
  const view = conversationRefs.get(conversationKey.value);
  if (!view || loading.value || historyLoading.value || !initialized.value) return false;
  return Boolean(await view.addQuote?.(quote));
}
// 宿主扩展点（Harness 远程联调）：把远端来信投到已打开的那个会话（可以不在前台，回复照常在后台接收）；
// 会话没打开、加载中或正忙时返回 false，由 Harness 页面稍后再投。
function sendLink(link: { sessionFile: string; messageId: string; text: string; source: string; kind: "ask" | "tell"; hostId?: string }) {
  const item = conversations.value.find(conversation => conversation.file === link.sessionFile);
  const view = item && conversationRefs.get(item.key);
  if (!view || loading.value || !initialized.value) return false;
  const { sessionFile: _file, ...message } = link;
  return view.sendLink(message);
}
defineExpose({
  isBusy: () => [...conversationRefs.values()].some(view => view.isBusy()),
  stopAll,
  send,
  fillPrompt,
  addQuote,
  sendLink,
  newConversation,
  selectConversation,
  renameConversation,
  removeConversation,
  archiveConversation,
  loadHistory,
  backToParent,
  focusInput: () => conversationRefs.get(conversationKey.value)?.focusInput(),
});

</script>

<style scoped lang="scss">
.agent {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  box-sizing: border-box;
  padding-bottom: 8px;
  overflow: hidden;
  font-size: 13px;
  font-family: var(--uiFontSans);

  // Harness 中栏下三套内核输入浮岛统一距底 28px（composerStyle / messageInput.harnessSurface），不再叠加 8px 底垫。
  &.harnessSurface {
    padding-bottom: 0;
  }
}
</style>

import { computed, reactive, ref, watch } from "vue";
import type { HarnessLinkAuditEntry, HarnessLinkMessage, HarnessLinkStatus, HarnessRemoteEvent, HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";
import { samePath } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import * as api from "./linkApi";

// 远程联调的页面状态（设计 harnessRemoteLinkDesign §3、§9）：由 `GET /link` 与事件流里的 `link.*` 驱动，整页只有一份。
// 远端来信由联调会话所在的页面代办投递（§9.2）：会话空闲时带上 `linkMessageId` 发起回合，原文以宿主为准，一个编号只能消费一次。

export type LinkDelivery = { sessionFile: string; messageId: string; text: string; source: string; kind: "ask" | "tell"; hostId?: string };
export type LinkSessionRef = { directory: string; file?: string; title: string };

/** 联调设置里的终端标识，与宿主一致：tmux 终端用会话名（重新接入后终端编号会变），普通终端用编号。 */
export const linkTerminalKey = (item: HarnessRemoteTerminal) => (item.persistence === "tmux" && item.sessionName ? `tmux:${item.sessionName}` : item.terminalId);

const auditMax = 200;
// 投递后等宿主把来信标成「运行中」的时间；过了仍在排队（会话正忙、被别处抢先或宿主拒绝）就再投一次
const retryMs = 4000;
// 来信排队超过这个时间仍投不出去（联调会话没打开、在别的工程；会话就在前台只是正忙不算）就在状态条上提示主人
const stuckMs = 3000;
const pumpMs = 1500;

const links = ref<Record<string, HarnessLinkStatus>>({});
const messages = ref<Record<string, HarnessLinkMessage>>({});
const audits = ref<Record<string, HarnessLinkAuditEntry[]>>({});
// 开启 / 设置弹窗与联调面板当前对应的绑定。
const dialogId = ref("");
const panelId = ref("");
// 从中栏远程会话打开弹窗时，它所在的终端：弹窗预先选上；从别处打开时为空。
const dialogTerminalId = ref("");
// 投不出去的来信：编号 → 第一次投递失败的时间。
const stuck = ref<Record<string, number>>({});
const attempts = new Map<string, number>();
// 投递循环的时钟：让「投不出去超过一会儿」的判断随时间刷新。
const tick = ref(0);
let timer: ReturnType<typeof setInterval> | undefined;

export type LinkHooks = {
  sendLink?: (link: LinkDelivery) => boolean;
  currentSession?: () => LinkSessionRef | null;
  openSession?: (directory: string, file: string) => Promise<boolean>;
};

// Harness 页面挂载时接入：代办投递、读取当前会话、切到联调会话。Work 里的嵌入 Harness 与 /harness 主页面可能同时挂着，
// 按挂载顺序登记、用最后挂上的那一页；一页卸载只撤下自己那份，另一页随即接回。
const hooks = reactive<LinkHooks>({});
const hookStack: LinkHooks[] = [];

function applyHooks() {
  const top = hookStack.at(-1);
  hooks.sendLink = top?.sendLink;
  hooks.currentSession = top?.currentSession;
  hooks.openSession = top?.openSession;
}

/** 打开开启 / 设置弹窗；给了终端时预先选上它。 */
function openDialog(bindingId: string, terminalId = "") {
  dialogTerminalId.value = terminalId;
  dialogId.value = bindingId;
}

/** 登记页面的钩子，返回撤下函数（在页面卸载时调用）。 */
function registerHooks(set: LinkHooks) {
  hookStack.push(set);
  applyHooks();
  return () => {
    const index = hookStack.indexOf(set);
    if (index >= 0) hookStack.splice(index, 1);
    applyHooks();
  };
}

// 各绑定的联调会话交给同步层（`syncStore.linkSessions`）：点终端标签时只有终端所在绑定有联调会话，左侧才跳到该会话。
watch(links, current => {
  const next: Record<string, { directory: string; file: string }> = {};
  for (const item of Object.values(current)) {
    const { sessionDirectory, sessionFile } = item.settings;
    if (item.active && sessionDirectory && sessionFile) next[item.bindingId] = { directory: sessionDirectory, file: sessionFile };
  }
  useSyncStore().linkSessions.value = next;
});

const queuedOf = (bindingId: string) => Object.values(messages.value)
  .filter(item => item.bindingId === bindingId && item.state === "queued")
  .sort((a, b) => (a.position ?? 0) - (b.position ?? 0) || a.createdAt - b.createdAt);

function setRecord<T>(target: { value: Record<string, T> }, key: string, value: T | undefined) {
  const { [key]: _old, ...rest } = target.value;
  target.value = value === undefined ? rest : { ...rest, [key]: value };
}

function schedule() {
  const waiting = Object.values(messages.value).some(item => item.state === "queued");
  if (waiting && !timer) timer = setInterval(pump, pumpMs);
  if (!waiting && timer) {
    clearInterval(timer);
    timer = undefined;
  }
}

/** 每个联调投递队首的一条：同一联调已有来信在运行时等它结束（宿主也会拒绝并行投递）。 */
function pump() {
  schedule();
  const now = Date.now();
  tick.value = now;
  for (const link of Object.values(links.value)) {
    if (!link.active || link.paused) continue;
    if (Object.values(messages.value).some(item => item.bindingId === link.bindingId && item.state === "running")) continue;
    const head = queuedOf(link.bindingId)[0];
    // 投到联调当前设置的会话（主人中途换了联调会话时，排队的来信跟着换）
    const { sessionFile, sessionDirectory } = link.settings;
    if (!head || !sessionFile || !sessionDirectory) continue;
    if (now - (attempts.get(head.messageId) ?? 0) < retryMs) continue;
    attempts.set(head.messageId, now);
    const current = hooks.currentSession?.();
    const here = Boolean(current && samePath(current.directory, sessionDirectory));
    const delivered = here && Boolean(hooks.sendLink?.({
      sessionFile,
      messageId: head.messageId,
      text: head.text,
      source: head.source,
      kind: head.expectsReply ? "ask" : "tell",
      hostId: head.hostId,
    }));
    // 联调会话就在前台却投不进（主人自己的回合在跑、正在编辑等）：只是排队等它空下来，不算投不出去
    const waiting = !delivered && here && current?.file === sessionFile;
    if (delivered || waiting) setRecord(stuck, head.messageId, undefined);
    else if (!stuck.value[head.messageId]) setRecord(stuck, head.messageId, now);
  }
}

/** 事件流入口：处理联调事件，返回是否已消费。 */
function handleEvent(event: HarnessRemoteEvent) {
  if (event.type === "link.state") {
    setRecord(links, event.status.bindingId, event.status);
    if (!event.status.active) {
      for (const item of Object.values(messages.value)) if (item.bindingId === event.status.bindingId) setRecord(messages, item.messageId, undefined);
    }
  } else if (event.type === "link.audit") {
    audits.value = { ...audits.value, [event.bindingId]: [event.entry, ...(audits.value[event.bindingId] ?? [])].slice(0, auditMax) };
  } else if (event.type === "link.message") {
    const done = event.message.state === "done" || event.message.state === "failed";
    setRecord(messages, event.message.messageId, done ? undefined : event.message);
    if (event.message.state !== "queued") {
      attempts.delete(event.message.messageId);
      setRecord(stuck, event.message.messageId, undefined);
    }
  } else return false;
  pump();
  return true;
}

/** 新事件流建立：补齐开启中的联调与来信（停止的联调只保留事件里收到的原因）。 */
async function load() {
  try {
    const overview = await api.linkOverview();
    const next: Record<string, HarnessLinkStatus> = {};
    for (const item of Object.values(links.value)) if (!item.active) next[item.bindingId] = item;
    for (const item of overview.links) next[item.bindingId] = item;
    links.value = next;
    messages.value = Object.fromEntries(overview.messages.filter(item => item.state === "queued" || item.state === "running").map(item => [item.messageId, item]));
  } catch {
    // 旧宿主没有联调路由：保持空
  }
  pump();
}

async function loadAudit(bindingId: string) {
  try {
    audits.value = { ...audits.value, [bindingId]: (await api.linkAudit(bindingId)).slice(0, auditMax) };
  } catch {
    // 保留事件流里已收到的记录
  }
}

/** 投不出去超过 `stuckMs` 的队首来信（按绑定）：状态条据此提示「打开联调会话」。 */
const stuckBindings = computed(() => {
  const now = Math.max(tick.value, Date.now());
  const result = new Set<string>();
  for (const [messageId, since] of Object.entries(stuck.value)) {
    const item = messages.value[messageId];
    if (item?.state === "queued" && now - since >= stuckMs) result.add(item.bindingId);
  }
  return result;
});

export function useLinkStore() {
  return { links, messages, audits, dialogId, dialogTerminalId, panelId, openDialog, stuck, stuckBindings, hooks, registerHooks, queuedOf, handleEvent, load, loadAudit, pump };
}

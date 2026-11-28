import { sendBackgroundPost } from "./backgroundTurn";
import { isAccountVaultAuthorityExpected } from "@/utils/desktop/accountVaultAuthority";
import { resolve } from "node:path";
import { appOwner, formatGroupPost } from "@coda/bot";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { groupThreadPath } from "@/utils/bot/groupThread";

// 群聊协作的实时通道（docs/botMode.md「群聊实时协作」）：主持交出的成员在回合进行期间登记在这里，可以同时运行。
// 成员用 postToGroup 在群里发言，消息同时送达正在协作的其他成员：对方在 waitGroup 里等时直接唤醒，正在干活时作为插话在它下一步前送达。
// 主人在协作中途的话（追加给主持或单独传话）也经这里送到成员。
// ACT: 登记只在内存里、单进程；进程退出时还没送达的消息丢失（群里显示的发言已落盘）。需要跨进程时改为持久化收件箱。
export const groupTurnLimits = { posts: 30, waits: 30, waitSeconds: 300, maxWaitSeconds: 1800 };
// 群里显示的发言沿用成员状态回复的条目，会话读取时内容上限为 1000 字。
const displayLimit = 1000;
const groupPostType = "codaGroupPost";

export type GroupMember = { file: string; name: string };
// owner 为主人的话（没有 file）；direct 为协作中主人只对这一位说的。
type GroupPost = { name: string; file?: string; owner?: true; direct?: true; content: string; at: string };
// message 收到消息；queued 已有消息作为插话排队、本步结束后送到；othersDone 其他成员都已结束；allWaiting 所有人都在等、没人在干活；timeout 等待超时。
type WaitEnd = "message" | "queued" | "othersDone" | "allWaiting" | "timeout";
// ownerWords 是这次协作里送给它的主人原话，onOwnerWords 由成员回合登记，把它们记进本轮的审查依据。
// retry 是会话还没建好时补送收件箱的定时器。
type Slot = GroupMember & {
  inbox: GroupPost[]; posts: number; waits: number; wake?: (reason: WaitEnd) => void;
  ownerWords: string[]; onOwnerWords?: (text: string) => void;
  retry?: ReturnType<typeof setTimeout>;
  sending?: boolean;
  queued?: boolean;
};
const inboxRetryMs = 500;
type Room = { home: string; group: string; slots: Map<string, Slot>; publish: (speaker: GroupMember, content: string) => void };

const rooms = new Map<string, Room>();
const homePathKey = (path: string) => process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path);

export function isMemberInGroupRun(home: string, member: string): boolean {
  const targetHome = homePathKey(home);
  for (const room of rooms.values()) {
    if (homePathKey(room.home) === targetHome && room.slots.has(member)) return true;
  }
  return false;
}

function slotOf(group: string, member: string) {
  const room = rooms.get(group);
  const slot = room?.slots.get(member);
  if (!room || !slot) throw new Error("只有群聊主持交来的协作进行中才能在群里发言或等待");
  return { room, slot };
}

// 所有还在协作的成员都在等时没人会再发消息，全部唤醒，避免互相死等。
function wakeIfStalled(room: Room) {
  const slots = [...room.slots.values()];
  if (!slots.length || slots.some(slot => !slot.wake)) return;
  const reason = slots.length === 1 ? "othersDone" : "allWaiting";
  for (const slot of slots) slot.wake!(reason);
}

function activeSessionOf(room: Room, slot: Slot) {
  return getActiveAgentSession(groupThreadPath(room.home, room.group, slot.file));
}

// 已作为插话排队、还没送到模型的群消息：pi 要等当前这批工具执行完才送达，等待前要先放行，否则会被 waitGroup 挡住。
function hasQueuedPost(room: Room, slot: Slot) {
  if (slot.queued) { slot.queued = false; return true; }
  return activeSessionOf(room, slot)?.session?.hasQueuedCustomMessage(groupPostType) ?? false;
}

// 把收件箱里的消息送到成员：它在 waitGroup 里等时直接唤醒；回合正在运行时作为插话在它下一步前送达；
// 会话还没建好（刚被交到任务，还在准备模型与工具）时每 500 毫秒重试，建好后送进去，不必等它自己调用 postToGroup 或 waitGroup。
// 它正在收尾或已离开协作时不再重试，消息只留在群里。
async function flushInbox(room: Room, slot: Slot) {
  if (!slot.inbox.length || room.slots.get(slot.file) !== slot) return;
  if (slot.wake) {
    slot.wake("message");
    return;
  }
  if (isAccountVaultAuthorityExpected()) {
    if (slot.sending) return;
    slot.sending = true;
    try {
      while (slot.inbox.length && room.slots.get(slot.file) === slot) {
        const post = slot.inbox.shift()!;
        // 409 表示尚未入队，留给收件箱或下一次投递；连接中断后结果不确定，不能自动重发。
        const delivered = await sendBackgroundPost(`groups/${room.group.replace(/\.jsonl$/, "")}/${slot.file}`, formatGroupPost(post), post);
        if (!delivered) {slot.inbox.unshift(post);slot.retry ??= setTimeout(() => {slot.retry=undefined;void flushInbox(room,slot).catch(error=>console.error("群消息补送失败",error));},inboxRetryMs);break;}
        slot.queued = true;
        room.slots.get(slot.file)?.wake?.("queued");
      }
    } finally { slot.sending = false; }
    return;
  }
  const active = activeSessionOf(room, slot);
  if (active?.ending) return;
  if (!active?.session) {
    slot.retry ??= setTimeout(() => {
      slot.retry = undefined;
      void flushInbox(room, slot).catch(error => console.error("群聊协作消息补送失败", error));
    }, inboxRetryMs);
    return;
  }
  for (const post of slot.inbox.splice(0)) {
    try {
      await active.session.sendCustomMessage({ customType: groupPostType, content: formatGroupPost(post), display: false, details: post }, { deliverAs: "steer" });
      const waiting = room.slots.get(slot.file);
      if (waiting === slot) waiting.wake?.("queued");
    } catch (error) {
      console.error("群聊协作消息插入失败，改为放进收件箱", error);
      slot.inbox.push(post);
    }
  }
}

async function deliver(room: Room, slot: Slot, post: GroupPost) {
  slot.inbox.push(post);
  await flushInbox(room, slot);
}

// 主持交出任务时登记成员，回合结束后调用返回的函数注销；publish 把成员的发言显示到群里。
export function joinGroupRun(home: string, group: string, member: GroupMember, publish: Room["publish"]) {
  let room = rooms.get(group);
  if (!room) rooms.set(group, room = { home, group, slots: new Map(), publish });
  room.publish = publish;
  if (room.slots.has(member.file)) throw new Error(`${member.name} 正在处理群里的另一项任务，等它回复后再交`);
  const joined = room;
  const slot: Slot = { file: member.file, name: member.name, inbox: [], posts: 0, waits: 0, ownerWords: [] };
  joined.slots.set(member.file, slot);
  return () => {
    if (joined.slots.get(member.file) !== slot) return;
    clearTimeout(slot.retry);
    joined.slots.delete(member.file);
    if (!joined.slots.size) {
      if (rooms.get(group) === joined) rooms.delete(group);
      return;
    }
    wakeIfStalled(joined);
  };
}

// 成员回合建好审查依据后登记：先补上登记前已送来的主人原话，之后的随到随记。不在协作中时什么都不做。
export function listenOwnerWords(group: string, member: string, listener: (text: string) => void) {
  const slot = rooms.get(group)?.slots.get(member);
  if (!slot) return;
  slot.ownerWords.forEach(listener);
  slot.onOwnerWords = listener;
}

// 主人在协作中途的话：追加给主持时送给所有正在协作的成员（member 为空），单独传话只送给这一位；返回收到的成员名。
// 先记进对方本轮的主人原话，再送达，与主人在回复中追加给主持一样作为自动审查的依据。
export async function deliverOwnerMessage(group: string, content: string, member?: string) {
  const room = rooms.get(group);
  if (!room) return [];
  const targets = [...room.slots.values()].filter(slot => !member || slot.file === member);
  const post: GroupPost = { name: appOwner.name, owner: true, ...(member ? { direct: true as const } : {}), content, at: new Date().toISOString() };
  for (const target of targets) {
    target.ownerWords.push(content);
    target.onOwnerWords?.(content);
    await deliver(room, target, post);
  }
  return targets.map(item => item.name);
}

// 在群里发言并送达协作中的成员；to 不传时发给所有其他正在协作的成员，传空数组时只在群里显示。顺带取回收件箱里还没送达给自己的消息。
export async function postGroupMessage(group: string, member: string, content: string, to?: readonly GroupMember[]) {
  const { room, slot } = slotOf(group, member);
  if (slot.posts >= groupTurnLimits.posts) throw new Error(`这次协作你已在群里发言 ${groupTurnLimits.posts} 条，请直接收尾，把结论写进最终回复`);
  slot.posts++;
  const others = [...room.slots.values()].filter(item => item !== slot);
  const targets = to ? others.filter(item => to.some(target => target.file === item.file)) : others;
  const mention = to?.length ? `${to.map(item => `@${item.name}`).join(" ")} ` : "";
  room.publish(slot, `${mention}${content}`.slice(0, displayLimit));
  const post: GroupPost = { file: slot.file, name: slot.name, content, at: new Date().toISOString() };
  for (const target of targets) await deliver(room, target, post);
  return {
    delivered: targets.map(item => item.name),
    // 已结束或这一轮没被交到任务的成员收不到，消息只留在群里。
    notInCollab: (to ?? []).filter(item => !others.some(other => other.file === item.file)).map(item => item.name),
    received: slot.inbox.splice(0),
  };
}

// 等其他成员发来的消息：收件箱有消息立即返回；其他人都结束或都在等时不再等。
export async function waitGroupMessages(group: string, member: string, seconds: number, signal?: AbortSignal) {
  const { room, slot } = slotOf(group, member);
  if (slot.wake) throw new Error("已经在等群消息了");
  if (slot.waits >= groupTurnLimits.waits) throw new Error(`这次协作你已等待 ${groupTurnLimits.waits} 次，请按已有信息收尾`);
  signal?.throwIfAborted();
  slot.waits++;
  let reason: WaitEnd = "message";
  const queued = !slot.inbox.length && await hasQueuedPost(room, slot);
  signal?.throwIfAborted();
  if (queued) reason = "queued";
  else if (!slot.inbox.length) {
    let cleanup = () => {};
    reason = await new Promise<WaitEnd>(resolve => {
      const onAbort = () => resolve("timeout");
      const timer = setTimeout(() => resolve("timeout"), seconds * 1000);
      cleanup = () => { clearTimeout(timer); signal?.removeEventListener("abort", onAbort); };
      signal?.addEventListener("abort", onAbort, { once: true });
      slot.wake = resolve;
      wakeIfStalled(room);
    }).finally(() => {
      cleanup();
      slot.wake = undefined;
    });
  }
  signal?.throwIfAborted();
  const messages = slot.inbox.splice(0);
  return {
    reason: messages.length ? "message" as const : reason,
    messages,
    others: [...room.slots.values()].filter(item => item !== slot).map(item => ({ name: item.name, file: item.file, waiting: Boolean(item.wake) })),
  };
}

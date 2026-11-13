import { formatGroupPost } from "@coda/bot";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { groupThreadPath } from "@/utils/bot/groupThread";

// 群聊协作的实时通道（docs/botMode.md「群聊实时协作」）：主持交出的成员在回合进行期间登记在这里，可以同时运行。
// 成员用 postToGroup 在群里发言，消息同时送达正在协作的其他成员：对方在 waitGroup 里等时直接唤醒，正在干活时作为插话在它下一步前送达。
// ACT: 登记只在内存里、单进程；进程退出时还没送达的消息丢失（群里显示的发言已落盘）。需要跨进程时改为持久化收件箱。
export const groupTurnLimits = { posts: 30, waits: 30, waitSeconds: 300, maxWaitSeconds: 1800 };
// 群里显示的发言沿用成员状态回复的条目，会话读取时内容上限为 1000 字。
const displayLimit = 1000;
const groupPostType = "codaGroupPost";

export type GroupMember = { file: string; name: string };
type GroupPost = GroupMember & { content: string; at: string };
// message 收到消息；queued 已有消息作为插话排队、本步结束后送到；othersDone 其他成员都已结束；allWaiting 所有人都在等、没人在干活；timeout 等待超时。
type WaitEnd = "message" | "queued" | "othersDone" | "allWaiting" | "timeout";
type Slot = GroupMember & { inbox: GroupPost[]; posts: number; waits: number; wake?: (reason: WaitEnd) => void };
type Room = { home: string; group: string; slots: Map<string, Slot>; publish: (speaker: GroupMember, content: string) => void };

const rooms = new Map<string, Room>();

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
  const queued = activeSessionOf(room, slot)?.session?.agent.peekQueuedMessages() ?? [];
  return queued.some(message => (message as { customType?: unknown }).customType === groupPostType);
}

async function deliver(room: Room, slot: Slot, post: GroupPost) {
  if (slot.wake) {
    slot.inbox.push(post);
    slot.wake("message");
    return;
  }
  const active = activeSessionOf(room, slot);
  // 会话还没建好或正在收尾时放进收件箱，它下次发言或等待时一并取回。
  if (!active?.session || active.ending) {
    slot.inbox.push(post);
    return;
  }
  try {
    await active.session.sendCustomMessage({ customType: groupPostType, content: formatGroupPost(post), display: false, details: post }, { deliverAs: "steer" });
  } catch (error) {
    console.error("群聊协作消息插入失败，改为放进收件箱", error);
    slot.inbox.push(post);
  }
}

// 主持交出任务时登记成员，回合结束后调用返回的函数注销；publish 把成员的发言显示到群里。
export function joinGroupRun(home: string, group: string, member: GroupMember, publish: Room["publish"]) {
  let room = rooms.get(group);
  if (!room) rooms.set(group, room = { home, group, slots: new Map(), publish });
  room.publish = publish;
  if (room.slots.has(member.file)) throw new Error(`${member.name} 正在处理群里的另一项任务，等它回复后再交`);
  const joined = room;
  const slot: Slot = { file: member.file, name: member.name, inbox: [], posts: 0, waits: 0 };
  joined.slots.set(member.file, slot);
  return () => {
    if (joined.slots.get(member.file) !== slot) return;
    joined.slots.delete(member.file);
    if (!joined.slots.size) {
      if (rooms.get(group) === joined) rooms.delete(group);
      return;
    }
    wakeIfStalled(joined);
  };
}

// 在群里发言并送达协作中的成员；to 为空时发给所有其他正在协作的成员。顺带取回收件箱里还没送达给自己的消息。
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
  if (!slot.inbox.length && hasQueuedPost(room, slot)) reason = "queued";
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

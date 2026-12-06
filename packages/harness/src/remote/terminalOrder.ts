import { ref } from "vue";
import type { HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";

/**
 * 会话横条里终端标签的手动排序（拖动标签左右排），按主机存本机 localStorage。
 * tmux 终端按受管会话名记：转入后台再接入、或 Coda 重启后重新接入，仍回到原来的位置；普通终端按终端 id 记，只在本次运行内有意义。
 * 没记过位置的终端（新开的）排在已排序的之后，彼此仍按打开先后。
 */
type Orders = Record<string, string[]>;

const storageKey = "coda.harness.terminalOrder";
/** 每台主机最多记住的条目数（超出时丢弃排在最后的、已不在横条上的会话）。 */
const maxPerHost = 40;

function load(): Orders {
  try {
    const parsed: unknown = JSON.parse(globalThis.localStorage?.getItem(storageKey) ?? "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(
      Object.entries(parsed as Record<string, unknown>)
        .filter((entry): entry is [string, unknown[]] => Array.isArray(entry[1]))
        .map(([hostId, keys]) => [hostId, keys.filter((key): key is string => typeof key === "string")]),
    );
  } catch {
    return {};
  }
}

const orders = ref<Orders>(load());

function save(next: Orders) {
  orders.value = next;
  try {
    globalThis.localStorage?.setItem(storageKey, JSON.stringify(next));
  } catch {
    // 存储不可用（隐私模式、配额满）时只在本次运行内记住。
  }
}

/** 排序用的稳定键：tmux 终端用会话名（跨重启不变），其余用终端 id。 */
export function orderKey(terminal: HarnessRemoteTerminal) {
  return terminal.sessionName ? `s:${terminal.sessionName}` : `t:${terminal.terminalId}`;
}

/** 按记住的位置排好该主机的终端；`list` 本身按打开先后排列。 */
export function sortTerminals(hostId: string, list: HarnessRemoteTerminal[]) {
  const saved = orders.value[hostId];
  if (!saved?.length) return list;
  const rank = new Map(saved.map((key, index) => [key, index]));
  return list
    .map((item, index) => ({ item, index, rank: rank.get(orderKey(item)) ?? Number.POSITIVE_INFINITY }))
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map(entry => entry.item);
}

/**
 * 记下拖动后的顺序：`keys` 是横条上当前全部终端的新顺序。
 * 不在横条上的会话（转入后台的）保留原来的相对位置排在后面，以便接回时归位；不在横条上的普通终端已不会再出现，直接丢弃。
 */
export function saveOrder(hostId: string, keys: string[]) {
  const shown = new Set(keys);
  const kept = (orders.value[hostId] ?? []).filter(key => !shown.has(key) && key.startsWith("s:"));
  save({ ...orders.value, [hostId]: [...keys, ...kept].slice(0, maxPerHost) });
}

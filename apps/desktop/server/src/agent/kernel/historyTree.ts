import { randomUUID } from "node:crypto";
import { resolve } from "node:path";
import type { HostHistory, HostHistoryEntry, HostHistoryRow } from "@coda/agent-kernel";
import { historySelection } from "./historyProjection";
import { contextTokens } from "./historyEstimate";

export type HistoryHeader = Extract<HostHistoryRow, { type: "session" }>;
type Body<T> = T extends HostHistoryEntry ? Omit<T, "id" | "parentId" | "timestamp"> : never;
export const newHeader = (cwd: string, parentSession?: string): HistoryHeader => ({ type: "session", version: 3,
  id: Bun.randomUUIDv7(), timestamp: new Date().toISOString(), cwd: resolve(cwd), parentSession });

type Tree = { commit(entry: HostHistoryEntry): void; revision: number };
const trees = new WeakMap<HostHistory, Tree>();
export function historyTree(history: HostHistory): Tree {
  const tree = trees.get(history);
  if (!tree) throw new Error("会话历史没有绑定宿主");
  return tree;
}

// 原生回灌保留产品持有的 history 引用。所有写入先提交，再发布新的索引和 leaf。
export function bindTree(rows: HostHistoryRow[], path?: string, persist?: (entry: HostHistoryEntry) => void, existing?: HostHistory): HostHistory {
  const [header, ...entries] = rows;
  if (header?.type !== "session") throw new Error("会话文件无效");
  const byId = new Map<string, HostHistoryEntry>();
  let name: string | undefined;
  function index(entry: HostHistoryEntry) {
    byId.set(entry.id, entry);
    if (entry.type === "session_info") name = entry.name?.trim() || undefined;
  }
  for (const entry of entries) {
    if (entry.type === "session" || byId.has(entry.id) || entry.parentId !== null && !byId.has(entry.parentId)) throw new Error("会话条目或父分支无效");
    index(entry);
  }
  let leaf = entries.at(-1)?.id ?? null;
  const tree: Tree = { revision: 0, commit(entry) {
    if (byId.has(entry.id) || entry.parentId !== null && !byId.has(entry.parentId)) throw new Error("会话条目或父分支无效");
    persist?.(entry);
    index(entry);
    leaf = entry.id;
    tree.revision++;
  } };
  function append(body: Body<HostHistoryEntry>): string {
    let id = randomUUID().slice(0, 8);
    while (byId.has(id)) id = randomUUID();
    tree.commit({ ...body, id, parentId: leaf, timestamp: new Date().toISOString() });
    return id;
  }
  const view: HostHistory = {
    getSessionId: () => header.id,
    getSessionFile: () => path,
    getParentSession: () => header.parentSession,
    getSessionName: () => name,
    getLeafId: () => leaf,
    getEntry: id => byId.get(id), getEntries: () => [...byId.values()],
    snapshot: () => [header, ...byId.values()],
    getBranch() {
      const branch: HostHistoryEntry[] = [];
      for (let id = leaf; id !== null;) {
        const entry = byId.get(id)!;
        branch.push(entry);
        id = entry.parentId;
      }
      return branch.reverse();
    },
    contextTokens: () => contextTokens(view), selection: () => historySelection(view),
    branch(id) { if (!byId.has(id)) throw new Error(`找不到会话条目 ${id}`); leaf = id; },
    resetLeaf() { leaf = null; },
    appendCustomEntry: (customType, data) => append({ type: "custom", customType, data }),
    appendCustomMessageEntry: (customType, content, display, details) => append({ type: "custom_message", customType, content, display, details }),
    appendMessage: message => append({ type: "message", message }),
    appendModelChange: (provider, modelId) => append({ type: "model_change", provider, modelId }),
    appendThinkingLevelChange: thinkingLevel => append({ type: "thinking_level_change", thinkingLevel }),
    appendSessionInfo: name => append({ type: "session_info", name: name.replace(/[\r\n]+/g, " ").trim() }),
  };
  const history = existing ? Object.assign(existing, view) : view;
  trees.set(history, tree);
  return history;
}

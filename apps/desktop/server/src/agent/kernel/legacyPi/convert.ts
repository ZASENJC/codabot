import type { SessionEntry } from "@coda/contracts/sessionFile";
import { readCodaSession, readRows } from "../sessionFile";
import { convertPiEntry, convertPiHeader, restorePiEntry, restorePiHeader } from "./mapping";

// 不走遞迴 deepEqual；自由資料可能比 JS 呼叫堆疊深，物件鍵順序不影響 JSON 值。
function equalJson(left: unknown, right: unknown) {
  const stack: [unknown, unknown][] = [[left, right]];
  while (stack.length) {
    const [a, b] = stack.pop()!;
    if (Object.is(a, b)) continue;
    if (a === null || b === null || typeof a !== "object" || typeof b !== "object" || Array.isArray(a) !== Array.isArray(b)) return false;
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    for (const key of keys) {
      if (!Object.hasOwn(b, key)) return false;
      stack.push([Reflect.get(a, key), Reflect.get(b, key)]);
    }
  }
  return true;
}

// readCodaSession 已核对引用存在。编辑还必须指向本分支的可编辑祖先，标签与分支摘要可以跨分支。
export function checkContextEditTargets(entries: SessionEntry[]): void {
  const edits = entries.filter(entry => entry.type === "contextEdit");
  if (!edits.length) return;
  const byId = new Map(entries.map(entry => [entry.id, entry]));
  for (const edit of edits) {
    const target = byId.get(edit.targetId)!;
    let ancestor = edit.parentId;
    while (ancestor !== null && ancestor !== target.id) ancestor = byId.get(ancestor)!.parentId;
    if (ancestor === null || !(target.type === "customMessage" || target.type === "toolResult" || target.type === "message" && target.role !== "system")) {
      throw new Error("invalid_context_edit_target");
    }
  }
}

export function convertPiSession(input: Uint8Array): Uint8Array {
  const lines: string[] = [];
  readRows(input, (source, index) => {
    lines.push(JSON.stringify(index ? convertPiEntry(source) : convertPiHeader(source)));
  });
  const output = new TextEncoder().encode(lines.join("\n") + "\n");
  // 由最終位元組重讀，先核對全樹（含非活動分支、引用與壓縮保留祖先），再對每列做無損反投影。
  const session = readCodaSession(output);
  checkContextEditTargets(session.entries);
  readRows(input, (source, index) => {
    const entry = session.entries[index - 1];
    const restored = entry ? restorePiEntry(entry) : restorePiHeader(session.header);
    if (!equalJson(source, restored)) throw new Error("lossy_projection");
  });
  return output;
}

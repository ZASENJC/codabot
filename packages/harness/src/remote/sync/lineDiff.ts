// 简易行级 diff（最长公共子序列），供待审 / 冲突 / 待推回的对比视图使用。
export type DiffLine = { kind: "same" | "add" | "del"; text: string; before?: number; after?: number };
export type DiffRow = DiffLine | { kind: "gap"; hidden: number };

const maxCells = 4_000_000;
const contextLines = 3;

function splitLines(text: string) {
  if (!text) return [];
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  if (lines.at(-1) === "") lines.pop();
  return lines;
}

// 中间段先用 LCS 表求公共子序列；过大时退化为整段替换，避免卡住界面。
function diffMiddle(before: string[], after: string[]): { kind: "same" | "add" | "del"; text: string }[] {
  const n = before.length;
  const m = after.length;
  if (!n) return after.map(text => ({ kind: "add" as const, text }));
  if (!m) return before.map(text => ({ kind: "del" as const, text }));
  if (n * m > maxCells) return [...before.map(text => ({ kind: "del" as const, text })), ...after.map(text => ({ kind: "add" as const, text }))];
  const width = m + 1;
  const table = new Uint32Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i -= 1) {
    for (let j = m - 1; j >= 0; j -= 1) {
      table[i * width + j] = before[i] === after[j]
        ? table[(i + 1) * width + j + 1]! + 1
        : Math.max(table[(i + 1) * width + j]!, table[i * width + j + 1]!);
    }
  }
  const out: { kind: "same" | "add" | "del"; text: string }[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (before[i] === after[j]) { out.push({ kind: "same", text: before[i]! }); i += 1; j += 1; }
    else if (table[(i + 1) * width + j]! >= table[i * width + j + 1]!) { out.push({ kind: "del", text: before[i]! }); i += 1; }
    else { out.push({ kind: "add", text: after[j]! }); j += 1; }
  }
  while (i < n) out.push({ kind: "del", text: before[i++]! });
  while (j < m) out.push({ kind: "add", text: after[j++]! });
  return out;
}

/** 逐行对比，附带两侧行号。 */
export function diffLines(beforeText: string, afterText: string): DiffLine[] {
  const before = splitLines(beforeText);
  const after = splitLines(afterText);
  let head = 0;
  while (head < before.length && head < after.length && before[head] === after[head]) head += 1;
  let tail = 0;
  while (tail < before.length - head && tail < after.length - head && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail += 1;
  const ops = [
    ...before.slice(0, head).map(text => ({ kind: "same" as const, text })),
    ...diffMiddle(before.slice(head, before.length - tail), after.slice(head, after.length - tail)),
    ...before.slice(before.length - tail).map(text => ({ kind: "same" as const, text })),
  ];
  let b = 0;
  let a = 0;
  return ops.map(op => {
    if (op.kind === "same") { b += 1; a += 1; return { ...op, before: b, after: a }; }
    if (op.kind === "del") { b += 1; return { ...op, before: b }; }
    a += 1;
    return { ...op, after: a };
  });
}

/** 折叠远离改动的未变行，仅保留上下文。 */
export function collapseDiff(lines: DiffLine[]): DiffRow[] {
  const keep = new Array<boolean>(lines.length).fill(false);
  lines.forEach((line, index) => {
    if (line.kind === "same") return;
    for (let k = Math.max(0, index - contextLines); k <= Math.min(lines.length - 1, index + contextLines); k += 1) keep[k] = true;
  });
  const rows: DiffRow[] = [];
  let hidden = 0;
  lines.forEach((line, index) => {
    if (keep[index]) {
      if (hidden) { rows.push({ kind: "gap", hidden }); hidden = 0; }
      rows.push(line);
    } else hidden += 1;
  });
  if (hidden) rows.push({ kind: "gap", hidden });
  return rows;
}

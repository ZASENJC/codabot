import type { HarnessRemoteGitCounts, HarnessRemoteGitEntry } from "@coda/contracts/harnessRemote";

export type DiffLineKind = "add" | "del" | "hunk" | "meta" | "context";
export type DiffLine = { kind: DiffLineKind; text: string };

/** 单次最多渲染的差异行数，超出部分提示截断。 */
export const diffLinesMax = 4000;

/**
 * 把统一差异文本拆成带类别的行；远端输出不可信，调用方只能以纯文本渲染。
 * 每个文件段在首个 `@@` 之前都是头部元信息（含 `---` / `+++`），之后以首字符区分增删。
 */
export function classifyDiff(text: string): { lines: DiffLine[]; clipped: boolean } {
  const lines: DiffLine[] = [];
  let inHunk = false;
  let start = 0;
  while (start <= text.length && lines.length < diffLinesMax) {
    const end = text.indexOf("\n", start);
    const stop = end < 0 ? text.length : end;
    const line = text.slice(start, stop);
    if (end < 0 && line === "") break;
    if (line.startsWith("diff --git ") || line.startsWith("diff --cc ")) inHunk = false;
    const kind: DiffLineKind = line.startsWith("@@") ? "hunk" : !inHunk ? "meta" : line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "context";
    if (kind === "hunk") inHunk = true;
    lines.push({ kind, text: line });
    if (end < 0) break;
    start = end + 1;
  }
  return { lines, clipped: start < text.length && lines.length >= diffLinesMax };
}

/** 增删行数文案；二进制文件显示「二进制」。 */
export function countText(counts: HarnessRemoteGitCounts | null): string {
  if (!counts) return "";
  if (counts.added === null || counts.removed === null) return "二进制";
  return `+${counts.added} −${counts.removed}`;
}

const letterTexts: Record<string, string> = { M: "已修改", A: "新增", D: "已删除", R: "重命名", C: "复制", T: "类型变更", U: "冲突", "?": "未跟踪" };
export const letterTitle = (letter: string) => letterTexts[letter] ?? "改动";

export type GitGroup = "staged" | "unstaged" | "untracked";

export type GitRow = { key: string; group: GitGroup; letter: string; entry: HarnessRemoteGitEntry; counts: HarnessRemoteGitCounts | null };

/** 把状态条目按「已暂存 / 未暂存 / 未跟踪」分组；同一文件两侧都有改动时出现在两组里。 */
export function groupEntries(entries: HarnessRemoteGitEntry[]): Record<GitGroup, GitRow[]> {
  const groups: Record<GitGroup, GitRow[]> = { staged: [], unstaged: [], untracked: [] };
  for (const entry of entries) {
    if (entry.untracked) {
      groups.untracked.push({ key: `untracked:${entry.path}`, group: "untracked", letter: "?", entry, counts: null });
      continue;
    }
    if (entry.index && !entry.conflicted) groups.staged.push({ key: `staged:${entry.path}`, group: "staged", letter: entry.index, entry, counts: entry.staged });
    if (entry.worktree || entry.conflicted) {
      const letter = entry.conflicted ? "U" : entry.worktree;
      groups.unstaged.push({ key: `unstaged:${entry.path}`, group: "unstaged", letter, entry, counts: entry.unstaged });
    }
  }
  return groups;
}

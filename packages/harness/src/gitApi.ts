import axios from "axios";

export type GitStatusEntry = {
  path: string;
  oldPath?: string | null;
  indexStatus: string;
  worktreeStatus: string;
  staged: boolean;
  unstaged: boolean;
  untracked: boolean;
  conflicted: boolean;
  added?: number | null;
  removed?: number | null;
  binary: boolean;
  /** 工作区有改动时文件此刻的磁盘状态标记，放弃修改时原样带回。 */
  revision?: string;
};

export type GitFileAction = "stage" | "unstage" | "discard";

export type GitStatusPayload = {
  isRepo: boolean;
  gitAvailable: boolean;
  summaryOnly?: boolean;
  reason?: string;
  branch?: string;
  upstream?: string | null;
  ahead?: number;
  behind?: number;
  detached?: boolean;
  unborn?: boolean;
  prefix?: string;
  repoRoot?: string;
  truncated?: boolean;
  totalAdded: number;
  totalRemoved: number;
  /** 有已暂存的改动时暂存内容的标记，提交时原样带回。 */
  stagedRevision?: string | null;
  entries: GitStatusEntry[];
};

export type GitDiffScope = "all" | "staged" | "unstaged";

export type GitDiffPayload = {
  path: string;
  scope: GitDiffScope;
  untracked: boolean;
  binary: boolean;
  truncated: boolean;
  added: number;
  removed: number;
  diff: string;
};

export type GitBranchEntry = {
  name: string;
  kind: "local" | "remote";
  current: boolean;
  upstream?: string | null;
  inOtherWorktree?: boolean;
};

export type GitBranchesPayload = {
  isRepo: boolean;
  current: string;
  detached: boolean;
  remoteTruncated?: boolean;
  branches: GitBranchEntry[];
};

export type GitCheckoutPayload = {
  branch: string;
  created: boolean;
};

export type DiffSegment = { text: string; strong?: boolean };

export type DiffCodeRow = {
  kind: "context" | "add" | "del";
  oldLine?: number;
  newLine?: number;
  segments: DiffSegment[];
};

export type ParsedDiffHunk = {
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  contextHeading: string;
  rows: DiffCodeRow[];
};

const headers = { "x-coda-workspace": "1" };

function unwrapMessage(error: unknown, fallback: string): string {
  if (axios.isAxiosError<{ message?: string }>(error)) {
    const msg = error.response?.data?.message;
    if (typeof msg === "string" && msg.trim()) return msg;
  }
  return error instanceof Error && error.message ? error.message : fallback;
}

export function isAbortError(error: unknown): boolean {
  return axios.isCancel(error) || (error instanceof Error && error.name === "AbortError");
}

export async function fetchGitStatus(
  directory: string,
  signal?: AbortSignal,
  options?: { summaryOnly?: boolean },
): Promise<GitStatusPayload> {
  try {
    const params: Record<string, string> = { directory };
    if (options?.summaryOnly) params.summaryOnly = "true";
    const { data } = await axios.get<{ code: number; data: GitStatusPayload; message?: string }>(
      "/api/harness/git/status",
      { params, headers, signal },
    );
    if (data.code !== 200) throw new Error(data.message || "读取 Git 状态失败");
    return data.data;
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new Error(unwrapMessage(error, "读取 Git 状态失败"));
  }
}

export async function fetchGitDiff(
  directory: string,
  path: string,
  scope: GitDiffScope,
  signal?: AbortSignal,
  oldPath?: string,
): Promise<GitDiffPayload> {
  try {
    const params: Record<string, string> = { directory, path, scope };
    if (oldPath && scope !== "unstaged") params.oldPath = oldPath;
    const { data } = await axios.get<{ code: number; data: GitDiffPayload; message?: string }>(
      "/api/harness/git/diff",
      { params, headers, signal },
    );
    if (data.code !== 200) throw new Error(data.message || "读取 Git Diff 失败");
    return data.data;
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new Error(unwrapMessage(error, "读取 Git Diff 失败"));
  }
}

export async function fetchGitBranches(directory: string, signal?: AbortSignal): Promise<GitBranchesPayload> {
  try {
    const { data } = await axios.get<{ code: number; data: GitBranchesPayload; message?: string }>(
      "/api/harness/git/branches",
      { params: { directory }, headers, signal },
    );
    if (data.code !== 200) throw new Error(data.message || "读取 Git 分支失败");
    return data.data;
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new Error(unwrapMessage(error, "读取 Git 分支失败"));
  }
}

/** 工程内的文件相对路径（`/` 分隔，已排好序）；`truncated` 表示没有全部列出。 */
export async function fetchProjectFiles(directory: string, signal?: AbortSignal): Promise<{ files: string[]; truncated: boolean }> {
  try {
    const { data } = await axios.get<{ code: number; data: { files: string[]; truncated: boolean }; message?: string }>(
      "/api/harness/git/files",
      { params: { directory }, headers, signal },
    );
    if (data.code !== 200) throw new Error(data.message || "读取工程文件失败");
    return data.data;
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new Error(unwrapMessage(error, "读取工程文件失败"));
  }
}

export async function checkoutGitBranch(
  directory: string,
  branch: string,
  options?: { create?: boolean; lease?: string },
): Promise<GitCheckoutPayload> {
  try {
    const reqHeaders: Record<string, string> = { ...headers };
    if (options?.lease) reqHeaders["x-coda-lease"] = options.lease;
    const { data } = await axios.post<{ code: number; data: GitCheckoutPayload; message?: string }>(
      "/api/harness/git/checkout",
      { directory, branch, ...(options?.create ? { create: true } : {}) },
      { headers: reqHeaders },
    );
    if (data.code !== 200) throw new Error(data.message || "切换分支失败");
    return data.data;
  } catch (error) {
    throw new Error(unwrapMessage(error, "切换分支失败"));
  }
}

async function postGit<T>(action: GitFileAction | "commit", body: Record<string, string>, lease: string | undefined, fallback: string): Promise<T> {
  try {
    const { data } = await axios.post<{ code: number; data: T; message?: string }>(
      `/api/harness/git/${action}`,
      body,
      { headers: { ...headers, ...(lease ? { "x-coda-lease": lease } : {}) } },
    );
    if (data.code !== 200) throw new Error(data.message || fallback);
    return data.data;
  } catch (error) {
    throw new Error(unwrapMessage(error, fallback));
  }
}

/** 暂存、取消暂存或放弃单个文件的改动；`trashed` 表示放弃的新文件进了系统回收站。 */
export function runGitFileAction(directory: string, action: GitFileAction, entry: GitStatusEntry, lease?: string) {
  const body: Record<string, string> = { directory, path: entry.path };
  if (action === "unstage" && entry.oldPath && entry.indexStatus === "R") body.oldPath = entry.oldPath;
  if (action === "discard") body.revision = entry.revision ?? "";
  return postGit<{ trashed?: boolean }>(action, body, lease, "处理 Git 改动失败");
}

/** 提交已暂存的内容；`revision` 是页面看到的暂存内容标记，已变化时后端拒绝。 */
export function commitGitStaged(directory: string, message: string, revision: string, lease?: string) {
  return postGit<{ commit?: string }>("commit", { directory, message, revision }, lease, "提交失败");
}

function buildWordPairSegments(oldLine: string, newLine: string): { del: DiffSegment[]; add: DiffSegment[] } {
  let prefix = 0;
  const maxPrefix = Math.min(oldLine.length, newLine.length);
  while (prefix < maxPrefix && oldLine[prefix] === newLine[prefix]) prefix++;

  let suffix = 0;
  const maxSuffix = Math.min(oldLine.length - prefix, newLine.length - prefix);
  while (suffix < maxSuffix && oldLine[oldLine.length - 1 - suffix] === newLine[newLine.length - 1 - suffix]) suffix++;

  const oldMid = oldLine.slice(prefix, oldLine.length - suffix);
  const newMid = newLine.slice(prefix, newLine.length - suffix);
  const hasChange = oldMid.length > 0 || newMid.length > 0;
  const wholeLineChanged = prefix === 0 && suffix === 0;

  if (!hasChange || wholeLineChanged) {
    return { del: [{ text: oldLine }], add: [{ text: newLine }] };
  }

  const del: DiffSegment[] = [];
  if (prefix > 0) del.push({ text: oldLine.slice(0, prefix) });
  if (oldMid.length > 0) del.push({ text: oldMid, strong: true });
  if (suffix > 0) del.push({ text: oldLine.slice(oldLine.length - suffix) });

  const add: DiffSegment[] = [];
  if (prefix > 0) add.push({ text: newLine.slice(0, prefix) });
  if (newMid.length > 0) add.push({ text: newMid, strong: true });
  if (suffix > 0) add.push({ text: newLine.slice(newLine.length - suffix) });

  return { del, add };
}

const hunkPattern = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/;

export function parseUnifiedDiffHunks(raw: string): ParsedDiffHunk[] {
  if (!raw) return [];
  const lines = raw.replace(/\r\n/g, "\n").split("\n");
  if (lines.length > 1 && lines.at(-1) === "") lines.pop();

  type RawCodeItem = { kind: "context" | "add" | "del"; oldLine?: number; newLine?: number; text: string };
  type RawHunk = {
    oldStart: number;
    oldCount: number;
    newStart: number;
    newCount: number;
    contextHeading: string;
    items: RawCodeItem[];
  };

  const rawHunks: RawHunk[] = [];
  let current: RawHunk | null = null;
  let oldLine = 0;
  let newLine = 0;

  for (const line of lines) {
    const hunk = hunkPattern.exec(line);
    if (hunk) {
      const oldStart = Number(hunk[1]);
      const oldCount = hunk[2] !== undefined ? Number(hunk[2]) : 1;
      const newStart = Number(hunk[3]);
      const newCount = hunk[4] !== undefined ? Number(hunk[4]) : 1;
      oldLine = oldStart;
      newLine = newStart;
      current = {
        oldStart,
        oldCount,
        newStart,
        newCount,
        contextHeading: (hunk[5] ?? "").trim(),
        items: [],
      };
      rawHunks.push(current);
      continue;
    }
    if (line.startsWith("diff --git ")) {
      current = null;
      continue;
    }
    if (!current) continue;
    if (line.startsWith("\\ No newline at end of file")) continue;
    if (line.startsWith("+")) {
      current.items.push({ kind: "add", newLine: newLine++, text: line.slice(1) });
    } else if (line.startsWith("-")) {
      current.items.push({ kind: "del", oldLine: oldLine++, text: line.slice(1) });
    } else {
      current.items.push({
        kind: "context",
        oldLine: oldLine++,
        newLine: newLine++,
        text: line.startsWith(" ") ? line.slice(1) : line,
      });
    }
  }

  // 对相邻等量删除/新增行补充词级高亮，对齐设计规范 §2.4 --uiDiffAddStrong / --uiDiffDelStrong。
  return rawHunks.map(hunk => {
    const rows: DiffCodeRow[] = [];
    let idx = 0;
    while (idx < hunk.items.length) {
      const item = hunk.items[idx]!;
      if (item.kind === "del") {
        const delStart = idx;
        while (idx < hunk.items.length && hunk.items[idx]!.kind === "del") idx++;
        const addStart = idx;
        while (idx < hunk.items.length && hunk.items[idx]!.kind === "add") idx++;
        const delCount = addStart - delStart;
        const addCount = idx - addStart;
        const pairCount = delCount === addCount && delCount <= 8 ? delCount : 0;
        const delRows: DiffCodeRow[] = [];
        const addRows: DiffCodeRow[] = [];
        for (let k = 0; k < delCount; k++) {
          const delItem = hunk.items[delStart + k]!;
          if (k < pairCount) {
            const addItem = hunk.items[addStart + k]!;
            const paired = buildWordPairSegments(delItem.text, addItem.text);
            delRows.push({ kind: "del", oldLine: delItem.oldLine, segments: paired.del });
            addRows.push({ kind: "add", newLine: addItem.newLine, segments: paired.add });
          } else {
            delRows.push({ kind: "del", oldLine: delItem.oldLine, segments: [{ text: delItem.text }] });
          }
        }
        for (let k = pairCount; k < addCount; k++) {
          const addItem = hunk.items[addStart + k]!;
          addRows.push({ kind: "add", newLine: addItem.newLine, segments: [{ text: addItem.text }] });
        }
        rows.push(...delRows, ...addRows);
      } else {
        rows.push({
          kind: item.kind,
          oldLine: item.oldLine,
          newLine: item.newLine,
          segments: [{ text: item.text }],
        });
        idx++;
      }
    }
    return {
      oldStart: hunk.oldStart,
      oldCount: hunk.oldCount,
      newStart: hunk.newStart,
      newCount: hunk.newCount,
      contextHeading: hunk.contextHeading,
      rows,
    };
  });
}

export type GitEntryBadge = {
  code: string;
  tone: "add" | "mod" | "del" | "ren" | "err";
};

export function gitEntryBadge(entry: GitStatusEntry, scope: GitDiffScope): GitEntryBadge {
  if (entry.conflicted) return { code: "U", tone: "err" };
  if (entry.untracked) return { code: "?", tone: "add" };
  const primary = scope === "staged"
    ? entry.indexStatus
    : scope === "unstaged"
      ? entry.worktreeStatus
      : (entry.worktreeStatus !== " " ? entry.worktreeStatus : entry.indexStatus);
  if (primary === "A") return { code: "A", tone: "add" };
  if (primary === "D") return { code: "D", tone: "del" };
  if (primary === "R" || primary === "C") return { code: primary, tone: "ren" };
  return { code: primary.trim() || "M", tone: "mod" };
}

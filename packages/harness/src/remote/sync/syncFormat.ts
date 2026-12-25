import type { HarnessGitHead, HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";

// 同步状态的展示辅助：状态点颜色、速率、体积与路径。
// 同步不会自动进行：`pending` 表示两端提交不同，等主人手动同步。
export type SyncTone = "synced" | "pending" | "transferring" | "attention" | "paused" | "offline" | "error";

export const toneTexts: Record<SyncTone, string> = {
  synced: "已同步",
  pending: "有提交未同步",
  transferring: "传输中",
  attention: "待处理",
  paused: "已暂停",
  offline: "未连接",
  error: "同步出错",
};

export function syncTone(status: HarnessSyncStatus): SyncTone {
  if (status.state === "offline") return "offline";
  if (status.state === "error") return "error";
  if (status.state === "paused") return "paused";
  if (status.counts.conflicts || status.counts.pendingReview) return "attention";
  if (status.state === "syncing" || status.state === "initializing") return "transferring";
  if (!["same", "unknown"].includes(status.git.relation)) return "pending";
  return "synced";
}

/** 状态条上的状态文字：主人手动停止写「已停止」，联调的熔断等停顿写「已暂停」。 */
export function stateLabel(status: HarnessSyncStatus, tone: SyncTone) {
  return tone === "paused" && status.pause?.kind === "user" ? "已停止" : toneTexts[tone];
}

/** 「两端提交不同」提示的指纹：任一端提交变化时，收起的提示重新出现。 */
/** 两端提交的指纹，不含关系（取入后关系会重算，提交没变）。 */
export const headsKey = (status: HarnessSyncStatus) => [status.localHead?.commit, status.localHead?.branch, status.remoteHead?.commit, status.remoteHead?.branch].join("|");

export const commitKey = (status: HarnessSyncStatus) => [status.git.relation, status.localHead?.commit, status.remoteHead?.commit, status.remoteHead?.branch].join("|");

export function headText(head?: HarnessGitHead) {
  return head ? `${head.branch ?? "分离 HEAD"}@${head.commit.slice(0, 7)}` : "";
}

export function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit += 1; }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function formatDuration(ms: number) {
  const seconds = Math.max(1, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} 秒`;
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} 分钟` : `${Math.floor(minutes / 60)} 小时 ${minutes % 60} 分`;
}

export function transferText(status: HarnessSyncStatus) {
  const transfer = status.transfer;
  if (!transfer) return "";
  const arrow = transfer.direction === "pull" ? "拉取" : "推送";
  const percent = transfer.bytes > 0 ? Math.min(100, Math.round((transfer.doneBytes / transfer.bytes) * 100)) : 0;
  const eta = transfer.etaMs !== undefined ? ` · 约 ${formatDuration(transfer.etaMs)}` : "";
  return `${arrow} ${transfer.files} 个文件 · ${percent}% · ${formatBytes(transfer.rateBps)}/s${eta}`;
}

export function formatTime(timestamp: number) {
  const date = new Date(timestamp);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function baseName(path: string) {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

export function normalizePath(path: string) {
  return path.replace(/\\/g, "/").replace(/\/+$/, "");
}

export const samePath = (left: string, right: string) => normalizePath(left) === normalizePath(right);

/** `inner` 是否为 `outer` 本身或其下的目录（按路径段比较，`/a/proj2` 不算在 `/a/proj` 之内）。 */
export function pathWithin(inner: string, outer: string) {
  const a = normalizePath(inner);
  const b = normalizePath(outer);
  return Boolean(b) && (a === b || a.startsWith(`${b}/`));
}

/** 工作树工程的目录名：分支名的 `/` 换为 `-`，只留字母数字与 `._-`（与后端一致；重名时后端再加 `-2` 等后缀）。 */
export function worktreeDirName(branch: string) {
  return branch.replace(/\//g, "-").replace(/[^A-Za-z0-9._-]/g, "").replace(/^[.-]+/, "").replace(/\.+$/, "").slice(0, 80);
}

/** 分支名预检（与 `git check-ref-format --branch` 大致一致，远端仍会再查）：合法时返回空串。 */
export function branchProblem(name: string) {
  if (!name) return "";
  if (name.length > 200) return "分支名太长";
  if (/[\s~^:?*[\\]|\p{Cc}/u.test(name)) return "分支名不能含空格或 ~ ^ : ? * [ \\";
  if (/^[-/.]|[/.]$|\.lock$|\.\.|\/\/|@\{|\/\.|\.lock\//.test(name)) return "分支名格式不对";
  if (!worktreeDirName(name)) return "分支名里没有可用作目录名的字符";
  return "";
}

/** 工作树的显示名：分支名；分离状态时为短提交号。 */
export function worktreeName(worktree: HarnessSyncWorktree) {
  if (worktree.branch) return worktree.branch;
  return worktree.commit ? `分离 ${worktree.commit.slice(0, 7)}` : baseName(worktree.path);
}

/** 工作树的位置：在主工作树之内时给相对路径（如 `.worktrees/feat`），否则给完整路径。 */
export function worktreeLocation(worktree: HarnessSyncWorktree, mainPath?: string) {
  if (worktree.main || !mainPath || !pathWithin(worktree.path, mainPath)) return worktree.path;
  return normalizePath(worktree.path).slice(normalizePath(mainPath).length + 1);
}

/** 自定义规则的基础语法检查：只拦明显写错的规则，真正的匹配以后端为准。 */
export function ruleProblems(rules: string[] | undefined) {
  const found: { line: number; message: string }[] = [];
  (rules ?? []).forEach((raw, index) => {
    const rule = raw.trim();
    if (!rule || rule.startsWith("#")) return;
    const line = index + 1;
    if (rule === "!" || rule === "/") found.push({ line, message: "规则不完整" });
    else if (/(?:^|[^\\])\[[^\]]*$/.test(rule)) found.push({ line, message: "方括号未闭合" });
    else if (/(?:^|[^\\])(?:\\\\)*\\$/.test(rule)) found.push({ line, message: "末尾的反斜杠需要转义" });
    else if (/\*\*\*/.test(rule)) found.push({ line, message: "连续三个 * 无意义，请使用 ** 或 *" });
  });
  return found;
}

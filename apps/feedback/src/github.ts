// 把已入库的反馈同步到 GitHub 公开仓库 Issue：带错误的反馈按错误指纹一类一个 issue，同类后续反馈只评论；不带错误的反馈各建一个 issue。
// 公开 Issue 只放脱敏后的用户描述、触发步骤、报错摘要与环境表格；附图与完整运行日志仅留存私有 D1，不在公开 Issue 暴露。
// 用户写的文字一律放进代码块，不渲染链接、图片，也不会 @ 到任何人。

import type { Env } from "./bindings";
import { commentsPerProblem, releaseDaily, reserveDaily } from "./limits";
import { normalizeMessage } from "./report";

const maxAttempts = 5;
const claimTimeoutMs = 10 * 60_000;
const retryWindowMs = 3 * 86_400_000;
const retryDelayMs = 60_000;
const retryBatch = 16;
const requestTimeoutMs = 8_000;
const githubRetryDelaysMs = [500, 1_500];
const repositoryPattern = /^[\w.-]+\/[\w.-]+$/;
// GitHub 的 issue 正文与评论都限 65,536 个字符，留出余量。
const maxBodyLength = 65_000;

class GitHubApiError extends Error {
  constructor(
    readonly status: number,
    readonly retryable: boolean,
    readonly rateLimited: boolean,
    message: string,
  ) {
    super(message);
  }
}

function safeJsonParse<T>(raw: string | null | undefined, fallback: T): T {
  if (!raw) return fallback;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

type ReportRow = {
  id: string;
  fingerprint: string | null;
  description: string;
  steps: string;
  appVersion: string;
  client: string;
  platform: string;
  browser: string;
  language: string;
  route: string;
  error: string | null;
  logs: string;
};
type ProblemRow = {
  fingerprint: string;
  title: string;
  reportCount: number;
  issueNumber: number | null;
  issueRepo: string | null;
};
type Outcome = { state: "synced" | "skipped"; issueNumber?: number };
type GitHubIssueResponse = { number?: number; labels?: unknown[] };

export type SyncedIssue = {
  issueNumber: number;
  issueUrl: string;
};

function lastPathSegment(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? "";
}

// 服务端兜底脱敏：防止用户在描述、复现步骤或错误文本中误粘认证头、多段 Cookie、密钥标识、邮箱、带参链接或本机路径并同步到公开 Issue。
const publicRedactionRules: [RegExp, string | ((match: string) => string)][] = [
  [/-----BEGIN [A-Z0-9 ]+-----[\s\S]*?-----END [A-Z0-9 ]+-----/g, "<已隐藏>"],
  [/(["']?(?:authorization|proxy-authorization|set-cookie|cookie|x-api-key|x-auth-token|x-access-token|cf-access-client-secret|api[-_]?key|access[-_]?key(?:[-_]?id)?|secret[-_]?key|access[-_]?token|refresh[-_]?token|id[-_]?token|client[-_]?secret|private[-_]?key|secret|password|passwd)["']?\s*[:=]\s*)(?:"[^"\r\n]*"|'[^'\r\n]*')/gi, "$1\"<已隐藏>\""],
  [/\b(authorization|proxy-authorization|set-cookie|cookie|x-api-key|x-auth-token|x-access-token|cf-access-client-secret)\s*:\s*[^\r\n]+/gi, "$1: <已隐藏>"],
  [/(^|[\s;|&])(--cookie|-b)(\s+|=)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s"']+)/gim, "$1$2$3<已隐藏>"],
  [/\b(cookie\s*=\s*)[^\r\n"',]+/gi, "$1<已隐藏>"],
  [/\b(bearer|basic|token|digest|apikey)\s+[\w.~+/-]{8,}=*/gi, "$1 <已隐藏>"],
  [/\b(authorization|api[-_]?key|access[-_]?key(?:[-_]?id)?|secret[-_]?key|access[-_]?token|refresh[-_]?token|id[-_]?token|client[-_]?secret|token|secret|password|passwd|cookie)(["']?\s*[:=]\s*["']?)(?!\s*(?:bearer|basic|token|digest|apikey)\s|<已隐藏>)[^\s"',;&]{4,}/gi, "$1$2<已隐藏>"],
  [/(https?:\/\/)[^/\s:@]+:[^/\s@]+@/gi, "$1<已隐藏>@"],
  [/\b(?:AKIA|ASIA|ABIA|ACCA|AIDA|AROA|AIPA|ANPA|ANVA|APKA)[A-Z0-9]{16}\b/g, "<已隐藏>"],
  [/\b(?:LTAI[A-Za-z0-9]{12,24}|AKID[A-Za-z0-9]{13,32}|AIza[0-9A-Za-z_-]{35})\b/g, "<已隐藏>"],
  [/\beyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]{8,}/g, "<已隐藏>"],
  [/\b(?:sk|pk|rk|ghp|gho|ghu|ghs|ghr|github_pat|glpat|xox[aboprs]|coda_ws_agent)[-_][\w-]{10,}/gi, "<已隐藏>"],
  [/\b\d{8,10}:[A-Za-z0-9_-]{35}\b/g, "<已隐藏>"],
  [/[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g, "<邮箱>"],
  [/(https?:\/\/[^\s"'<>?#]*)[?#][^\s"'<>]*/g, "$1?…"],
  [/(?:file:\/\/\/?)?(?:\b[A-Za-z]:[\\/](?![\\/])|\\\\|\/(?:Users|home|Volumes|private|var|tmp|mnt|media|opt|root|data|storage|sdcard)\/)[^\s"'<>|*?()]*/g, path => `…/${lastPathSegment(path)}`],
  [/\b[A-Za-z0-9+_-]{40,}={0,2}/g, "<已隐藏>"],
  [/[A-Za-z0-9+/]{38,}={1,2}/g, "<已隐藏>"],
];

export function redactPublicText(text: string): string {
  return publicRedactionRules.reduce(
    (value, [pattern, replacement]) =>
      typeof replacement === "string" ? value.replace(pattern, replacement) : value.replace(pattern, replacement),
    text,
  );
}

// 围栏比内容里最长的一串反引号多一个，内容里的反引号不会提前结束代码块。
function fence(value: string): string {
  const longest = [...value.matchAll(/`+/g)].reduce((max, match) => Math.max(max, match[0].length), 0);
  return "`".repeat(Math.max(3, longest + 1));
}

function fenced(value: string): string {
  const marks = fence(value);
  return `${marks}text\n${value}\n${marks}`;
}

// 标题不在代码块里：先脱敏，去掉换行，@ 换成全角，避免误提及。
function plainTitle(value: string, max: number): string {
  const line = redactPublicText(value).replace(/\s+/g, " ").replace(/@/g, "＠").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function problemTitle(error: { name: string; message: string }): string {
  const safeName = redactPublicText(error.name);
  const safeMessage = normalizeMessage(redactPublicText(error.message));
  return plainTitle(`[报错] ${safeName}: ${safeMessage}`, 100);
}

function errorText(report: ReportRow): string | null {
  if (!report.error) return null;
  const error = safeJsonParse<{ source?: string; name?: string; message?: string; stack?: string } | null>(report.error, null);
  if (!error || typeof error !== "object") return null;
  return redactPublicText([`${error.name ?? "Error"}: ${error.message ?? ""}`, error.stack ?? ""].filter(Boolean).join("\n"));
}

// 表格里的值都已按格式校验，不含反引号和竖线；附图与运行日志仅汇报数量，原件留存私有 D1。
function details(report: ReportRow, imageCount: number, logCount: number): string {
  const rows: [string, string][] = [
    ["版本", report.appVersion],
    ["客户端", report.client],
    ["系统", report.platform],
    ["浏览器", report.browser],
    ["语言", report.language],
    ["页面", report.route],
    ["反馈编号", report.id],
  ];
  if (report.fingerprint) rows.push(["错误指纹", report.fingerprint]);
  if (imageCount > 0) rows.push(["附图", `${imageCount} 张（仅后台留存）`]);
  if (logCount > 0) rows.push(["运行日志", `${logCount} 条（仅后台留存）`]);
  return ["| 项目 | 内容 |", "| --- | --- |", ...rows.map(([name, value]) => `| ${name} | \`${value || "-"}\` |`)].join("\n");
}

function reportBody(report: ReportRow, imageCount: number, logCount: number, intro?: string): string {
  const error = errorText(report);
  const description = redactPublicText(report.description);
  const steps = report.steps ? redactPublicText(report.steps) : "";
  const body = [
    ...(intro ? [intro] : []),
    "**描述**",
    fenced(description),
    "**怎么触发的**",
    steps ? fenced(steps) : "未填写",
    ...(error ? ["**错误**", fenced(error)] : []),
    details(report, imageCount, logCount),
  ].join("\n\n");
  return body.length > maxBodyLength ? `${body.slice(0, maxBodyLength - 1)}…` : body;
}

async function github<T = GitHubIssueResponse>(env: Env, path: string, payload: unknown, token = env.GITHUB_TOKEN): Promise<T> {
  const url = `https://api.github.com/repos/${env.GITHUB_REPOSITORY}${path}`;
  const body = JSON.stringify(payload);
  for (let attempt = 0; attempt <= githubRetryDelaysMs.length; attempt += 1) {
    let response: Response;
    try {
      response = await fetch(url, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: "application/vnd.github+json",
          "Content-Type": "application/json",
          "User-Agent": "coda-feedback",
          "X-GitHub-Api-Version": "2022-11-28",
        },
        body,
        redirect: "manual",
        signal: AbortSignal.timeout(requestTimeoutMs),
      });
    } catch (error) {
      if (attempt < githubRetryDelaysMs.length) {
        await new Promise(resolve => setTimeout(resolve, githubRetryDelaysMs[attempt]!));
        continue;
      }
      throw new GitHubApiError(0, true, false, error instanceof Error ? error.message : String(error));
    }

    if (response.ok) {
      return response.json() as Promise<T>;
    }

    const snippet = (await response.text().catch(() => "")).slice(0, 300);
    const rateLimited = response.status === 429
      || (response.status === 403 && (response.headers.get("x-ratelimit-remaining") === "0" || response.headers.has("retry-after")));
    const retryable = response.status >= 500 && response.status <= 504;
    if (retryable && attempt < githubRetryDelaysMs.length) {
      await new Promise(resolve => setTimeout(resolve, githubRetryDelaysMs[attempt]!));
      continue;
    }
    throw new GitHubApiError(response.status, retryable, rateLimited, `GitHub ${response.status}: ${snippet}`);
  }
  throw new GitHubApiError(0, true, false, "GitHub request exhausted retries");
}

async function applyLabelsIfNeeded(env: Env, issueNumber: number, labels: string[], existingLabels: unknown[] | undefined): Promise<void> {
  if (!env.GITHUB_LABEL_TOKEN || (Array.isArray(existingLabels) && existingLabels.length > 0)) return;
  try {
    await github(env, `/issues/${issueNumber}/labels`, { labels }, env.GITHUB_LABEL_TOKEN);
  } catch (error) {
    console.warn(JSON.stringify({ message: "feedback issue label failed", issueNumber, error: error instanceof Error ? error.message : String(error) }));
  }
}

// 名额都是先占后用：GitHub 请求失败时退回，留到下次重试；当天名额或评论上限已满时不发送，记为只入库。
async function createIssue(
  env: Env,
  report: ReportRow,
  imageCount: number,
  logCount: number,
  problem: ProblemRow | null,
  now: number,
): Promise<Outcome> {
  if (!(await reserveDaily(env.DB, "issues", now))) return { state: "skipped" };
  const labels = problem ? ["feedback", "bug"] : ["feedback"];
  const parsedError = safeJsonParse<{ name?: string; message?: string } | null>(report.error, null);
  const title = problem
    ? parsedError && typeof parsedError.name === "string" && typeof parsedError.message === "string"
      ? problemTitle({ name: parsedError.name, message: parsedError.message })
      : plainTitle(problem.title, 100)
    : plainTitle(`[反馈] ${report.description}`, 60);
  let createdNumber: number;
  let createdLabels: unknown[] | undefined;
  try {
    const issue = await github(env, "/issues", {
      title,
      body: reportBody(report, imageCount, logCount),
      labels,
    });
    if (typeof issue.number !== "number" || !Number.isSafeInteger(issue.number) || issue.number < 1) {
      throw new Error("GitHub 没有返回有效的 issue 编号");
    }
    createdNumber = issue.number;
    createdLabels = issue.labels;
  } catch (error) {
    await releaseDaily(env.DB, "issues", now).catch(() => {});
    throw error;
  }
  await applyLabelsIfNeeded(env, createdNumber, labels, createdLabels);
  return { state: "synced", issueNumber: createdNumber };
}

async function addComment(
  env: Env,
  report: ReportRow,
  imageCount: number,
  logCount: number,
  problem: ProblemRow & { issueNumber: number },
  now: number,
): Promise<Outcome> {
  const skipped: Outcome = { state: "skipped", issueNumber: problem.issueNumber };
  const slot = await env.DB.prepare("UPDATE problems SET commentCount = commentCount + 1 WHERE fingerprint = ?1 AND issueRepo = ?2 AND commentCount < ?3")
    .bind(problem.fingerprint, env.GITHUB_REPOSITORY, commentsPerProblem).run();
  if (!slot.meta.changes) return skipped;
  const releaseSlot = env.DB.prepare("UPDATE problems SET commentCount = commentCount - 1 WHERE fingerprint = ?1 AND issueRepo = ?2 AND commentCount > 0")
    .bind(problem.fingerprint, env.GITHUB_REPOSITORY);
  if (!(await reserveDaily(env.DB, "comments", now))) {
    await releaseSlot.run();
    return skipped;
  }
  try {
    await github(env, `/issues/${problem.issueNumber}/comments`, {
      body: reportBody(report, imageCount, logCount, `又收到一次同类反馈，这个错误累计 ${problem.reportCount} 次。`),
    });
    return { state: "synced", issueNumber: problem.issueNumber };
  } catch (error) {
    await Promise.all([releaseSlot.run().catch(() => {}), releaseDaily(env.DB, "comments", now).catch(() => {})]);
    throw error;
  }
}

async function syncProblem(
  env: Env,
  report: ReportRow,
  imageCount: number,
  logCount: number,
  now: number,
): Promise<Outcome | "wait"> {
  const fingerprint = report.fingerprint!;
  const problem = await env.DB.prepare("SELECT fingerprint, title, reportCount, issueNumber, issueRepo FROM problems WHERE fingerprint = ?1")
    .bind(fingerprint).first<ProblemRow>();
  if (!problem) return { state: "skipped" };
  if (problem.issueNumber && problem.issueRepo === env.GITHUB_REPOSITORY) {
    return addComment(env, report, imageCount, logCount, { ...problem, issueNumber: problem.issueNumber }, now);
  }
  // 先占位再建 issue；若已有旧仓库遗留的 issueNumber（issueRepo 不同），原子清空旧编号与评论计数并在当前仓库重新建单。
  const claim = await env.DB.prepare(
    `UPDATE problems
     SET issueNumber = CASE WHEN issueRepo = ?4 THEN issueNumber ELSE NULL END,
         commentCount = CASE WHEN issueRepo = ?4 THEN commentCount ELSE 0 END,
         issueRepo = CASE WHEN issueRepo = ?4 THEN issueRepo ELSE NULL END,
         issueClaimedAt = ?2
     WHERE fingerprint = ?1
       AND (issueNumber IS NULL OR issueRepo IS NOT ?4)
       AND (issueClaimedAt IS NULL OR issueClaimedAt < ?3)`,
  ).bind(fingerprint, now, now - claimTimeoutMs, env.GITHUB_REPOSITORY).run();
  if (!claim.meta.changes) return "wait";
  const release = env.DB.prepare("UPDATE problems SET issueClaimedAt = NULL WHERE fingerprint = ?1").bind(fingerprint);
  try {
    const outcome = await createIssue(env, report, imageCount, logCount, problem, now);
    if (outcome.issueNumber) {
      await env.DB.prepare("UPDATE problems SET issueNumber = ?2, issueRepo = ?3, issueClaimedAt = NULL WHERE fingerprint = ?1")
        .bind(fingerprint, outcome.issueNumber, env.GITHUB_REPOSITORY).run();
    } else await release.run();
    return outcome;
  } catch (error) {
    await release.run().catch(() => {});
    throw error;
  }
}

function toSyncedIssue(repository: string, issueNumber: number | undefined): SyncedIssue | null {
  if (!issueNumber || !Number.isSafeInteger(issueNumber) || issueNumber < 1) return null;
  return {
    issueNumber,
    issueUrl: `https://github.com/${repository}/issues/${issueNumber}`,
  };
}

type SyncInternalResult = { issue: SyncedIssue | null; rateLimited: boolean };

async function syncReportInternal(env: Env, id: string, now = Date.now()): Promise<SyncInternalResult> {
  if (!env.GITHUB_TOKEN || !repositoryPattern.test(env.GITHUB_REPOSITORY)) return { issue: null, rateLimited: false };
  const report = await env.DB.prepare(
    `UPDATE reports SET syncState = 'syncing', syncClaimedAt = ?2
     WHERE id = ?1 AND publicIssueSync = 1 AND (syncState = 'pending' OR (syncState = 'syncing' AND syncClaimedAt < ?3))
     RETURNING id, fingerprint, description, steps, appVersion, client, platform, browser, language, route, error, logs`,
  ).bind(id, now, now - claimTimeoutMs).first<ReportRow>();
  if (!report) return { issue: null, rateLimited: false };
  try {
    const imageRow = await env.DB.prepare(
      "SELECT COUNT(*) AS count FROM reportImages WHERE reportId = ?1",
    ).bind(id).first<{ count: number }>();
    const imageCount = Number(imageRow?.count ?? 0);
    const parsedLogs = safeJsonParse<unknown[]>(report.logs, []);
    const logCount = Array.isArray(parsedLogs) ? parsedLogs.length : 0;
    const outcome = report.fingerprint
      ? await syncProblem(env, report, imageCount, logCount, now)
      : await createIssue(env, report, imageCount, logCount, null, now);
    if (outcome === "wait") {
      await env.DB.prepare("UPDATE reports SET syncState = 'pending', syncClaimedAt = NULL WHERE id = ?1").bind(id).run();
      return { issue: null, rateLimited: false };
    }
    await env.DB.prepare("UPDATE reports SET syncState = ?2, syncClaimedAt = NULL, issueNumber = ?3 WHERE id = ?1")
      .bind(id, outcome.state, outcome.issueNumber ?? null).run();
    return { issue: toSyncedIssue(env.GITHUB_REPOSITORY, outcome.issueNumber), rateLimited: false };
  } catch (error) {
    const rateLimited = error instanceof GitHubApiError && error.rateLimited;
    console.error(JSON.stringify({ message: "feedback sync failed", reportId: id, rateLimited, error: error instanceof Error ? error.message : String(error) }));
    try {
      if (rateLimited) {
        // GitHub 限流时不消耗重试次数，放回 pending 等下次定时任务补发。
        await env.DB.prepare("UPDATE reports SET syncState = 'pending', syncClaimedAt = NULL WHERE id = ?1").bind(id).run();
      } else {
        await env.DB.prepare(
          `UPDATE reports SET syncAttempts = syncAttempts + 1, syncClaimedAt = NULL,
             syncState = CASE WHEN syncAttempts + 1 >= ?2 THEN 'failed' ELSE 'pending' END WHERE id = ?1`,
        ).bind(id, maxAttempts).run();
      }
    } catch (rollbackError) {
      console.error(JSON.stringify({ message: "feedback sync rollback failed", reportId: id, error: rollbackError instanceof Error ? rollbackError.message : String(rollbackError) }));
    }
    return { issue: null, rateLimited };
  }
}

// 同一条反馈可能同时被入库后的同步与之后的补同步选中：先把它从 pending 原子地改成 syncing，抢到的一方才往下走。
// syncing 超过领取时限仍未结束（Worker 中途被终止）的视为放弃，可以重新领取。
export async function syncReport(env: Env, id: string, now = Date.now()): Promise<SyncedIssue | null> {
  const result = await syncReportInternal(env, id, now);
  return result.issue;
}

// 补同步：GitHub 暂时失败或同类 issue 正在创建时留下的反馈，在 3 天内由每 30 分钟的定时任务补上（见 worker.ts）。
// 只取一分钟前的，给刚入库那条的同步留出时间；触发 GitHub 限流时提前结束本轮，避免空耗重试次数。
export async function retryPending(env: Env, now = Date.now()): Promise<{ attempted: number; synced: number; rateLimited: boolean }> {
  await env.DB.prepare(
    `UPDATE reports
     SET syncState = CASE WHEN publicIssueSync = 0 THEN 'skipped' ELSE 'failed' END,
         syncClaimedAt = NULL
     WHERE syncState IN ('pending', 'syncing') AND (publicIssueSync = 0 OR receivedAt < ?1)`,
  ).bind(now - retryWindowMs).run();
  if (!env.GITHUB_TOKEN || !repositoryPattern.test(env.GITHUB_REPOSITORY)) {
    return { attempted: 0, synced: 0, rateLimited: false };
  }
  const { results } = await env.DB.prepare(
    `SELECT id FROM reports WHERE publicIssueSync = 1 AND receivedAt < ?1 AND (syncState = 'pending' OR (syncState = 'syncing' AND syncClaimedAt < ?2))
     ORDER BY receivedAt LIMIT ?3`,
  ).bind(now - retryDelayMs, now - claimTimeoutMs, retryBatch).all<{ id: string }>();
  let synced = 0;
  let attempted = 0;
  for (const { id } of results) {
    attempted += 1;
    try {
      const outcome = await syncReportInternal(env, id, now);
      if (outcome.issue) synced += 1;
      if (outcome.rateLimited) return { attempted, synced, rateLimited: true };
    } catch (error) {
      console.error(JSON.stringify({ message: "feedback retry item threw", reportId: id, error: error instanceof Error ? error.message : String(error) }));
    }
  }
  return { attempted, synced, rateLimited: false };
}

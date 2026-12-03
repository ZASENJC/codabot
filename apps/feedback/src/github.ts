// 把已入库的反馈同步到 GitHub：带错误的反馈按错误指纹一类一个 issue，同类后续反馈只评论；不带错误的反馈各建一个 issue。
// 正文包括用户描述、触发步骤、错误、环境与完整运行日志（与 D1 里是同一份）；超出 GitHub 正文上限时省略最早的日志。
// 用户写的文字与日志一律放进代码块，不渲染链接、图片，也不会 @ 到任何人。

import type { Env } from "./bindings";
import { commentsPerProblem, releaseDaily, reserveDaily } from "./limits";
import { normalizeMessage } from "./report";

const maxAttempts = 5;
const claimTimeoutMs = 10 * 60_000;
const retryWindowMs = 3 * 86_400_000;
const retryDelayMs = 60_000;
const retryBatch = 4;
const requestTimeoutMs = 8_000;
const repositoryPattern = /^[\w.-]+\/[\w.-]+$/;
// GitHub 的 issue 正文与评论都限 65,536 个字符，留出余量。
const maxBodyLength = 65_000;
const beijingOffsetMs = 8 * 3_600_000;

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
type LogEntry = { at: number; level: string; message: string };
type ImageMetaRow = { id: string; token: string; width: number; height: number };
type ProblemRow = { fingerprint: string; title: string; reportCount: number; issueNumber: number | null };
type Outcome = { state: "synced" | "skipped"; issueNumber?: number };

// 围栏比内容里最长的一串反引号多一个，内容里的反引号不会提前结束代码块。
function fence(value: string): string {
  const longest = [...value.matchAll(/`+/g)].reduce((max, match) => Math.max(max, match[0].length), 0);
  return "`".repeat(Math.max(3, longest + 1));
}

function fenced(value: string): string {
  const marks = fence(value);
  return `${marks}text\n${value}\n${marks}`;
}

// 标题不在代码块里：去掉换行，@ 换成全角，避免误提及。
function plainTitle(value: string, max: number): string {
  const line = value.replace(/\s+/g, " ").replace(/@/g, "＠").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function problemTitle(error: { name: string; message: string }): string {
  return plainTitle(`[报错] ${error.name}: ${normalizeMessage(error.message)}`, 100);
}

function errorText(report: ReportRow): string | null {
  if (!report.error) return null;
  const error = JSON.parse(report.error) as { source: string; name: string; message: string; stack: string };
  return [`${error.name}: ${error.message}`, error.stack].filter(Boolean).join("\n");
}

// 表格里的值都已按格式校验，不含反引号和竖线。
function details(report: ReportRow): string {
  const rows = [
    ["版本", report.appVersion], ["客户端", report.client], ["系统", report.platform], ["浏览器", report.browser],
    ["语言", report.language], ["页面", report.route], ["反馈编号", report.id],
  ];
  if (report.fingerprint) rows.push(["错误指纹", report.fingerprint]);
  return ["| 项目 | 内容 |", "| --- | --- |", ...rows.map(([name, value]) => `| ${name} | \`${value || "-"}\` |`)].join("\n");
}

function publicOriginOf(env: Env): string {
  const configured = env.PUBLIC_ORIGIN?.trim().replace(/\/$/, "");
  return configured && /^https:\/\/[^/?#]+$/.test(configured) ? configured : "https://feedback.codabot.app";
}

function imagesSection(images: ImageMetaRow[], origin: string): string[] {
  if (!images.length) return [];
  const lines = images.map((img, idx) => `![附图 ${idx + 1} (${img.width}×${img.height})](${origin}/images/${img.id}/${img.token})`);
  return ["**附图**", lines.join("\n\n")];
}

function reportSections(report: ReportRow, images: ImageMetaRow[], origin: string): string[] {
  const error = errorText(report);
  return [
    "**描述**", fenced(report.description),
    "**怎么触发的**", report.steps ? fenced(report.steps) : "未填写",
    ...imagesSection(images, origin),
    ...(error ? ["**错误**", fenced(error)] : []),
    details(report),
  ];
}

// 每条一行：北京时间、级别、内容；多行内容（调用栈）缩进接在后面。
function logLine(entry: LogEntry): string {
  const time = new Date(entry.at + beijingOffsetMs).toISOString().slice(5, 19).replace("T", " ");
  return `${time} ${`[${entry.level}]`.padEnd(9)} ${entry.message.replace(/\n/g, "\n    ")}`;
}

// room 是正文还剩的长度；放不下时从最早的日志按整行省略，并在开头注明。
function logsSection(logs: LogEntry[], room: number): string {
  if (!logs.length) return "**运行日志**\n\n无（未附带或没有记录）";
  let text = logs.map(logLine).join("\n");
  const marks = fence(text);
  const budget = room - marks.length * 2 - 160;
  if (text.length > budget) {
    const cut = text.indexOf("\n", text.length - budget);
    text = `…较早的日志超出 GitHub 正文长度上限，已省略；完整日志在 D1 按反馈编号查询\n${cut < 0 ? "" : text.slice(cut + 1)}`;
  }
  return `**运行日志**（北京时间）\n\n${marks}text\n${text}\n${marks}`;
}

function reportBody(report: ReportRow, images: ImageMetaRow[], origin: string, intro?: string): string {
  const head = [...(intro ? [intro] : []), ...reportSections(report, images, origin)].join("\n\n");
  return `${head}\n\n${logsSection(JSON.parse(report.logs) as LogEntry[], maxBodyLength - head.length - 2)}`;
}

async function github(env: Env, path: string, payload: unknown): Promise<{ number?: number }> {
  const response = await fetch(`https://api.github.com/repos/${env.GITHUB_REPOSITORY}${path}`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${env.GITHUB_TOKEN}`,
      Accept: "application/vnd.github+json",
      "Content-Type": "application/json",
      "User-Agent": "coda-feedback",
      "X-GitHub-Api-Version": "2022-11-28",
    },
    body: JSON.stringify(payload),
    redirect: "manual",
    signal: AbortSignal.timeout(requestTimeoutMs),
  });
  if (!response.ok) throw new Error(`GitHub ${response.status}: ${(await response.text().catch(() => "")).slice(0, 300)}`);
  return response.json();
}

// 名额都是先占后用：GitHub 请求失败时退回，留到下次重试；当天名额或评论上限已满时不发送，记为只入库。
async function createIssue(env: Env, report: ReportRow, images: ImageMetaRow[], problem: ProblemRow | null, now: number): Promise<Outcome> {
  if (!(await reserveDaily(env.DB, "issues", now))) return { state: "skipped" };
  try {
    const issue = await github(env, "/issues", {
      title: problem ? problem.title : plainTitle(`[反馈] ${report.description}`, 60),
      body: reportBody(report, images, publicOriginOf(env)),
      labels: problem ? ["feedback", "bug"] : ["feedback"],
    });
    if (!Number.isSafeInteger(issue.number)) throw new Error("GitHub 没有返回 issue 编号");
    return { state: "synced", issueNumber: issue.number };
  } catch (error) {
    await releaseDaily(env.DB, "issues", now);
    throw error;
  }
}

async function addComment(env: Env, report: ReportRow, images: ImageMetaRow[], problem: ProblemRow & { issueNumber: number }, now: number): Promise<Outcome> {
  const skipped: Outcome = { state: "skipped", issueNumber: problem.issueNumber };
  const slot = await env.DB.prepare("UPDATE problems SET commentCount = commentCount + 1 WHERE fingerprint = ?1 AND commentCount < ?2")
    .bind(problem.fingerprint, commentsPerProblem).run();
  if (!slot.meta.changes) return skipped;
  const releaseSlot = env.DB.prepare("UPDATE problems SET commentCount = commentCount - 1 WHERE fingerprint = ?1 AND commentCount > 0").bind(problem.fingerprint);
  if (!(await reserveDaily(env.DB, "comments", now))) {
    await releaseSlot.run();
    return skipped;
  }
  try {
    await github(env, `/issues/${problem.issueNumber}/comments`, {
      body: reportBody(report, images, publicOriginOf(env), `又收到一次同类反馈，这个错误累计 ${problem.reportCount} 次。`),
    });
    return { state: "synced", issueNumber: problem.issueNumber };
  } catch (error) {
    await Promise.all([releaseSlot.run(), releaseDaily(env.DB, "comments", now)]);
    throw error;
  }
}

async function syncProblem(env: Env, report: ReportRow, images: ImageMetaRow[], now: number): Promise<Outcome | "wait"> {
  const fingerprint = report.fingerprint!;
  const problem = await env.DB.prepare("SELECT fingerprint, title, reportCount, issueNumber FROM problems WHERE fingerprint = ?1")
    .bind(fingerprint).first<ProblemRow>();
  if (!problem) return { state: "skipped" };
  if (problem.issueNumber) return addComment(env, report, images, { ...problem, issueNumber: problem.issueNumber }, now);
  // 先占位再建 issue；另一条同类反馈正在建时这条留在 pending，之后补成评论。
  const claim = await env.DB.prepare(
    "UPDATE problems SET issueClaimedAt = ?2 WHERE fingerprint = ?1 AND issueNumber IS NULL AND (issueClaimedAt IS NULL OR issueClaimedAt < ?3)",
  ).bind(fingerprint, now, now - claimTimeoutMs).run();
  if (!claim.meta.changes) return "wait";
  const release = env.DB.prepare("UPDATE problems SET issueClaimedAt = NULL WHERE fingerprint = ?1").bind(fingerprint);
  try {
    const outcome = await createIssue(env, report, images, problem, now);
    if (outcome.issueNumber) {
      await env.DB.prepare("UPDATE problems SET issueNumber = ?2, issueClaimedAt = NULL WHERE fingerprint = ?1").bind(fingerprint, outcome.issueNumber).run();
    } else await release.run();
    return outcome;
  } catch (error) {
    await release.run();
    throw error;
  }
}

// 同一条反馈可能同时被入库后的同步与之后的补同步选中：先把它从 pending 原子地改成 syncing，抢到的一方才往下走。
// syncing 超过领取时限仍未结束（Worker 中途被终止）的视为放弃，可以重新领取。
export async function syncReport(env: Env, id: string, now = Date.now()): Promise<void> {
  if (!env.GITHUB_TOKEN || !repositoryPattern.test(env.GITHUB_REPOSITORY)) return;
  const report = await env.DB.prepare(
    `UPDATE reports SET syncState = 'syncing', syncClaimedAt = ?2
     WHERE id = ?1 AND (syncState = 'pending' OR (syncState = 'syncing' AND syncClaimedAt < ?3))
     RETURNING id, fingerprint, description, steps, appVersion, client, platform, browser, language, route, error, logs`,
  ).bind(id, now, now - claimTimeoutMs).first<ReportRow>();
  if (!report) return;
  try {
    const imagesResult = await env.DB.prepare(
      "SELECT id, token, width, height FROM reportImages WHERE reportId = ?1 ORDER BY rowid ASC",
    ).bind(id).all<ImageMetaRow>();
    const images = imagesResult.results;
    const outcome = report.fingerprint ? await syncProblem(env, report, images, now) : await createIssue(env, report, images, null, now);
    if (outcome === "wait") {
      await env.DB.prepare("UPDATE reports SET syncState = 'pending', syncClaimedAt = NULL WHERE id = ?1").bind(id).run();
      return;
    }
    await env.DB.prepare("UPDATE reports SET syncState = ?2, syncClaimedAt = NULL, issueNumber = ?3 WHERE id = ?1").bind(id, outcome.state, outcome.issueNumber ?? null).run();
  } catch (error) {
    console.error("feedback sync failed", id, error);
    await env.DB.prepare(
      `UPDATE reports SET syncAttempts = syncAttempts + 1, syncClaimedAt = NULL,
         syncState = CASE WHEN syncAttempts + 1 >= ?2 THEN 'failed' ELSE 'pending' END WHERE id = ?1`,
    ).bind(id, maxAttempts).run();
  }
}

// 补同步：GitHub 暂时失败或同类 issue 正在创建时留下的反馈，在 3 天内由每 30 分钟的定时任务补上（见 worker.ts）。
// 只取一分钟前的，给刚入库那条的同步留出时间。Workers 免费套餐每次调用最多 50 次 D1 查询，每条同步最多用 7 次，所以每次最多 4 条。
export async function retryPending(env: Env, now = Date.now()): Promise<void> {
  await env.DB.prepare("UPDATE reports SET syncState = 'failed', syncClaimedAt = NULL WHERE syncState IN ('pending', 'syncing') AND receivedAt < ?1")
    .bind(now - retryWindowMs).run();
  if (!env.GITHUB_TOKEN) return;
  const { results } = await env.DB.prepare(
    `SELECT id FROM reports WHERE receivedAt < ?1 AND (syncState = 'pending' OR (syncState = 'syncing' AND syncClaimedAt < ?2))
     ORDER BY receivedAt LIMIT ?3`,
  ).bind(now - retryDelayMs, now - claimTimeoutMs, retryBatch).all<{ id: string }>();
  for (const { id } of results) await syncReport(env, id, now);
}

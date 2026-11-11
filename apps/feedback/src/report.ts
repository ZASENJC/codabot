// 反馈请求体的校验与错误指纹。字段结构与上报端 apps/desktop/web/src/lib/feedback.ts 的 submitFeedback() 保持一致，两边同时改。

const clients = ["desktop", "mobile", "web", "relay", "browser"];
const errorSources = ["error", "rejection", "vue", "http"];
const logLevels = ["error", "warn", "request", "toast", "route"];
const maxLogs = 200;
const earliest = Date.UTC(2025, 0, 1);

const versionPattern = /^[\w.+-]{1,40}$/;
const platformPattern = /^[\w .,()/-]{0,40}$/;
const browserPattern = /^(?:[A-Za-z]{2,8}\/\d{1,4}|other)$/;
const languagePattern = /^[A-Za-z]{2,3}(?:-[A-Za-z\d]{1,8}){0,3}$/;
const routePattern = /^\/[\w/.:-]{0,200}$/;
// 去掉除换行与制表符之外的控制字符。
const controlCharacters = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g;

export class InvalidReport extends Error {}

function fail(field: string): never {
  throw new InvalidReport(field);
}

function record(value: unknown, field: string): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : fail(field);
}

function text(value: unknown, max: number, field: string, min = 0): string {
  if (typeof value !== "string") fail(field);
  const cleaned = value.replace(controlCharacters, "").trim();
  return cleaned.length >= min && cleaned.length <= max ? cleaned : fail(field);
}

function oneOf(value: unknown, allowed: string[], field: string): string {
  return typeof value === "string" && allowed.includes(value) ? value : fail(field);
}

// 运行环境字段来自浏览器，个别内核写法不常见；不合规时记为 other，不因此拒绝整条反馈。
function label(value: unknown, pattern: RegExp): string {
  return typeof value === "string" && pattern.test(value) ? value : "other";
}

export function parseReport(body: unknown, now: number) {
  const report = record(body, "body");
  if (report.schemaVersion !== 1) fail("schemaVersion");
  const app = record(report.app, "app");
  const environment = record(report.environment, "environment");
  let error: { source: string; name: string; message: string; stack: string } | null = null;
  if (report.error !== undefined) {
    const source = record(report.error, "error");
    error = {
      source: oneOf(source.source, errorSources, "error.source"),
      name: text(source.name, 80, "error.name", 1),
      message: text(source.message, 1000, "error.message"),
      stack: text(source.stack ?? "", 4000, "error.stack"),
    };
  }
  if (!Array.isArray(report.logs) || report.logs.length > maxLogs) fail("logs");
  const logs = report.logs.map((entry, index) => {
    const item = record(entry, `logs.${index}`);
    const at = item.at;
    if (typeof at !== "number" || !Number.isSafeInteger(at) || at < earliest || at > now + 86_400_000) fail(`logs.${index}.at`);
    return { at, level: oneOf(item.level, logLevels, `logs.${index}.level`), message: text(item.message, 1000, `logs.${index}.message`) };
  });
  return {
    description: text(report.description, 4000, "description", 1),
    steps: text(report.steps ?? "", 4000, "steps"),
    appVersion: typeof app.version === "string" && versionPattern.test(app.version) ? app.version : fail("app.version"),
    client: oneOf(app.client, clients, "app.client"),
    platform: label(environment.platform, platformPattern),
    browser: label(environment.browser, browserPattern),
    language: label(environment.language, languagePattern),
    route: typeof report.route === "string" && routePattern.test(report.route) ? report.route : fail("route"),
    error,
    logs,
  };
}

export type FeedbackReport = ReturnType<typeof parseReport>;

// 把消息里随每次运行变化的部分（地址、ID、数字、引号里的名称）换成占位符，同一个错误的不同实例得到同一个指纹。
// ACT: 规则偏粗，不同错误偶尔会被并到同一个 issue；需要更细时在这里加规则，旧指纹不迁移。
export function normalizeMessage(message: string): string {
  return message
    .replace(/https?:\/\/\S+/g, "<url>")
    .replace(/\b[\da-f]{8}-[\da-f]{4}-[\da-f]{4}-[\da-f]{4}-[\da-f]{12}\b/gi, "<id>")
    .replace(/\b[\da-f]{12,}\b/gi, "<hex>")
    .replace(/\d+/g, "<n>")
    .replace(/(["'“「《])[^"'”」》\n]{1,80}(["'”」》])/g, "$1…$2")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 300);
}

export async function fingerprintOf(error: { name: string; message: string }): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(`${error.name}\n${normalizeMessage(error.message)}`));
  return [...new Uint8Array(digest).slice(0, 8)].map(byte => byte.toString(16).padStart(2, "0")).join("");
}

// 北京时间的日期，每日上限按这个切日。
export function beijingDay(now: number): string {
  return new Date(now + 8 * 3_600_000).toISOString().slice(0, 10);
}

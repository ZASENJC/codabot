// 反馈日志的格式化与脱敏：凭据、邮箱、链接参数、本机路径与长随机串在记录时就替换掉，内存里也不留原文。
// ACT: 规则按常见写法匹配，含空格的路径只截到空格前；用户在反馈弹窗里能看到实际发送的内容，可取消附带日志。

const maxMessage = 1000;
const maxStackLines = 12;

function lastSegment(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? "";
}

const rules: [RegExp, string | ((match: string) => string)][] = [
  // 认证方案后面的凭据（Authorization: Bearer xxx、Basic xxx）整段替换，只留方案名；凭据至少 8 位，普通句子里的“Bearer token”不受影响。
  [/\b(bearer|basic|token|digest)\s+[\w.~+/-]{8,}=*/gi, "$1 <已隐藏>"],
  [/\b(authorization|api[-_]?key|access[-_]?token|refresh[-_]?token|token|secret|password|passwd|cookie)(["']?\s*[:=]\s*["']?)(?!\s*(?:bearer|basic|token|digest)\s)[^\s"',;&]{4,}/gi, "$1$2<已隐藏>"],
  [/\beyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]{8,}/g, "<已隐藏>"],
  [/\b(?:sk|pk|rk|ghp|gho|ghu|ghs|github_pat|xox[abp])[-_][\w-]{12,}/gi, "<已隐藏>"],
  [/[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g, "<邮箱>"],
  // 链接只保留协议、主机和路径。
  [/(https?:\/\/[^\s"'<>?#]*)[?#][^\s"'<>]*/g, "$1?…"],
  // 本机绝对路径只保留最后一段（文件名）。
  [/(?:\b[A-Za-z]:\\|\\\\|\/(?:Users|home|Volumes|private|var|tmp|mnt|media|opt|root|data|storage|sdcard)\/)[^\s"'<>|*?()]*/g, path => `…/${lastSegment(path)}`],
  [/[A-Za-z0-9+/_-]{40,}={0,2}/g, "<已隐藏>"],
];

export function redact(text: string): string {
  return rules.reduce((value, [pattern, replacement]) =>
    typeof replacement === "string" ? value.replace(pattern, replacement) : value.replace(pattern, replacement), text);
}

export function clip(text: string, max = maxMessage): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

function stringify(value: unknown): string {
  if (typeof value === "string") return value;
  if (value instanceof Error) return `${value.name}: ${value.message}`;
  if (value === null || typeof value !== "object") return String(value);
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return Object.prototype.toString.call(value);
  }
}

// console.error / warn 的参数拼成一行；脱敏与截断在写入日志时统一做。
export function joinArguments(values: unknown[]): string {
  return values.map(stringify).join(" ");
}

// 错误对象拆成名称、消息与调用栈（去掉与消息重复的首行，最多 12 帧）。
export function describeError(value: unknown): { name: string; message: string; stack: string } {
  if (!(value instanceof Error)) return { name: "Error", message: clip(redact(stringify(value))), stack: "" };
  const name = clip(value.name || "Error", 80);
  const frames = (value.stack ?? "").split("\n").map(line => line.trim()).filter(line => /^at\s|@/.test(line));
  return {
    name,
    message: clip(redact(value.message)),
    stack: clip(redact(frames.slice(0, maxStackLines).join("\n")), 4000),
  };
}

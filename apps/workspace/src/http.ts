// HTTP 请求解析、统一 JSON 响应信封与安全响应头辅助。

export const maxJsonBodyBytes = 2 * 1024 * 1024;
export const maxPublicSubmitBytes = 128 * 1024;

export interface ApiEnvelope<T> {
  code: number;
  data: T;
  message: string;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: number;
  readonly data: unknown;

  constructor(status: number, message: string, data: unknown = null, code = status) {
    super(message);
    this.status = status;
    this.code = code;
    this.data = data;
  }
}

export const baseSecurityHeaders: Record<string, string> = {
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "X-Frame-Options": "DENY",
};

export function jsonOk<T>(data: T, status = 200, message = "ok"): Response {
  const body: ApiEnvelope<T> = { code: 0, data, message };
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      ...baseSecurityHeaders,
    },
  });
}

export function jsonError(status: number, message: string, data: unknown = null, code = status): Response {
  const body: ApiEnvelope<unknown> = { code, data, message };
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      ...baseSecurityHeaders,
    },
  });
}

// 内嵌的静态 SVG（品牌标记）：只给 <img> 引用，CSP 禁掉其中一切脚本与外部加载；内容随部署变化，缓存一天。
export function svgResponse(svg: string): Response {
  return new Response(svg, {
    status: 200,
    headers: {
      "Content-Type": "image/svg+xml; charset=utf-8",
      "Cache-Control": "public, max-age=86400",
      "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'",
      ...baseSecurityHeaders,
    },
  });
}

export function htmlResponse(
  html: string,
  status = 200,
  options: {
    allowTurnstile?: boolean;
    noindex?: boolean;
    extraHeaders?: Record<string, string>;
  } = {},
): Response {
  const scriptSrc = options.allowTurnstile ? "https://challenges.cloudflare.com" : "'none'";
  const frameSrc = options.allowTurnstile ? "https://challenges.cloudflare.com" : "'none'";
  const csp = [
    "default-src 'none'",
    "style-src 'unsafe-inline'",
    "img-src 'self' https: data:",
    `script-src ${scriptSrc}`,
    `frame-src ${frameSrc}`,
    "form-action 'self'",
    "base-uri 'none'",
    "frame-ancestors 'none'",
  ].join("; ");

  const headers: Record<string, string> = {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store",
    "Content-Security-Policy": csp,
    ...baseSecurityHeaders,
    ...(options.extraHeaders ?? {}),
  };
  if (options.noindex) {
    headers["X-Robots-Tag"] = "noindex, nofollow";
  }
  return new Response(html, { status, headers });
}

export async function readLimitedBytes(request: Request, maxBytes: number): Promise<Uint8Array> {
  const contentLengthHeader = request.headers.get("Content-Length");
  if (contentLengthHeader) {
    const declared = Number(contentLengthHeader);
    if (Number.isFinite(declared) && declared > maxBytes) {
      throw new ApiError(413, `请求体超过 ${maxBytes} 字节上限`);
    }
  }
  if (!request.body) {
    return new Uint8Array(0);
  }
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value) continue;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel();
        throw new ApiError(413, `请求体超过 ${maxBytes} 字节上限`);
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const merged = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return merged;
}

export async function readJsonBody(
  request: Request,
  maxBytes = maxJsonBodyBytes,
  allowEmpty = false,
): Promise<Record<string, unknown>> {
  const bytes = await readLimitedBytes(request, maxBytes);
  const text = new TextDecoder().decode(bytes).trim();
  if (!text) {
    if (allowEmpty) return {};
    throw new ApiError(400, "请求体不能为空");
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new ApiError(400, "请求体不是有效 JSON");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new ApiError(400, "请求体必须是 JSON 对象");
  }
  return parsed as Record<string, unknown>;
}

export function asRecord(value: unknown, field: string): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new ApiError(400, `字段 ${field} 必须是对象`);
  }
  return value as Record<string, unknown>;
}

export function asOptionalRecord(value: unknown, field: string): Record<string, unknown> | undefined {
  if (value === undefined || value === null) return undefined;
  return asRecord(value, field);
}

export function asString(value: unknown, field: string, maxLength = 200_000): string {
  if (typeof value !== "string") {
    throw new ApiError(400, `字段 ${field} 必须是字符串`);
  }
  if (value.length > maxLength) {
    throw new ApiError(400, `字段 ${field} 长度超过限制`);
  }
  return value;
}

export function asNonEmptyString(value: unknown, field: string, maxLength = 200_000): string {
  const text = asString(value, field, maxLength).trim();
  if (!text) {
    throw new ApiError(400, `字段 ${field} 不能为空`);
  }
  return text;
}

export function asOptionalString(value: unknown, field: string, maxLength = 200_000): string | undefined {
  if (value === undefined || value === null) return undefined;
  return asString(value, field, maxLength);
}

export function asInteger(value: unknown, field: string, min = 0, max = Number.MAX_SAFE_INTEGER): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < min || value > max) {
    throw new ApiError(400, `字段 ${field} 必须是有效整数`);
  }
  return value;
}

export function asOptionalInteger(
  value: unknown,
  field: string,
  min = 0,
  max = Number.MAX_SAFE_INTEGER,
): number | undefined {
  if (value === undefined || value === null) return undefined;
  return asInteger(value, field, min, max);
}

export function asBoolean(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    throw new ApiError(400, `字段 ${field} 必须是布尔值`);
  }
  return value;
}

export function asOneOf<T extends string>(value: unknown, allowed: readonly T[], field: string): T {
  if (typeof value !== "string" || !allowed.includes(value as T)) {
    throw new ApiError(400, `字段 ${field} 取值无效`);
  }
  return value as T;
}

function matchesFallbackShape(candidate: unknown, fallback: string): boolean {
  const trimmed = fallback.trim();
  if (trimmed === "[]") {
    return Array.isArray(candidate);
  }
  if (trimmed === "{}") {
    return candidate !== null && typeof candidate === "object" && !Array.isArray(candidate);
  }
  return candidate !== null && candidate !== undefined;
}

export function safeJsonStringify(value: unknown, fallback = "{}"): string {
  if (value === undefined || value === null) return fallback;
  if (typeof value === "string") {
    try {
      const parsed: unknown = JSON.parse(value);
      return matchesFallbackShape(parsed, fallback) ? value : fallback;
    } catch {
      return fallback;
    }
  }
  if (!matchesFallbackShape(value, fallback)) return fallback;
  try {
    return JSON.stringify(value);
  } catch {
    return fallback;
  }
}

export function safeJsonParse<T>(raw: string | null | undefined, fallback: T): T {
  if (!raw) return fallback;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || parsed === undefined) return fallback;
    if (Array.isArray(fallback) && !Array.isArray(parsed)) return fallback;
    if (
      fallback !== null &&
      typeof fallback === "object" &&
      !Array.isArray(fallback) &&
      (typeof parsed !== "object" || Array.isArray(parsed))
    ) {
      return fallback;
    }
    return parsed as T;
  } catch {
    return fallback;
  }
}

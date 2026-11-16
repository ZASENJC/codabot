import { createHash, createHmac, randomBytes } from "node:crypto";

// Coda 合作站点协议 v1 的 S2S 签名：站点按 METHOD、带查询串的路径、时间戳、nonce 与正文摘要校验，
// 时间窗 ±300 秒，nonce 10 分钟内一次性。签名覆盖实际发送的字节，调用方必须签名与发送同一份正文。
export const partnerSessionPrefix = "pts_";

export type PartnerClientConfig = { clientId: string; secret: string };

export type PartnerSigner = {
  clientId: string;
  headers(method: string, pathWithQuery: string, body?: Uint8Array): Record<string, string>;
};

// 站点会话凭据以 `pts_` 开头；其他值（站点登录令牌、`sk-`）仍走 Bearer。
export function isPartnerSession(value: string | undefined): value is string {
  return typeof value === "string" && value.startsWith(partnerSessionPrefix) && /^[A-Za-z0-9_-]{8,512}$/.test(value);
}

export function assertPartnerClientConfig(config: PartnerClientConfig, label: string) {
  if (!/^[\x21-\x7e]{1,64}$/.test(config.clientId)) throw new Error(`${label} 的客户端 ID 无效`);
  if (!config.secret.trim() || config.secret.length > 512) throw new Error(`${label} 的客户端密钥无效`);
}

export const partnerApiPrefix = "/api/partner/coda/v1";

export type PartnerReply = { status: number; data: unknown };

export type PartnerClient = {
  signer: PartnerSigner;
  // 签名调用站点伙伴接口；session 为 `pts_` 会话值。只返回状态与解析后的 JSON（无正文或非 JSON 时为 null）。
  call(method: "GET" | "POST" | "DELETE", pathWithQuery: string, options?: { body?: unknown; session?: string }): Promise<PartnerReply>;
};

// 签名失败按站点每 60 秒最多告警一次：一次权益读取会并发多个签名请求，密钥或时钟出错时不能刷屏。
const signatureAlerts = new Map<string, number>();
export function reportPartnerSignatureFailure(origin: string, clientId: string) {
  const now = Date.now();
  if (now - (signatureAlerts.get(origin) ?? 0) < 60_000) return;
  signatureAlerts.set(origin, now);
  console.error("站点伙伴签名校验失败，请核对客户端 ID、密钥与服务器时间", { origin, clientId });
}

// 伙伴接口错误统一为 `{ error: { code } }`。
export function partnerErrorCode(data: unknown): string {
  const error = (data as { error?: { code?: unknown } } | null)?.error;
  return typeof error?.code === "string" ? error.code : "";
}

export function createPartnerClient({ origin, signer, fetchRequest }: {
  origin: string;
  signer: PartnerSigner;
  fetchRequest: typeof fetch;
}): PartnerClient {
  return {
    signer,
    async call(method, pathWithQuery, { body, session } = {}) {
      const bytes = body === undefined ? new Uint8Array() : new TextEncoder().encode(JSON.stringify(body));
      const headers: Record<string, string> = { Accept: "application/json", ...signer.headers(method, pathWithQuery, bytes) };
      if (body !== undefined) headers["Content-Type"] = "application/json";
      if (session) headers["X-Partner-Session"] = session;
      let response: Response;
      try {
        response = await fetchRequest(`${origin}${pathWithQuery}`, {
          method, headers, ...(body === undefined ? {} : { body: bytes }), redirect: "error", signal: AbortSignal.timeout(15000),
        });
      } catch {
        throw Object.assign(new Error("账号服务暂时不可用"), { status: 503 });
      }
      const text = await response.text().catch(() => "");
      let data: unknown = null;
      try { data = text.trim() ? JSON.parse(text) : null; } catch { data = null; }
      if (response.status === 401 && partnerErrorCode(data) === "invalid_signature") {
        // 签名、时间窗或 nonce 不通过是本端配置或时钟问题，不是会话失效：不删会话，按上游异常处理并告警。
        reportPartnerSignatureFailure(origin, signer.clientId);
        throw Object.assign(new Error("账号服务暂时不可用"), { status: 502, code: "partner_invalid_signature" });
      }
      return { status: response.status, data };
    },
  };
}

export function createPartnerSigner({ clientId, secret }: PartnerClientConfig): PartnerSigner {
  return {
    clientId,
    headers(method, pathWithQuery, body = new Uint8Array()) {
      const timestamp = String(Math.floor(Date.now() / 1000));
      const nonce = randomBytes(24).toString("base64url");
      const bodyHash = createHash("sha256").update(body).digest("hex");
      const signature = createHmac("sha256", secret)
        .update([method.toUpperCase(), pathWithQuery, timestamp, nonce, bodyHash].join("\n"))
        .digest("hex");
      return {
        "X-Coda-Client": clientId,
        "X-Coda-Timestamp": timestamp,
        "X-Coda-Nonce": nonce,
        "X-Coda-Signature": `v1=${signature}`,
      };
    },
  };
}

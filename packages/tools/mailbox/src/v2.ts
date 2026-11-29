import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };
type MailboxAction = "search" | "read" | "setRule";
type MailProvider = "outlook" | "gmail";

type MailboxAccountMeta = {
  provider: MailProvider;
  address: string;
  accountHandle: string;
};

type MailboxRule =
  | { kind: "all" }
  | { kind: "off" }
  | { kind: "sender"; value: string }
  | { kind: "domain"; value: string }
  | { kind: "subject"; value: string };

const allowedToolKeys = new Set(["action", "sender", "subject", "unread", "id", "rule"]);
const emailPattern = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const domainPattern = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$/i;
const maxBodyChars = 16000;
const maxSearchResults = 15;

function validateConfig(config: Record<string, unknown>) {
  if (Object.keys(config).length > 0) throw new Error("邮箱工具不接受额外配置字段");
  return {};
}

function parseRule(raw: unknown): MailboxRule {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new Error("rule 必须是对象");
  const record = raw as Record<string, unknown>;
  const keys = Object.keys(record);
  const kind = record.kind;
  if (kind === "all" || kind === "off") {
    if (keys.length !== 1) throw new Error(`rule.${kind} 不接受额外字段`);
    return { kind };
  }
  if (kind !== "sender" && kind !== "domain" && kind !== "subject") {
    throw new Error("无效的邮件通知规则 kind");
  }
  if (keys.some(k => k !== "kind" && k !== "value")) throw new Error("rule 包含未知字段");
  if (typeof record.value !== "string") throw new Error("rule.value 必须是字符串");
  const value = record.value.trim();
  if (kind === "sender") {
    if (!value || value.length > 320 || !emailPattern.test(value)) throw new Error("rule.value 必须是有效的邮箱地址");
    return { kind, value: value.toLowerCase() };
  }
  if (kind === "domain") {
    const normalized = value.toLowerCase();
    if (!normalized || normalized.length > 253 || !domainPattern.test(normalized)) throw new Error("rule.value 必须是有效的域名");
    return { kind, value: normalized };
  }
  if (!value || value.length > 200) throw new Error("rule.value 必须是 1 到 200 个字符的主题关键字");
  return { kind, value };
}

function makeTimeoutSignal(outer: AbortSignal, ms: number): AbortSignal {
  outer.throwIfAborted();
  const ctor = AbortSignal as unknown as { timeout(t: number): AbortSignal; any?(s: AbortSignal[]): AbortSignal };
  const timeout = ctor.timeout(ms);
  return typeof ctor.any === "function" ? ctor.any([outer, timeout]) : timeout;
}

function validateMessageId(raw: unknown): string {
  if (typeof raw !== "string") throw new Error("read 必须提供有效的邮件 id");
  const id = raw.trim();
  if (!id || id.length > 1024 || id === "." || id === ".." || /[\\/\x00-\x1f\x7f]/.test(id)) {
    throw new Error("read 必须提供有效的邮件 id");
  }
  return id;
}

function sanitizeGmailTerm(raw: string): string {
  return raw.replace(/["\\\r\n\x00-\x1f\x7f]/g, " ").trim();
}

function decodeUtf8(base64: string): string {
  return new TextDecoder("utf-8").decode(Uint8Array.fromBase64(base64));
}

function stripHtml(html: string): string {
  return html
    .replace(/<(script|style|head|noscript)\b[^<>]*>[\s\S]*?(?:<\/\1\s*>|$)/gi, "")
    .replace(/<[^<>]+>/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function decodeBase64Url(input: string): string {
  const normalized = input.replace(/-/g, "+").replace(/_/g, "/");
  const pad = normalized.length % 4 === 0 ? "" : "=".repeat(4 - (normalized.length % 4));
  return decodeUtf8(`${normalized}${pad}`);
}

function extractGmailBody(payload: Record<string, unknown> | undefined): string {
  if (!payload) return "";
  if (typeof payload.filename === "string" && payload.filename.trim().length > 0) return "";
  const body = payload.body as { data?: unknown } | undefined;
  const mime = typeof payload.mimeType === "string" ? payload.mimeType.toLowerCase() : "";
  if (typeof body?.data === "string" && body.data) {
    const text = decodeBase64Url(body.data);
    return mime === "text/html" ? stripHtml(text) : text;
  }
  const parts = Array.isArray(payload.parts) ? payload.parts : [];
  for (const part of parts) {
    if (!part || typeof part !== "object" || Array.isArray(part)) continue;
    const p = part as Record<string, unknown>;
    if (p.mimeType === "text/plain") {
      const found = extractGmailBody(p);
      if (found) return found;
    }
  }
  for (const part of parts) {
    if (!part || typeof part !== "object" || Array.isArray(part)) continue;
    const found = extractGmailBody(part as Record<string, unknown>);
    if (found) return found;
  }
  return "";
}

async function readAccountMeta(signal: AbortSignal): Promise<MailboxAccountMeta> {
  const res = await call("kv.get", { key: "mailbox.account" }, signal);
  if (res.state !== "found" || !res.value || typeof res.value !== "object" || Array.isArray(res.value)) {
    throw new Error("邮箱尚未连接，请先在「设置 → 扩展 → 插件 → 邮箱」中完成授权连接");
  }
  const record = res.value as Record<string, unknown>;
  const provider = record.provider;
  const address = record.address;
  const accountHandle = record.accountHandle;
  if ((provider !== "outlook" && provider !== "gmail") || typeof address !== "string" || !address || typeof accountHandle !== "string" || !accountHandle) {
    throw new Error("邮箱连接状态无效，请重新授权连接");
  }
  return { provider, address, accountHandle };
}

async function confirmOwnerAccess(summary: string, signal: AbortSignal): Promise<void> {
  const answer = await call("service", {
    service: "question",
    action: "ask",
    args: {
      title: "确认访问个人邮箱",
      question: summary,
      options: ["允许本次访问", "拒绝"],
    },
  }, signal);
  signal.throwIfAborted();
  if (!answer || typeof answer !== "object" || Array.isArray(answer)) {
    throw new Error("未获得主人确认，已拒绝访问邮箱");
  }
  const record = answer as Record<string, unknown>;
  const approved = record.skipped !== true && record.answer === "允许本次访问";
  if (!approved) {
    throw new Error("主人已拒绝本次邮箱访问请求");
  }
}

async function fetchJsonWithAccount(url: string, accountHandle: string, signal: AbortSignal): Promise<Record<string, unknown>> {
  const res = await call("fetch", {
    url,
    method: "GET",
    headers: { accept: "application/json" },
    credential: { kind: "pluginAccount", handle: accountHandle },
  }, makeTimeoutSignal(signal, 20000));
  signal.throwIfAborted();
  if (res.status < 200 || res.status >= 300) {
    throw new Error(`邮箱上游接口返回异常状态（HTTP ${res.status}）`);
  }
  const parsed: unknown = JSON.parse(decodeUtf8(res.body));
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("邮箱上游接口返回了无效 JSON");
  }
  return parsed as Record<string, unknown>;
}

async function searchMessages(
  account: MailboxAccountMeta,
  filter: { sender?: string; subject?: string; unread?: boolean },
  signal: AbortSignal,
): Promise<JsonObject[]> {
  if (account.provider === "outlook") {
    const clauses: string[] = [];
    if (filter.unread !== undefined) clauses.push(`isRead eq ${filter.unread ? "false" : "true"}`);
    if (filter.sender) clauses.push(`from/emailAddress/address eq '${filter.sender.replaceAll("'", "''")}'`);
    if (filter.subject) clauses.push(`contains(subject,'${filter.subject.replaceAll("'", "''")}')`);
    if (clauses.length > 0) clauses.unshift("receivedDateTime ge 1970-01-01T00:00:00Z");
    const query = [
      `$top=${maxSearchResults}`,
      "$select=id,subject,from,receivedDateTime,isRead",
      "$orderby=receivedDateTime desc",
      ...(clauses.length ? [`$filter=${encodeURIComponent(clauses.join(" and "))}`] : []),
    ].join("&");
    const data = await fetchJsonWithAccount(`https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages?${query}`, account.accountHandle, signal);
    const items = Array.isArray(data.value) ? data.value : [];
    return items.slice(0, maxSearchResults).map(item => {
      const m = (item && typeof item === "object" ? item : {}) as Record<string, unknown>;
      const from = (m.from as { emailAddress?: { address?: unknown } } | undefined)?.emailAddress?.address;
      return {
        id: typeof m.id === "string" ? m.id : "",
        subject: typeof m.subject === "string" ? m.subject : "",
        sender: typeof from === "string" ? from : "",
        at: typeof m.receivedDateTime === "string" ? m.receivedDateTime : "",
        unread: m.isRead === false,
      };
    });
  }

  const terms: string[] = ["in:inbox"];
  if (filter.unread === true) terms.push("is:unread");
  else if (filter.unread === false) terms.push("is:read");
  if (filter.sender) {
    const safeSender = sanitizeGmailTerm(filter.sender);
    if (safeSender) terms.push(`from:"${safeSender}"`);
  }
  if (filter.subject) {
    const safeSubject = sanitizeGmailTerm(filter.subject);
    if (safeSubject) terms.push(`subject:"${safeSubject}"`);
  }
  const listUrl = `https://gmail.googleapis.com/gmail/v1/users/me/messages?labelIds=INBOX&maxResults=${maxSearchResults}&q=${encodeURIComponent(terms.join(" "))}`;
  const listData = await fetchJsonWithAccount(listUrl, account.accountHandle, signal);
  const refs = Array.isArray(listData.messages) ? listData.messages.slice(0, maxSearchResults) : [];
  const results: JsonObject[] = [];
  for (const ref of refs) {
    signal.throwIfAborted();
    const rawId = ref && typeof ref === "object" && typeof (ref as { id?: unknown }).id === "string" ? (ref as { id: string }).id.trim() : "";
    if (!rawId || rawId === "." || rawId === ".." || /[\\/\x00-\x1f\x7f]/.test(rawId)) continue;
    const msg = await fetchJsonWithAccount(
      `https://gmail.googleapis.com/gmail/v1/users/me/messages/${encodeURIComponent(rawId)}?format=metadata&metadataHeaders=Subject&metadataHeaders=From&metadataHeaders=Date`,
      account.accountHandle,
      signal,
    );
    const labels = Array.isArray(msg.labelIds) ? msg.labelIds : [];
    if (!labels.includes("INBOX")) continue;
    const headers = Array.isArray((msg.payload as { headers?: unknown } | undefined)?.headers)
      ? ((msg.payload as { headers: Record<string, unknown>[] }).headers)
      : [];
    const header = (name: string) => {
      const found = headers.find(h => typeof h.name === "string" && h.name.toLowerCase() === name);
      return typeof found?.value === "string" ? found.value : "";
    };
    results.push({
      id: rawId,
      subject: header("subject"),
      sender: header("from"),
      at: header("date"),
      unread: labels.includes("UNREAD"),
    });
  }
  return results;
}

async function readMessage(account: MailboxAccountMeta, id: string, signal: AbortSignal): Promise<JsonObject> {
  if (account.provider === "outlook") {
    const url = `https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages/${encodeURIComponent(id)}?$select=id,subject,from,receivedDateTime,isRead,body`;
    const m = await fetchJsonWithAccount(url, account.accountHandle, signal);
    const from = (m.from as { emailAddress?: { address?: unknown } } | undefined)?.emailAddress?.address;
    const bodyObj = m.body as { contentType?: unknown; content?: unknown } | undefined;
    const rawBody = typeof bodyObj?.content === "string" ? bodyObj.content : "";
    const contentType = typeof bodyObj?.contentType === "string" ? bodyObj.contentType.toLowerCase() : "";
    const textBody = contentType === "html" ? stripHtml(rawBody) : rawBody;
    return {
      id: typeof m.id === "string" ? m.id : id,
      subject: typeof m.subject === "string" ? m.subject : "",
      sender: typeof from === "string" ? from : "",
      at: typeof m.receivedDateTime === "string" ? m.receivedDateTime : "",
      unread: m.isRead === false,
      body: textBody.slice(0, maxBodyChars),
    };
  }

  const m = await fetchJsonWithAccount(
    `https://gmail.googleapis.com/gmail/v1/users/me/messages/${encodeURIComponent(id)}?format=full`,
    account.accountHandle,
    signal,
  );
  const labels = Array.isArray(m.labelIds) ? m.labelIds : [];
  if (!labels.includes("INBOX")) {
    throw new Error("仅允许读取收件箱内的邮件");
  }
  const payload = (m.payload && typeof m.payload === "object" && !Array.isArray(m.payload) ? m.payload : undefined) as Record<string, unknown> | undefined;
  const headers = Array.isArray(payload?.headers) ? (payload.headers as Record<string, unknown>[]) : [];
  const header = (name: string) => {
    const found = headers.find(h => typeof h.name === "string" && h.name.toLowerCase() === name);
    return typeof found?.value === "string" ? found.value : "";
  };
  const body = extractGmailBody(payload).slice(0, maxBodyChars);
  return {
    id,
    subject: header("subject"),
    sender: header("from"),
    at: header("date"),
    unread: labels.includes("UNREAD"),
    body,
  };
}

const mailboxParameters: JsonObject = {
  type: "object",
  properties: {
    action: { type: "string", enum: ["search", "read", "setRule"], description: "Operation to perform." },
    sender: { type: "string", maxLength: 320, description: "search only: exact sender email filter." },
    subject: { type: "string", minLength: 1, maxLength: 200, description: "search only: subject keyword filter." },
    unread: { type: "boolean", description: "search only: filter by unread status." },
    id: { type: "string", minLength: 1, maxLength: 1024, description: "read only: inbox message ID." },
    rule: {
      type: "object",
      description: "setRule only: notification rule ({ kind: 'all'|'off' } or { kind: 'sender'|'domain'|'subject', value }).",
      properties: {
        kind: { type: "string", enum: ["all", "off", "sender", "domain", "subject"] },
        value: { type: "string", minLength: 1, maxLength: 320 },
      },
      required: ["kind"],
      additionalProperties: false,
    },
  },
  required: ["action"],
  additionalProperties: false,
};

const plugin: ToolPluginV2 = {
  validateConfig,
  async manage(action, input, signal) {
    signal.throwIfAborted();
    if (action === "status") {
      const accountRes = await call("kv.get", { key: "mailbox.account" }, signal);
      const ruleRes = await call("kv.get", { key: "mailbox.rule" }, signal);
      const meta = accountRes.state === "found" && accountRes.value && typeof accountRes.value === "object" && !Array.isArray(accountRes.value)
        ? (accountRes.value as Record<string, unknown>)
        : undefined;
      return {
        connected: Boolean(meta?.address),
        address: typeof meta?.address === "string" ? meta.address : undefined,
        provider: typeof meta?.provider === "string" ? meta.provider : undefined,
        rule: ruleRes.state === "found" ? ruleRes.value : { kind: "all" },
      };
    }
    if (action === "registerOauthCallback") {
      const routePath = input.provider === "gmail" ? "/" : "/mailbox";
      const reg = await call("routes.register", {
        mode: "oauthCallback",
        routes: [{ method: "GET", path: routePath }],
      }, signal);
      const stateBytes = await call("random", { length: 32 }, signal);
      return {
        registration: reg.registration,
        baseUrl: reg.baseUrl,
        routePath,
        stateNonceBytes: stateBytes.length > 0,
      };
    }
    if (action === "removeOauthCallback") {
      const registration = typeof input.registration === "string" ? input.registration.trim() : "";
      if (!registration) throw new Error("缺少 registration 参数");
      await call("routes.remove", { registration }, signal);
      return { removed: true };
    }
    if (action === "deliverNotice") {
      const dedupeKey = typeof input.dedupeKey === "string" ? input.dedupeKey.trim() : "";
      const label = typeof input.label === "string" ? input.label.trim() : "";
      const subject = typeof input.subject === "string" ? input.subject.trim() : "";
      return call("service", {
        service: "mailboxDelivery",
        action: "deliver",
        args: { dedupeKey, label, subject },
      }, signal);
    }
    throw new Error(`未知的邮箱管理动作：${action}`);
  },
  createTools({ config }) {
    validateConfig(config);
    return [{
      name: "mailbox",
      description: "Search the inbox by sender, subject or unread status; read one inbox message by ID; set the new-mail notification rule (all, sender, domain, subject, off).",
      parameters: mailboxParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (!allowedToolKeys.has(key)) throw new Error(`mailbox 不接受字段 ${key}`);
        }
        const action = args.action;
        if (action !== "search" && action !== "read" && action !== "setRule") {
          throw new Error("无效的邮箱操作 action");
        }
        const typedAction: MailboxAction = action;

        if (typedAction === "setRule") {
          if (args.sender !== undefined || args.subject !== undefined || args.unread !== undefined || args.id !== undefined) {
            throw new Error("setRule 仅接受 rule 参数");
          }
          const rule = parseRule(args.rule);
          await call("kv.set", { key: "mailbox.rule", value: rule }, signal);
          signal.throwIfAborted();
          const result: JsonObject = { rule };
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        }

        if (typedAction === "search") {
          if (args.id !== undefined || args.rule !== undefined) throw new Error("search 不接受 id 或 rule 参数");
          let sender: string | undefined;
          if (args.sender !== undefined) {
            if (typeof args.sender !== "string" || !emailPattern.test(args.sender.trim()) || args.sender.trim().length > 320) {
              throw new Error("sender 必须是有效的邮箱地址");
            }
            sender = args.sender.trim().toLowerCase();
          }
          let subject: string | undefined;
          if (args.subject !== undefined) {
            if (typeof args.subject !== "string" || !args.subject.trim() || args.subject.trim().length > 200) {
              throw new Error("subject 必须是 1 到 200 个字符");
            }
            subject = args.subject.trim();
          }
          let unread: boolean | undefined;
          if (args.unread !== undefined) {
            if (typeof args.unread !== "boolean") throw new Error("unread 必须是布尔值");
            unread = args.unread;
          }
          const account = await readAccountMeta(signal);
          await confirmOwnerAccess(`允许本次搜索邮箱 ${account.address} 的收件箱吗？`, signal);
          const list = await searchMessages(account, { sender, subject, unread }, signal);
          return { content: [{ type: "text", text: JSON.stringify(list) }], details: list };
        }

        if (args.sender !== undefined || args.subject !== undefined || args.unread !== undefined || args.rule !== undefined) {
          throw new Error("read 仅接受 id 参数");
        }
        const id = validateMessageId(args.id);
        const account = await readAccountMeta(signal);
        await confirmOwnerAccess(`允许本次读取邮箱 ${account.address} 中 ID 为 ${id.slice(0, 48)} 的邮件正文吗？`, signal);
        const message = await readMessage(account, id, signal);
        return { content: [{ type: "text", text: JSON.stringify(message) }], details: message };
      },
    }];
  },
};

export default plugin;

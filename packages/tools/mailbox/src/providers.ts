import { z } from "zod";
import type { MailState, Provider } from "./mailState";

const graph = "https://graph.microsoft.com/v1.0";
const gmail = "https://gmail.googleapis.com/gmail/v1/users/me";
const fields = "id,subject,from,receivedDateTime,isRead";
const googleScope = "https://www.googleapis.com/auth/gmail.readonly";
export const providers = {
  outlook: { authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize", token: "https://login.microsoftonline.com/common/oauth2/v2.0/token", scope: "offline_access User.Read Mail.Read" },
  gmail: { authorize: "https://accounts.google.com/o/oauth2/v2/auth", token: "https://oauth2.googleapis.com/token", scope: googleScope },
};
export function client(provider: Provider) {
  const id = provider === "outlook" ? process.env.CODA_MAIL_OUTLOOK_CLIENT_ID : process.env.CODA_MAIL_GMAIL_CLIENT_ID;
  return { id: id?.trim(), secret: provider === "gmail" ? process.env.CODA_MAIL_GMAIL_CLIENT_SECRET?.trim() : undefined };
}
export class MailError extends Error {
  constructor(readonly status: number, readonly reason = "") {
    super(reason === "invalid_grant" || status === 401 ? "邮箱授权已失效，请重新连接" :
      status === 429 ? "邮箱服务请求过多，请稍后再试" : `邮箱服务请求失败（${status}）`);
  }
}
export async function exchange(provider: Provider, params: Record<string, string>, signal?: AbortSignal) {
  const { id, secret } = client(provider);
  if (!id) throw new Error("此版本尚未配置该邮箱的 OAuth 应用");
  const response = await fetch(providers[provider].token, {
    method: "POST", redirect: "error", signal: timeout(signal),
    body: new URLSearchParams({ client_id: id, ...(secret ? { client_secret: secret } : {}), ...params }),
  });
  if (!response.ok) {
    const detail = await response.json().catch(() => ({})) as { error?: string };
    throw new MailError(response.status, detail.error);
  }
  return z.object({ access_token: z.string().min(1), refresh_token: z.string().min(1).optional() }).parse(await response.json());
}
function timeout(signal?: AbortSignal) {
  const limit = AbortSignal.timeout(20000);
  return signal ? AbortSignal.any([signal, limit]) : limit;
}
async function get(url: string, access: string, signal?: AbortSignal) {
  const target = new URL(url);
  if (![new URL(graph).origin, new URL(gmail).origin].includes(target.origin) || target.username || target.password) throw new Error("邮箱服务返回了无效地址");
  const response = await fetch(target, { headers: { Authorization: `Bearer ${access}`, Prefer: 'outlook.body-content-type="text", IdType="ImmutableId", odata.maxpagesize=50' }, redirect: "error", signal: timeout(signal) });
  if (!response.ok) throw new MailError(response.status);
  return response.json();
}
export async function identity(provider: Provider, access: string, signal?: AbortSignal) {
  if (provider === "gmail") {
    const profile = z.object({ emailAddress: z.string().min(1), historyId: z.string().min(1) }).parse(await get(`${gmail}/profile`, access, signal));
    return { address: profile.emailAddress, cursor: profile.historyId };
  }
  const profile = z.object({ mail: z.string().nullish(), userPrincipalName: z.string() }).parse(await get(`${graph}/me?$select=mail,userPrincipalName`, access, signal));
  return { address: profile.mail || profile.userPrincipalName, cursor: "" };
}
const graphMessage = z.object({
  id: z.string(), subject: z.string().nullish(), receivedDateTime: z.string(), isRead: z.boolean().optional(),
  from: z.object({ emailAddress: z.object({ address: z.string().nullish() }) }).nullish(), body: z.object({ content: z.string() }).optional(),
});
function outlookMessage(raw: unknown) {
  const message = graphMessage.parse(raw);
  return { id: message.id, subject: message.subject || "（无主题）", sender: message.from?.emailAddress.address || "", at: message.receivedDateTime,
    unread: !message.isRead, ...(message.body ? { body: message.body.content.slice(0, 16000) } : {}) };
}
type MailPart = { mimeType?: string; filename?: string; body?: { data?: string }; parts?: MailPart[] };
function textPart(part: MailPart, mime: string): string {
  if (part.filename) return "";
  if (part.mimeType === mime && part.body?.data) return Buffer.from(part.body.data, "base64url").toString("utf8").slice(0, 32000);
  return (part.parts ?? []).map(child => textPart(child, mime)).filter(Boolean).join("\n").slice(0, 32000);
}
async function googleMessage(id: string, access: string, full: boolean, signal?: AbortSignal) {
  const response = await get(`${gmail}/messages/${encodeURIComponent(id)}?format=${full ? "full" : "metadata&metadataHeaders=From&metadataHeaders=Subject"}`, access, signal);
  const message = z.object({ id: z.string(), internalDate: z.string(), labelIds: z.array(z.string()).default([]),
    payload: z.object({ headers: z.array(z.object({ name: z.string(), value: z.string() })).default([]) }).passthrough() }).parse(response);
  if (!message.labelIds.includes("INBOX")) throw new MailError(404);
  const header = (name: string) => message.payload.headers.find(item => item.name.toLowerCase() === name)?.value ?? "";
  const from = header("from");
  const part = message.payload as MailPart;
  return { id, subject: header("subject") || "（无主题）", sender: from.match(/<([^<>]+)>\s*$/)?.[1] ?? from,
    at: new Date(Number(message.internalDate)).toISOString(), unread: message.labelIds.includes("UNREAD"),
    ...(full ? { body: (textPart(part, "text/plain") || textPart(part, "text/html").replace(/<[^>]*>/g, " ")).slice(0, 16000) } : {}) };
}
export type Message = ReturnType<typeof outlookMessage>;
export async function readMessage(provider: Provider, id: string, access: string, signal?: AbortSignal) {
  if (id === "." || id === "..") throw new Error("无效的邮件编号");
  if (provider === "gmail") return googleMessage(id, access, true, signal);
  return outlookMessage(await get(`${graph}/me/mailFolders/inbox/messages/${encodeURIComponent(id)}?$select=${fields},body`, access, signal));
}
async function headers(ids: string[], access: string, signal?: AbortSignal) {
  const messages: Message[] = [];
  for (const id of new Set(ids)) {
    try { messages.push(await googleMessage(id, access, false, signal)); } catch (error) {
      if (!(error instanceof MailError && error.status === 404)) throw error;
    }
  }
  return messages;
}
export async function search(provider: Provider, input: { sender?: string; subject?: string; unread?: boolean }, access: string, signal?: AbortSignal) {
  const params = new URLSearchParams();
  if (provider === "gmail") {
    const quote = (value: string) => `"${value.replace(/["\\]/g, " ")}"`;
    params.set("q", [input.sender && `from:${quote(input.sender)}`, input.subject && `subject:${quote(input.subject)}`, input.unread && "is:unread"].filter(Boolean).join(" "));
    params.set("labelIds", "INBOX");
    params.set("maxResults", "15");
    const page = z.object({ messages: z.array(z.object({ id: z.string() })).default([]) }).parse(await get(`${gmail}/messages?${params}`, access, signal));
    return headers(page.messages.map(item => item.id), access, signal);
  }
  const literal = (value: string) => `'${value.replaceAll("'", "''")}'`;
  const filter = [input.sender && `from/emailAddress/address eq ${literal(input.sender)}`, input.subject && `contains(subject,${literal(input.subject)})`, input.unread && "isRead eq false"].filter(Boolean);
  if (filter.length) params.set("$filter", ["receivedDateTime ge 1900-01-01T00:00:00Z", ...filter].join(" and "));
  params.set("$orderby", "receivedDateTime desc");
  params.set("$top", "15");
  params.set("$select", fields);
  const page = z.object({ value: z.array(graphMessage) }).parse(await get(`${graph}/me/mailFolders/inbox/messages?${params}`, access, signal));
  return page.value.map(outlookMessage);
}
export async function changes(state: MailState, access: string, signal?: AbortSignal): Promise<{ messages: Message[]; cursor: string; page?: string; recovering?: boolean }> {
  if (state.provider === "outlook") {
    const initial = new URLSearchParams({ "$select": fields, "$filter": `receivedDateTime ge ${state.since}`, changeType: "created" });
    const url = state.page || state.cursor || `${graph}/me/mailFolders/inbox/messages/delta?${initial}`;
    if (new URL(url).origin !== new URL(graph).origin) throw new Error("Outlook 同步地址无效");
    const result = z.object({ value: z.array(z.record(z.string(), z.unknown())), "@odata.deltaLink": z.string().optional(), "@odata.nextLink": z.string().optional() }).parse(await get(url, access, signal));
    if (!result["@odata.nextLink"] && !result["@odata.deltaLink"]) throw new Error("Outlook 未返回同步位置");
    return { messages: result.value.filter(item => !item["@removed"]).map(outlookMessage), cursor: result["@odata.deltaLink"] ?? state.cursor, page: result["@odata.nextLink"] };
  }
  const params = new URLSearchParams({ maxResults: "25" });
  if (state.page) params.set("pageToken", state.page);
  const ref = z.object({ id: z.string() });
  if (state.recovering) {
    params.set("labelIds", "INBOX");
    params.set("q", `after:${Math.floor(Date.parse(state.since) / 1000) - 1}`);
    const result = z.object({ messages: z.array(ref).default([]), nextPageToken: z.string().optional() }).parse(await get(`${gmail}/messages?${params}`, access, signal));
    return { messages: await headers(result.messages.map(item => item.id), access, signal), cursor: state.cursor, page: result.nextPageToken, recovering: !!result.nextPageToken };
  }
  params.set("startHistoryId", state.cursor);
  params.set("historyTypes", "messageAdded");
  const result = z.object({ historyId: z.string(), history: z.array(z.object({ messagesAdded: z.array(z.object({ message: ref })).default([]) })).default([]), nextPageToken: z.string().optional() }).parse(await get(`${gmail}/history?${params}`, access, signal));
  const ids = result.history.flatMap(entry => entry.messagesAdded.map(item => item.message.id));
  return { messages: await headers(ids, access, signal), cursor: result.nextPageToken ? state.cursor : result.historyId, page: result.nextPageToken };
}

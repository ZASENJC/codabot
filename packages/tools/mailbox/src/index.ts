import { createHash } from "node:crypto";
import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";
import { authorizationStatus, cancelAuthorization, startAuthorization } from "./authorization";
import { loadState, providerSchema, removeState, ruleSchema, saveState, serial, type MailState } from "./mailState";
import { changes, client, exchange, identity, MailError, readMessage, search, type Message } from "./providers";

const query = z.strictObject({
  action: z.enum(["search", "read", "setRule"]), sender: z.email().max(320).optional(), subject: z.string().trim().min(1).max(200).optional(),
  unread: z.boolean().optional(), id: z.string().min(1).max(1024).optional(), rule: ruleSchema.optional(),
});
function matches(rule: MailState["rule"], mail: Message) {
  switch (rule.kind) {
    case "all": return true;
    case "off": return false;
    case "sender": return mail.sender.toLowerCase() === rule.value.toLowerCase();
    case "domain": return mail.sender.toLowerCase().split("@")[1] === rule.value.toLowerCase();
    case "subject": return mail.subject.toLowerCase().includes(rule.value.toLowerCase());
  }
}
let connection = new AbortController();
function cancelConnection() {
  cancelAuthorization();
  connection.abort();
  connection = new AbortController();
}
async function accessToken(directory: string, state: MailState, signal?: AbortSignal) {
  if (state.expired) throw new Error("邮箱需要重新授权，请断开后重新连接");
  try {
    const token = await exchange(state.provider, { grant_type: "refresh_token", refresh_token: state.refresh }, signal);
    if (token.refresh_token && token.refresh_token !== state.refresh) {
      state.refresh = token.refresh_token;
      await saveState(directory, state);
    }
    return token.access_token;
  } catch (error) {
    if (error instanceof MailError && error.reason === "invalid_grant") {
      state.expired = true;
      await saveState(directory, state);
    }
    throw error;
  }
}

const plugin: ToolPlugin = {
  validateConfig: config => z.strictObject({}).parse(config),
  dispose: cancelConnection,
  async manage(action, input, context) {
    const scope = context.mainMailbox;
    if (!scope) throw Object.assign(new Error("邮箱仅供本机主 Coda 私聊使用"), { status: 403 });
    const directory = context.dataDirectory;
    if (action === "status") {
      const state = await loadState(directory);
      return { ...authorizationStatus(directory, scope.file), address: state?.file === scope.file ? state.address : undefined,
        expired: state?.expired, detached: !!state && state.file !== scope.file, rule: state?.file === scope.file ? state.rule : undefined,
        providers: providerSchema.options.filter(provider => client(provider).id) };
    }
    if (action === "disconnect") cancelConnection();
    const signal = context.signal ? AbortSignal.any([connection.signal, context.signal]) : connection.signal;
    return serial(directory, async () => {
      signal.throwIfAborted();
      const state = await loadState(directory);
      if (action === "disconnect" || action === "cancel") {
        cancelAuthorization();
        if (action === "disconnect") await removeState(directory);
        return { ok: true };
      }
      if (action === "connect") return startAuthorization(directory, scope.file, providerSchema.parse(input.provider), signal);
      if (action !== "sync" || !scope.deliver) throw new Error("未知邮箱操作");
      if (!state || state.file !== scope.file || state.expired) return;
      const token = await accessToken(directory, state, signal);
      const deliver = scope.deliver;
      for (let page = 0; page < 4; page++) {
        let next: Awaited<ReturnType<typeof changes>>;
        try { next = await changes(state, token, signal); } catch (error) {
          if (!(error instanceof MailError) || !(error.status === 410 && state.provider === "outlook" || error.status === 404 && state.provider === "gmail" && !state.recovering)) throw error;
          const profile = await identity(state.provider, token, signal);
          state.cursor = profile.cursor;
          state.page = undefined;
          state.recovering = state.provider === "gmail";
          await deliver(`${state.bindingId}:${state.since}:reset`, "邮箱同步位置已失效", "正在补查收件箱，期间已移出的邮件可能无法找回");
          await saveState(directory, state);
          continue;
        }
        let latest = state.since;
        for (const mail of next.messages) {
          signal.throwIfAborted();
          if (Date.parse(mail.at) > Date.parse(latest)) latest = mail.at;
          if ((!state.cursor || state.recovering) && Date.parse(mail.at) < Date.parse(state.since) || !matches(state.rule, mail)) continue;
          const key = createHash("sha256").update(`${state.bindingId}:${mail.id}`).digest("hex");
          await deliver(key, `新邮件 · ${mail.sender || "未知发件人"}`, mail.subject);
        }
        state.cursor = next.cursor;
        state.page = next.page;
        state.recovering = next.recovering;
        if (!next.page && !next.recovering) state.since = latest;
        await saveState(directory, state);
        if (!next.page) break;
      }
    });
  },
  createTools(context) {
    if (!context.mainMailbox || context.mainMailbox !== "mcp" && !context.question) return [];
    return [{
      name: "mailbox", label: "邮箱", description: "Search the inbox by sender, subject or unread status; read one inbox message by ID; set the new-mail notification rule (all, sender, domain, subject, off).",
      parameters: z.toJSONSchema(query, { target: "draft-07" }), executionMode: "sequential",
      async execute(callId, args, signal) {
        const scope = context.mainMailbox;
        const directory = context.dataDirectory;
        if (!scope || scope === "mcp" || !directory || !context.question) throw Object.assign(new Error("邮箱仅供本机主 Coda 私聊使用"), { status: 403 });
        signal = signal ? AbortSignal.any([signal, connection.signal]) : connection.signal;
        const input = query.parse(args);
        const original = await serial(directory, () => loadState(directory));
        if (!original || original.file !== scope.file) throw new Error("请在「设置 → 扩展 → 插件 → 邮箱」中连接账号");
        const rule = input.rule;
        if (input.action === "setRule" && !rule || input.action === "read" && !input.id) throw new Error("邮箱操作缺少参数");
        if (input.action !== "setRule") {
          const fields = input.action === "read" ? "这封邮件的正文、发件人和主题" : "匹配邮件的发件人、主题、时间和编号";
          const answer = await context.question.ask(callId, { title: "允许在对话中使用邮件内容？", question: `${fields}将交给当前模型 ${scope.modelId}，并进入这段对话历史，供后续对话及已启用的记忆功能处理。`, options: ["允许本次读取", "取消"] }, signal);
          if (answer.skipped || answer.answer !== "允许本次读取") throw new Error("已取消读取邮箱");
        }
        const result = await serial(directory, async () => {
          signal?.throwIfAborted();
          const state = await loadState(directory);
          if (!state || state.file !== scope.file || state.bindingId !== original.bindingId) throw new Error("邮箱绑定已变更");
          if (input.action === "setRule" && rule) {
            state.rule = rule;
            await saveState(directory, state);
            return { rule };
          }
          const token = await accessToken(directory, state, signal);
          return input.action === "read" ? readMessage(state.provider, input.id!, token, signal) : search(state.provider, input, token, signal);
        });
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: {} };
      },
    }];
  },
};

export default plugin;

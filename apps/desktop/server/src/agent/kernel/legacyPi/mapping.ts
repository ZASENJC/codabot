import { customModelKey, parseCustomModelKey } from "@coda/contracts/customModel";
import { kernelCommands, parseKernelInput } from "@coda/contracts/kernelEvent";
import { sessionEntrySchema, sessionHeaderSchema, type SessionEntry, type SessionHeader } from "@coda/contracts/sessionFile";
import { fields } from "../sessionFile";
import { usageSchema } from "../usage";
import { validatePiMessage, validatePiSummary } from "./audit";

type Row = Record<string, unknown>;
const has = (row: Row) => Object.keys(row).length > 0;
const invalid = (): never => { throw new Error("invalid_format"); };
const id = (value: unknown) => parseKernelInput(kernelCommands.sessionHandle.shape.id, value);
function model(value: unknown) {
  const key = id(value);
  const custom = parseCustomModelKey(key);
  if (!custom && key.startsWith("custom:")) invalid();
  return custom ? { modelId: custom.modelId, customProviderId: custom.providerId } : { modelId: key };
}
const modelKey = (m: ReturnType<typeof model>) => m.customProviderId ? customModelKey(m.customProviderId, m.modelId) : m.modelId;
const wrap = (row: Row, key: string) => Object.hasOwn(row, key) ? { [key]: { value: row[key] } } : {};

type Audit = { entry?: Row; message?: Row; replacement?: Row; stringContent?: true; blocks?: Record<string, Row> };

// 只保存通用欄位無法表達的資料，不在 metadata 再存一份圖片、引數或正文。
function blocks(value: unknown, audit: Audit, role: unknown) {
  if (typeof value === "string") {
    if (role !== "system" && role !== "user" && role !== "custom" && role !== "edit") invalid();
    audit.stringContent = true;
    return [{ type: "text", text: value }];
  }
  if (!Array.isArray(value)) return invalid();
  return value.map((item, index) => {
    const { type, ...rest } = fields(item);
    id(type);
    let block: Row;
    switch (type) {
      case "text": block = { type, text: rest.text }; delete rest.text; break;
      case "image":
        if (role !== "user" && role !== "toolResult" && role !== "custom" && role !== "edit") invalid();
        block = { type, data: rest.data, mimeType: rest.mimeType }; delete rest.data; delete rest.mimeType; break;
      case "thinking":
        if (role !== "assistant" && role !== "edit") invalid();
        block = { type, text: rest.thinking }; delete rest.thinking; break;
      case "toolCall":
        if (role !== "assistant" && role !== "edit") invalid();
        block = { type, callId: rest.id, name: rest.name, args: rest.arguments };
        delete rest.id; delete rest.name; delete rest.arguments; break;
      default: throw new Error("unsupported_pi_block");
    }
    if (has(rest)) (audit.blocks ??= {})[index] = rest;
    return block;
  });
}

function restoreBlocks(value: readonly Row[], audit: Audit) {
  if (audit.stringContent) {
    if (value.length !== 1 || value[0]?.type !== "text") return invalid();
    return value[0].text;
  }
  return value.map((block, index) => {
    const extra = audit.blocks?.[index];
    if (block.type === "thinking") return { ...extra, type: block.type, thinking: block.text };
    if (block.type === "toolCall") return { ...extra, type: block.type, id: block.callId, name: block.name, arguments: block.args };
    return { ...extra, ...block };
  });
}

export function convertPiHeader(row: Row) {
  const { type, version, id, timestamp, cwd, parentSession, ...extra } = row;
  parseKernelInput(kernelCommands.sessionHandle.shape.id, type);
  if (type !== "session" || version !== 3 || has(extra)) throw new Error("unsupported_pi_header");
  return parseKernelInput(sessionHeaderSchema, { type, format: "codaSession", version: 2, id, timestamp, workspace: cwd,
    ...(parentSession === undefined ? {} : { parentSession }) });
}

export function restorePiHeader(header: SessionHeader) {
  const { id, timestamp, workspace, parentSession } = header;
  return { type: "session", version: 3, id, timestamp, cwd: workspace, ...(parentSession === undefined ? {} : { parentSession }) };
}

export function convertPiEntry(row: Row) {
  const { type, id: entryId, parentId, timestamp, ...rest } = row;
  id(type);
  const base = { id: entryId, parentId, timestamp };
  const audit: Audit = {};
  const take = (key: string) => { const value = rest[key]; delete rest[key]; return value; };
  let body: Row;
  switch (type) {
    case "message": {
      const { role, content, ...extra } = fields(take("message"));
      id(role);
      if (role === "custom" || role === "hookMessage") {
        const { customType, display, details: _details, ...message } = extra;
        validatePiMessage(role, message);
        body = { type: "customMessage", name: customType, display, content: blocks(content, audit, "custom"), ...wrap(extra, "details") };
        audit.message = { ...message, role };
        break;
      }
      if (role !== "user" && role !== "assistant" && role !== "system" && role !== "toolResult") throw new Error("unsupported_pi_role");
      validatePiMessage(role, extra);
      if (role === "toolResult") {
        body = { type: "toolResult", callId: extra.toolCallId, name: extra.toolName, isError: extra.isError, content: blocks(content, audit, role) };
        delete extra.toolCallId; delete extra.toolName; delete extra.isError;
      } else body = { type, role, content: blocks(content, audit, role) };
      audit.message = extra;
      break;
    }
    case "model_change": id(rest.provider); body = { type: "model", model: model(take("modelId")) }; break;
    case "usage": id(rest.provider); parseKernelInput(usageSchema, rest.usage);
      body = { type, category: take("kind"), model: model(take("model")), usage: take("usage") }; break;
    case "thinking_level_change": body = { type: "thinkingLevel", level: take("thinkingLevel") }; break;
    case "compaction": validatePiSummary(rest, true);
      body = { type, summary: take("summary"), firstKeptEntryId: take("firstKeptEntryId"), tokensBefore: take("tokensBefore") }; break;
    case "branch_summary": validatePiSummary(rest, false);
      body = { type: "branchSummary", fromId: take("fromId"), summary: take("summary") }; break;
    case "context_edit": {
      const replacement = take("replacement");
      const edit = replacement === null ? null : fields(replacement);
      body = { type: "contextEdit", targetId: take("targetId"), replacement: edit === null ? null : blocks(edit.content, audit, "edit") };
      if (edit) { const { content: _, ...extra } = edit; if (has(extra)) audit.replacement = extra; }
      break;
    }
    case "label": body = { type, targetId: take("targetId"), ...(Object.hasOwn(rest, "label") ? { label: take("label") } : {}) }; break;
    case "session_info": body = { type: "sessionInfo", ...(Object.hasOwn(rest, "name") ? { name: take("name") } : {}) }; break;
    case "custom": body = { type, name: take("customType"), ...wrap(rest, "data") }; delete rest.data; break;
    case "custom_message": body = { type: "customMessage", name: take("customType"), content: blocks(take("content"), audit, "custom"),
      display: take("display"), ...wrap(rest, "details") }; delete rest.details; break;
    default: throw new Error("unsupported_pi_entry");
  }
  if (has(rest)) audit.entry = rest;
  return parseKernelInput(sessionEntrySchema, { ...base, ...body, ...(has(audit) ? { metadata: { pi: audit } } : {}) });
}

// 供轉檔複核與 pi 歷史投影使用。標準欄位來自已驗證的 C3 entry，不由舊審計資料覆寫。
export function restorePiEntry(entry: SessionEntry): Row {
  const audit = (entry.metadata?.pi ?? {}) as Audit;
  const base = { ...audit.entry, id: entry.id, parentId: entry.parentId, timestamp: entry.timestamp };
  switch (entry.type) {
    case "toolResult": return { ...base, type: "message", message: { ...audit.message, role: "toolResult", toolCallId: entry.callId,
      toolName: entry.name, isError: entry.isError, content: restoreBlocks(entry.content, audit) } };
    case "message": return { ...base, type: entry.type, message: { ...audit.message, role: entry.role, content: restoreBlocks(entry.content, audit) } };
    case "model": return { ...base, type: "model_change", modelId: modelKey(entry.model) };
    case "usage": return { ...base, type: entry.type, kind: entry.category, model: modelKey(entry.model), usage: entry.usage };
    case "thinkingLevel": return { ...base, type: "thinking_level_change", thinkingLevel: entry.level };
    case "compaction": return { ...base, type: entry.type, summary: entry.summary, tokensBefore: entry.tokensBefore, firstKeptEntryId: entry.firstKeptEntryId };
    case "branchSummary": return { ...base, type: "branch_summary", summary: entry.summary, fromId: entry.fromId };
    case "contextEdit": return { ...base, type: "context_edit", targetId: entry.targetId, replacement: entry.replacement === null ? null
      : { ...audit.replacement, content: restoreBlocks(entry.replacement, audit) } };
    case "label": return { ...base, type: entry.type, targetId: entry.targetId, ...(entry.label === undefined ? {} : { label: entry.label }) };
    case "sessionInfo": return { ...base, type: "session_info", ...(entry.name === undefined ? {} : { name: entry.name }) };
    case "custom": return { ...base, type: entry.type, customType: entry.name, ...(entry.data ? { data: entry.data.value } : {}) };
    case "customMessage": {
      const message = { customType: entry.name, display: entry.display, content: restoreBlocks(entry.content, audit),
        ...(entry.details ? { details: entry.details.value } : {}) };
      return audit.message?.role === "custom" || audit.message?.role === "hookMessage"
        ? { ...base, type: "message", message: { ...audit.message, ...message } } : { ...base, type: "custom_message", ...message };
    }
  }
}

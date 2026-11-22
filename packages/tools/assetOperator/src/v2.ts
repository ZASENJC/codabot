import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type AssetAction = "list" | "read" | "create" | "update" | "mkdir" | "move" | "delete" | "import";
type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

const actionFields: Record<AssetAction, readonly string[]> = {
  list: ["path", "query", "cursor", "limit"],
  read: ["path", "offset", "limit"],
  create: ["path", "content", "sourcePath"],
  update: ["path", "content", "sourcePath", "revision"],
  mkdir: ["path"],
  move: ["path", "target"],
  delete: ["path"],
  import: ["path", "target"],
};

const assetParameters: JsonObject = {
  type: "object",
  properties: {
    action: { type: "string", enum: ["list", "read", "create", "update", "mkdir", "move", "delete", "import"] },
    path: { type: "string", maxLength: 4096, description: "Path relative to the global asset library. Optional or empty for list (library root); required for other actions." },
    query: { type: "string", maxLength: 500, description: "list only: recursively filter files under path by name or path; omit to list only the current directory." },
    cursor: { type: "string", maxLength: 1024, description: "list only: the nextCursor from the previous response; never construct it." },
    offset: { type: "integer", minimum: 1, description: "read only: 1-based start line." },
    limit: { type: "integer", minimum: 1, maximum: 2000, description: "Page size: max 50 items for list, max 2000 lines for read." },
    content: { type: "string", maxLength: 200000, description: "Full text content for create/update; exclusive with sourcePath. Not for fabricated Base64 media." },
    sourcePath: { type: "string", minLength: 1, maxLength: 4096, description: "Source file for create/update: an existing path relative to the current workspace, max 100 MB; exclusive with content." },
    revision: { type: "string", pattern: "^[a-f\\d]{64}$", description: "Required for update: the SHA-256 revision from the latest read, to avoid overwriting changed assets." },
    target: { type: "string", minLength: 1, maxLength: 4096, description: "move (required): destination path in the global library. import (optional): destination path in the current workspace; omit to create a unique new file." },
  },
  required: ["action"],
  additionalProperties: false,
};

function validateConfig(config: Record<string, unknown>) {
  for (const key of Object.keys(config)) {
    if (key !== "readOnly") throw new Error("全局资产管理配置包含未知字段");
  }
  const readOnly = config.readOnly ?? false;
  if (typeof readOnly !== "boolean") throw new Error("readOnly 必须是布尔值");
  return { readOnly };
}

function parseRequest(args: Record<string, unknown>): { action: AssetAction; payload: JsonObject } {
  const action = args.action;
  if (typeof action !== "string" || !Object.hasOwn(actionFields, action)) throw new Error("无效的资产操作 action");
  const allowed = actionFields[action as AssetAction];
  const payload: JsonObject = {};
  for (const [key, value] of Object.entries(args)) {
    if (key === "action" || value === undefined) continue;
    if (!allowed.includes(key)) throw new Error(`${action} 不接受 ${key}`);
    payload[key] = value as JsonValue;
  }
  const checkStr = (key: string, min: number, max: number) => {
    const val = payload[key];
    if (val === undefined) return undefined;
    if (typeof val !== "string" || val.length < min || val.length > max) throw new Error(`${key} 参数无效`);
    return val;
  };
  const path = checkStr("path", 0, 4096);
  checkStr("query", 0, 500);
  checkStr("cursor", 0, 1024);
  const content = checkStr("content", 0, 200000);
  const sourcePath = checkStr("sourcePath", 1, 4096);
  const revision = checkStr("revision", 64, 64);
  const target = checkStr("target", 1, 4096);
  if (payload.offset !== undefined && (typeof payload.offset !== "number" || !Number.isInteger(payload.offset) || payload.offset < 1)) {
    throw new Error("offset 必须是大于等于 1 的整数");
  }
  if (payload.limit !== undefined && (typeof payload.limit !== "number" || !Number.isInteger(payload.limit) || payload.limit < 1 || payload.limit > 2000)) {
    throw new Error("limit 必须是 1 到 2000 的整数");
  }
  if (revision !== undefined && !/^[a-f\d]{64}$/i.test(revision)) throw new Error("revision 必须是 64 位十六进制摘要");
  if (action !== "list" && !path?.trim()) throw new Error(`${action} 必须提供素材路径 path`);
  if (action === "list" && typeof payload.limit === "number" && payload.limit > 50) throw new Error("list 每页最多 50 项");
  if ((action === "create" || action === "update") && (content !== undefined) === (sourcePath !== undefined)) {
    throw new Error("content 和 sourcePath 必须且只能提供一个");
  }
  if (action === "update" && !revision) throw new Error("修改前必须先 read，并提供返回的 revision");
  if (action === "move" && !target?.trim()) throw new Error("move 必须提供目标路径 target");
  return { action: action as AssetAction, payload };
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const { readOnly } = validateConfig(config);
    return [{
      name: "assetOperator",
      description: `Manage the global asset library. list: paginated listing. read: text, supported images and documents (Office, OpenDocument, RTF, EPUB, CSV, PDF converted to Markdown; offset/limit count parsed lines; scanned PDFs need OCR first); other formats return file info; all reads return a revision. create: new file, never overwrites. update: replace an asset with full text or a workspace file. mkdir: create a folder. move: move or rename, never overwrites. delete: delete a file or empty folder. import: copy an asset into the current workspace, never overwrites. path is always relative to the global library; sourcePath is relative to the current workspace; files up to 100 MB. ${readOnly ? "Read-only mode: only list, read and import are allowed; import writes only a workspace copy." : "Before modifying a file, read it and pass its revision."}`,
      parameters: assetParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        const { action, payload } = parseRequest(args);
        if (readOnly && !["list", "read", "import"].includes(action)) {
          throw new Error("全局资产管理处于只读模式，仅允许查询、读取或导入工作区副本");
        }
        const result = await call("service", { service: "assets", action, args: payload }, signal);
        if (!result || typeof result !== "object" || Array.isArray(result) || !Array.isArray((result as { content?: unknown }).content)) {
          throw new Error("全局资产服务返回了无效结果");
        }
        const typed = result as { content: ({ type: "text"; text: string } | { type: "image"; data: string; mimeType: string })[]; details?: JsonValue; isError?: boolean };
        return { content: typed.content, details: typed.details ?? null, ...(typed.isError !== undefined ? { isError: typed.isError } : {}) };
      },
    }];
  },
};

export default plugin;

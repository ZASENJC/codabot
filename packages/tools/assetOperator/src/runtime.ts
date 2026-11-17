import { z } from "zod";

const requestSchema = z.object({
  action: z.enum(["list", "read", "create", "update", "mkdir", "move", "delete", "import"]),
  path: z.string().max(4096).optional().describe("Path relative to the global asset library. Optional or empty for list (library root); required for other actions."),
  query: z.string().max(500).optional().describe("list only: recursively filter files under path by name or path; omit to list only the current directory."),
  cursor: z.string().max(1024).optional().describe("list only: the nextCursor from the previous response; never construct it."),
  offset: z.number().int().min(1).optional().describe("read only: 1-based start line."),
  limit: z.number().int().min(1).max(2000).optional().describe("Page size: max 50 items for list, max 2000 lines for read."),
  content: z.string().max(200000).optional().describe("Full text content for create/update; exclusive with sourcePath. Not for fabricated Base64 media."),
  sourcePath: z.string().min(1).max(4096).optional().describe("Source file for create/update: an existing path relative to the current workspace, max 100 MB; exclusive with content."),
  revision: z.string().regex(/^[a-f\d]{64}$/i).optional().describe("Required for update: the SHA-256 revision from the latest read, to avoid overwriting changed assets."),
  target: z.string().min(1).max(4096).optional().describe("move (required): destination path in the global library. import (optional): destination path in the current workspace; omit to create a unique new file."),
}).strict();

const actionFields: Record<z.infer<typeof requestSchema>["action"], readonly string[]> = {
  list: ["path", "query", "cursor", "limit"],
  read: ["path", "offset", "limit"],
  create: ["path", "content", "sourcePath"],
  update: ["path", "content", "sourcePath", "revision"],
  mkdir: ["path"],
  move: ["path", "target"],
  delete: ["path"],
  import: ["path", "target"],
};

export const assetRequestSchema = requestSchema.superRefine((request, context) => {
  for (const [field, value] of Object.entries(request)) {
    if (field !== "action" && value !== undefined && !actionFields[request.action].includes(field)) {
      context.addIssue({ code: "custom", path: [field], message: `${request.action} 不接受 ${field}` });
    }
  }
  if (request.action !== "list" && !request.path?.trim()) {
    context.addIssue({ code: "custom", path: ["path"], message: `${request.action} 必须提供素材路径 path` });
  }
  if (request.action === "list" && request.limit !== undefined && request.limit > 50) {
    context.addIssue({ code: "custom", path: ["limit"], message: "list 每页最多 50 项" });
  }
  if ((request.action === "create" || request.action === "update") && (request.content !== undefined) === (request.sourcePath !== undefined)) {
    context.addIssue({ code: "custom", path: ["content"], message: "content 和 sourcePath 必须且只能提供一个" });
  }
  if (request.action === "update" && !request.revision) {
    context.addIssue({ code: "custom", path: ["revision"], message: "修改前必须先 read，并提供返回的 revision" });
  }
  if (request.action === "move" && !request.target?.trim()) {
    context.addIssue({ code: "custom", path: ["target"], message: "move 必须提供目标路径 target" });
  }
});

export type AssetRequest = z.infer<typeof assetRequestSchema>;

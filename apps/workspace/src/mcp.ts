// 远端受限 MCP Streamable HTTP 端点（POST /mcp）：
// 仅接受 coda_ws_agent_... Agent Token，按 scopesJson 过滤并暴露 8 个受限小驼峰工具与 opsKbSkill 资源。

import { authenticateAgentToken, type AgentScope, type AuthenticatedAgent } from "./auth";
import {
  createDocument,
  getDocumentById,
  getSurveySummary,
  listTodos,
  proposeKbEntry,
  sanitizeDocument,
  searchKbRunbooks,
  searchWorkspace,
  upsertTodo,
} from "./domainOps";
import {
  ApiError,
  asNonEmptyString,
  asOneOf,
  asOptionalInteger,
  asOptionalString,
  baseSecurityHeaders,
  maxJsonBodyBytes,
  readLimitedBytes,
} from "./http";
import type { D1Database, Env, TodoPriority, TodoStatus } from "./workerTypes";

const opsKbSkillUri = "coda://workspace/ops-kb-skill";

const opsKbSkillMarkdown = `# 团队运维知识库自动总结规范

## 1. 先检索防重
- 在调用 \`workspaceKbPropose\` 前，必须先调用 \`workspaceKbSearch\`（可按 \`serviceName\`、\`environment\`、\`tag\` 或关键词 \`q\` 检索）。
- 若已存在同类故障或同服务的 Runbook，应优先读取其 \`docId\` 与当前 \`revision\`（\`workspaceDocRead\`），并在 \`workspaceKbPropose\` 中传入 \`targetDocId\` 与 \`baseRevision\` 提交修订提案，避免重复新建词条。

## 2. 固定六段正文结构
请严格按以下六个二级标题组织正文：
1. \`## 现象\`：描述告警表现、报错信息、关键指标异常与触发条件。
2. \`## 影响范围\`：明确受影响服务、环境（prod/staging）、用户面或接口范围。
3. \`## 排查命令\`：给出可复现的只读排查命令、日志检索条件与指标查询方式。
4. \`## 根因定位\`：说明已确认的根本原因与关键证据链。
5. \`## 止血与修复\`：分步骤列出紧急止血动作、回滚方案与永久修复步骤。
6. \`## 后续预防\`：列出监控补齐、阈值调整、自动化校验或架构改进项。

## 3. 主动脱敏与隐私清理
- 提交前必须主动检查并移除正文中的任何私钥块（PEM）、云厂商 AK/SK、模型 API Key、JWT、Bearer/Basic 凭据、含密码数据库连接串以及个人手机号/邮箱/身份证号，统一替换为 \`<REDACTED>\`。
- 服务端 \`workspaceKbPropose\` 也会再次执行 Secret Scanner 预检；命中高危告警将在审稿箱标红阻断一键放行。

## 4. 强制人工审核边界
- 远端 MCP 物理上不提供直接发布或修改正式运维知识库的权限，所有提案均以 \`pending\` 状态进入团队审稿箱，由具备权限的成员人工核验后发布。
`;

interface McpToolDefinition {
  name: string;
  description: string;
  anyScopes: readonly AgentScope[];
  inputSchema: Record<string, unknown>;
  execute: (db: D1Database, agent: AuthenticatedAgent, args: Record<string, unknown>) => Promise<unknown>;
}

const todoStatuses = ["todo", "doing", "done", "archived"] as const;
const todoPriorities = ["low", "medium", "high", "urgent"] as const;
const draftDocTypes = ["doc", "report"] as const;

const mcpTools: readonly McpToolDefinition[] = [
  {
    name: "workspaceSearch",
    description: "在指定或全部空间内执行 FTS5 全文检索，返回匹配的文档与 TODO 列表。",
    anyScopes: ["doc:read", "kb:read"],
    inputSchema: {
      type: "object",
      properties: {
        q: { type: "string", description: "检索关键词" },
        spaceId: { type: "string", description: "可选：限定空间 ID" },
        limit: { type: "integer", minimum: 1, maximum: 50, description: "可选：最大返回条数" },
      },
      required: ["q"],
    },
    execute: async (db, _agent, args) => {
      const q = asOptionalString(args.q, "q", 500) ?? "";
      const spaceId = asOptionalString(args.spaceId, "spaceId", 100)?.trim() || undefined;
      const limit = asOptionalInteger(args.limit, "limit", 1, 50);
      return searchWorkspace(db, { q, spaceId, limit });
    },
  },
  {
    name: "workspaceDocRead",
    description: "按 docId 读取文档或已发布运维词条的完整 Markdown 与元数据。",
    anyScopes: ["doc:read"],
    inputSchema: {
      type: "object",
      properties: {
        docId: { type: "string", description: "文档 ID" },
      },
      required: ["docId"],
    },
    execute: async (db, _agent, args) => {
      const docId = asNonEmptyString(args.docId, "docId", 100);
      const doc = await getDocumentById(db, docId);
      if (!doc) {
        throw new ApiError(404, "文档不存在");
      }
      return sanitizeDocument(doc);
    },
  },
  {
    name: "workspaceKbSearch",
    description: "按关键词、服务名、环境或标签检索已发布的运维知识库（runbook）。",
    anyScopes: ["kb:read"],
    inputSchema: {
      type: "object",
      properties: {
        q: { type: "string", description: "可选：检索关键词" },
        serviceName: { type: "string", description: "可选：所属服务名" },
        environment: { type: "string", description: "可选：适用环境（如 prod/staging）" },
        tag: { type: "string", description: "可选：标签" },
        limit: { type: "integer", minimum: 1, maximum: 50, description: "可选：返回数量上限" },
      },
    },
    execute: async (db, _agent, args) => {
      const runbooks = await searchKbRunbooks(db, {
        q: asOptionalString(args.q, "q", 500),
        serviceName: asOptionalString(args.serviceName, "serviceName", 120),
        environment: asOptionalString(args.environment, "environment", 120),
        tag: asOptionalString(args.tag, "tag", 80),
        limit: asOptionalInteger(args.limit, "limit", 1, 50),
      });
      return { runbooks };
    },
  },
  {
    name: "workspaceKbPropose",
    description: "向运维知识库待审稿箱提交新建或修订提案，自动执行敏感凭据扫描；绝不直接发布到正式库。",
    anyScopes: ["kb:propose"],
    inputSchema: {
      type: "object",
      properties: {
        spaceId: { type: "string", description: "目标空间 ID（默认通常为 sp-ops）" },
        targetDocId: { type: "string", description: "可选：修订既有词条时传入目标 docId" },
        baseRevision: { type: "integer", minimum: 1, description: "可选：修订既有词条时的基线版本号" },
        proposedTitle: { type: "string", description: "提案标题" },
        proposedMd: { type: "string", description: "按运维规范组织的 Markdown 正文" },
        metaJson: { type: "object", description: "可选：运维元数据（serviceName/environment/severity/tags）" },
      },
      required: ["proposedTitle", "proposedMd"],
    },
    execute: async (db, agent, args) => {
      const spaceId = asOptionalString(args.spaceId, "spaceId", 100)?.trim() || "sp-ops";
      const targetDocId = asOptionalString(args.targetDocId, "targetDocId", 100)?.trim() || null;
      const baseRevision = asOptionalInteger(args.baseRevision, "baseRevision", 1) ?? null;
      const proposedTitle = asNonEmptyString(args.proposedTitle, "proposedTitle", 240);
      const proposedMd = asNonEmptyString(args.proposedMd, "proposedMd", 1_500_000);

      const { proposal, secretScanFlags } = await proposeKbEntry(db, {
        spaceId,
        targetDocId,
        baseRevision,
        proposedTitle,
        proposedMd,
        metaJson: args.metaJson,
        sourceKind: "remoteMcp",
        sourceDetail: `${agent.name} (${agent.id})`,
        submittedBy: agent.id,
      });

      return {
        proposalId: proposal.id,
        status: proposal.status,
        targetDocId: proposal.targetDocId,
        baseRevision: proposal.baseRevision,
        secretScanFlags,
      };
    },
  },
  {
    name: "workspaceTodoList",
    description: "按空间、状态、负责人或标签查询 TODO 便签列表。",
    anyScopes: ["doc:read", "todo:write"],
    inputSchema: {
      type: "object",
      properties: {
        spaceId: { type: "string", description: "可选：空间 ID" },
        status: { type: "string", enum: ["todo", "doing", "done", "archived"] },
        assigneeId: { type: "string", description: "可选：负责人 ID" },
        tag: { type: "string", description: "可选：标签" },
        limit: { type: "integer", minimum: 1, maximum: 200 },
      },
    },
    execute: async (db, _agent, args) => {
      const status =
        args.status !== undefined && args.status !== null
          ? (asOneOf(args.status, todoStatuses, "status") as TodoStatus)
          : undefined;
      const todos = await listTodos(db, {
        spaceId: asOptionalString(args.spaceId, "spaceId", 100)?.trim() || undefined,
        status,
        assigneeId: asOptionalString(args.assigneeId, "assigneeId", 100)?.trim() || undefined,
        tag: asOptionalString(args.tag, "tag", 80)?.trim() || undefined,
        limit: asOptionalInteger(args.limit, "limit", 1, 200),
      });
      return { todos };
    },
  },
  {
    name: "workspaceTodoUpsert",
    description: "新建或按 expectedRevision 乐观锁更新 TODO 便签（版本冲突时返回 409）。",
    anyScopes: ["todo:write"],
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string", description: "可选：更新已有 TODO 时传入" },
        spaceId: { type: "string", description: "空间 ID（默认 sp-general）" },
        title: { type: "string", description: "标题" },
        bodyMd: { type: "string", description: "可选：详情 Markdown" },
        status: { type: "string", enum: ["todo", "doing", "done", "archived"] },
        priority: { type: "string", enum: ["low", "medium", "high", "urgent"] },
        tags: { type: "array", items: { type: "string" } },
        dueAt: { type: "integer", description: "可选：截止时间戳（毫秒）" },
        linkedDocId: { type: "string", description: "可选：关联文档 ID" },
        expectedRevision: { type: "integer", minimum: 1, description: "更新已有 TODO 时必填版本号" },
      },
    },
    execute: async (db, agent, args) => {
      const id = asOptionalString(args.id, "id", 100)?.trim();
      const rawSpaceId = asOptionalString(args.spaceId, "spaceId", 100)?.trim();
      return upsertTodo(db, {
        id,
        spaceId: rawSpaceId || (id ? undefined : "sp-general"),
        title: asOptionalString(args.title, "title", 240)?.trim(),
        bodyMd: asOptionalString(args.bodyMd, "bodyMd", 100_000),
        status:
          args.status !== undefined && args.status !== null
            ? (asOneOf(args.status, todoStatuses, "status") as TodoStatus)
            : undefined,
        priority:
          args.priority !== undefined && args.priority !== null
            ? (asOneOf(args.priority, todoPriorities, "priority") as TodoPriority)
            : undefined,
        tags: args.tags !== null ? args.tags : undefined,
        dueAt: args.dueAt === null ? null : asOptionalInteger(args.dueAt, "dueAt", 0),
        linkedDocId:
          args.linkedDocId === null
            ? null
            : args.linkedDocId !== undefined
              ? (asOptionalString(args.linkedDocId, "linkedDocId", 100)?.trim() || null)
              : undefined,
        expectedRevision: asOptionalInteger(args.expectedRevision, "expectedRevision", 1),
        updatedBy: `agent:${agent.id}`,
      });
    },
  },
  {
    name: "workspaceSurveySummary",
    description: "获取调研表字段结构与样本统计摘要（已物理剥离受访者原始 IP 与 IP 哈希）。",
    anyScopes: ["survey:summary"],
    inputSchema: {
      type: "object",
      properties: {
        surveyId: { type: "string", description: "调研表 ID" },
      },
      required: ["surveyId"],
    },
    execute: async (db, _agent, args) => {
      const surveyId = asNonEmptyString(args.surveyId, "surveyId", 100);
      return getSurveySummary(db, surveyId);
    },
  },
  {
    name: "workspaceDocDraft",
    description: "在指定空间创建普通文档或调研分析报告草稿（不可直接创建正式 runbook）。",
    anyScopes: ["doc:draft"],
    inputSchema: {
      type: "object",
      properties: {
        spaceId: { type: "string", description: "空间 ID" },
        docType: { type: "string", enum: ["doc", "report"], description: "草稿类型，仅限 doc 或 report" },
        title: { type: "string", description: "文档标题" },
        contentMd: { type: "string", description: "Markdown 正文" },
        parentId: { type: "string", description: "可选：父文档 ID" },
      },
      required: ["spaceId", "title"],
    },
    execute: async (db, agent, args) => {
      const spaceId = asNonEmptyString(args.spaceId, "spaceId", 100);
      const docType =
        args.docType !== undefined && args.docType !== null
          ? asOneOf(args.docType, draftDocTypes, "docType")
          : "doc";
      const title = asNonEmptyString(args.title, "title", 240);
      const contentMd = asOptionalString(args.contentMd, "contentMd", 1_500_000) ?? "";
      const parentId = asOptionalString(args.parentId, "parentId", 100)?.trim() || null;

      const doc = await createDocument(db, {
        spaceId,
        parentId,
        docType,
        title,
        contentMd,
        authorId: `agent:${agent.id}`,
        authorName: agent.name,
        changeSummary: `远端 MCP 草稿 (${agent.name})`,
      });
      return sanitizeDocument(doc);
    },
  },
];

function hasAnyScope(agent: AuthenticatedAgent, required: readonly AgentScope[]): boolean {
  return required.some(scope => agent.scopes.includes(scope));
}

function rpcOk(id: string | number | null, result: unknown): Response {
  return new Response(JSON.stringify({ jsonrpc: "2.0", id, result }), {
    status: 200,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      ...baseSecurityHeaders,
    },
  });
}

function rpcError(
  id: string | number | null,
  code: number,
  message: string,
  data?: unknown,
  httpStatus = 200,
): Response {
  return new Response(JSON.stringify({ jsonrpc: "2.0", id, error: { code, message, data } }), {
    status: httpStatus,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      ...baseSecurityHeaders,
    },
  });
}

export async function handleMcpRequest(request: Request, env: Env): Promise<Response> {
  if (request.method !== "POST") {
    return rpcError(null, -32600, "MCP 仅支持 POST Streamable HTTP 请求", undefined, 405);
  }

  let agent: AuthenticatedAgent;
  try {
    agent = await authenticateAgentToken(request, env.DB);
  } catch (err) {
    const status = err instanceof ApiError ? err.status : 401;
    const message = err instanceof Error ? err.message : "Agent 鉴权失败";
    return rpcError(null, -32001, message, undefined, status);
  }

  let payload: unknown;
  try {
    const bytes = await readLimitedBytes(request, maxJsonBodyBytes);
    const rawText = new TextDecoder().decode(bytes);
    payload = JSON.parse(rawText);
  } catch (err) {
    if (err instanceof ApiError) {
      return rpcError(null, -32700, err.message, undefined, err.status);
    }
    return rpcError(null, -32700, "无效 JSON-RPC 请求体", undefined, 400);
  }

  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    return rpcError(null, -32600, "JSON-RPC 请求必须是单个对象", undefined, 400);
  }

  const reqObj = payload as Record<string, unknown>;
  const id =
    typeof reqObj.id === "string" || typeof reqObj.id === "number" || reqObj.id === null
      ? reqObj.id
      : undefined;
  const method = typeof reqObj.method === "string" ? reqObj.method : "";
  const params =
    reqObj.params && typeof reqObj.params === "object" && !Array.isArray(reqObj.params)
      ? (reqObj.params as Record<string, unknown>)
      : {};

  if (reqObj.jsonrpc !== "2.0" || !method) {
    return rpcError(id ?? null, -32600, "无效 JSON-RPC 2.0 报文", undefined, 400);
  }

  if (method === "notifications/initialized") {
    if (id === undefined) {
      return new Response(null, { status: 202, headers: { "Cache-Control": "no-store", ...baseSecurityHeaders } });
    }
    return rpcOk(id, {});
  }

  const rpcId = id ?? null;

  switch (method) {
    case "initialize":
      return rpcOk(rpcId, {
        protocolVersion: "2025-03-26",
        capabilities: {
          tools: {},
          resources: {},
        },
        serverInfo: {
          name: "coda-workspace-mcp",
          version: "1.0.0",
        },
      });

    case "ping":
      return rpcOk(rpcId, {});

    case "tools/list": {
      const tools = mcpTools
        .filter(tool => hasAnyScope(agent, tool.anyScopes))
        .map(tool => ({
          name: tool.name,
          description: tool.description,
          inputSchema: tool.inputSchema,
        }));
      return rpcOk(rpcId, { tools });
    }

    case "tools/call": {
      const toolName = typeof params.name === "string" ? params.name : "";
      const toolArgs =
        params.arguments && typeof params.arguments === "object" && !Array.isArray(params.arguments)
          ? (params.arguments as Record<string, unknown>)
          : {};
      const tool = mcpTools.find(item => item.name === toolName);
      if (!tool) {
        return rpcError(rpcId, -32601, `未知工具或未开放: ${toolName}`);
      }
      if (!hasAnyScope(agent, tool.anyScopes)) {
        return rpcError(rpcId, -32003, `当前 Agent Token 缺少调用 ${toolName} 所需的权限`);
      }

      try {
        const result = await tool.execute(env.DB, agent, toolArgs);
        return rpcOk(rpcId, {
          content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : "工具执行失败";
        const detail =
          err instanceof ApiError
            ? { code: err.code, message, data: err.data }
            : { code: 500, message };
        return rpcOk(rpcId, {
          isError: true,
          content: [{ type: "text", text: JSON.stringify(detail, null, 2) }],
        });
      }
    }

    case "resources/list":
      return rpcOk(rpcId, {
        resources: [
          {
            uri: opsKbSkillUri,
            name: "opsKbSkill",
            title: "团队运维知识库自动总结规范",
            description: "指导 Agent 先检索防重、按六段结构总结运维词条并主动移除敏感凭据",
            mimeType: "text/markdown",
          },
        ],
      });

    case "resources/read": {
      const uri = typeof params.uri === "string" ? params.uri : "";
      if (uri !== opsKbSkillUri) {
        return rpcError(rpcId, -32002, `未找到资源: ${uri}`);
      }
      return rpcOk(rpcId, {
        contents: [
          {
            uri: opsKbSkillUri,
            mimeType: "text/markdown",
            text: opsKbSkillMarkdown,
          },
        ],
      });
    }

    default:
      return rpcError(rpcId, -32601, `不支持的 MCP 方法: ${method}`);
  }
}

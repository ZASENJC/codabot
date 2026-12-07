// 成员 Token、管理员 Bootstrap 密钥与远端 MCP Agent Token 认证和授权。

import { constantTimeEqualHex, constantTimeEqualText, sha256Hex } from "./crypto";
import { ApiError, safeJsonParse } from "./http";
import type { D1Database, Env, MemberRole, MemberStatus } from "./workerTypes";

export const allowedAgentScopes = [
  "kb:read",
  "kb:propose",
  "todo:write",
  "doc:read",
  "survey:summary",
  "doc:draft",
  "survey:read",
] as const;

export type AgentScope = (typeof allowedAgentScopes)[number];

export interface AuthenticatedMember {
  id: string;
  displayName: string;
  role: MemberRole;
  status: MemberStatus;
}

export interface AuthenticatedAgent {
  id: string;
  name: string;
  scopes: AgentScope[];
  createdBy: string;
}

export function parseBearerToken(request: Request): string | null {
  const raw = request.headers.get("Authorization")?.trim();
  if (!raw) return null;
  const match = /^Bearer\s+(.+)$/i.exec(raw);
  if (!match || !match[1]) return null;
  const token = match[1].trim();
  return token.length > 0 ? token : null;
}

export async function verifyAdminSecret(request: Request, env: Env): Promise<void> {
  const configured = env.ADMIN_SECRET?.trim();
  if (!configured) {
    throw new ApiError(503, "服务端未配置 ADMIN_SECRET，无法执行初始化");
  }
  const provided = parseBearerToken(request);
  if (!provided) {
    throw new ApiError(401, "缺少管理员 Bearer 密钥");
  }
  const matched = await constantTimeEqualText(provided, configured);
  if (!matched) {
    throw new ApiError(401, "管理员密钥无效");
  }
}

export async function authenticateMember(request: Request, db: D1Database): Promise<AuthenticatedMember> {
  const token = parseBearerToken(request);
  if (!token || !token.startsWith("coda_ws_mem_")) {
    throw new ApiError(401, "缺少有效成员访问令牌");
  }
  const tokenHash = await sha256Hex(token);
  const row = await db
    .prepare("SELECT id, displayName, role, tokenHash, status FROM members WHERE tokenHash = ? LIMIT 1")
    .bind(tokenHash)
    .first<{
      id: string;
      displayName: string;
      role: MemberRole;
      tokenHash: string;
      status: MemberStatus;
    }>();

  if (!row || !constantTimeEqualHex(row.tokenHash, tokenHash)) {
    throw new ApiError(401, "成员访问令牌无效");
  }
  if (row.status !== "active") {
    throw new ApiError(403, "成员账号已停用");
  }
  return {
    id: row.id,
    displayName: row.displayName,
    role: row.role,
    status: row.status,
  };
}

export function requireRole(member: AuthenticatedMember, allowedRoles: readonly MemberRole[]): void {
  if (!allowedRoles.includes(member.role)) {
    throw new ApiError(403, "当前成员角色无权执行此操作");
  }
}

export function filterAllowedAgentScopes(scopes: unknown): AgentScope[] {
  if (!Array.isArray(scopes)) {
    throw new ApiError(400, "scopes 必须是字符串数组");
  }
  const result: AgentScope[] = [];
  const seen = new Set<string>();
  for (const item of scopes) {
    if (typeof item !== "string" || !allowedAgentScopes.includes(item as AgentScope)) {
      throw new ApiError(400, `不支持的 Agent 权限范围: ${String(item)}`);
    }
    if (!seen.has(item)) {
      seen.add(item);
      result.push(item as AgentScope);
    }
  }
  if (result.length === 0) {
    throw new ApiError(400, "至少需要指定一个有效 Agent 权限范围");
  }
  return result;
}

export async function authenticateAgentToken(request: Request, db: D1Database): Promise<AuthenticatedAgent> {
  const token = parseBearerToken(request);
  if (!token || !token.startsWith("coda_ws_agent_")) {
    throw new ApiError(401, "缺少有效远端 Agent 访问令牌");
  }
  const tokenHash = await sha256Hex(token);
  const row = await db
    .prepare(
      "SELECT id, name, tokenHash, scopesJson, createdBy, revokedAt FROM agentTokens WHERE tokenHash = ? LIMIT 1",
    )
    .bind(tokenHash)
    .first<{
      id: string;
      name: string;
      tokenHash: string;
      scopesJson: string;
      createdBy: string;
      revokedAt: number | null;
    }>();

  if (!row || !constantTimeEqualHex(row.tokenHash, tokenHash)) {
    throw new ApiError(401, "Agent 访问令牌无效");
  }
  if (row.revokedAt !== null) {
    throw new ApiError(403, "Agent 访问令牌已被吊销");
  }

  const parsedScopes = safeJsonParse<string[]>(row.scopesJson, []);
  const scopes = parsedScopes.filter((s): s is AgentScope =>
    allowedAgentScopes.includes(s as AgentScope),
  );
  if (scopes.length === 0) {
    throw new ApiError(403, "Agent 访问令牌未包含任何有效权限");
  }

  await db
    .prepare("UPDATE agentTokens SET lastUsedAt = ? WHERE id = ?")
    .bind(Date.now(), row.id)
    .run();

  return {
    id: row.id,
    name: row.name,
    scopes,
    createdBy: row.createdBy,
  };
}

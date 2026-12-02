// 健康检查与幂等初始化接口（/api/health、/api/bootstrap）。

import { verifyAdminSecret } from "./auth";
import { newId, randomToken, sha256Hex } from "./crypto";
import { asBoolean, asOptionalString, jsonOk, readJsonBody } from "./http";
import { initStatements } from "./schemaSql";
import { isR2Enabled } from "./storage";
import type { D1Database, Env } from "./workerTypes";

const defaultSpaces = [
  {
    id: "sp-general",
    name: "日常协作",
    kind: "general",
    description: "团队日常协作、任务便签与临时讨论记录",
    sortOrder: 1,
  },
  {
    id: "sp-docs",
    name: "在线文档",
    kind: "docs",
    description: "团队共享文档、方案设计与会议纪要",
    sortOrder: 2,
  },
  {
    id: "sp-ops",
    name: "运维知识库",
    kind: "opsKb",
    description: "Runbook 手册、排障复盘与经过审核的运维词条",
    sortOrder: 3,
  },
  {
    id: "sp-research",
    name: "用户调研",
    kind: "research",
    description: "外部匿名调研表单、样本管理与洞察报告",
    sortOrder: 4,
  },
] as const;

export async function readMetaMap(db: D1Database): Promise<Map<string, string>> {
  const result = await db.prepare("SELECT key, value FROM meta").all<{ key: string; value: string }>();
  const map = new Map<string, string>();
  for (const row of result.results) {
    map.set(row.key, row.value);
  }
  return map;
}

export async function handleHealth(env: Env): Promise<Response> {
  const r2Enabled = isR2Enabled(env);
  try {
    const meta = await readMetaMap(env.DB);
    const initialized = Boolean(meta.get("initializedAt") && meta.get("workspaceId"));
    return jsonOk({
      apiVersion: 1,
      schemaVersion: Number(meta.get("schemaVersion") ?? "1") || 1,
      syncMode: meta.get("syncMode") ?? "async-cas",
      r2Enabled,
      initialized,
      workspaceId: meta.get("workspaceId") ?? null,
      name: meta.get("name") ?? null,
    });
  } catch {
    return jsonOk({
      apiVersion: 1,
      schemaVersion: 1,
      syncMode: "async-cas",
      r2Enabled,
      initialized: false,
      workspaceId: null,
      name: null,
    });
  }
}

export async function handleBootstrap(request: Request, env: Env): Promise<Response> {
  await verifyAdminSecret(request, env);
  const body = await readJsonBody(request, 64 * 1024, true);

  const requestedWorkspaceId = asOptionalString(body.workspaceId, "workspaceId", 80)?.trim();
  const requestedName = asOptionalString(body.name, "name", 120)?.trim();
  const ownerDisplayName = asOptionalString(body.ownerDisplayName, "ownerDisplayName", 80)?.trim() || "Owner";
  const rotateOwnerToken =
    body.rotateOwnerToken !== undefined ? asBoolean(body.rotateOwnerToken, "rotateOwnerToken") : false;

  for (const sql of initStatements) {
    await env.DB.prepare(sql).run();
  }

  const existingMeta = await readMetaMap(env.DB);
  const alreadyInitialized = Boolean(existingMeta.get("initializedAt") && existingMeta.get("workspaceId"));
  const now = Date.now();
  const workspaceId = existingMeta.get("workspaceId") || requestedWorkspaceId || newId("ws");
  const name = requestedName || existingMeta.get("name") || "团队协作空间";
  const initializedAt = existingMeta.get("initializedAt") || String(now);
  const ipHashSalt = existingMeta.get("ipHashSalt") || randomToken("salt_", 24);
  const publicSigningKey = existingMeta.get("publicSigningKey") || randomToken("psk_", 32);

  await env.DB.batch([
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
      .bind("workspaceId", workspaceId),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
      .bind("name", name),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
      .bind("schemaVersion", "1"),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
      .bind("syncMode", "async-cas"),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO NOTHING")
      .bind("initializedAt", initializedAt),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO NOTHING")
      .bind("ipHashSalt", ipHashSalt),
    env.DB
      .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO NOTHING")
      .bind("publicSigningKey", publicSigningKey),
  ]);

  const spaceBatch = defaultSpaces.map(sp =>
    env.DB
      .prepare(
        "INSERT OR IGNORE INTO spaces (id, name, kind, description, sortOrder, createdAt) VALUES (?, ?, ?, ?, ?, ?)",
      )
      .bind(sp.id, sp.name, sp.kind, sp.description, sp.sortOrder, now),
  );
  await env.DB.batch(spaceBatch);

  const existingOwner = await env.DB
    .prepare("SELECT id FROM members WHERE role = 'owner' AND status = 'active' ORDER BY createdAt ASC LIMIT 1")
    .first<{ id: string }>();

  let ownerMemberId: string;
  let ownerToken: string | null = null;

  if (!existingOwner) {
    ownerMemberId = newId("mem");
    ownerToken = randomToken("coda_ws_mem_", 32);
    const tokenHash = await sha256Hex(ownerToken);
    await env.DB
      .prepare(
        "INSERT INTO members (id, displayName, role, tokenHash, status, createdAt) VALUES (?, ?, 'owner', ?, 'active', ?)",
      )
      .bind(ownerMemberId, ownerDisplayName, tokenHash, now)
      .run();
  } else if (rotateOwnerToken) {
    ownerMemberId = existingOwner.id;
    ownerToken = randomToken("coda_ws_mem_", 32);
    const tokenHash = await sha256Hex(ownerToken);
    await env.DB
      .prepare("UPDATE members SET tokenHash = ? WHERE id = ?")
      .bind(tokenHash, ownerMemberId)
      .run();
  } else {
    ownerMemberId = existingOwner.id;
  }

  return jsonOk({
    workspaceId,
    name,
    schemaVersion: 1,
    r2Enabled: isR2Enabled(env),
    ownerMemberId,
    ownerToken,
    alreadyInitialized,
  });
}

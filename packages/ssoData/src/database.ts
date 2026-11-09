import { SQL } from "bun";
import { createCipheriv, createDecipheriv, createHmac, hkdfSync, randomBytes, randomUUID } from "node:crypto";
import { generateEs256SigningKey, signEs256Jwt, verifyEs256Jwt } from "@coda/identity/oidc";
import type { OidcPrivateJwk, OidcPublicJwk, TenantId } from "@coda/identity/oidc";
import type { IdentitySession, IdentityStore, StoredIdentityChallenge } from "@coda/identity/types";

export type SsoMigration = { id: number; name: string; sql: string };

// 固定加锁顺序：sessions → oidcAuthCodes → oidcRefreshTokens，各表按主键升序，调用方须已持有所需的用户行锁。
export async function lockSessionGraph(tx: SQL, sessionId: string): Promise<void> {
  await tx`SELECT "id" FROM "sessions" WHERE "id" = ${sessionId} FOR UPDATE`;
  await tx`SELECT "codeHash" FROM "oidcAuthCodes" WHERE "sessionId" = ${sessionId} ORDER BY "codeHash" ASC FOR UPDATE`;
  await tx`SELECT "tokenHash" FROM "oidcRefreshTokens" WHERE "sessionId" = ${sessionId} ORDER BY "tokenHash" ASC FOR UPDATE`;
}

export async function lockUserGraph(tx: SQL, userId: string): Promise<void> {
  await tx`SELECT "id" FROM "sessions" WHERE "userId" = ${userId}::uuid ORDER BY "id" ASC FOR UPDATE`;
  await tx`SELECT "codeHash" FROM "oidcAuthCodes" WHERE "userId" = ${userId}::uuid ORDER BY "codeHash" ASC FOR UPDATE`;
  await tx`SELECT "tokenHash" FROM "oidcRefreshTokens" WHERE "userId" = ${userId}::uuid ORDER BY "tokenHash" ASC FOR UPDATE`;
}

// 只有 SSO 传入迁移：建表并生成存储密钥、签名密钥与默认客户端。网关不传，只连接 SSO 已初始化的数据库。
export async function createSsoDatabase({
  databaseUrl,
  secret,
  ssoOrigin,
  migrations,
  poolMax,
}: {
  databaseUrl: string;
  secret: string;
  ssoOrigin: string;
  migrations?: SsoMigration[];
  // 连接池上限，不传时用 Bun 默认值（10）。
  poolMax?: number;
}) {
  if (!databaseUrl.trim()) throw new Error("必须配置 CODA_SSO_DATABASE_URL");
  if (!/^[a-f0-9]{64}$/i.test(secret)) throw new Error("CODA_SSO_SECRET 必须为 64 位十六进制密钥");
  const masterKey = Buffer.from(secret, "hex");

  function encryptWithKey(key: Buffer, value: unknown, aad: string): string {
    const iv = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", key, iv);
    cipher.setAAD(Buffer.from(aad, "utf8"));
    const body = Buffer.concat([cipher.update(JSON.stringify(value), "utf8"), cipher.final()]);
    return `${iv.toString("base64url")}.${cipher.getAuthTag().toString("base64url")}.${body.toString("base64url")}`;
  }

  function decryptWithKey<T>(key: Buffer, payload: string, aad: string): T {
    const [ivPart, tagPart, bodyPart, extra] = payload.split(".");
    if (!ivPart || !tagPart || !bodyPart || extra !== undefined) throw new Error("加密记录格式无效");
    const iv = Buffer.from(ivPart, "base64url");
    const tag = Buffer.from(tagPart, "base64url");
    if (iv.length !== 12 || tag.length !== 16) throw new Error("加密记录参数长度无效");
    const decipher = createDecipheriv("aes-256-gcm", key, iv);
    decipher.setAAD(Buffer.from(aad, "utf8"));
    decipher.setAuthTag(tag);
    const text = Buffer.concat([decipher.update(Buffer.from(bodyPart, "base64url")), decipher.final()]).toString("utf8");
    return JSON.parse(text) as T;
  }

  const sql = new SQL(databaseUrl, { connectionTimeout: 10, ...(poolMax ? { max: poolMax } : {}) });
  try {
    if (migrations) await sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(70645891)`;
      await tx.unsafe(`
        CREATE TABLE IF NOT EXISTS "schemaMigrations" (
          "id" INTEGER PRIMARY KEY,
          "name" TEXT NOT NULL UNIQUE,
          "appliedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
        )
      `);
      const appliedRows = await tx`SELECT "id", "name" FROM "schemaMigrations" ORDER BY "id" ASC` as { id: number; name: string }[];
      const applied = new Map(appliedRows.map(row => [Number(row.id), row.name]));
      for (const migration of migrations) {
        const existing = applied.get(migration.id);
        if (existing !== undefined) {
          if (existing !== migration.name) throw new Error(`数据库迁移版本冲突: ${migration.id}`);
          continue;
        }
        await tx.unsafe(migration.sql);
        await tx`INSERT INTO "schemaMigrations" ("id", "name") VALUES (${migration.id}, ${migration.name})`;
      }
    });

    const dataKey = await sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(70645892)`;
      const rows = await tx`SELECT "sealed" FROM "storageKey" WHERE "id" = 1` as { sealed: string }[];
      if (rows[0]) {
        const raw = Buffer.from(decryptWithKey<string>(masterKey, rows[0].sealed, "storageKey:1"), "base64url");
        if (raw.length !== 32) throw new Error("数据库存储密钥长度异常");
        return raw;
      }
      if (!migrations) throw new Error("SSO 数据库尚未初始化，请先启动 SSO");
      const generated = randomBytes(32);
      const sealed = encryptWithKey(masterKey, generated.toString("base64url"), "storageKey:1");
      await tx`INSERT INTO "storageKey" ("id", "sealed") VALUES (1, ${sealed})`;
      return generated;
    });

    function seal(value: unknown, aad: string): string {
      return encryptWithKey(dataKey, value, aad);
    }

    function unseal<T>(payload: string, aad: string): T {
      return decryptWithKey<T>(dataKey, payload, aad);
    }

    type KeyedHashPurpose = "recoveryCode" | "emailCode";
    const keyedHashKeys = new Map<KeyedHashPurpose, Buffer>();

    function keyedHash(purpose: KeyedHashPurpose, value: string): string {
      let key = keyedHashKeys.get(purpose);
      if (!key) {
        key = Buffer.from(hkdfSync("sha256", dataKey, Buffer.alloc(0), `codaSso:keyedHash:${purpose}`, 32));
        keyedHashKeys.set(purpose, key);
      }
      return createHmac("sha256", key).update(value, "utf8").digest("hex");
    }

    function verifyKeyPairConsistency(kid: string, pub: OidcPublicJwk, priv: OidcPrivateJwk) {
      if (
        priv.kid !== kid ||
        pub.kid !== kid ||
        priv.kty !== "EC" ||
        priv.crv !== "P-256" ||
        priv.alg !== "ES256" ||
        priv.x !== pub.x ||
        priv.y !== pub.y
      ) {
        throw new Error("数据库中的 OIDC 签名密钥结构或公私钥不一致");
      }
      const nowSec = Math.floor(Date.now() / 1000);
      const probe = signEs256Jwt({
        kid,
        privateJwk: priv,
        typ: "at+jwt",
        payload: {
          iss: `${ssoOrigin}/oidc`,
          sub: "00000000-0000-4000-8000-000000000000",
          sid: "probe",
          tenant: "coda",
          aud: "codaWorkbench",
          azp: "codaWorkbench",
          scope: "openid",
          jti: "probe",
          iat: nowSec,
          nbf: nowSec,
          exp: nowSec + 60,
        },
      });
      verifyEs256Jwt({
        token: probe,
        keys: [pub],
        issuer: `${ssoOrigin}/oidc`,
        audience: "codaWorkbench",
        expectedTyp: "at+jwt",
        nowSeconds: nowSec,
      });
    }

    if (migrations) await sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(70645893)`;
      const keyRows = await tx`
        SELECT "kid", "publicJwk", "sealedPrivateJwk"
        FROM "signingKeys"
        WHERE "active" = true
          AND "notBefore" <= now()
          AND ("expiresAt" IS NULL OR "expiresAt" > now() + interval '10 minutes')
        ORDER BY "createdAt" DESC
        LIMIT 1
      ` as {
        kid: string;
        publicJwk: OidcPublicJwk;
        sealedPrivateJwk: string;
      }[];
      if (!keyRows[0]) {
        const generated = generateEs256SigningKey();
        verifyKeyPairConsistency(generated.kid, generated.publicJwk, generated.privateJwk);
        const sealedPrivate = seal(generated.privateJwk, `signingKey:${generated.kid}`);
        await tx`
          INSERT INTO "signingKeys" ("kid", "publicJwk", "sealedPrivateJwk", "active", "notBefore")
          VALUES (${generated.kid}, ${generated.publicJwk}::jsonb, ${sealedPrivate}, true, now())
        `;
      } else {
        const priv = unseal<OidcPrivateJwk>(keyRows[0].sealedPrivateJwk, `signingKey:${keyRows[0].kid}`);
        verifyKeyPairConsistency(keyRows[0].kid, keyRows[0].publicJwk, priv);
      }

      const defaultClients = [
        {
          clientId: "codaWorkbench",
          name: "Coda Bot 轻量工作台",
          clientType: "confidential",
          secretHash: null,
          redirectUris: [`${ssoOrigin}/api/cloud/auth/callback`],
          postLogoutRedirectUris: [`${ssoOrigin}/`],
          allowedTenants: ["coda", "siteA", "siteB"],
          allowedScopes: ["openid", "profile", "email", "offline_access", "coda.workbench", "coda.gateway"],
          defaultAudience: "codaWorkbench",
          allowedAudiences: ["codaWorkbench", "codaGateway"],
          requireConsent: false,
          enabled: false,
        },
        {
          clientId: "codaDesktop",
          name: "Coda Bot 桌面客户端",
          clientType: "public",
          secretHash: null,
          redirectUris: ["http://127.0.0.1/oidc/callback"],
          postLogoutRedirectUris: [],
          allowedTenants: ["coda", "siteA", "siteB"],
          allowedScopes: ["openid", "profile", "email", "offline_access", "coda.gateway", "coda.workbench"],
          defaultAudience: "codaGateway",
          allowedAudiences: ["codaGateway", "codaWorkbench"],
          requireConsent: false,
          enabled: true,
        },
      ];

      for (const client of defaultClients) {
        await tx`
          INSERT INTO "oidcClients" (
            "clientId", "name", "clientType", "secretHash", "redirectUris", "postLogoutRedirectUris",
            "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
          ) VALUES (
            ${client.clientId}, ${client.name}, ${client.clientType}, ${client.secretHash},
            ${client.redirectUris}::jsonb, ${client.postLogoutRedirectUris}::jsonb,
            ${client.allowedTenants}::jsonb, ${client.allowedScopes}::jsonb,
            ${client.defaultAudience}, ${client.allowedAudiences}::jsonb, ${client.requireConsent}, ${client.enabled}
          )
          ON CONFLICT ("clientId") DO UPDATE SET
            "allowedTenants" = EXCLUDED."allowedTenants",
            "allowedScopes" = EXCLUDED."allowedScopes",
            "allowedAudiences" = EXCLUDED."allowedAudiences"
        `;
      }
    });

    type ActiveSigningKey = { kid: string; publicJwk: OidcPublicJwk; privateJwk: OidcPrivateJwk };

    // ACT: 签名材料进程内缓存 30 秒；密钥轮换须先发布新公钥、至少 60 秒后再启用（当前仓库没有调用方）；多实例时改为共享失效通知。
    let signingKeyCache: { value: ActiveSigningKey; expiresAtMs: number } | undefined;

    async function activeSigningKey(): Promise<ActiveSigningKey> {
      if (signingKeyCache && signingKeyCache.expiresAtMs > Date.now()) return signingKeyCache.value;
      const rows = await sql`
        SELECT "kid", "publicJwk", "sealedPrivateJwk"
        FROM "signingKeys"
        WHERE "active" = true
          AND "notBefore" <= now()
          AND ("expiresAt" IS NULL OR "expiresAt" > now() + interval '10 minutes')
        ORDER BY "createdAt" DESC
        LIMIT 1
      ` as { kid: string; publicJwk: OidcPublicJwk; sealedPrivateJwk: string }[];
      const row = rows[0];
      if (!row) throw new Error("未找到可用的 OIDC 签名密钥");
      const value: ActiveSigningKey = {
        kid: row.kid,
        publicJwk: row.publicJwk,
        privateJwk: unseal<OidcPrivateJwk>(row.sealedPrivateJwk, `signingKey:${row.kid}`),
      };
      signingKeyCache = { value, expiresAtMs: Date.now() + 30_000 };
      return value;
    }

    async function publicJwks(): Promise<OidcPublicJwk[]> {
      const rows = await sql`
        SELECT "publicJwk"
        FROM "signingKeys"
        WHERE "expiresAt" IS NULL OR "expiresAt" > now() - interval '10 minutes'
        ORDER BY "createdAt" DESC
      ` as { publicJwk: OidcPublicJwk }[];
      return rows.map(row => row.publicJwk);
    }

    async function stageNextSigningKey(): Promise<OidcPublicJwk> {
      const generated = generateEs256SigningKey();
      verifyKeyPairConsistency(generated.kid, generated.publicJwk, generated.privateJwk);
      const sealedPrivate = seal(generated.privateJwk, `signingKey:${generated.kid}`);
      await sql`
        INSERT INTO "signingKeys" ("kid", "publicJwk", "sealedPrivateJwk", "active", "notBefore")
        VALUES (${generated.kid}, ${generated.publicJwk}::jsonb, ${sealedPrivate}, false, now())
      `;
      return generated.publicJwk;
    }

    async function activateStagedSigningKey(kid: string): Promise<void> {
      await sql.begin(async tx => {
        await tx`SELECT pg_advisory_xact_lock(70645893)`;
        const target = await tx`SELECT "kid" FROM "signingKeys" WHERE "kid" = ${kid}` as { kid: string }[];
        if (!target[0]) throw new Error("待启用的签名密钥不存在");
        await tx`
          UPDATE "signingKeys"
          SET "active" = false, "expiresAt" = COALESCE("expiresAt", now() + interval '10 minutes')
          WHERE "active" = true AND "kid" <> ${kid}
        `;
        await tx`UPDATE "signingKeys" SET "active" = true, "notBefore" = now() WHERE "kid" = ${kid}`;
      });
      signingKeyCache = undefined;
    }

    function resolveTenantFromIssuer(issuer: string, siteMap: Map<string, TenantId>): TenantId {
      if (issuer === ssoOrigin || issuer === `${ssoOrigin}/oidc`) return "coda";
      const mapped = siteMap.get(issuer);
      if (!mapped) throw Object.assign(new Error("未知身份签发方"), { status: 401 });
      return mapped;
    }

    function createIdentityStore(siteMap: Map<string, TenantId>): IdentityStore {
      return {
        async getSession(id: string): Promise<IdentitySession | undefined> {
          const rows = await sql`
            SELECT s."id", s."userId", s."tenant", s."sealed", s."revoked", s."expiresAt",
                   u."username", u."displayName", u."status", u."authVersion"
            FROM "sessions" s
            JOIN "users" u ON u."id" = s."userId"
            WHERE s."id" = ${id}
          ` as {
            id: string;
            userId: string;
            tenant: TenantId;
            sealed: string;
            revoked: boolean;
            expiresAt: Date;
            username: string;
            displayName: string;
            status: string;
            authVersion: string;
          }[];
          const row = rows[0];
          if (!row) return undefined;
          const expiresAt = row.expiresAt.getTime();
          if (row.revoked || row.status !== "active" || expiresAt <= Date.now()) {
            return undefined;
          }
          try {
            const payload = unseal<{ profile: IdentitySession["profile"]; credentials: IdentitySession["credentials"] }>(
              row.sealed,
              `session:${row.id}:${row.userId}:${row.tenant}`,
            );
            if (row.tenant === "coda") {
              const expectedToken = `coda:${row.userId}:${row.authVersion}`;
              if (payload.credentials.accessToken !== expectedToken) return undefined;
            }
            return {
              id: row.id,
              userId: row.userId,
              profile: { ...payload.profile, username: row.username, displayName: row.displayName },
              credentials: payload.credentials,
              expiresAt,
            };
          } catch {
            return undefined;
          }
        },

        async saveSession(session: IdentitySession, create = false): Promise<boolean> {
          const tenant = resolveTenantFromIssuer(session.profile.issuer, siteMap);
          const subject = tenant === "coda"
            ? session.profile.subject
            : JSON.stringify([session.profile.issuer, session.profile.subject]);

          return sql.begin(async tx => {
            let userId = session.userId;
            if (create) {
              if (tenant === "coda") {
                const userRows = await tx`
                  SELECT "id", "status", "authVersion"
                  FROM "users"
                  WHERE "id" = ${subject}::uuid AND "tenant" = 'coda'
                  FOR UPDATE
                ` as { id: string; status: string; authVersion: string }[];
                if (!userRows[0] || userRows[0].status !== "active") return false;
                const expectedToken = `coda:${userRows[0].id}:${userRows[0].authVersion}`;
                if (session.credentials.accessToken !== expectedToken) return false;
                userId = userRows[0].id;
              } else {
                const candidateId = randomUUID();
                const userRows = await tx`
                  INSERT INTO "users" ("id", "tenant", "subject", "username", "displayName")
                  VALUES (${candidateId}::uuid, ${tenant}, ${subject}, ${session.profile.username}, ${session.profile.displayName})
                  ON CONFLICT ("tenant", "subject") DO UPDATE SET
                    "username" = EXCLUDED."username",
                    "displayName" = EXCLUDED."displayName",
                    "updatedAt" = now()
                  RETURNING "id", "status"
                ` as { id: string; status: string }[];
                if (!userRows[0] || userRows[0].status !== "active") return false;
                userId = userRows[0].id;
              }
              session.userId = userId;
              const sealed = seal(
                { profile: session.profile, credentials: session.credentials },
                `session:${session.id}:${userId}:${tenant}`,
              );
              await tx`
                INSERT INTO "sessions" ("id", "userId", "tenant", "sealed", "revoked", "expiresAt")
                VALUES (${session.id}, ${userId}::uuid, ${tenant}, ${sealed}, false, ${new Date(session.expiresAt)})
              `;
              return true;
            }

            const preLookup = await tx`
              SELECT "userId", "tenant" FROM "sessions" WHERE "id" = ${session.id}
            ` as { userId: string; tenant: TenantId }[];
            if (!preLookup[0] || preLookup[0].tenant !== tenant) return false;
            userId = preLookup[0].userId;

            const lockedUser = await tx`
              SELECT "id", "status", "authVersion" FROM "users" WHERE "id" = ${userId}::uuid FOR UPDATE
            ` as { id: string; status: string; authVersion: string }[];
            if (!lockedUser[0] || lockedUser[0].status !== "active") return false;

            const existing = await tx`
              SELECT "userId", "tenant", "sealed", "revoked" FROM "sessions" WHERE "id" = ${session.id} FOR UPDATE
            ` as { userId: string; tenant: TenantId; sealed: string; revoked: boolean }[];
            if (!existing[0] || existing[0].revoked || existing[0].tenant !== tenant) return false;

            if (tenant === "coda") {
              const currentExpected = `coda:${userId}:${lockedUser[0].authVersion}`;
              let dbAccessToken: string | undefined;
              try {
                const currentPayload = unseal<{ credentials: IdentitySession["credentials"] }>(
                  existing[0].sealed,
                  `session:${session.id}:${userId}:${tenant}`,
                );
                dbAccessToken = currentPayload.credentials.accessToken;
              } catch {
                return false;
              }
              if (dbAccessToken !== currentExpected) return false;
              session.credentials = { ...session.credentials, accessToken: currentExpected };
            }

            session.userId = userId;
            const sealed = seal(
              { profile: session.profile, credentials: session.credentials },
              `session:${session.id}:${userId}:${tenant}`,
            );
            await tx`
              UPDATE "sessions"
              SET "sealed" = ${sealed}, "expiresAt" = ${new Date(session.expiresAt)}
              WHERE "id" = ${session.id} AND "revoked" = false
            `;
            await tx`
              UPDATE "users"
              SET "username" = ${session.profile.username}, "displayName" = ${session.profile.displayName}, "updatedAt" = now()
              WHERE "id" = ${userId}::uuid
            `;
            return true;
          });
        },

        // SSO 与网关进程可能同时刷新同一站点会话：在一个事务内按 用户行 → 会话行（与 saveSession 相同顺序）加锁后重读再刷新，
        // 后到者等前者提交后读到新凭据，不会用已被上游轮换的刷新令牌重放而误撤销会话。上游请求有 15 秒超时，锁持有时间随之受限。
        async refreshSession(id, refresh): Promise<IdentitySession | undefined> {
          return sql.begin(async tx => {
            const owner = await tx`SELECT "userId" FROM "sessions" WHERE "id" = ${id}` as { userId: string }[];
            if (!owner[0]) return undefined;
            const users = await tx`
              SELECT "username", "displayName", "status", "authVersion" FROM "users" WHERE "id" = ${owner[0].userId}::uuid FOR UPDATE
            ` as { username: string; displayName: string; status: string; authVersion: string }[];
            const rows = await tx`
              SELECT "userId", "tenant", "sealed", "revoked", "expiresAt" FROM "sessions" WHERE "id" = ${id} FOR UPDATE
            ` as { userId: string; tenant: TenantId; sealed: string; revoked: boolean; expiresAt: Date }[];
            const user = users[0];
            const row = rows[0];
            if (!user || user.status !== "active" || !row || row.revoked || row.userId !== owner[0].userId || row.expiresAt.getTime() <= Date.now()) {
              return undefined;
            }
            const aad = `session:${id}:${row.userId}:${row.tenant}`;
            const payload = unseal<{ profile: IdentitySession["profile"]; credentials: IdentitySession["credentials"] }>(row.sealed, aad);
            if (row.tenant === "coda" && payload.credentials.accessToken !== `coda:${row.userId}:${user.authVersion}`) return undefined;
            const credentials = await refresh(payload.credentials);
            if (credentials !== payload.credentials) {
              await tx`UPDATE "sessions" SET "sealed" = ${seal({ profile: payload.profile, credentials }, aad)} WHERE "id" = ${id}`;
            }
            return {
              id,
              userId: row.userId,
              profile: { ...payload.profile, username: user.username, displayName: user.displayName },
              credentials,
              expiresAt: row.expiresAt.getTime(),
            };
          });
        },

        async deleteSession(id: string): Promise<void> {
          await sql.begin(async tx => {
            await lockSessionGraph(tx, id);
            await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${id}`;
            await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${id}`;
          });
        },

        async getChallenge(id: string): Promise<StoredIdentityChallenge | undefined> {
          const rows = await sql`
            SELECT "id", "tenant", "issuer", "sealed", "attempts", "expiresAt"
            FROM "loginFlows"
            WHERE "id" = ${id}
          ` as { id: string; tenant: TenantId; issuer: string; sealed: string; attempts: number; expiresAt: Date }[];
          const row = rows[0];
          if (!row || row.expiresAt.getTime() <= Date.now()) {
            if (row) await sql`DELETE FROM "loginFlows" WHERE "id" = ${id}`;
            return undefined;
          }
          try {
            const challenge = unseal<StoredIdentityChallenge["challenge"]>(row.sealed, `flow:${row.id}:${row.issuer}`);
            return { id: row.id, issuer: row.issuer, challenge, attempts: Number(row.attempts) };
          } catch {
            await sql`DELETE FROM "loginFlows" WHERE "id" = ${id}`;
            return undefined;
          }
        },

        async saveChallenge(flow: StoredIdentityChallenge): Promise<void> {
          const tenant = resolveTenantFromIssuer(flow.issuer, siteMap);
          const codaUserMatch = tenant === "coda" ? /^([0-9a-f-]{36}):\d+$/.exec(flow.challenge.token) : null;
          const userId = codaUserMatch?.[1] ?? null;
          const sealed = seal(flow.challenge, `flow:${flow.id}:${flow.issuer}`);
          const expiresAt = new Date(flow.challenge.expiresAt);
          await sql`
            INSERT INTO "loginFlows" ("id", "tenant", "userId", "issuer", "sealed", "attempts", "expiresAt")
            VALUES (${flow.id}, ${tenant}, ${userId ? `${userId}` : null}::uuid, ${flow.issuer}, ${sealed}, ${flow.attempts}, ${expiresAt})
            ON CONFLICT ("id") DO UPDATE SET
              "sealed" = EXCLUDED."sealed",
              "attempts" = EXCLUDED."attempts",
              "expiresAt" = EXCLUDED."expiresAt"
          `;
        },

        async deleteChallenge(id: string): Promise<void> {
          await sql`DELETE FROM "loginFlows" WHERE "id" = ${id}`;
        },
      };
    }

    return {
      sql,
      seal,
      unseal,
      keyedHash,
      activeSigningKey,
      publicJwks,
      stageNextSigningKey,
      activateStagedSigningKey,
      createIdentityStore,
      close: async () => { await sql.close(); },
    };
  } catch (error) {
    await sql.close().catch(() => {});
    throw error;
  }
}

export type SsoDatabase = Awaited<ReturnType<typeof createSsoDatabase>>;

import { Database } from "bun:sqlite";
import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { resolve } from "node:path";
import { chmod, lstat, mkdir } from "@coda/file";
import type { IdentitySession, IdentityStore, StoredIdentityChallenge } from "@coda/identity/types";

const initialSchema = `
CREATE TABLE storageKey (id INTEGER PRIMARY KEY CHECK(id=1), sealed TEXT NOT NULL);
CREATE TABLE users (id TEXT PRIMARY KEY);
CREATE TABLE sessions (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), sealed TEXT NOT NULL, expiresAt INTEGER NOT NULL);
CREATE INDEX sessionsExpiry ON sessions(expiresAt);
CREATE TABLE loginFlows (id TEXT PRIMARY KEY, sealed TEXT NOT NULL, expiresAt INTEGER NOT NULL);
CREATE TABLE userSettings (userId TEXT PRIMARY KEY REFERENCES users(id), revision TEXT NOT NULL, data TEXT NOT NULL);
CREATE TABLE projects (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), name TEXT NOT NULL, origin TEXT NOT NULL DEFAULT 'cloud' CHECK(origin IN ('cloud','desktop')), deleted INTEGER NOT NULL DEFAULT 0, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL);
CREATE INDEX projectsOwner ON projects(userId, updatedAt);
CREATE TABLE assets (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), name TEXT NOT NULL, mimeType TEXT NOT NULL, size INTEGER NOT NULL CHECK(size >= 0), kind TEXT NOT NULL DEFAULT 'input' CHECK(kind IN ('input','generated','export')), clientRef TEXT, state TEXT NOT NULL CHECK(state IN ('reserved','ready','deleting')), createdAt INTEGER NOT NULL);
CREATE INDEX assetsOwner ON assets(userId, projectId, state);
CREATE UNIQUE INDEX assetsClientRef ON assets(userId, projectId, clientRef) WHERE clientRef IS NOT NULL;
CREATE TABLE tasks (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), requestId TEXT NOT NULL, requestHash TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('queued','running','succeeded','failed','cancelled','unknown')), providerId TEXT NOT NULL, upstreamTaskId TEXT, sealed TEXT NOT NULL, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL, UNIQUE(userId, requestId));
CREATE INDEX tasksOwner ON tasks(userId, projectId, createdAt);
CREATE INDEX tasksPending ON tasks(state, createdAt);
CREATE TABLE chatTurns (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), requestId TEXT NOT NULL, requestHash TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('running','succeeded','failed','unknown')), sealed TEXT NOT NULL, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL, UNIQUE(userId, requestId));
CREATE INDEX chatTurnsOwner ON chatTurns(userId, projectId, createdAt);
CREATE INDEX chatTurnsActive ON chatTurns(userId, state);
CREATE TABLE aiRequests (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), requestId TEXT NOT NULL, requestHash TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('running','succeeded','failed','unknown')), sealed TEXT NOT NULL, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL, UNIQUE(userId, requestId));
CREATE INDEX aiRequestsOwner ON aiRequests(userId, projectId, createdAt);
CREATE INDEX aiRequestsActive ON aiRequests(userId, state);
CREATE TABLE taskCursors (state TEXT PRIMARY KEY, createdAt INTEGER NOT NULL, id TEXT NOT NULL);
CREATE TABLE taskSchedule (taskId TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE, dueAt INTEGER NOT NULL, lastAttempt INTEGER NOT NULL DEFAULT 0);
CREATE INDEX taskScheduleDue ON taskSchedule(dueAt, lastAttempt);
CREATE TABLE workbenchSettings (userId TEXT PRIMARY KEY REFERENCES users(id), data TEXT NOT NULL, updatedAt INTEGER NOT NULL);
PRAGMA user_version = 13;
`;

const conversationSchema = `
CREATE TABLE chatTurns (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), requestId TEXT NOT NULL, requestHash TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('running','succeeded','failed','unknown')), sealed TEXT NOT NULL, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL, UNIQUE(userId, requestId));
CREATE INDEX chatTurnsOwner ON chatTurns(userId, projectId, createdAt);
CREATE INDEX chatTurnsActive ON chatTurns(userId, state);
PRAGMA user_version = 2;
`;

const deviceSchema = `
CREATE TABLE deviceAuthorizations (id TEXT PRIMARY KEY, codeHash TEXT NOT NULL UNIQUE, challenge TEXT NOT NULL, name TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','approved','denied','consumed')), sessionId TEXT REFERENCES sessions(id) ON DELETE CASCADE, sealed TEXT, expiresAt INTEGER NOT NULL, createdAt INTEGER NOT NULL);
CREATE INDEX deviceAuthorizationsExpiry ON deviceAuthorizations(expiresAt);
CREATE TABLE deviceSessions (id TEXT PRIMARY KEY, sessionId TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, requestId TEXT NOT NULL, confirmed INTEGER NOT NULL DEFAULT 0, expiresAt INTEGER NOT NULL);
CREATE INDEX deviceSessionsExpiry ON deviceSessions(expiresAt);
PRAGMA user_version = 3;
`;

// 已有工程一律是线上来源、已有素材一律是用户投入；SQLite 的 ADD COLUMN 带回默认值，旧行无需重写。
const originSchema = `
ALTER TABLE projects ADD COLUMN origin TEXT NOT NULL DEFAULT 'cloud' CHECK(origin IN ('cloud','desktop'));
ALTER TABLE assets ADD COLUMN kind TEXT NOT NULL DEFAULT 'input' CHECK(kind IN ('input','generated','export'));
ALTER TABLE assets ADD COLUMN clientRef TEXT;
CREATE UNIQUE INDEX assetsClientRef ON assets(userId, projectId, clientRef) WHERE clientRef IS NOT NULL;
PRAGMA user_version = 4;
`;

const aiRequestSchema = `
CREATE TABLE aiRequests (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), projectId TEXT NOT NULL REFERENCES projects(id), requestId TEXT NOT NULL, requestHash TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('running','succeeded','failed','unknown')), sealed TEXT NOT NULL, createdAt INTEGER NOT NULL, updatedAt INTEGER NOT NULL, UNIQUE(userId, requestId));
CREATE INDEX aiRequestsOwner ON aiRequests(userId, projectId, createdAt);
CREATE INDEX aiRequestsActive ON aiRequests(userId, state);
PRAGMA user_version = 5;
`;

// 旧用户手工 Key 不可逆删除；不读取或输出密封内容，其他审计记录保持原样。
const legacyCredentialSchema = `
DROP TABLE IF EXISTS credentials;
PRAGMA user_version = 6;
`;

const taskCursorSchema = `
CREATE TABLE taskCursors (state TEXT PRIMARY KEY, createdAt INTEGER NOT NULL, id TEXT NOT NULL);
PRAGMA user_version = 7;
`;

const taskScheduleSchema = `
CREATE TABLE taskSchedule (taskId TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE, dueAt INTEGER NOT NULL, lastAttempt INTEGER NOT NULL DEFAULT 0);
CREATE INDEX taskScheduleDue ON taskSchedule(dueAt, lastAttempt);
PRAGMA user_version = 8;
`;

const shadowUserSchema = `
DROP TABLE IF EXISTS deviceSessions;
DROP TABLE IF EXISTS deviceAuthorizations;
PRAGMA user_version = 9;
`;

// 线上工程工作区（已下线）：旧库升级时仍按原顺序建表，随后由 retireWorkspace.ts 删除对象与表并升到版本 11。
const workspaceSchema = `
CREATE TABLE workspaceFiles (projectId TEXT NOT NULL REFERENCES projects(id), userId TEXT NOT NULL REFERENCES users(id), path TEXT NOT NULL COLLATE NOCASE, type TEXT NOT NULL CHECK(type IN ('file','directory')), objectId TEXT, size INTEGER NOT NULL DEFAULT 0 CHECK(size >= 0), revision TEXT, updatedAt INTEGER NOT NULL, PRIMARY KEY(projectId, path));
CREATE INDEX workspaceFilesOwner ON workspaceFiles(userId);
CREATE TABLE workspaceObjects (objectId TEXT PRIMARY KEY, userId TEXT NOT NULL, projectId TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','garbage')), createdAt INTEGER NOT NULL);
CREATE INDEX workspaceObjectsState ON workspaceObjects(state, createdAt);
CREATE TABLE workbenchSettings (userId TEXT PRIMARY KEY REFERENCES users(id), data TEXT NOT NULL, updatedAt INTEGER NOT NULL);
PRAGMA user_version = 10;
`;

export async function createCloudDatabase(dataDirectory: string, secret: string) {
  if (!/^[a-f0-9]{64}$/i.test(secret)) throw new Error("CODA_CLOUD_SECRET 必须为固定的 32 字节十六进制密钥");
  const key = Buffer.from(secret, "hex");
  const directory = resolve(dataDirectory, "cloud");
  await mkdir(directory, { recursive: true, mode: 0o700 });
  if ((await lstat(directory)).isSymbolicLink()) throw new Error("云端数据目录不能是符号链接");
  await chmod(directory, 0o700);
  const path = resolve(directory, "state.sqlite");
  const leasePath = resolve(directory, "runtime.sqlite");
  const leaseInfo = await lstat(leasePath).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
  if (leaseInfo && (!leaseInfo.isFile() || leaseInfo.isSymbolicLink())) throw new Error("云端运行锁必须是普通文件");
  const lease = new Database(leasePath, { create: true });
  try { await chmod(leasePath, 0o600); lease.exec("PRAGMA busy_timeout=0; BEGIN EXCLUSIVE;"); }
  catch { lease.close(); throw new Error("同一云端数据目录只允许一个服务进程"); }
  const info = await lstat(path).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
  if (info && (!info.isFile() || info.isSymbolicLink())) { lease.close(); throw new Error("云端数据库必须是普通文件"); }
  let db: Database;
  try { db = new Database(path, { create: true, strict: true }); }
  catch (error) { lease.close(); throw error; }
  try {
    await chmod(path, 0o600);
    db.exec("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA busy_timeout = 5000;");
    const version = db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version;
    if (version === 0) db.transaction(() => db.exec(initialSchema))();
    else if (![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13].includes(version)) throw new Error("云端数据库版本不兼容，未修改数据");
  } catch (error) { db.close(); lease.close(); throw error; }

  function seal(value: unknown, context: string) {
    const nonce = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", key, nonce);
    cipher.setAAD(Buffer.from(context));
    const bytes = Buffer.concat([cipher.update(JSON.stringify(value), "utf8"), cipher.final()]);
    return [nonce, cipher.getAuthTag(), bytes].map(item => item.toString("base64")).join(".");
  }

  function unseal<T>(value: string, context: string): T {
    try {
      const [nonce, tag, bytes] = value.split(".").map(item => Buffer.from(item, "base64"));
      const decipher = createDecipheriv("aes-256-gcm", key, nonce!);
      decipher.setAAD(Buffer.from(context));
      decipher.setAuthTag(tag!);
      return JSON.parse(Buffer.concat([decipher.update(bytes!), decipher.final()]).toString("utf8"));
    } catch { throw Object.assign(new Error("私有记录解密失败，请检查服务端密钥"), { status: 503 }); }
  }

  // 启动即验证密钥，避免运行后才发现无法读取密封记录。
  try {
    const marker = db.query<{ sealed: string }, []>("SELECT sealed FROM storageKey WHERE id=1").get();
    if (marker) unseal(marker.sealed, "storageKey");
    else db.query("INSERT INTO storageKey(id, sealed) VALUES(1, ?)").run(seal({ version: 1 }, "storageKey"));
  } catch (error) { db.close(); lease.close(); throw error; }
  try {
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 1) db.transaction(() => db.exec(conversationSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 2) db.transaction(() => db.exec(deviceSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 3) db.transaction(() => db.exec(originSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 4) db.transaction(() => db.exec(aiRequestSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 5) db.transaction(() => db.exec(legacyCredentialSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 6) db.transaction(() => db.exec(taskCursorSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 7) db.transaction(() => db.exec(taskScheduleSchema))();
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 8) {
      db.exec("PRAGMA foreign_keys = OFF;");
      try {
        db.transaction(() => {
          db.exec(`
            DROP TABLE IF EXISTS deviceSessions;
            DROP TABLE IF EXISTS deviceAuthorizations;
            DELETE FROM sessions;
            DELETE FROM loginFlows;
            CREATE TABLE usersShadow (id TEXT PRIMARY KEY);
            INSERT INTO usersShadow(id) SELECT id FROM users;
            DROP TABLE users;
            ALTER TABLE usersShadow RENAME TO users;
            PRAGMA user_version = 9;
          `);
        })();
        if (db.query("PRAGMA foreign_key_check").all().length > 0) {
          throw new Error("影子用户表迁移外键校验失败");
        }
      } finally {
        db.exec("PRAGMA foreign_keys = ON;");
      }
    }
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 9) db.transaction(() => db.exec(workspaceSchema))();
  } catch (error) { db.close(); lease.close(); throw error; }
  db.query("DELETE FROM sessions WHERE expiresAt <= ?").run(Date.now());
  db.query("DELETE FROM loginFlows WHERE expiresAt <= ?").run(Date.now());

  function upsertShadowUser(id: string) {
    db.query("INSERT INTO users(id) VALUES(?) ON CONFLICT(id) DO NOTHING").run(id);
  }

  const identityStore: IdentityStore = {
    async getSession(id) {
      const row = db.query<{ sealed: string }, [string]>("SELECT sealed FROM sessions WHERE id=?").get(id);
      return row ? unseal<IdentitySession>(row.sealed, `sessions:${id}`) : undefined;
    },
    async saveSession(session, create = false) {
      return db.transaction(() => {
        if (create) {
          upsertShadowUser(session.userId);
          db.query("INSERT INTO sessions(id,userId,sealed,expiresAt) VALUES(?,?,?,?)").run(session.id, session.userId, seal(session, `sessions:${session.id}`), session.expiresAt);
          return true;
        }
        return db.query("UPDATE sessions SET sealed=?,expiresAt=? WHERE id=? AND userId=?")
          .run(seal(session, `sessions:${session.id}`), session.expiresAt, session.id, session.userId).changes === 1;
      })();
    },
    async deleteSession(id) { db.query("DELETE FROM sessions WHERE id=?").run(id); },
    async getChallenge(id) {
      const row = db.query<{ sealed: string }, [string]>("SELECT sealed FROM loginFlows WHERE id=?").get(id);
      return row ? unseal<StoredIdentityChallenge>(row.sealed, `loginFlows:${id}`) : undefined;
    },
    async saveChallenge(flow) {
      db.query("INSERT INTO loginFlows(id,sealed,expiresAt) VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET sealed=excluded.sealed, expiresAt=excluded.expiresAt")
        .run(flow.id, seal(flow, `loginFlows:${flow.id}`), flow.challenge.expiresAt);
    },
    async deleteChallenge(id) { db.query("DELETE FROM loginFlows WHERE id=?").run(id); },
  };

  return { db, directory, seal, unseal, upsertShadowUser, identityStore, close: () => { db.close(); lease.close(); } };
}

export type CloudDatabase = Awaited<ReturnType<typeof createCloudDatabase>>;

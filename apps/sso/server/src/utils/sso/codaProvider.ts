import { AsyncLocalStorage } from "node:async_hooks";
import { createHash, randomInt, randomUUID, timingSafeEqual } from "node:crypto";
import type {
  IdentityChallenge,
  IdentityCredentials,
  IdentityLoginInput,
  IdentityLoginResult,
  IdentityPasskeyRequestOptions,
  IdentityProfile,
  IdentityProvider,
  IdentityRegistrationInput,
} from "@coda/identity/types";
import { quotaPerPoint } from "@coda/billing";
import { lockUserGraph } from "@/utils/sso/database";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoMailer } from "@/utils/sso/mail";
import type { SsoTurnstile } from "@/utils/sso/turnstile";
import { createWindowCounter } from "@coda/server-kit/rateLimit";
import { normalizeClientIp } from "@coda/server-kit/net";
import { buildOtpAuthUri, generateRecoveryCodes, generateTotpSecret, legacyRecoveryCodeHash, normalizeRecoveryCode, verifyTotpCode } from "@/utils/sso/totp";
import {
  buildPasskeyCreationOptions,
  buildPasskeyRequestOptions,
  rpIdFromOrigin,
  verifyPasskeyAssertion,
  verifyPasskeyRegistration,
  type PasskeyCreationOptions,
  type PasskeyRegistrationInput,
  type StoredPasskeyCredential,
} from "@/utils/sso/passkey";
import type { StepUpInput } from "@/utils/sso/twoFactorInput";

type TwoFactorKind = "totp" | "passkey";

const dummyPasswordHash = await Bun.password.hash("coda-dummy-password-for-timing", { algorithm: "argon2id" });
const requestClientIp = new AsyncLocalStorage<string>();

export function runWithClientIp<T>(ip: string, fn: () => T): T {
  return requestClientIp.run(ip, fn);
}

export type CodaLinkRegistrationInput = {
  username: string;
  email: string;
  verificationCode: string;
  password: string;
  turnstileToken?: string;
};

export type CodaLinkRegistrationPrepared = {
  email: string;
  username: string;
  passwordHash: string;
  codeId: string;
  code: string;
  finishInTx(tx: SsoDatabase["sql"]): Promise<{ id: string; email: string; username: string; displayName: string }>;
};

export type CodaLinkLoginInput = {
  email: string;
  password: string;
  twoFactorCode?: string;
  turnstileToken?: string;
};

export type CodaLinkAccount = {
  id: string;
  email: string;
  username: string;
  displayName: string;
  authVersion: string;
};

function currentClientIp(): string {
  return requestClientIp.getStore() ?? "unknown";
}

function normalizeEmail(value: string): string {
  return value.trim().toLowerCase();
}

// ACT: 旧格式验证码最长 10 分钟有效，m015 上线 1 天后可删除。
function legacyEmailCodeHash(email: string, purpose: string, code: string): string {
  return createHash("sha256").update(`${purpose}:${email}:${code}`).digest("hex");
}

function assertPassword(password: string) {
  if (password.length < 8 || password.length > 128) {
    throw Object.assign(new Error("密码长度须为 8–128 位"), { status: 400 });
  }
}

function sameHash(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

export function createCodaIdentityProvider({
  database,
  issuer,
  mailer,
  turnstile,
  bootstrapAdminEmail,
}: {
  database: SsoDatabase;
  issuer: string;
  mailer: SsoMailer;
  turnstile: SsoTurnstile;
  bootstrapAdminEmail?: string;
}): IdentityProvider & {
  sendResetCode(input: { email: string; turnstileToken?: string }): Promise<void>;
  resetPassword(input: { email: string; code: string; password: string }): Promise<void>;
  changePassword(userId: string, currentSessionId: string, input: { currentPassword: string; newPassword: string }): Promise<void>;
  setupTotp(userId: string): Promise<{ secret: string; otpauthUri: string; setupToken: string }>;
  enableTotp(userId: string, currentSessionId: string, input: { setupToken: string; code: string; stepUp?: StepUpInput }): Promise<{ recoveryCodes: string[] }>;
  setupPasskey(userId: string): Promise<{ setupToken: string; publicKey: PasskeyCreationOptions }>;
  enablePasskey(userId: string, currentSessionId: string, input: { setupToken: string; credential: PasskeyRegistrationInput; stepUp?: StepUpInput }): Promise<{ recoveryCodes: string[] }>;
  challengePasskeyStepUp(userId: string): Promise<{ challengeToken: string; publicKey: IdentityPasskeyRequestOptions }>;
  removeTwoFactor(userId: string, currentSessionId: string, target: TwoFactorKind, stepUp: StepUpInput): Promise<void>;
  prepareRegistrationForLink(input: CodaLinkRegistrationInput): Promise<CodaLinkRegistrationPrepared>;
  verifyCodaAccountForLink(input: CodaLinkLoginInput): Promise<CodaLinkAccount>;
} {
  const ssoOrigin = new URL(issuer).origin;
  const rpId = rpIdFromOrigin(ssoOrigin);
  const lockedBootstrapEmail = bootstrapAdminEmail?.trim() ? normalizeEmail(bootstrapAdminEmail) : undefined;
  const loginFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 20_000 });
  const totpLoginFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 20_000 });
  const totpDisableFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 10_000 });
  const totpUserQueues = new Map<string, Promise<unknown>>();

  // ACT: 单实例进程内按 userId 串行化「检查失败次数 → 核验验证码/恢复码 → 记录失败计数」，消除跨挑战并发绕过 5 次阈值的竞态窗口。
  async function withUserTotpLock<T>(userId: string, fn: () => Promise<T>): Promise<T> {
    const key = userId.toLowerCase();
    const prev = totpUserQueues.get(key) ?? Promise.resolve();
    let release!: () => void;
    const gate = new Promise<void>(resolve => {
      release = resolve;
    });
    const current = prev.catch(() => {}).then(() => gate);
    totpUserQueues.set(key, current);
    await prev.catch(() => {});
    try {
      return await fn();
    } finally {
      release();
      if (totpUserQueues.get(key) === current) {
        totpUserQueues.delete(key);
      }
    }
  }

  function emailCodeHash(email: string, purpose: string, code: string): string {
    return `h1:${database.keyedHash("emailCode", `${purpose}:${email}:${code}`)}`;
  }

  function matchesEmailCode(stored: string, email: string, purpose: string, code: string): boolean {
    return stored.startsWith("h1:") ? sameHash(stored, emailCodeHash(email, purpose, code)) : sameHash(stored, legacyEmailCodeHash(email, purpose, code));
  }

  function recoveryCodeHash(code: string): string {
    return `h1:${database.keyedHash("recoveryCode", normalizeRecoveryCode(code))}`;
  }

  function matchesRecoveryHash(stored: string, code: string): boolean {
    return stored.startsWith("h1:") ? sameHash(stored, recoveryCodeHash(code)) : sameHash(stored, legacyRecoveryCodeHash(code));
  }

  async function registrationEnabled(): Promise<boolean> {
    const [regRows, turnstileReady] = await Promise.all([
      database.sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'registration'` as Promise<{ value: { enabled?: boolean } }[]>,
      turnstile.isConfiguredAndActive(),
    ]);
    return regRows[0]?.value?.enabled !== false && turnstileReady;
  }

  async function issueEmailCode(email: string, purpose: "register" | "resetPassword"): Promise<string> {
    const code = String(randomInt(0, 1_000_000)).padStart(6, "0");
    const id = randomUUID();
    const lockId = createHash("sha256").update(`emailCode:${purpose}:${email}`).digest().readInt32BE(0);
    await database.sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(70645895, ${lockId})`;
      await tx`
        UPDATE "emailCodes" SET "consumed" = true
        WHERE "email" = ${email} AND "purpose" = ${purpose} AND "consumed" = false
      `;
      await tx`
        INSERT INTO "emailCodes" ("id", "email", "purpose", "codeHash", "expiresAt")
        VALUES (${id}::uuid, ${email}, ${purpose}, ${emailCodeHash(email, purpose, code)}, ${new Date(Date.now() + 10 * 60 * 1000)})
      `;
    });
    return code;
  }

  async function verifyEmailCodeAttempt(email: string, purpose: "register" | "resetPassword", code: string): Promise<string> {
    if (!/^\d{6}$/.test(code)) throw Object.assign(new Error("验证码无效或已过期"), { status: 400 });
    const lockId = createHash("sha256").update(`emailCode:${purpose}:${email}`).digest().readInt32BE(0);
    const verifiedId = await database.sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(70645895, ${lockId})`;
      const rows = await tx`
        SELECT "id", "codeHash", "attempts", "expiresAt"
        FROM "emailCodes"
        WHERE "email" = ${email} AND "purpose" = ${purpose} AND "consumed" = false
        ORDER BY "createdAt" DESC
        LIMIT 1
        FOR UPDATE
      ` as { id: string; codeHash: string; attempts: number; expiresAt: Date }[];
      const row = rows[0];
      if (!row || row.expiresAt.getTime() <= Date.now() || Number(row.attempts) >= 5) {
        if (row) await tx`UPDATE "emailCodes" SET "consumed" = true WHERE "id" = ${row.id}::uuid`;
        return null;
      }
      if (!matchesEmailCode(row.codeHash, email, purpose, code)) {
        const nextAttempts = Number(row.attempts) + 1;
        await tx`
          UPDATE "emailCodes"
          SET "attempts" = ${nextAttempts}, "consumed" = ${nextAttempts >= 5}
          WHERE "id" = ${row.id}::uuid
        `;
        return null;
      }
      return row.id;
    });
    if (!verifiedId) throw Object.assign(new Error("验证码无效或已过期"), { status: 400 });
    return verifiedId;
  }

  async function markEmailCodeConsumed(tx: typeof database.sql, codeId: string, email: string, purpose: "register" | "resetPassword", code: string) {
    const rows = await tx`
      SELECT "id", "codeHash", "attempts", "consumed", "expiresAt"
      FROM "emailCodes"
      WHERE "id" = ${codeId}::uuid AND "email" = ${email} AND "purpose" = ${purpose}
      FOR UPDATE
    ` as { id: string; codeHash: string; attempts: number; consumed: boolean; expiresAt: Date }[];
    const row = rows[0];
    if (!row || row.consumed || row.expiresAt.getTime() <= Date.now() || Number(row.attempts) >= 5 || !matchesEmailCode(row.codeHash, email, purpose, code)) {
      throw Object.assign(new Error("验证码无效或已过期"), { status: 400 });
    }
    await tx`UPDATE "emailCodes" SET "consumed" = true WHERE "id" = ${row.id}::uuid`;
  }

  function profileOf(row: { id: string; username: string; displayName: string }): IdentityProfile {
    return { issuer, subject: row.id, username: row.username, displayName: row.displayName };
  }

  function credentialsOf(userId: string, authVersion: string | number): IdentityCredentials {
    return {
      accessToken: `coda:${userId}:${authVersion}`,
      expiresAt: Date.now() + 7 * 24 * 60 * 60 * 1000 + 60 * 1000,
      refreshExpiresAt: Date.now() + 7 * 24 * 60 * 60 * 1000 + 60 * 1000,
    };
  }

  async function grantBootstrapAdminInTx(tx: SsoDatabase["sql"], userId: string, email: string) {
    if (!lockedBootstrapEmail) return;
    await tx`SELECT pg_advisory_xact_lock(70645894)`;
    const admins = await tx`SELECT 1 FROM "users" WHERE "role" IN ('admin', 'root') LIMIT 1` as unknown[];
    if (admins.length) return;
    await tx`
      UPDATE "users" SET "role" = 'root', "updatedAt" = now()
      WHERE "id" = ${userId}::uuid
        AND "tenant" = 'coda'
        AND "status" = 'active'
        AND "emailVerified" = true
        AND "totpEnabled" = true
        AND "email" = ${email}
    `;
  }

  async function maybeGrantBootstrapAdmin(userId: string) {
    const email = lockedBootstrapEmail;
    if (!email) return;
    await database.sql.begin(async tx => {
      await grantBootstrapAdminInTx(tx, userId, email);
    });
  }

  type TwoFactorChange = {
    stagedAuthVersion?: string;
    stepUp?: StepUpInput;
    totp?: { sealed: string; step: string } | null;
    passkey?: { sealed: string; signCount: string } | null;
  };

  // 新增、替换或删除一种验证方式：已启用双重验证时先以密码加任一已启用方式（或恢复码）核验，
  // 再在同一事务内写入目标方式、轮换 authVersion 并撤销其他会话；首次启用时生成恢复码，全部删除时清空恢复码。
  async function changeTwoFactor(userId: string, currentSessionId: string, change: TwoFactorChange): Promise<{ recoveryCodes: string[] }> {
    const failKey = `twoFactorChange:${userId.toLowerCase()}`;
    const fresh = generateRecoveryCodes(10, recoveryCodeHash);
    const result = await withUserTotpLock(userId, async () => {
      if (totpDisableFailures.count(failKey) >= 5) {
        throw Object.assign(new Error("验证错误次数过多，请稍后再试"), {
          status: 429,
          retryAfterSeconds: totpDisableFailures.retryAfter(failKey),
        });
      }
      const outcome = await database.sql.begin(async tx => {
        const rows = await tx`
          SELECT "id", "username", "displayName", "passwordHash", "role", "status",
                 "sealedTotpSecret", "lastTotpStep", "sealedPasskey", "passkeySignCount",
                 "recoveryCodeHashes", "authVersion"
          FROM "users" WHERE "id" = ${userId}::uuid AND "tenant" = 'coda' FOR UPDATE
        ` as {
          id: string; username: string; displayName: string; passwordHash: string | null; role: string; status: string;
          sealedTotpSecret: string | null; lastTotpStep: string | null;
          sealedPasskey: string | null; passkeySignCount: string | null;
          recoveryCodeHashes: string[]; authVersion: string;
        }[];
        const row = rows[0];
        if (!row || row.status !== "active" || !row.passwordHash) {
          return { ok: false as const, status: 403, message: "账号状态无效", countFailure: false };
        }
        if (change.stagedAuthVersion !== undefined && change.stagedAuthVersion !== String(row.authVersion)) {
          return { ok: false as const, status: 409, message: "账号认证状态已变化，请重新发起设置", countFailure: false };
        }
        const wasEnabled = Boolean(row.sealedTotpSecret || row.sealedPasskey);
        let lastTotpStep = row.lastTotpStep;
        let passkeySignCount = row.passkeySignCount;
        let recoveryHashes = row.recoveryCodeHashes ?? [];
        if (wasEnabled) {
          const stepUp = change.stepUp;
          if (!stepUp) return { ok: false as const, status: 401, message: "请先验证当前密码与已启用的验证方式", countFailure: false };
          if (!(await Bun.password.verify(stepUp.password, row.passwordHash))) {
            return { ok: false as const, status: 401, message: "当前密码错误", countFailure: true };
          }
          if (stepUp.method === "totp") {
            if (!row.sealedTotpSecret) return { ok: false as const, status: 400, message: "当前未启用身份验证器", countFailure: false };
            const totpRes = verifyTotpCode({
              secretBase32: database.unseal<string>(row.sealedTotpSecret, `totp:${row.id}`),
              code: stepUp.code.trim(),
              lastStep: row.lastTotpStep === null ? null : BigInt(row.lastTotpStep),
            });
            if (!totpRes.matched) return { ok: false as const, status: 401, message: "当前身份验证器验证码错误", countFailure: true };
            lastTotpStep = totpRes.step.toString();
          } else if (stepUp.method === "passkey") {
            if (!row.sealedPasskey) return { ok: false as const, status: 400, message: "当前未启用通行密钥", countFailure: false };
            let staged: { userId: string; authVersion: string; challenge: string; issuedAtMs: number };
            try {
              staged = database.unseal(stepUp.challengeToken ?? "", `passkeyStepUp:${row.id}`);
            } catch {
              return { ok: false as const, status: 400, message: "通行密钥挑战已失效，请重试", countFailure: false };
            }
            if (staged.userId !== row.id || staged.authVersion !== String(row.authVersion) || Date.now() - staged.issuedAtMs > 5 * 60 * 1000) {
              return { ok: false as const, status: 400, message: "通行密钥挑战已过期，请重试", countFailure: false };
            }
            const passkeyRes = verifyPasskeyAssertion({
              expectedChallenge: staged.challenge,
              expectedOrigin: ssoOrigin,
              rpId,
              stored: database.unseal<StoredPasskeyCredential>(row.sealedPasskey, `passkey:${row.id}`),
              storedSignCount: row.passkeySignCount,
              rawAssertionJson: stepUp.code,
            });
            if (!passkeyRes.matched) return { ok: false as const, status: 401, message: passkeyRes.message, countFailure: true };
            passkeySignCount = passkeyRes.signCount.toString();
          } else {
            const remaining = recoveryHashes.filter(item => !matchesRecoveryHash(item, stepUp.code));
            if (remaining.length === recoveryHashes.length) return { ok: false as const, status: 401, message: "恢复码无效", countFailure: true };
            recoveryHashes = remaining;
          }
        }
        if (change.totp === null && !row.sealedTotpSecret) return { ok: false as const, status: 400, message: "当前未启用身份验证器", countFailure: false };
        if (change.passkey === null && !row.sealedPasskey) return { ok: false as const, status: 400, message: "当前未启用通行密钥", countFailure: false };
        const nextTotp = change.totp === undefined ? row.sealedTotpSecret : change.totp?.sealed ?? null;
        const nextPasskey = change.passkey === undefined ? row.sealedPasskey : change.passkey?.sealed ?? null;
        if (change.totp !== undefined) lastTotpStep = change.totp?.step ?? null;
        if (change.passkey !== undefined) passkeySignCount = change.passkey?.signCount ?? null;
        const nowEnabled = Boolean(nextTotp || nextPasskey);
        if (!nowEnabled && (row.role === "admin" || row.role === "root")) {
          return { ok: false as const, status: 403, message: "管理员账号必须保留至少一种双重验证", countFailure: false };
        }
        const issueCodes = !wasEnabled && nowEnabled;
        if (issueCodes) recoveryHashes = fresh.hashes;
        if (!nowEnabled) recoveryHashes = [];
        const updatedRows = await tx`
          UPDATE "users"
          SET "totpEnabled" = ${nowEnabled},
              "sealedTotpSecret" = ${nextTotp},
              "lastTotpStep" = ${nextTotp ? lastTotpStep : null}::bigint,
              "sealedPasskey" = ${nextPasskey},
              "passkeySignCount" = ${nextPasskey ? passkeySignCount : null}::bigint,
              "recoveryCodeHashes" = ${recoveryHashes}::jsonb,
              "authVersion" = "authVersion" + 1,
              "updatedAt" = now()
          WHERE "id" = ${userId}::uuid
          RETURNING "authVersion"
        ` as { authVersion: string }[];
        const nextVersion = updatedRows[0]!.authVersion;
        await tx`DELETE FROM "loginFlows" WHERE "tenant" = 'coda' AND "userId" = ${userId}::uuid`;
        await lockUserGraph(tx, userId);
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "userId" = ${userId}::uuid AND "id" <> ${currentSessionId}`;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "userId" = ${userId}::uuid AND "sessionId" <> ${currentSessionId}`;
        const updatedSessionSealed = database.seal(
          { profile: profileOf(row), credentials: credentialsOf(row.id, nextVersion) },
          `session:${currentSessionId}:${row.id}:coda`,
        );
        await tx`UPDATE "sessions" SET "sealed" = ${updatedSessionSealed} WHERE "id" = ${currentSessionId} AND "userId" = ${userId}::uuid`;
        return { ok: true as const, recoveryCodes: issueCodes ? fresh.codes : [] };
      });
      if (!outcome.ok) {
        if (outcome.countFailure) totpDisableFailures.add(failKey, 5);
        throw Object.assign(new Error(outcome.message), { status: outcome.status });
      }
      totpDisableFailures.remove(failKey);
      return { recoveryCodes: outcome.recoveryCodes };
    });
    await maybeGrantBootstrapAdmin(userId);
    return result;
  }

  return {
    id: "coda",
    issuer,

    async options() {
      return {
        passwordLogin: true,
        registration: await registrationEnabled(),
        emailVerification: true,
        ...(await turnstile.publicOptions()),
      };
    },

    async sendRegistrationCode(input: { email: string; turnstileToken?: string }) {
      if (!(await registrationEnabled())) throw Object.assign(new Error("当前暂未开放注册"), { status: 403 });
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "register");
      const email = normalizeEmail(input.email);
      const existing = await database.sql`
        SELECT 1 FROM "users" WHERE "tenant" = 'coda' AND "email" = ${email} LIMIT 1
      ` as unknown[];
      if (existing.length) {
        await mailer.sendMail({
          to: email,
          subject: "Coda Bot 账号安全提示",
          text: "有人尝试使用此邮箱注册 Coda Bot 账号。如果这是你本人的操作，请直接登录或使用找回密码功能。",
          html: "<p>有人尝试使用此邮箱注册 Coda Bot 账号。如果这是你本人的操作，请直接登录或使用找回密码功能。</p>",
        });
        return;
      }
      const code = await issueEmailCode(email, "register");
      await mailer.sendMail({
        to: email,
        subject: "Coda Bot 账号注册验证码",
        text: `你正在注册 Coda Bot 账号。\n\n验证码：${code}\n\n10 分钟内有效。如非本人操作请忽略本邮件。`,
        html: `<p>你正在注册 Coda Bot 账号。</p><p style="font-size:24px;font-weight:600;letter-spacing:4px">${code}</p><p>10 分钟内有效。如非本人操作请忽略本邮件。</p>`,
      });
    },

    async register(input: IdentityRegistrationInput) {
      if (!(await registrationEnabled())) throw Object.assign(new Error("当前暂未开放注册"), { status: 403 });
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "register");
      if (!input.email || !input.verificationCode) throw Object.assign(new Error("请填写邮箱与验证码"), { status: 400 });
      assertPassword(input.password);
      const email = normalizeEmail(input.email);
      const username = input.username.trim();
      if (!/^[A-Za-z0-9_.\-\u4e00-\u9fa5]{2,32}$/.test(username)) {
        throw Object.assign(new Error("用户名须为 2–32 位中英文、数字或 _ . -"), { status: 400 });
      }
      const codeId = await verifyEmailCodeAttempt(email, "register", input.verificationCode.trim());
      const passwordHash = await Bun.password.hash(input.password, { algorithm: "argon2id" });
      const userId = randomUUID();
      await database.sql.begin(async tx => {
        await markEmailCodeConsumed(tx, codeId, email, "register", input.verificationCode!.trim());
        const exists = await tx`SELECT 1 FROM "users" WHERE "tenant" = 'coda' AND "email" = ${email} LIMIT 1` as unknown[];
        if (exists.length) throw Object.assign(new Error("验证码无效或已过期"), { status: 400 });
        const giftRows = await tx`SELECT "value" FROM "ssoConfig" WHERE "key" = 'points'` as { value: { registerGift?: number } }[];
        const gift = Math.max(0, Math.floor(Number(giftRows[0]?.value?.registerGift ?? 0)));
        await tx`
          INSERT INTO "users" ("id", "tenant", "subject", "email", "emailVerified", "username", "displayName", "passwordHash")
          VALUES (${userId}::uuid, 'coda', ${userId}, ${email}, true, ${username}, ${username}, ${passwordHash})
        `;
        // 注册赠送配置为积分，账本列存 quota。
        const giftQuota = (BigInt(gift) * quotaPerPoint).toString();
        await tx`INSERT INTO "wallets" ("userId", "balance") VALUES (${userId}::uuid, ${giftQuota}::bigint)`;
        if (gift > 0) {
          await tx`
            INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
            VALUES (${randomUUID()}::uuid, ${userId}::uuid, 'gift', ${giftQuota}::bigint, ${giftQuota}::bigint, 'register', ${userId}, '注册赠送')
          `;
        }
      });
    },

    async prepareRegistrationForLink(input: CodaLinkRegistrationInput): Promise<CodaLinkRegistrationPrepared> {
      if (!(await registrationEnabled())) throw Object.assign(new Error("当前暂未开放注册"), { status: 403 });
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "register");
      assertPassword(input.password);
      const username = input.username.trim();
      if (!/^[A-Za-z0-9_.\-\u4e00-\u9fa5]{2,32}$/.test(username)) {
        throw Object.assign(new Error("用户名须为 2–32 位中英文、数字或 _ . -"), { status: 400 });
      }
      const email = normalizeEmail(input.email);
      const code = input.verificationCode.trim();
      const codeId = await verifyEmailCodeAttempt(email, "register", code);
      const passwordHash = await Bun.password.hash(input.password, { algorithm: "argon2id" });
      return {
        email,
        username,
        passwordHash,
        codeId,
        code,
        finishInTx: async (tx: SsoDatabase["sql"]) => {
          await markEmailCodeConsumed(tx, codeId, email, "register", code);
          const exists = await tx`
            SELECT 1 FROM "users" WHERE "tenant" = 'coda' AND "email" = ${email} LIMIT 1
          ` as unknown[];
          if (exists.length) {
            throw Object.assign(new Error("该邮箱已注册 Coda 账号，请改用「关联已有账号」"), { status: 409 });
          }
          const newUserId = randomUUID();
          await tx`
            INSERT INTO "users" ("id", "tenant", "subject", "email", "emailVerified", "username", "displayName", "passwordHash")
            VALUES (${newUserId}::uuid, 'coda', ${newUserId}, ${email}, true, ${username}, ${username}, ${passwordHash})
          `;
          // 站点关联注册不发注册赠送，避免批量站点账号套取赠分。
          await tx`INSERT INTO "wallets" ("userId", "balance") VALUES (${newUserId}::uuid, 0)`;
          await grantBootstrapAdminInTx(tx, newUserId, email);
          return { id: newUserId, email, username, displayName: username };
        },
      };
    },

    async verifyCodaAccountForLink(input: CodaLinkLoginInput): Promise<CodaLinkAccount> {
      const email = normalizeEmail(input.email);
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "login");
      const acctKey = `coda:acct:${email}`;
      const ipKey = `coda:ip:${normalizeClientIp(ip)}`;
      const priorAcctFailures = loginFailures.count(acctKey);
      const priorIpFailures = loginFailures.count(ipKey);
      const maxPrior = Math.max(priorAcctFailures, priorIpFailures);
      if (priorAcctFailures >= 3 || priorIpFailures >= 5) {
        await new Promise(resolve => setTimeout(resolve, Math.min(2000, maxPrior * 200)));
      }
      const rows = await database.sql`
        SELECT "id", "email", "username", "displayName", "passwordHash", "status", "emailVerified",
               "totpEnabled", "sealedTotpSecret", "sealedPasskey", "lastTotpStep", "recoveryCodeHashes", "authVersion"
        FROM "users"
        WHERE "tenant" = 'coda' AND "email" = ${email}
        LIMIT 1
      ` as {
        id: string;
        email: string | null;
        username: string;
        displayName: string;
        passwordHash: string | null;
        status: string;
        emailVerified: boolean;
        totpEnabled: boolean;
        sealedTotpSecret: string | null;
        sealedPasskey: string | null;
        lastTotpStep: string | null;
        recoveryCodeHashes: string[] | null;
        authVersion: string;
      }[];
      const row = rows[0];
      const valid = await Bun.password.verify(input.password, row?.passwordHash ?? dummyPasswordHash);
      if (!row || !valid || !row.passwordHash) {
        const acctCount = loginFailures.add(acctKey, 3).count;
        const ipCount = loginFailures.add(ipKey, 5).count;
        if ((acctCount >= 3 || ipCount >= 5) && priorAcctFailures < 3 && priorIpFailures < 5) {
          await new Promise(resolve => setTimeout(resolve, 400));
        }
        throw Object.assign(new Error("邮箱或密码错误"), { status: 401 });
      }
      if (row.status !== "active") throw Object.assign(new Error("账号已被停用"), { status: 403 });
      if (!row.emailVerified) throw Object.assign(new Error("该账号邮箱尚未验证"), { status: 403 });
      const expectedAuthVersion = String(row.authVersion);
      loginFailures.remove(acctKey);
      if (row.totpEnabled) {
        const twoFactorCode = input.twoFactorCode?.trim() ?? "";
        if (!twoFactorCode) {
          const message = row.sealedTotpSecret
            ? "该账号已启用双重验证，请填写 6 位身份验证器动态码或恢复码"
            : "该账号仅启用通行密钥双重验证，请填写一次性恢复码（或在 Coda 安全设置中绑定身份验证器）";
          throw Object.assign(new Error(message), { status: 400, code: "two_factor_required" });
        }
        const failKey = `totpLogin:${row.id.toLowerCase()}`;
        await withUserTotpLock(row.id, async () => {
          if (totpLoginFailures.count(failKey) >= 5) {
            throw Object.assign(new Error("双重验证失败次数过多，请 15 分钟后重新登录"), {
              status: 429,
              code: "totp_locked",
              retryAfterSeconds: totpLoginFailures.retryAfter(failKey),
            });
          }
          const outcome = await database.sql.begin(async tx => {
            const currentRows = await tx`
              SELECT "id", "status", "emailVerified", "totpEnabled", "sealedTotpSecret", "lastTotpStep", "recoveryCodeHashes", "authVersion"
              FROM "users"
              WHERE "id" = ${row.id}::uuid AND "tenant" = 'coda'
              FOR UPDATE
            ` as {
              id: string;
              status: string;
              emailVerified: boolean;
              totpEnabled: boolean;
              sealedTotpSecret: string | null;
              lastTotpStep: string | null;
              recoveryCodeHashes: string[] | null;
              authVersion: string;
            }[];
            const current = currentRows[0];
            if (!current || current.status !== "active" || !current.emailVerified) {
              return { ok: false as const, status: 403, message: "账号已被停用", countFailure: false };
            }
            if (!current.totpEnabled || String(current.authVersion) !== expectedAuthVersion) {
              return { ok: false as const, status: 409, message: "Coda 账号认证状态已变化，请重新验证", countFailure: false };
            }
            if (current.sealedTotpSecret && /^\d{6}$/.test(twoFactorCode)) {
              const totpRes = verifyTotpCode({
                secretBase32: database.unseal<string>(current.sealedTotpSecret, `totp:${current.id}`),
                code: twoFactorCode,
                lastStep: current.lastTotpStep === null ? null : BigInt(current.lastTotpStep),
              });
              if (!totpRes.matched) return { ok: false as const, status: 401, message: "双重验证码或恢复码错误", countFailure: true };
              await tx`UPDATE "users" SET "lastTotpStep" = ${totpRes.step.toString()}, "updatedAt" = now() WHERE "id" = ${current.id}::uuid`;
              return { ok: true as const };
            }
            const hashes = current.recoveryCodeHashes ?? [];
            const remaining = hashes.filter(item => !matchesRecoveryHash(item, twoFactorCode));
            if (remaining.length === hashes.length) {
              return { ok: false as const, status: 401, message: "双重验证码或恢复码错误", countFailure: true };
            }
            await tx`UPDATE "users" SET "recoveryCodeHashes" = ${remaining}::jsonb, "updatedAt" = now() WHERE "id" = ${current.id}::uuid`;
            return { ok: true as const };
          });
          if (!outcome.ok) {
            if (outcome.countFailure) {
              const failures = totpLoginFailures.add(failKey, 5).count;
              await new Promise(resolve => setTimeout(resolve, Math.min(2000, failures * 400)));
            }
            throw Object.assign(new Error(outcome.message), { status: outcome.status });
          }
          totpLoginFailures.remove(failKey);
        });
      }
      await maybeGrantBootstrapAdmin(row.id);
      return { id: row.id, email, username: row.username, displayName: row.displayName, authVersion: expectedAuthVersion };
    },

    async login(input: IdentityLoginInput): Promise<IdentityLoginResult> {
      const email = normalizeEmail(input.username);
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "login");
      const acctKey = `coda:acct:${email}`;
      const ipKey = `coda:ip:${normalizeClientIp(ip)}`;
      const priorAcctFailures = loginFailures.count(acctKey);
      const priorIpFailures = loginFailures.count(ipKey);
      const maxPrior = Math.max(priorAcctFailures, priorIpFailures);
      if (priorAcctFailures >= 3 || priorIpFailures >= 5) {
        await new Promise(resolve => setTimeout(resolve, Math.min(2000, maxPrior * 200)));
      }
      const rows = await database.sql`
        SELECT "id", "username", "displayName", "passwordHash", "status", "totpEnabled", "sealedTotpSecret", "sealedPasskey", "emailVerified", "authVersion"
        FROM "users"
        WHERE "tenant" = 'coda' AND "email" = ${email}
        LIMIT 1
      ` as {
        id: string; username: string; displayName: string; passwordHash: string | null;
        status: string; totpEnabled: boolean; sealedTotpSecret: string | null;
        sealedPasskey: string | null; emailVerified: boolean; authVersion: string;
      }[];
      const row = rows[0];
      const valid = await Bun.password.verify(input.password, row?.passwordHash ?? dummyPasswordHash);
      if (!row || !valid || !row.passwordHash) {
        const acctCount = loginFailures.add(acctKey, 3).count;
        const ipCount = loginFailures.add(ipKey, 5).count;
        if ((acctCount >= 3 || ipCount >= 5) && priorAcctFailures < 3 && priorIpFailures < 5) {
          await new Promise(resolve => setTimeout(resolve, 400));
        }
        throw Object.assign(new Error("邮箱或密码错误"), { status: 401 });
      }
      if (row.status !== "active") throw Object.assign(new Error("账号已被停用"), { status: 403 });
      loginFailures.remove(acctKey);
      if (row.totpEnabled) {
        // 两种方式都启用时登录页任选其一；通行密钥在前，便于支持的浏览器直接调起。
        const methods: IdentityChallenge["methods"] = [];
        if (row.sealedPasskey) methods.push({ id: "passkey", label: "通行密钥" });
        if (row.sealedTotpSecret) methods.push({ id: "totp", label: "身份验证器" });
        methods.push({ id: "recovery", label: "恢复码" });
        const challenge: IdentityChallenge = {
          token: `${row.id}:${row.authVersion}`,
          expiresAt: Date.now() + 5 * 60 * 1000,
          methods,
          ...(row.sealedPasskey
            ? { passkey: buildPasskeyRequestOptions({ ssoOrigin, credential: database.unseal<StoredPasskeyCredential>(row.sealedPasskey, `passkey:${row.id}`) }) }
            : {}),
        };
        return { kind: "challenge", challenge };
      }
      return { kind: "authenticated", credentials: credentialsOf(row.id, row.authVersion), profile: profileOf(row) };
    },

    async verify(challenge: IdentityChallenge, input: { method: string; code: string }): Promise<IdentityLoginResult> {
      const match = /^([0-9a-f-]{36}):(\d+)$/.exec(challenge.token);
      if (!match) throw Object.assign(new Error("登录验证已失效，请重新登录"), { status: 401 });
      const userId = match[1]!;
      const expectedVersion = match[2]!;
      const failKey = `totpLogin:${userId.toLowerCase()}`;
      const outcome = await withUserTotpLock(userId, async () => {
        if (totpLoginFailures.count(failKey) >= 5) {
          throw Object.assign(new Error("双重验证失败次数过多，请 15 分钟后重新登录"), {
            status: 429,
            code: "totp_locked",
            retryAfterSeconds: totpLoginFailures.retryAfter(failKey),
          });
        }
        const txResult = await database.sql.begin(async tx => {
          const rows = await tx`
            SELECT "id", "username", "displayName", "status", "totpEnabled",
                   "sealedTotpSecret", "lastTotpStep", "sealedPasskey", "passkeySignCount",
                   "recoveryCodeHashes", "authVersion"
            FROM "users"
            WHERE "id" = ${userId}::uuid AND "tenant" = 'coda'
            FOR UPDATE
          ` as {
            id: string; username: string; displayName: string; status: string; totpEnabled: boolean;
            sealedTotpSecret: string | null; lastTotpStep: string | null;
            sealedPasskey: string | null; passkeySignCount: string | null;
            recoveryCodeHashes: string[]; authVersion: string;
          }[];
          const row = rows[0];
          if (!row || row.status !== "active" || !row.totpEnabled || String(row.authVersion) !== expectedVersion) {
            throw Object.assign(new Error("登录验证已失效，请重新登录"), { status: 401 });
          }
          if (input.method === "totp") {
            if (!row.sealedTotpSecret) {
              throw Object.assign(new Error("不支持此验证方式"), { status: 400 });
            }
            const secret = database.unseal<string>(row.sealedTotpSecret, `totp:${row.id}`);
            const totpRes = verifyTotpCode({
              secretBase32: secret,
              code: input.code.trim(),
              lastStep: row.lastTotpStep === null ? null : BigInt(row.lastTotpStep),
            });
            if (!totpRes.matched) return { ok: false as const, message: "验证码错误" };
            await tx`UPDATE "users" SET "lastTotpStep" = ${totpRes.step.toString()}, "updatedAt" = now() WHERE "id" = ${row.id}::uuid`;
          } else if (input.method === "passkey") {
            if (!row.sealedPasskey || !challenge.passkey?.challenge) {
              throw Object.assign(new Error("不支持此验证方式"), { status: 400 });
            }
            const stored = database.unseal<StoredPasskeyCredential>(row.sealedPasskey, `passkey:${row.id}`);
            const passkeyRes = verifyPasskeyAssertion({
              expectedChallenge: challenge.passkey.challenge,
              expectedOrigin: ssoOrigin,
              rpId,
              stored,
              storedSignCount: row.passkeySignCount,
              rawAssertionJson: input.code,
            });
            if (!passkeyRes.matched) return { ok: false as const, message: passkeyRes.message };
            await tx`UPDATE "users" SET "passkeySignCount" = ${passkeyRes.signCount.toString()}::bigint, "updatedAt" = now() WHERE "id" = ${row.id}::uuid`;
          } else if (input.method === "recovery") {
            const remaining = (row.recoveryCodeHashes ?? []).filter(item => !matchesRecoveryHash(item, input.code));
            if (remaining.length === (row.recoveryCodeHashes ?? []).length) return { ok: false as const, message: "恢复码无效" };
            await tx`UPDATE "users" SET "recoveryCodeHashes" = ${remaining}::jsonb, "updatedAt" = now() WHERE "id" = ${row.id}::uuid`;
          } else {
            throw Object.assign(new Error("不支持此验证方式"), { status: 400 });
          }
          return { ok: true as const, result: { kind: "authenticated" as const, credentials: credentialsOf(row.id, row.authVersion), profile: profileOf(row) } };
        });
        if (!txResult.ok) {
          const failures = totpLoginFailures.add(failKey, 5).count;
          await new Promise(resolve => setTimeout(resolve, Math.min(2000, failures * 400)));
          throw Object.assign(new Error(txResult.message), { status: 401 });
        }
        totpLoginFailures.remove(failKey);
        return txResult;
      });
      await maybeGrantBootstrapAdmin(userId);
      return outcome.result;
    },

    async profile(credentials: IdentityCredentials): Promise<IdentityProfile> {
      const match = /^coda:([0-9a-f-]{36}):(\d+)$/.exec(credentials.accessToken);
      if (!match) throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      const rows = await database.sql`
        SELECT "id", "username", "displayName", "status", "authVersion"
        FROM "users" WHERE "id" = ${match[1]!}::uuid AND "tenant" = 'coda'
      ` as { id: string; username: string; displayName: string; status: string; authVersion: string }[];
      const row = rows[0];
      if (!row || row.status !== "active" || String(row.authVersion) !== match[2]!) {
        throw Object.assign(new Error("账号登录状态已变更，请重新登录"), { status: 401 });
      }
      return profileOf(row);
    },

    async refresh(credentials: IdentityCredentials): Promise<IdentityCredentials> {
      const match = /^coda:([0-9a-f-]{36}):(\d+)$/.exec(credentials.accessToken);
      if (!match) throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      return { ...credentials, expiresAt: Math.min(Date.now() + 7 * 24 * 60 * 60 * 1000, credentials.refreshExpiresAt ?? credentials.expiresAt) };
    },

    async logout() {},

    async sendResetCode(input: { email: string; turnstileToken?: string }) {
      const ip = currentClientIp();
      await turnstile.verify(input.turnstileToken, ip, "resetPassword");
      const email = normalizeEmail(input.email);
      const rows = await database.sql`
        SELECT 1 FROM "users" WHERE "tenant" = 'coda' AND "email" = ${email} AND "status" = 'active' LIMIT 1
      ` as unknown[];
      if (!rows.length) {
        await mailer.sendMail({
          to: email,
          subject: "Coda Bot 账号密码重置提示",
          text: "有人请求重置此邮箱的 Coda Bot 账号密码，但该邮箱尚未注册有效账号。如非本人操作请忽略。",
          html: "<p>有人请求重置此邮箱的 Coda Bot 账号密码，但该邮箱尚未注册有效账号。如非本人操作请忽略。</p>",
        });
        return;
      }
      const code = await issueEmailCode(email, "resetPassword");
      await mailer.sendMail({
        to: email,
        subject: "Coda Bot 账号重置密码验证码",
        text: `你正在重置 Coda Bot 账号密码。\n\n验证码：${code}\n\n10 分钟内有效。如非本人操作请忽略本邮件。`,
        html: `<p>你正在重置 Coda Bot 账号密码。</p><p style="font-size:24px;font-weight:600;letter-spacing:4px">${code}</p><p>10 分钟内有效。如非本人操作请忽略本邮件。</p>`,
      });
    },

    async resetPassword(input: { email: string; code: string; password: string }) {
      assertPassword(input.password);
      const email = normalizeEmail(input.email);
      const trimmedCode = input.code.trim();
      const codeId = await verifyEmailCodeAttempt(email, "resetPassword", trimmedCode);
      const passwordHash = await Bun.password.hash(input.password, { algorithm: "argon2id" });
      await database.sql.begin(async tx => {
        await markEmailCodeConsumed(tx, codeId, email, "resetPassword", trimmedCode);
        const userRows = await tx`
          SELECT "id" FROM "users" WHERE "tenant" = 'coda' AND "email" = ${email} FOR UPDATE
        ` as { id: string }[];
        const user = userRows[0];
        if (!user) throw Object.assign(new Error("验证码无效或已过期"), { status: 400 });
        await tx`
          UPDATE "users"
          SET "passwordHash" = ${passwordHash}, "authVersion" = "authVersion" + 1, "updatedAt" = now()
          WHERE "id" = ${user.id}::uuid
        `;
        await tx`DELETE FROM "loginFlows" WHERE "tenant" = 'coda' AND "userId" = ${user.id}::uuid`;
        await lockUserGraph(tx, user.id);
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "userId" = ${user.id}::uuid`;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "userId" = ${user.id}::uuid`;
      });
    },

    async setupTotp(userId: string) {
      const rows = await database.sql`
        SELECT "id", "email", "username", "status", "authVersion"
        FROM "users" WHERE "id" = ${userId}::uuid AND "tenant" = 'coda'
      ` as { id: string; email: string | null; username: string; status: string; authVersion: string }[];
      const row = rows[0];
      if (!row || row.status !== "active") throw Object.assign(new Error("仅 Coda Bot 账号支持设置 TOTP"), { status: 403 });
      const secret = generateTotpSecret();
      const otpauthUri = buildOtpAuthUri({
        issuer: "Coda Bot",
        accountName: row.email || row.username,
        secretBase32: secret,
      });
      const setupToken = database.seal(
        { userId: row.id, authVersion: String(row.authVersion), secret, issuedAtMs: Date.now() },
        `totpSetup:${row.id}`,
      );
      return { secret, otpauthUri, setupToken };
    },

    async enableTotp(userId: string, currentSessionId: string, input: { setupToken: string; code: string; stepUp?: StepUpInput }) {
      let staged: { userId: string; authVersion: string; secret: string; issuedAtMs: number };
      try {
        staged = database.unseal(input.setupToken, `totpSetup:${userId}`);
      } catch {
        throw Object.assign(new Error("双重验证初始化凭据已失效，请重新生成"), { status: 400 });
      }
      if (staged.userId !== userId || Date.now() - staged.issuedAtMs > 10 * 60 * 1000) {
        throw Object.assign(new Error("双重验证初始化已过期，请重新生成"), { status: 400 });
      }
      const verified = verifyTotpCode({ secretBase32: staged.secret, code: input.code.trim() });
      if (!verified.matched) throw Object.assign(new Error("验证码错误"), { status: 400 });
      return changeTwoFactor(userId, currentSessionId, {
        stagedAuthVersion: staged.authVersion,
        stepUp: input.stepUp,
        totp: { sealed: database.seal(staged.secret, `totp:${userId}`), step: verified.step.toString() },
      });
    },

    async setupPasskey(userId: string) {
      const rows = await database.sql`
        SELECT "id", "email", "username", "displayName", "status", "authVersion"
        FROM "users" WHERE "id" = ${userId}::uuid AND "tenant" = 'coda'
      ` as { id: string; email: string | null; username: string; displayName: string; status: string; authVersion: string }[];
      const row = rows[0];
      if (!row || row.status !== "active") throw Object.assign(new Error("仅 Coda Bot 账号支持设置通行密钥"), { status: 403 });
      const publicKey = buildPasskeyCreationOptions({
        ssoOrigin,
        userId: row.id,
        accountName: row.email || row.username,
        displayName: row.displayName || row.username,
      });
      const setupToken = database.seal(
        { userId: row.id, authVersion: String(row.authVersion), challenge: publicKey.challenge, issuedAtMs: Date.now() },
        `passkeySetup:${row.id}`,
      );
      return { setupToken, publicKey };
    },

    async enablePasskey(userId: string, currentSessionId: string, input: { setupToken: string; credential: PasskeyRegistrationInput; stepUp?: StepUpInput }) {
      let staged: { userId: string; authVersion: string; challenge: string; issuedAtMs: number };
      try {
        staged = database.unseal(input.setupToken, `passkeySetup:${userId}`);
      } catch {
        throw Object.assign(new Error("通行密钥初始化凭据已失效，请重新发起"), { status: 400 });
      }
      if (staged.userId !== userId || Date.now() - staged.issuedAtMs > 10 * 60 * 1000) {
        throw Object.assign(new Error("通行密钥初始化已过期，请重新发起"), { status: 400 });
      }
      const verified = verifyPasskeyRegistration({
        expectedChallenge: staged.challenge,
        expectedOrigin: ssoOrigin,
        rpId,
        credential: input.credential,
      });
      const storedPasskey: StoredPasskeyCredential = {
        credentialId: verified.credentialId,
        alg: verified.alg,
        publicKeySpki: verified.publicKeySpki,
        ...(verified.transports?.length ? { transports: verified.transports } : {}),
        createdAt: verified.createdAt,
      };
      return changeTwoFactor(userId, currentSessionId, {
        stagedAuthVersion: staged.authVersion,
        stepUp: input.stepUp,
        passkey: { sealed: database.seal(storedPasskey, `passkey:${userId}`), signCount: verified.signCount.toString() },
      });
    },

    async challengePasskeyStepUp(userId: string) {
      const rows = await database.sql`
        SELECT "id", "status", "sealedPasskey", "authVersion"
        FROM "users" WHERE "id" = ${userId}::uuid AND "tenant" = 'coda'
      ` as { id: string; status: string; sealedPasskey: string | null; authVersion: string }[];
      const row = rows[0];
      if (!row || row.status !== "active" || !row.sealedPasskey) {
        throw Object.assign(new Error("当前账号未启用通行密钥"), { status: 400 });
      }
      const stored = database.unseal<StoredPasskeyCredential>(row.sealedPasskey, `passkey:${row.id}`);
      const publicKey = buildPasskeyRequestOptions({ ssoOrigin, credential: stored });
      const challengeToken = database.seal(
        { userId: row.id, authVersion: String(row.authVersion), challenge: publicKey.challenge, issuedAtMs: Date.now() },
        `passkeyStepUp:${row.id}`,
      );
      return { challengeToken, publicKey };
    },

    async removeTwoFactor(userId: string, currentSessionId: string, target: TwoFactorKind, stepUp: StepUpInput) {
      await changeTwoFactor(userId, currentSessionId, { stepUp, [target]: null });
    },

    async changePassword(userId: string, currentSessionId: string, input: { currentPassword: string; newPassword: string }) {
      assertPassword(input.newPassword);
      if (input.currentPassword === input.newPassword) {
        throw Object.assign(new Error("新密码不能与当前密码相同"), { status: 400 });
      }
      const failKey = `pwdChange:${userId.toLowerCase()}`;
      await withUserTotpLock(userId, async () => {
        if (totpDisableFailures.count(failKey) >= 5) {
          throw Object.assign(new Error("验证错误次数过多，请稍后再试"), {
            status: 429,
            retryAfterSeconds: totpDisableFailures.retryAfter(failKey),
          });
        }
        const passwordHash = await Bun.password.hash(input.newPassword, { algorithm: "argon2id" });
        const outcome = await database.sql.begin(async tx => {
          const rows = await tx`
            SELECT "id", "username", "displayName", "passwordHash", "status"
            FROM "users" WHERE "id" = ${userId}::uuid AND "tenant" = 'coda' FOR UPDATE
          ` as { id: string; username: string; displayName: string; passwordHash: string | null; status: string }[];
          const row = rows[0];
          if (!row || row.status !== "active" || !row.passwordHash) {
            return { ok: false as const, status: 403, message: "账号状态无效", countFailure: false };
          }
          const pwdValid = await Bun.password.verify(input.currentPassword, row.passwordHash);
          if (!pwdValid) {
            return { ok: false as const, status: 401, message: "当前密码错误", countFailure: true };
          }
          const updatedRows = await tx`
            UPDATE "users"
            SET "passwordHash" = ${passwordHash},
                "authVersion" = "authVersion" + 1,
                "updatedAt" = now()
            WHERE "id" = ${userId}::uuid
            RETURNING "authVersion"
          ` as { authVersion: string }[];
          const nextVersion = updatedRows[0]!.authVersion;
          await tx`DELETE FROM "loginFlows" WHERE "tenant" = 'coda' AND "userId" = ${userId}::uuid`;
          await lockUserGraph(tx, userId);
          await tx`UPDATE "sessions" SET "revoked" = true WHERE "userId" = ${userId}::uuid AND "id" <> ${currentSessionId}`;
          await tx`UPDATE "oidcAuthCodes" SET "consumed" = true WHERE "userId" = ${userId}::uuid`;
          await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "userId" = ${userId}::uuid AND "sessionId" <> ${currentSessionId}`;
          const updatedSessionSealed = database.seal(
            { profile: profileOf(row), credentials: credentialsOf(row.id, nextVersion) },
            `session:${currentSessionId}:${row.id}:coda`,
          );
          await tx`UPDATE "sessions" SET "sealed" = ${updatedSessionSealed} WHERE "id" = ${currentSessionId} AND "userId" = ${userId}::uuid`;
          return { ok: true as const };
        });
        if (!outcome.ok) {
          if (outcome.countFailure) totpDisableFailures.add(failKey, 5);
          throw Object.assign(new Error(outcome.message), { status: outcome.status });
        }
        totpDisableFailures.remove(failKey);
      });
    },
  };
}

export type CodaIdentityProvider = ReturnType<typeof createCodaIdentityProvider>;

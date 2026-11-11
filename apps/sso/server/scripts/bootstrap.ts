import { resolve } from "node:path";
import { lstat, readFile } from "@coda/file";
import { z } from "zod";
import { assertHttpsOrLoopbackOrigin, createSsoDatabase } from "../src/utils/sso/database";
import {
  capSecretAad,
  captchaActions,
  normalizeCapOrigin,
  turnstileSecretAad,
  validateCapSiteKeysDistinct,
  type CapConfig,
  type TurnstileConfig,
} from "../src/utils/sso/turnstile";
import { createSsoSites } from "@coda/sso-data/sites";

const maxConfigBytes = 16 * 1024;
const bootstrapAdvisoryLock = 70645899;

const bootstrapCapPurposeSchema = z.object({
  siteKey: z.string().trim().max(128),
  secretKey: z.string().min(8).max(512).refine(v => v === v.trim()).optional(),
}).strict();

const bootstrapInputSchema = z.object({
  mail: z.object({
    from: z.string().trim().min(3).max(255),
    apiKey: z.string().min(8).max(512).refine(v => v === v.trim()),
    apiBaseUrl: z.string().trim().min(1).max(255).optional(),
  }).strict(),
  turnstile: z.object({
    enabled: z.boolean(),
    provider: z.enum(["turnstile", "cap"]).optional(),
    siteKey: z.string().max(255).optional(),
    secretKey: z.string().min(8).max(512).refine(v => v === v.trim()).optional(),
    cap: z.object({
      origin: z.string().trim().max(255),
      login: bootstrapCapPurposeSchema,
      register: bootstrapCapPurposeSchema,
      resetPassword: bootstrapCapPurposeSchema,
    }).strict().optional(),
  }).strict(),
}).strict();

export type BootstrapInput = z.infer<typeof bootstrapInputSchema>;

async function loadBootstrapConfigFile(filePath: string): Promise<BootstrapInput> {
  if (!filePath || !filePath.trim()) {
    throw new Error("必须指定初始化配置文件路径: bun run scripts/bootstrap.ts <config-path>");
  }
  const resolved = resolve(filePath.trim());
  const stat = await lstat(resolved).catch(() => {
    throw new Error("无法读取指定的初始化配置文件");
  });
  if (stat.isSymbolicLink() || !stat.isFile()) {
    throw new Error("初始化配置文件必须是普通文件，禁止使用符号链接");
  }
  if (process.platform !== "win32" && (stat.mode & 0o077) !== 0) {
    throw new Error("初始化配置文件权限过于宽松，必须设置为仅当前属主可读写 (0600)");
  }
  if (stat.size <= 0 || stat.size > maxConfigBytes) {
    throw new Error("初始化配置文件大小无效或超过 16 KiB 限制");
  }
  const raw = await readFile(resolved, "utf8");
  if (Buffer.byteLength(raw, "utf8") > maxConfigBytes) {
    throw new Error("初始化配置文件内容超过 16 KiB 限制");
  }
  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(raw);
  } catch {
    throw new Error("初始化配置文件不是合法的 JSON 格式");
  }
  const parsed = bootstrapInputSchema.safeParse(parsedJson);
  if (!parsed.success) {
    throw new Error("初始化配置文件结构或字段校验未通过");
  }
  return parsed.data;
}

export async function runBootstrap(
  configPath = process.argv[2] ?? "",
  env: NodeJS.ProcessEnv = process.env,
): Promise<void> {
  const input = await loadBootstrapConfigFile(configPath);
  const mailOrigin = assertHttpsOrLoopbackOrigin(
    input.mail.apiBaseUrl ?? "https://api.resend.com",
    "邮件服务地址",
  );
  if (!/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(input.mail.from) && !/<[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+>$/.test(input.mail.from)) {
    throw new Error("发件人地址格式无效");
  }
  const provider = input.turnstile.provider ?? "turnstile";
  const turnstileSiteKey = (input.turnstile.siteKey ?? "").trim();
  if (!input.turnstile.enabled) {
    throw new Error("首次冷启动初始化必须启用人机验证，否则无法注册首个管理员账号");
  }
  let capOrigin = "";
  let hasCapContent = false;
  if (input.turnstile.cap) {
    capOrigin = normalizeCapOrigin(input.turnstile.cap.origin);
    validateCapSiteKeysDistinct({
      login: input.turnstile.cap.login.siteKey,
      register: input.turnstile.cap.register.siteKey,
      resetPassword: input.turnstile.cap.resetPassword.siteKey,
    });
    for (const action of captchaActions) {
      const purpose = input.turnstile.cap[action];
      if (!purpose.siteKey && purpose.secretKey) {
        throw new Error(`初始化配置中 Cap ${action} 填写了 secretKey 但缺少对应的 siteKey`);
      }
      if (purpose.siteKey && !purpose.secretKey) {
        throw new Error(`初始化配置中 Cap ${action} 填写了 siteKey 但缺少对应的 secretKey`);
      }
    }
    const anyCapKey = captchaActions.some(action => Boolean(input.turnstile.cap![action].siteKey));
    if (anyCapKey && !capOrigin) {
      throw new Error("初始化配置中填写了 Cap 密钥但缺少有效的 Cap 服务地址");
    }
    hasCapContent = Boolean(capOrigin) || anyCapKey;
  }
  if (provider === "turnstile" && (!turnstileSiteKey || !input.turnstile.secretKey)) {
    throw new Error("首次冷启动启用 Turnstile 时必须同时提供有效的 siteKey 与 secretKey");
  }
  if (provider === "cap") {
    const cap = input.turnstile.cap;
    if (!cap || !capOrigin || captchaActions.some(action => !cap[action].siteKey || !cap[action].secretKey)) {
      throw new Error("首次冷启动启用 Cap 时必须提供有效的服务地址及三用途独立的 siteKey 与 secretKey");
    }
  }

  const sites = createSsoSites(env);
  const database = await createSsoDatabase({
    databaseUrl: env.CODA_SSO_DATABASE_URL ?? "",
    secret: env.CODA_SSO_SECRET ?? "",
    ssoOrigin: sites.ssoOrigin,
  });

  try {
    await database.sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(${bootstrapAdvisoryLock})`;

      const existingUsers = await tx`SELECT "id" FROM "users" LIMIT 1` as { id: string }[];
      if (existingUsers.length > 0) {
        throw new Error("数据库已存在用户记录，禁止执行首次冷启动初始化");
      }

      const existingMail = await tx`SELECT "key" FROM "ssoConfig" WHERE "key" = 'mail' LIMIT 1` as { key: string }[];
      if (existingMail.length > 0) {
        throw new Error("邮件服务配置已存在，禁止重复执行首次冷启动初始化");
      }

      const mailValue = {
        provider: "resend" as const,
        apiBaseUrl: mailOrigin.origin,
        from: input.mail.from,
        sealedApiKey: database.seal(input.mail.apiKey, "ssoConfig:mail:apiKey"),
        apiKeyLast4: input.mail.apiKey.slice(-4),
      };

      const capValue: CapConfig | undefined = input.turnstile.cap && hasCapContent
        ? {
            origin: capOrigin,
            login: {
              siteKey: input.turnstile.cap.login.siteKey,
              ...(input.turnstile.cap.login.secretKey
                ? { sealedSecretKey: database.seal(input.turnstile.cap.login.secretKey, capSecretAad(capOrigin, "login", input.turnstile.cap.login.siteKey)) }
                : {}),
            },
            register: {
              siteKey: input.turnstile.cap.register.siteKey,
              ...(input.turnstile.cap.register.secretKey
                ? { sealedSecretKey: database.seal(input.turnstile.cap.register.secretKey, capSecretAad(capOrigin, "register", input.turnstile.cap.register.siteKey)) }
                : {}),
            },
            resetPassword: {
              siteKey: input.turnstile.cap.resetPassword.siteKey,
              ...(input.turnstile.cap.resetPassword.secretKey
                ? { sealedSecretKey: database.seal(input.turnstile.cap.resetPassword.secretKey, capSecretAad(capOrigin, "resetPassword", input.turnstile.cap.resetPassword.siteKey)) }
                : {}),
            },
          }
        : undefined;

      const turnstileValue: TurnstileConfig = {
        enabled: input.turnstile.enabled,
        provider,
        siteKey: turnstileSiteKey,
        ...(input.turnstile.secretKey
          ? { sealedSecretKey: database.seal(input.turnstile.secretKey, turnstileSecretAad) }
          : {}),
        ...(capValue ? { cap: capValue } : {}),
      };

      await tx`
        INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
        VALUES ('mail', ${mailValue}::jsonb, now())
      `;

      await tx`
        INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
        VALUES ('turnstile', ${turnstileValue}::jsonb, now())
        ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
      `;

      await tx`
        INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
        VALUES ('registration', ${{ enabled: true }}::jsonb, now())
        ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
      `;

      await tx`
        INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
        VALUES ('points', ${{ pointsPerYuan: 1, registerGift: 0 }}::jsonb, now())
        ON CONFLICT ("key") DO NOTHING
      `;
    });

    console.log("SSO 首次冷启动基础配置写入完成。请立即安全删除本地初始化配置文件，随后通过浏览器完成首个管理员账号的邮箱验证与 TOTP 绑定注册。");
  } finally {
    await database.close();
  }
}

if (import.meta.main) {
  runBootstrap().catch(error => {
    console.error("SSO 初始化失败，请检查配置格式、文件权限、数据库和首次启动条件");
    process.exit(1);
  });
}

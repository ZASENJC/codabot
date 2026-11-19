import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { join } from "node:path";
import { readFile, rm, withFileAccess, writeAtomic } from "@coda/file";
import { z } from "zod";

export const providerSchema = z.enum(["outlook", "gmail"]);
export type Provider = z.infer<typeof providerSchema>;
export const ruleSchema = z.discriminatedUnion("kind", [
  z.strictObject({ kind: z.literal("all") }),
  z.strictObject({ kind: z.literal("sender"), value: z.email().max(320) }),
  z.strictObject({ kind: z.literal("domain"), value: z.hostname().max(253) }),
  z.strictObject({ kind: z.literal("subject"), value: z.string().trim().min(1).max(200) }),
  z.strictObject({ kind: z.literal("off") }),
]);
const stateSchema = z.strictObject({
  file: z.string(), provider: providerSchema, address: z.string(), bindingId: z.string(), refresh: z.string().min(1),
  rule: ruleSchema, since: z.string(), cursor: z.string(), page: z.string().optional(),
  recovering: z.boolean().optional(), expired: z.boolean().optional(),
});
export type MailState = z.infer<typeof stateSchema>;

export function serial<T>(directory: string, task: () => Promise<T>) {
  return withFileAccess([join(directory, "mailboxLock")], "write", task);
}

async function key(directory: string, create: boolean) {
  const path = join(directory, "mailboxKey");
  try { return await readFile(path); } catch (error) {
    if (!create || (error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const bytes = randomBytes(32);
  await writeAtomic(path, bytes, { mode: 0o600, exclusive: true });
  return bytes;
}

export async function loadState(directory: string) {
  let sealed: Buffer;
  try { sealed = await readFile(join(directory, "mailboxState")); } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
    throw error;
  }
  const cipher = createDecipheriv("aes-256-gcm", await key(directory, false), sealed.subarray(0, 12));
  cipher.setAuthTag(sealed.subarray(12, 28));
  return stateSchema.parse(JSON.parse(Buffer.concat([cipher.update(sealed.subarray(28)), cipher.final()]).toString("utf8")));
}

export async function saveState(directory: string, state: MailState) {
  const nonce = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", await key(directory, true), nonce);
  const encrypted = Buffer.concat([cipher.update(JSON.stringify(stateSchema.parse(state)), "utf8"), cipher.final()]);
  await writeAtomic(join(directory, "mailboxState"), Buffer.concat([nonce, cipher.getAuthTag(), encrypted]), { mode: 0o600 });
}

export function removeState(directory: string) {
  return rm(join(directory, "mailboxState"), { force: true });
}

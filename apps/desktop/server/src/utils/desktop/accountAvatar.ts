import { createHash } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { chmod, lstat, mkdir, readFile, readdir, realpath, unlink, writeAtomic } from "@coda/file";
import conf from "@/utils/conf";
import { decodeBotAvatarBase64, maxBotAvatarBytes, maxBotAvatarDimension } from "@/utils/bot/registry";
import { inspectImageBytes } from "@/utils/bot/qqMedia";
import { currentAccountWithSnapshot } from "@/utils/desktop/account";

export { maxBotAvatarBytes as maxAccountAvatarBytes };

const avatarFilePattern = /^[0-9a-f]{64}\.(?:png|jpg|webp|gif)$/;

let avatarQueue: Promise<unknown> = Promise.resolve();

function enqueueAvatar<T>(task: () => Promise<T>): Promise<T> {
  const next = avatarQueue.then(task, task);
  avatarQueue = next.catch(() => {});
  return next;
}

function hasConfiguredSsoOrigin(): boolean {
  return Boolean((process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? process.env.codaAccountOrigin ?? "").trim());
}

function accountAvatarKey(snapshot: { issuer: string; tenant: string; userId: string }): string {
  return createHash("sha256")
    .update(`${snapshot.issuer}\n${snapshot.tenant}\n${snapshot.userId}`)
    .digest("hex");
}

async function resolveAvatarsDirectory(create: boolean): Promise<string | null> {
  const accountDir = resolve(dirname(conf.path), "account");
  const avatarsDir = resolve(accountDir, "avatars");
  if (create) {
    await mkdir(accountDir, { recursive: true, mode: 0o700 });
  }
  const accountStat = await lstat(accountDir).catch((cause: NodeJS.ErrnoException) => {
    if (cause.code === "ENOENT") return null;
    throw cause;
  });
  if (!accountStat) return null;
  if (!accountStat.isDirectory() || accountStat.isSymbolicLink()) {
    throw Object.assign(new Error("账号存储目录不能为符号链接"), { status: 403 });
  }
  if (create) {
    await chmod(accountDir, 0o700);
    await mkdir(avatarsDir, { recursive: true, mode: 0o700 });
  }
  const avatarsStat = await lstat(avatarsDir).catch((cause: NodeJS.ErrnoException) => {
    if (cause.code === "ENOENT") return null;
    throw cause;
  });
  if (!avatarsStat) return null;
  if (!avatarsStat.isDirectory() || avatarsStat.isSymbolicLink()) {
    throw Object.assign(new Error("账号头像目录不能为符号链接"), { status: 403 });
  }
  const [realAccountDir, realAvatarsDir] = await Promise.all([realpath(accountDir), realpath(avatarsDir)]);
  if (realAvatarsDir !== resolve(realAccountDir, "avatars")) {
    throw Object.assign(new Error("账号头像目录路径校验失败"), { status: 403 });
  }
  if (create) await chmod(avatarsDir, 0o700);
  return avatarsDir;
}

export async function readAvatar(): Promise<{ avatarDataUrl: string | null }> {
  if (!hasConfiguredSsoOrigin()) return { avatarDataUrl: null };
  const current = await currentAccountWithSnapshot();
  if (!current.signedIn || !current.snapshot) return { avatarDataUrl: null };
  const key = accountAvatarKey(current.snapshot);
  return enqueueAvatar(async () => {
    const dir = await resolveAvatarsDirectory(false);
    if (!dir) return { avatarDataUrl: null };
    const entries = await readdir(dir).catch((cause: NodeJS.ErrnoException) => {
      if (cause.code === "ENOENT") return [] as string[];
      throw cause;
    });
    const match = entries.find(name => name.startsWith(`${key}.`) && avatarFilePattern.test(name));
    if (!match) return { avatarDataUrl: null };
    const filePath = join(dir, match);
    const info = await lstat(filePath).catch((cause: NodeJS.ErrnoException) => {
      if (cause.code === "ENOENT") return null;
      throw cause;
    });
    if (!info || !info.isFile() || info.isSymbolicLink()) return { avatarDataUrl: null };
    const bytes = await readFile(filePath);
    const meta = inspectImageBytes(bytes);
    if (!meta) return { avatarDataUrl: null };
    return { avatarDataUrl: `data:${meta.mimeType};base64,${Buffer.from(bytes).toString("base64")}` };
  });
}

export async function saveAvatar(input: {
  action?: "set" | "reset";
  dataBase64?: string;
}): Promise<{ avatarDataUrl: string | null }> {
  const current = await currentAccountWithSnapshot();
  if (!current.signedIn || !current.snapshot) {
    throw Object.assign(new Error("尚未登录账号"), { status: 401 });
  }
  const key = accountAvatarKey(current.snapshot);
  const resolvedAction = input.action ?? (input.dataBase64 ? "set" : "reset");

  if (resolvedAction === "reset") {
    return enqueueAvatar(async () => {
      const dir = await resolveAvatarsDirectory(false);
      if (!dir) return { avatarDataUrl: null };
      const entries = await readdir(dir).catch((cause: NodeJS.ErrnoException) => {
        if (cause.code === "ENOENT") return [] as string[];
        throw cause;
      });
      await Promise.all(
        entries
          .filter(name => name.startsWith(`${key}.`) && avatarFilePattern.test(name))
          .map(name => unlink(join(dir, name)).catch((cause: NodeJS.ErrnoException) => {
            if (cause.code !== "ENOENT") throw cause;
          })),
      );
      return { avatarDataUrl: null };
    });
  }

  if (!input.dataBase64) {
    throw Object.assign(new Error("请提供有效的头像图片数据"), { status: 400 });
  }
  const bytes = decodeBotAvatarBase64(input.dataBase64);
  const meta = inspectImageBytes(bytes);
  if (!meta) {
    throw Object.assign(new Error("仅支持 PNG、JPEG、WebP 或 GIF 格式的有效图片"), { status: 400 });
  }
  if (meta.width > maxBotAvatarDimension || meta.height > maxBotAvatarDimension) {
    throw Object.assign(new Error(`自定义头像图片宽高不能超过 ${maxBotAvatarDimension}px`), { status: 400 });
  }
  const fileName = `${key}${meta.ext}`;

  return enqueueAvatar(async () => {
    const dir = (await resolveAvatarsDirectory(true))!;
    const targetPath = join(dir, fileName);
    const existing = await lstat(targetPath).catch((cause: NodeJS.ErrnoException) => {
      if (cause.code === "ENOENT") return null;
      throw cause;
    });
    if (existing?.isSymbolicLink()) {
      throw Object.assign(new Error("不能写入符号链接文件"), { status: 403 });
    }
    await writeAtomic(targetPath, bytes, { mode: 0o600 });
    const entries = await readdir(dir).catch(() => [] as string[]);
    await Promise.all(
      entries
        .filter(name => name !== fileName && name.startsWith(`${key}.`) && avatarFilePattern.test(name))
        .map(name => unlink(join(dir, name)).catch((cause: NodeJS.ErrnoException) => {
          if (cause.code !== "ENOENT") throw cause;
        })),
    );
    return { avatarDataUrl: `data:${meta.mimeType};base64,${Buffer.from(bytes).toString("base64")}` };
  });
}

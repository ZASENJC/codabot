import { createHash } from "node:crypto";
import { z } from "zod";
import { dirname, join, relative, resolve } from "node:path";
import { lstat, mkdir, readFile, readdir, realpath, unlink, writeAtomic } from "@coda/file";
import { resizeImage } from "@/utils/image/resize";
import { isWithin, resolveWorkspacePath } from "@coda/server-kit/files";
import {
  botAvatarIds,
  botStoreId,
  customBotAvatarPattern,
  exclusiveBotToolPlugins,
  getBotPreset,
  isBotStoreId,
  isBuiltinBotAvatarId,
  isCustomBotAvatar,
  maxPersonaLength,
  pickBotAvatar,
} from "@coda/bot";
import { findDesktopAiModel, readDesktopProject } from "@/utils/desktop/ai";
import { inspectImageBytes } from "@/utils/bot/qqMedia";
import { currentCloudRelayIdentity } from "@/utils/mobileLink/cloudRelay";
import { callNativeBot, isNativeBotManaged } from "@/utils/bot/botAuthority";

// bot 元数据：家目录下的 bots.json，按会话文件名登记启动推荐、群聊成员和例行任务；名称以会话本身为准。
export const botFileSchema = z.string().regex(/^[\w-]+\.jsonl$/);

export const scheduleSchema = z.discriminatedUnion("kind", [
  z.strictObject({ kind: z.literal("daily"), time: z.string().regex(/^([01]\d|2[0-3]):[0-5]\d$/).describe("Local time each day, HH:mm") }),
  z.strictObject({ kind: z.literal("once"), at: z.iso.datetime({ offset: true }).describe("Time of the single run, ISO 8601 with offset") }),
  z.strictObject({ kind: z.literal("interval"), minutes: z.number().int().min(5).max(10080).describe("Check interval for monitoring, in minutes") }),
]);

export const timerSchema = z.strictObject({
  id: z.string().regex(/^[\w-]{1,64}$/),
  title: z.string().trim().min(1).max(40),
  prompt: z.string().trim().min(1).max(4000),
  schedule: scheduleSchema,
  enabled: z.boolean(),
  modelId: z.string().min(1).max(256),
  // 来源由服务端写入；旧任务缺少记录时不授予本机管理权限。
  localClient: z.boolean().default(false),
  // 由受限设备保存的例行任务只能聊天；旧任务缺少记录时按 localClient 判定（见 scheduler）。
  restricted: z.boolean().optional(),
  // 经同账号接力保存时由服务端记下接力账号：执行时核对电脑当前账号并回到接力上下文，整轮只用账号模型。
  cloudRelay: z.strictObject({ userId: z.string().min(1).max(256), tenant: z.enum(["coda", "siteA", "siteB"]) }).optional(),
  lastRunAt: z.iso.datetime({ offset: true }).optional(),
  lastError: z.string().max(500).optional(),
  nextRunAt: z.iso.datetime({ offset: true }).optional(),
});
export type BotTimer = z.infer<typeof timerSchema>;

export const introSchema = z.strictObject({
  greeting: z.string().trim().min(1).max(120),
  suggestions: z.array(z.string().trim().min(1).max(40)).min(3).max(4),
});
export type BotIntro = z.infer<typeof introSchema>;

export const botPluginNameSchema = z.string().trim().min(1).max(128);
export const botPluginsSchema = z.strictObject({
  tools: z.array(botPluginNameSchema).max(200).default([]),
  skills: z.array(botPluginNameSchema).max(200).default([]),
});
export type BotPlugins = z.infer<typeof botPluginsSchema>;

export const botPersonaSchema = z.string().trim().min(1).max(maxPersonaLength);
export const maxBotAvatarBytes = 5 * 1024 * 1024;
export const maxBotAvatarDimension = 8192;
export const botAvatarValueSchema = z.string().refine(
  value => /^[a-z][A-Za-z0-9]{1,39}$/.test(value) || customBotAvatarPattern.test(value),
  "无效的头像标识",
);

export const maxGroupMembers = 12;

const botMetaSchema = z.strictObject({
  // 默认 Coda 的标记：每台设备只有一个，无法删除。
  isDefault: z.literal(true).optional(),
  // 新建单个 Coda 时选的预设 id（见 @coda/bot 的 botPresetIds）；不在这里限制枚举，未知预设回退为普通 Coda。
  preset: z.string().regex(/^[a-z][A-Za-z0-9]{1,39}$/).optional(),
  // 该 Coda 专属的角色人设（由角色卡导入或对话中设定）；预设 Coda 与群聊主持不使用此字段。
  persona: botPersonaSchema.optional(),
  // 单个 Coda 的头像：内置形象 id（如 pinkShortHair、codaAvatar、fishMaid）或自定义图片相对路径（assets/avatars/<hash16>.<ext>）。
  avatar: botAvatarValueSchema.optional(),
  intro: introSchema.optional(),
  members: z.array(botFileSchema).min(2).max(maxGroupMembers).optional(),
  timers: z.array(timerSchema).max(20).default([]),
  // 该 Coda 绑定的工具插件与技能；群聊主持不绑定插件。
  plugins: botPluginsSchema.optional(),
  // 该 Coda 绑定的默认文件夹工作区绝对路径；未绑定时默认使用 ~/.coda/cd-<uuid>。
  workspace: z.string().trim().min(1).max(4096).optional(),
});
export type BotMeta = z.infer<typeof botMetaSchema>;

// 分组：把 bot 或群聊收在一起，底部卡牌栏里显示为一叠；每个 bot 只属于一个分组，分组空了即删除。
export const folderIdSchema = z.string().regex(/^[\w-]{1,64}$/);
export const folderNameSchema = z.string().trim().min(1).max(40);
export const dockOrderItemSchema = z.string().regex(/^(?:[\w-]+\.jsonl|folder:[\w-]{1,64})$/);
const maxFolders = 100;
const maxFolderItems = 500;
const maxDockOrderItems = 10000;
const folderSchema = z.strictObject({ id: folderIdSchema, name: folderNameSchema, items: z.array(botFileSchema).min(1).max(maxFolderItems) });
export type BotFolder = z.infer<typeof folderSchema>;

const registrySchema = z.strictObject({
  formatVersion: z.literal(1),
  bots: z.record(botFileSchema, botMetaSchema),
  folders: z.array(folderSchema).max(maxFolders).default([]),
  dockOrder: z.array(dockOrderItemSchema).max(maxDockOrderItems).default([]),
});
export type BotRegistry = z.infer<typeof registrySchema>;

const registryPath = (home: string) => join(home, "bots.json");

export async function readBotRegistry(home: string): Promise<BotRegistry> {
  if (isNativeBotManaged()) {
    return callNativeBot<BotRegistry>("readRegistry");
  }
  const text = await readFile(registryPath(home), "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return undefined;
    throw error;
  });
  if (text === undefined) return { formatVersion: 1, bots: {}, folders: [], dockOrder: [] };
  const parsed = registrySchema.safeParse(JSON.parse(text));
  if (!parsed.success) throw new Error("Coda 登记文件 bots.json 结构无效，请检查后重试");
  return parsed.data;
}

// ACT: 进程内串行读改写；工作区写入本就是单进程单例，多进程需改为文件锁。
let queue: Promise<unknown> = Promise.resolve();
export function updateBotRegistry<T>(
  home: string,
  update: (registry: BotRegistry) => T | Promise<T>,
  afterSave?: (registry: BotRegistry) => void | Promise<void>,
): Promise<T> {
  if (isNativeBotManaged()) {
    return Promise.reject(Object.assign(new Error("Coda 登记文件由桌面原生宿主独占写入"), { status: 503 }));
  }
  const task = queue.then(async () => {
    const registry = await readBotRegistry(home);
    const result = await update(registry);
    const validated = registrySchema.parse(registry);
    await writeAtomic(registryPath(home), `${JSON.stringify(validated, null, 2)}\n`, { mode: 0o600 });
    await afterSave?.(validated);
    return result;
  });
  queue = task.catch(() => {});
  return task;
}

export const timerInputSchema = timerSchema.pick({ title: true, prompt: true, schedule: true, enabled: true, modelId: true })
  .extend({ id: timerSchema.shape.id.optional() });
export type BotTimerInput = z.infer<typeof timerInputSchema>;
const maxTimers = 20;

// 新增或修改例行任务；修改了时间安排时重新计时，单次任务可以再次执行。
// restricted、localClient 与 cloudRelay 都由服务端按发起请求的来源写入（含页面接口与 Coda 回合里的工具调用），客户端与工具参数不能指定。
export async function saveBotTimer(home: string, file: string, input: BotTimerInput, localClient: boolean, restricted = false) {
  const cloudRelay = currentCloudRelayIdentity();
  if (isNativeBotManaged()) {
    return callNativeBot<BotTimer[]>("saveTimer", {
      file,
      input,
      localClient,
      restricted,
      cloudRelay: cloudRelay ? { ...cloudRelay } : null,
    });
  }
  if (input.enabled) {
    const model = await findDesktopAiModel(await readDesktopProject(home), input.modelId);
    if (!model?.streaming) throw Object.assign(new Error("例行任务模型未开放流式生成，请选择当前可用的模型"), { status: 400 });
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file] ??= { timers: [] };
    const index = input.id ? meta.timers.findIndex(timer => timer.id === input.id) : -1;
    if (input.id && index < 0) throw Object.assign(new Error("例行任务不存在，请刷新后重试"), { status: 404 });
    if (index < 0 && meta.timers.length >= maxTimers) throw Object.assign(new Error(`每个 Coda 最多 ${maxTimers} 个例行任务`), { status: 409 });
    const previous = index < 0 ? undefined : meta.timers[index];
    const rescheduled = !previous || JSON.stringify(previous.schedule) !== JSON.stringify(input.schedule);
    const timer = {
      ...input, id: previous?.id ?? crypto.randomUUID(), localClient, restricted, ...(cloudRelay ? { cloudRelay: { ...cloudRelay } } : {}),
      lastRunAt: rescheduled ? undefined : previous.lastRunAt, lastError: rescheduled ? undefined : previous.lastError,
    };
    const saved = { ...timer, nextRunAt: nextRunAt(timer) };
    meta.timers = index < 0 ? [...meta.timers, saved] : meta.timers.map(item => item.id === saved.id ? saved : item);
    return meta.timers;
  });
}

export function removeBotTimer(home: string, file: string, id: string) {
  if (isNativeBotManaged()) {
    return callNativeBot<BotTimer[]>("removeTimer", { file, id });
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file];
    if (!meta?.timers.some(timer => timer.id === id)) throw Object.assign(new Error("例行任务不存在，请刷新后重试"), { status: 404 });
    meta.timers = meta.timers.filter(timer => timer.id !== id);
    return meta.timers;
  });
}

const exclusivePluginSet = new Set<string>(exclusiveBotToolPlugins);

// 单会话独占插件（qqOfficial）：绑定到指定 Coda 会话时，自动从其他所有 Coda 会话解绑，保证全局唯一绑定一个会话。
export function releaseExclusivePluginsFromOthers(registry: BotRegistry, ownerFile: string, tools: readonly string[]) {
  const claimed = tools.filter(name => exclusivePluginSet.has(name));
  if (!claimed.length) return;
  for (const [otherFile, otherMeta] of Object.entries(registry.bots)) {
    if (otherFile === ownerFile || !otherMeta.plugins?.tools.length) continue;
    otherMeta.plugins = {
      ...otherMeta.plugins,
      tools: otherMeta.plugins.tools.filter(name => !claimed.includes(name)),
    };
  }
}

// 保存单个 Coda 绑定的工具插件与技能（传 null 恢复默认全部可用）；群聊主持不支持绑定插件。
export function saveBotPlugins(home: string, file: string, plugins: BotPlugins | null) {
  if (isNativeBotManaged()) {
    return callNativeBot<BotPlugins | null>("savePlugins", { file, plugins }).then(v => v ?? undefined);
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file] ??= { timers: [] };
    if (meta.members) throw Object.assign(new Error("群聊主持不直接绑定插件，请为群成员分别绑定"), { status: 400 });
    if (!plugins) {
      delete meta.plugins;
      return undefined;
    }
    const saved: BotPlugins = {
      tools: [...new Set(plugins.tools.map(item => item.trim()).filter(Boolean))],
      skills: [...new Set(plugins.skills.map(item => item.trim()).filter(Boolean))],
    };
    if (saved.tools.includes("mailbox")) throw Object.assign(new Error("请在「设置 → 扩展 → 插件 → 邮箱」中管理绑定"), { status: 403 });
    releaseExclusivePluginsFromOthers(registry, file, saved.tools);
    meta.plugins = saved;
    return saved;
  });
}

// 保存单个 Coda 的专属角色人设（传 null 清除并恢复使用全局默认人设）；人设变化时一并清除旧的开场推荐；群聊主持与内置预设 Coda 不使用此字段。
export function saveBotPersona(home: string, file: string, persona: string | null) {
  if (isNativeBotManaged()) {
    return callNativeBot<string | null>("savePersona", { file, persona }).then(v => v ?? undefined);
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file] ??= { timers: [] };
    if (meta.members) throw Object.assign(new Error("群聊主持不直接设置角色人设，请为群成员分别设置"), { status: 400 });
    if (meta.preset && getBotPreset(meta.preset)) {
      throw Object.assign(new Error("内置预设 Coda 的角色人设是固定的，请新建普通 Coda 设置专属人设"), { status: 400 });
    }
    const trimmed = persona?.trim() ?? "";
    if (!trimmed) {
      if (meta.persona !== undefined && !meta.isDefault) delete meta.intro;
      delete meta.persona;
      return undefined;
    }
    const saved = botPersonaSchema.parse(trimmed);
    if (meta.persona !== saved && !meta.isDefault) delete meta.intro;
    meta.persona = saved;
    return saved;
  });
}

export type PreparedBotAvatar = { fileName: string; relativePath: string; bytes: Uint8Array };

const maxAvatarBase64Chars = Math.ceil(maxBotAvatarBytes / 3) * 4 + 128;
const avatarFileNamePattern = /^[0-9a-f]{16}\.(?:png|jpg|webp|gif)$/;

// 解码上传的头像图片 base64（兼容带或不带 data:image/...;base64, 前缀）。
export function decodeBotAvatarBase64(raw: string): Uint8Array {
  const trimmed = raw.trim();
  if (!trimmed) throw Object.assign(new Error("请提供有效的头像图片数据"), { status: 400 });
  if (trimmed.length > maxAvatarBase64Chars) {
    throw Object.assign(new Error("自定义头像图片不能超过 5MB"), { status: 413 });
  }
  const stripped = trimmed.replace(/^data:image\/[a-zA-Z0-9.+-]+;base64,/i, "").replace(/\s+/g, "");
  if (!stripped || stripped.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(stripped)) {
    throw Object.assign(new Error("头像图片 base64 编码格式无效"), { status: 400 });
  }
  const bytes = new Uint8Array(Buffer.from(stripped, "base64"));
  if (!bytes.byteLength) throw Object.assign(new Error("请提供有效的头像图片数据"), { status: 400 });
  if (bytes.byteLength > maxBotAvatarBytes) {
    throw Object.assign(new Error("自定义头像图片不能超过 5MB"), { status: 413 });
  }
  return bytes;
}

// 校验真实图片格式与尺寸并生成内容寻址文件名；对话工具从本地文件读取静态大图时可选自动压缩至头像尺寸。
export async function prepareCustomBotAvatar(rawBytes: Uint8Array, options?: { allowResize?: boolean }): Promise<PreparedBotAvatar> {
  if (!rawBytes.byteLength) throw Object.assign(new Error("头像图片文件为空"), { status: 400 });
  let meta = inspectImageBytes(rawBytes);
  if (!meta) {
    throw Object.assign(new Error("仅支持 PNG、JPEG、WebP 或 GIF 格式的有效图片"), { status: 400 });
  }
  let bytes = rawBytes;
  const needsResize = bytes.byteLength > maxBotAvatarBytes || meta.width > maxBotAvatarDimension || meta.height > maxBotAvatarDimension;
  if (needsResize) {
    if (!options?.allowResize || meta.animated) {
      throw Object.assign(
        new Error(bytes.byteLength > maxBotAvatarBytes
          ? "自定义头像图片不能超过 5MB"
          : `自定义头像图片宽高不能超过 ${maxBotAvatarDimension}px`),
        { status: bytes.byteLength > maxBotAvatarBytes ? 413 : 400 },
      );
    }
    const resized = await resizeImage(Buffer.from(bytes), meta.mimeType, {
      maxWidth: 512,
      maxHeight: 512,
      maxBytes: 1_500_000,
    });
    if (!resized) {
      throw Object.assign(new Error("自定义头像图片过大，请裁剪或压缩后重试"), { status: 413 });
    }
    bytes = new Uint8Array(Buffer.from(resized.data, "base64"));
    meta = inspectImageBytes(bytes);
    if (!meta || bytes.byteLength > maxBotAvatarBytes || meta.width > maxBotAvatarDimension || meta.height > maxBotAvatarDimension) {
      throw Object.assign(new Error("自定义头像图片处理失败，请更换图片后重试"), { status: 400 });
    }
  }
  const hash = createHash("sha256").update(bytes).digest("hex").slice(0, 16);
  const fileName = `${hash}${meta.ext}`;
  return { fileName, relativePath: `assets/avatars/${fileName}`, bytes };
}

async function ensureSafeSubdirectory(parentRealPath: string, name: string, create: boolean): Promise<string | undefined> {
  const target = join(parentRealPath, name);
  let info = await lstat(target).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return undefined;
    throw error;
  });
  if (!info) {
    if (!create) return undefined;
    await mkdir(target);
    info = await lstat(target);
  }
  if (!info.isDirectory() || info.isSymbolicLink() || await realpath(target) !== resolve(target)) {
    if (create) throw Object.assign(new Error("不能通过符号链接访问头像目录"), { status: 403 });
    return undefined;
  }
  return target;
}

async function resolveSafeAvatarsDir(realHome: string, create: boolean): Promise<string | undefined> {
  const assetsDir = await ensureSafeSubdirectory(realHome, "assets", create);
  if (!assetsDir) return undefined;
  return ensureSafeSubdirectory(assetsDir, "avatars", create);
}

export async function writePreparedBotAvatar(home: string, prepared: PreparedBotAvatar) {
  const realHome = await realpath(home);
  await resolveSafeAvatarsDir(realHome, true);
  const { path: targetPath } = await resolveWorkspacePath(realHome, `assets/avatars/${prepared.fileName}`, false);
  await writeAtomic(targetPath, prepared.bytes);
}

// 清理 ~/.coda/assets/avatars 下已不被任何 Coda 引用的内容寻址头像文件。
export async function pruneUnusedBotAvatars(home: string, registry: BotRegistry) {
  const realHome = await realpath(home).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return undefined;
    throw error;
  });
  if (!realHome) return;
  const dir = await resolveSafeAvatarsDir(realHome, false);
  if (!dir) return;
  const referenced = new Set(
    Object.values(registry.bots)
      .map(item => item.avatar)
      .filter(isCustomBotAvatar)
      .map(item => item.slice("assets/avatars/".length)),
  );
  const entries = await readdir(dir, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [];
    throw error;
  });
  for (const entry of entries) {
    if (!entry.isFile() || entry.isSymbolicLink() || !avatarFileNamePattern.test(entry.name) || referenced.has(entry.name)) continue;
    if (await resolveSafeAvatarsDir(realHome, false) !== dir) return;
    const fullPath = join(dir, entry.name);
    const info = await lstat(fullPath).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return undefined;
      throw error;
    });
    if (!info || !info.isFile() || info.isSymbolicLink()) continue;
    await unlink(fullPath).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== "ENOENT") throw error;
    });
  }
}

export type BotAvatarMutation =
  | { kind: "builtin"; avatar: string }
  | { kind: "custom"; prepared: PreparedBotAvatar }
  | { kind: "reset" };

// 保存或重置单个 Coda 的头像（在登记串行队列内原子写入图片、更新 bots.json 并清理未引用的旧头像文件）。
export function saveBotAvatarValue(home: string, file: string, mutation: BotAvatarMutation): Promise<string> {
  if (isNativeBotManaged()) {
    if (mutation.kind === "reset") {
      return callNativeBot<string>("saveAvatar", { file, kind: "reset" });
    }
    if (mutation.kind === "builtin") {
      return callNativeBot<string>("saveAvatar", { file, kind: "builtin", avatar: mutation.avatar });
    }
    return callNativeBot<string>("saveAvatar", {
      file,
      kind: "custom",
      dataBase64: Buffer.from(mutation.prepared.bytes).toString("base64"),
      allowResize: false,
    });
  }
  return updateBotRegistry(
    home,
    async registry => {
      const meta = registry.bots[file] ??= { timers: [] };
      if (meta.members) throw Object.assign(new Error("群聊使用成员的头像，不支持直接设置群头像"), { status: 400 });
      const preset = getBotPreset(meta.preset);
      if (mutation.kind === "reset") {
        if (meta.isDefault) {
          delete meta.avatar;
          return "codaAvatar";
        }
        if (preset) {
          meta.avatar = preset.avatar;
          return preset.avatar;
        }
        if (meta.avatar && (botAvatarIds as readonly string[]).includes(meta.avatar)) {
          return meta.avatar;
        }
        const otherUsed = Object.entries(registry.bots)
          .filter(([otherFile]) => otherFile !== file)
          .map(([, otherMeta]) => otherMeta.avatar);
        const picked = pickBotAvatar(otherUsed);
        meta.avatar = picked;
        return picked;
      }
      if (mutation.kind === "builtin") {
        if (!isBuiltinBotAvatarId(mutation.avatar)) {
          throw Object.assign(new Error(`未知的内置头像形象：${mutation.avatar}`), { status: 400 });
        }
        if (meta.isDefault && mutation.avatar === "codaAvatar") {
          delete meta.avatar;
          return "codaAvatar";
        }
        meta.avatar = mutation.avatar;
        return mutation.avatar;
      }
      await writePreparedBotAvatar(home, mutation.prepared);
      meta.avatar = mutation.prepared.relativePath;
      return mutation.prepared.relativePath;
    },
    registry => pruneUnusedBotAvatars(home, registry),
  );
}

// 校验并规范化单个 Coda 要绑定的文件夹工作区（传 null 或空字符串表示解绑，恢复默认 ~/.coda/cd-<uuid>）。
export async function normalizeBotWorkspace(
  home: string,
  file: string,
  directory: string | null | undefined,
  resolveDirectory: (path: string) => Promise<string>,
): Promise<string | null> {
  const trimmed = directory?.trim() ?? "";
  if (!trimmed) return null;
  const resolved = await resolveDirectory(trimmed);
  if (dirname(resolved) === resolved) {
    throw Object.assign(new Error("不能将文件系统根目录直接绑定为工作区，请选择具体文件夹"), { status: 400 });
  }
  if (resolved === home) {
    throw Object.assign(new Error("不能绑定 ~/.coda 顶层目录，请选择具体工作文件夹"), { status: 400 });
  }
  if (isWithin(home, resolved)) {
    const storeId = botStoreId(file);
    if (resolved === join(home, storeId)) return null;
    const top = relative(home, resolved).split(/[\\/]/)[0] ?? "";
    if (top === ".agent" || (isBotStoreId(top) && top.toLowerCase() !== storeId.toLowerCase())) {
      throw Object.assign(new Error("不能绑定 Coda 内部目录或其他 Coda 的专属文件夹"), { status: 400 });
    }
  }
  return resolved;
}

// 向已创建的群聊新增单个 Coda 成员（保留现有有效成员顺序并去重，总数最多 12 位）。
export function addBotGroupMembers(
  home: string,
  file: string,
  membersToAdd: readonly string[],
  validSingleFiles: ReadonlySet<string>,
): Promise<string[]> {
  if (isNativeBotManaged()) {
    return callNativeBot<string[]>("addGroupMembers", {
      file,
      members: [...membersToAdd],
      validSingleFiles: [...validSingleFiles],
    });
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file];
    if (!meta?.members) {
      throw Object.assign(new Error("只有已创建的群聊才能新增成员"), { status: 400 });
    }
    const additions = [...new Set(membersToAdd.map(item => botFileSchema.parse(item)))];
    if (!additions.length) {
      throw Object.assign(new Error("请选择要新增的群聊成员"), { status: 400 });
    }
    if (additions.some(member => member === file || !validSingleFiles.has(member) || Boolean(registry.bots[member]?.members))) {
      throw Object.assign(new Error("群聊成员必须是不重复的已有单个 Coda，请刷新后重试"), { status: 400 });
    }
    const current = meta.members.filter(member => validSingleFiles.has(member) && !registry.bots[member]?.members);
    const next = [...new Set([...current, ...additions])];
    if (next.length > maxGroupMembers) {
      throw Object.assign(new Error(`群聊最多 ${maxGroupMembers} 位成员`), { status: 409 });
    }
    if (next.length < 2) {
      throw Object.assign(new Error("群聊至少需要 2 位成员"), { status: 400 });
    }
    if (next.length !== current.length) {
      delete meta.intro;
    }
    meta.members = next;
    return next;
  });
}

// 保存单个 Coda 绑定的文件夹工作区（传 null 解绑并恢复使用 ~/.coda/cd-<uuid>）；群聊主持不直接绑定工作区。
export function saveBotWorkspace(home: string, file: string, workspace: string | null) {
  if (isNativeBotManaged()) {
    return callNativeBot<string | null>("saveWorkspace", { file, workspace }).then(v => v ?? undefined);
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file] ??= { timers: [] };
    if (meta.members) throw Object.assign(new Error("群聊主持不直接绑定工作区，请为群成员分别设置"), { status: 400 });
    if (!workspace) {
      delete meta.workspace;
      return undefined;
    }
    meta.workspace = workspace;
    return workspace;
  });
}

// 将单会话独占的 QQ 插件（qqOfficial）固定绑定到当前 Coda 会话，并从其他会话移除。
export function bindExclusivePluginToSession(home: string, file: string, pluginName: string) {
  if (!exclusivePluginSet.has(pluginName)) return Promise.resolve();
  if (isNativeBotManaged()) {
    return callNativeBot<null>("bindExclusivePlugin", { file, pluginName }).then(() => undefined);
  }
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file] ??= { timers: [] };
    if (meta.members) return;
    releaseExclusivePluginsFromOthers(registry, file, [pluginName]);
    if (meta.plugins) {
      if (!meta.plugins.tools.includes(pluginName)) {
        meta.plugins = {
          ...meta.plugins,
          tools: [...meta.plugins.tools, pluginName],
        };
      }
    }
  });
}

const folderMissing = () => Object.assign(new Error("分组不存在，请刷新后重试"), { status: 404 });
const withoutItems = (folders: BotFolder[], files: string[]) =>
  folders.map(folder => ({ ...folder, items: folder.items.filter(file => !files.includes(file)) })).filter(folder => folder.items.length);

// 新建分组：成员先从原来的分组移出；调用方负责确认成员都是已有的 bot 或群聊。
export function createBotFolder(home: string, name: string, items: string[]) {
  if (isNativeBotManaged()) {
    return callNativeBot<BotFolder>("createFolder", { name, items });
  }
  return updateBotRegistry(home, registry => {
    if (registry.folders.length >= maxFolders) throw Object.assign(new Error(`最多 ${maxFolders} 个分组`), { status: 409 });
    const folder = { id: crypto.randomUUID(), name, items };
    const nextFolders = [...withoutItems(registry.folders, items), folder];
    const validFolderKeys = new Set(nextFolders.map(item => `folder:${item.id}`));
    const folderKey = `folder:${folder.id}`;
    let inserted = false;
    const nextOrder: string[] = [];
    for (const entry of registry.dockOrder) {
      if (items.includes(entry)) {
        if (!inserted) {
          nextOrder.push(folderKey);
          inserted = true;
        }
        continue;
      }
      if (entry.startsWith("folder:") && !validFolderKeys.has(entry)) continue;
      nextOrder.push(entry);
    }
    if (registry.dockOrder.length && !inserted) nextOrder.push(folderKey);
    registry.folders = nextFolders;
    registry.dockOrder = nextOrder;
    return folder;
  });
}

export function renameBotFolder(home: string, id: string, name: string) {
  if (isNativeBotManaged()) {
    return callNativeBot<null>("renameFolder", { id, name }).then(() => undefined);
  }
  return updateBotRegistry(home, registry => {
    if (!registry.folders.some(folder => folder.id === id)) throw folderMissing();
    registry.folders = registry.folders.map(folder => folder.id === id ? { ...folder, name } : folder);
  });
}

// 把 bot 移进分组（id 为 null 时移出分组）；原分组空了随之删除。
export function moveBotToFolder(home: string, file: string, id: string | null) {
  if (isNativeBotManaged()) {
    return callNativeBot<null>("moveToFolder", { file, folder: id }).then(() => undefined);
  }
  return updateBotRegistry(home, registry => {
    const target = id ? registry.folders.find(folder => folder.id === id) : undefined;
    if (id && !target) throw folderMissing();
    if (target?.items.includes(file)) return;
    if (target && target.items.length >= maxFolderItems) throw Object.assign(new Error(`每个分组最多 ${maxFolderItems} 个`), { status: 409 });
    const prevFolder = registry.folders.find(folder => folder.items.includes(file));
    const rest = withoutItems(registry.folders, [file]);
    const nextFolders = id ? rest.map(folder => folder.id === id ? { ...folder, items: [...folder.items, file] } : folder) : rest;
    const validFolderKeys = new Set(nextFolders.map(item => `folder:${item.id}`));
    if (registry.dockOrder.length) {
      const cleaned = registry.dockOrder.filter(entry => entry !== file && (!entry.startsWith("folder:") || validFolderKeys.has(entry)));
      if (!id && prevFolder) {
        const prevKey = `folder:${prevFolder.id}`;
        const prevIndex = registry.dockOrder.indexOf(prevKey);
        if (prevIndex >= 0 && !validFolderKeys.has(prevKey)) {
          const nextOrder = [...registry.dockOrder];
          nextOrder.splice(prevIndex, 1, file);
          registry.dockOrder = nextOrder.filter(entry => !entry.startsWith("folder:") || validFolderKeys.has(entry));
        } else {
          const anchorIndex = cleaned.indexOf(prevKey);
          if (anchorIndex >= 0) cleaned.splice(anchorIndex + 1, 0, file);
          else cleaned.push(file);
          registry.dockOrder = cleaned;
        }
      } else {
        registry.dockOrder = cleaned;
      }
    }
    registry.folders = nextFolders;
  });
}

// 解散分组：成员回到卡牌栏原分组位置，bot 本身不受影响。
export function removeBotFolder(home: string, id: string) {
  if (isNativeBotManaged()) {
    return callNativeBot<null>("removeFolder", { id }).then(() => undefined);
  }
  return updateBotRegistry(home, registry => {
    const target = registry.folders.find(folder => folder.id === id);
    if (!target) throw folderMissing();
    registry.folders = registry.folders.filter(folder => folder.id !== id);
    if (registry.dockOrder.length) {
      const folderKey = `folder:${id}`;
      registry.dockOrder = [...new Set(registry.dockOrder.flatMap(entry => entry === folderKey ? target.items : [entry]))].slice(0, maxDockOrderItems);
    }
  });
}

// 删除 bot 时一并清除它的登记、分组位置与卡牌栏顺序。
export function forgetBot(registry: BotRegistry, file: string) {
  delete registry.bots[file];
  registry.folders = withoutItems(registry.folders, [file]);
  const validFolderKeys = new Set(registry.folders.map(item => `folder:${item.id}`));
  registry.dockOrder = registry.dockOrder.filter(entry => entry !== file && (!entry.startsWith("folder:") || validFolderKeys.has(entry)));
}

// 列表只给出仍存在的成员，没有成员的分组不显示。
export function visibleFolders(folders: BotFolder[], files: string[]) {
  return folders.map(folder => ({ ...folder, items: folder.items.filter(file => files.includes(file)) })).filter(folder => folder.items.length);
}

// 过滤卡牌栏顺序：只保留当前可见的顶层单卡与非空分组，不重复。
export function visibleDockOrder(dockOrder: string[], folders: BotFolder[], files: string[]) {
  const grouped = new Set(folders.flatMap(folder => folder.items));
  const validFolders = new Set(folders.map(folder => `folder:${folder.id}`));
  const validFiles = new Set(files.filter(file => !grouped.has(file)));
  const seen = new Set<string>();
  return dockOrder.filter(entry => {
    if (seen.has(entry)) return false;
    if (entry.startsWith("folder:") ? !validFolders.has(entry) : !validFiles.has(entry)) return false;
    seen.add(entry);
    return true;
  });
}

// 保存底部卡牌栏的排列顺序（顶层顺序，或展开分组内的成员顺序）。
export function saveBotDockOrder(home: string, options: { dockOrder?: string[]; folderId?: string; folderItems?: string[] }) {
  if (isNativeBotManaged()) {
    return callNativeBot<null>("saveDockOrder", { ...options }).then(() => undefined);
  }
  return updateBotRegistry(home, registry => {
    if (options.folderId !== undefined && options.folderItems) {
      const target = registry.folders.find(folder => folder.id === options.folderId);
      if (!target) throw folderMissing();
      const currentSet = new Set(target.items);
      const seen = new Set<string>();
      const reordered = options.folderItems.filter(file => {
        if (!currentSet.has(file) || seen.has(file)) return false;
        seen.add(file);
        return true;
      });
      for (const file of target.items) {
        if (!seen.has(file)) reordered.push(file);
      }
      registry.folders = registry.folders.map(folder => folder.id === options.folderId ? { ...folder, items: reordered } : folder);
    }
    if (options.dockOrder) {
      registry.dockOrder = [...new Set(options.dockOrder)];
    }
  });
}

// 下一次执行时间：每天定时取 from 之后最近的该时刻；单次执行过即停；持续监控从上次执行起按间隔，逾期则立即执行。
export function nextRunAt(timer: Omit<BotTimer, "nextRunAt">, from = new Date()): string | undefined {
  if (!timer.enabled) return undefined;
  const { schedule } = timer;
  if (schedule.kind === "once") return timer.lastRunAt ? undefined : schedule.at;
  if (schedule.kind === "interval") {
    const due = timer.lastRunAt ? Date.parse(timer.lastRunAt) + schedule.minutes * 60000 : from.getTime();
    return new Date(Math.max(due, from.getTime())).toISOString();
  }
  const [hours, minutes] = schedule.time.split(":").map(Number);
  const next = new Date(from);
  next.setHours(hours!, minutes!, 0, 0);
  if (next.getTime() <= from.getTime()) next.setDate(next.getDate() + 1);
  return next.toISOString();
}

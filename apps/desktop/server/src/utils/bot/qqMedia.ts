import { createHash } from "node:crypto";
import { extname, join, posix, resolve } from "node:path";
import { lstat, mkdir, readdir, realpath, rmdir, stat, unlink, writeAtomic } from "@coda/file";
import { resizeImage } from "@earendil-works/pi-coding-agent";
import { botStickerDirectory, botStoreId, botTmpDirectory, isBotStoreId } from "@coda/bot";
import { desktopAiModel, streamDesktopAi } from "@/utils/desktop/ai";
import { toolDataDirectory } from "@/utils/plugins/tools";
import { resolveWorkspacePath } from "@/utils/workspace/files";

// tmp 缓存文件保留时长：24 小时滚动清理。
export const tmpRetentionMs = 24 * 60 * 60 * 1000;
const maxAnalyzeImageBytes = 8 * 1024 * 1024;
const classifyTimeoutMs = 20_000;

export type ImageMeta = {
  mimeType: string;
  ext: string;
  width: number;
  height: number;
  animated: boolean;
};

export type QqImageHint = {
  chatType?: string;
  isMface?: boolean;
  emojiId?: string;
  subType?: number;
  summary?: string;
  filename?: string;
  width?: number;
  height?: number;
};

// 从二进制头部解析真实图片格式、尺寸与是否为动图；无法识别时返回 null。
export function inspectImageBytes(bytes: Uint8Array): ImageMeta | null {
  if (bytes.byteLength < 16) return null;

  // PNG: 89 50 4E 47 0D 0A 1A 0A + IHDR
  if (
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes.byteLength >= 24
  ) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const width = view.getUint32(16, false);
    const height = view.getUint32(20, false);
    if (width <= 0 || height <= 0) return null;
    return { mimeType: "image/png", ext: ".png", width, height, animated: false };
  }

  // GIF: GIF87a / GIF89a
  if (
    bytes[0] === 0x47 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) &&
    bytes[5] === 0x61
  ) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const width = view.getUint16(6, true);
    const height = view.getUint16(8, true);
    if (width <= 0 || height <= 0) return null;
    // 统计图象描述符 0x2C 出现次数粗略判断多帧动图
    let imageDescriptors = 0;
    for (let i = 13; i < Math.min(bytes.byteLength - 1, 65536); i++) {
      if (bytes[i] === 0x2c && (bytes[i - 1] === 0x00 || bytes[i - 1] === 0x3b)) {
        imageDescriptors += 1;
        if (imageDescriptors > 1) break;
      }
    }
    return { mimeType: "image/gif", ext: ".gif", width, height, animated: imageDescriptors > 1 };
  }

  // WEBP: RIFF....WEBP
  if (
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50 &&
    bytes.byteLength >= 30
  ) {
    const chunk = String.fromCharCode(bytes[12]!, bytes[13]!, bytes[14]!, bytes[15]!);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let width = 0;
    let height = 0;
    let animated = false;
    if (chunk === "VP8X") {
      const flags = bytes[20]!;
      animated = (flags & 0x02) !== 0;
      width = 1 + (bytes[24]! | (bytes[25]! << 8) | (bytes[26]! << 16));
      height = 1 + (bytes[27]! | (bytes[28]! << 8) | (bytes[29]! << 16));
    } else if (chunk === "VP8 " && bytes.byteLength >= 30) {
      width = view.getUint16(26, true) & 0x3fff;
      height = view.getUint16(28, true) & 0x3fff;
    } else if (chunk === "VP8L" && bytes.byteLength >= 25) {
      const bits = view.getUint32(21, true);
      width = (bits & 0x3fff) + 1;
      height = ((bits >> 14) & 0x3fff) + 1;
    }
    if (width <= 0 || height <= 0) return null;
    return { mimeType: "image/webp", ext: ".webp", width, height, animated };
  }

  // JPEG: FF D8 FF
  if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    let offset = 2;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    while (offset + 9 < bytes.byteLength) {
      if (bytes[offset] !== 0xff) {
        offset += 1;
        continue;
      }
      const marker = bytes[offset + 1]!;
      if (marker === 0xff) {
        offset += 1;
        continue;
      }
      if (marker === 0xd8 || marker === 0xd9 || (marker >= 0xd0 && marker <= 0xd7) || marker === 0x01) {
        offset += 2;
        continue;
      }
      if (offset + 4 >= bytes.byteLength) break;
      const segLength = view.getUint16(offset + 2, false);
      if (segLength < 2 || offset + 2 + segLength > bytes.byteLength) break;
      if (
        (marker >= 0xc0 && marker <= 0xc3) ||
        (marker >= 0xc5 && marker <= 0xc7) ||
        (marker >= 0xc9 && marker <= 0xcb) ||
        (marker >= 0xcd && marker <= 0xcf)
      ) {
        if (offset + 9 <= bytes.byteLength) {
          const height = view.getUint16(offset + 5, false);
          const width = view.getUint16(offset + 7, false);
          if (width > 0 && height > 0) {
            return { mimeType: "image/jpeg", ext: ".jpg", width, height, animated: false };
          }
        }
        break;
      }
      offset += 2 + segLength;
    }
  }

  return null;
}

const stickerClassifierSystemPrompt = `你是严谨的群聊图片分类器。请判断用户发来的 QQ 群聊图片是否属于「表情包」。
判定标准：
1. 属于「表情包」（sticker）：专门用于聊天斗图、表达情绪或玩梗的图片，例如动漫/二次元反应表情、熊猫头/蘑菇头/猫猫狗狗等搞笑梗图、带明显吐槽/情绪配字的表情贴纸、Q版角色贴图。
2. 属于「常规图」（regular）：普通生活/风景/人物实拍照片（无斗图配字或明显表情包特征）、手机或电脑屏幕截图、聊天记录截图、代码/报错截图、网页/文档/表格、商品图、海报、二维码、长图，或任何含义不明、无法 100% 确认是表情包的图片。
3. 严格原则：只有当你完全确认（100% 把握）该图片是表情包时，才输出 {"category":"sticker","confident":true}；只要有一点不确定或属于常规图，一律输出 {"category":"regular","confident":false}。
只输出一行 JSON，不要任何解释或代码块标记。`;

function parseStickerVerdict(raw: string): boolean {
  const text = raw.trim();
  const match = /\{[\s\S]*?\}/.exec(text);
  if (!match) return false;
  try {
    const parsed = JSON.parse(match[0]) as { category?: unknown; confident?: unknown };
    return parsed.category === "sticker" && parsed.confident === true;
  } catch {
    return false;
  }
}

const protocolStickerSummaryPattern = /^\[(?:动画表情|市场表情|商城表情|表情|自定义表情|表情包)\]$/;

// 通过 QQ 接口消息内容格式（消息段类型 mface、emoji_id、OneBot sub_type=1 动画表情、客户端 summary 标签）直接判定是否为表情包。
export function isStickerByProtocolFormat(meta: ImageMeta, hint?: QqImageHint): boolean {
  const maxSide = Math.max(meta.width, meta.height);
  const minSide = Math.min(meta.width, meta.height);
  if (minSide < 32 || maxSide > 800 || maxSide / minSide > 2.0) return false;
  if (hint?.isMface === true || Boolean(hint?.emojiId)) return true;
  if (hint?.subType === 1 || hint?.subType === 7 || hint?.subType === 8) return true;
  const summary = hint?.summary?.trim() ?? "";
  if (summary && protocolStickerSummaryPattern.test(summary)) return true;
  return false;
}

// 静默判断群聊图片是否完全确认为表情包：先按接口消息内容格式判定，未命中时再调用视觉模型判定；任何不确定一律返回 false（归入 tmp）。
export async function confirmGroupImageIsSticker(
  home: string,
  modelId: string | undefined,
  bytes: Uint8Array,
  meta: ImageMeta,
  hint?: QqImageHint,
  signal?: AbortSignal,
): Promise<boolean> {
  if (bytes.byteLength === 0 || bytes.byteLength > maxAnalyzeImageBytes) return false;
  const maxSide = Math.max(meta.width, meta.height);
  const minSide = Math.min(meta.width, meta.height);
  if (minSide < 32 || maxSide > 1280) return false;
  const aspect = maxSide / minSide;
  if (aspect > 2.2) return false;

  // 第一步：直接通过接口读取到的消息段格式（mface / emoji_id / sub_type=1 / [动画表情] summary）快速确认
  if (isStickerByProtocolFormat(meta, hint)) return true;
  if (!modelId) return false;

  try {
    const limitSignal = AbortSignal.any([
      AbortSignal.timeout(classifyTimeoutMs),
      ...(signal ? [signal] : []),
    ]);
    const resized = await resizeImage(Buffer.from(bytes), meta.mimeType, {
      maxWidth: 512,
      maxHeight: 512,
      maxBytes: 350_000,
    });
    const imageData = resized ? resized.data : Buffer.from(bytes).toString("base64");
    const imageMime = resized ? resized.mimeType : meta.mimeType;
    const hintNotes = [
      `尺寸: ${meta.width}x${meta.height}`,
      `格式: ${meta.mimeType}${meta.animated ? " (动图)" : ""}`,
      ...(hint?.summary ? [`客户端摘要: ${hint.summary}`] : []),
      ...(hint?.subType !== undefined ? [`subType: ${hint.subType}`] : []),
    ].join("，");

    const message = await streamDesktopAi(
      home,
      desktopAiModel({ modelId, label: modelId, contextWindow: 0, maxOutputTokens: 0 }),
      {
        systemPrompt: stickerClassifierSystemPrompt,
        messages: [
          {
            role: "user",
            content: [
              { type: "text", text: `请判断这张群聊图片是否为表情包（${hintNotes}）。` },
              { type: "image", mimeType: imageMime, data: imageData },
            ],
            timestamp: Date.now(),
          },
        ],
      },
      { signal: limitSignal, maxTokens: 120 },
    ).result();

    if (message.stopReason === "error" || message.stopReason === "aborted") return false;
    const output = message.content
      .filter((part): part is { type: "text"; text: string } => part.type === "text")
      .map(part => part.text)
      .join("\n");
    return parseStickerVerdict(output);
  } catch {
    return false;
  }
}

function safeFallbackExt(rawNameOrUrl?: string, contentType?: string): string {
  const fromUrl = extname((rawNameOrUrl ?? "").split("?")[0] ?? "").toLowerCase();
  if (/^\.[a-z0-9]{2,5}$/.test(fromUrl)) return fromUrl;
  const mime = (contentType ?? "").toLowerCase();
  if (mime.includes("png")) return ".png";
  if (mime.includes("gif")) return ".gif";
  if (mime.includes("webp")) return ".webp";
  return ".jpg";
}

// 将群聊或 QQ 图片静默分类并落盘到目标 Coda 的专属文件夹（表情包 -> 表情包/，常规或无法归类 -> tmp/）。
export async function saveClassifiedQqImage(options: {
  home: string;
  botFile: string;
  modelId?: string;
  bytes: Uint8Array;
  rawNameOrUrl?: string;
  contentType?: string;
  hint?: QqImageHint;
  explicitSavePath?: string;
  signal?: AbortSignal;
}): Promise<{ savedPath: string; category: "sticker" | "tmp" | "custom"; byteLength: number }> {
  const storeId = botStoreId(options.botFile);
  const botDir = join(options.home, storeId);
  await mkdir(join(botDir, botTmpDirectory), { recursive: true });

  const meta = inspectImageBytes(options.bytes);
  const ext = meta?.ext ?? safeFallbackExt(options.rawNameOrUrl, options.contentType);
  const hash = createHash("sha256").update(options.bytes).digest("hex").slice(0, 16);

  if (options.explicitSavePath?.trim()) {
    const customRel = options.explicitSavePath.trim().replaceAll("\\", "/");
    const resolved = await resolveWorkspacePath(botDir, customRel, true);
    await mkdir(posix.dirname(resolved.path), { recursive: true });
    await writeAtomic(resolved.path, options.bytes);
    return { savedPath: customRel, category: "custom", byteLength: options.bytes.byteLength };
  }

  const stickerRel = `${botStickerDirectory}/qq-${hash}${ext}`;
  const tmpRel = `${botTmpDirectory}/qq-${hash}${ext}`;
  const stickerFullPath = join(botDir, stickerRel);
  const tmpFullPath = join(botDir, tmpRel);

  // 已在表情包目录或 tmp 目录存在同哈希文件时直接复用，不重复调模型
  if (await stat(stickerFullPath).then(info => info.isFile(), () => false)) {
    return { savedPath: stickerRel, category: "sticker", byteLength: options.bytes.byteLength };
  }
  if (await stat(tmpFullPath).then(info => info.isFile(), () => false)) {
    return { savedPath: tmpRel, category: "tmp", byteLength: options.bytes.byteLength };
  }

  const isGroup = !options.hint?.chatType || options.hint.chatType === "group";
  const isSticker = isGroup && meta
    ? await confirmGroupImageIsSticker(options.home, options.modelId, options.bytes, meta, options.hint, options.signal)
    : false;

  const targetRel = isSticker ? stickerRel : tmpRel;
  const targetFull = isSticker ? stickerFullPath : tmpFullPath;
  await mkdir(join(botDir, isSticker ? botStickerDirectory : botTmpDirectory), { recursive: true });
  await writeAtomic(targetFull, options.bytes);
  return {
    savedPath: targetRel,
    category: isSticker ? "sticker" : "tmp",
    byteLength: options.bytes.byteLength,
  };
}

async function isCleanupDirectory(path: string): Promise<boolean> {
  try {
    const info = await lstat(path);
    // 调用方传入由真实父目录拼出的路径；tmp 本身或途中任何父目录变成链接都停止清理。
    return info.isDirectory() && !info.isSymbolicLink() && await realpath(path) === resolve(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
    throw error;
  }
}

async function pruneDirectoryOlderThan(dirPath: string, cutoffMs: number, removeSelfIfEmpty = false): Promise<boolean> {
  if (!await isCleanupDirectory(dirPath)) return false;
  const entries = await readdir(dirPath, { withFileTypes: true });
  let remaining = 0;
  for (const entry of entries) {
    if (!await isCleanupDirectory(dirPath)) return false;
    const fullPath = join(dirPath, entry.name);
    try {
      const info = await lstat(fullPath);
      if (info.isDirectory() && !info.isSymbolicLink()) {
        if (!await pruneDirectoryOlderThan(fullPath, cutoffMs, true)) remaining++;
      } else if ((info.isFile() || info.isSymbolicLink()) && info.mtimeMs <= cutoffMs) {
        // unlink 只移除这一项，即使它已变为链接也不会遍历目标；不对清理路径递归 rm。
        if (!await isCleanupDirectory(dirPath)) return false;
        await unlink(fullPath);
      } else remaining++;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  if (removeSelfIfEmpty && remaining === 0 && await isCleanupDirectory(dirPath) && (await lstat(dirPath)).mtimeMs <= cutoffMs) {
    try { await rmdir(dirPath); }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOTEMPTY") return false;
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  return remaining === 0;
}

// 24 小时滚动清理：扫描 ~/.coda/tmp、各 Coda 的 cd-<uuid>/tmp 及 qqOnebot 临时目录。
export async function cleanExpiredBotTmp(home: string, now = Date.now()): Promise<void> {
  const root = await realpath(home).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return undefined;
    throw error;
  });
  if (!root) return;
  const cutoffMs = now - tmpRetentionMs;
  const targets: string[] = [join(root, botTmpDirectory)];

  const topEntries = await readdir(root, { withFileTypes: true });
  for (const entry of topEntries) {
    if (entry.isDirectory() && isBotStoreId(entry.name)) {
      targets.push(join(root, entry.name, botTmpDirectory));
    }
  }

  try {
    const onebotDataDir = await realpath(await toolDataDirectory("qqOnebot"));
    targets.push(join(onebotDataDir, "temporary"));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") console.warn("读取 QQ 临时目录失败", error);
  }

  for (const dir of targets) {
    await pruneDirectoryOlderThan(dir, cutoffMs, false).catch(error => console.warn("清理 QQ 临时目录失败", error));
  }
}

import { Router } from "express";
import { readFile } from "@coda/file";
import { detectMimeType } from "@coda/media/assets";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { encodeTextSnapshot, textEncodings, textRevision, type TextEncoding } from "@coda/server-kit/textSnapshot";

const router = Router();

async function validateAudioResult(bytes: Buffer, extension: string, directory: string) {
  const detected = detectMimeType(bytes, "");
  const signatures: Record<string, string[]> = {
    mp3: ["audio/mpeg"], wav: ["audio/wav"], flac: ["audio/flac"], aac: ["audio/aac"],
    m4a: ["audio/mp4", "video/mp4"], ogg: ["audio/ogg"], opus: ["audio/ogg"],
  };
  if (!bytes.length || !signatures[extension]?.includes(detected)) throw Object.assign(new Error("音频结果内容与格式不符"), { status: 400 });
  await u.ffmpeg.createWorkspaceFfmpeg(directory);
  const { tools } = await u.ffmpeg.getStatus();
  if (!tools.ffprobe.path || tools.ffprobe.error) throw Object.assign(new Error("验证音频结果需要可用的 FFprobe"), { status: 503 });
  const child = Bun.spawn([tools.ffprobe.path, "-v", "error", "-protocol_whitelist", "pipe", "-show_entries", "format=format_name:stream=codec_type,codec_name", "-of", "json", "-i", "pipe:0"], {
    stdin: new Blob([new Uint8Array(bytes)]), stdout: "pipe", stderr: "ignore", timeout: 30000, windowsHide: true,
    env: Object.fromEntries(Object.entries(process.env).filter(([key]) => key.toUpperCase() !== "FFREPORT")),
  });
  const [text, status] = await Promise.all([child.stdout.text(), child.exited]);
  let result: { format?: { format_name?: string }; streams?: { codec_type?: string; codec_name?: string }[] };
  try { result = JSON.parse(text); } catch { throw Object.assign(new Error("音频结果无法解析"), { status: 400 }); }
  const formats: Record<string, string[]> = { mp3: ["mp3"], wav: ["wav"], flac: ["flac"], aac: ["aac"], m4a: ["mov"], ogg: ["ogg"], opus: ["ogg"] };
  const streams = result.streams ?? [];
  if (status !== 0 || !result.format?.format_name?.split(",").some(name => formats[extension]?.includes(name)) || !streams.length || streams.some(stream => stream.codec_type !== "audio") || (extension === "opus" && streams.some(stream => stream.codec_name !== "opus"))) {
    throw Object.assign(new Error("音频结果不包含有效的受支持音频流"), { status: 400 });
  }
}

export default router.put("/", validateFields({ directory: z.string().min(1).max(4096), path: z.string().max(4096), exclusive: z.enum(["true", "false"]).optional(), expectedRevision: z.string().regex(/^[a-f0-9]{64}$/).optional(), encoding: z.enum(textEncodings).optional(), purpose: z.literal("audioResult").optional() }, "query"), async (req, res) => {
  if (req.query.purpose === "audioResult" && (req.query.exclusive !== "true" || req.query.expectedRevision || req.query.encoding || typeof req.query.path !== "string" || !/^assets\/[0-9a-f-]{36}\/audio\.(mp3|wav|flac|aac|m4a|ogg|opus)$/.test(req.query.path))) {
    throw Object.assign(new Error("音频结果路径或写入方式无效"), { status: 400 });
  }
  if (!req.is("application/octet-stream") || (req.body !== undefined && !Buffer.isBuffer(req.body))) {
    throw Object.assign(new Error("请发送文件原始内容"), { status: 400 });
  }
  const { directory, path } = await u.workspaceFile.resolveWorkspaceFile(req, req.query.directory as string, req.query.path as string);
  u.workspaceFile.protectWorkspaceRoot(directory, path);
  const release = u.workspaceFile.lockWorkspaceFiles([path]);
  let revision: string | undefined;
  try {
    await u.workspaceLease.assertLease(directory, req.get("x-coda-lease"));
    let bytes = req.body ?? Buffer.alloc(0);
    if (req.query.purpose === "audioResult") await validateAudioResult(bytes, (req.query.path as string).split(".").at(-1)!, directory);
    if (req.query.expectedRevision) {
      const previous = await readFile(path).catch(error => {
        if (error.code === "ENOENT") throw Object.assign(new Error("文件已被删除或移动，未覆盖磁盘内容"), { status: 409, code: "ESTALE" });
        throw error;
      });
      if (textRevision(previous) !== req.query.expectedRevision) {
        throw Object.assign(new Error("文件已被其他编辑器修改，当前修改已保留，请重新载入磁盘版本或另存副本"), { status: 409, code: "ESTALE" });
      }
    }
    bytes = encodeTextSnapshot(bytes, req.query.encoding as TextEncoding | undefined);
    await u.workspaceFile.writeWorkspaceFile(path, bytes, req.query.exclusive === "true");
    if (req.query.expectedRevision) revision = textRevision(bytes);
  }
  finally { release(); }
  res.json(success(revision ? { revision } : undefined));
});

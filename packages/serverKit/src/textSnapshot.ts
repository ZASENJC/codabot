import { createHash } from "node:crypto";

export type TextEncoding = "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be";
export const textEncodings = ["utf-8", "utf-8-bom", "utf-16le", "utf-16be"] as const;

export function textRevision(bytes: Uint8Array) {
  return createHash("sha256").update(bytes).digest("hex");
}

// 按 BOM 识别编码并严格解码；非文本或无法识别的编码返回 415，原文件不变。
export function decodeTextSnapshot(bytes: Uint8Array) {
  const encoding: TextEncoding = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le"
    : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be"
      : bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? "utf-8-bom" : "utf-8";
  let text: string;
  try {
    text = new TextDecoder(encoding === "utf-8-bom" ? "utf-8" : encoding, { fatal: true }).decode(bytes);
    if (text.includes("\0")) throw new Error("binary");
  } catch {
    throw Object.assign(new Error("文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先用原编辑器转换编码后再打开，原文件未修改"), { status: 415 });
  }
  return { text, encoding, revision: textRevision(bytes) };
}

// 页面以 UTF-8 提交文本，按读取时的原编码写回。
export function encodeTextSnapshot(bytes: Buffer, encoding?: TextEncoding) {
  if (!encoding || encoding === "utf-8") return bytes;
  const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  if (encoding === "utf-8-bom") return Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(text)]);
  const encoded = Buffer.from(text, "utf16le");
  if (encoding === "utf-16be") encoded.swap16();
  return Buffer.concat([Buffer.from(encoding === "utf-16be" ? [0xfe, 0xff] : [0xff, 0xfe]), encoded]);
}

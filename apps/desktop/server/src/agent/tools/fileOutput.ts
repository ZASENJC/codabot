export const maxLines = 2000;
export const maxBytes = 50 * 1024;

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes}B`;
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)}KB`;
  return `${(bytes / 1024 ** 2).toFixed(1)}MB`;
}

export function utf8Tail(bytes: Buffer, start: number) {
  while (start < bytes.length && (bytes[start]! & 0xc0) === 0x80) start++;
  return bytes.subarray(start);
}

// 末尾的换行符不增加行数。只有终端输出的最后一行过长时允许返回半行。
export function truncate(content: string, from: "head" | "tail", lineLimit = maxLines) {
  const lines = content ? content.split("\n") : [];
  if (content.endsWith("\n")) lines.pop();
  const totalBytes = Buffer.byteLength(content);
  const result = {
    content, totalBytes, totalLines: lines.length, outputBytes: totalBytes, outputLines: lines.length,
    truncated: false, truncatedBy: null as "lines" | "bytes" | null, lastLinePartial: false,
    firstLineExceedsLimit: false, maxLines: lineLimit, maxBytes,
  };
  if (totalBytes <= maxBytes && lines.length <= lineLimit) return result;
  const kept: string[] = [];
  let size = 0;
  result.truncated = true;
  result.truncatedBy = "lines";
  for (let n = 0; n < Math.min(lines.length, lineLimit); n++) {
    const line = lines[from === "head" ? n : lines.length - 1 - n]!;
    size += Buffer.byteLength(line) + (n ? 1 : 0);
    if (size <= maxBytes) { kept.push(line); continue; }
    result.truncatedBy = "bytes";
    if (!n && from === "head") result.firstLineExceedsLimit = true;
    if (!n && from === "tail") {
      const raw = Buffer.from(line);
      kept.push(utf8Tail(raw, raw.length - maxBytes).toString());
      result.lastLinePartial = true;
    }
    break;
  }
  result.content = (from === "tail" ? kept.reverse() : kept).join("\n");
  result.outputBytes = Buffer.byteLength(result.content);
  result.outputLines = kept.length;
  return result;
}

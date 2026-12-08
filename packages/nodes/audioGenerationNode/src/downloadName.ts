// 下载文件名取用户可见的命名（歌名、分轨名或节点名），去掉桌面保存接口拒收的字符。
const invalidCharacters = /[\\/:*?"<>|\u0000-\u001f\u007f-\u009f]/g;
const reservedNames = /^(con|prn|aux|nul|com\d|lpt\d)$/i;
const mimeExtensions: Record<string, string> = {
  "audio/mpeg": ".mp3", "audio/mp3": ".mp3", "audio/wav": ".wav", "audio/x-wav": ".wav", "audio/wave": ".wav",
  "audio/ogg": ".ogg", "audio/opus": ".opus", "audio/flac": ".flac", "audio/aac": ".aac", "audio/mp4": ".m4a",
  "image/jpeg": ".jpg", "image/png": ".png", "image/webp": ".webp", "video/mp4": ".mp4",
};

function cleanName(value: string | undefined) {
  const name = Array.from((value ?? "").replace(invalidCharacters, " ").replace(/\s+/g, " ").trim()).slice(0, 80).join("");
  return name.replace(/^[.\s]+|[.\s]+$/g, "");
}

export function downloadStem(parts: (string | undefined)[], fallback: string) {
  const stem = parts.map(cleanName).filter(Boolean).join("-") || cleanName(fallback) || "音频";
  return reservedNames.test(stem) ? `${stem}_` : stem;
}

export function fileExtension(path: string, mimeType?: string) {
  return path.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0].toLowerCase() ?? mimeExtensions[mimeType?.split(";")[0].trim().toLowerCase() ?? ""] ?? "";
}

// 同名结果按卡片序号区分，与卡片上的 #1、#2 对应。
export function uniqueStems(stems: string[]) {
  return stems.map((stem, index) => stems.filter(item => item.toLowerCase() === stem.toLowerCase()).length > 1 ? `${stem}-${index + 1}` : stem);
}

const imageMimeTypes = new Set([
  "image/png",
  "image/jpeg",
  "image/jpg",
  "image/gif",
  "image/webp",
  "image/bmp",
  "image/heic",
  "image/heif",
  "image/avif",
]);

const imageExtensions = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "bmp",
  "heic",
  "heif",
  "avif",
]);

const textMimeTypes = new Set([
  "application/json",
  "application/xml",
  "application/yaml",
  "application/x-yaml",
  "application/toml",
  "application/javascript",
  "application/typescript",
  "application/markdown",
  "application/x-ndjson",
]);

const textExtensions = new Set([
  "txt",
  "md",
  "markdown",
  "json",
  "jsonl",
  "yaml",
  "yml",
  "toml",
  "xml",
  "csv",
  "tsv",
  "log",
  "ini",
  "conf",
  "env",
  "js",
  "mjs",
  "cjs",
  "ts",
  "tsx",
  "jsx",
  "vue",
  "html",
  "htm",
  "css",
  "scss",
  "rs",
  "py",
  "go",
  "swift",
  "java",
  "kt",
  "c",
  "h",
  "cpp",
  "hpp",
  "sh",
  "zsh",
  "bash",
  "sql",
]);

const mimeToExt = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/jpg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
  "image/bmp": "bmp",
  "image/heic": "heic",
  "image/heif": "heif",
  "image/avif": "avif",
  "application/pdf": "pdf",
  "text/plain": "txt",
  "text/markdown": "md",
  "text/csv": "csv",
  "application/json": "json",
  "audio/mpeg": "mp3",
  "audio/wav": "wav",
  "audio/mp4": "m4a",
  "audio/ogg": "ogg",
  "video/mp4": "mp4",
  "video/quicktime": "mov",
  "video/webm": "webm",
};

function normalizeMime(mimeType) {
  if (typeof mimeType !== "string") return "";
  return mimeType.split(";")[0].trim().toLowerCase();
}

function extractRawExt(name) {
  if (typeof name !== "string") return "";
  const base = name.split(/[\\/]/).pop() || "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

function toSafeHttpUrl(raw) {
  if (typeof raw !== "string" || !raw) return null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol === "https:" || parsed.protocol === "http:") {
      return parsed.href;
    }
  } catch {
    return null;
  }
  return null;
}

function trimTrailingUrlPunctuation(rawUrl) {
  let url = rawUrl;
  let suffix = "";
  while (url.length > 0) {
    const last = url[url.length - 1];
    if (".,;:!?".includes(last)) {
      suffix = last + suffix;
      url = url.slice(0, -1);
      continue;
    }
    if (last === ")") {
      const openCount = (url.match(/\(/g) || []).length;
      const closeCount = (url.match(/\)/g) || []).length;
      if (closeCount > openCount) {
        suffix = last + suffix;
        url = url.slice(0, -1);
        continue;
      }
    }
    break;
  }
  return { url, suffix };
}

function appendLinkOrText(doc, parent, label, rawUrl) {
  const safeHref = toSafeHttpUrl(rawUrl);
  if (!safeHref) {
    parent.appendChild(doc.createTextNode(label));
    return;
  }
  const anchor = doc.createElement("a");
  anchor.href = safeHref;
  anchor.target = "_blank";
  anchor.rel = "noopener noreferrer";
  anchor.textContent = label;
  parent.appendChild(anchor);
}

function appendInlineNodes(doc, parent, line) {
  const tokenPattern = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>()]+(?:\([^\s<>()]*\)[^\s<>()]*)*)/g;
  let cursor = 0;
  let match = tokenPattern.exec(line);
  while (match !== null) {
    if (match.index > cursor) {
      parent.appendChild(doc.createTextNode(line.slice(cursor, match.index)));
    }
    if (match[1] !== undefined) {
      const codeEl = doc.createElement("code");
      codeEl.textContent = match[1];
      parent.appendChild(codeEl);
    } else if (match[2] !== undefined) {
      const strongEl = doc.createElement("strong");
      strongEl.textContent = match[2];
      parent.appendChild(strongEl);
    } else if (match[3] !== undefined && match[4] !== undefined) {
      appendLinkOrText(doc, parent, match[3], match[4]);
    } else if (match[5] !== undefined) {
      const { url, suffix } = trimTrailingUrlPunctuation(match[5]);
      appendLinkOrText(doc, parent, url, url);
      if (suffix) {
        parent.appendChild(doc.createTextNode(suffix));
      }
    }
    cursor = match.index + match[0].length;
    match = tokenPattern.exec(line);
  }
  if (cursor < line.length) {
    parent.appendChild(doc.createTextNode(line.slice(cursor)));
  }
}

function appendTextParagraphs(doc, fragment, chunk) {
  const paragraphs = chunk.split(/\n\s*\n/);
  for (const rawParagraph of paragraphs) {
    const trimmed = rawParagraph.replace(/^\n+|\n+$/g, "");
    if (!trimmed) continue;
    const p = doc.createElement("p");
    const lines = trimmed.split("\n");
    for (let i = 0; i < lines.length; i += 1) {
      if (i > 0) {
        p.appendChild(doc.createElement("br"));
      }
      appendInlineNodes(doc, p, lines[i]);
    }
    fragment.appendChild(p);
  }
}

export function renderSafeMarkdown(doc = document, text = "") {
  const targetDoc = doc || document;
  const fragment = targetDoc.createDocumentFragment();
  if (typeof text !== "string" || !text) {
    return fragment;
  }

  const normalized = text.replace(/\r\n?/g, "\n");
  const lines = normalized.split("\n");
  let textBuffer = [];
  let codeBuffer = [];
  let inCodeBlock = false;

  const flushText = () => {
    if (textBuffer.length === 0) return;
    appendTextParagraphs(targetDoc, fragment, textBuffer.join("\n"));
    textBuffer = [];
  };

  const flushCode = () => {
    const pre = targetDoc.createElement("pre");
    pre.className = "codeBlock";
    const code = targetDoc.createElement("code");
    code.textContent = codeBuffer.join("\n");
    pre.appendChild(code);
    fragment.appendChild(pre);
    codeBuffer = [];
  };

  for (const line of lines) {
    if (!inCodeBlock && /^```/.test(line.trimStart())) {
      flushText();
      inCodeBlock = true;
      continue;
    }
    if (inCodeBlock && /^```\s*$/.test(line.trim())) {
      flushCode();
      inCodeBlock = false;
      continue;
    }
    if (inCodeBlock) {
      codeBuffer.push(line);
    } else {
      textBuffer.push(line);
    }
  }

  if (inCodeBlock) {
    flushCode();
  } else {
    flushText();
  }

  return fragment;
}

export function formatRelativeTime(ms) {
  const timestamp = ms instanceof Date ? ms.getTime() : typeof ms === "string" ? Date.parse(ms) : Number(ms);
  if (!Number.isFinite(timestamp)) return "";
  const diffSec = Math.floor((Date.now() - timestamp) / 1000);
  if (diffSec < 60) return "刚刚";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour} 小时前`;
  const diffDay = Math.floor(diffHour / 24);
  if (diffDay < 7) return `${diffDay} 天前`;
  const date = new Date(timestamp);
  const now = new Date();
  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1}月${date.getDate()}日`;
  }
  return `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()}`;
}

export function formatByteSize(bytes) {
  const num = Number(bytes);
  if (!Number.isFinite(num) || num <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = num;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  return idx === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[idx]}`;
}

export function isImageAttachment(mimeType, name) {
  const mime = normalizeMime(mimeType);
  if (mime && imageMimeTypes.has(mime)) return true;
  const ext = extractRawExt(name);
  return ext !== "" && imageExtensions.has(ext);
}

export function isTextPreviewable(mimeType, name) {
  const mime = normalizeMime(mimeType);
  if (mime) {
    if (mime.startsWith("text/")) return true;
    if (textMimeTypes.has(mime)) return true;
  }
  const ext = extractRawExt(name);
  return ext !== "" && textExtensions.has(ext);
}

export function sanitizeExt(name, mimeType) {
  const rawExt = extractRawExt(name).replace(/[^a-z0-9]/g, "").slice(0, 10);
  if (rawExt) return rawExt;
  const mime = normalizeMime(mimeType);
  if (mime && mimeToExt[mime]) return mimeToExt[mime];
  return "bin";
}

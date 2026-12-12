// 确定性 NFKC + 中日韩 UTF-16 二元组切分，保持 D1 与本地 rusqlite FTS5 检索语义一致。

import type { D1Database } from "./workerTypes";

function isCjkCodeUnit(code: number): boolean {
  return (
    (code >= 0x3040 && code <= 0x30ff) ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xac00 && code <= 0xd7af)
  );
}

function isWordCodeUnit(code: number): boolean {
  return (
    (code >= 0x30 && code <= 0x39) ||
    (code >= 0x41 && code <= 0x5a) ||
    (code >= 0x61 && code <= 0x7a) ||
    code === 0x5f
  );
}

export function tokenizeForFts(input: string): string {
  if (!input) return "";
  const text = input.normalize("NFKC");
  const tokens: string[] = [];
  let i = 0;

  while (i < text.length) {
    const code = text.charCodeAt(i);
    if (isCjkCodeUnit(code)) {
      let end = i + 1;
      while (end < text.length && isCjkCodeUnit(text.charCodeAt(end))) {
        end += 1;
      }
      const run = text.slice(i, end);
      if (run.length === 1) {
        tokens.push(run);
      } else {
        for (let j = 0; j < run.length - 1; j += 1) {
          tokens.push(run.slice(j, j + 2));
        }
      }
      i = end;
      continue;
    }

    if (isWordCodeUnit(code)) {
      let end = i + 1;
      while (end < text.length && isWordCodeUnit(text.charCodeAt(end))) {
        end += 1;
      }
      tokens.push(text.slice(i, end).toLowerCase());
      i = end;
      continue;
    }

    i += 1;
  }

  return tokens.join(" ");
}

export function buildFtsMatchQuery(query: string): string | null {
  const tokenized = tokenizeForFts(query);
  if (!tokenized) return null;
  const parts = tokenized
    .split(/\s+/)
    .map(part => part.trim())
    .filter(Boolean);
  if (parts.length === 0) return null;
  const unique: string[] = [];
  const seen = new Set<string>();
  for (const part of parts) {
    if (!seen.has(part)) {
      seen.add(part);
      unique.push(`"${part.replace(/"/g, '""')}"`);
    }
    if (unique.length >= 24) break;
  }
  return unique.join(" AND ");
}

export function extractMetaText(metaJson: string): string {
  if (!metaJson) return "";
  try {
    const parsed = JSON.parse(metaJson) as Record<string, unknown>;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return "";
    const parts: string[] = [];
    for (const key of ["serviceName", "environment", "severity", "category", "maintainer", "source"]) {
      const value = parsed[key];
      if (typeof value === "string" && value.trim()) {
        parts.push(value.trim());
      }
    }
    if (Array.isArray(parsed.tags)) {
      for (const tag of parsed.tags) {
        if (typeof tag === "string" && tag.trim()) {
          parts.push(tag.trim());
        }
      }
    }
    return parts.join(" ");
  } catch {
    return "";
  }
}

export function documentFtsStatements(
  db: D1Database,
  doc: { id: string; spaceId: string; docType: string; title: string; contentMd: string; metaJson: string; deletedAt?: number | null },
  expectedRevision: number,
  revId?: string,
) {
  const deletion = doc.deletedAt == null ? "IS NULL" : "IS NOT NULL";
  let condition = `EXISTS (SELECT 1 FROM documents WHERE id = ? AND revision = ? AND deletedAt ${deletion})`;
  const check = [doc.id, expectedRevision];
  if (revId) {
    condition += " AND EXISTS (SELECT 1 FROM docRevisions WHERE id = ? AND docId = ?)";
    check.push(revId, doc.id);
  }
  const remove = db.prepare(`DELETE FROM documentsFts WHERE docId = ? AND ${condition}`).bind(doc.id, ...check);
  if (doc.deletedAt != null) return [remove];
  return [
    remove,
    db.prepare(`INSERT INTO documentsFts (docId, spaceId, docType, title, contentMd, metaText)
      SELECT ?, ?, ?, ?, ?, ? WHERE ${condition}`)
      .bind(doc.id, doc.spaceId, doc.docType, tokenizeForFts(doc.title), tokenizeForFts(doc.contentMd), tokenizeForFts(extractMetaText(doc.metaJson)), ...check),
  ];
}

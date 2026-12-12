import { displayModelId } from "@coda/contracts/customModel";
import type { RoundtableSeatMeta } from "./api";
import type { ScienceModelOption } from "./host";

const legacyUuidSuffixPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function resolveScienceModel(modelId: string, byId: Map<string, ScienceModelOption>, models: readonly ScienceModelOption[]) {
  const exact = byId.get(modelId);
  if (exact) return exact;
  if (!modelId || modelId.startsWith("custom:")) return undefined;
  const at = modelId.lastIndexOf("@");
  if (at <= 0 || at === modelId.length - 1 || !legacyUuidSuffixPattern.test(modelId.slice(at + 1))) return undefined;
  const base = modelId.slice(0, at);
  return models.find(item => !item.customProviderId && item.isPrimary === true && (item.upstreamModelId === base || item.id === base))
    ?? models.find(item => !item.customProviderId && item.id === base);
}

// 站点同一模型在多个可用分组时各列一条（主分组沿用原模型 ID，其余分组各占一个 ID），名称相同；
// 同名条目另给出所在分组以便区分，其余照旧只显示名称；列表里找不到的模型按模型 ID 显示（自定义供应商去掉前缀）。
export function createModelLabeler(models: readonly ScienceModelOption[]) {
  const labelCounts = new Map<string, number>();
  for (const model of models) labelCounts.set(model.label, (labelCounts.get(model.label) ?? 0) + 1);
  const byId = new Map(models.map(model => [model.id, model]));
  const groupOf = (model: ScienceModelOption) => {
    const group = model.group?.trim() ? (model.category?.trim() || model.group.trim()) : "";
    return group && (labelCounts.get(model.label) ?? 0) > 1 ? group : "";
  };
  const describe = (modelId: string) => {
    const model = resolveScienceModel(modelId, byId, models);
    return model
      ? { known: true, name: model.label, group: groupOf(model) }
      : { known: false, name: displayModelId(modelId), group: "" };
  };
  const labelOf = (modelId: string) => {
    const { name, group } = describe(modelId);
    return group ? `${name} · ${group}` : name;
  };
  return { groupOf, describe, labelOf };
}

export function shortenDirectoryPath(directory: string): string {
  const normalized = directory.replaceAll("\\", "/").replace(/\/+$/, "");
  if (!normalized) return "";
  const homeMatch = /^(?:\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\/Users\/[^/]+)(\/.*)?$/.exec(normalized);
  const compact = homeMatch ? `~${homeMatch[1] || ""}` : normalized;
  const parts = compact.split("/").filter(Boolean);
  if (parts.length <= 3) return compact;
  return `${parts[0]}/…/${parts.slice(-2).join("/")}`;
}

export function formatScienceTime(value: number | string | undefined): string {
  if (value === undefined || value === null || value === "") return "";
  const time = typeof value === "number" ? value : Date.parse(value);
  if (!Number.isFinite(time)) return String(value);
  const diffMs = Date.now() - time;
  if (diffMs >= 0 && diffMs < 60_000) return "刚刚";
  if (diffMs >= 0 && diffMs < 3_600_000) return `${Math.floor(diffMs / 60_000)} 分钟前`;
  if (diffMs >= 0 && diffMs < 86_400_000) return `${Math.floor(diffMs / 3_600_000)} 小时前`;
  const date = new Date(time);
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  const hour = String(date.getHours()).padStart(2, "0");
  const minute = String(date.getMinutes()).padStart(2, "0");
  return `${year}-${month}-${day} ${hour}:${minute}`;
}

export type ParsedFrontmatter = {
  title?: string;
  createdAt?: string;
  sourceSessionId?: string;
  sourceEntryId?: string;
  voteSummary?: string;
  seats?: RoundtableSeatMeta[];
  citedPapers: string[];
};

function stripQuotes(text: string): string {
  const trimmed = text.trim();
  if ((trimmed.startsWith("\"") && trimmed.endsWith("\"")) || (trimmed.startsWith("'") && trimmed.endsWith("'"))) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function parseInlineArray(raw: string): string[] {
  const inner = raw.trim().replace(/^\[/, "").replace(/\]$/, "").trim();
  if (!inner) return [];
  return inner.split(",").map(item => stripQuotes(item)).filter(Boolean);
}

export function splitRawFrontmatter(markdown: string): { prefix: string; body: string } {
  const match = /^---\r?\n[\s\S]*?\r?\n---\r?\n*/.exec(markdown);
  if (!match) return { prefix: "", body: markdown };
  return {
    prefix: match[0],
    body: markdown.slice(match[0].length),
  };
}

export function parseMarkdownFrontmatter(markdown: string): { frontmatter: ParsedFrontmatter | null; body: string } {
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(markdown);
  if (!match) return { frontmatter: null, body: markdown };

  const yamlText = match[1] ?? "";
  const body = match[2] ?? "";
  const frontmatter: ParsedFrontmatter = { citedPapers: [] };
  const lines = yamlText.split(/\r?\n/);
  let currentArrayKey: "citedPapers" | "seats" | null = null;

  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;

    if (trimmed.startsWith("- ") && currentArrayKey) {
      const itemVal = trimmed.slice(2).trim();
      if (currentArrayKey === "citedPapers") {
        const clean = stripQuotes(itemVal);
        if (clean) frontmatter.citedPapers.push(clean);
      } else if (currentArrayKey === "seats") {
        // 支持 "- roleName (modelId)" 或 "- modelId"
        const roleMatch = /^(.+?)\s*\(([^)]+)\)$/.exec(stripQuotes(itemVal));
        if (roleMatch) {
          frontmatter.seats ??= [];
          frontmatter.seats.push({ roleName: roleMatch[1]!.trim(), modelId: roleMatch[2]!.trim() });
        } else {
          const clean = stripQuotes(itemVal);
          if (clean) {
            frontmatter.seats ??= [];
            frontmatter.seats.push({ roleName: clean, modelId: clean });
          }
        }
      }
      continue;
    }

    const kv = /^([A-Za-z0-9_]+)\s*:\s*(.*)$/.exec(trimmed);
    if (!kv) {
      currentArrayKey = null;
      continue;
    }
    const key = kv[1]!;
    const rawVal = kv[2]!.trim();
    currentArrayKey = null;

    if (key === "title") frontmatter.title = stripQuotes(rawVal);
    else if (key === "createdAt") frontmatter.createdAt = stripQuotes(rawVal);
    else if (key === "sourceSessionId") frontmatter.sourceSessionId = stripQuotes(rawVal);
    else if (key === "sourceEntryId") frontmatter.sourceEntryId = stripQuotes(rawVal);
    else if (key === "voteSummary") frontmatter.voteSummary = stripQuotes(rawVal);
    else if (key === "citedPapers" || key === "paperSlugs") {
      if (rawVal.startsWith("[")) frontmatter.citedPapers.push(...parseInlineArray(rawVal));
      else if (!rawVal) currentArrayKey = "citedPapers";
      else frontmatter.citedPapers.push(stripQuotes(rawVal));
    } else if (key === "seats") {
      if (rawVal.startsWith("[")) {
        frontmatter.seats = parseInlineArray(rawVal).map(item => {
          const roleMatch = /^(.+?)\s*\(([^)]+)\)$/.exec(item);
          return roleMatch ? { roleName: roleMatch[1]!.trim(), modelId: roleMatch[2]!.trim() } : { roleName: item, modelId: item };
        });
      } else if (!rawVal) {
        currentArrayKey = "seats";
      }
    }
  }

  frontmatter.citedPapers = [...new Set(frontmatter.citedPapers)];
  return { frontmatter, body };
}

export type PaperPageChunk = {
  page: number;
  content: string;
};

export function parsePaperPages(markdown: string): PaperPageChunk[] {
  if (!markdown.trim()) return [];
  const anchorRegex = /<!--\s*page\s*:\s*(\d+)\s*-->/gi;
  const matches = [...markdown.matchAll(anchorRegex)];
  if (!matches.length) {
    return [{ page: 1, content: markdown }];
  }

  const chunks: PaperPageChunk[] = [];
  const firstIndex = matches[0]!.index ?? 0;
  if (firstIndex > 0) {
    const prefix = markdown.slice(0, firstIndex).trim();
    if (prefix) chunks.push({ page: 1, content: prefix });
  }

  for (let i = 0; i < matches.length; i++) {
    const current = matches[i]!;
    const page = Number.parseInt(current[1]!, 10) || i + 1;
    const start = (current.index ?? 0) + current[0].length;
    const end = i + 1 < matches.length ? (matches[i + 1]!.index ?? markdown.length) : markdown.length;
    const slice = markdown.slice(start, end).trim();
    const existing = chunks.find(item => item.page === page);
    if (existing) {
      existing.content = [existing.content, slice].filter(Boolean).join("\n\n");
    } else {
      chunks.push({ page, content: slice });
    }
  }
  return chunks;
}

export function sanitizeFolderSlug(title: string): string {
  const cleaned = title
    .trim()
    .replace(/[\\/:*?"<>|\u0000-\u001f]/g, "-")
    .replace(/\s+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "");
  return cleaned.slice(0, 48) || "paperWorkspace";
}

export function stripPathQuotes(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

export function joinWorkspacePath(base: string, child: string): string {
  const cleaned = stripPathQuotes(base);
  if (!cleaned) return "";
  const isWindowsOrUnc =
    cleaned.startsWith("\\\\") ||
    cleaned.startsWith("//") ||
    /^[a-zA-Z]:[\\/]/.test(cleaned) ||
    (cleaned.includes("\\") && !cleaned.includes("/"));
  if (!isWindowsOrUnc) {
    const trimmed = cleaned.replace(/[\\/]+$/, "");
    return `${trimmed}/${child}`;
  }
  const normalized = cleaned.replaceAll("/", "\\").replace(/\\+$/, "");
  return `${normalized}\\${child}`;
}

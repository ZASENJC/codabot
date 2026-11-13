import { parseCustomModelKey } from "@coda/contracts/customModel";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";

export interface SearchableModel {
  modelId: string;
  label: string;
  providerLabel?: string;
  category?: string;
  vendor?: string;
  group?: string;
  groups?: string[];
  toolCalls?: boolean;
  reasoningLevels?: ThinkingLevel[];
}

export interface TextHighlightPart {
  text: string;
  matched: boolean;
}

const aliasKeywords = new Map<string, readonly string[]>([
  ["ds", ["deepseek"]],
  ["深度求索", ["deepseek"]],
  ["千问", ["qwen"]],
  ["通义", ["qwen"]],
  ["通义千问", ["qwen"]],
  ["豆包", ["doubao", "seed"]],
  ["智谱", ["glm", "zhipu", "chatglm"]],
  ["月之暗面", ["kimi", "moonshot"]],
  ["克劳德", ["claude", "anthropic"]],
  ["谷歌", ["gemini", "google"]],
  ["马斯克", ["grok", "xai"]],
]);

const thinkingQueryTerms = new Set(["思考", "推理", "深度思考", "thinking", "reason", "reasoning"]);
const toolQueryTerms = new Set(["工具", "函数", "tool", "tools"]);

function stripModelIdPrefix(modelId: string): string {
  return parseCustomModelKey(modelId)?.modelId ?? modelId;
}

function compactTerm(value: string): string {
  return value.toLowerCase().replace(/[\s\-_./:()[\]]+/g, "");
}

function splitWords(value: string): string[] {
  return value
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/([a-zA-Z])(\d)/g, "$1 $2")
    .replace(/(\d)([a-zA-Z])/g, "$1 $2")
    .toLowerCase()
    .split(/[\s\-_./:()[\]]+/)
    .filter(Boolean);
}

function buildAcronym(words: readonly string[]): string {
  return words.map(word => word[0] ?? "").join("");
}

function matchSubsequenceIndices(source: string, query: string): number[] | undefined {
  if (query.length < 2 || query.length > source.length) return undefined;
  const lowerSource = source.toLowerCase();
  const lowerQuery = query.toLowerCase();
  const indices: number[] = [];
  let cursor = 0;
  for (let index = 0; index < lowerQuery.length; index += 1) {
    const ch = lowerQuery[index]!;
    const found = lowerSource.indexOf(ch, cursor);
    if (found === -1) return undefined;
    indices.push(found);
    cursor = found + 1;
  }
  const span = indices[indices.length - 1]! - indices[0]! + 1;
  if (span > lowerQuery.length * 3 + 4) return undefined;
  return indices;
}

function scoreSingleToken(model: SearchableModel, groupLabel: string, token: string): number {
  const lowerLabel = model.label.toLowerCase();
  const bareId = stripModelIdPrefix(model.modelId);
  const lowerBareId = bareId.toLowerCase();
  const lowerFullId = model.modelId.toLowerCase();

  if (lowerLabel === token) return 120;
  if (lowerBareId === token || lowerFullId === token) return 115;
  if (lowerLabel.startsWith(token)) return 102 - Math.min(10, (lowerLabel.length - token.length) * 0.25);
  if (lowerBareId.startsWith(token)) return 96 - Math.min(10, (lowerBareId.length - token.length) * 0.25);

  const labelWords = splitWords(model.label);
  const idWords = splitWords(bareId);
  if (labelWords.some(word => word === token)) return 90;
  if (labelWords.some(word => word.startsWith(token))) return 85;
  if (idWords.some(word => word === token || word.startsWith(token))) return 82;

  const compactToken = compactTerm(token);
  const compactLabel = compactTerm(model.label);
  const compactBareId = compactTerm(bareId);
  if (compactToken.length >= 2) {
    if (compactLabel.startsWith(compactToken) || compactBareId.startsWith(compactToken)) return 80;
  }

  const labelIdx = lowerLabel.indexOf(token);
  if (labelIdx !== -1) return 74 - Math.min(8, labelIdx * 0.2);
  const idIdx = lowerBareId.indexOf(token);
  if (idIdx !== -1) return 68 - Math.min(8, idIdx * 0.2);
  if (lowerFullId.includes(token)) return 62;

  if (compactToken.length >= 2 && (compactLabel.includes(compactToken) || compactBareId.includes(compactToken))) {
    return 65;
  }

  const metaFields = [
    groupLabel,
    model.providerLabel ?? "",
    model.category ?? "",
    model.vendor ?? "",
    model.group ?? "",
    ...(model.groups ?? []),
  ].map(item => item.toLowerCase()).filter(Boolean);
  if (metaFields.some(field => field === token || field.startsWith(token))) return 58;
  if (metaFields.some(field => field.includes(token))) return 52;

  const expanded = aliasKeywords.get(token);
  if (expanded?.some(alias => lowerLabel.includes(alias) || lowerBareId.includes(alias) || metaFields.some(field => field.includes(alias)))) {
    return 54;
  }

  if (thinkingQueryTerms.has(token) && model.reasoningLevels?.some(level => level !== "off")) {
    return 50;
  }
  if (toolQueryTerms.has(token) && model.toolCalls) {
    return 48;
  }

  if (compactToken.length >= 2) {
    const labelAcronym = buildAcronym(labelWords);
    const idAcronym = buildAcronym(idWords);
    if (labelAcronym.startsWith(compactToken) || idAcronym.startsWith(compactToken)) return 46;
    if (labelAcronym.includes(compactToken) || idAcronym.includes(compactToken)) return 42;
    if (matchSubsequenceIndices(model.label, compactToken) || matchSubsequenceIndices(bareId, compactToken)) {
      return 32;
    }
  }

  return 0;
}

export function scoreModelMatch(model: SearchableModel, groupLabel: string, rawQuery: string): number {
  const query = rawQuery.trim().toLowerCase();
  if (!query) return 1;
  const tokens = query.split(/\s+/).filter(Boolean);
  if (!tokens.length) return 1;
  let total = 0;
  for (const token of tokens) {
    const score = scoreSingleToken(model, groupLabel, token);
    if (score <= 0) return 0;
    total += score;
  }
  return total;
}

export function filterAndRankModels<T extends SearchableModel>(
  groups: readonly { id: string; label: string; models: readonly T[] }[],
  rawQuery: string,
): { model: T; groupLabel: string; score: number }[] {
  const query = rawQuery.trim();
  if (!query) {
    return groups.flatMap(group => group.models.map(model => ({ model, groupLabel: group.label, score: 1 })));
  }
  const scored: { model: T; groupLabel: string; score: number; order: number }[] = [];
  let order = 0;
  for (const group of groups) {
    for (const model of group.models) {
      const score = scoreModelMatch(model, group.label, query);
      if (score > 0) scored.push({ model, groupLabel: group.label, score, order });
      order += 1;
    }
  }
  scored.sort((left, right) => right.score - left.score || left.order - right.order);
  return scored.map(({ model, groupLabel, score }) => ({ model, groupLabel, score }));
}

function markCompactMatch(text: string, token: string, mask: boolean[]): boolean {
  const compactIndices: number[] = [];
  let compactChars = "";
  for (let index = 0; index < text.length; index += 1) {
    const ch = text[index]!;
    if (/[\s\-_./:()[\]]/.test(ch)) continue;
    compactIndices.push(index);
    compactChars += ch.toLowerCase();
  }
  const compactToken = compactTerm(token);
  if (!compactToken) return false;
  const start = compactChars.indexOf(compactToken);
  if (start === -1) return false;
  for (let offset = 0; offset < compactToken.length; offset += 1) {
    const rawIdx = compactIndices[start + offset];
    if (rawIdx !== undefined) mask[rawIdx] = true;
  }
  return true;
}

export function highlightModelText(text: string, rawQuery: string): TextHighlightPart[] {
  const query = rawQuery.trim().toLowerCase();
  if (!query || !text) return [{ text, matched: false }];
  const tokens = query.split(/\s+/).filter(Boolean);
  const lowerText = text.toLowerCase();
  const mask = Array.from({ length: text.length }, () => false);

  for (const token of tokens) {
    const candidates = [token, ...(aliasKeywords.get(token) ?? [])];
    let hit = false;
    for (const term of candidates) {
      let from = 0;
      while (from < lowerText.length) {
        const found = lowerText.indexOf(term, from);
        if (found === -1) break;
        for (let offset = 0; offset < term.length; offset += 1) mask[found + offset] = true;
        hit = true;
        from = found + term.length;
      }
      if (hit) break;
    }
    if (!hit && markCompactMatch(text, token, mask)) hit = true;
    if (!hit) {
      const subseq = matchSubsequenceIndices(text, compactTerm(token));
      if (subseq) {
        for (const idx of subseq) mask[idx] = true;
      }
    }
  }

  const parts: TextHighlightPart[] = [];
  let start = 0;
  while (start < text.length) {
    const matched = mask[start]!;
    let end = start + 1;
    while (end < text.length && mask[end] === matched) end += 1;
    parts.push({ text: text.slice(start, end), matched });
    start = end;
  }
  return parts;
}

export function suggestModelCompletion(rawQuery: string, topModel?: Pick<SearchableModel, "label" | "modelId">): string {
  if (!topModel || !rawQuery || /^\s|\s$/.test(rawQuery)) return "";
  const lowerQuery = rawQuery.toLowerCase();
  if (topModel.label.toLowerCase().startsWith(lowerQuery) && topModel.label.length > rawQuery.length) {
    return topModel.label.slice(rawQuery.length);
  }
  const bareId = stripModelIdPrefix(topModel.modelId);
  if (bareId.toLowerCase().startsWith(lowerQuery) && bareId.length > rawQuery.length) {
    return bareId.slice(rawQuery.length);
  }
  return "";
}

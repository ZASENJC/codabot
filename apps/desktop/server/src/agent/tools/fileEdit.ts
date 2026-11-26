import { access, constants, readFile } from "@coda/file";
import type { ToolSdk } from "@coda/tools-scaffold/runtime";
import { createTwoFilesPatch, diffLines, FILE_HEADERS_ONLY } from "diff";
import { editDefinition } from "./fileDefinitions";
import { checkAbort, filePath, mutateFile, writeFileSnapshot } from "./filePaths";

type Change = { oldText: string; newText: string };
type Match = { id: number; start: number; end: number; replacement: string };
const lf = (text: string) => text.replace(/\r\n?/g, "\n");
const folded = (text: string) => text.normalize("NFKC").split("\n").map(line => line.trimEnd()).join("\n")
  .replace(/[‘’‚‛]/g, "'").replace(/[“”„‟]/g, '"').replace(/[‐‑‒–—―−]/g, "-").replace(/[  -   　]/g, " ");
const linesWithEndings = (text: string) => text.match(/[^\n]*\n|[^\n]+/g) ?? [];

function isChange(value: unknown): value is Change {
  return !!value && typeof value === "object" && !Array.isArray(value) && "oldText" in value && typeof value.oldText === "string"
    && "newText" in value && typeof value.newText === "string";
}
function prepareArguments(value: unknown) {
  if (!value || typeof value !== "object") return value;
  const { oldText, newText, edits, ...other } = value as Record<string, unknown>;
  let parsed = edits;
  if (typeof edits === "string") {
    try { parsed = JSON.parse(edits); } catch { /* 保留输入，交给工具参数校验。 */ }
  }
  const batch = Array.isArray(parsed) ? parsed : isChange(parsed) ? [parsed] : edits;
  return typeof oldText === "string" && typeof newText === "string"
    ? { ...other, edits: [...(Array.isArray(batch) ? batch : []), { oldText, newText }] }
    : batch === edits ? value : { ...value, edits: batch };
}

function findChanges(base: string, edits: Change[], path: string) {
  const fuzzy = folded(base);
  const single = edits.length === 1;
  const empty = edits.findIndex(edit => !edit.oldText.length);
  if (empty !== -1) throw new Error(`${single ? "" : `edits[${empty}].`}oldText must not be empty in ${path}.`);
  const useFuzzy = edits.some(e => !base.includes(e.oldText) && fuzzy.includes(folded(e.oldText)));
  const source = useFuzzy ? fuzzy : base;
  const matches = edits.map(({ oldText, newText }, id) => {
    const key = source.includes(oldText) ? oldText : folded(oldText);
    const start = source.indexOf(key);
    if (start < 0) throw new Error(single
      ? `Could not find the exact text in ${path}. The old text must match exactly including all whitespace and newlines.`
      : `Could not find edits[${id}] in ${path}. The oldText must match exactly including all whitespace and newlines.`);
    const count = fuzzy.split(folded(oldText)).length - 1;
    if (count > 1) throw new Error(single
      ? `Found ${count} occurrences of the text in ${path}. The text must be unique. Please provide more context to make it unique.`
      : `Found ${count} occurrences of edits[${id}] in ${path}. Each oldText must be unique. Please provide more context to make it unique.`);
    return { id, start, end: start + key.length, replacement: newText };
  }).sort((a, b) => a.start - b.start);
  for (const [index, match] of matches.entries()) {
    const prior = matches[index - 1];
    if (prior && prior.end > match.start) throw new Error(`edits[${prior.id}] and edits[${match.id}] overlap in ${path}. Merge them into one edit or target disjoint regions.`);
  }
  return { source, matches, useFuzzy };
}

function substitute(source: string, matches: Match[], start = 0, end = source.length) {
  let cursor = start, text = "";
  for (const match of matches) {
    text += source.slice(cursor, match.start) + match.replacement;
    cursor = match.end;
  }
  return text + source.slice(cursor, end);
}

// 模糊匹配只重写被命中的整行，其余行保留原来的 Unicode 字符和行尾空格。
function applyChanges(base: string, edits: Change[], path: string) {
  const { source, matches, useFuzzy } = findChanges(base, edits.map(e => ({ oldText: lf(e.oldText), newText: lf(e.newText) })), path);
  if (!useFuzzy) return substitute(base, matches);
  const original = linesWithEndings(base), normalized = linesWithEndings(source);
  if (original.length !== normalized.length) throw new Error("Cannot preserve unchanged lines because the base content has a different line count.");
  let i = 0, offset = 0, matchIndex = 0, text = "";
  while (i < original.length) {
    const start = offset;
    offset += normalized[i]!.length;
    const first = matchIndex;
    while (matchIndex < matches.length && matches[matchIndex]!.start < offset) {
      const match = matches[matchIndex++]!;
      while (offset < match.end && i + 1 < original.length) offset += normalized[++i]!.length;
    }
    text += first === matchIndex ? original[i] : substitute(source, matches.slice(first, matchIndex), start, offset);
    i++;
  }
  if (matchIndex !== matches.length) throw new Error("Replacement range is outside the base content.");
  return text;
}

function diffDetails(path: string, before: string, after: string) {
  const width = String(Math.max(before.split("\n").length, after.split("\n").length)).length;
  const parts = diffLines(before, after);
  let oldLine = 1, newLine = 1, firstChangedLine: number | undefined;
  const rows: string[] = [];
  for (const [i, part] of parts.entries()) {
    const lines = linesWithEndings(part.value);
    if (part.added || part.removed) firstChangedLine ??= newLine;
    let skipped = false;
    for (const [n, line] of lines.entries()) {
      const visible = part.added || part.removed || (i > 0 && n < 4) || (i + 1 < parts.length && n >= lines.length - 4);
      if (visible) {
        const mark = part.added ? "+" : part.removed ? "-" : " ";
        rows.push(`${mark}${String(part.added ? newLine : oldLine).padStart(width)} ${line.replace(/\n$/, "")}`);
      } else if (!skipped) { rows.push(`${" ".repeat(width + 1)} ...`); skipped = true; }
      if (!part.added) oldLine++;
      if (!part.removed) newLine++;
    }
  }
  const patch = createTwoFilesPatch(path, path, before, after, undefined, undefined, { context: 4, headerOptions: FILE_HEADERS_ONLY });
  return { diff: rows.join("\n"), patch, firstChangedLine };
}

export const createEditToolDefinition: ToolSdk["createEditToolDefinition"] = (cwd, options) => ({
  ...editDefinition, prepareArguments,
  async execute(_id, { path, edits }: { path: string; edits: Change[] }, signal, _update, ctx) {
    if (!Array.isArray(edits) || !edits.length) throw new Error("Edit tool input is invalid. edits must contain at least one replacement.");
    const dest = filePath(path, ctx?.cwd || cwd);
    const ops = options?.operations;
    return mutateFile(dest, async canonical => {
      checkAbort(signal);
      try { if (ops) await ops.access(dest); else await access(dest, constants.R_OK | constants.W_OK); }
      catch (e) {
        checkAbort(signal);
        throw new Error(`Could not edit file: ${path}. ${e instanceof Error && "code" in e ? `Error code: ${e.code}` : String(e)}.`);
      }
      checkAbort(signal);
      const raw = (await (ops ? ops.readFile(dest) : readFile(dest))).toString("utf8");
      checkAbort(signal);
      const bom = raw.startsWith("﻿") ? "﻿" : "";
      const before = lf(raw.slice(bom.length));
      const after = applyChanges(before, edits, path);
      if (before === after) throw new Error(`No changes made to ${path}. ${edits.length === 1 ? "The replacement produced identical content. This might indicate an issue with special characters or the text not existing as expected." : "The replacements produced identical content."}`);
      const text = bom + (/^[^\n]*\r\n/.test(raw) ? after.replaceAll("\n", "\r\n") : after);
      if (ops) await ops.writeFile(dest, text); else await writeFileSnapshot(canonical, text);
      checkAbort(signal);
      return { content: [{ type: "text", text: `Successfully replaced ${edits.length} block(s) in ${path}.` }], details: diffDetails(path, before, after) };
    });
  },
});

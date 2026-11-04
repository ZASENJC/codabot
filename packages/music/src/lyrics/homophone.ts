import { chinesePinyin, chinesePool } from "./chineseData";

export interface ChineseDictionary {
  readonly readings: ReadonlyMap<string, string>;
  readonly replacements: ReadonlyMap<string, string>;
}

export function lyricRanges(text: string): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  const closing: string[] = [];
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const char = text[i];
    if (char === "[" || char === "【") {
      if (!closing.length) ranges.push([start, i]);
      closing.push(char === "[" ? "]" : "】");
    } else if (closing.length && closing[closing.length - 1] === char) {
      closing.pop();
      if (!closing.length) start = i + 1;
    }
  }
  if (!closing.length) ranges.push([start, text.length]);
  return ranges;
}

export function mapLyricRanges(text: string, transform: (segment: string) => string): string {
  let result = "";
  let cursor = 0;
  for (const [start, end] of lyricRanges(text)) {
    result += text.slice(cursor, start) + transform(text.slice(start, end));
    cursor = end;
  }
  return result + text.slice(cursor);
}

export function parseChineseDictionary(pool: string, pinyin: string): ChineseDictionary {
  const readings = new Map<string, string>();
  const groups = new Map<string, Set<string>>();
  for (const row of pinyin.split("\n")) {
    if (row.startsWith("#")) continue;
    const [raw, chars] = row.trim().split("\t");
    if (!raw || !chars || !/^[a-zü0-9]+$/u.test(raw)) continue;
    const key = raw.replaceAll("ü", "v");
    const group = groups.get(key) ?? new Set<string>();
    for (const char of chars) if (/[\u3400-\u9fff]/u.test(char)) {
      group.add(char);
      if (!readings.has(char)) readings.set(char, key);
    }
    groups.set(key, group);
  }
  const candidates = [...pool.split("\n").filter(row => !row.startsWith("#")).join("")].filter(char => /[\u3400-\u9fff]/u.test(char));
  const byReading = new Map<string, string[]>();
  for (const char of candidates) {
    const key = readings.get(char);
    if (key) byReading.set(key, [...(byReading.get(key) ?? []), char]);
  }
  const replacements = new Map<string, string>();
  for (const [char, key] of readings) {
    const poolChars = byReading.get(key) ?? [];
    if (!/[1-4]$/u.test(key) || poolChars.length < 2) continue;
    const replacement = poolChars.find(candidate => candidate !== char && groups.get(key)?.has(candidate));
    if (replacement) replacements.set(char, replacement);
  }
  return { readings, replacements };
}

let defaultChineseDictionary: ChineseDictionary | undefined;
export function getChineseDictionary(): ChineseDictionary {
  return defaultChineseDictionary ??= parseChineseDictionary(chinesePool, chinesePinyin);
}

export function rhymeKey(char: string, dictionary: ChineseDictionary = getChineseDictionary()): string | undefined {
  const base = dictionary.readings.get(char)?.replace(/[0-9]+$/u, "");
  if (!base) return undefined;
  if (base === "er") return "er";
  if (base.endsWith("ang")) return "ang";
  if (/(eng|ing|ong)$/u.test(base)) return "eng";
  if (base.endsWith("an")) return "an";
  if (/(en|in|un|vn)$/u.test(base)) return "en";
  if (base.endsWith("ao")) return "ao";
  if (/(ou|iu)$/u.test(base)) return "ou";
  if (base.endsWith("ai")) return "ai";
  if (/(ei|ui)$/u.test(base)) return "ei";
  if (base.endsWith("a")) return "a";
  if (/(ie|ve|ue)$/u.test(base)) return "ie";
  if (/(uo|o|e)$/u.test(base)) return "e";
  if (base.endsWith("v") || ["ju", "qu", "xu", "yu"].includes(base)) return "v";
  if (["zhi", "chi", "shi", "ri", "zi", "ci", "si"].includes(base)) return "i_apical";
  if (base.endsWith("i")) return "i";
  if (base.endsWith("u")) return "u";
  return undefined;
}

export function toneMarkedSyllable(raw: string): string {
  const tone = Number(raw.match(/[0-9]$/u)?.[0] ?? 0);
  const base = raw.replace(/[0-9]$/u, "");
  const vowels: Record<string, string> = { a: "āáǎà", e: "ēéěè", i: "īíǐì", o: "ōóǒò", u: "ūúǔù", v: "ǖǘǚǜ" };
  let index = base.search(/[ae]/u);
  if (index < 0) index = base.indexOf("ou");
  if (index < 0) for (let i = base.length - 1; i >= 0; i--) if (vowels[base[i]]) { index = i; break; }
  return [...base].map((char, i) => i === index && tone >= 1 && tone <= 4 ? vowels[char][tone - 1] : char === "v" ? "ü" : char).join("");
}

export function replaceChineseHomophones(text: string, dictionary: ChineseDictionary): string {
  return mapLyricRanges(text, segment => [...segment].map(char => dictionary.replacements.get(char) ?? char).join(""));
}

export function replaceChinesePinyin(text: string, dictionary: ChineseDictionary): string {
  return mapLyricRanges(text, segment => segment.replace(/[\u3400-\u9fff]+/gu, (run: string, offset: number) => {
    const before = offset > 0 && /[\p{L}\p{N}]/u.test(segment[offset - 1]);
    const after = offset + run.length < segment.length && /[\p{L}\p{N}]/u.test(segment[offset + run.length]);
    return (before ? " " : "") + [...run].map(char => dictionary.readings.has(char) ? toneMarkedSyllable(dictionary.readings.get(char)!) : char).join(" ") + (after ? " " : "");
  }));
}

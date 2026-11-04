import { lyricRanges, mapLyricRanges } from "./homophone";

type Reading = { kana: string; left: number; right: number; cost: number };
export interface JapaneseDictionary {
  readonly words: ReadonlyMap<string, readonly Reading[]>;
  readonly longest: number;
  readonly width: number;
  readonly costs: Int16Array;
  readonly homophones: ReadonlyMap<string, string>;
  readonly longestHomophone: number;
}
export type LyricsAsset = "pool.txt" | "pinyin.txt" | "jaHomophones.txt" | "jaReadingsV1.txt" | "jaCostsV1.bin";
export type LyricsAssetFetcher = (asset: LyricsAsset) => Promise<ArrayBuffer>;

export function containsJapanese(text: string): boolean {
  return lyricRanges(text).some(([start, end]) => /[\u3041-\u30fa\u30fd-\u30ff]/u.test(text.slice(start, end)));
}

export async function ensureJapaneseDictionary(fetcher: LyricsAssetFetcher): Promise<JapaneseDictionary> {
  const [wordsBytes, costsBytes, homophoneBytes] = await Promise.all([fetcher("jaReadingsV1.txt"), fetcher("jaCostsV1.bin"), fetcher("jaHomophones.txt")]);
  const invalid = () => new Error("日文读音表无效，请刷新页面");
  const view = new DataView(costsBytes);
  if (view.byteLength < 4 || view.byteLength % 2) throw invalid();
  const height = view.getInt16(0, true);
  const width = view.getInt16(2, true);
  if (height <= 0 || width <= 0 || view.byteLength !== (2 + height * width) * 2) throw invalid();
  const costs = new Int16Array(height * width);
  for (let i = 0; i < costs.length; i++) costs[i] = view.getInt16(4 + i * 2, true);
  const words = new Map<string, Reading[]>();
  let longest = 0;
  for (const row of new TextDecoder().decode(wordsBytes).split("\n")) {
    if (!row || row.startsWith("#")) continue;
    const parts = row.split("\t");
    if (parts.length !== 5 || !parts[0] || !parts[1] || !/^\d+$/u.test(parts[2]) || !/^\d+$/u.test(parts[3]) || !/^-?\d+$/u.test(parts[4])) throw invalid();
    const left = Number(parts[2]); const right = Number(parts[3]); const cost = Number(parts[4]);
    if (left >= width || right >= height || cost < -32768 || cost > 32767) throw invalid();
    longest = Math.max(longest, [...parts[0]].length);
    const readings = words.get(parts[0]) ?? [];
    readings.push({ kana: parts[1], left, right, cost });
    words.set(parts[0], readings);
  }
  if (!words.size) throw invalid();
  const homophones = new Map<string, string>();
  let longestHomophone = 0;
  for (const row of new TextDecoder().decode(homophoneBytes).split("\n")) {
    if (!row || row.startsWith("#")) continue;
    const parts = row.trim().split("\t");
    if (parts.length < 2) continue;
    const forms = parts[1].split(",").map(word => word.trim()).filter(Boolean);
    const canonical = forms.at(-1);
    if (!canonical) continue;
    for (const word of forms) { homophones.set(word, canonical); longestHomophone = Math.max(longestHomophone, [...word].length); }
  }
  if (!homophones.size) throw invalid();
  return { words, longest, width, costs, homophones, longestHomophone };
}

const kanaRows = [
  ["あぁいぃうぅえぇおぉ", ["a","a","i","i","u","u","e","e","o","o"]],
  ["かゕきくけゖこ", ["ka","ka","ki","ku","ke","ke","ko"]],
  ["さしすせそ", ["sa","shi","su","se","so"]], ["たちつってと", ["ta","chi","tsu","tsu","te","to"]],
  ["なにぬねの", ["na","ni","nu","ne","no"]], ["はひふへほ", ["ha","hi","fu","he","ho"]],
  ["まみむめも", ["ma","mi","mu","me","mo"]], ["やゃゆゅよょ", ["ya","ya","yu","yu","yo","yo"]],
  ["らりるれろ", ["ra","ri","ru","re","ro"]], ["わゎゐゑをん", ["wa","wa","wi","we","o","n"]],
  ["がぎぐげご", ["ga","gi","gu","ge","go"]], ["ざじずぜぞ", ["za","ji","zu","ze","zo"]],
  ["だぢづでど", ["da","ji","zu","de","do"]], ["ばびぶべぼ", ["ba","bi","bu","be","bo"]],
  ["ぱぴぷぺぽ", ["pa","pi","pu","pe","po"]], ["ゔ", ["vu"]],
] as const;
const syllables = new Map<string, string>();
for (const [chars, values] of kanaRows) [...chars].forEach((char, i) => syllables.set(char, values[i]));
const pairs: Record<string, string> = { "しゃ":"sha", "しゅ":"shu", "しょ":"sho", "ちゃ":"cha", "ちゅ":"chu", "ちょ":"cho", "じゃ":"ja", "じゅ":"ju", "じょ":"jo", "ぢゃ":"ja", "ぢゅ":"ju", "ぢょ":"jo", "しぇ":"she", "ちぇ":"che", "じぇ":"je", "てぃ":"ti", "でぃ":"di", "とぅ":"tu", "どぅ":"du", "ふぁ":"fa", "ふぃ":"fi", "ふぇ":"fe", "ふぉ":"fo", "ゔぁ":"va", "ゔぃ":"vi", "ゔぇ":"ve", "ゔぉ":"vo", "つぁ":"tsa", "つぃ":"tsi", "つぇ":"tse", "つぉ":"tso", "うぃ":"wi", "うぇ":"we", "うぉ":"wo" };
export function kanaToRomaji(text: string): string {
  const chars = [...text].map(char => { const code = char.codePointAt(0)!; return code >= 0x30a1 && code <= 0x30f6 ? String.fromCodePoint(code - 0x60) : char; });
  let out = ""; let geminate = false;
  for (let i = 0; i < chars.length; i++) {
    const char = chars[i];
    if (char === "っ") { geminate = true; continue; }
    if (char === "ー") { out += [...out].reverse().find(c => "aeiou".includes(c)) ?? ""; continue; }
    let roma = syllables.get(char) ?? "";
    const next = chars[i + 1];
    if (next && pairs[char + next]) { roma = pairs[char + next]; i++; }
    else if (next && "ゃゅょ".includes(next) && roma.endsWith("i")) { roma = roma.slice(0, -1) + syllables.get(next); i++; }
    if (char === "ん" && chars[i + 1] && "あいうえおやゆよ".includes(chars[i + 1])) roma += "'";
    if (geminate) { out += /^[b-df-hj-mp-tv-z]/u.test(roma) ? (roma.startsWith("ch") ? "t" : roma[0]) : "tsu"; geminate = false; }
    out += roma || char;
  }
  return out + (geminate ? "tsu" : "");
}

function romanize(text: string, dictionary: JapaneseDictionary): string {
  type Node = { cost: number; right: number; previous: [number, number]; reading: string; unknown: boolean };
  const chars = [...text];
  const lattice: Node[][] = Array.from({ length: chars.length + 1 }, () => []);
  lattice[0].push({ cost: 0, right: 0, previous: [0, 0], reading: "", unknown: false });
  const edge = (right: number, left: number) => dictionary.costs[right * dictionary.width + left];
  for (let start = 0; start < chars.length; start++) {
    const candidates: Array<[number, Reading]> = [];
    for (let end = start + 1; end <= Math.min(chars.length, start + dictionary.longest); end++) {
      for (const reading of dictionary.words.get(chars.slice(start, end).join("")) ?? []) candidates.push([end, reading]);
    }
    candidates.push([start + 1, { kana: "", left: 0, right: 0, cost: 16000 }]);
    for (const [end, reading] of candidates) {
      let previous = -1; let cost = Infinity;
      lattice[start].forEach((node, i) => { const value = node.cost + edge(node.right, reading.left) + reading.cost; if (value < cost) { cost = value; previous = i; } });
      if (previous < 0) continue;
      lattice[end].push({ cost, right: reading.right, previous: [start, previous], reading: reading.kana || chars[start], unknown: !reading.kana });
    }
  }
  let index = 0;
  lattice[chars.length].forEach((node, i, nodes) => { if (node.cost + edge(node.right, 0) < nodes[index].cost + edge(nodes[index].right, 0)) index = i; });
  let end = chars.length; const tokens: Node[] = [];
  while (end > 0) { const node = lattice[end][index]; tokens.push(node); [end, index] = node.previous; }
  tokens.reverse(); const result: string[] = []; let pending = "";
  for (const token of tokens) { pending += token.reading; if (token.unknown || /[ッっ]$/u.test(token.reading)) continue; result.push(kanaToRomaji(pending)); pending = ""; }
  if (pending) result.push(kanaToRomaji(pending));
  return result.join(" ");
}

export function replaceJapanesePinyin(text: string, dictionary: JapaneseDictionary): string {
  return mapLyricRanges(text, segment => segment.replace(/[\u3041-\u30ff\u3400-\u9fff々〆]+/gu, run => romanize(run, dictionary)));
}
export function replaceJapaneseHomophones(text: string, dictionary: JapaneseDictionary): string {
  return text.split("\n").map(row => {
    if (row.trim().startsWith("[") && row.trim().endsWith("]")) return row;
    const chars = [...row]; let out = "";
    for (let i = 0; i < chars.length;) {
      let found = false;
      if (/[\u3400-\u9fff々〆ヵヶ]/u.test(chars[i])) for (let len = Math.min(dictionary.longestHomophone, chars.length - i); len > 0; len--) {
        const replacement = dictionary.homophones.get(chars.slice(i, i + len).join(""));
        if (replacement !== undefined) { out += replacement; i += len; found = true; break; }
      }
      if (!found) out += chars[i++];
    }
    return out;
  }).join("\n");
}

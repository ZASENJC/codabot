import { rhymeKey } from "./homophone";
import type { ChineseDictionary } from "./homophone";

const sectionNames: Record<string, string> = {
  "主歌":"Verse", "正歌":"Verse", "a段":"Verse", "aメロ":"Verse", "副歌":"Chorus", "高潮":"Chorus", "合唱":"Chorus", "b段":"Chorus", "サビ":"Chorus", "大サビ":"Chorus", "ラスサビ":"Chorus", "预副歌":"Pre-Chorus", "导歌":"Pre-Chorus", "过渡":"Pre-Chorus", "过渡段":"Pre-Chorus", "bメロ":"Pre-Chorus", "副歌后":"Post-Chorus", "桥段":"Bridge", "转折":"Bridge", "c段":"Bridge", "cメロ":"Bridge", "尾奏":"Outro", "结尾":"Outro", "尾声":"Outro", "アウトロ":"Outro", "前奏":"Intro", "引子":"Intro", "イントロ":"Intro", "间奏":"Interlude", "間奏":"Interlude", "说唱":"Rap", "饶舌":"Rap", "念白":"Spoken", "独白":"Spoken", "旁白":"Spoken", "verse":"Verse", "chorus":"Chorus", "pre-chorus":"Pre-Chorus", "prechorus":"Pre-Chorus", "post-chorus":"Post-Chorus", "postchorus":"Post-Chorus", "bridge":"Bridge", "outro":"Outro", "ending":"Outro", "coda":"Outro", "intro":"Intro", "hook":"Hook", "refrain":"Refrain", "instrumental":"Instrumental", "solo":"Instrumental", "interlude":"Interlude", "rap":"Rap", "spoken":"Spoken", "drop":"Drop",
};
const preserveNames = new Set("verse chorus pre-chorus prechorus post-chorus postchorus bridge outro coda intro hook refrain instrumental interlude solo drop build buildup build-up break breakdown rap spoken part".split(" "));
const credits = "作词 作詞 作曲 编曲 編曲 词曲 詞曲 词 詞 曲 编 編 演唱 原唱 翻唱 歌手 艺人 藝人 唱 制作人 製作人 制作 製作 监制 監製 总监 總監 出品人 出品 出品方 联合出品 音乐制作 发行 發行 发行公司 唱片公司 录音 錄音 录音师 錄音師 录音室 录音棚 混音 混音师 混音師 混音室 母带 母帶 母带工程师 母帶工程師 吉他 木吉他 电吉他 贝斯 貝斯 鼓 架子鼓 打击乐 键盘 钢琴 弦乐 弦樂 管弦乐 合声 和声 和聲 和音 伴唱 配唱 配唱制作人 人声编辑 音频编辑 后期 统筹 統籌 企划 企劃 封面 视觉 设计 文案 推广 宣发 鸣谢 特别鸣谢 版权 未经著作权人许可".split(" ");
const englishCredits = "lyric composer composed arranger arranged arrangement producer produced vocal singer artist guitar bass drum keyboard piano strings backing mix master record studio op sp publisher publishing copyright credit written".split(" ");
const primaryCredits = "作词 作詞 作曲 编曲 編曲 词曲 詞曲 词 詞 曲 演唱 原唱 翻唱 歌手 制作人 製作人".split(" ");
const metadata = /^\[\s*(ti|ar|al|by|offset|re|ve)\s*:[^\]]*\]$/iu;
const stamp = /\[([^\]]+)\]/gu;
function stampValue(inner: string): number | undefined {
  const parts = inner.split(":");
  if (parts.length < 2 || parts.length > 3 || parts.some(part => !part.trim() || !Number.isFinite(Number(part)) || Number(part) < 0)) return undefined;
  return parts.reduce((total, part) => total * 60 + Number(part), 0);
}
function stamps(row: string): number[] { return [...row.matchAll(stamp)].map(match => stampValue(match[1])).filter((v): v is number => v !== undefined); }
function stripStamps(row: string): string { return row.replace(stamp, (whole, inner: string) => stampValue(inner) === undefined ? whole : ""); }
function normalize(text: string): string { return text.replace(/\r\n?/gu, "\n").split("\n").map(row => row.trim().replace(/\s+/gu, " ")).join("\n").replace(/\n{3,}/gu, "\n\n").trim(); }
function sectionInner(raw: string): string | undefined {
  const inner = raw.trim().replace(/^[-—–~～]+|[-—–~～]+$/gu, "").trim().replace(/[:：]$/u, "").trim();
  if (!inner || /[:：]/u.test(inner)) return undefined;
  const words = inner.split(/\s+/u); let first = words[0]; let consumed = 1; let suffix = ""; let preserve = false;
  if (/^pre$/iu.test(first) && /^chorus$/iu.test(words[1] ?? "")) { first = "pre-chorus"; consumed = 2; }
  else if (/^post$/iu.test(first) && /^chorus$/iu.test(words[1] ?? "")) { first = "post-chorus"; consumed = 2; }
  else if (/^guitar$/iu.test(first) && /^solo$/iu.test(words[1] ?? "")) { first = "instrumental"; consumed = 2; }
  else if (!sectionNames[first.toLowerCase()]) {
    for (let i = 1; i < first.length; i++) {
      const head = first.slice(0, i); const tail = first.slice(i).replace(/^[#_-]+/u, "");
      if (sectionNames[head.toLowerCase()] && /^(?:\d+|[a-z]|[一二三四五六１２３４５６])$/iu.test(tail)) { first = head; suffix = tail; break; }
    }
  } else preserve = preserveNames.has(first.toLowerCase());
  const label = sectionNames[first.toLowerCase()];
  if (!label) return undefined;
  const convert = (part: string) => ({ "一":"1", "二":"2", "三":"3", "四":"4", "五":"5", "六":"6", "１":"1", "２":"2", "３":"3", "４":"4", "５":"5", "６":"6" } as Record<string,string>)[part] ?? part;
  const rest = [suffix, ...words.slice(consumed)].filter(Boolean).map(convert);
  if (rest.some(part => !/^(?:[x#]*\d+|[x#]*[a-z]{1,12})$/iu.test(part))) return undefined;
  return preserve ? inner : [label, ...rest].join(" ");
}
export function normalizeSectionTag(row: string): string | undefined {
  const text = row.trim();
  const bracket = text.match(/^(?:\[(.*)\]|【(.*)】|（(.*)）|\((.*)\))$/u);
  if (bracket) return sectionInner(bracket.slice(1).find(value => value !== undefined) ?? "");
  if (/[:：]$/u.test(text) || /[^\x00-\x7f]|\d/u.test(text)) return sectionInner(text);
  return undefined;
}
function inline(row: string): [string, string] | undefined {
  if (normalizeSectionTag(row)) return undefined;
  const bracket = row.trim().match(/^(\[[^\]]+\]|【[^】]+】)\s*(.+)$/u);
  const colon = row.trim().match(/^([^:：]{1,10})[:：]\s*(.+)$/u);
  const label = bracket ? normalizeSectionTag(bracket[1]) : colon ? sectionInner(colon[1]) : undefined;
  return label ? [label, (bracket ?? colon)![2].trim()] : undefined;
}
function credit(row: string, primary = false): boolean {
  if (!primary && (/^(未经著作权人|本歌曲商用)/u.test(row) || ["纯音乐，请欣赏", "此歌曲为没有填词的纯音乐，请欣赏"].includes(row))) return true;
  if (normalizeSectionTag(row) || inline(row)) return false;
  const match = row.match(/^([^:：]{1,20})[:：]/u); if (!match) return false;
  const first = match[1].trim().split(/[\/、& ]+/u)[0];
  return (primary ? primaryCredits : credits).includes(first) || (primary ? englishCredits.slice(0, 10) : englishCredits).some(prefix => first.toLowerCase().startsWith(prefix));
}
const punctuation = /^[!-/:-@\[-`{-~，。、；：？！…—～·「」『』《》〈〉（）【】“”‘’]$/u;
function significant(text: string): string[] { return [...text].filter(char => !/\s/u.test(char) && !punctuation.test(char)); }
function fingerprint(text: string): string { return significant(text).join("").toLowerCase(); }
function rowRhyme(row: string, dictionary?: ChineseDictionary): string | undefined {
  const char = significant(row).at(-1);
  if (!char) return undefined;
  const chinese = rhymeKey(char, dictionary);
  if (chinese) return chinese;
  const groups = [
    ["あかがさざただなはばぱまやゃらわアカガサザタダナハバパマヤャラワ", "ja_a"],
    ["いきぎしじちぢにひびぴみりイキギシジチヂニヒビピミリ", "ja_i"],
    ["うくぐすずつづぬふぶぷむゆゅるウクグスズツヅヌフブプムユュル", "ja_u"],
    ["えけげせぜてでねへべぺめれエケゲセゼテデネヘベペメレ", "ja_e"],
    ["おこごそぞとどのほぼぽもよょろをオコゴソゾトドノホボポモヨョロヲ", "ja_o"],
    ["んン", "ja_n"],
  ];
  return groups.find(([chars]) => chars.includes(char))?.[1];
}
function splitStanzas(rows: string[], dictionary?: ChineseDictionary): string[][] {
  const m = rows.length;
  const rhymes = rows.map(row => rowRhyme(row, dictionary));
  const counts = rows.map(row => significant(row).length);
  const spaces = rows.map(row => row.trim().split(/\s+/u).length);
  const prefixes = rows.map(row => significant(row).slice(0, 2).join(""));
  const dominant = (start: number, end: number): [string | undefined, number] => {
    const values = new Map<string, number>();
    for (const rhyme of rhymes.slice(start, end)) if (rhyme) values.set(rhyme, (values.get(rhyme) ?? 0) + 1);
    let key: string | undefined; let count = 0;
    for (const [value, frequency] of values) if (frequency > count) { key = value; count = frequency; }
    return [key, count];
  };
  const score = (previous: number, start: number, end: number): number => {
    const length = end - start;
    let value = length === 4 ? 120 : length === 3 ? (m % 3 === 0 && m % 4 !== 0 ? 100 : 70) : length === 5 ? 55 : length === 6 ? 45 : length === 2 ? 35 : -500;
    const [dom, count] = dominant(start, end);
    if (count >= 2) value += count * 18;
    if (rhymes[end - 1] && rhymes.slice(start, end - 1).includes(rhymes[end - 1])) value += 22;
    if (length === 4 && rhymes[start] && rhymes[start] === rhymes[start + 1] && rhymes[start + 2] && rhymes[start + 2] === rhymes[start + 3]) value += 25;
    const segmentCounts = counts.slice(start, end);
    const spread = Math.max(...segmentCounts) - Math.min(...segmentCounts);
    if (spread <= 2) value += 20; else if (spread <= 4) value += 10; else if (spread >= 8) value -= 15;
    if (spaces.slice(start, end).every(group => (group > 1) === (spaces[start] > 1))) value += 15;
    if (start > 0) {
      const [prevDom, prevCount] = dominant(previous, start);
      if (prevCount >= 2 && count >= 2 && prevDom !== dom) value += 28;
      const boundary = rhymes[start - 1];
      if (boundary && rhymes[start] === boundary && !rhymes.slice(previous, start - 1).includes(boundary)) value -= 20;
      if ((spaces[start - 1] > 1) !== (spaces[start] > 1)) value += 25;
      if (Math.abs(counts[start - 1] - counts[start]) >= 4) value += 15;
      if ([...prefixes[start]].length >= 2 && prefixes[start - 1] === prefixes[start]) value -= 35;
    }
    if (start + 1 < end && [...prefixes[start]].length >= 2 && prefixes[start] === prefixes[start + 1]) value += 15;
    return value;
  };
  const dp: Array<Map<number, [number, number]>> = Array.from({ length: m + 1 }, () => new Map());
  for (let length = 2; length <= Math.min(6, m); length++) dp[length].set(0, [score(0, 0, length), 0]);
  for (let start = 2; start < m; start++) for (let previous = Math.max(0, start - 6); previous < start; previous++) {
    const state = dp[start].get(previous);
    if (!state) continue;
    for (let length = 2; length <= 6 && start + length <= m; length++) {
      const end = start + length; const candidate = state[0] + score(previous, start, end);
      if (candidate > (dp[end].get(start)?.[0] ?? -Infinity)) dp[end].set(start, [candidate, previous]);
    }
  }
  let bestStart = 0; let bestScore = -Infinity;
  for (let start = Math.max(0, m - 6); start < m; start++) {
    const candidate = dp[m].get(start)?.[0] ?? -Infinity;
    if (candidate > bestScore) { bestScore = candidate; bestStart = start; }
  }
  if (bestScore === -Infinity) { const chunks: string[][] = []; for (let i = 0; i < m; i += 4) chunks.push(rows.slice(i, i + 4)); return chunks; }
  const result: string[][] = []; let end = m; let start = bestStart;
  while (end > 0) { result.push(rows.slice(start, end)); const previous = dp[end].get(start)![1]; end = start; start = previous; }
  return result.reverse();
}
function splitLong(rows: string[], dictionary?: ChineseDictionary): string[][] {
  rows = rows.map(row => row.trim()).filter(Boolean);
  if (rows.length <= 4) return rows.length ? [rows] : [];
  const fps = rows.map(fingerprint);
  for (let size = Math.min(6, Math.floor(rows.length / 2)); size >= 2; size--) for (let i = 0; i <= rows.length - size * 2; i++) {
    if (fps.slice(i, i + size).some(fp => [...fp].length < 2)) continue;
    for (let j = i + size; j <= rows.length - size; j++) {
      const matches = fps.slice(i, i + size).filter((fp, k) => fp === fps[j + k]).length;
      if (matches === size || (size >= 4 && matches + 1 >= size && (fps[i] === fps[j] || fps[i + size - 1] === fps[j + size - 1]))) return [...splitLong(rows.slice(0, i), dictionary), rows.slice(i, i + size), ...splitLong(rows.slice(i + size, j), dictionary), rows.slice(j, j + size), ...splitLong(rows.slice(j + size), dictionary)];
    }
  }
  return splitStanzas(rows, dictionary);
}
function similar(a: string[], b: string[]): boolean {
  const aa = a.map(fingerprint).filter(Boolean); const bb = b.map(fingerprint).filter(Boolean);
  if (aa.join("") === bb.join("") && aa.length) return true;
  if (aa.length < 2 || bb.length < 2) return false;
  const shared = aa.filter(row => bb.includes(row)).length;
  if (shared >= 2 || (shared * 2 >= Math.min(aa.length, bb.length) && aa[0] === bb[0])) return true;
  if (!((aa[0].length >= 4 && aa[0] === bb[0]) || (aa.at(-1)!.length >= 4 && aa.at(-1) === bb.at(-1)))) return false;
  const bigrams = (s: string) => [...s].slice(1).map((char, i) => [...s][i] + char);
  const x = bigrams(aa.join("")); const y = bigrams(bb.join(""));
  return x.length > 0 && y.length > 0 && 2 * x.filter(bg => y.includes(bg)).length / (x.length + y.length) >= 0.5;
}
function detect(blocks: string[][]): string[] {
  const n = blocks.length; const repeated = blocks.map(() => false); const pre = blocks.map(() => false);
  for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) if (similar(blocks[i], blocks[j])) repeated[i] = repeated[j] = true;
  for (let i = 0; i < n - 1; i++) if (repeated[i] && repeated[i + 1] && fingerprint(blocks[i].join("")) !== fingerprint(blocks[i + 1].join("")) && blocks[i].length < blocks[i + 1].length) { pre[i] = true; repeated[i] = false; }
  const hasRepeated = repeated.some(Boolean); const first = repeated.indexOf(true); const last = repeated.lastIndexOf(true); let verse = 0; let bridge = false;
  return blocks.map((rows, i) => {
    let role = "Verse";
    if (!hasRepeated) {
      if (n === 2 && i === 1) role = "Chorus";
      if (n === 3) role = i === 0 ? "Verse" : i === 1 && rows.length <= 2 ? "Pre-Chorus" : i === 1 && blocks[2].length <= 2 && rows.length >= 3 ? "Chorus" : i === 2 && rows.length <= 2 && blocks[1].length >= 3 ? "Outro" : i === 2 ? "Chorus" : "Verse";
      if (n >= 4) { const lastShort = blocks[n - 1].length <= 2; if (i === 1 && !lastShort) role = "Chorus"; else if (i === n - 1) role = lastShort ? "Outro" : "Chorus"; else if (i === n - 2 && (lastShort || n >= 5)) role = lastShort ? "Chorus" : "Bridge"; }
    } else if (pre[i]) role = "Pre-Chorus";
    else if (repeated[i]) role = "Chorus";
    else if (i === 0 || n < 4) role = "Verse";
    else if (i > last && i === n - 1 && rows.length <= 3) role = "Outro";
    else if (i === n - 2 && !bridge && (verse >= 2 || first === 0)) { role = "Bridge"; bridge = true; }
    else if (i + 1 < n && repeated[i + 1] && rows.length === 2 && !repeated[i - 1]) role = "Pre-Chorus";
    if (role === "Verse") { verse++; return verse > 1 ? `Verse ${verse}` : "Verse"; }
    return role;
  });
}
export function formatLyrics(raw: string, dictionary?: ChineseDictionary): string {
  const rows = raw.replace(/\r\n?/gu, "\n").split("\n");
  const cleaned = rows.map(row => metadata.test(row.trim()) ? "" : stripStamps(row).trim());
  let header = true; let seen = 0; const kept: string[] = [];
  for (let i = 0; i < rows.length; i++) {
    const row = cleaned[i];
    if (!row) { if (!metadata.test(rows[i].trim())) kept.push(rows[i]); continue; }
    const following = cleaned.slice(i + 1, i + 5).slice(0, cleaned.slice(i + 1, i + 5).findIndex(value => !value) < 0 ? undefined : cleaned.slice(i + 1, i + 5).findIndex(value => !value));
    const primary = following.filter(value => credit(value, true)).length;
    const banner = seen <= 1 && [...row].length <= 36 && !normalizeSectionTag(row) && !inline(row) && primary > 0 && (/ - | — |[《（(]/u.test(row) || following.filter(value => credit(value)).length >= 2);
    if (header && (credit(row) || banner)) { seen++; continue; }
    seen++; header = false; kept.push(rows[i]);
  }
  const expanded: string[] = [];
  for (const row of kept) { const item = inline(stripStamps(row)); if (item) { expanded.push(`[${item[0]}]`); const first = stamps(row)[0]; expanded.push(first === undefined ? item[1] : `[${Math.floor(first / 60)}:${(first % 60).toFixed(2).padStart(5, "0")}]${item[1]}`); } else expanded.push(row); }
  const plain = normalize(expanded.filter(row => !metadata.test(row.trim())).map(row => stripStamps(row)).join("\n"));
  const hasTags = plain.split("\n").some(row => normalizeSectionTag(row));
  const parsed: Array<{ text: string; time?: number; gap: boolean }> = []; let gap = false; let multi = false;
  for (const row of expanded) { if (metadata.test(row.trim())) continue; const text = stripStamps(row).trim(); if (!text) { gap = true; continue; } const times = stamps(row); if (times.length > 1) multi = true; for (const [i, time] of (times.length ? times : [undefined]).entries()) parsed.push({ text, time, gap: i === 0 && gap }); gap = false; }
  if (multi && parsed.every(row => row.time !== undefined)) parsed.sort((a,b) => a.time! - b.time!);
  if (!parsed.length) return "";
  if (hasTags) {
    const normalized = plain.split("\n").map(row => normalizeSectionTag(row) ? `[${normalizeSectionTag(row)}]` : row).join("\n");
    const lines = normalized.split("\n");
    const firstLabel = normalizeSectionTag(lines[0]);
    const tail = lines.slice(1);
    const hasDirective = tail.some(row => { const text = row.trim(); return !!normalizeSectionTag(text) || (text.startsWith("[") && text.endsWith("]")) || (text.startsWith("【") && text.endsWith("】")); });
    if (firstLabel && !hasDirective && (tail.join("\n").trim().includes("\n\n") || tail.filter(row => row.trim()).length >= 6)) {
      const rawBlocks = tail.join("\n").trim().split("\n\n").map(block => block.split("\n").filter(Boolean)).filter(block => block.length);
      const sections = rawBlocks.flatMap(block => block.length >= (rawBlocks.length === 1 ? 5 : 8) ? splitLong(block, dictionary) : [block]);
      if (sections.length >= 2) {
        const labels = detect(sections);
        if (firstLabel.toLowerCase() !== "verse") labels[0] = firstLabel;
        return sections.map((section, i) => `[${labels[i]}]\n${section.join("\n")}`).join("\n\n");
      }
    }
    const blocks = normalized.split("\n\n");
    if (blocks.length === 1) return normalized;
    const bodies = blocks.flatMap<{ tag: string | undefined; rows: string[] }>(block => { const lines = block.split("\n"); const tag = normalizeSectionTag(lines[0]); if (tag) return [{ tag, rows: lines.slice(1) }]; return (lines.length >= 5 ? splitLong(lines, dictionary) : [lines]).map(rows => ({ tag: undefined, rows })); }).filter(block => block.rows.length);
    if (bodies.every(block => block.tag)) return normalized;
    const labels = detect(bodies.map(block => block.rows));
    return bodies.map((block, i) => `[${block.tag ?? labels[i]}]\n${block.rows.join("\n")}`).join("\n\n");
  }
  const gaps = parsed.slice(1).map((row, i) => row.time !== undefined && parsed[i].time !== undefined ? row.time - parsed[i].time! : 0).filter(value => value > 0).sort((a,b) => a-b);
  const threshold = Math.max(5.5, (gaps[Math.floor(gaps.length / 2)] ?? 0) * 1.8);
  const blocks: string[][] = []; let current: string[] = []; let lastTime: number | undefined;
  for (const row of parsed) { if ((row.gap || (row.time !== undefined && lastTime !== undefined && row.time - lastTime >= threshold && current.length >= 2)) && current.length) { blocks.push(current); current = []; } current.push(row.text); if (row.time !== undefined) lastTime = row.time; }
  if (current.length) blocks.push(current);
  const refined = blocks.flatMap(block => block.length >= (blocks.length === 1 ? 5 : 8) ? splitLong(block, dictionary) : [block]).map(block => block.map(row => row.replace(/\s+/gu, " ").trim()));
  const labels = detect(refined);
  return refined.map((block, i) => `[${labels[i]}]\n${block.join("\n")}`).join("\n\n");
}

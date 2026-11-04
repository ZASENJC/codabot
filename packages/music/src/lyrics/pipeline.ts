import { formatLyrics } from "./format";
import { getChineseDictionary, parseChineseDictionary, replaceChineseHomophones, replaceChinesePinyin } from "./homophone";
import type { ChineseDictionary } from "./homophone";
import { containsJapanese, replaceJapaneseHomophones, replaceJapanesePinyin } from "./japanese";
import type { JapaneseDictionary, LyricsAssetFetcher } from "./japanese";
import { sifengStylePresets } from "./sifeng";
import type { SifengStyleId } from "./sifeng";

export type LyricsMode = "homophone" | "pinyin" | "structure";
export interface LyricsDictionaries { chinese?: ChineseDictionary; japanese?: JapaneseDictionary }
export interface PreparedLyrics { raw: string; result: string; mode: LyricsMode; japanesePending: boolean }
export interface PrepareLyricsOptions { mode?: LyricsMode; dictionary?: LyricsDictionaries }
export interface SifengTemplateOptions extends PrepareLyricsOptions { preset?: SifengStyleId; previous?: SifengTemplateResult; editedResult?: string; enabled?: boolean }
export interface SifengTemplateResult extends PreparedLyrics { applied: boolean; style: string; styleWeight: number; audioWeight: number; variety: number }

export async function ensureChineseDictionary(fetcher: LyricsAssetFetcher): Promise<ChineseDictionary> {
  const [pool, pinyin] = await Promise.all([fetcher("pool.txt"), fetcher("pinyin.txt")]);
  const decoder = new TextDecoder();
  return parseChineseDictionary(decoder.decode(pool), decoder.decode(pinyin));
}
export function prepareLyrics(raw: string, options: PrepareLyricsOptions = {}): PreparedLyrics {
  const chinese = options.dictionary?.chinese ?? getChineseDictionary();
  const formatted = formatLyrics(raw, chinese);
  const japanese = containsJapanese(formatted);
  const mode = options.mode ?? (japanese ? "pinyin" : "homophone");
  if (mode !== "structure" && japanese && !options.dictionary?.japanese) return { raw, result: formatted, mode, japanesePending: true };
  let result = formatted;
  if (mode === "pinyin") result = japanese ? replaceJapanesePinyin(formatted, options.dictionary!.japanese!) : replaceChinesePinyin(formatted, chinese);
  if (mode === "homophone") result = formatted.split("\n").map(row => containsJapanese(row) ? replaceJapaneseHomophones(row, options.dictionary!.japanese!) : replaceChineseHomophones(row, chinese)).join("\n");
  return { raw, result, mode, japanesePending: false };
}
export function applySifengTemplate(raw: string, options: SifengTemplateOptions = {}): SifengTemplateResult {
  const preset = sifengStylePresets.find(item => item.id === (options.preset ?? "sifeng"));
  if (!preset) throw new Error("未知司凤风格");
  const formatted = formatLyrics(raw, options.dictionary?.chinese);
  const japanese = containsJapanese(formatted);
  const mode = options.mode ?? (japanese ? "pinyin" : "homophone");
  const previous = options.previous;
  const prepared = options.enabled === false ? { raw, result: raw, mode, japanesePending: false } : previous?.applied && previous.raw === raw && previous.mode === mode && !previous.japanesePending ? { ...previous, result: options.editedResult ?? previous.result } : prepareLyrics(raw, { mode, dictionary: options.dictionary });
  return { ...prepared, applied: options.enabled !== false && !prepared.japanesePending, style: preset.tags, styleWeight: 0.54, audioWeight: 0.17, variety: 0 };
}

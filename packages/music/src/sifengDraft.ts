import { formatLyrics } from "./lyrics/format";
import { applySifengTemplate } from "./lyrics/pipeline";
import type { LyricsDictionaries, LyricsMode, SifengTemplateResult } from "./lyrics/pipeline";
import { sifengStylePresets } from "./lyrics/sifeng";
import type { SifengStyleId } from "./lyrics/sifeng";
import type { MusicDraft } from "./types";

export interface SifengDraftState {
  enabled: boolean;
  preset: SifengStyleId;
  mode?: LyricsMode;
  modeExplicit: boolean;
  source: string;
  previous?: SifengTemplateResult;
  original?: Pick<MusicDraft, "op" | "mode" | "instrumental" | "title" | "style" | "lyrics" | "styleWeight" | "audioWeight" | "variety">;
}

export function createSifengDraftState(): SifengDraftState {
  return { enabled: false, preset: "sifeng", modeExplicit: false, source: "" };
}

function autoTitle(state: SifengDraftState) {
  const preset = sifengStylePresets.find(item => item.id === state.preset)!;
  const line = state.source.split("\n").map(row => row.trim()).find(row => row && !row.startsWith("[")) ?? "未命名作品";
  return `${line}（${preset.label}）`.slice(0, 80);
}

function process(draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries, editedResult?: string) {
  const result = applySifengTemplate(state.source, {
    preset: state.preset,
    mode: state.mode,
    previous: state.previous,
    editedResult,
    dictionary,
  });
  state.previous = result;
  draft.lyrics = result.result;
  draft.style = result.style;
  if (!draft.title?.trim()) draft.title = autoTitle(state);
  return result;
}

export function enableSifeng(draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries) {
  if (state.enabled) return state.previous;
  state.original = {
    op: draft.op, mode: draft.mode, instrumental: draft.instrumental,
    title: draft.title, style: draft.style, lyrics: draft.lyrics,
    styleWeight: draft.styleWeight, audioWeight: draft.audioWeight, variety: draft.variety,
  };
  state.enabled = true;
  state.source = draft.lyrics ?? "";
  state.previous = undefined;
  draft.op = draft.sources?.length ? "cover" : "generate";
  draft.mode = "custom";
  draft.instrumental = false;
  draft.styleWeight = 0.54;
  draft.audioWeight = 0.17;
  draft.variety = 0;
  return process(draft, state, dictionary);
}

export function disableSifeng(draft: MusicDraft, state: SifengDraftState) {
  if (!state.enabled) return;
  const original = state.original;
  if (original) Object.assign(draft, original);
  state.enabled = false;
  state.source = "";
  state.previous = undefined;
  state.original = undefined;
}

export function refreshSifeng(draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries, fromSource = false) {
  if (!state.enabled) return;
  if (fromSource) state.previous = undefined;
  return process(draft, state, dictionary);
}

export function editSifengLyrics(text: string, draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries) {
  if (!state.enabled) {
    draft.lyrics = text;
    return;
  }
  const hasTimestamp = /\[\d{1,2}:\d{2}(?:[.:]\d+)?\]/.test(text);
  const hasTag = /^\s*\[[^\]\n]+\]\s*$/m.test(text);
  if (state.previous?.applied && hasTag && !hasTimestamp) {
    return process(draft, state, dictionary, formatLyrics(text));
  }
  state.source = text;
  state.previous = undefined;
  return process(draft, state, dictionary);
}

export function setSifengMode(mode: LyricsMode, draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries) {
  state.mode = mode;
  state.modeExplicit = true;
  return refreshSifeng(draft, state, dictionary, true);
}

export function setSifengPreset(preset: SifengStyleId, draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries) {
  state.preset = preset;
  return refreshSifeng(draft, state, dictionary);
}

export function loadSifengSample(draft: MusicDraft, state: SifengDraftState, dictionary?: LyricsDictionaries) {
  const preset = sifengStylePresets.find(item => item.id === state.preset)!;
  draft.title = preset.sampleTitle;
  state.source = preset.sampleLyrics;
  state.previous = undefined;
  return process(draft, state, dictionary);
}

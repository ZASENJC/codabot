export type AudioFormatId = "wav" | "mp3" | "flac" | "aac" | "m4a" | "ogg" | "opus";

export type AudioFormat = {
  id: AudioFormatId;
  label: string;
  mime: string;
  lossy: boolean;
  rates: number[];
  encoder: string;
  experimental?: boolean;
};

export type AudioOutputOptions = {
  format: AudioFormatId;
  sampleRate?: number;
  channels?: 1 | 2;
  bitrateKbps?: number;
  vbr?: boolean;
  quality?: number;
};

export type AudioSourceItem = {
  id: string;
  name: string;
  mimeType: string;
  file?: File;
  workspacePath?: string;
};

export type AudioFileOutput = {
  name: string;
  bytes: Uint8Array;
  mimeType: string;
};

export type AudioSummary = {
  duration: number;
  frames: number;
  rate: number;
  channels: number;
  peaks: number[];
  peak: number;
  envelope: [number, number][];
};

export type AudioProgress = {
  stage: "read" | "decode" | "edit" | "encode" | "transform" | "spectrum";
  percent?: number;
};

export type AudioEditOperation =
  | { kind: "trim" | "cut"; start: number; end: number }
  | { kind: "join"; sourceId: string }
  | { kind: "transform"; speed: number; semitones: number }
  | { kind: "gain"; gain: number }
  | { kind: "normalize" }
  | { kind: "fadeIn" | "fadeOut"; curve: "linear" | "logarithmic" | "sCurve"; start: number; end: number };

export type AudioSpectrumWindow = {
  time: number;
  frequencies: Float32Array;
  magnitudes: Float32Array;
};

export type PcmAudio = {
  rate: number;
  channels: number;
  data: Float32Array[];
};

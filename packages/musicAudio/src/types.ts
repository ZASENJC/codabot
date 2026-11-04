export type MusicAudioProgress = {
  stage: "read" | "decode" | "resample" | "edit" | "encode" | "transform" | "spectrum" | "waveform";
  done?: number;
  total?: number;
};

export type MusicAudioOutput = {
  format: "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus";
  sampleRate?: number;
  channels?: 1 | 2;
  bitrateKbps?: number;
  vbr?: boolean;
  quality?: number;
};

export type MusicAudioSource = { id: string; file: File };
export type MusicAudioFile = { name: string; bytes: Uint8Array; mimeType: string };
export type MusicAudioSummary = { duration: number; frames: number; rate: number; channels: number; peaks: number[]; peak: number; envelope: [number, number][] };
export type MusicAudioFormat = { id: MusicAudioOutput["format"]; label: string; mime: string; lossy: boolean; rates: number[] };

export type MusicAudioEditOperation =
  | { kind: "trim" | "cut"; start: number; end: number }
  | { kind: "join"; sourceId: string }
  | { kind: "transform"; speed: number; semitones: number }
  /** Gain in dB, applied to the entire current audio. */
  | { kind: "gain"; gain: number }
  /** Normalize the entire current audio to 0 dBFS. */
  | { kind: "normalize" }
  /** Fade duration is end - start; the fade is applied at the corresponding audio endpoint. */
  | { kind: "fadeIn" | "fadeOut"; curve: "linear" | "logarithmic" | "sCurve"; start: number; end: number };

export type MusicAudioRequest =
  | { action: "formats" }
  | { action: "zip"; files: MusicAudioFile[] }
  | { action: "preview"; sources: MusicAudioSource[]; operations: MusicAudioEditOperation[] }
  | { action: "split"; sources: MusicAudioSource[]; operations: MusicAudioEditOperation[]; seconds: number }
  | { action: "edit"; sources: MusicAudioSource[]; operations: MusicAudioEditOperation[]; output: MusicAudioOutput }
  | { action: "convert"; sources: MusicAudioSource[]; output: MusicAudioOutput }
  | { action: "transform"; source: File; speed: number; semitones: number; output: MusicAudioOutput }
  | { action: "spectrum"; source: File; windowSize: 512 | 1024 | 2048 | 4096; scale: "linear" | "logarithmic" };

export type MusicAudioResult =
  | { kind: "audio"; files: MusicAudioFile[]; sourceSummary?: MusicAudioSummary; summary?: MusicAudioSummary }
  | { kind: "preview"; sourceSummary: MusicAudioSummary; summary: MusicAudioSummary; file: MusicAudioFile }
  | { kind: "formats"; formats: MusicAudioFormat[] }
  | { kind: "zip"; file: MusicAudioFile }
  /** Frequencies are bin lower bounds in Hz; magnitudes are peak dBFS values. */
  | { kind: "spectrum"; windows: { time: number; frequencies: Float32Array; magnitudes: Float32Array }[] };

export type MusicAudioClientOptions = { storage?: "opfs" | "memory" };

export interface MusicAudioClient {
  run(request: MusicAudioRequest, onProgress?: (progress: MusicAudioProgress) => void, signal?: AbortSignal): Promise<MusicAudioResult>;
  dispose(): Promise<void>;
}

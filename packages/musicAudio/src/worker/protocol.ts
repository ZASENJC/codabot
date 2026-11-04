import type { MusicAudioProgress, MusicAudioRequest, MusicAudioResult } from "../types";

export type MusicAudioWorkerRequest = { kind: "run"; id: number; request: MusicAudioRequest; storage: "opfs" | "memory"; folder: string };

export type MusicAudioWorkerResponse =
  | { kind: "progress"; id: number; progress: MusicAudioProgress }
  | { kind: "result"; id: number; result: MusicAudioResult }
  | { kind: "error"; id: number; message: string };

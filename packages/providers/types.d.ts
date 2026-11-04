/// <reference types="bun" />

import type { MusicInput } from "@coda/music";

export type MusicRequest = { input: MusicInput; requestId: string };
export type MusicAsset = MediaAsset & { artifactId: string; music?: { songId?: string; title?: string; lyrics?: string; tags?: string; duration?: number; upstreamTaskId?: string; clip?: number; stemName?: string } };
export type MusicResult = { kind: "media"; assets: MusicAsset[] } | { kind: "text"; operation: "lyrics" | "boost_style"; versions: { title?: string; text: string }[] };

export type ImageMode = "text" | "singleImage" | "multiReference";
export type VideoMode =
  | "singleImage"
  | "startEndRequired"
  | "endFrameOptional"
  | "startFrameOptional"
  | "text"
  | (`${"video" | "image" | "audio"}Reference:${number}`)[];

export interface MediaRequest {
  model: string;
  other?: Record<string, unknown>;
}

export type MediaInput =
  | { type: "url"; url: string; mimeType?: string; name?: string }
  | { type: "base64"; data: string; mimeType: string; name?: string }
  | { type: "binary"; data: Uint8Array; mimeType: string; name?: string };

export type MediaAsset = MediaInput & { mediaType: "image" | "video" | "audio" };

export interface ImageRequest extends MediaRequest {
  prompt: string;
  images?: MediaInput[];
  mask?: MediaInput;
  n?: number;
  ratio?: string;
  size?: string;
  quality?: string;
  outputFormat?: string;
}

export interface VideoRequest extends MediaRequest {
  prompt: string;
  mode?: VideoMode;
  images?: MediaInput[];
  videos?: MediaInput[];
  audios?: MediaInput[];
  firstFrame?: MediaInput;
  lastFrame?: MediaInput;
  duration?: number;
  ratio?: string;
  resolution?: string;
  generateAudio?: boolean;
  watermark?: boolean;
}

export type AudioRequest = MediaRequest & {
  text?: string;
  prompt?: string;
  audios?: (MediaInput & { text?: string })[];
  images?: MediaInput[];
  voice?: string;
  speed?: number;
  volume?: number;
  pitch?: number;
  emotion?: string;
  language?: string;
  normalizeText?: boolean;
  format?: string;
  sampleRate?: number;
  bitrateKbps?: number;
  duration?: number;
} & ({ text: string } | { prompt: string });

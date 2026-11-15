import type { AudioRequest, ImageRequest, MediaAsset, MediaInput, MusicAsset, MusicRequest, MusicResult, VideoRequest } from "../../types";
import type { MusicModelCapabilities } from "@coda/music";

export type MediaVendorFamily = "seedance" | "hailuo" | "suno" | "minimaxMusic" | "lyria" | "seedAudio" | "openaiSpeech" | "openaiImages";
export type EndpointStyle = "auto" | "unified" | "official";
export type CompatSiteId = "siteA" | "siteB";
export type CompatAuthorization = { apiKey: string };
export type CompatAuthContext = { mode: "site"; siteId?: CompatSiteId; origin?: string; authorize(queryOnly: boolean): Promise<CompatAuthorization> } | { mode: "custom"; baseUrl: string; apiKey: string; endpointStyle?: EndpointStyle; vendor?: MediaVendorFamily };
export type OfficialEndpointSpec = { id: string; vendor: MediaVendorFamily; mediaType: "image" | "video" | "audio"; style: "official" | "unified"; label: string; submitMethod: "POST"; submitPath: string; statusMethod?: "GET" | "POST"; statusPath?: string; artifactsMethod?: "GET"; artifactsPath?: string; fileRetrievePath?: string; cancelMethod?: "DELETE" | "POST"; cancelPath?: string };
export type CompatModelSpec = { modelId: string; upstreamModelId?: string; type: "image" | "video" | "audio"; protocol: "openaiImages" | "newApiVideoAsync" | "openaiSpeech" | "newApiMusicAsync"; vendor?: MediaVendorFamily; endpointStyle?: EndpointStyle; imageSizes?: string[]; imageRatios?: string[]; qualities?: string[]; outputFormats?: string[]; maxReferences?: number; supportsMask?: boolean; formats?: string[]; sampleRates?: number[]; mode?: unknown; durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[]; audio?: boolean | "optional"; voices?: { title: string; voice: string }[]; music?: MusicModelCapabilities };
export type CompatMultipartBody = { kind: "multipart"; contentType: string; bytes: Uint8Array<ArrayBuffer> };
export type CompatHttpTransport = { send(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE"): Promise<Response>; json(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE"): Promise<unknown>; wait(): Promise<void>; isTransientPollError(error: unknown): boolean; reportTask?(taskId: string): Promise<void>; signal?: AbortSignal; outputSizeLimit: number };

export type { AudioRequest, ImageRequest, MediaAsset, MediaInput, MusicAsset, MusicRequest, MusicResult, VideoRequest };

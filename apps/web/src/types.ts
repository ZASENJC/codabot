import type { VideoMode } from "@coda/providers/types";
import type { TenantId } from "@coda/identity/types";
import type { MusicModelCapabilities } from "@coda/music/types";

export type Account = { id: string; issuer: string; tenant: TenantId; name: string };
// 画布里 image 已用来表示参考图，生成图片的节点另叫 picture。
export type Kind = "music" | "video" | "picture";
export type VideoOptions = {
  mode: VideoMode;
  duration: number[];
  resolution: string[];
};
export type Model = {
  modelId: string;
  upstreamModelId: string;
  isPrimary: boolean;
  category: string;
  group: string;
  label: string;
  // 关联账号的模型由那个站点账号付费，标明站点与账号。
  sourceId?: string;
  sourceTenant?: TenantId;
  sourceLabel?: string;
  sourceAccount?: string;
  sourceModelLabel?: string;
  kind: Kind;
  music?: MusicModelCapabilities;
  options?: VideoOptions[];
  audio?: boolean | "optional";
  // 图片尺寸，以及可以带几张参考图。
  sizes?: string[];
  references?: { min: number; max: number };
  ratios?: string[];
  adaptiveRequiresInput?: boolean;
};
export type Parameters = {
  prompt: string;
  modelId: string;
  title?: string;
  style?: string;
  lyrics?: string;
  custom?: boolean;
  instrumental?: boolean;
  variantId?: string;
  videoMode?: string;
  negativeTags?: string;
  vocalGender?: "m" | "f";
  duration?: number;
  resolution?: string;
  size?: string;
  ratio?: string;
  generateAudio?: boolean;
};
export type Submission = {
  requestId: string;
  kind: Kind;
  params: Parameters;
  images?: string[];
};
export type Task = {
  requestId: string;
  // 提交时用的模型。任务归付款的账号，续查时据此找回是哪个。
  modelId?: string;
  state: "running" | "done" | "failed" | "unknown";
  message?: string;
  count?: number;
  missing?: boolean;
};

import { msg, translate, type MessageDescriptor } from "@coda/i18n";
import type { AudioRequest, ImageRequest, MediaAsset, VideoRequest } from "@coda/providers";
import type { MusicRequest, MusicResult } from "@coda/providers/types";
import { decodeMediaAsset } from "./assets";
import type { GeneratedMedia, MediaGenerationRequest, MediaReference, MediaStorage, MediaType, MusicGenerationRequest, MusicTaskPayload } from "./types";

type MediaProvider = {
  generateImage?(request: ImageRequest): Promise<MediaAsset[]>;
  generateVideo?(request: VideoRequest): Promise<MediaAsset[]>;
  generateAudio?(request: AudioRequest): Promise<MediaAsset[]>;
  generateMusic?(request: MusicRequest): Promise<MusicResult>;
};

function invalid(message: string): never {
  throw Object.assign(new Error(message), { status: 400 });
}

async function prepareRequest<T>(mediaType: MediaType, request: MediaGenerationRequest,
  read: ((reference: MediaReference, type: MediaType, signal?: AbortSignal) => Promise<T>) | undefined, signal?: AbortSignal) {
  const references = async (items: MediaReference[] | undefined, type: MediaType) => {
    if (!items?.length) return items ? [] : undefined;
    if (!read) invalid("参考媒体需要工作目录");
    // ACT: 单次请求顺序读取引用，避免数十个素材同时启动探测或下载。
    const result: T[] = [];
    for (const item of items) result.push(await read(item, type, signal));
    return result;
  };
  const images = await references(request.images, "image");
  if (mediaType === "audio") return {
    type: "audio" as const, model: request.modelId, text: request.prompt, images, audios: await references(request.audios, "audio"),
    duration: request.duration, voice: request.voice, speed: request.speed, volume: request.volume, pitch: request.pitch, language: request.language, format: request.format, sampleRate: request.sampleRate,
  };
  if (mediaType === "image") return {
    type: "image" as const, model: request.modelId, prompt: request.prompt, images,
    mask: (await references(request.mask ? [request.mask] : undefined, "image"))?.[0],
    n: request.n, ratio: request.ratio, size: request.size, quality: request.quality, outputFormat: request.outputFormat,
  };
  return {
    type: "video" as const, model: request.modelId, prompt: request.prompt, images,
    videos: await references(request.videos, "video"), audios: await references(request.audios, "audio"),
    firstFrame: (await references(request.firstFrame ? [request.firstFrame] : undefined, "image"))?.[0],
    lastFrame: (await references(request.lastFrame ? [request.lastFrame] : undefined, "image"))?.[0],
    ratio: request.ratio, resolution: request.resolution, duration: request.duration, generateAudio: request.generateAudio, mode: request.mode,
  };
}

export function createMediaGenerator<TProvider extends MediaProvider>({
  loadProvider, storage, translateMessage = translate, fetchAsset = fetch, outputSizeLimit,
}: {
  loadProvider(request: MediaGenerationRequest, mediaType: MediaType, signal?: AbortSignal): Promise<TProvider>;
  storage?: MediaStorage;
  translateMessage?: (message: string | MessageDescriptor) => string;
  fetchAsset?: typeof fetch;
  outputSizeLimit?: number;
}) {
  async function generate(mediaType: MediaType, request: MediaGenerationRequest, signal?: AbortSignal): Promise<GeneratedMedia[]> {
    signal?.throwIfAborted();
    if (!request.prompt.trim()) invalid("请输入生成提示词");
    if (!storage) invalid("参考媒体需要工作目录");
    const output = await storage.createOutput(request.outputDirectory ?? "assets/generated", signal);
    const provider = await loadProvider(request, mediaType, signal);
    const method = mediaType === "image" ? provider.generateImage : mediaType === "video" ? provider.generateVideo : provider.generateAudio;
    if (typeof method !== "function") invalid(translateMessage(msg`当前模型不支持${translateMessage({ image: "图片", video: "视频", audio: "音频" }[mediaType])}生成`));
    const prepared = await prepareRequest(mediaType, request, storage.read.bind(storage), signal);
    signal?.throwIfAborted();
    try {
      signal?.throwIfAborted();
      const { type, ...parameters } = prepared;
      const assets = type === "audio" ? await provider.generateAudio!(parameters as AudioRequest)
        : type === "image" ? await provider.generateImage!(parameters as ImageRequest) : await provider.generateVideo!(parameters as VideoRequest);
      if (!Array.isArray(assets) || !assets.length) invalid("模型服务未返回生成结果");
      const result: GeneratedMedia[] = [];
      for (const asset of assets) {
        signal?.throwIfAborted();
        const decoded = await decodeMediaAsset(asset, mediaType, signal, translateMessage, fetchAsset, outputSizeLimit);
        signal?.throwIfAborted();
        result.push(await output.save(decoded, signal));
      }
      signal?.throwIfAborted();
      return result;
    } catch (error) {
      await output.rollback();
      throw error;
    }
  }

  async function generateMusic(request: MusicGenerationRequest, provider: TProvider, signal?: AbortSignal): Promise<MusicTaskPayload> {
    signal?.throwIfAborted();
    if (!provider.generateMusic) invalid("当前模型不支持音乐生成");
    if (request.input.op === "lyrics" || request.input.op === "boost_style") {
      const result = await provider.generateMusic({ input: request.input, requestId: request.requestId });
      if (result.kind !== "text" || result.operation !== request.input.op) invalid("音乐任务返回了错误的结果类型");
      return result;
    }
    if (!storage) invalid("保存媒体需要工作目录");
    const output = await storage.createOutput(request.outputDirectory ?? "assets/generated", signal);
    try {
      signal?.throwIfAborted();
      const result = await provider.generateMusic({ input: request.input, requestId: request.requestId });
      if (result.kind !== "media") invalid("音乐任务返回了错误的结果类型");
      if (!result.assets.length) invalid("模型服务未返回生成结果");
      const assets = [];
      for (const asset of result.assets) {
        signal?.throwIfAborted();
        const decoded = await decodeMediaAsset(asset, asset.mediaType, signal, translateMessage, fetchAsset, outputSizeLimit);
        const saved = await output.save({ ...decoded, artifactId: asset.artifactId }, signal);
        assets.push({ ...saved, ...(asset.music ? { music: asset.music } : {}) });
      }
      signal?.throwIfAborted();
      return { kind: "media", assets };
    } catch (error) {
      try { await output.rollback(); }
      catch (rollbackError) {
        if (error instanceof Error) Object.assign(error, { rollbackError });
        else throw new AggregateError([error, rollbackError], "音乐生成及输出回滚失败");
      }
      throw error;
    }
  }

  return { generate, generateMusic };
}

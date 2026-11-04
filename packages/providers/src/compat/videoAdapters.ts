import type { CompatHttpTransport, CompatModelSpec, EndpointStyle, MediaAsset, VideoRequest } from "./types";
import { failure, invalid, malformed, mediaInputToDataOrUrl, resolveModelVendor, resultUrl, safeReason, taskIdSchema } from "./endpoints";
import { findVideoChannelAdapter } from "./videoChannels";

export function assertCompatVideoRequest(model: CompatModelSpec, request: VideoRequest): void {
  assertDeclaredVideoRequest(model, request);
  // 后台 specs 决定可选能力；所属渠道适配器再拦截上游插件必然拒绝的组合，避免预扣后才被上游 400。
  findVideoChannelAdapter(model.modelId)?.assertRequest(request);
}

function assertDeclaredVideoRequest(model: CompatModelSpec, request: VideoRequest): void {
  if (model.type !== "video" || model.protocol !== "newApiVideoAsync" || request.model !== model.modelId) invalid("所选媒体模型或协议不匹配");
  if (request.other && Object.keys(request.other).length) invalid("站点媒体协议不接受扩展参数");
  if (!request.prompt.trim()) invalid("请输入视频提示词");
  const modes = Array.isArray(model.mode) ? model.mode : [];
  const references = Array.isArray(request.mode) ? request.mode : null;
  const declaredReferences = references && modes.some((mode: unknown) => Array.isArray(mode) && mode.length === references.length && mode.every((value, index) => value === references[index]));
  if (request.images?.length || request.videos?.length || request.audios?.length) {
    if (!declaredReferences) invalid("当前视频模型未声明通用参考素材能力");
    for (const [name, items] of [["image", request.images], ["video", request.videos], ["audio", request.audios]] as const) {
      const limit = references!.find(value => value.startsWith(`${name}Reference:`));
      if ((items?.length ?? 0) > (limit ? Number(limit.split(":")[1]) : 0)) invalid("参考素材数量超出模型声明");
    }
  }
  const capabilities = model as CompatModelSpec & { ratio?: string[]; watermark?: boolean };
  const ratios = capabilities.ratio ?? model.imageRatios;
  if (request.ratio !== undefined && !ratios?.includes(request.ratio)) invalid("当前视频模型未声明比例或水印参数");
  if (request.watermark !== undefined && capabilities.watermark !== true) invalid("当前视频模型未声明比例或水印参数");
  const mode = request.mode ?? (request.lastFrame ? "endFrameOptional" : request.firstFrame ? "singleImage" : "text");
  if (Array.isArray(mode) ? !declaredReferences : typeof mode !== "string" || !modes.includes(mode)) invalid("所选视频生成方式未在模型目录中声明");
  const first = request.firstFrame;
  const last = request.lastFrame;
  if (mode === "text" && (first || last)) invalid("文生视频不能携带首尾帧");
  if (mode === "singleImage" && (!first || last)) invalid("单图生成需要一张首帧且不能使用尾帧");
  if (mode === "startEndRequired" && (!first || !last)) invalid("首尾帧生成需要同时提供首帧和尾帧");
  if (mode === "endFrameOptional" && !first) invalid("该生成方式需要提供首帧");
  if (mode === "startFrameOptional" && !first && !last) invalid("该生成方式至少需要一帧图片");
  if (request.duration !== undefined || request.resolution !== undefined) {
    if (!model.durationResolutionMap?.length) invalid("当前视频模型未声明时长或分辨率能力");
    // 条目声明 modes 时只适用于这些生成方式。
    const entries = model.durationResolutionMap.filter(entry => !entry.modes || (typeof mode === "string" && entry.modes.includes(mode)));
    if (!entries.some(entry => (request.duration === undefined || entry.duration.includes(request.duration)) && (request.resolution === undefined || entry.resolution.includes(request.resolution)))) invalid("所选视频时长与分辨率组合未在模型目录中声明");
  }
  if (request.generateAudio !== undefined && model.audio !== "optional" && (model.audio !== true || !request.generateAudio)) invalid("当前视频模型未声明可选音频能力");
}

export function buildSeedanceArkPayload(request: VideoRequest) {
  return {
    model: request.model,
    content: [
      { type: "text", text: request.prompt.trim() },
      ...(request.firstFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.firstFrame, "image") }, role: "first_frame" }] : []),
      ...(request.lastFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.lastFrame, "image") }, role: "last_frame" }] : []),
      ...(request.images ?? []).map(image => ({ type: "image_url", image_url: { url: mediaInputToDataOrUrl(image, "image") }, role: "reference_image" })),
    ],
    ...(request.duration === undefined ? {} : { duration: request.duration }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark }),
  };
}

export function buildHailuoOfficialPayload(request: VideoRequest) {
  return {
    model: request.model, prompt: request.prompt.trim(),
    ...(request.firstFrame ? { first_frame_image: mediaInputToDataOrUrl(request.firstFrame, "image") } : {}),
    ...(request.lastFrame ? { last_frame_image: mediaInputToDataOrUrl(request.lastFrame, "image") } : {}),
    ...(request.images?.length ? { subject_reference: [{ type: "character", image: request.images.map(image => mediaInputToDataOrUrl(image, "image")) }] } : {}),
    ...(request.duration === undefined ? {} : { duration: request.duration }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
  };
}

export function buildUnifiedVideoPayload(request: VideoRequest) {
  const first = request.firstFrame ? mediaInputToDataOrUrl(request.firstFrame, "image") : undefined;
  const last = request.lastFrame ? mediaInputToDataOrUrl(request.lastFrame, "image") : undefined;
  const content = [
    ...(first ? [{ type: "image_url", image_url: { url: first }, role: "first_frame" }] : []),
    ...(last ? [{ type: "image_url", image_url: { url: last }, role: "last_frame" }] : []),
    ...(request.images ?? []).map(image => ({ type: "image_url", image_url: { url: mediaInputToDataOrUrl(image, "image") }, role: "reference_image" })),
    ...(request.videos ?? []).map(video => ({ type: "video_url", video_url: { url: mediaInputToDataOrUrl(video, "video") }, role: "reference_video" })),
    ...(request.audios ?? []).map(audio => ({ type: "audio_url", audio_url: { url: mediaInputToDataOrUrl(audio, "audio") }, role: "reference_audio" })),
  ];
  const metadata = {
    ...(content.length ? { content } : {}),
    ...(first ? { first_frame_image: first } : {}),
    ...(last ? { last_frame_image: last } : {}),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark, aigc_watermark: request.watermark }),
  };
  return {
    model: request.model, prompt: request.prompt,
    ...(request.duration === undefined ? {} : { duration: request.duration, seconds: String(request.duration) }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
    ...(first ? { first_frame_image: first } : {}),
    ...(last ? { last_frame_image: last } : {}),
    ...(content.length ? { content } : {}),
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark }),
    ...(Object.keys(metadata).length ? { metadata } : {}),
  };
}

type VideoResponse = { id?: unknown; task_id?: unknown; status?: unknown; fail_reason?: unknown; error?: { message?: unknown }; base_resp?: { status_code?: unknown; status_msg?: unknown }; content?: { video_url?: unknown }; output?: { video_url?: unknown }; data?: { video_url?: unknown }; file?: { download_url?: unknown }; file_id?: unknown; download_url?: unknown; video_url?: unknown };

function parseVideoResponse(raw: unknown, expectedTaskId?: string, submission = false, allowMissingStatus = false) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) malformed("视频任务响应或标识无效");
  const task = raw as VideoResponse;
  if (task.base_resp?.status_code !== undefined && task.base_resp.status_code !== 0) {
    const reason = safeReason(typeof task.base_resp.status_msg === "string" ? task.base_resp.status_msg : "");
    throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
  }
  const id = task.id ?? task.task_id;
  if ((submission || id !== undefined) && !taskIdSchema.safeParse(id).success) malformed("视频任务响应或标识无效");
  if (expectedTaskId !== undefined && id !== undefined && id !== expectedTaskId) malformed("视频任务响应或标识无效");
  if (submission && allowMissingStatus && task.status === undefined) return { task, id: id as string, complete: false };
  if (typeof task.status !== "string" || !task.status.length || task.status.length > 64) malformed("视频任务返回了异常状态");
  const status = task.status.toLowerCase();
  if (["failed", "fail", "failure", "error", "rejected", "cancelled", "canceled", "expired", "blocked"].includes(status)) {
    const message = task.error?.message ?? task.fail_reason;
    const reason = safeReason(typeof message === "string" ? message : "");
    throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
  }
  if (["succeeded", "completed", "success", "done"].includes(status)) return { task, id: id as string, complete: true };
  if (!["queued", "pending", "processing", "in_progress", "running", "submitted", "not_start", "queueing", "preparing"].includes(status)) malformed("视频任务返回了异常状态");
  return { task, id: id as string, complete: false };
}

function videoAsset(url: unknown, mimeType = "video/mp4"): MediaAsset[] {
  return [{ mediaType: "video", type: "url", url: resultUrl(url), mimeType }];
}

async function videoArtifacts(transport: CompatHttpTransport, taskId: string, task: VideoResponse): Promise<MediaAsset[]> {
  const direct = task.content?.video_url ?? task.video_url ?? task.output?.video_url ?? task.data?.video_url ?? task.download_url ?? task.file?.download_url;
  if (direct !== undefined && direct !== null) return videoAsset(direct);
  if (task.file_id !== undefined && task.file_id !== null) {
    if (!taskIdSchema.safeParse(task.file_id).success) malformed("视频文件标识无效");
    const raw = await transport.json(`/v1/files/retrieve?file_id=${encodeURIComponent(task.file_id as string)}`, true) as VideoResponse;
    if (raw?.base_resp?.status_code !== undefined && raw.base_resp.status_code !== 0) {
      const reason = safeReason(typeof raw.base_resp.status_msg === "string" ? raw.base_resp.status_msg : "");
      throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
    }
    return videoAsset(raw?.file?.download_url ?? raw?.download_url);
  }
  const raw = await transport.json(`/v1/tasks/${encodeURIComponent(taskId)}/artifacts`, true) as { artifacts?: { type?: unknown; content_url?: unknown; mime_type?: unknown }[] };
  if (!Array.isArray(raw?.artifacts)) malformed("视频结果格式无效");
  const item = raw.artifacts.find(value => value && value.type === "video" && value.content_url);
  if (!item) malformed("视频结果缺少视频下载地址");
  return videoAsset(item.content_url, typeof item.mime_type === "string" ? item.mime_type.trim().toLowerCase() || "video/mp4" : "video/mp4");
}

function paths(model: CompatModelSpec, endpointStyle?: EndpointStyle) {
  if (endpointStyle !== "official") return { submit: "/v1/videos", status: (id: string) => `/v1/videos/${encodeURIComponent(id)}`, vendor: "unified" };
  const vendor = resolveModelVendor(model.modelId, model.type, model.protocol, model.vendor);
  if (vendor === "seedance") return { submit: "/api/v3/contents/generations/tasks", status: (id: string) => `/api/v3/contents/generations/tasks/${encodeURIComponent(id)}`, vendor };
  if (vendor === "hailuo") return { submit: "/v1/video_generation", status: (id: string) => `/v1/query/video_generation?task_id=${encodeURIComponent(id)}`, vendor };
  return invalid("当前视频模型不支持官方端口");
}

export async function recoverCompatVideo(transport: CompatHttpTransport, model: CompatModelSpec, taskId: string, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  if (!taskIdSchema.safeParse(taskId).success) invalid("上游视频任务标识无效");
  const path = paths(model, endpointStyle).status(taskId);
  const deadline = Date.now() + 24 * 60 * 60 * 1000;
  let transientFailures = 0;
  while (true) {
    transport.signal?.throwIfAborted();
    try {
      const result = parseVideoResponse(await transport.json(path, true), taskId);
      if (result.complete) return await videoArtifacts(transport, taskId, result.task);
      transientFailures = 0;
    } catch (error) {
      if (!transport.isTransientPollError(error) || ++transientFailures >= 5 || Date.now() >= deadline) throw error;
    }
    if (Date.now() >= deadline) throw failure("视频任务等待结果超时", 503, { recoveryAfter: true });
    await transport.wait();
  }
}

export async function executeCompatVideo(transport: CompatHttpTransport, model: CompatModelSpec, request: VideoRequest, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  assertCompatVideoRequest(model, request);
  const adapter = findVideoChannelAdapter(request.model);
  if (adapter && endpointStyle === "official") invalid("该渠道模型仅支持统一视频接口，不能使用厂商原生接口");
  const route = paths(model, endpointStyle);
  const payload = route.vendor === "seedance" ? buildSeedanceArkPayload(request)
    : route.vendor === "hailuo" ? buildHailuoOfficialPayload(request)
      : adapter ? adapter.buildPayload(request) : buildUnifiedVideoPayload(request);
  const result = parseVideoResponse(await transport.json(route.submit, false, payload), undefined, true, endpointStyle === "official");
  await transport.reportTask?.(result.id);
  if (result.complete) return videoArtifacts(transport, result.id, result.task);
  return recoverCompatVideo(transport, model, result.id, endpointStyle);
}

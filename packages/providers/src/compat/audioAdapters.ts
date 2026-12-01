import { z } from "zod";
import { matchStemName, musicInputForModelSchema, pairMusicModels, resolveMusicVariant } from "@coda/music";
import type { AudioRequest, CompatHttpTransport, CompatModelSpec, EndpointStyle, MediaAsset, MusicAsset, MusicRequest, MusicResult } from "./types";
import { failure, invalid, malformed, mediaInputToDataOrUrl, resolveModelVendor, resultUrl, safeReason, taskIdSchema } from "./endpoints";

export const audioFormats = { mp3: "audio/mpeg", opus: "audio/opus", ogg_opus: "audio/ogg", aac: "audio/aac", flac: "audio/flac", wav: "audio/wav", pcm: "audio/pcm" } as const;

const musicResponseSchema = z.object({ task_id: taskIdSchema, status: z.string().min(1).max(64), fail_reason: z.string().nullish(), error: z.object({ code: z.string().nullish(), message: z.string().nullish() }).nullish() });
const musicTaskDetailsSchema = z.object({ action: z.string().optional(), result: z.object({ text: z.string().nullish(), lyrics: z.array(z.object({ title: z.string().nullish(), text: z.string().nullish() })).optional(), clips: z.array(z.object({ index: z.number().int().nonnegative().safe(), audio_artifact: z.string().nullish(), image_artifact: z.string().nullish(), title: z.string().nullish(), lyrics: z.string().nullish(), tags: z.string().nullish(), duration: z.number().finite().nonnegative().nullish() })).optional(), files: z.array(z.object({ artifact: z.string().trim().min(1), type: z.string().nullish(), label: z.string().nullish() })).optional(), metadata: z.object({ title: z.string().nullish() }).optional() }).optional() });
const artifactsSchema = z.object({ artifacts: z.array(z.object({ type: z.string(), content_url: z.string().nullish(), mime_type: z.string().nullish() })) });

function musicSourceClips(result: z.infer<typeof musicTaskDetailsSchema>["result"]) {
  const clips = result?.clips ?? [];
  const indices = new Set(clips.map(clip => clip.index));
  if (indices.size !== clips.length) malformed("音乐作品索引重复");
  const sources = clips.map(clip => ({ index: clip.index, artifact: clip.audio_artifact }));
  let index = 0;
  for (const file of result?.files ?? []) {
    if (file.type !== "audio") continue;
    while (indices.has(index)) index++;
    indices.add(index);
    sources.push({ index, artifact: file.artifact });
    index++;
  }
  if (new Set(sources.filter(source => source.artifact).map(source => source.artifact)).size !== sources.filter(source => source.artifact).length) malformed("音乐音频产物重复");
  return sources;
}

export function assertCompatAudioRequest(model: CompatModelSpec, request: AudioRequest): void {
  if (model.type !== "audio" || !["openaiSpeech", "newApiMusicAsync"].includes(model.protocol) || request.model !== model.modelId) invalid("所选媒体模型或协议不匹配");
  if (request.other && Object.keys(request.other).length) invalid("站点媒体协议不接受扩展参数");
  if (model.music) invalid("音乐模型必须使用音乐请求");
  if (!(request.text ?? request.prompt ?? "").trim()) invalid("请输入语音文本");
  if (request.duration !== undefined && (!Number.isFinite(request.duration) || request.duration <= 0 || request.duration > 3600)) invalid("语音时长须大于 0 且不超过 3600 秒");
  if (request.format !== undefined && (!Object.hasOwn(audioFormats, request.format) || (model.formats?.length && !model.formats.includes(request.format)))) invalid("语音格式无效");
  if (vendorFor(model) === "seedAudio") {
    const maxRefs = model.maxReferences ?? 1;
    if ((request.images?.length ?? 0) + (request.audios?.length ?? 0) > maxRefs) invalid("语音参考图片和参考音频数量超出模型限制");
    const allowedSampleRates = model.sampleRates?.length ? model.sampleRates : [8000, 16000, 22050, 24000, 32000, 44100, 48000];
    if (request.sampleRate !== undefined && !allowedSampleRates.includes(request.sampleRate)) invalid("语音采样率无效");
    if (request.speed !== undefined && (!Number.isFinite(request.speed) || request.speed < 0.5 || request.speed > 2)) invalid("语音速度须在 0.5 到 2 倍之间");
    if (request.volume !== undefined && (!Number.isFinite(request.volume) || Math.abs(request.volume) > 20 * Math.log10(2))) invalid("语音音量无效");
    if (request.pitch !== undefined && (!Number.isFinite(request.pitch) || request.pitch < -12 || request.pitch > 12)) invalid("语音音调无效");
    if (request.voice !== undefined && model.voices?.length && !model.voices.some(item => item.voice === request.voice)) invalid("所选音色未在模型目录中声明");
    return;
  }
  if (request.images?.length || request.audios?.length) invalid("语音协议不支持参考图片或参考音频");
  if (request.volume !== undefined || request.pitch !== undefined || request.language !== undefined || request.sampleRate !== undefined || request.emotion !== undefined || request.normalizeText !== undefined || request.bitrateKbps !== undefined) invalid("语音协议不支持这些高级音频参数");
  if (model.protocol === "newApiMusicAsync" && (request.voice !== undefined || request.speed !== undefined)) invalid("当前音乐协议不支持音色或语速参数");
  if (request.voice !== undefined && model.voices?.length && !model.voices.some(item => item.voice === request.voice)) invalid("所选音色未在模型目录中声明");
  if (request.speed !== undefined && (!Number.isFinite(request.speed) || request.speed < 0.25 || request.speed > 4)) invalid("语音速度须在 0.25 到 4 倍之间");
}

export function assertCompatMusicRequest(model: CompatModelSpec, request: MusicRequest): void {
  if (model.type !== "audio" || model.protocol !== "newApiMusicAsync" || !model.music || model.modelId !== model.music.modelId) invalid("所选模型未声明音乐能力");
  if (!taskIdSchema.safeParse(request.requestId).success || !musicInputForModelSchema(model.music).safeParse(request.input).success) invalid("音乐请求不符合模型能力");
}

export function validateCompatMusicModelPair(generate: CompatModelSpec, cover: CompatModelSpec): void {
  if (generate.type !== "audio" || cover.type !== "audio" || generate.protocol !== "newApiMusicAsync" || cover.protocol !== "newApiMusicAsync" || !generate.music || !cover.music || generate.modelId !== generate.music.modelId || cover.modelId !== cover.music.modelId || !pairMusicModels(generate.music, cover.music)) invalid("音乐生成和翻唱模型不匹配");
}

function musicStatus(value: unknown, expectedTaskId?: string) {
  const parsed = musicResponseSchema.safeParse(value);
  if (!parsed.success || (expectedTaskId !== undefined && parsed.data.task_id !== expectedTaskId)) malformed("音乐任务响应或标识无效");
  const task = parsed.data;
  const status = task.status.toLowerCase();
  if (["failed", "failure", "error", "rejected", "cancelled", "canceled", "expired", "blocked"].includes(status)) {
    const reason = safeReason(task.error?.message ?? task.fail_reason ?? "");
    throw failure(`上游音乐生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
  }
  if (["succeeded", "completed", "success"].includes(status)) return true;
  if (!["queued", "pending", "waiting", "processing", "in_progress", "running", "submitted", "not_start", "queueing", "queuing"].includes(status)) malformed("音乐任务返回了异常状态");
  return false;
}

async function poll<T>(transport: CompatHttpTransport, label: string, read: () => Promise<T | null>): Promise<T> {
  const deadline = Date.now() + 24 * 60 * 60 * 1000;
  let failures = 0;
  while (true) {
    transport.signal?.throwIfAborted();
    try {
      const result = await read();
      if (result !== null) return result;
      failures = 0;
    } catch (error) {
      if (!transport.isTransientPollError(error) || ++failures >= 5 || Date.now() >= deadline) throw error;
    }
    if (Date.now() >= deadline) throw failure(`${label}等待结果超时`, 503, { recoveryAfter: true });
    await transport.wait();
  }
}

async function audioBytes(response: Response, maxBytes: number) {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) { await response.body?.cancel(); invalid("语音结果超过大小限制", 413); }
  const reader = response.body?.getReader();
  if (!reader) malformed("语音接口未返回音频内容");
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > maxBytes) invalid("语音结果超过大小限制", 413);
      chunks.push(value);
    }
  } finally { await reader.cancel(); }
  if (!size) malformed("语音接口返回了空音频");
  return Buffer.concat(chunks, size);
}

function seedAsset(value: unknown, limit: number): MediaAsset {
  if (typeof value !== "string") malformed("语音结果缺少音频地址");
  const match = /^data:(audio\/[a-z0-9.+-]+);base64,([a-z0-9+/]+={0,2})$/i.exec(value);
  if (match) {
    if (Math.floor(match[2]!.length * 3 / 4) > limit) invalid("语音结果超过大小限制", 413);
    return { mediaType: "audio", type: "base64", mimeType: match[1]!, data: match[2]! };
  }
  return { mediaType: "audio", type: "url", url: resultUrl(value) };
}

async function unifiedAudioArtifacts(transport: CompatHttpTransport, taskId: string): Promise<MediaAsset[]> {
  const result = artifactsSchema.safeParse(await transport.json(`/music/v1/tasks/${encodeURIComponent(taskId)}/artifacts`, true));
  if (!result.success) malformed("音乐结果格式无效");
  const item = result.data.artifacts.find(item => item.type === "audio" && item.content_url);
  if (!item) malformed("音乐结果缺少音频下载地址");
  return [{ mediaType: "audio", type: "url", url: resultUrl(item.content_url), mimeType: item.mime_type?.trim().toLowerCase() || "audio/mpeg" }];
}

async function unifiedMusicResult(transport: CompatHttpTransport, taskId: string, raw: unknown): Promise<MusicResult> {
  const parsedTask = musicTaskDetailsSchema.safeParse(raw);
  if (!parsedTask.success) malformed("音乐任务结果格式无效");
  const task = parsedTask.data;
  if (task.action === "lyrics" || task.action === "boost_style") {
    const versions = (task.result?.lyrics ?? []).flatMap(item => item.text?.trim() ? [{ ...(item.title ? { title: item.title } : {}), text: item.text }] : []);
    if (task.result?.text?.trim()) versions.push({ text: task.result.text });
    if (!versions.length) throw failure("任务已完成，但未收到文本结果，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
    return { kind: "text", operation: task.action, versions };
  }
  const result = z.object({ artifacts: z.array(z.object({ type: z.enum(["audio", "image", "video"]), content_url: z.string().nullish(), mime_type: z.string().nullish(), key: z.string().trim().min(1) }).passthrough()) }).safeParse(await transport.json(`/music/v1/tasks/${encodeURIComponent(taskId)}/artifacts`, true));
  if (!result.success) malformed("音乐结果格式无效");
  if (new Set(result.data.artifacts.map(item => item.key)).size !== result.data.artifacts.length) malformed("音乐产物标识重复");
  const artifacts = new Map(result.data.artifacts.map(item => [item.key, item]));
  const expected = [...(task.result?.clips ?? []).flatMap(clip => [...(clip.audio_artifact ? [{ key: clip.audio_artifact, type: "audio" }] : []), ...(clip.image_artifact ? [{ key: clip.image_artifact, type: "image" }] : [])]), ...(task.result?.files ?? []).map(file => ({ key: file.artifact, type: file.type }))];
  if ((task.result?.clips ?? []).some(clip => !clip.audio_artifact || clip.audio_artifact !== clip.audio_artifact.trim()) || !result.data.artifacts.some(item => item.type === "audio" && item.content_url) || expected.some(item => { const artifact = artifacts.get(item.key); return !artifact?.content_url || (item.type && artifact.type !== item.type); })) throw failure("任务已完成，但部分音乐产物不可用，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
  const sourceClips = musicSourceClips(task.result);
  const assets: MusicAsset[] = result.data.artifacts.map(item => {
    const clip = task.result?.clips?.find(value => value.audio_artifact === item.key || value.image_artifact === item.key);
    const file = task.result?.files?.find(value => value.artifact === item.key);
    const clipIndex = clip?.index ?? sourceClips.find(source => source.artifact === item.key)?.index;
    return { type: "url", artifactId: item.key, mediaType: item.type, url: resultUrl(item.content_url), mimeType: item.mime_type?.trim().toLowerCase() || ({ audio: "audio/mpeg", image: "image/jpeg", video: "video/mp4" })[item.type], music: { upstreamTaskId: taskId, ...(clipIndex === undefined ? {} : { clip: clipIndex, songId: String(clipIndex) }), ...((clip?.title || task.result?.metadata?.title) ? { title: clip?.title || task.result?.metadata?.title || undefined } : {}), ...(clip?.lyrics ? { lyrics: clip.lyrics } : {}), ...(clip?.tags ? { tags: clip.tags } : {}), ...(clip?.duration == null ? {} : { duration: clip.duration }), ...(file?.label ? { stemName: file.label } : {}) } };
  });
  return { kind: "media", assets };
}

function vendorFor(model: CompatModelSpec) {
  return resolveModelVendor(model.modelId, model.type, model.protocol, model.vendor);
}

function officialMusicAssets(vendor: string, raw: any, taskId: string, limit: number): MusicAsset[] | null {
  if (vendor === "suno") {
    const status = String(raw?.status ?? raw?.data?.status ?? "").toLowerCase();
    if (["failed", "failure", "error"].includes(status)) throw failure("上游音乐生成未成功", 400, { upstreamTerminal: true });
    if (!["success", "succeeded", "completed"].includes(status)) {
      if (["queued", "pending", "processing", "running", "submitted", "not_start", "queueing", "in_progress"].includes(status)) return null;
      malformed("音乐任务返回了异常状态");
    }
    const clips = raw?.data?.data;
    if (!Array.isArray(clips) || !clips.length) throw failure("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
    const assets: MusicAsset[] = [];
    for (const [index, clip] of clips.entries()) {
      if (!clip || typeof clip.audio_url !== "string") throw failure("任务已完成，但部分音乐产物不可用，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
      const music = { upstreamTaskId: taskId, clip: index, songId: String(index), ...(typeof clip.title === "string" ? { title: clip.title } : {}), ...(typeof clip.tags === "string" ? { tags: clip.tags } : {}), ...(typeof clip.prompt === "string" ? { lyrics: clip.prompt } : {}), ...(typeof clip.duration === "number" && Number.isFinite(clip.duration) && clip.duration >= 0 ? { duration: clip.duration } : {}) };
      assets.push({ mediaType: "audio", type: "url", url: resultUrl(clip.audio_url), mimeType: "audio/mpeg", artifactId: `${index}:audio`, music });
      if (clip.image_url) assets.push({ mediaType: "image", type: "url", url: resultUrl(clip.image_url), mimeType: "image/jpeg", artifactId: `${index}:image`, music });
    }
    return assets;
  }
  if (vendor === "minimaxMusic") {
    if (raw?.base_resp?.status_code && raw.base_resp.status_code !== 0) throw failure("上游音乐生成未成功", 400, { upstreamTerminal: true });
    const audio = raw?.data?.audio;
    if (typeof audio === "string" && audio) {
      if (/^https?:\/\//i.test(audio)) return [{ mediaType: "audio", type: "url", url: resultUrl(audio), mimeType: "audio/mpeg", artifactId: `${taskId}:audio` }];
      if (!/^(?:[a-f0-9]{2})+$/i.test(audio)) malformed("音乐音频内容无效");
      if (audio.length / 2 > limit) invalid("音乐结果超过大小限制", 413);
      return [{ mediaType: "audio", type: "base64", data: Buffer.from(audio, "hex").toString("base64"), mimeType: "audio/mpeg", artifactId: `${taskId}:audio` }];
    }
    const status = String(raw?.status ?? raw?.data?.status ?? "").toLowerCase();
    if (["failed", "failure", "error"].includes(status)) throw failure("上游音乐生成未成功", 400, { upstreamTerminal: true });
    if (["success", "succeeded", "completed"].includes(status)) throw failure("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
    if (status && !["queued", "pending", "processing", "running", "submitted", "preparing", "in_progress"].includes(status)) malformed("音乐任务返回了异常状态");
    return null;
  }
  if (raw?.error) throw failure("上游音乐生成未成功", 400, { upstreamTerminal: true });
  if (raw?.done === false) return null;
  const predictions = raw?.predictions ?? raw?.response?.predictions;
  if (Array.isArray(predictions)) {
    const assets: MusicAsset[] = predictions.map((item: any, index: number) => {
      const data = item?.bytesBase64Encoded ?? item?.audioContent;
      if (typeof data !== "string" || !data || !/^[a-z0-9+/]+={0,2}$/i.test(data)) malformed("音乐音频内容无效");
      if (Math.floor(data.length * 3 / 4) > limit) invalid("音乐结果超过大小限制", 413);
      return { mediaType: "audio", type: "base64", data, mimeType: typeof item.mimeType === "string" && item.mimeType.startsWith("audio/") ? item.mimeType : "audio/wav", artifactId: `${taskId}:${index}` };
    });
    if (!assets.length) malformed("音乐结果缺少音频内容");
    return assets;
  }
  if (raw?.done === true) throw failure("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交", 400, { code: "E_RESULT_MISSING", upstreamTerminal: true });
  return null;
}

async function recoverOfficialMusic(transport: CompatHttpTransport, model: CompatModelSpec, taskId: string): Promise<MusicResult> {
  const vendor = vendorFor(model);
  const path = vendor === "suno" ? `/suno/fetch/${encodeURIComponent(taskId)}` : vendor === "minimaxMusic" ? `/v1/query/music_generation?task_id=${encodeURIComponent(taskId)}` : `/v1beta/${taskId.split("/").map(encodeURIComponent).join("/")}`;
  return poll(transport, "音乐任务", async () => {
    const raw = await transport.json(path, true);
    const assets = officialMusicAssets(vendor, raw, taskId, transport.outputSizeLimit);
    return assets ? { kind: "media" as const, assets } : null;
  });
}

export async function recoverCompatMusic(transport: CompatHttpTransport, model: CompatModelSpec, identifier: { taskId: string } | { requestId: string }, hasPartnerTransport: boolean, endpointStyle?: EndpointStyle): Promise<MusicResult> {
  if ("requestId" in identifier) {
    if (!hasPartnerTransport) throw failure("按请求标识恢复需要伙伴会话认证，当前媒体凭据不支持", 501);
    const requestId = taskIdSchema.parse(identifier.requestId);
    const taskId = await poll(transport, "音乐请求", async () => {
      const result = z.discriminatedUnion("status", [z.object({ status: z.literal("pending"), task_id: z.null() }), z.object({ status: z.enum(["running", "succeeded", "failed"]), task_id: taskIdSchema })]).safeParse(await transport.json(`/api/partner/coda/v1/tasks?idempotency_key=${encodeURIComponent(requestId)}`, true));
      if (!result.success) malformed("音乐请求查询响应无效");
      return result.data.task_id;
    });
    await transport.reportTask?.(taskId);
    return recoverCompatMusic(transport, model, { taskId }, hasPartnerTransport, endpointStyle);
  }
  const taskId = taskIdSchema.parse(identifier.taskId);
  if (endpointStyle === "official" && ["suno", "minimaxMusic", "lyria"].includes(vendorFor(model))) return recoverOfficialMusic(transport, model, taskId);
  return poll(transport, "音乐任务", async () => {
    const raw = await transport.json(`/music/v1/tasks/${encodeURIComponent(taskId)}`, true);
    return musicStatus(raw, taskId) ? unifiedMusicResult(transport, taskId, raw) : null;
  });
}

export async function recoverCompatAudio(transport: CompatHttpTransport, model: CompatModelSpec, taskId: string, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  const isSeedAudio = vendorFor(model) === "seedAudio";
  if (!taskIdSchema.safeParse(taskId).success) invalid(isSeedAudio ? "上游语音任务标识无效" : "上游音乐任务标识无效");
  if (isSeedAudio) return poll(transport, "语音任务", async () => {
    const result: any = await transport.json("/v1/tts/getAudioStatus", true, { taskICode: taskId });
    const status = result?.status ?? result?.data?.status;
    if (typeof status !== "string") malformed("语音任务返回了异常状态");
    const normalized = status.toLowerCase();
    if (["success", "completed", "succeeded"].includes(normalized)) return [seedAsset(result.data?.data ?? result.data?.audio_url ?? result.data?.url ?? result.audio_url ?? result.url, transport.outputSizeLimit)];
    if (["failed", "failure", "error", "rejected", "cancelled", "canceled"].includes(normalized)) throw failure("上游语音生成未成功", 400, { upstreamTerminal: true });
    if (!["queued", "pending", "processing", "in_progress", "running", "submitted", "not_start", "queueing"].includes(normalized)) malformed("语音任务返回了异常状态");
    return null;
  });
  if (endpointStyle === "official" && ["suno", "minimaxMusic", "lyria"].includes(vendorFor(model))) {
    const result = await recoverOfficialMusic(transport, model, taskId);
    if (result.kind !== "media") malformed("音乐任务未返回音频");
    return result.assets.filter(asset => asset.mediaType === "audio");
  }
  return poll(transport, "音乐任务", async () => musicStatus(await transport.json(`/music/v1/tasks/${encodeURIComponent(taskId)}`, true), taskId) ? unifiedAudioArtifacts(transport, taskId) : null);
}

async function executeOfficialMusic(transport: CompatHttpTransport, model: CompatModelSpec, input: { prompt?: string; lyrics?: string; negativeTags?: string; op?: string; title?: string; style?: string; mode?: string; instrumental?: boolean }, requestId?: string): Promise<MusicResult> {
  const vendor = vendorFor(model);
  const path = vendor === "suno" ? `/suno/submit/${input.op === "lyrics" ? "lyrics" : "music"}` : vendor === "minimaxMusic" ? "/v1/music_generation" : `/v1beta/models/${encodeURIComponent(model.modelId)}:predict`;
  const body = vendor === "suno" ? { model: model.modelId, prompt: input.prompt ?? input.lyrics ?? "", ...(input.title === undefined ? {} : { title: input.title }), ...(input.style === undefined ? {} : { tags: input.style }), ...(input.mode === undefined ? {} : { custom_mode: input.mode === "custom" }), ...(input.instrumental === undefined ? {} : { instrumental: input.instrumental }) } : vendor === "minimaxMusic" ? { model: model.modelId, prompt: input.prompt ?? input.style ?? "", lyrics: input.lyrics ?? "", audio_setting: { sample_rate: 44100, bitrate: 128000, format: "mp3" }, output_format: "url" } : { instances: [{ prompt: input.prompt ?? input.style ?? "", ...(input.negativeTags ? { negative_prompt: input.negativeTags } : {}) }], parameters: { sample_count: 1 } };
  const raw: any = await transport.json(path, false, body, requestId);
  const assets = vendor === "suno" ? null : officialMusicAssets(vendor, raw, requestId ?? model.modelId, transport.outputSizeLimit);
  if (assets) return { kind: "media", assets };
  const taskId = vendor === "suno" ? raw?.data : vendor === "minimaxMusic" ? raw?.task_id ?? raw?.data?.task_id : raw?.name;
  if (!taskIdSchema.safeParse(taskId).success) malformed("音乐任务提交未返回有效的任务标识");
  await transport.reportTask?.(taskId);
  return recoverOfficialMusic(transport, model, taskId);
}

export async function executeCompatMusic(transport: CompatHttpTransport, model: CompatModelSpec, request: MusicRequest, endpointStyle?: EndpointStyle): Promise<MusicResult> {
  assertCompatMusicRequest(model, request);
  const input = request.input;
  if (endpointStyle === "official" && ["suno", "minimaxMusic", "lyria"].includes(vendorFor(model))) return executeOfficialMusic(transport, model, input, request.requestId);
  const capability = resolveMusicVariant(model.music!, input.variantId);
  const params: Record<string, unknown> = { ...(capability.version ? { version: capability.version } : {}), ...(capability.routePreference ? { route_preference: capability.routePreference } : {}) };
  const names: Record<string, string> = { title: "title", style: input.op === "speech" ? "tags" : "style", lyrics: "lyrics", fullLyrics: "full_lyrics", instrumental: "instrumental", negativeTags: "negative_tags", vocalGender: "vocal_gender", styleWeight: "style_weight", weirdnessConstraint: "weirdness_constraint", audioWeight: "audio_weight", duration: "duration", continueAt: "continue_at", infillStartS: "start_s", infillEndS: "end_s", stemName: "stem_name", soundLoop: "sound_loop", soundTempo: "sound_tempo", soundKey: "sound_key", grabLyrics: "grab_lyrics", backgroundMusic: "background_music" };
  for (const [key, name] of Object.entries(names)) {
    let val = (input as Record<string, unknown>)[key];
    if (val === undefined) continue;
    if ((key === "infillStartS" || key === "infillEndS") && typeof val === "number" && Number.isFinite(val)) {
      val = Math.round(val * 100) / 100;
    } else if (key === "stemName" && typeof val === "string") {
      val = matchStemName(val) ?? val;
    } else if (key === "soundKey" && typeof val === "string") {
      const trimmed = val.trim();
      if (!trimmed || trimmed.toLowerCase() === "any") continue;
      val = capability.soundKeys?.find(item => item.toLowerCase() === trimmed.toLowerCase()) ?? trimmed;
    }
    params[name] = val;
  }
  if (input.mode) params.custom_mode = input.mode === "custom";
  if (input.variety !== undefined) params.variety = ["off", "low", "normal", "high", "max"][input.variety];
  const body: Record<string, unknown> = { model: input.modelId, action: input.op, params, ...(input.prompt === undefined ? {} : { prompt: input.prompt }) };
  if (input.sources?.length) {
    const upload = input.sources[0]!.kind === "upload";
    const plural = input.op === "mashup" || input.op === "inspire" || input.op === "generate";
    const directSourcePattern = /^msrc_[0-9a-f]{32}$/;
    const isDirect = upload && input.sources.every(source => source.kind === "upload" && directSourcePattern.test(source.uploadId));
    if (isDirect) {
      const directSources = input.sources.map(source => ({ source_id: (source as { kind: "upload"; uploadId: string }).uploadId }));
      body[plural ? "direct_sources" : "direct_source"] = plural ? directSources : directSources[0];
    } else {
      const sources = [];
      for (const source of input.sources) {
        if (source.kind === "upload") sources.push({ upload_id: source.uploadId });
        else {
          const raw = await transport.json(`/music/v1/tasks/${encodeURIComponent(source.taskId)}`, true);
          const task = musicTaskDetailsSchema.safeParse(raw);
          if (!musicStatus(raw, source.taskId) || !task.success) invalid("来源作品不可用");
          const artifact = musicSourceClips(task.data.result).find(clip => clip.index === source.clip)?.artifact;
          if (!taskIdSchema.safeParse(artifact).success) invalid("来源作品不可用");
          sources.push({ task_id: source.taskId, artifact });
        }
      }
      body[upload ? (plural ? "source_uploads" : "source_upload") : (plural ? "source_artifacts" : "source_artifact")] = plural ? sources : sources[0];
    }
  }
  let rawSubmitted: unknown;
  let submitted: ReturnType<typeof musicResponseSchema.safeParse>;
  try {
    rawSubmitted = await transport.json("/music/v1/tasks", false, body, request.requestId);
    submitted = musicResponseSchema.safeParse(rawSubmitted);
    if (!submitted.success) throw failure("音乐任务提交未返回有效的 task_id", 502);
  } catch (error) {
    if ((error as { submissionOutcome?: string })?.submissionOutcome) throw error;
    throw failure("音乐提交结果未确认", 503, { cause: error, noCharge: false, submissionOutcome: "unknown" });
  }
  await transport.reportTask?.(submitted.data.task_id);
  if (musicStatus(submitted.data, submitted.data.task_id) && rawSubmitted && typeof rawSubmitted === "object" && "result" in rawSubmitted && (rawSubmitted as { result?: unknown }).result && typeof (rawSubmitted as { result?: unknown }).result === "object") {
    return unifiedMusicResult(transport, submitted.data.task_id, rawSubmitted);
  }
  return recoverCompatMusic(transport, model, { taskId: submitted.data.task_id }, false, endpointStyle);
}

export async function executeCompatAudio(transport: CompatHttpTransport, model: CompatModelSpec, request: AudioRequest, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  assertCompatAudioRequest(model, request);
  const text = (request.text ?? request.prompt ?? "").trim();
  if (vendorFor(model) === "seedAudio") {
    const format = request.format === "opus" ? "ogg_opus" : request.format ?? "mp3";
    const imageUrl = request.images?.[0] ? mediaInputToDataOrUrl(request.images[0], "image") : undefined;
    const audioUrl = request.audios?.[0] ? mediaInputToDataOrUrl(request.audios[0], "audio") : undefined;
    const references = [...(audioUrl ? [{ audio_url: audioUrl }] : []), ...(imageUrl ? [{ image_url: imageUrl }] : [])];
    const response = await transport.send("/v1/tts/create", false, { model: request.model, text, format, ...(references.length ? { references } : {}), ...(imageUrl ? { image_url: imageUrl } : {}), ...(audioUrl ? { audio_url: audioUrl } : {}), ...(request.voice !== undefined ? { voice: request.voice } : {}), ...(request.duration !== undefined ? { duration: request.duration } : {}), sampleRate: request.sampleRate ?? 24000, speechRate: Math.round(((request.speed ?? 1) - 1) * 100), loudnessRate: Math.round((10 ** ((request.volume ?? 0) / 20) - 1) * 100), pitchRate: request.pitch ?? 0 });
    const mimeType = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
    if (mimeType.startsWith("audio/")) return [{ mediaType: "audio", type: "binary", data: await audioBytes(response, transport.outputSizeLimit), mimeType }];
    let parsed: any;
    try { parsed = await response.json(); } catch (cause) { throw failure("站点媒体服务响应不是有效 JSON", 502, { cause }); }
    const direct = parsed?.audio_url ?? parsed?.url ?? parsed?.data?.audio_url ?? parsed?.data?.url ?? parsed?.data?.data ?? parsed?.data;
    if (typeof direct === "string" && /^(?:https?:\/\/|data:audio\/)/i.test(direct)) return [seedAsset(direct, transport.outputSizeLimit)];
    const taskId = parsed?.taskICode ?? parsed?.task_id ?? parsed?.id ?? parsed?.data?.taskICode ?? (typeof parsed?.data === "string" ? parsed.data : undefined);
    if (!taskIdSchema.safeParse(taskId).success) malformed("语音任务提交未返回有效的任务标识");
    await transport.reportTask?.(taskId);
    return recoverCompatAudio(transport, model, taskId, endpointStyle);
  }
  if (model.protocol === "newApiMusicAsync") {
    if (endpointStyle === "official" && ["suno", "minimaxMusic", "lyria"].includes(vendorFor(model))) {
      const result = await executeOfficialMusic(transport, model, { prompt: text });
      if (result.kind !== "media") malformed("音乐任务未返回音频");
      return result.assets.filter(asset => asset.mediaType === "audio");
    }
    const submitted = musicResponseSchema.safeParse(await transport.json("/music/v1/tasks", false, { model: request.model, prompt: text }));
    if (!submitted.success) malformed("音乐任务提交未返回有效的 task_id");
    await transport.reportTask?.(submitted.data.task_id);
    if (musicStatus(submitted.data, submitted.data.task_id)) return unifiedAudioArtifacts(transport, submitted.data.task_id);
    return recoverCompatAudio(transport, model, submitted.data.task_id, endpointStyle);
  }
  const format = (request.format ?? "mp3") as keyof typeof audioFormats;
  const response = await transport.send("/v1/audio/speech", false, { model: request.model, input: text, ...(request.voice === undefined ? {} : { voice: request.voice }), ...(request.speed === undefined ? {} : { speed: request.speed }), ...(request.duration === undefined ? {} : { duration: request.duration }), response_format: format });
  const responseMime = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
  if (!responseMime.startsWith("audio/")) malformed("语音接口未返回明确的音频内容");
  return [{ mediaType: "audio", type: "binary", data: await audioBytes(response, transport.outputSizeLimit), mimeType: audioFormats[format] }];
}

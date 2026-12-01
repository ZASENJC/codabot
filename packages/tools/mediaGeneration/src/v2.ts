import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonSchema = { [key: string]: JsonValue };
type V2Tool = Awaited<ReturnType<ToolPluginV2["createTools"]>>[number];

const uuidPattern = "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$";
const relativePathSchema: JsonSchema = { type: "string", minLength: 1, maxLength: 2048 };
const mediaRef = (kind: "image" | "video" | "audio"): JsonSchema => ({
  type: "object",
  properties: {
    path: relativePathSchema,
    mimeType: { type: "string", pattern: `^${kind}/[a-zA-Z0-9.+-]+$` },
  },
  required: ["path", "mimeType"],
  additionalProperties: false,
});

const sharedMediaProps: JsonSchema = {
  modelId: { type: "string", minLength: 1, maxLength: 256 },
  prompt: { type: "string", minLength: 1, maxLength: 100000 },
  images: { type: "array", items: mediaRef("image"), maxItems: 64 },
  ratio: { type: "string", pattern: "^[1-9]\\d{0,3}:[1-9]\\d{0,3}$" },
  requestId: { type: "string", format: "uuid", pattern: uuidPattern },
};

const imageParameters: JsonSchema = {
  type: "object",
  properties: {
    ...sharedMediaProps,
    mask: mediaRef("image"),
    n: { type: "integer", minimum: 1, maximum: 16 },
    size: { type: "string", minLength: 1, maxLength: 64 },
    quality: { type: "string", minLength: 1, maxLength: 64 },
    outputFormat: { type: "string", minLength: 1, maxLength: 64 },
  },
  required: ["modelId", "prompt"],
  additionalProperties: false,
};

const videoParameters: JsonSchema = {
  type: "object",
  properties: {
    ...sharedMediaProps,
    videos: { type: "array", items: mediaRef("video"), maxItems: 64 },
    audios: { type: "array", items: mediaRef("audio"), maxItems: 64 },
    firstFrame: mediaRef("image"),
    lastFrame: mediaRef("image"),
    resolution: { type: "string", minLength: 1, maxLength: 64 },
    duration: { type: "number", exclusiveMinimum: 0, maximum: 3600 },
    generateAudio: { type: "boolean" },
    mode: {
      anyOf: [
        { type: "string", enum: ["singleImage", "startEndRequired", "endFrameOptional", "startFrameOptional", "text"] },
        {
          type: "array",
          minItems: 1,
          maxItems: 3,
          items: { type: "string", pattern: "^(?:image|video|audio)Reference:(?:[1-9]\\d?|1\\d{2}|2[0-4]\\d|25[0-6])$" },
        },
      ],
    },
  },
  required: ["modelId", "prompt"],
  additionalProperties: false,
};

const audioParameters: JsonSchema = {
  type: "object",
  properties: {
    modelId: sharedMediaProps.modelId,
    prompt: sharedMediaProps.prompt,
    images: sharedMediaProps.images,
    audios: { type: "array", items: mediaRef("audio"), maxItems: 64 },
    duration: { type: "number", exclusiveMinimum: 0, maximum: 3600 },
    voice: { type: "string", minLength: 1, maxLength: 256 },
    speed: { type: "number", exclusiveMinimum: 0 },
    volume: { type: "number" },
    pitch: { type: "number" },
    language: { type: "string", minLength: 1, maxLength: 64 },
    format: { type: "string", minLength: 1, maxLength: 64 },
    sampleRate: { type: "integer", exclusiveMinimum: 0 },
    requestId: sharedMediaProps.requestId,
  },
  required: ["modelId", "prompt"],
  additionalProperties: false,
};

const emptyParameters: JsonSchema = { type: "object", properties: {}, additionalProperties: false };
const taskParameters: JsonSchema = {
  type: "object",
  properties: { requestId: { type: "string", format: "uuid", pattern: uuidPattern } },
  required: ["requestId"],
  additionalProperties: false,
};
const siteIdSchema: JsonSchema = { type: "string", enum: ["coda", "siteA", "siteB"] };
const musicConnectionParameters: JsonSchema = {
  type: "object",
  properties: { siteId: siteIdSchema },
  additionalProperties: false,
};
const musicOps = [
  "generate", "lyrics", "boost_style", "sounds", "inspire", "speech",
  "cover", "extend", "replace_section", "add_vocals", "add_instrumental",
  "mashup", "vocal_separation", "stem_separation", "stem_extract",
] as const;

const musicSourceCreateParameters: JsonSchema = {
  type: "object",
  properties: {
    requestId: { type: "string", format: "uuid", pattern: uuidPattern },
    path: { type: "string", minLength: 1, maxLength: 4096 },
    siteId: siteIdSchema,
    op: { type: "string", enum: [...musicOps], description: "Operation this upload is intended for. Uploads are preprocessed for recreation (M/S anti-phase); vocal_separation/stem_separation/stem_extract analyze the audio itself and are exempt, so pass the op when the upload is meant for stem separation." },
  },
  required: ["requestId", "path"],
  additionalProperties: false,
};
const musicBilibiliResolveParameters: JsonSchema = {
  type: "object",
  properties: { input: { type: "string", minLength: 1, maxLength: 4096 } },
  required: ["input"],
  additionalProperties: false,
};
const musicBilibiliExtractParameters: JsonSchema = {
  type: "object",
  properties: {
    requestId: { type: "string", format: "uuid", pattern: uuidPattern },
    id: { type: "string", minLength: 1, maxLength: 256 },
    page: { type: "integer", minimum: 1 },
  },
  required: ["requestId", "id", "page"],
  additionalProperties: false,
};


const musicGenerateParameters: JsonSchema = {
  type: "object",
  properties: {
    requestId: { type: "string", format: "uuid", pattern: uuidPattern },
    input: {
      type: "object",
      properties: {
        op: { type: "string", enum: [...musicOps] },
        modelId: { type: "string", minLength: 1 },
        variantId: { type: "string", minLength: 1 },
        mode: { type: "string", enum: ["simple", "custom"] },
        prompt: { type: "string" },
        title: { type: "string" },
        style: { type: "string" },
        lyrics: { type: "string" },
        fullLyrics: { type: "string" },
        instrumental: { type: "boolean" },
        negativeTags: { type: "string" },
        vocalGender: { type: "string", enum: ["m", "f"] },
        styleWeight: { type: "number", minimum: 0, maximum: 1 },
        weirdnessConstraint: { type: "number", minimum: 0, maximum: 1 },
        audioWeight: { type: "number", minimum: 0, maximum: 1 },
        duration: { type: "number", minimum: 1, maximum: 360 },
        variety: { type: "integer", enum: [0, 1, 2, 3, 4] },
        continueAt: { type: "number", minimum: 0 },
        infillStartS: { type: "number", minimum: 0 },
        infillEndS: { type: "number", minimum: 0 },
        stemName: { type: "string" },
        soundLoop: { type: "boolean" },
        soundTempo: { type: "integer", minimum: 1, maximum: 300 },
        soundKey: { type: "string" },
        grabLyrics: { type: "boolean" },
        backgroundMusic: { type: "boolean" },
        sources: {
          type: "array",
          items: {
            anyOf: [
              {
                type: "object",
                properties: {
                  kind: { const: "work" },
                  taskId: { type: "string", minLength: 1 },
                  clip: { type: "integer", minimum: 0 },
                },
                required: ["kind", "taskId", "clip"],
                additionalProperties: false,
              },
              {
                type: "object",
                properties: {
                  kind: { const: "upload" },
                  uploadId: { type: "string", minLength: 1 },
                },
                required: ["kind", "uploadId"],
                additionalProperties: false,
              },
            ],
          },
        },
      },
      required: ["op", "modelId"],
      additionalProperties: false,
    },
  },
  required: ["requestId", "input"],
  additionalProperties: false,
};

function validateConfig(config: Record<string, unknown>) {
  const allowed = new Set(["allowImage", "allowVideo", "allowAudio"]);
  for (const key of Object.keys(config)) {
    if (!allowed.has(key)) throw new Error("媒体生成配置包含未知字段");
  }
  const allowImage = config.allowImage ?? true;
  const allowVideo = config.allowVideo ?? true;
  const allowAudio = config.allowAudio ?? true;
  if (typeof allowImage !== "boolean" || typeof allowVideo !== "boolean" || typeof allowAudio !== "boolean") {
    throw new Error("媒体生成权限开关必须是布尔值");
  }
  return { allowImage, allowVideo, allowAudio };
}

function assertUuid(value: unknown, label = "requestId"): string {
  if (typeof value !== "string" || !new RegExp(uuidPattern).test(value)) throw new Error(`${label} 必须是有效的 UUID`);
  return value;
}

function assertAllowedKeys(args: Record<string, unknown>, schema: JsonSchema, name: string) {
  const props = (schema.properties ?? {}) as Record<string, unknown>;
  for (const key of Object.keys(args)) {
    if (!Object.hasOwn(props, key)) throw new Error(`${name} 不接受字段 ${key}`);
  }
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const permissions = validateConfig(config);
    const generationOps = ([
      {
        name: "generateImage",
        mediaType: "image",
        enabled: permissions.allowImage,
        parameters: imageParameters,
        description: "Generate images from a prompt and optional workspace reference images.",
      },
      {
        name: "generateVideo",
        mediaType: "video",
        enabled: permissions.allowVideo,
        parameters: videoParameters,
        description: "Generate a video from a prompt and optional workspace images, videos, audio, and first/last frames. Set mode, duration, resolution, and audio within the model's capabilities.",
      },
      {
        name: "generateAudio",
        mediaType: "audio",
        enabled: permissions.allowAudio,
        parameters: audioParameters,
        description: "Generate audio from text or a prompt and optional workspace reference images and audio. Set voice, speed, volume, language, sample rate, and format within the model's capabilities.",
      },
    ] as const).filter(op => op.enabled);
    if (!generationOps.length) return [];

    const allowedTypes = new Set<string>(generationOps.map(op => op.mediaType));
    const listTool: V2Tool = {
      name: "listMediaModels",
      description: "List media models allowed for generation, with modelId, type, modes, and supported aspect ratios, durations, resolutions, or voices. Call before generating; never guess model IDs.",
      parameters: emptyParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        assertAllowedKeys(args, emptyParameters, "listMediaModels");
        const models = await call("service", { service: "media", action: "listModels", args: {} }, signal);
        const filtered = Array.isArray(models)
          ? models.filter(item => item && typeof item === "object" && allowedTypes.has(String((item as { type?: unknown }).type)))
          : [];
        return { content: [{ type: "text", text: JSON.stringify(filtered) }], details: filtered };
      },
    };

    const statusTool: V2Tool = {
      name: "getMediaStatus",
      description: "Query an image, video, or audio task by its original requestId. Does not resubmit generation.",
      parameters: taskParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        assertAllowedKeys(args, taskParameters, "getMediaStatus");
        const requestId = assertUuid(args.requestId);
        const result = await call("service", { service: "media", action: "getStatus", args: { requestId } }, signal);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    };

    const musicTools: V2Tool[] = permissions.allowAudio ? [
      {
        name: "generateMusic",
        description: "Submit a music generation task. User-facing categories: 音乐与音频创作 (generate 歌曲创作, sounds 音效采样, speech 自然语音), 词曲辅助 (lyrics 自动写歌词, boost_style 优化风格), 改编与续写 (cover 翻唱改编, extend 音乐续写, add_vocals 添加人声, add_instrumental 添加伴奏, mashup 双曲混搭, replace_section 片段替换, inspire 参考创作), 人声与分轨 (vocal_separation 人声分离, stem_separation 全部分轨, stem_extract 提取指定乐器). Call listMediaModels first and fill input according to the model's music capabilities: op must be one of its operations, and only fields in its supportedParams are allowed. For op \"generate\", mode is required: on SunoAPI (-3) models, \"custom\" takes at least one of style/lyrics/negativeTags (title optional, duration 10-360, no sources or prompt), and \"simple\" takes optional prompt plus at least one of style, lyrics, or uploaded sources (1-5); on other models, \"simple\" takes prompt and \"custom\" takes title plus style/lyrics (lyrics required unless instrumental). For op \"speech\", mode defaults to \"custom\" (script in prompt up to 5000 chars, optional style/variety/vocalGender/backgroundMusic/title); models with simpleMode=true (such as music-speech-3) also support mode \"simple\" (prompt up to 3000 chars only, without style/variety/vocalGender/backgroundMusic). requestId is a UUID that must stay the same in later queries.",
        parameters: musicGenerateParameters,
        async execute(args, signal) {
          signal.throwIfAborted();
          assertAllowedKeys(args, musicGenerateParameters, "generateMusic");
          const requestId = assertUuid(args.requestId);
          if (!args.input || typeof args.input !== "object" || Array.isArray(args.input)) throw new Error("音乐生成参数 input 无效");
          const result = await call("service", { service: "media", action: "generateMusic", args: { requestId, input: args.input as JsonSchema } }, signal);
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      },
      ...([
        { name: "getMusicStatus", action: "getMusicStatus" },
        { name: "recoverMusic", action: "recoverMusic" },
        { name: "stopMusic", action: "stopMusic" },
      ] as const).map<V2Tool>(item => ({
        name: item.name,
        description: "Operate on a music task by its original requestId. Does not resubmit.",
        parameters: taskParameters,
        async execute(args, signal) {
          signal.throwIfAborted();
          assertAllowedKeys(args, taskParameters, item.name);
          const requestId = assertUuid(args.requestId);
          const result = await call("service", { service: "media", action: item.action, args: { requestId } }, signal) ?? { taskId: requestId };
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      })),
      ...([
        { name: "getMusicConnection", action: "musicConnectionStatus", schema: musicConnectionParameters },
        { name: "listMusicWorks", action: "musicWorks", schema: emptyParameters },
        { name: "createMusicUpload", action: "musicUploadCreate", schema: musicSourceCreateParameters },
        { name: "sendMusicUpload", action: "musicUploadContent", schema: taskParameters },
        { name: "getMusicUpload", action: "musicUploadStatus", schema: taskParameters },
        { name: "removeMusicUpload", action: "musicUploadRemove", schema: taskParameters },
        { name: "resolveMusicBilibili", action: "musicBilibiliResolve", schema: musicBilibiliResolveParameters },
        { name: "extractMusicBilibili", action: "musicBilibiliExtract", schema: musicBilibiliExtractParameters },
      ] as const).map<V2Tool>(item => ({
        name: item.name,
        description: "Operate on a music source only when the user explicitly asks. Keep the requestId; if the outcome is unknown, only query the original request.",
        parameters: item.schema,
        async execute(args, signal) {
          signal.throwIfAborted();
          assertAllowedKeys(args, item.schema, item.name);
          const result = await call("service", { service: "media", action: item.action, args: args as JsonSchema }, signal);
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      })),
    ] : [];

    const genTools: V2Tool[] = generationOps.map(op => ({
      name: op.name,
      description: `${op.description} modelId must come from listMediaModels. Reference path values are workspace-relative. An optional requestId identifies the task; if the result is unconfirmed, query with the same requestId instead of resubmitting. Waits for completion and returns file paths in the project's generated-assets folder, not Base64.`,
      parameters: op.parameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        assertAllowedKeys(args, op.parameters, op.name);
        const requestId = args.requestId !== undefined ? assertUuid(args.requestId) : undefined;
        let result: unknown;
        try {
          result = await call("service", { service: "media", action: op.name, args: args as JsonSchema }, signal);
        } catch (error) {
          if (!requestId || signal.aborted) throw error;
          const err = error as { code?: unknown; message?: unknown };
          const baseMessage = typeof err?.message === "string" && err.message ? err.message : "媒体请求未完成";
          if (err?.code === "MEDIA_TASK_NOT_CREATED") {
            throw new Error(`${baseMessage}；任务未创建。按模型能力调整参数后，用新的 requestId 重新提交。`);
          }
          throw new Error(`${baseMessage}；原请求标识：${requestId}，请使用同一标识查询，不要重复提交。`);
        }
        if (!Array.isArray(result)) throw new Error("媒体服务返回了无效结果");
        const assets = result as { path: string; mediaType: string }[];
        const text = assets.map(asset => {
          const url = String(asset.path).replaceAll("\\", "/").split("/").map(encodeURIComponent).join("/");
          const preview = asset.mediaType === "image"
            ? `![生成图片](<${url}>)`
            : `[${asset.mediaType === "audio" ? "播放生成音频" : "查看生成视频"}](<${url}>)`;
          // Coda 资料库按“工作区文件：”这一行登记产物（botLibrary.ts），改文案时同步。
          return `${preview}\n工作区文件：${asset.path}`;
        }).join("\n\n");
        return { content: [{ type: "text", text }], details: assets };
      },
    }));

    return [listTool, statusTool, ...musicTools, ...genTools];
  },
};

export default plugin;

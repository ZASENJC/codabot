import { z } from "zod";
import type { ToolDefinition, ToolPlugin } from "@coda/tools-scaffold/runtime";
import { audioGenerationSchema, imageGenerationSchema, listMediaModelsSchema, videoGenerationSchema, musicGenerateSchema, musicTaskSchema, musicSourceCreateSchema, musicBilibiliResolveSchema, musicBilibiliExtractSchema, musicConnectionSchema } from "./runtime";
import { musicInputForModelSchema } from "@coda/music";

const configSchema = z.strictObject({
  allowImage: z.boolean().default(true),
  allowVideo: z.boolean().default(true),
  allowAudio: z.boolean().default(true),
});

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools({ media, config }) {
    if (!media) return [];
    const permissions = configSchema.parse(config);
    const generationTools = ([
      { name: "generateImage", mediaType: "image", enabled: permissions.allowImage, label: "生成图片", parameters: imageGenerationSchema, description: "Generate images from a prompt and optional workspace reference images." },
      { name: "generateVideo", mediaType: "video", enabled: permissions.allowVideo, label: "生成视频", parameters: videoGenerationSchema, description: "Generate a video from a prompt and optional workspace images, videos, audio, and first/last frames. Set mode, duration, resolution, and audio within the model's capabilities." },
      { name: "generateAudio", mediaType: "audio", enabled: permissions.allowAudio, label: "生成音频", parameters: audioGenerationSchema, description: "Generate audio from text or a prompt and optional workspace reference images and audio. Set voice, speed, volume, language, sample rate, and format within the model's capabilities." },
    ] as const).filter(operation => operation.enabled);
    if (!generationTools.length) return [];
    const listTool: ToolDefinition = {
      name: "listMediaModels",
      label: "查询媒体模型",
      description: "List media models allowed for generation, with modelId, type, modes, and supported aspect ratios, durations, resolutions, or voices. Call before generating; never guess model IDs.",
      parameters: z.toJSONSchema(listMediaModelsSchema, { io: "input", target: "draft-07" }),
      async execute(_id, params, signal) {
        listMediaModelsSchema.parse(params);
        signal?.throwIfAborted();
        const result = (await media.listModels()).filter(model => generationTools.some(operation => operation.mediaType === model.type));
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    };
    const statusTools: ToolDefinition[] = media.getStatus ? [{
      name: "getMediaStatus",
      label: "查询媒体任务",
      description: "Query an image, video, or audio task by its original requestId. Does not resubmit generation.",
      parameters: z.toJSONSchema(musicTaskSchema, { io: "input", target: "draft-07" }),
      async execute(toolCallId, params, signal) {
        void toolCallId;
        const { requestId } = musicTaskSchema.parse(params);
        signal?.throwIfAborted();
        const result = await media.getStatus!(requestId, signal);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    }] : [];
    const musicTools: ToolDefinition[] = permissions.allowAudio && media.music ? [
      {
        name: "generateMusic", label: "生成音乐", description: "Submit a music generation task. User-facing categories: 音乐与音频创作 (generate 歌曲创作, sounds 音效采样, speech 自然语音), 词曲辅助 (lyrics 自动写歌词, boost_style 优化风格), 改编与续写 (cover 翻唱改编, extend 音乐续写, add_vocals 添加人声, add_instrumental 添加伴奏, mashup 双曲混搭, replace_section 片段替换, inspire 参考创作), 人声与分轨 (vocal_separation 人声分离, stem_separation 全部分轨, stem_extract 提取指定乐器). Call listMediaModels first and fill input according to the model's music capabilities: op must be one of its operations, and only fields in its supportedParams are allowed. For op \"generate\", mode is required: \"simple\" takes prompt (plus instrumental, vocalGender, duration); \"custom\" takes title plus style or lyrics, needs lyrics unless instrumental is true, and must not include prompt. requestId is a UUID that must stay the same in later queries.", parameters: z.toJSONSchema(musicGenerateSchema, { io: "input", target: "draft-07" }),
        async execute(_id, params, signal) {
          const args = musicGenerateSchema.parse(params);
          const model = (await media.listModels()).find(item => item.modelId === args.input.modelId && item.music);
          if (!model?.music) throw new Error("音乐模型不在当前目录中");
          const input = musicInputForModelSchema(model.music).parse(args.input);
          const result = await media.music!.submit({ kind: "music", input: input as import("@coda/music").MusicInput, requestId: args.requestId }, signal);
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      },
      ...([ { name: "getMusicStatus", label: "查询音乐任务", action: "status" }, { name: "recoverMusic", label: "恢复音乐任务", action: "recover" }, { name: "stopMusic", label: "停止跟踪音乐任务", action: "stop" } ] as const).map<ToolDefinition>(item => ({
        name: item.name, label: item.label, description: "Operate on a music task by its original requestId. Does not resubmit.", parameters: z.toJSONSchema(musicTaskSchema, { io: "input", target: "draft-07" }),
        async execute(_id, params, signal) {
          const { requestId } = musicTaskSchema.parse(params);
          const result = await media.music![item.action](requestId, signal) ?? { taskId: requestId };
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      })),
      ...([
        { name: "getMusicConnection", label: "查询音乐连接", action: "musicConnectionStatus", schema: musicConnectionSchema },
        { name: "listMusicWorks", label: "查询音乐作品来源", action: "musicWorks", schema: listMediaModelsSchema },
        { name: "createMusicUpload", label: "创建音乐来源上传", action: "musicUploadCreate", schema: musicSourceCreateSchema },
        { name: "sendMusicUpload", label: "上传音乐来源内容", action: "musicUploadContent", schema: musicTaskSchema },
        { name: "getMusicUpload", label: "查询音乐来源上传", action: "musicUploadStatus", schema: musicTaskSchema },
        { name: "removeMusicUpload", label: "删除音乐来源上传", action: "musicUploadRemove", schema: musicTaskSchema },
        { name: "resolveMusicBilibili", label: "识别 B 站来源", action: "musicBilibiliResolve", schema: musicBilibiliResolveSchema },
        { name: "extractMusicBilibili", label: "提取 B 站来源", action: "musicBilibiliExtract", schema: musicBilibiliExtractSchema },
      ] as const).map<ToolDefinition>(item => ({
        name: item.name, label: item.label, description: "Operate on a music source only when the user explicitly asks. Keep the requestId; if the outcome is unknown, only query the original request.", parameters: z.toJSONSchema(item.schema, { io: "input", target: "draft-07" }),
        async execute(_id, params, signal) {
          const input = item.schema.parse(params);
          const result = await media.music!.source(item.action, input, signal);
          return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
        },
      })),
    ] : [];
    return [listTool, ...statusTools, ...musicTools, ...generationTools.map<ToolDefinition>(operation => ({
      name: operation.name,
      label: operation.label,
      description: `${operation.description} modelId must come from listMediaModels. Reference path values are workspace-relative. An optional requestId identifies the task; if the result is unconfirmed, query with the same requestId instead of resubmitting. Waits for completion and returns file paths in the project's generated-assets folder, not Base64.`,
      promptSnippet: "Call listMediaModels before generating media; reuse real models and workspace reference assets.",
      parameters: z.toJSONSchema(operation.parameters, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(_id, params, signal) {
        signal?.throwIfAborted();
        const { requestId, ...request } = operation.parameters.parse(params);
        let result;
        try { result = await media[operation.name](request, signal, requestId); }
        catch (error) {
          if (!requestId || signal?.aborted) throw error;
          // 提交前被拒（如参数不符合模型能力）时任务未创建，原标识已记为失败，改参数后须换新标识重新提交。
          const evidence = (error as { data?: { requestId?: unknown; taskNotCreated?: unknown } } | undefined)?.data;
          if (evidence?.taskNotCreated === true && evidence.requestId === requestId) {
            throw new Error(`${error instanceof Error ? error.message : "媒体请求未完成"}；任务未创建。按模型能力调整参数后，用新的 requestId 重新提交。`, { cause: error });
          }
          throw new Error(`${error instanceof Error ? error.message : "媒体请求未完成"}；原请求标识：${requestId}，请使用同一标识查询，不要重复提交。`, { cause: error });
        }
        const text = result.map(asset => {
          const url = asset.path.replaceAll("\\", "/").split("/").map(encodeURIComponent).join("/");
          const preview = asset.mediaType === "image" ? `![生成图片](<${url}>)` : `[${asset.mediaType === "audio" ? "播放生成音频" : "查看生成视频"}](<${url}>)`;
          // Coda 资料库按“工作区文件：”这一行登记产物（botLibrary.ts），改文案时同步。
          return `${preview}\n工作区文件：${asset.path}`;
        }).join("\n\n");
        return { content: [{ type: "text", text }], details: result };
      },
    }))];
  },
};

export default plugin;

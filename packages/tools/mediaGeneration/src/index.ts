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
      { name: "generateImage", mediaType: "image", enabled: permissions.allowImage, label: "生成图片", parameters: imageGenerationSchema, description: "根据提示词和可选的工作区参考图生成图片。" },
      { name: "generateVideo", mediaType: "video", enabled: permissions.allowVideo, label: "生成视频", parameters: videoGenerationSchema, description: "根据提示词和可选的工作区图片、视频、音频、首尾帧生成视频。按模型能力设置生成模式、时长、分辨率和音频。" },
      { name: "generateAudio", mediaType: "audio", enabled: permissions.allowAudio, label: "生成音频", parameters: audioGenerationSchema, description: "根据文本或提示词和可选的工作区参考图片和音频生成音频。按模型能力设置音色、语速、音量、语种、采样率和格式。" },
    ] as const).filter(operation => operation.enabled);
    if (!generationTools.length) return [];
    const listTool: ToolDefinition = {
      name: "listMediaModels",
      label: "查询媒体模型",
      description: "查询已允许生成的媒体模型，返回 modelId、类型、模式及支持的画幅、时长、分辨率或音色。生成前先查询，不能猜测模型 ID。",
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
      description: "使用原 requestId 查询图片、视频或音频任务，不会重新提交生成。",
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
        name: "generateMusic", label: "生成音乐", description: "先查询 listMediaModels，按模型 music 能力填写 input，requestId 使用 UUID 并在后续查询中保持不变。", parameters: z.toJSONSchema(musicGenerateSchema, { io: "input", target: "draft-07" }),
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
        name: item.name, label: item.label, description: "使用原 requestId 操作音乐任务，不重新提交。", parameters: z.toJSONSchema(musicTaskSchema, { io: "input", target: "draft-07" }),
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
        name: item.name, label: item.label, description: "按用户明确要求操作音乐来源，保留 requestId；结果未知时只查询原请求。", parameters: z.toJSONSchema(item.schema, { io: "input", target: "draft-07" }),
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
      description: `${operation.description}modelId 必须来自 listMediaModels。引用素材的 path 为工作区相对路径。可使用 requestId 标识本次任务，结果未确认时使用同一标识查询，不能重新提交。等待生成完成后返回工程生成素材目录中的文件路径，不返回 Base64。`,
      promptSnippet: "生成媒体前先查询 listMediaModels，复用实际模型和工作区参考素材。",
      parameters: z.toJSONSchema(operation.parameters, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(_id, params, signal) {
        signal?.throwIfAborted();
        const { requestId, ...request } = operation.parameters.parse(params);
        let result;
        try { result = await media[operation.name](request, signal, requestId); }
        catch (error) {
          if (!requestId || signal?.aborted) throw error;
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

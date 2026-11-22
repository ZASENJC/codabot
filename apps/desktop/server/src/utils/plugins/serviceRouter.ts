import { z } from "zod";
import { isAllowedServiceAction, type ServiceHandler, type ServiceName } from "@coda/host/services";
import { audioGenerationSchema, imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import { musicDraftSchema, musicInputForModelSchema, type MusicInput } from "@coda/music";
import { assetRequestSchema } from "@coda/tool-asset-operator/runtime";
import { canvasSchemas, type CanvasOperationName } from "@coda/tool-canvas/runtime";
import { fishPetMoodList, type FishPetState } from "@coda/tool-fish-pet/types";
import { pluginBuilderRequestSchema } from "@coda/tool-plugin-builder/runtime";
import type { ToolContext } from "@coda/tools-scaffold/runtime";

const forbidden = (message = "此工具呼叫未獲准使用該業務服務") =>
  Object.assign(new Error(message), { code: "FORBIDDEN", status: 403 });

const badRequest = (message: string) =>
  Object.assign(new Error(message), { code: "INVALID_INPUT", status: 400 });

const skillScopeSchema = z.enum(["workspace", "global"]);
const skillListSchema = z.strictObject({ scope: skillScopeSchema.optional() });
const skillReadSchema = z.strictObject({
  name: z.string().trim().min(1).max(128),
  scope: skillScopeSchema.optional(),
  path: z.string().min(1).max(4096).optional(),
});
const skillWriteSchema = skillReadSchema.extend({ content: z.string().max(200000) });

const questionOptionsSchema = z.array(z.string().trim().min(1).max(300)).max(20)
  .refine(options => new Set(options).size === options.length, "选项不能重复");

const questionFieldSchema = z.strictObject({
  field: z.string().regex(/^[a-zA-Z][a-zA-Z0-9]{0,63}$/)
    .refine(field => !["constructor", "prototype", "__proto__"].includes(field), "字段名不可用"),
  title: z.string().trim().min(1).max(200),
  type: z.enum(["input", "textarea", "radio", "checkbox", "select", "inputNumber", "switch"]),
  required: z.boolean().optional(),
  options: questionOptionsSchema.optional(),
  placeholder: z.string().trim().max(300).optional(),
  defaultValue: z.union([
    z.string().trim().max(8000),
    z.number().finite(),
    z.boolean(),
    z.array(z.string().trim().min(1).max(300)).max(20),
  ]).optional(),
}).refine(field => !["radio", "checkbox", "select"].includes(field.type) || !!field.options?.length,
  "选择类字段必须提供选项");

// 嚴格只接受普通提問欄位；禁止插件偽造 permission、modelChoice、modelParams 等宿主專用欄位。
const questionAskSchema = z.strictObject({
  title: z.string().trim().min(1).max(100),
  question: z.string().trim().min(1).max(4000),
  options: questionOptionsSchema.optional(),
  multiple: z.boolean().optional(),
  defaultValue: z.array(z.string().trim().min(1).max(300)).max(20).optional(),
  fields: z.array(questionFieldSchema).max(12)
    .refine(fields => new Set(fields.map(field => field.field)).size === fields.length, "字段名不能重复")
    .optional(),
}).refine(
  request => !request.fields?.length || (request.options === undefined && request.multiple === undefined && request.defaultValue === undefined),
  "动态表单不能同时提供顶层选项配置",
);

const mediaImageSchema = z.strictObject({ ...imageGenerationSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
const mediaVideoSchema = z.strictObject({ ...videoGenerationSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
const mediaAudioSchema = z.strictObject({ ...audioGenerationSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
const emptySchema = z.strictObject({});
const taskSchema = z.strictObject({ requestId: z.uuid() });
const musicGenerateSchema = z.strictObject({ requestId: z.uuid(), input: musicDraftSchema });
const musicConnectionSchema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]).optional() });
const musicSourceCreateSchema = z.strictObject({ requestId: z.uuid(), path: z.string().min(1).max(4096), siteId: z.enum(["coda", "siteA", "siteB"]).optional() });
const musicBilibiliResolveSchema = z.strictObject({ input: z.string().min(1).max(4096) });
const musicBilibiliExtractSchema = z.strictObject({ requestId: z.uuid(), id: z.string().min(1).max(256), page: z.number().int().positive() });

const musicSourceSchemas = {
  musicConnectionStatus: musicConnectionSchema,
  musicWorks: emptySchema,
  musicUploadCreate: musicSourceCreateSchema,
  musicUploadContent: taskSchema,
  musicUploadStatus: taskSchema,
  musicUploadRemove: taskSchema,
  musicBilibiliResolve: musicBilibiliResolveSchema,
  musicBilibiliExtract: musicBilibiliExtractSchema,
} as const;

type MusicSourceAction = keyof typeof musicSourceSchemas;

function parseStrict<T>(schema: z.ZodType<T>, input: unknown): T {
  const parsed = schema.safeParse(input);
  if (!parsed.success) {
    throw badRequest(parsed.error.issues[0]?.message ?? "服务参数无效");
  }
  return parsed.data;
}

function parseDynamic(schema: z.ZodType, input: unknown): unknown {
  return parseStrict(schema, input);
}

function isPublicHttpsBaseUrl(value: string): boolean {
  if (!URL.canParse(value)) return false;
  const parsed = new URL(value);
  if (parsed.protocol !== "https:" || parsed.username || parsed.password || parsed.search || parsed.hash) return false;
  const rawHost = parsed.hostname.toLowerCase();
  if (!rawHost || rawHost.endsWith(".")) return false;
  const host = rawHost.replace(/\.+$/, "");
  if (!host.includes(".") || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return false;
  if (host.startsWith("[") || /^[\d.]+$/.test(host) || /^0x[\da-f]+$/i.test(host)) return false;
  return true;
}

const searchQuerySchema = z.strictObject({
  query: z.string().trim().min(1).max(500),
  provider: z.enum(["duckduckgo", "antigravity", "tavily"]).default("duckduckgo"),
  maxResults: z.number().int().min(1).max(20).default(8),
  timeoutMs: z.number().int().min(1000).max(60000).default(30000),
  apiKey: z.string().trim().max(4096).optional(),
  tavilyBaseUrl: z.string().trim().max(2048).optional(),
  tavilyApiKey: z.string().trim().max(4096).optional(),
}).superRefine((value, ctx) => {
  if (value.provider === "duckduckgo") {
    if (value.apiKey !== undefined || value.tavilyBaseUrl !== undefined || value.tavilyApiKey !== undefined) {
      ctx.addIssue({ code: "custom", message: "duckduckgo 搜索不接受密钥或自定义地址" });
    }
  } else if (value.provider === "antigravity") {
    if (!value.apiKey) ctx.addIssue({ code: "custom", message: "DeepSeek 搜索缺少 apiKey" });
    if (value.tavilyBaseUrl !== undefined || value.tavilyApiKey !== undefined) {
      ctx.addIssue({ code: "custom", message: "DeepSeek 搜索不接受 Tavily 参数" });
    }
  } else {
    if (value.apiKey !== undefined) ctx.addIssue({ code: "custom", message: "Tavily 搜索不接受 apiKey" });
    if (!value.tavilyApiKey) ctx.addIssue({ code: "custom", message: "Tavily 搜索缺少 tavilyApiKey" });
    const baseUrl = value.tavilyBaseUrl ?? "https://api.tavily.com";
    if (!isPublicHttpsBaseUrl(baseUrl)) {
      ctx.addIssue({ code: "custom", message: "Tavily Base URL 须为不含凭据、查询参数或内网地址的公开 HTTPS 域名" });
    }
  }
});

export type SearchQueryInput = z.infer<typeof searchQuerySchema>;

const mailboxDeliverySchema = z.strictObject({
  dedupeKey: z.string().regex(/^[a-f\d]{64}$/i, "dedupeKey 必须是 64 位 SHA-256 十六进制摘要").transform(v => v.toLowerCase()),
  label: z.string().trim().min(1).max(200),
  subject: z.string().trim().min(1).max(300),
  sender: z.string().trim().max(320).optional(),
  receivedAt: z.string().trim().max(64).optional(),
});

export type MailboxDeliveryInput = z.infer<typeof mailboxDeliverySchema>;

const fishPetLogEntrySchema = z.strictObject({
  timestamp: z.string().max(64),
  event: z.string().max(64),
  detail: z.string().max(400),
  mood: z.enum(fishPetMoodList),
});

const loopbackOverlayUrlSchema = z.string().max(256).refine(value => {
  if (!URL.canParse(value)) return false;
  const parsed = new URL(value);
  return parsed.protocol === "http:" && parsed.hostname === "127.0.0.1" && !parsed.username && !parsed.password;
}, "overlayUrl 仅允许 127.0.0.1 本地地址");

const fishPetStateSchema = z.strictObject({
  petName: z.string().trim().min(1).max(40),
  mood: z.enum(fishPetMoodList),
  satiety: z.number().finite().min(0).max(100),
  happiness: z.number().finite().min(0).max(100),
  energy: z.number().finite().min(0).max(100),
  tokensFed: z.number().int().min(0).max(1_000_000_000_000),
  level: z.number().int().min(1).max(999),
  xp: z.number().int().min(0).max(1_000_000_000),
  nextLevelXp: z.number().int().min(100).max(10_000_000),
  streakDays: z.number().int().min(1).max(1_000_000),
  lastFedAt: z.string().max(64),
  lastInteractAt: z.string().max(64),
  lastUpdatedAt: z.string().max(64),
  bubbleText: z.string().max(500),
  currentActivity: z.string().max(300),
  recentLogs: z.array(fishPetLogEntrySchema).max(16),
  overlayUrl: loopbackOverlayUrlSchema.optional(),
});

const companionWindowOpenSchema = z.strictObject({
  port: z.number().int().min(1024).max(65535),
  petName: z.string().trim().min(1).max(40),
  appetiteRate: z.number().int().min(1).max(20),
  state: fishPetStateSchema,
});

const companionWindowStateSchema = z.strictObject({
  state: fishPetStateSchema,
});

export type CompanionWindowOpenInput = z.infer<typeof companionWindowOpenSchema>;

export type ServiceRouterContext = Pick<ToolContext, "assets" | "skills" | "canvas" | "question" | "media" | "pluginBuilder"> & {
  search?: {
    query(request: SearchQueryInput, signal: AbortSignal): Promise<{
      sources: readonly { url: string; title?: string; snippet?: string; publishedAt?: string }[];
      truncated: boolean;
    }>;
  };
  modelCatalog?: {
    list(signal: AbortSignal): Promise<unknown>;
  };
  mailboxDelivery?: {
    deliver(request: MailboxDeliveryInput, signal: AbortSignal): Promise<{ delivered: boolean; duplicate?: boolean }>;
  };
  companionWindow?: {
    loadState(signal: AbortSignal): Promise<{ state: FishPetState | null }>;
    saveState(state: FishPetState, signal: AbortSignal): Promise<{ ok: true }>;
    open(input: CompanionWindowOpenInput, signal: AbortSignal): Promise<{
      running: boolean;
      url: string;
      port: number;
      nativeWindow: boolean;
    }>;
    close(signal: AbortSignal): Promise<{ running: false; closed: boolean }>;
    sync(state: FishPetState, signal: AbortSignal): Promise<{ running: boolean }>;
    status(signal: AbortSignal): Promise<{ running: boolean }>;
  };
};

/**
 * 受信 Bun 宿主側的 C1 `service` 派發器，僅供已通過身分／工作區／權限檢查的回合使用。
 * 產品預設仍走 v1；此模組不向未受監管宿主或插件暴露。
 */
export function createServiceRouter(
  context: ServiceRouterContext,
  callId: string,
  restricted = false,
): ServiceHandler {
  return async (service: ServiceName, action: string, args: Record<string, unknown>, signal: AbortSignal) => {
    signal.throwIfAborted();
    if (restricted || !isAllowedServiceAction(service, action)) throw forbidden();

    if (service === "assets") {
      if (!context.assets) throw forbidden("当前宿主回合未开放全局资产服务");
      const request = parseStrict(assetRequestSchema, { ...args, action });
      const result = await context.assets.execute(callId, request, signal, undefined, {} as never);
      return { content: result.content, details: result.details ?? null };
    }

    if (service === "skills") {
      if (!context.skills) throw forbidden("当前宿主回合未开放技能服务");
      if (action === "list") {
        const { scope } = parseStrict(skillListSchema, args);
        return { skills: context.skills.list(scope) };
      }
      if (action === "read") {
        const location = parseStrict(skillReadSchema, args);
        return await context.skills.read(location, signal);
      }
      if (action === "create" || action === "update") {
        const request = parseStrict(skillWriteSchema, args);
        return await context.skills[action](request, signal);
      }
      throw forbidden();
    }

    if (service === "canvas") {
      if (!context.canvas) throw forbidden("当前宿主回合未开放工作台服务");
      if (!Object.hasOwn(canvasSchemas, action)) throw forbidden();
      const op = action as CanvasOperationName;
      const parsed = parseDynamic(canvasSchemas[op], args);
      const result = await context.canvas.call({ name: op, args: parsed as never }, signal);
      return result ?? null;
    }

    if (service === "question") {
      if (!context.question || action !== "ask") throw forbidden("当前宿主回合未开放提问服务");
      const request = parseStrict(questionAskSchema, args);
      return await context.question.ask(callId, request, signal);
    }

    if (service === "media") {
      if (!context.media) throw forbidden("当前宿主回合未开放媒体服务");
      if (action === "listModels") {
        parseStrict(emptySchema, args);
        return await context.media.listModels();
      }
      if (action === "getStatus") {
        if (!context.media.getStatus) throw forbidden("当前宿主未开放媒体任务查询");
        const { requestId } = parseStrict(taskSchema, args);
        return await context.media.getStatus(requestId, signal);
      }
      if (action === "generateImage" || action === "generateVideo" || action === "generateAudio") {
        const schema = action === "generateImage" ? mediaImageSchema : action === "generateVideo" ? mediaVideoSchema : mediaAudioSchema;
        const { requestId, ...request } = parseStrict(schema, args);
        try {
          return await context.media[action](request as never, signal, requestId);
        } catch (error) {
          const evidence = (error as { data?: { requestId?: unknown; taskNotCreated?: unknown } } | undefined)?.data;
          if (requestId && evidence?.taskNotCreated === true && evidence.requestId === requestId) {
            throw Object.assign(new Error(error instanceof Error ? error.message : "媒体请求未完成"), {
              code: "MEDIA_TASK_NOT_CREATED",
              status: 400,
            });
          }
          throw error;
        }
      }
      if (!context.media.music) throw forbidden("当前宿主未开放音乐服务");
      if (action === "generateMusic") {
        const parsed = parseStrict(musicGenerateSchema, args);
        const model = (await context.media.listModels()).find(item => item.modelId === parsed.input.modelId && item.music);
        if (!model?.music) throw badRequest("音乐模型不在当前目录中");
        const input = parseStrict(musicInputForModelSchema(model.music), parsed.input);
        return await context.media.music.submit({ kind: "music", input: input as MusicInput, requestId: parsed.requestId }, signal);
      }
      if (action === "getMusicStatus" || action === "recoverMusic" || action === "stopMusic") {
        const { requestId } = parseStrict(taskSchema, args);
        const method = action === "getMusicStatus" ? "status" : action === "recoverMusic" ? "recover" : "stop";
        return (await context.media.music[method](requestId, signal)) ?? { taskId: requestId };
      }
      if (Object.hasOwn(musicSourceSchemas, action)) {
        const sourceAction = action as MusicSourceAction;
        const parsed = parseDynamic(musicSourceSchemas[sourceAction], args);
        return await context.media.music.source(sourceAction, parsed as Record<string, unknown>, signal);
      }
      throw forbidden();
    }

    if (service === "pluginBuilder") {
      if (!context.pluginBuilder) throw forbidden("当前宿主回合未开放插件构建服务");
      const request = parseStrict(pluginBuilderRequestSchema, { ...args, action });
      const result = await context.pluginBuilder.execute(callId, request, signal, undefined, {} as never);
      return { content: result.content, details: result.details ?? null };
    }

    if (service === "search") {
      if (!context.search || action !== "query") throw forbidden("当前宿主回合未开放联网搜索服务");
      const request = parseStrict(searchQuerySchema, args);
      const searchSignal = AbortSignal.any([signal, AbortSignal.timeout(request.timeoutMs)]);
      const result = await context.search.query(request, searchSignal);
      signal.throwIfAborted();
      const sources = Array.isArray(result.sources) ? result.sources.slice(0, request.maxResults) : [];
      return {
        sources,
        truncated: result.truncated === true || (Array.isArray(result.sources) && result.sources.length > request.maxResults),
      };
    }

    if (service === "modelCatalog") {
      if (!context.modelCatalog || action !== "list") throw forbidden("当前宿主回合未开放模型目录服务");
      parseStrict(emptySchema, args);
      return await context.modelCatalog.list(signal);
    }

    if (service === "mailboxDelivery") {
      if (!context.mailboxDelivery || action !== "deliver") throw forbidden("当前宿主回合未开放邮件提醒投递服务");
      const request = parseStrict(mailboxDeliverySchema, args);
      const result = await context.mailboxDelivery.deliver(request, signal);
      signal.throwIfAborted();
      return { delivered: result.delivered === true, ...(result.duplicate !== undefined ? { duplicate: result.duplicate === true } : {}) };
    }

    if (service === "companionWindow") {
      if (!context.companionWindow) throw forbidden("当前宿主回合未开放桌面伴侣浮窗服务");
      if (action === "loadState") {
        parseStrict(emptySchema, args);
        return await context.companionWindow.loadState(signal);
      }
      if (action === "saveState") {
        const { state } = parseStrict(companionWindowStateSchema, args);
        return await context.companionWindow.saveState(state, signal);
      }
      if (action === "open") {
        const request = parseStrict(companionWindowOpenSchema, args);
        return await context.companionWindow.open(request, signal);
      }
      if (action === "close") {
        parseStrict(emptySchema, args);
        return await context.companionWindow.close(signal);
      }
      if (action === "sync") {
        const { state } = parseStrict(companionWindowStateSchema, args);
        return await context.companionWindow.sync(state, signal);
      }
      if (action === "status") {
        parseStrict(emptySchema, args);
        return await context.companionWindow.status(signal);
      }
      throw forbidden();
    }

    throw forbidden();
  };
}

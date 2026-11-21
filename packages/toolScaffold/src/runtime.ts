import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { KernelTool } from "@coda/agent-kernel";
import type { PluginManifestV2 } from "@coda/contracts/pluginManifest";
import type { Rule } from "@form-create/element-ui";
import type { FfmpegFactory } from "@coda/ffmpeg/types";
import type { Stats } from "@coda/file";
import { z } from "zod";
import type { MediaContext } from "@coda/media/types";
import { parsePluginManifest, pluginLimits, pluginNamePattern, pluginSpecificFields, readPluginHeader, type PluginManifest } from "@coda/contracts/pluginManifest";
import type { CanvasToolCall, QuestionAnswer, QuestionRequest } from "@coda/contracts/agent/toolCalls";

export type { MediaModel, MediaReference, MediaGenerationRequest, GeneratedMedia, MediaContext } from "@coda/media/types";
export type { CanvasToolCall, QuestionAnswer, QuestionField, QuestionRequest, ToolCall } from "@coda/contracts/agent/toolCalls";

export type { ToolDefinition } from "@earendil-works/pi-coding-agent";
export type { FfmpegFactory, FfmpegCommand, FfprobeData } from "@coda/ffmpeg/types";

export const asrRequestSchema = z.strictObject({
  path: z.string().min(1).max(4096).refine(path => !/^(?:[\\/]|[a-z][a-z\d+.-]*:)/i.test(path)
    && !path.replaceAll("\\", "/").split("/").includes(".."), "音频路径必须位于工作区内"),
  lang: z.string().min(1).max(100).optional(),
});

export const toolNameSchema = z.string().max(pluginLimits.name).regex(pluginNamePattern);
// 工具专属字段；公共字段（版本、作者、仓库等）由 @coda/contracts/pluginManifest 统一校验。
export const toolSpecificSchema = z.strictObject({
  name: toolNameSchema,
  prompt: z.string().max(20000).default(""),
  components: z.array(z.string().max(96).regex(/^[a-z][a-zA-Z0-9_]*$/)).max(100)
    .refine(names => new Set(names).size === names.length, "工具组件名称不能重复").default([]),
  configComponent: z.boolean().default(false),
  configRules: z.array(z.record(z.string(), z.json())).max(100).default([]),
});

export type ToolMetadata = PluginManifest & Omit<z.infer<typeof toolSpecificSchema>, "configRules"> & { configRules: Rule[] };

// 解析工具产物首行元数据；不执行脚本。
export function parseToolMetadata(source: string, name: string): ToolMetadata {
  const header = readPluginHeader(source, "tool");
  const common = parsePluginManifest(header, "tool");
  const specific = toolSpecificSchema.safeParse(pluginSpecificFields(header));
  if (!specific.success) throw Object.assign(new Error("工具元数据无效，请使用工具脚手架重新构建"), { status: 400 });
  if (specific.data.name !== name) throw Object.assign(new Error("工具文件名与元数据中的工具名称不一致"), { status: 400 });
  if (!common.description) throw Object.assign(new Error("工具清单缺少 description"), { status: 400 });
  return { ...common, ...specific.data, configRules: specific.data.configRules as Rule[] };
}

export interface NodeToolInfo {
  nodeId: string;
  name: `node:${string}`;
  nodeLabel?: string;
  description: string;
  parameters: Record<string, unknown>;
}

export interface NodeToolCall {
  nodeId: string;
  name: `node:${string}`;
  args: Record<string, unknown>;
}

export interface NodeToolsContext {
  readonly tools: NodeToolInfo[];
  readonly version: number;
  list(nodeIds: string[], names?: string[]): IterableIterator<NodeToolInfo>;
  call(request: NodeToolCall, signal?: AbortSignal): Promise<unknown>;
}

export interface CanvasInfo {
  id: string;
  tools: NodeToolInfo[];
}

export interface CanvasContext extends CanvasInfo {
  getNodeLabel?(nodeId: string): string | undefined;
  call(request: CanvasToolCall, signal?: AbortSignal): Promise<unknown>;
}

export interface QuestionContext {
  ask(toolCallId: string, request: QuestionRequest, signal?: AbortSignal): Promise<QuestionAnswer>;
}

export type SkillScope = "workspace" | "global";
export type SkillLocation = { name: string; scope?: SkillScope; path?: string };
export type SkillDocument = { name: string; scope: SkillScope; path: string; content: string };

export interface SkillContext {
  list(scope?: SkillScope): { name: string; description: string; scope: SkillScope; filePath: string; disableModelInvocation: boolean }[];
  read(request: SkillLocation, signal?: AbortSignal): Promise<SkillDocument>;
  create(request: SkillLocation & { content: string }, signal?: AbortSignal): Promise<Omit<SkillDocument, "content">>;
  update(request: SkillLocation & { content: string }, signal?: AbortSignal): Promise<Omit<SkillDocument, "content">>;
}

export interface ToolFiles {
  readFile(path: string, readOnly?: boolean): Promise<Buffer>;
  access(path: string, readOnly?: boolean): Promise<void>;
  stat(path: string, readOnly?: boolean): Promise<Stats>;
  readdir(path: string, readOnly?: boolean): Promise<string[]>;
  detectImageMimeType(path: string, readOnly?: boolean): Promise<string | null>;
  writeFile(path: string, content: string | Uint8Array, exclusive?: boolean): Promise<void>;
  mkdir(path: string, recursive?: boolean): Promise<void>;
  rename(path: string, target: string): Promise<void>;
  remove(path: string, recursive?: boolean): Promise<void>;
  copyFile(path: string, target: string, exclusive?: boolean): Promise<void>;
  importImage(url: string): Promise<{ path: string; mimeType: string }>;
}

export interface ToolContext {
  mainMailbox?: { file: string; modelId: string } | "mcp";
  asr: {
    transcribe(path: string, options?: { lang?: string; signal?: AbortSignal }): Promise<string>;
  };
  assets?: { execute: ToolDefinition["execute"] };
  pluginBuilder?: { execute: ToolDefinition["execute"] };
  browser?: {
    execute(sessionId: string, args: Record<string, unknown>, config: Record<string, unknown>, signal?: AbortSignal,
      onUpdate?: Parameters<ToolDefinition["execute"]>[3]): ReturnType<ToolDefinition["execute"]>;
  };
  ffmpeg(signal?: AbortSignal): Promise<FfmpegFactory>;
  media?: Omit<MediaContext, "music"> & { music?: NonNullable<MediaContext["music"]> & {
    source(action: "musicConnectionStatus" | "musicWorks" | "musicUploadCreate" | "musicUploadContent" | "musicUploadStatus" | "musicUploadRemove" | "musicBilibiliResolve" | "musicBilibiliExtract", input?: Record<string, unknown>, signal?: AbortSignal): Promise<unknown>;
  } };
  canvas?: CanvasContext;
  question?: QuestionContext;
  skills?: SkillContext;
  cwd: string;
  dataDirectory?: string;
  config: Record<string, unknown>;
  files: ToolFiles;
  resolvePath(path: string, readOnly?: boolean): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
  sdk: Pick<typeof import("@earendil-works/pi-coding-agent"),
    "defineTool" | "createReadToolDefinition" | "createWriteToolDefinition" |
    "createEditToolDefinition" | "createLsToolDefinition" | "detectSupportedImageMimeTypeFromFile">;
}

export interface ToolManagementContext {
  mainMailbox?: { file: string; deliver?: (id: string, label: string, suffix: string) => Promise<void> };
  config: Record<string, unknown>;
  dataDirectory: string;
  signal?: AbortSignal;
  saveConfig(config: Record<string, unknown>): Promise<Record<string, unknown>>;
}

export interface ToolPlugin {
  validateConfig(config: Record<string, unknown>): Record<string, unknown>;
  createTools(context: ToolContext): ToolDefinition[] | Promise<ToolDefinition[]>;
  manage?(action: string, input: Record<string, unknown>, context: ToolManagementContext): Promise<unknown>;
  dispose?(): void | Promise<void>;
}

// Distinct from the v1 ToolContext: only the virtual @coda/host module provides I/O.
export interface ToolPluginV2 {
  createTools(context: { config: Record<string, unknown> }): KernelTool[] | Promise<KernelTool[]>;
  validateConfig?(config: Record<string, unknown>): Record<string, unknown>;
  manage?(action: string, input: Record<string, unknown>, signal: AbortSignal): Promise<unknown>;
  dispose?(): void | Promise<void>;
}
export type ToolManifestV2 = PluginManifestV2 & { type: "tool" };

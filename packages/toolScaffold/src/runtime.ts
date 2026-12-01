import type { KernelTool } from "@coda/agent-kernel";
import type { PluginManifestV2 } from "@coda/contracts/pluginManifest";
import type { Rule } from "@form-create/element-ui";
import { z } from "zod";
import { parsePluginManifest, pluginLimits, pluginNamePattern, pluginSpecificFields, readPluginHeader, type PluginManifest } from "@coda/contracts/pluginManifest";
import type { CanvasToolCall } from "@coda/contracts/agent/toolCalls";

export type { MediaModel, MediaReference, MediaGenerationRequest, GeneratedMedia, MediaContext } from "@coda/media/types";
export type { CanvasToolCall, QuestionAnswer, QuestionField, QuestionRequest, ToolCall } from "@coda/contracts/agent/toolCalls";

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

// Only the virtual @coda/host module provides I/O.
export interface ToolPluginV2 {
  createTools(context: { config: Record<string, unknown> }): KernelTool[] | Promise<KernelTool[]>;
  validateConfig?(config: Record<string, unknown>): Record<string, unknown>;
  manage?(action: string, input: Record<string, unknown>, signal: AbortSignal): Promise<unknown>;
  dispose?(): void | Promise<void>;
}
export type ToolManifestV2 = PluginManifestV2 & { type: "tool" };

// 工具调用与提问的共享类型。工具脚手架从这里重新导出，contracts 不依赖任何插件实现包。
import type { KernelMediaContent } from "../kernelEvent.ts";

export interface CanvasToolCall {
  name: string;
  args: Record<string, unknown>;
}

export interface QuestionField {
  field: string;
  title: string;
  type: "input" | "textarea" | "radio" | "checkbox" | "select" | "inputNumber" | "switch";
  required?: boolean;
  options?: string[];
  placeholder?: string;
  defaultValue?: string | number | boolean | string[];
}

export interface BotChoiceOption {
  label: string;
  file: string;
  name: string;
}

export interface QuestionRequest {
  title: string;
  question: string;
  options?: string[];
  multiple?: boolean;
  defaultValue?: string[];
  fields?: QuestionField[];
  // 跨设备转发授权时展示电脑上实际工具的参数，不能据此扩展授权。
  toolArgs?: Record<string, unknown>;
  // 宿主发起的工具授权（如 bot 的自动审查），页面显示为允许/拒绝卡；插件提问不设置。
  permission?: boolean;
  // 宿主发起的模型选择（如 Coda 生成媒体前），页面显示为模型选择卡，options 为模型名称，第一项是 Agent 原本选的；插件提问不设置。
  modelChoice?: boolean;
  // 模型选择卡上各模型可调的生成参数：键为 options 中的模型名称，defaultValue 已换成该模型支持的值；回答经 values 回传。
  modelParams?: Record<string, QuestionField[]>;
  // 宿主发起的目标 Coda 选择（如 messageBot 名称未匹配或重名时），页面显示为带头像的 Coda 选择卡；插件提问不设置。
  botChoice?: BotChoiceOption[];
}

export interface QuestionAnswer {
  answer: string;
  values?: Record<string, string | number | boolean | string[]>;
  skipped?: boolean;
}

/** 工具结果里的 codaKernel/1.1 音视频与资源引用；path 为工作区相对路径，页面按路径读取。 */
export type ToolMedia = { type: "audio" | "video" | "resource"; path: string; mimeType?: string; name?: string };

/** 每个引用写成一条工作区相对的 Markdown 链接：对话按扩展名播放音视频，其他文件显示为链接。
 *  路径逐段编码（含括号、?、#），名称转义 Markdown 符号。 */
export function toolMediaMarkdown(media: readonly ToolMedia[]) {
  return media.map(item => {
    const label = (item.name || item.path.split(/[\\/]/).pop() || item.path).replace(/[\\`*_[\]<>]/g, "\\$&");
    const href = item.path.split(/[\\/]/).map(part => encodeURIComponent(part).replace(/[()]/g, c => c === "(" ? "%28" : "%29")).join("/");
    return `[${label}](${href})`;
  }).join("\n\n");
}

/** 轨迹图中的真实活动轨道类别（由后端按工具真实语义分类并透传，供 Harness 与 Science 轨迹分流复用）。 */
export type TrajectoryLane = "thinking" | "explore" | "search" | "edit" | "execute" | "delegate";

export type ToolCall = {
  id: string;
  name: string;
  args?: Record<string, unknown>;
  status: "running" | "success" | "error" | "interrupted";
  result?: string;
  media?: ToolMedia[];
  question?: QuestionRequest & { callId: string };
  /** 后端分类的语义轨道类别。 */
  lane?: TrajectoryLane;
  /** 后端记录的开始时间戳（Unix ms）。 */
  startedAt?: number;
  /** 后端记录的执行耗时（ms）。 */
  durationMs?: number;
};

// 与 Pi 工具执行结果的结构一致；只列出跨前后端传输的字段。
export type ToolResult = {
  content: ({ type: "text"; text: string } | { type: "image"; data: string; mimeType: string } | KernelMediaContent)[];
  details: unknown;
  isError?: boolean;
};

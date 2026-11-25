import type { AiImageContent, AiJson, AiModel, AiTextContent, AiUsage } from "@coda/contracts/ai";

export interface HostToolResult<TDetails = unknown> {
  content: (AiTextContent | AiImageContent)[];
  details: TDetails;
  structuredContent?: AiJson;
  usage?: AiUsage;
  isError?: boolean;
  terminate?: boolean;
}

export interface HostToolExecutionContext {
  cwd: string;
  mode: string;
  hasUI: boolean;
  signal?: AbortSignal;
  model?: Pick<AiModel, "id" | "input">;
  sessionManager: { getSessionId(): string };
}

// 宿主审查与 v1 插件共用的进程内调用形状。C3 工具经适配后也在这里注册。
export interface HostToolDefinition<TDetails = unknown> {
  name: string;
  label: string;
  description: string;
  parameters: object;
  promptSnippet?: string;
  promptGuidelines?: string[];
  executionMode?: "sequential" | "parallel";
  execute(toolCallId: string, params: unknown, signal: AbortSignal | undefined,
    onUpdate: ((partialResult: HostToolResult<TDetails>) => void) | undefined, ctx: HostToolExecutionContext): Promise<HostToolResult<TDetails>>;
}

import type { HostToolDefinition } from "@coda/agent-kernel";
import type { ToolSdk } from "@coda/tools-scaffold/runtime";
import {
  createBashToolDefinition, createEditToolDefinition, createLsToolDefinition, createReadToolDefinition,
  createWriteToolDefinition, detectSupportedImageMimeTypeFromFile, getShellConfig, type ToolDefinition,
} from "@earendil-works/pi-coding-agent";

// 保留插件各自的 SDK 对象；内置工具的 schema、参数预处理与执行上下文原样交给 pi。
export function createFileToolSdk(): ToolSdk {
  return {
    defineTool: tool => tool,
    createReadToolDefinition: (cwd, options) => createReadToolDefinition(cwd, options),
    createWriteToolDefinition: (cwd, options) => createWriteToolDefinition(cwd, options),
    createEditToolDefinition: (cwd, options) => createEditToolDefinition(cwd, options),
    createLsToolDefinition: (cwd, options) => createLsToolDefinition(cwd, options),
    detectSupportedImageMimeTypeFromFile: path => detectSupportedImageMimeTypeFromFile(path),
  };
}

export function createHostBashTool(cwd: string, shellPath?: string): HostToolDefinition {
  return createBashToolDefinition(cwd, {
    exposeSessionEnvironment: false, shellPath,
    spawnHook: shellPath ? context => {
      const bash = getShellConfig();
      return { ...context, env: { ...context.env, CODA_JOB_BASH: bash.shell, CODA_JOB_STDIN: bash.commandTransport === "stdin" ? "1" : "0" } };
    } : undefined,
  });
}

// 宿主包装后的 execute 是唯一执行入口；保留原对象上的内置参数预处理与插件元数据。
export function toPiToolDefinition(tool: HostToolDefinition): ToolDefinition {
  return tool;
}

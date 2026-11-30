import { redactSecrets } from "./redaction";
export { redactSecrets, redactToolOutput } from "./redaction";
import { getLocale, t, validationOptions } from "@/lib/i18n";
import { z } from "zod";
import type { HostKernelTool } from "@/agent/kernel/tools";
import { kernelCommands } from "@coda/contracts/kernelEvent";
import { callControl, listConnections } from "@/utils/mcp/control";
import { getAppRequestHeaders, getMcpRuntime } from "@/utils/mcp/runtime";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import {
  appOperations,
  appOperationSchema,
  isReadOnlyAppOperation,
  listAppOperationsResult,
  listAppOperationsSchema,
  maxAssetOperationBytes as maxBytes,
} from "./operationSpecs";

export { appOperations, appOperationSchema, isReadOnlyAppOperation, listAppOperationsResult, listAppOperationsSchema };

export async function runAppOperation(name: string, parameters: Record<string, unknown>, signal: AbortSignal, localClient = true): Promise<unknown> {
  const operation = appOperations.find(item => item.name === name);
  if (!operation) throw new Error(t`未知应用操作：${name}`);
  const args = operation.parameters.parse(parameters, validationOptions()) as Record<string, unknown>;
  // 本机 HTTP 转发不会携带接力上下文，主人模型配置的限制须在转发前执行。
  if (operation.name === "saveBotModel" && isCloudRelayActive() && parseCustomModelKey(args.modelId as string)) {
    throw Object.assign(new Error("接力设备只能选择账号模型"), { status: 403 });
  }
  const origin = getMcpRuntime().appOrigin;
  if (!origin) throw new Error("Coda Bot 服务尚未就绪");
  const url = new URL(operation.path, origin);
  const headers: Record<string, string> = {
    ...getAppRequestHeaders(),
    "x-coda-workspace": "1",
    "x-coda-agent-operation": "1",
    "x-coda-local-client": localClient ? "1" : "0",
    Origin: origin,
    Referer: `${origin}/`,
    "Accept-Language": getLocale(),
  };
  let body: string | ArrayBuffer | undefined;
  if (operation.name === "saveAsset") {
    url.searchParams.set("path", args.path as string);
    body = new Uint8Array(Buffer.from(args.base64 as string, "base64")).buffer;
    if (body.byteLength > maxBytes) throw new Error("素材文件不能超过 20 MB");
    headers["Content-Type"] = "application/octet-stream";
  } else if (operation.method === "GET") {
    for (const [key, value] of Object.entries(args)) if (value !== undefined) url.searchParams.set(key, String(value));
  } else {
    body = JSON.stringify(args, (_key, value) => {
      if (value === "[REDACTED]") throw new Error("不能保存脱敏占位符，请填写实际值");
      return value;
    });
    headers["Content-Type"] = "application/json";
  }
  const response = await fetch(url, { method: operation.method, headers, body, signal, redirect: "error" });
  if (operation.name === "readAsset" && response.ok) {
    if (Number(response.headers.get("content-length")) > maxBytes) {
      await response.body?.cancel();
      throw new Error("素材文件不能超过 20 MB");
    }
    const bytes = Buffer.from(await response.arrayBuffer());
    if (bytes.byteLength > maxBytes) throw new Error("素材文件不能超过 20 MB");
    return { path: args.path, mimeType: response.headers.get("content-type"), base64: bytes.toString("base64") };
  }
  const result = await response.json().catch(() => null) as { code?: number; data?: unknown; message?: string } | null;
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || t`应用操作失败（${response.status}）`);
  return result.data ?? null;
}

export async function executeAppOperation(
  name: string, parameters: Record<string, unknown>, signal: AbortSignal, resolveAgentDirectory: () => string | Promise<string>,
  localClient = true, restricted = false,
) {
  const operation = appOperations.find(item => item.name === name);
  if (!operation) throw new Error("应用操作不存在，请查询 listAppOperations");
  // 受限设备不能访问未共享的全局素材库；其余写入仍按 localClient 规则拒绝。
  if (restricted && operation.path.startsWith("/api/assets/")) {
    throw Object.assign(new Error("共享连接不能访问全局素材库"), { status: 403 });
  }
  if (!localClient && !operation.readOnly && !operation.path.startsWith("/api/agent/")) {
    throw Object.assign(new Error("请在桌面端或服务器本机执行此应用管理操作"), { status: 403 });
  }
  const nextParameters = { ...parameters };
  if (operation.path.startsWith("/api/agent/")) nextParameters.directory = await resolveAgentDirectory();
  const result = await runAppOperation(operation.name, nextParameters, signal, localClient);
  const refreshErrors: string[] = [];
  if (operation.refresh) {
    const resourceName = operation.refresh.nameField ? nextParameters[operation.refresh.nameField] : (result as { name?: string } | null)?.name;
    for (const connection of listConnections()) {
      try { await callControl(connection.id, "refreshResources", { type: operation.refresh.type, name: resourceName }, signal); }
      catch (error) { refreshErrors.push(error instanceof Error ? error.message : String(error)); }
    }
  }
  return { result: redactSecrets(result), ...(refreshErrors.length ? { refreshErrors } : {}) };
}

export function createAppOperationTools(resolveAgentDirectory: () => string | Promise<string>, localClient = true, restricted = false): HostKernelTool[] {
  return [
    {
      name: "listAppOperations",
      label: "查询应用操作",
      description: "Look up app operations and their parameters for nodes, tools, skills, teams, the asset library, Agent history and daily model usage. Query the schema before calling appOperation.",
      parameters: kernelCommands.toolDescriptor.shape.parameters.parse(z.toJSONSchema(listAppOperationsSchema)),
      async execute(params) {
        const { name } = listAppOperationsSchema.parse(params);
        const result = listAppOperationsResult(name);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: z.json().parse(result) };
      },
    },
    {
      name: "appOperation",
      label: "执行应用操作",
      description: "Run an app management operation published by listAppOperations; parameters must match its schema. Use the dedicated tools for file and node work. Install sources, overwrites and uninstalls must match what the user asked for.",
      parameters: kernelCommands.toolDescriptor.shape.parameters.parse(z.toJSONSchema(appOperationSchema)),
      sequential: true,
      async execute(params, signal) {
        const { name, parameters } = appOperationSchema.parse(params);
        const result = await executeAppOperation(name, parameters, signal, resolveAgentDirectory, localClient, restricted);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: z.json().parse(result) };
      },
    },
  ];
}

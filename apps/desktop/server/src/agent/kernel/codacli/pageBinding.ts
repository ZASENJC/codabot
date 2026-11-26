import { isDeepStrictEqual } from "node:util";
import { canvasOperations } from "@coda/tool-canvas/runtime";
import { asrRequestSchema } from "@coda/tools-scaffold/runtime";
import { normalizeWorkspacePath } from "@coda/server-kit/files";
import type { HostToolDefinition } from "@coda/agent-kernel";
import { getConnection, listConnections } from "@/utils/mcp/control";

const documents = new Set(["getDocument", "openDocument", "writeDocument", "switchPanel"]);

/** 连接 ID 由受信宿主从发起页面取得。断线重连后就算复用同一个 ID，新连接也不能接手旧调用。 */
export function bindWorkDocuments(connectionId: string | undefined, directory: string) {
  const original = connectionId && listConnections().some(page => page.id === connectionId) ? getConnection(connectionId) : undefined;
  return (tool: HostToolDefinition): HostToolDefinition[] => {
    if (!documents.has(tool.name)) return [tool];
    if (!original || original.state.directory !== directory) return [];
    return [{
      ...tool,
      execute(...args) {
        if (original.response.destroyed || getConnection(original.id) !== original || original.state.directory !== directory) {
          throw new Error("发起对话的工作台页面已断开或切换目录");
        }
        return tool.execute(...args);
      },
    }];
  };
}

/** Bun 比较插件解析后的目标。在线路上传保留的授权原参，Rust 逐值复核，页面再用同一 schema 取默认值。 */
export function checkedCanvasArgs(tool: string, approved: unknown, operation: string, actual: unknown): unknown {
  if (tool !== operation) throw new Error("画布操作与本次许可不一致");
  if (operation === "transcribeAudio") {
    const expected = asrRequestSchema.parse(approved);
    const parsed = asrRequestSchema.parse(actual);
    if (normalizeWorkspacePath(expected.path) !== normalizeWorkspacePath(parsed.path) || expected.lang !== parsed.lang) {
      throw new Error("转写文件或语言与本次许可不一致");
    }
  } else {
    const schema = canvasOperations.find(item => item.name === operation)?.parameters;
    if (!schema) throw new Error("工作台操作不存在");
    if (!isDeepStrictEqual(schema.parse(approved), schema.parse(actual))) throw new Error("画布参数与本次许可不一致");
  }
  return approved;
}

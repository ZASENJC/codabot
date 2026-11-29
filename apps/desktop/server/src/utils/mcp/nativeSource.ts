// N3-B 开发期开关：对外 MCP 由 Rust 宿主提供，工具与资源在 N3-C 之前仍取自本进程的现有注册。
// 来源只监听回环随机端口，地址与令牌经该代私有代理登记，不挂在应用路由上。
import { randomBytes, timingSafeEqual } from "node:crypto";
import { once } from "node:events";
import { createServer, type IncomingMessage } from "node:http";
import type { AddressInfo } from "node:net";
import { callMcpTool, listMcpTools, readMcpResource } from "@coda/mcp";
import { resolveRequestLocale, runWithLocale, translateError, translateMessage } from "@/lib/i18n";
import { useNativeMcpListener, type NativeMcpStatus } from "@/utils/mcp/runtime";
import { skillResources } from "@/utils/mcp/resources";
import { getMcpTools } from "@/utils/mcp/tools";

const maxBodyBytes = 100 * 1024 * 1024;
const text = { translate: translateMessage, translateError };

async function readBody(req: IncomingMessage) {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of req) {
    size += (chunk as Buffer).length;
    if (size > maxBodyBytes) throw new Error("请求正文过大");
    chunks.push(chunk as Buffer);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8")) as { name: string; arguments?: Record<string, unknown>; sessionId?: string; uri: string };
}

async function run(action: string | undefined, req: IncomingMessage, signal: AbortSignal) {
  const body = await readBody(req);
  if (action === "/tools") return { tools: listMcpTools(await getMcpTools()) };
  if (action === "/call") return callMcpTool(await getMcpTools(), body.name, body.arguments, signal, body.sessionId, text);
  if (action === "/resources") return { resources: await skillResources.list(signal) };
  if (action === "/read") return readMcpResource(skillResources, body.uri, signal, text);
  throw new Error("接口不存在");
}

export function attachNativeMcpListenerOnly({ proxyUrl, proxyToken }: { proxyUrl: string; proxyToken: string }) {
  useNativeMcpListener(async () => {
    const reply = await fetch(`${proxyUrl}/_control/mcpServer/reload`, {
      method: "POST", redirect: "error",
      headers: { "x-coda-vault-proxy-token": proxyToken },
    });
    if (!reply.ok) throw new Error("原生 MCP 服务暂时不可用");
    return await reply.json() as NativeMcpStatus;
  });
  return { close() {} };
}

export async function attachNativeMcp({ proxyUrl, proxyToken }: { proxyUrl: string; proxyToken: string }) {
  const token = randomBytes(32).toString("hex");
  const expected = Buffer.from(`Bearer ${token}`);
  const server = createServer((req, res) => {
    const actual = Buffer.from(req.headers.authorization ?? "");
    if (req.method !== "POST" || actual.length !== expected.length || !timingSafeEqual(actual, expected)) {
      res.writeHead(403).end();
      return;
    }
    // Rust 丢弃请求即取消：连接提前关闭时中止在途工具。
    const abort = new AbortController();
    res.once("close", () => { if (!res.writableEnded) abort.abort(); });
    void runWithLocale(resolveRequestLocale(req.headers["accept-language"]), async () => {
      let reply: object;
      try {
        reply = { result: await run(req.url, req, abort.signal) };
      } catch (error) {
        const code = (error as { code?: unknown } | null)?.code;
        reply = { error: { code: typeof code === "number" && code < 0 ? code : -32603, message: error instanceof Error ? error.message : String(error) } };
      }
      if (!res.destroyed) res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(reply));
    });
  });
  const listening = once(server, "listening");
  server.listen(0, "127.0.0.1");
  await listening;
  // 工具执行时间由对外客户端控制，来源不设请求时限。
  server.requestTimeout = 0;
  server.unref();

  const control = async (action: string, body?: object) => {
    const reply = await fetch(`${proxyUrl}/_control/mcpServer/${action}`, {
      method: "POST", redirect: "error", body: body && JSON.stringify(body),
      headers: { "x-coda-vault-proxy-token": proxyToken, ...(body ? { "content-type": "application/json" } : {}) },
    });
    if (!reply.ok) throw new Error("原生 MCP 服务暂时不可用");
    return reply;
  };
  await control("attach", { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}/`, token });
  useNativeMcpListener(async () => await (await control("reload")).json() as NativeMcpStatus);
  return {
    close() {
      server.close();
      server.closeAllConnections();
    },
  };
}

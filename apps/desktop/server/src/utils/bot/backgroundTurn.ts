import { createHash, randomUUID } from "node:crypto";
import { stripThinkingChain } from "@coda/bot";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { accountVaultProxyTokenHeader, requireAccountVaultProxyConnection } from "@/utils/desktop/accountVaultAuthority";

// 同一连接器事件或定时触发在占用重试时沿用收据，普通转达每次分配独立收据。
export function backgroundRequestId(parts?: string[]): string {
  if (!parts) return randomUUID();
  const bytes = createHash("sha256").update(JSON.stringify(parts)).digest();
  bytes[6] = (bytes[6]! & 15) | 128;
  bytes[8] = (bytes[8]! & 63) | 128;
  const hex = bytes.toString("hex");
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20, 32)].join("-");
}

const activeThreads = new Map<string, string>();
export async function publishGroupStatus(thread:string,session:string,run:string,data:object):Promise<void>{
  const {proxyUrl,proxyToken}=requireAccountVaultProxyConnection();
  const reply=await fetch(`${proxyUrl}/_control/turn/bot`,{method:"POST",redirect:"error",headers:{[accountVaultProxyTokenHeader]:proxyToken,"content-type":"application/json"},body:JSON.stringify({action:"groupStatus",thread,session,run,data})});
  if (!reply.ok && reply.status!==409) throw new Error(`保存群成员发言失败（${reply.status}）`);
}
export async function sendBackgroundPost(thread: string, text:string, details: object):Promise<boolean> {
  const requestId=activeThreads.get(thread);
  if (!requestId) return false;
  const {proxyUrl,proxyToken}=requireAccountVaultProxyConnection();
  const reply=await fetch(`${proxyUrl}/_control/turn/bot`, {method:"POST",redirect:"error",headers:{[accountVaultProxyTokenHeader]:proxyToken,"content-type":"application/json"},body:JSON.stringify({action:"groupPost",requestId,thread,text,details})});
  if(reply.status===409) return false;
  if(!reply.ok)throw new Error(`群聊消息投递状态未知（${reply.status}）`);
  return true;
}

export async function runBackgroundTurn(input: { requestId: string; thread: string } & Record<string, unknown>, signal?: AbortSignal, onEvent?: (event: AgentEvent) => void): Promise<{ sessionFile: string; text: string }> {
  signal?.throwIfAborted();
  const { proxyUrl, proxyToken } = requireAccountVaultProxyConnection();
  const post = (body: object, signal?: AbortSignal) => fetch(`${proxyUrl}/_control/turn/bot`, {
    method: "POST", redirect: "error", headers: { [accountVaultProxyTokenHeader]: proxyToken, "content-type": "application/json" }, body: JSON.stringify(body), signal, timeout: false,
  });
  const cancel = () => { void post({ action: "cancel", requestId: input.requestId }, AbortSignal.timeout(15000)).then(response => {
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
  }).catch(error => console.error("后台回合取消未确认", error)); };
  signal?.addEventListener("abort", cancel, { once: true });
  const registered = !activeThreads.has(input.thread);
  if (registered) activeThreads.set(input.thread,input.requestId);
  try {
    const response = await post({ ...input, action: "run" }, signal);
    if (!response.ok) {
      const error = await response.json().catch(() => ({})) as { message?: string; code?: string };
      throw Object.assign(new Error(error.message ?? `后台回合请求失败（${response.status}）`), { status: response.status, code: error.code });
    }
    if (!response.body || !response.headers.get("content-type")?.startsWith("application/x-ndjson")) throw new Error("后台回合未返回事件流");
    const reader = response.body.getReader();
    const decoder = new TextDecoder("utf-8", { fatal: true });
    const blocks = new Map<string, string>();
    const statusTexts = new Set<string>();
    const prefixes = new Set<string>();
    const tools = new Set<string>();
    let finalBlocks = new Set<string>();
    let done = false;
    let rest = "";
    function processLine(line: string) {
      if (!line.trim()) return;
      const event = JSON.parse(line) as AgentEvent;
      if (event.type === "error") throw Object.assign(new Error(event.message), { code: event.code });
      if (event.type === "done") { if (event.cancelled) throw new Error("已中断"); done = true; }
      if (event.type === "text") {
        blocks.set(event.blockId, event.content ?? (blocks.get(event.blockId) ?? "") + (event.delta ?? ""));
        finalBlocks.add(event.blockId);
      }
      if (event.type === "tool" && !tools.has(event.blockId)) { tools.add(event.blockId); finalBlocks = new Set(); }
      if (event.type === "statusReply") { statusTexts.add(event.content.trim()); if (event.stepBlockPrefix) prefixes.add(event.stepBlockPrefix); }
      onEvent?.(event);
    }
    try {
      for (;;) {
        const chunk = await reader.read();
        if (chunk.done) break;
        const lines = (rest + decoder.decode(chunk.value, { stream: true })).split("\n");
        rest = lines.pop()!;
        for (const line of lines) processLine(line);
        if (rest.length > 64 * 1024 * 1024) throw new Error("后台回合事件超过大小限制");
      }
      processLine(rest + decoder.decode());
    } finally { reader.releaseLock(); }
    if (!done) throw new Error("后台回合事件流提前关闭");
    const text = [...finalBlocks].map(id => stripThinkingChain(blocks.get(id) ?? "")).filter(Boolean).join("\n") || [...blocks].reverse().flatMap(([id, value]) => {
      const text = stripThinkingChain(value);
      return text && !statusTexts.has(text) && ![...prefixes].some(prefix => id.startsWith(prefix)) ? [text] : [];
    })[0] || "";
    return { sessionFile: input.thread, text };
  } finally { if (registered && activeThreads.get(input.thread)===input.requestId) activeThreads.delete(input.thread); signal?.removeEventListener("abort", cancel); }
}

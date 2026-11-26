import type { Request } from "express";
import { nativeRequestSource } from "@/utils/mobileLink";
import { isLocalWorkspaceRequest } from "@/utils/workspace";
import { browserRuntime } from "./index";

interface Owner { sessionId: string; historyId: string; directory: string; source: string; lease: string | null; localOwner: boolean }
const owners = new Map<string, Owner>();

// 只由当前代的父子私有通道登记，HTTP 入口只能验证已登记的会话。
export function registerTemporaryOwner(owner: Owner) {
  const old = owners.get(owner.sessionId);
  if (old && (old.directory !== owner.directory || old.historyId !== owner.historyId || old.source !== owner.source || old.lease !== owner.lease || old.localOwner !== owner.localOwner)) throw new Error("临时浏览器归属已变化");
  owners.set(owner.sessionId, owner);
}
export async function closeTemporaryOwner(id: string) {
  const owner = owners.get(id);
  if (!owner) return;
  await browserRuntime.closeOwner(owner.directory, owner.historyId);
  if (owners.get(id) === owner) owners.delete(id);
}
export function temporaryBrowserScope(req: Request, sessionId: string | undefined, browserId: string) {
  if (!sessionId) {
    for (const owner of owners.values()) {
      if (browserRuntime.hasOwner(owner.directory, owner.historyId, browserId)) throw Object.assign(new Error("请通过临时对话身份访问此浏览器"), {status:403});
    }
    return;
  }
  const owner = owners.get(sessionId);
  if (!owner) return;
  const source = nativeRequestSource(req);
  const identity = source.kind === "local" ? "local" : `${source.kind}:${source.scope}`;
  const localOwner = isLocalWorkspaceRequest(req);
  if (owner.source !== identity || owner.lease !== (req.get("x-coda-lease") ?? null) || owner.localOwner !== localOwner || !browserRuntime.hasOwner(owner.directory, owner.historyId, browserId)) throw Object.assign(new Error("浏览器会话不属于此临时对话"), {status:404});
  return owner.directory;
}

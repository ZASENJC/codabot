// N3-C P2 ①：当 `CODA_N3_NATIVE_REGISTRY=1` 开启时，页面控制连接只注册在 Rust `PageControl`，
// Bun 侧 A2A 任务与插件构建器经外壳私有回环 `/_control/native/pageControl` 转调同一实例。
import type { z } from "zod";
import type { controlStateSchema } from "./control";

type ControlState = z.infer<typeof controlStateSchema>;
export type NativeControlConnection = { id: string; state: ControlState };

let authority: { proxyUrl: string; proxyToken: string } | undefined;

export function attachNativePageControlAuthority(config: { proxyUrl: string; proxyToken: string }) {
  authority = config;
}

export function isNativePageControlEnabled() {
  return authority !== undefined;
}

async function callAuthority<T>(payload: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
  if (!authority) throw new Error("原生页面控制通道未连接");
  const response = await fetch(`${authority.proxyUrl}/_control/native/pageControl`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "x-coda-vault-proxy-token": authority.proxyToken,
    },
    body: JSON.stringify(payload),
    signal,
    redirect: "error",
  });
  if (!response.ok) {
    throw new Error(`原生页面控制调用失败（${response.status}）`);
  }
  const envelope = await response.json() as { ok?: boolean; value?: T; message?: string };
  if (!envelope.ok) {
    throw new Error(envelope.message || "原生页面控制调用失败");
  }
  return envelope.value as T;
}

export function nativeListConnections(signal?: AbortSignal): Promise<NativeControlConnection[]> {
  return callAuthority<NativeControlConnection[]>({ action: "listConnections" }, signal);
}

export function nativeGetConnection(
  id?: string,
  directory?: string,
  signal?: AbortSignal,
): Promise<NativeControlConnection | null> {
  return callAuthority<NativeControlConnection | null>({
    action: "getConnection",
    ...(id ? { id } : {}),
    ...(directory ? { directory } : {}),
  }, signal);
}

export function nativeCallControl(
  connectionId: string,
  name: string,
  args: Record<string, unknown>,
  signal?: AbortSignal,
  directory?: string,
): Promise<unknown> {
  return callAuthority<unknown>({
    action: "callControl",
    connectionId,
    name,
    args,
    ...(directory ? { directory } : {}),
  }, signal);
}

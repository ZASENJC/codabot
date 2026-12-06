import type { HarnessRemoteForward } from "@coda/contracts/harnessRemote";
import { forwardedUrl, loopbackTarget } from "./terminalUrls";

type Forwarder = { forwardPort(hostId: string, target: { remotePort: number; remoteHost?: string }): Promise<HarnessRemoteForward> };

/**
 * 在本机浏览器打开远端给出的网址：指向远端本机的（localhost、127.x、0.0.0.0、[::1]）先转发端口（已有同目标转发时复用），
 * 再打开本机转发地址并保留路径、查询与锚点；其他网址原样打开。终端链接、远端程序的打开请求与文档预览里的链接共用。
 */
export async function openRemoteUrl(session: Forwarder, openExternal: (url: string) => Promise<unknown>, hostId: string, url: string) {
  const local = loopbackTarget(url);
  if (!local) {
    await openExternal(url);
    return;
  }
  const forward = await session.forwardPort(hostId, local);
  await openExternal(forwardedUrl(url, forward.localPort));
}

/** 远端 `BROWSER` 转交脚本经 OSC 7766 发来的打开请求：`open;<网址的 UTF-8 十六进制>`；只认 http(s)。 */
export function parseOpenRequest(data: string): string | null {
  const match = /^open;((?:[0-9a-f]{2})+)$/iu.exec(data);
  if (!match || match[1]!.length > 32_768) return null;
  const bytes = new Uint8Array(match[1]!.length / 2);
  for (let index = 0; index < bytes.length; index += 1) bytes[index] = parseInt(match[1]!.slice(index * 2, index * 2 + 2), 16);
  let url: URL;
  try {
    url = new URL(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    return null;
  }
  return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
}

/** 打开请求在提示条里的简短写法：主机加路径，过长截断。 */
export function shortUrl(url: string, max = 48) {
  const parsed = new URL(url);
  const text = `${parsed.host}${parsed.pathname === "/" ? "" : parsed.pathname}${parsed.search ? "?…" : ""}`;
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

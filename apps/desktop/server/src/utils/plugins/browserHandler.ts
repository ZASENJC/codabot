import {
  assertBrowserGuestArgsSafe,
  assertBrowserWireSizeWithinLimit,
  isAllowedBrowserAction,
  type BrowserActionName,
  type BrowserHandler,
} from "@coda/host/browser";
import { browserActionSchema, browserConfigSchema } from "@coda/tool-browser/protocol";
import { getRuntimePlatform } from "@/lib/platform";
import { browserRuntime } from "@/utils/browser";

const forbidden = (message = "当前宿主回合未开放浏览器能力") =>
  Object.assign(new Error(message), { code: "FORBIDDEN", status: 403 });

export interface BrowserCapabilityOptions {
  cwd: string;
  ownerSessionId: string;
  /** 宿主側讀取的插件設定（executablePath、allowPrivateNetwork 嚴格取自此處，不可由客體覆寫）。 */
  config: Record<string, unknown>;
  restricted?: boolean;
}

/**
 * 受信 Bun 宿主側的 C1 `browser` 能力執行器，重用既有 `browserRuntime.execute`。
 * 保留 `cwd` + `ownerSessionId` 隔離、逾時、私網/SSRF 防護與截圖 wire 大小上限檢查。
 */
export function createBrowserCapabilityHandler(options: BrowserCapabilityOptions): BrowserHandler {
  const trustedConfig = browserConfigSchema.parse(options.config);
  const restricted = options.restricted === true;

  return async (
    action: BrowserActionName,
    session: string | undefined,
    args: Record<string, unknown>,
    signal: AbortSignal,
  ) => {
    signal.throwIfAborted();
    if (restricted || getRuntimePlatform().mobile) {
      throw forbidden("当前环境不允许调用本地浏览器");
    }
    if (!isAllowedBrowserAction(action)) {
      throw forbidden();
    }
    assertBrowserGuestArgsSafe(args);

    const merged: Record<string, unknown> = { ...args, action };
    if (session !== undefined && merged.browserSessionId === undefined) {
      merged.browserSessionId = session;
    }
    const parsed = browserActionSchema.parse(merged);
    const result = await browserRuntime.execute(
      options.cwd,
      options.ownerSessionId,
      parsed,
      trustedConfig,
      signal,
    );
    signal.throwIfAborted();
    const output = {
      content: result.content,
      details: result.details ?? null,
    };
    assertBrowserWireSizeWithinLimit(action, output);
    return output;
  };
}

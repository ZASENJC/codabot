import conf from "@/utils/conf";
import type { SessionOptions } from "./sessionOptions";
import { getCodacliAvailability } from "./codacli/control";
import { assertRecoverableHistory, createCodacliSession } from "./codacli/session";

export { getCodacliAvailability };
export { assertCodacliWriteAccess } from "./codacli/session";
export { createHistory, openHistory, memoryHistory } from "./history";

export async function selectHostKernel(): Promise<{ kernel: "pi" | "codacli"; reason?: string }> {
  if (conf.get("settings.agent.kernel") !== "codacli") return { kernel: "pi" };
  const status = await getCodacliAvailability();
  return status.available ? { kernel: "codacli" } : { kernel: "pi", reason: status.reason };
}

export async function createHostSession(options: SessionOptions, selection?: Awaited<ReturnType<typeof selectHostKernel>>) {
  assertRecoverableHistory(options.history);
  const selected = selection ?? await selectHostKernel();
  if (selected.kernel === "codacli") return createCodacliSession(options);
  if (selected.reason) {
    if (options.onFallback) options.onFallback(selected.reason);
    else console.warn(selected.reason);
  }
  return (await import("./pi/session")).createPiSession(options);
}

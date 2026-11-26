import type { SessionOptions } from "./sessionOptions";
import { getCodacliAvailability } from "./codacli/control";
import { createCodacliSession } from "./codacli/session";

export { getCodacliAvailability };
export { assertCodacliWriteAccess } from "./codacli/session";
export { createHistory, openHistory, memoryHistory } from "./history";

export async function selectHostKernel() {
  const status = await getCodacliAvailability();
  if (!status.available) throw Object.assign(new Error(status.reason), { status: 409, code: "KERNEL_UNAVAILABLE" });
  return createCodacliSession;
}

export async function createHostSession(options: SessionOptions) {
  return (await selectHostKernel())(options);
}

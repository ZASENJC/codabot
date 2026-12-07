import { ref } from "vue";
import type { HarnessRemoteConnectRequest, HarnessRemotePrompt } from "@coda/contracts/harnessRemote";
import { connectHost, errorCode, errorMessage, patchHost } from "./remoteApi";
import type { RemoteSession } from "./remoteSession";
import { warnIfSelfHost } from "./selfHostWarning";

export type ConnectFlowState =
  | { kind: "trust"; hostId: string; keyType: string; fingerprint: string; knownHosts: "match" | "absent" }
  | { kind: "prompt"; hostId: string; attemptId: string; name: string; instructions: string; prompts: HarnessRemotePrompt[] }
  | { kind: "changed"; hostId: string; message: string }
  | { kind: "error"; hostId: string; message: string };

// 连接流程：连接 → 指纹确认 / keyboard-interactive 作答 / 指纹变更阻断 / 错误；答案与指纹只在内存中流转。
export function useConnectFlow(session: RemoteSession) {
  const flow = ref<ConnectFlowState | null>(null);
  const busy = ref(false);

  async function attempt(hostId: string, body: HarnessRemoteConnectRequest = {}) {
    busy.value = true;
    try {
      const result = await connectHost(hostId, body);
      if (result.state === "connected") {
        session.setHostState(result.host);
        flow.value = null;
        void warnIfSelfHost(hostId);
      } else if (result.state === "hostKeyUntrusted") {
        flow.value = { kind: "trust", hostId, keyType: result.keyType, fingerprint: result.fingerprint, knownHosts: result.knownHosts };
      } else {
        const { attemptId, name, instructions, prompts } = result;
        flow.value = { kind: "prompt", hostId, attemptId, name, instructions, prompts };
      }
    } catch (error) {
      const message = errorMessage(error, "连接失败");
      flow.value = errorCode(error) === "HOST_KEY_CHANGED" ? { kind: "changed", hostId, message } : { kind: "error", hostId, message };
    } finally {
      busy.value = false;
      void session.refresh();
    }
  }

  function connect(hostId: string) {
    return attempt(hostId);
  }

  function trust(fingerprint: string) {
    if (flow.value?.kind === "trust") return attempt(flow.value.hostId, { trustFingerprint: fingerprint });
  }

  function answer(answers: string[]) {
    if (flow.value?.kind === "prompt") return attempt(flow.value.hostId, { attemptId: flow.value.attemptId, answers });
  }

  async function forgetFingerprint() {
    if (flow.value?.kind !== "changed") return;
    const { hostId } = flow.value;
    busy.value = true;
    try {
      await patchHost(hostId, { forgetFingerprint: true });
    } catch (error) {
      flow.value = { kind: "error", hostId, message: errorMessage(error, "忘记指纹失败") };
      return;
    } finally {
      busy.value = false;
    }
    await attempt(hostId);
  }

  function close() {
    flow.value = null;
  }

  return { flow, busy, connect, trust, answer, forgetFingerprint, close };
}

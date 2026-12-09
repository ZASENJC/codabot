import { computed, ref } from "vue";
import type { HarnessRemoteConnectRequest, HarnessRemotePrompt } from "@coda/contracts/harnessRemote";
import { connectHost, errorCode, errorHostId, errorMessage, patchHost } from "./remoteApi";
import type { RemoteSession } from "./remoteSession";
import { warnIfSelfHost } from "./selfHostWarning";

// `hostId` 是要确认指纹、作答或指纹已变化的主机，`goalId` 是用户要连的主机：经跳板连接时前者可能是跳板链上的某一跳。
export type ConnectFlowState =
  | { kind: "trust"; hostId: string; goalId: string; keyType: string; fingerprint: string; knownHosts: "match" | "absent" }
  | { kind: "prompt"; hostId: string; goalId: string; attemptId: string; name: string; instructions: string; prompts: HarnessRemotePrompt[] }
  | { kind: "changed"; hostId: string; goalId: string; message: string }
  | { kind: "error"; hostId: string; message: string };

// 连接流程：连接 → 指纹确认 / keyboard-interactive 作答 / 指纹变更阻断 / 错误；答案与指纹只在内存中流转。
// 经跳板连接时，跳板链上尚未确认指纹或需要交互验证的一跳由服务端逐个带出；该跳连上后自动接着连目标，不必先单独连接跳板。
export function useConnectFlow(session: RemoteSession) {
  const flow = ref<ConnectFlowState | null>(null);
  const busy = ref(false);
  // 正在确认或作答的是跳板链上的一跳时为用户要连的主机，否则为空串（对话框据此写明「途经的跳板主机」）。
  const viaGoalId = computed(() => (flow.value && "goalId" in flow.value && flow.value.goalId !== flow.value.hostId ? flow.value.goalId : ""));

  async function attempt(hostId: string, body: HarnessRemoteConnectRequest, goalId: string) {
    busy.value = true;
    let current = hostId;
    try {
      let result = await connectHost(current, body);
      while (result.state === "connected" && current !== goalId) {
        session.setHostState(result.host);
        current = goalId;
        result = await connectHost(current, {});
      }
      if (result.state === "connected") {
        session.setHostState(result.host);
        flow.value = null;
        void warnIfSelfHost(goalId);
      } else if (result.state === "hostKeyUntrusted") {
        const { hostId: target, keyType, fingerprint, knownHosts } = result;
        flow.value = { kind: "trust", hostId: target, goalId, keyType, fingerprint, knownHosts };
      } else {
        const { hostId: target, attemptId, name, instructions, prompts } = result;
        flow.value = { kind: "prompt", hostId: target, goalId, attemptId, name, instructions, prompts };
      }
    } catch (error) {
      const message = errorMessage(error, "连接失败");
      flow.value = errorCode(error) === "HOST_KEY_CHANGED"
        ? { kind: "changed", hostId: errorHostId(error) ?? current, goalId, message }
        : { kind: "error", hostId: current, message };
    } finally {
      busy.value = false;
      void session.refresh();
    }
  }

  function connect(hostId: string) {
    return attempt(hostId, {}, hostId);
  }

  function trust(fingerprint: string) {
    if (flow.value?.kind === "trust") return attempt(flow.value.hostId, { trustFingerprint: fingerprint }, flow.value.goalId);
  }

  function answer(answers: string[]) {
    if (flow.value?.kind === "prompt") return attempt(flow.value.hostId, { attemptId: flow.value.attemptId, answers }, flow.value.goalId);
  }

  // 忘记指纹已变化的那台（可能是途经的跳板）的旧指纹，再重新连接用户要连的主机，届时逐跳重新确认。
  async function forgetFingerprint() {
    if (flow.value?.kind !== "changed") return;
    const { hostId, goalId } = flow.value;
    busy.value = true;
    try {
      await patchHost(hostId, { forgetFingerprint: true });
    } catch (error) {
      flow.value = { kind: "error", hostId, message: errorMessage(error, "忘记指纹失败") };
      return;
    } finally {
      busy.value = false;
    }
    await connect(goalId);
  }

  function close() {
    flow.value = null;
  }

  return { flow, busy, viaGoalId, connect, trust, answer, forgetFingerprint, close };
}

import type { HarnessRemoteInputOrigin } from "@coda/contracts/harnessRemote";

type Encoding = "utf8" | "binary";
type Held = { origin: HarnessRemoteInputOrigin; encoding: Encoding; data: string };

export type ControlGateOptions = {
  /** 当前终端是否处于 Harness 控制（含单次借用）。 */
  isHarness(): boolean;
  /** 「收回」按钮：向后端请求收回；成功后调用方应已把返回的终端状态写回会话。 */
  reclaim(): Promise<unknown>;
  /** 把输入交给输入队列（`inputSeq` 由队列在发送时分配，保持有序）。 */
  send(origin: HarnessRemoteInputOrigin, encoding: Encoding, data: string): void;
  /** 单独成批发送一次输入并等待回执：后端仍由 Harness 控制时收回并吞掉这次输入（`reclaimed`），已是真人控制则照常写入。 */
  sendAlone(origin: HarnessRemoteInputOrigin, encoding: Encoding, data: string): Promise<{ reclaimed?: boolean } | undefined>;
  onReclaimError(message: string): void;
};

// 真人输入判定与后端一致：只有 `key`、`paste` 触发收回；鼠标上报、焦点事件直接放行。
function isHumanInput(origin: HarnessRemoteInputOrigin) {
  return origin === "key" || origin === "paste";
}

// 收回闸门（设计 §5.5）：Harness 控制期间，真人的第一次击键或粘贴单独发给后端，由后端判定——
// 仍是 Harness 控制则只用于收回、不写入远端；本地状态已滞后（后端已交还）则照常写入，任何情况都不丢键。
// 这一次在途期间继续输入的按键先缓冲，回执到达后按原顺序送入输入队列。
export function createControlGate(options: ControlGateOptions) {
  let held: Held[] = [];
  let reclaiming: Promise<void> | undefined;

  function flush() {
    const items = held;
    held = [];
    for (const item of items) options.send(item.origin, item.encoding, item.data);
  }

  function settle(promise: Promise<void>) {
    if (reclaiming === promise) reclaiming = undefined;
    flush();
  }

  // 首次真人输入：单独发送并以回执为准，不在前端自行吞键。
  function probeWith(origin: HarnessRemoteInputOrigin, encoding: Encoding, data: string) {
    const promise = options.sendAlone(origin, encoding, data)
      .then(() => undefined, () => undefined)
      .finally(() => settle(promise));
    reclaiming = promise;
  }

  async function reclaimNow(): Promise<boolean> {
    if (reclaiming) {
      await reclaiming;
      if (!options.isHarness()) return true;
    }
    let failed = false;
    const promise = options.reclaim().then(
      () => undefined,
      error => {
        failed = true;
        options.onReclaimError(error instanceof Error && error.message ? error.message : "收回控制权失败");
      },
    ).finally(() => settle(promise));
    reclaiming = promise;
    await promise;
    return !failed && !options.isHarness();
  }

  return {
    // 返回 true 表示该次输入由闸门接手（单独发送以判定收回，或缓冲待发）。
    feed(origin: HarnessRemoteInputOrigin, encoding: Encoding, data: string) {
      if (!isHumanInput(origin)) {
        options.send(origin, encoding, data);
        return false;
      }
      if (reclaiming) {
        held.push({ origin, encoding, data });
        return true;
      }
      if (options.isHarness()) {
        probeWith(origin, encoding, data);
        return true;
      }
      options.send(origin, encoding, data);
      return false;
    },
    // 「收回」按钮或上传前收回：与按键共用同一条在途收回，期间的按键照常缓冲后送达。
    reclaimNow,
    get busy() {
      return !!reclaiming;
    },
    discard() {
      held = [];
    },
  };
}

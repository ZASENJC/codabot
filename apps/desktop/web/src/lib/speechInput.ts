import { createBrowserAsr, isBrowserAsrSupported, type BrowserAsrOptions, type BrowserAsrState } from "@coda/asr";
import { isMobile } from "./platform";

// 长按语音的识别引擎（docs/mobileCodaDesign.md M-D6）：Android 走原生 SpeechRecognizer 桥
// （apps/desktop/mobile/tauriPlugin/.../mobileSpeech.kt，经 window.codaNative.speech* 调用、codaSpeech 页面事件回传），
// 自带实时音量；其他端用 @coda/asr 的浏览器原生识别。两者对外同形，调用方不分平台。
type SpeechBridge = {
  speechAvailable?: () => boolean;
  speechStart?: (lang: string) => string;
  speechStop?: () => void;
  speechCancel?: () => void;
};

type SpeechEventDetail =
  | { session: string; type: "state"; state: "starting" | "listening" | "stopping" | "idle" }
  | { session: string; type: "level"; level: number }
  | { session: string; type: "result"; text: string; finalText: string; final: boolean }
  | { session: string; type: "error"; code: string; message: string };

export type SpeechOptions = BrowserAsrOptions & { onLevel?: (level: number) => void };
export type SpeechSession = {
  readonly state: BrowserAsrState;
  /** 引擎自带实时音量时为 true，调用方不必另开麦克风取音量（Android 上另开会和识别器抢麦克风）。 */
  readonly reportsLevel: boolean;
  start(): void;
  stop(): void;
  cancel(): void;
  destroy(): void;
};

const bridge = isMobile ? (window as Window & { codaNative?: SpeechBridge }).codaNative : undefined;

export function isNativeSpeechSupported() {
  return typeof bridge?.speechStart === "function";
}

export function isSpeechSupported() {
  return isNativeSpeechSupported() || isBrowserAsrSupported();
}

export function createSpeech(options: SpeechOptions = {}): SpeechSession {
  if (!isNativeSpeechSupported()) {
    const asr = createBrowserAsr(options);
    return {
      get state() { return asr.state; },
      reportsLevel: false,
      start: () => asr.start(),
      stop: () => asr.stop(),
      cancel: () => asr.cancel(),
      destroy: () => asr.destroy(),
    };
  }
  return createNativeSpeech(options);
}

function createNativeSpeech(options: SpeechOptions): SpeechSession {
  const native = bridge!;
  let state: BrowserAsrState = "idle";
  let session: string | undefined;
  let cancelled = false;

  function setState(value: BrowserAsrState) {
    if (state === value) return;
    state = value;
    options.onStateChange?.(state);
  }

  function onEvent(event: Event) {
    const detail = (event as CustomEvent<SpeechEventDetail>).detail;
    if (!detail || detail.session !== session || state === "destroyed") return;
    switch (detail.type) {
      case "state":
        if (detail.state === "idle") {
          session = undefined;
          window.removeEventListener("codaSpeech", onEvent);
          setState("idle");
        } else if (detail.state === "listening" && state === "starting") setState("listening");
        else if (detail.state === "stopping" && state !== "idle") setState("stopping");
        break;
      case "level":
        if (!cancelled) options.onLevel?.(Math.max(0, Math.min(1, Number(detail.level) || 0)));
        break;
      case "result":
        if (!cancelled) {
          const text = String(detail.text ?? "");
          const finalText = detail.final ? text : String(detail.finalText ?? "");
          options.onResult?.({ text, finalText, interimText: text.slice(finalText.length) });
        }
        break;
      case "error":
        if (!cancelled) options.onError?.({ code: String(detail.code), message: String(detail.message) });
        break;
    }
  }

  return {
    get state() { return state; },
    reportsLevel: true,
    start() {
      if (state !== "idle") throw new DOMException("语音识别尚未结束或实例已销毁", "InvalidStateError");
      cancelled = false;
      window.addEventListener("codaSpeech", onEvent);
      setState("starting");
      try {
        session = native.speechStart!(options.lang ?? "zh-CN");
      } catch (error) {
        window.removeEventListener("codaSpeech", onEvent);
        setState("idle");
        throw error;
      }
    },
    stop() {
      if (state !== "starting" && state !== "listening") return;
      native.speechStop?.();
      setState("stopping");
    },
    cancel() {
      if (state === "idle" || state === "destroyed" || cancelled) return;
      cancelled = true;
      native.speechCancel?.();
      setState("stopping");
    },
    destroy() {
      if (state === "destroyed") return;
      const active = state !== "idle";
      window.removeEventListener("codaSpeech", onEvent);
      state = "destroyed";
      if (active) native.speechCancel?.();
      session = undefined;
      options.onStateChange?.(state);
    },
  };
}

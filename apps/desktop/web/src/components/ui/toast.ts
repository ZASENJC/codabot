import { createApp, reactive } from "vue";
import toastView from "./toastView.vue";

export type ToastType = "success" | "warning" | "info" | "error";

export type ToastPauseSource = "hover" | "focus";

export type ToastOptions = {
  message: string;
  type?: ToastType;
  duration?: number;
  showClose?: boolean;
};

export type ToastHandle = {
  close: () => void;
};

export type ToastItem = {
  id: number;
  message: string;
  type: ToastType;
  duration: number;
  showClose: boolean;
};

type TimerState = {
  timer?: ReturnType<typeof setTimeout>;
  remaining: number;
  startedAt: number;
  hovered: boolean;
  focused: boolean;
};

type ToastFunction = ((options: string | ToastOptions) => ToastHandle) & {
  success: (options: string | ToastOptions) => ToastHandle;
  error: (options: string | ToastOptions) => ToastHandle;
  warning: (options: string | ToastOptions) => ToastHandle;
  info: (options: string | ToastOptions) => ToastHandle;
};

const defaultDuration = 3000;
const items = reactive<ToastItem[]>([]);
const timers = new Map<number, TimerState>();
const errorListeners = new Set<(message: string) => void>();

let nextId = 1;
let mounted = false;

function clearTimer(id: number) {
  const state = timers.get(id);
  if (state?.timer !== undefined) {
    clearTimeout(state.timer);
    state.timer = undefined;
  }
}

function closeToast(id: number) {
  clearTimer(id);
  timers.delete(id);
  const index = items.findIndex(item => item.id === id);
  if (index !== -1) items.splice(index, 1);
}

function scheduleClose(id: number, delay: number) {
  clearTimer(id);
  if (delay <= 0) return;
  const existing = timers.get(id);
  const state: TimerState = existing ?? {
    remaining: delay,
    startedAt: Date.now(),
    hovered: false,
    focused: false,
  };
  state.remaining = delay;
  state.startedAt = Date.now();
  state.timer = setTimeout(() => closeToast(id), delay);
  timers.set(id, state);
}

function pauseToast(id: number, source: ToastPauseSource) {
  const state = timers.get(id);
  if (!state) return;
  if (source === "hover") state.hovered = true;
  else state.focused = true;
  if (state.timer === undefined) return;
  clearTimeout(state.timer);
  state.timer = undefined;
  state.remaining = Math.max(0, state.remaining - (Date.now() - state.startedAt));
}

function resumeToast(id: number, source: ToastPauseSource) {
  const state = timers.get(id);
  if (!state) return;
  if (source === "hover") state.hovered = false;
  else state.focused = false;
  if (state.hovered || state.focused || state.timer !== undefined) return;
  if (state.remaining <= 0) {
    closeToast(id);
    return;
  }
  scheduleClose(id, state.remaining);
}

function ensureMounted() {
  if (mounted || typeof document === "undefined") return;
  mounted = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  createApp(toastView, {
    items,
    onClose: closeToast,
    onPause: pauseToast,
    onResume: resumeToast,
  }).mount(host);
}

function normalizeOptions(options: string | ToastOptions, forcedType?: ToastType): Required<ToastOptions> {
  const base = typeof options === "string" ? { message: options } : options;
  return {
    message: base.message,
    type: forcedType ?? base.type ?? "info",
    duration: base.duration ?? defaultDuration,
    showClose: base.showClose ?? false,
  };
}

function showToast(options: string | ToastOptions, forcedType?: ToastType): ToastHandle {
  const normalized = normalizeOptions(options, forcedType);
  if (normalized.type === "error") {
    for (const listener of [...errorListeners]) {
      try {
        listener(normalized.message);
      } catch {
        // 订阅方异常不影响提示展示
      }
    }
  }
  ensureMounted();
  const id = nextId++;
  items.push({
    id,
    message: normalized.message,
    type: normalized.type,
    duration: normalized.duration,
    showClose: normalized.showClose,
  });
  if (normalized.duration > 0) {
    scheduleClose(id, normalized.duration);
  }
  return {
    close: () => closeToast(id),
  };
}

export function onToastError(listener: (message: string) => void): () => void {
  errorListeners.add(listener);
  return () => {
    errorListeners.delete(listener);
  };
}

export const toast: ToastFunction = Object.assign(
  (options: string | ToastOptions) => showToast(options),
  {
    success: (options: string | ToastOptions) => showToast(options, "success"),
    error: (options: string | ToastOptions) => showToast(options, "error"),
    warning: (options: string | ToastOptions) => showToast(options, "warning"),
    info: (options: string | ToastOptions) => showToast(options, "info"),
  },
);

export default toast;

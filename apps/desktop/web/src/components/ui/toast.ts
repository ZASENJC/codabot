import { createApp, reactive } from "vue";
import toastView from "./toastView.vue";

export type ToastType = "success" | "warning" | "info" | "error";

export type ToastPauseSource = "hover" | "focus";

export type ToastOptions = {
  title?: string;
  message: string;
  type?: ToastType;
  duration?: number;
  showClose?: boolean;
  customClass?: string;
  polite?: boolean;
  reportError?: boolean;
  onClick?: () => void;
};

export type ToastHandle = {
  close: () => void;
};

export type ArchiveToastOptions = {
  archivingLabel?: string;
  archivedLabel?: string;
  undoLabel?: string;
  undoneLabel?: string;
  countdownMs?: number;
  onUndo: () => void | Promise<void>;
  onComplete?: () => void;
};

export type ArchiveToastConfig = ArchiveToastOptions;

export type ToastItem = {
  id: number;
  kind?: "default" | "archive";
  title?: string;
  message: string;
  type: ToastType;
  duration: number;
  showClose: boolean;
  customClass?: string;
  polite: boolean;
  onClick?: () => void;
  archive?: ArchiveToastConfig;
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
  archive: (options: ArchiveToastOptions) => ToastHandle;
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

type NormalizedToastOptions = {
  title?: string;
  message: string;
  type: ToastType;
  duration: number;
  showClose: boolean;
  customClass?: string;
  polite: boolean;
  reportError: boolean;
  onClick?: () => void;
};

function normalizeOptions(options: string | ToastOptions, forcedType?: ToastType): NormalizedToastOptions {
  const base = typeof options === "string" ? { message: options } : options;
  return {
    title: base.title,
    message: base.message,
    type: forcedType ?? base.type ?? "info",
    duration: base.duration ?? defaultDuration,
    showClose: base.showClose ?? false,
    customClass: base.customClass,
    polite: base.polite ?? false,
    reportError: base.reportError ?? true,
    onClick: base.onClick,
  };
}

function showToast(options: string | ToastOptions, forcedType?: ToastType): ToastHandle {
  const normalized = normalizeOptions(options, forcedType);
  if (normalized.type === "error" && normalized.reportError) {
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
    title: normalized.title,
    message: normalized.message,
    type: normalized.type,
    duration: normalized.duration,
    showClose: normalized.showClose,
    customClass: normalized.customClass,
    polite: normalized.polite,
    onClick: normalized.onClick,
  });
  if (normalized.duration > 0) {
    scheduleClose(id, normalized.duration);
  }
  return {
    close: () => closeToast(id),
  };
}

function showArchiveToast(options: ArchiveToastOptions): ToastHandle {
  ensureMounted();
  const id = nextId++;
  items.push({
    id,
    kind: "archive",
    message: options.archivedLabel || "已归档",
    type: "warning",
    duration: 0,
    showClose: false,
    polite: true,
    archive: options,
  });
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
    archive: (options: ArchiveToastOptions) => showArchiveToast(options),
  },
);

export default toast;

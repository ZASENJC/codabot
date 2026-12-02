import { createApp, isVNode, markRaw, reactive, type VNode } from "vue";
import confirmDialogView from "./confirmDialogView.vue";

export type ConfirmDialogType = "warning" | "info" | "success" | "error";

export type ConfirmDialogTone = "danger" | "warning" | "success" | "info" | "brand";

export type ConfirmDialogVariant = "ink" | "brand" | "danger";

export type ConfirmDialogOptions = {
  confirmButtonText?: string;
  cancelButtonText?: string;
  type?: ConfirmDialogType;
  tone?: ConfirmDialogTone;
  confirmVariant?: ConfirmDialogVariant;
  inputValue?: string;
  inputPlaceholder?: string;
  inputPattern?: RegExp;
  inputErrorMessage?: string;
  inputValidator?: (value: string) => boolean | string;
  closeOnClickModal?: boolean;
  closeOnPressEscape?: boolean;
  showClose?: boolean;
};

export type ConfirmDialogMode = "confirm" | "alert" | "prompt";

export type ConfirmDialogEntry = {
  id: number;
  mode: ConfirmDialogMode;
  visible: boolean;
  title: string;
  message: string | VNode;
  options: ConfirmDialogOptions;
  inputValue: string;
  errorMessage: string;
  settled: boolean;
  resolve: (result: unknown) => void;
  reject: (reason: "cancel") => void;
};

const entries = reactive<ConfirmDialogEntry[]>([]);

let nextId = 1;
let mounted = false;

function findEntry(id: number): ConfirmDialogEntry | undefined {
  return entries.find(entry => entry.id === id);
}

function handleResolve(id: number, value?: string) {
  const entry = findEntry(id);
  if (!entry || entry.settled) return;
  entry.settled = true;
  entry.visible = false;
  if (entry.mode === "prompt") {
    entry.resolve({ value: value ?? "", action: "confirm" });
  } else {
    entry.resolve("confirm");
  }
}

function handleCancel(id: number) {
  const entry = findEntry(id);
  if (!entry || entry.settled) return;
  entry.settled = true;
  entry.visible = false;
  entry.reject("cancel");
}

function handleRemove(id: number) {
  const index = entries.findIndex(entry => entry.id === id);
  if (index === -1) return;
  const entry = entries[index]!;
  if (!entry.settled) {
    entry.settled = true;
    entry.reject("cancel");
  }
  entries.splice(index, 1);
}

function ensureMounted() {
  if (mounted || typeof document === "undefined") return;
  mounted = true;
  const host = document.createElement("div");
  document.body.appendChild(host);
  createApp(confirmDialogView, {
    entries,
    onResolve: handleResolve,
    onCancel: handleCancel,
    onRemove: handleRemove,
  }).mount(host);
}

function openDialog<T>(
  mode: ConfirmDialogMode,
  message: string | VNode,
  title = "",
  options: ConfirmDialogOptions = {},
): Promise<T> {
  ensureMounted();
  return new Promise<T>((resolve, reject) => {
    const id = nextId++;
    entries.push({
      id,
      mode,
      visible: true,
      title,
      message: isVNode(message) ? markRaw(message) : message,
      options: { ...options },
      inputValue: options.inputValue ?? "",
      errorMessage: "",
      settled: false,
      resolve: result => resolve(result as T),
      reject,
    });
  });
}

export const confirmDialog = {
  confirm(message: string | VNode, title?: string, options?: ConfirmDialogOptions): Promise<"confirm"> {
    return openDialog<"confirm">("confirm", message, title, options);
  },
  alert(message: string | VNode, title?: string, options?: ConfirmDialogOptions): Promise<"confirm"> {
    return openDialog<"confirm">("alert", message, title, options);
  },
  prompt(message: string | VNode, title?: string, options?: ConfirmDialogOptions): Promise<{ value: string; action: "confirm" }> {
    return openDialog<{ value: string; action: "confirm" }>("prompt", message, title, options);
  },
};

export default confirmDialog;

import { ref } from "vue";

// 「在远端文件中显示」：远程终端里点开的目录、文件查看框的同名按钮经这里请求，
// 侧栏容器据此切到「远端文件」标签，文件栏挂载或已挂载时取走请求，进入目录并选中文件。
export type FileRevealRequest = {
  hostId: string;
  /** 远端绝对路径。 */
  path: string;
  kind: "file" | "dir";
  /** 递增序号：同一路径再次请求也能触发，文件栏据此只处理一次。 */
  seq: number;
  /** Unix 毫秒。 */
  at: number;
};

// 文件栏晚于请求挂载时（首次切到该标签）只接这么久以内的请求，避免很久以前的请求在之后打开标签时突然生效。
const pendingMs = 5000;

let seq = 0;
let handled = 0;
export const fileRevealRequest = ref<FileRevealRequest | null>(null);

export function requestFileReveal(request: Omit<FileRevealRequest, "seq" | "at">) {
  seq += 1;
  fileRevealRequest.value = { ...request, seq, at: Date.now() };
}

/** 文件栏取走尚未处理的请求（每个请求只取一次）。 */
export function takeFileReveal() {
  const request = fileRevealRequest.value;
  if (!request || request.seq <= handled) return null;
  handled = request.seq;
  return Date.now() - request.at <= pendingMs ? request : null;
}

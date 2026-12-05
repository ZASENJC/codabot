// 「开启同步到本地」的统一入口：远端文件栏右键与终端状态条都经这里请求打开同步对话框，由同步界面注册处理函数。
export type SyncDialogRequest = { hostId: string; remotePath: string };

type Handler = (request: SyncDialogRequest) => void;

let handler: Handler | null = null;

/** 同步界面挂载时注册；返回注销函数。 */
export function onSyncDialogRequest(next: Handler): () => void {
  handler = next;
  return () => {
    if (handler === next) handler = null;
  };
}

/** 请求打开同步对话框；同步界面尚未挂载时返回 `false`。 */
export function requestSyncDialog(request: SyncDialogRequest): boolean {
  if (!handler) return false;
  handler(request);
  return true;
}

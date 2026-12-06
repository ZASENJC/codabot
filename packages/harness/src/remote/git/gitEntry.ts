// 「审阅 Git 改动」的统一入口：远端文件栏右键与同步状态条都经这里请求打开审阅窗口，由审阅界面注册处理函数。
export type GitReviewRequest = { hostId: string; path: string };

type Handler = (request: GitReviewRequest) => void;

let handler: Handler | null = null;

/** 审阅界面挂载时注册；返回注销函数。 */
export function onGitReviewRequest(next: Handler): () => void {
  handler = next;
  return () => {
    if (handler === next) handler = null;
  };
}

/** 请求打开审阅窗口；审阅界面尚未挂载时返回 `false`。 */
export function requestGitReview(request: GitReviewRequest): boolean {
  if (!handler) return false;
  handler(request);
  return true;
}

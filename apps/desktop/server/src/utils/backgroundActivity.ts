import type { Request, RequestHandler, Response } from "express";
import { countRunningAgentSessions } from "@/agent/runtime/sessions";
import { countActiveMediaTasks } from "@/utils/desktop/media";

let host: { acquire(): Promise<void>; changed(): void } | undefined;
let pendingRequests = 0;

// 仅手机宿主安装保活握手；桌面与其他宿主保持原调用路径。
export function setBackgroundActivityHost(value: NonNullable<typeof host>): void {
  host = value;
}

export function withBackgroundActivity(handler: (request: Request, response: Response) => Promise<void>): RequestHandler {
  return async (request, response) => {
    const currentHost = host;
    if (!currentHost) return handler(request, response);
    // 从第一个 await 前持有至 handler 真正结束；HTTP close 不代表准备、生成或落盘已结束。
    pendingRequests++;
    try {
      currentHost.changed();
      await currentHost.acquire();
      await handler(request, response);
    } finally {
      pendingRequests--;
      currentHost.changed();
    }
  };
}

// 须在 createApp() 设置数据目录后再加载。请求租约覆盖准备期与断流后的收尾；异步媒体任务由原任务表接棒。
export function countBackgroundActivity(): number {
  return pendingRequests + countRunningAgentSessions() + countActiveMediaTasks();
}

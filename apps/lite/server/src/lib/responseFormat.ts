import { errorFromCause as toResponse } from "@coda/server-kit/response";

export { success, error, formatSafeErrorSummary, type ApiResponse } from "@coda/server-kit/response";

// 与桌面后端一致：素材迁移等文件操作的常见错误码转为面向用户的提示。
export const errorFromCause = (cause: unknown) => toResponse(cause, { fileErrors: true });

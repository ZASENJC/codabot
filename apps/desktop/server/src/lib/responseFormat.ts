import { errorFromCause as toResponse } from "@coda/server-kit/response";

export { success, error, formatSafeErrorSummary, type ApiResponse } from "@coda/server-kit/response";

// 本机后端直接操作工作区文件，常见文件系统错误码需转为面向用户的提示。
export const errorFromCause = (cause: unknown) => toResponse(cause, { fileErrors: true });

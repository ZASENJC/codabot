// Coda for Work 协作空间自建 Cloudflare Worker 唯一入口。
// 路由分区：
//   - GET /api/health
//   - POST /api/bootstrap
//   - /api/v1/*（成员鉴权业务接口）
//   - /p/:slug（公开只读文档）
//   - /f/:slug、/f/:slug/submit（公开匿名调研表）、GET /f/:slug/cover（调研头图）
//   - GET /brand/codaMark.svg（公开页左上角的 Coda 品牌标记）
//   - POST /mcp（远端受限 MCP Streamable HTTP）

import { handleApiV1 } from "./apiRoutes";
import { handleBootstrap, handleHealth } from "./bootstrap";
import { codaMarkSvg } from "./brandMark";
import { ApiError, htmlResponse, jsonError, svgResponse } from "./http";
import { handleMcpRequest } from "./mcp";
import { handlePublicDocPage, handlePublicSurveyCover, handlePublicSurveyPage, handlePublicSurveySubmit } from "./publicPages";
import type { Env, ExecutionContext } from "./workerTypes";

function matchSlug(pathname: string, prefix: string, suffix = ""): string | null {
  if (!pathname.startsWith(prefix)) return null;
  if (suffix && !pathname.endsWith(suffix)) return null;
  const inner = pathname.slice(prefix.length, suffix ? pathname.length - suffix.length : pathname.length);
  if (!inner || inner.includes("/")) return null;
  try {
    return decodeURIComponent(inner);
  } catch {
    return null;
  }
}

export default {
  async fetch(request: Request, env: Env, _ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname;

    try {
      if (path === "/api/health" && request.method === "GET") {
        return await handleHealth(env);
      }
      if (path === "/api/bootstrap" && request.method === "POST") {
        return await handleBootstrap(request, env);
      }
      if (path.startsWith("/api/v1/")) {
        return await handleApiV1(request, env, url);
      }
      if (path === "/mcp") {
        return await handleMcpRequest(request, env);
      }

      const docSlug = matchSlug(path, "/p/");
      if (docSlug) {
        return await handlePublicDocPage(request, env, docSlug);
      }

      const surveySubmitSlug = matchSlug(path, "/f/", "/submit");
      if (surveySubmitSlug && request.method === "POST") {
        return await handlePublicSurveySubmit(request, env, surveySubmitSlug);
      }

      const surveyCoverSlug = matchSlug(path, "/f/", "/cover");
      if (surveyCoverSlug && request.method === "GET") {
        return await handlePublicSurveyCover(env, surveyCoverSlug);
      }

      const surveySlug = matchSlug(path, "/f/");
      if (surveySlug && request.method === "GET") {
        return await handlePublicSurveyPage(env, surveySlug);
      }

      if (path === "/brand/codaMark.svg" && request.method === "GET") {
        return svgResponse(codaMarkSvg);
      }

      if (path.startsWith("/api/")) {
        return jsonError(404, `未知 API 路由: ${request.method} ${path}`);
      }

      return htmlResponse(
        `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8" /><title>Coda Workspace</title></head><body style="font-family:sans-serif;background:#f4f6f8;color:#14171d;padding:48px 20px;max-width:680px;margin:0 auto;"><h1>Coda Workspace</h1><p>页面不存在，请检查访问地址。</p></body></html>`,
        404,
        { noindex: true },
      );
    } catch (err) {
      if (err instanceof ApiError) {
        return jsonError(err.status, err.message, err.data, err.code);
      }
      const message = err instanceof Error ? err.message : String(err);
      console.error(
        JSON.stringify({
          event: "unhandledWorkerError",
          method: request.method,
          path,
          message,
        }),
      );
      return jsonError(500, "服务端内部错误");
    }
  },
};

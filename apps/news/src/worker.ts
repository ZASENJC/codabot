import { amFreezeCron, pmFreezeCron } from "./edition";
import { handleAdmin } from "./admin";
import { handlePublicApi } from "./api";
import type { Env, ExecutionContext, ScheduledController } from "./bindings";
import { NewsIngestWorkflow, runIngestDirect } from "./ingestWorkflow";

export { NewsIngestWorkflow };

function workflowInstanceId(cron: string, now: number): string {
  const kind = cron === amFreezeCron ? "am" : cron === pmFreezeCron ? "pm" : "crawl";
  return `news-${kind}-${Math.floor(now / 60_000)}`;
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);
    try {
      if (url.pathname.startsWith("/admin/")) {
        return await handleAdmin(request, url, env);
      }
      if (url.pathname.startsWith("/v1/")) {
        return await handlePublicApi(request, url, env, ctx);
      }
      return new Response(
        JSON.stringify({ error: { code: "NOT_FOUND", message: "Route not found" } }),
        {
          status: 404,
          headers: {
            "Content-Type": "application/json; charset=utf-8",
            "Cache-Control": "no-store",
            "X-Content-Type-Options": "nosniff",
          },
        },
      );
    } catch (error) {
      console.error(JSON.stringify({ message: "news worker request failed", path: url.pathname, error: error instanceof Error ? error.message : String(error) }));
      return new Response(
        JSON.stringify({ error: { code: "SERVICE_UNAVAILABLE", message: "Internal service error" } }),
        {
          status: 503,
          headers: {
            "Content-Type": "application/json; charset=utf-8",
            "Cache-Control": "no-store",
            "X-Content-Type-Options": "nosniff",
          },
        },
      );
    }
  },

  async scheduled(controller: ScheduledController, env: Env, _ctx: ExecutionContext): Promise<void> {
    const now = Date.now();
    if (env.NEWS_WORKFLOW) {
      try {
        const instance = await env.NEWS_WORKFLOW.create({
          id: workflowInstanceId(controller.cron, now),
          params: { cron: controller.cron, now },
        });
        console.log(JSON.stringify({ message: "news workflow triggered", cron: controller.cron, instanceId: instance.id }));
        return;
      } catch (error) {
        console.error(JSON.stringify({ message: "news workflow trigger failed, falling back to direct run", cron: controller.cron, error: error instanceof Error ? error.message : String(error) }));
      }
    }
    await runIngestDirect(env, controller.cron, now);
  },
};

import { handleAdmin } from "./admin";
import { handlePublicApi } from "./api";
import type { Env, ExecutionContext, ScheduledController } from "./bindings";
import { clusterAndScoreItems } from "./cluster";
import { amFreezeCron, maybeFreezeDueEditions, pmFreezeCron } from "./edition";
import { runCrawlCycle } from "./fetcher";
import { preprocessPendingItems } from "./preprocess";
import { ensureSeeded } from "./seed";
import { beijingDay, bumpCacheVersion, getMeta, setMeta } from "./sources";

const dayMs = 86_400_000;

async function runRetentionCleanup(env: Env, now: number): Promise<void> {
  const day = beijingDay(now);
  const cleanupKey = `cleanup:${day}`;
  if (await getMeta(env.DB, cleanupKey)) return;

  await env.DB.batch([
    env.DB.prepare("DELETE FROM items WHERE publishedAt < ?1 AND origin != 'curatedX'").bind(now - 14 * dayMs),
    env.DB.prepare("DELETE FROM curated_x_items WHERE publishedAt < ?1").bind(now - 30 * dayMs),
    env.DB.prepare("DELETE FROM clusters WHERE updatedAt < ?1").bind(now - 14 * dayMs),
    env.DB.prepare("DELETE FROM editions WHERE publishedAt < ?1").bind(now - 60 * dayMs),
    env.DB.prepare("DELETE FROM daily_llm_usage WHERE updatedAt < ?1").bind(now - 60 * dayMs),
  ]);
  await setMeta(env.DB, cleanupKey, String(now), now);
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
      console.error("news worker request failed", error);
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
    await ensureSeeded(env);

    let degraded = !env.LLM_API_KEY?.trim() || !env.LLM_BASE_URL?.trim();
    if (controller.cron === amFreezeCron || controller.cron === pmFreezeCron) {
      await maybeFreezeDueEditions(env.DB, controller.cron, now, degraded);
      await bumpCacheVersion(env.DB, now);
      return;
    }

    await runCrawlCycle(env.DB, env, now);
    await clusterAndScoreItems(env.DB, now);
    const prep = await preprocessPendingItems(env.DB, env, now);
    degraded = degraded || prep.degraded;
    await maybeFreezeDueEditions(env.DB, controller.cron, now, degraded);
    await runRetentionCleanup(env, now);
    await setMeta(env.DB, "lastCrawlAt", String(now), now);
    await bumpCacheVersion(env.DB, now);
  },
};

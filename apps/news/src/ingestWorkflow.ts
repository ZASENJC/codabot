// Coda News 持久化抓取与预加工工作流（Cloudflare Workflows）：
// 把定时抓取、去重聚类、快模型预加工与早晚报冻结拆分为可独立重试的持久化步骤，避免上游波动导致整轮 Cron 失败。

import { WorkflowEntrypoint, type WorkflowEvent, type WorkflowStep, type WorkflowStepConfig } from "cloudflare:workers";
import type { Env, NewsIngestParams } from "./bindings";
import { clusterAndScoreItems } from "./cluster";
import { amFreezeCron, dailyBriefingSourceIds, maybeFreezeDueEditions, pmFreezeCron } from "./edition";
import { runCrawlCycle } from "./fetcher";
import { preprocessPendingItems } from "./preprocess";
import { ensureSeeded } from "./seed";
import { beijingDay, bumpCacheVersion, getMeta, setMeta } from "./sources";

const dayMs = 86_400_000;

const stepRetry: WorkflowStepConfig = {
  retries: {
    limit: 3,
    delay: "10 seconds",
    backoff: "exponential",
  },
  timeout: "5 minutes",
};

export async function runRetentionCleanup(env: Env, now: number): Promise<void> {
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

export async function runIngestDirect(env: Env, cron: string, now: number): Promise<void> {
  await ensureSeeded(env);

  let degraded = !env.LLM_API_KEY?.trim() || !env.LLM_BASE_URL?.trim();
  if (cron === amFreezeCron || cron === pmFreezeCron) {
    await runCrawlCycle(env.DB, env, now, dailyBriefingSourceIds.length, dailyBriefingSourceIds);
    await clusterAndScoreItems(env.DB, now);
    const prep = await preprocessPendingItems(env.DB, env, now);
    await maybeFreezeDueEditions(env.DB, cron, now, degraded || prep.degraded);
    await bumpCacheVersion(env.DB, now);
    return;
  }

  const crawl = await runCrawlCycle(env.DB, env, now, 24);
  const clusters = await clusterAndScoreItems(env.DB, now);
  const prep = await preprocessPendingItems(env.DB, env, now);
  degraded = degraded || prep.degraded;
  await maybeFreezeDueEditions(env.DB, cron, now, degraded);
  await runRetentionCleanup(env, now);
  await setMeta(env.DB, "lastCrawlAt", String(now), now);
  await bumpCacheVersion(env.DB, now);
  console.log(JSON.stringify({ message: "news ingest direct completed", cron, crawl, clusters, prep }));
}

export class NewsIngestWorkflow extends WorkflowEntrypoint<Env, NewsIngestParams> {
  override async run(event: Readonly<WorkflowEvent<NewsIngestParams>>, step: WorkflowStep): Promise<Record<string, unknown>> {
    const cron = event.payload.cron || "*/30 * * * *";
    const now = typeof event.payload.now === "number" && Number.isFinite(event.payload.now) ? event.payload.now : Date.now();

    await step.do("ensure-seeded", stepRetry, () => ensureSeeded(this.env));

    const llmMissing = !this.env.LLM_API_KEY?.trim() || !this.env.LLM_BASE_URL?.trim();
    if (cron === amFreezeCron || cron === pmFreezeCron) {
      await step.do("crawl-briefings", stepRetry, () =>
        runCrawlCycle(this.env.DB, this.env, now, dailyBriefingSourceIds.length, dailyBriefingSourceIds));
      await step.do("cluster-briefings", stepRetry, () => clusterAndScoreItems(this.env.DB, now));
      const prep = await step.do("preprocess-briefings", stepRetry, () => preprocessPendingItems(this.env.DB, this.env, now));
      await step.do("freeze-edition", stepRetry, async () => {
        await maybeFreezeDueEditions(this.env.DB, cron, now, llmMissing || prep.degraded);
        await bumpCacheVersion(this.env.DB, now);
        return { frozen: true };
      });
      console.log(JSON.stringify({ message: "news workflow edition freeze completed", instanceId: event.instanceId, cron }));
      return { mode: "freeze", cron };
    }

    const crawl = await step.do("crawl-sources", stepRetry, () => runCrawlCycle(this.env.DB, this.env, now, 24));
    const clusters = await step.do("cluster-and-score", stepRetry, () => clusterAndScoreItems(this.env.DB, now));
    const prep = await step.do("preprocess-items", stepRetry, () => preprocessPendingItems(this.env.DB, this.env, now));
    const degraded = llmMissing || prep.degraded;

    await step.do("finalize-and-cleanup", stepRetry, async () => {
      await maybeFreezeDueEditions(this.env.DB, cron, now, degraded);
      await runRetentionCleanup(this.env, now);
      await setMeta(this.env.DB, "lastCrawlAt", String(now), now);
      await bumpCacheVersion(this.env.DB, now);
      return { finalized: true };
    });

    console.log(JSON.stringify({ message: "news workflow ingest completed", instanceId: event.instanceId, cron, crawl, clusters, prep }));
    return { mode: "ingest", cron, crawl, clusters, prep };
  }
}

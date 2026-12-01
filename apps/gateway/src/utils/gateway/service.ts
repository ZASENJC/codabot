import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import type { GatewayHost } from "./host";
import type { GatewayContext } from "./context";
import { createAuth } from "./auth";
import { createUpstream } from "./upstream";
import { createTaskQuery } from "./taskQuery";
import { createText } from "./text";
import { createEmbeddings } from "./embeddings";
import { createImage } from "./image";
import { createAsyncMedia } from "./asyncMedia";
import { createAudio } from "./audio";
import { createMusic } from "./music";
import { createMusicSources } from "./musicSources";
import { createMusicSourceStorage } from "./musicSourceStorage";
import { createRequests } from "./requests";
import { createReconcile } from "./reconcile";
import { createRelay } from "./protocols/relay";
import { createAnthropic } from "./protocols/anthropic";
import { createGemini } from "./protocols/gemini";
import { createOpenAiExtra } from "./protocols/openaiExtra";

export type { ChannelRecord } from "./schemas";

// 按依赖顺序组装各功能模块，对外返回的方法与拆分前一致。
export function createGateway({ env = process.env, musicSourceStorage: providedStorage, ...host }: GatewayHost) {
  const globalDownloadOrigins = (env.CODA_CLOUD_DOWNLOAD_ORIGINS ?? "")
    .split(",")
    .map(item => item.trim())
    .filter(Boolean)
    .map(item => assertHttpsOrLoopbackOrigin(item, "CODA_CLOUD_DOWNLOAD_ORIGINS").origin);
  const musicSourceStorage = providedStorage !== undefined ? providedStorage : createMusicSourceStorage(env);
  const forbiddenDownloadOrigins = new Set(musicSourceStorage?.storageOrigins ?? []);
  for (const origin of globalDownloadOrigins) {
    if (forbiddenDownloadOrigins.has(origin)) {
      throw new Error("CODA_CLOUD_DOWNLOAD_ORIGINS 不能包含音乐直连来源的私有对象存储 Origin");
    }
  }
  const ctx: GatewayContext = { ...host, globalDownloadOrigins, forbiddenDownloadOrigins };

  const auth = createAuth(ctx);
  const upstream = createUpstream(ctx, auth);
  const taskQuery = createTaskQuery(ctx, upstream);
  const asyncMedia = createAsyncMedia(ctx, { ...auth, ...upstream, ...taskQuery });
  const { handleChatCompletions, handleResponses } = createText(ctx, { ...auth, ...upstream });
  const { handleEmbeddings } = createEmbeddings(ctx, { ...auth, ...upstream });
  const { handleImageGenerations, handleImageEdits } = createImage(ctx, { ...auth, ...upstream });
  const { handleAudioSpeech, handleSeedAudioCreate, handleSeedAudioStatus } = createAudio(ctx, { ...auth, ...upstream, ...asyncMedia });
  const musicSources = createMusicSources(ctx, auth, musicSourceStorage);
  const { submitMusicTask, getMusicRequestStatus } = createMusic(ctx, { ...auth, ...upstream, ...taskQuery, musicSources });
  const { getRequest, getDownloadPolicy } = createRequests(ctx, auth);
  // 设计文档 §7.2 新增协议入口：共用同一套预扣、派发与结算（protocols/relay）。
  const relay = createRelay(ctx, { ...auth, ...upstream });
  const anthropic = createAnthropic({ ...auth, ...upstream }, relay);
  const gemini = createGemini({ ...auth, ...upstream }, relay);
  const openAiExtra = createOpenAiExtra(ctx, auth, relay);
  const { reconcile, stop } = createReconcile(ctx, taskQuery, musicSources);

  return {
    authenticateRequest: auth.authenticateRequest,
    listModels: auth.listModels,
    handleChatCompletions,
    handleResponses,
    handleMessages: anthropic.handleMessages,
    handleCountTokens: anthropic.handleCountTokens,
    handleGeminiModelAction: gemini.handleModelAction,
    ...openAiExtra,
    handleEmbeddings,
    handleImageGenerations,
    handleImageEdits,
    handleAudioSpeech,
    handleSeedAudioCreate,
    handleSeedAudioStatus,
    uploadMusicSource: musicSources.uploadMusicSource,
    getMusicSource: musicSources.getMusicSource,
    getMusicSourceByRequest: musicSources.getMusicSourceByRequest,
    deleteMusicSource: musicSources.deleteMusicSource,
    submitMusicTask,
    getMusicRequestStatus,
    submitAsyncMediaTask: asyncMedia.submitAsyncMediaTask,
    queryAsyncMediaTask: asyncMedia.queryAsyncMediaTask,
    getRequest,
    getDownloadPolicy,
    reconcile,
    stop,
  };
}

export type Gateway = ReturnType<typeof createGateway>;

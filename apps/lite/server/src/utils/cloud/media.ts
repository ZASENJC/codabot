import { createMediaGenerator } from "@coda/media/generation";
import type { MediaGenerationRequest, MediaModel, MediaType, MusicGenerationRequest } from "@coda/media/types";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { resolveModelVendor, type MediaVendorFamily } from "@coda/providers/compat";
import { createNewApiMediaProvider, validateNewApiMediaRequest } from "@coda/providers/media/newApi";
import type { NewApiMediaAuthorization, NewApiMediaModel } from "@coda/providers/media/newApi";
import type { AudioRequest, ImageRequest, VideoRequest } from "@coda/providers";
import { translateMessage } from "@/lib/i18n";
import type { createCloudAssets } from "@/utils/cloud/assets";
import { cloudAssetLimits } from "@/utils/cloud/limits";
import { assertNoLegacyRelay, type CloudTask, type CloudTaskData } from "@/utils/cloud/types";
import type { CloudIdentity } from "@/utils/cloud/identity";
import type { createMusicPartner } from "@coda/music-server/partner";

type Authorize = (queryOnly: boolean) => Promise<NewApiMediaAuthorization>;
type ReportTask = (id: string) => Promise<void>;

function catalogModel(model: MediaModel): NewApiMediaModel {
  if (!model.protocol) throw Object.assign(new Error("所选媒体模型缺少站点协议声明"), { status: 400 });
  return { ...model, protocol: model.protocol } as NewApiMediaModel;
}

function providerRequest(mediaType: MediaType, request: MediaGenerationRequest) {
  return { ...request, model: request.modelId, ...(mediaType === "audio" ? { text: request.prompt } : {}) } as ImageRequest | VideoRequest | AudioRequest;
}

export function createCloudMedia({ downloadOrigins, assets, musicPartner, identity }: {
  downloadOrigins: readonly string[];
  assets: Awaited<ReturnType<typeof createCloudAssets>>;
  musicPartner: ReturnType<typeof createMusicPartner>;
  identity: CloudIdentity;
}) {
  const origins = new Set(downloadOrigins.map(value => {
    const url = new URL(value);
    if (url.protocol !== "https:" || url.origin !== value || url.username || url.password || url.search || url.hash || url.pathname !== "/") {
      throw new Error("素材下载白名单必须使用 HTTPS 来源根地址");
    }
    return url.origin;
  }));
  const fetchAsset = createSafeOutboundFetch([...origins], 200 * 1024 * 1024, {
    forbiddenStatus: 403,
    forbiddenMessage: "生成素材下载来源未获允许，请联系管理员",
    timeoutMs: 120000,
  });

  function validate(model: MediaModel, mediaType: MediaType, request: MediaGenerationRequest | MusicGenerationRequest) {
    validateNewApiMediaRequest(catalogModel(model), mediaType, "kind" in request ? request : providerRequest(mediaType, request));
  }

  function generator(task: CloudTask, data: CloudTaskData, model: MediaModel, signal: AbortSignal, authorize: Authorize, reportTask?: ReportTask, recovery = false) {
    assertNoLegacyRelay(data);
    const provider = createNewApiMediaProvider({
      origin: identity.gatewayOrigin,
      model: { ...catalogModel(model), endpointStyle: "unified" },
      gateway: true,
      requestId: task.requestId,
      signal,
      authorize,
      reportTask,
      ...("kind" in data.request && recovery && data.musicAuth !== "account" ? { musicRequest: async (path: string, queryOnly: boolean, body?: unknown, requestId?: string) => {
        assertNoLegacyRelay(data);
        const session = await identity.authenticateStoredSession(data.sessionId);
        if (session.userId !== task.userId || session.profile.issuer !== data.issuer) throw Object.assign(new Error("登录身份已失效"), { status: 401 });
        signal.throwIfAborted();
        identity.assertDeviceAccess(data);
        return musicPartner.request(session, path, { method: queryOnly ? "GET" : "POST", body, requestId, signal });
      } } : {}),
      outputSizeLimit: cloudAssetLimits.bytesByType[data.mediaType],
    });
    const mediaGenerator = createMediaGenerator({
      loadProvider: async () => recovery ? {
        ...provider,
        generateVideo: () => provider.recoverVideo(task.upstreamTaskId!),
        generateAudio: () => provider.recoverAudio(task.upstreamTaskId!),
      } : provider,
      storage: assets.storage(task.userId, task.projectId, { channel: data.channel === "device" ? "device" : "web", action: "produce" }, task.id),
      translateMessage,
      fetchAsset,
      outputSizeLimit: cloudAssetLimits.bytesByType[data.mediaType],
    });
    return { ...mediaGenerator, provider };
  }

  async function generate(task: CloudTask, data: CloudTaskData, model: MediaModel, signal: AbortSignal, authorize: Authorize, reportTask: ReportTask) {
    validate(model, data.mediaType, data.request);
    const instance = generator(task, data, model, signal, authorize, reportTask);
    return "kind" in data.request ? instance.generateMusic(data.request, instance.provider, signal) : instance.generate(data.mediaType, data.request, signal);
  }

  async function recover(task: CloudTask, data: CloudTaskData, model: MediaModel, signal: AbortSignal, authorize: Authorize, reportTask: ReportTask) {
    if ("kind" in data.request) {
      const instance = generator(task, data, model, signal, authorize, reportTask, true);
      const identifier = task.upstreamTaskId ? { taskId: task.upstreamTaskId } : { requestId: task.requestId };
      return instance.generateMusic(data.request, { ...instance.provider, generateMusic: () => instance.provider.recoverMusic(identifier) }, signal);
    }
    const isRecoverableAudio = data.mediaType === "audio" && (
      model.protocol === "newApiMusicAsync" ||
      resolveModelVendor(model.modelId, "audio", model.protocol, model.vendor as MediaVendorFamily | undefined) === "seedAudio"
    );
    if ((data.mediaType !== "video" && !isRecoverableAudio) || !task.upstreamTaskId) {
      throw Object.assign(new Error("任务没有可查询的上游视频或音频标识"), { status: 409 });
    }
    // 恢复只查询既有上游任务，不再读取参考素材或执行提交参数。
    const request: MediaGenerationRequest = {
      ...data.request, images: undefined, videos: undefined, audios: undefined, firstFrame: undefined, lastFrame: undefined,
    };
    return generator(task, data, model, signal, authorize, undefined, true).generate(data.mediaType, request, signal);
  }

  return { validate, generate, recover };
}

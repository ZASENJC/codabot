import type { VideoRequest } from "../types";
import { invalid } from "../endpoints";
import { botcfAdapter } from "./botcf";
import { flow2apiAdapter } from "./flow2api";
import { video03Adapter } from "./video03";

export type VideoChannelModel = {
  label: string;
  vendor?: "seedance" | "hailuo";
  modes: unknown[];
  durationResolutionMap: { duration: number[]; resolution: string[]; modes?: string[] }[];
  audio?: boolean | "optional";
};

export type VideoChannelAdapter = {
  /** 对应上游插件 key，用于审计与文档定位。 */
  id: string;
  models: Readonly<Record<string, VideoChannelModel>>;
  /**
   * 在声明能力校验通过后，拦截上游插件必然拒绝的组合。
   * declaredResolution：分辨率已按模型声明（后台能力规格优先于代码）校验过，适配器不再用代码里的分辨率清单复核，
   * 这样上游新增分辨率后，管理员在后台同步声明即可生效，不必等代码发版。
   */
  assertRequest(request: VideoRequest, options?: { declaredResolution?: boolean }): void;
  buildPayload(request: VideoRequest): Record<string, unknown>;
  /** SSO 预扣前校验转发体，拒绝上游会静默忽略的字段（例如旧客户端的 first_frame_image），避免扣费却丢失参考图。 */
  assertUpstreamBody(body: Record<string, unknown>): VideoRequest;
};

// 删除实现时保留 id/modelIds 并移除 adapter 和 import，防止旧模型回落到通用提交路径。
const registrations = (): readonly { id: string; modelIds: string[]; adapter?: VideoChannelAdapter; enabled: boolean }[] => [
  {
    id: "flow2api", adapter: flow2apiAdapter, enabled: true,
    modelIds: ["veo-3.1-lite-aitreez", "veo-3.1-fast-aitreez", "veo-3.1-quality-aitreez", "veo-3.1-lite-r2v-aitreez", "veo-3.1-fast-r2v-aitreez", "omni-1.1-flash-aitreez"],
  },
  {
    id: "video-botcf01", adapter: botcfAdapter, enabled: true,
    modelIds: ["seedance-cn-2.0-aitreez", "seedance-cn-2.0-fast-aitreez", "seedance-cn-2.0-mini-aitreez", "seedance-cn-2.5-aitreez", "seedance-intl-2.0-aitreez", "seedance-intl-2.0-fast-aitreez", "seedance-intl-2.0-mini-aitreez", "seedance-intl-2.5-aitreez", "minimax-h3-768p-aitreez"],
  },
  {
    id: "video-03", adapter: video03Adapter, enabled: true,
    modelIds: ["seedance-cn-2.0-03-aitreez", "seedance-cn-2.0-fast-03-aitreez", "seedance-cn-2.0-fast-gw-03-aitreez", "seedance-cn-2.0-gw-03-aitreez", "seedance-cn-2.0-mini-03-aitreez", "seedance-cn-2.5-03-aitreez", "seedance-cn-2.5-gw-03-aitreez", "seedance-cn-2.5-pro-03-aitreez", "minimax-h3-768p-03-aitreez", "minimax-h3-2k-03-aitreez", "minimax-h3-req-03-aitreez", "wan-3.0-pro-03-aitreez"],
  },
];

let owners: Map<string, VideoChannelAdapter> | undefined;

function stopped(adapter: VideoChannelAdapter): VideoChannelAdapter {
  const reject = () => invalid(`视频渠道 ${adapter.id} 已停用，暂不接受新的生成请求`);
  return { ...adapter, assertRequest: reject, buildPayload: reject, assertUpstreamBody: reject };
}

/** 已登记的适配器及其启用状态。 */
export function listVideoChannelAdapters() {
  return registrations().map(({ id, adapter, enabled, modelIds }) => ({ id, enabled: enabled && !!adapter, modelIds }));
}

/** 按精确模型 ID 解析所属适配器（停用的适配器拒绝新请求）；未登记的模型走通用 /v1/videos 请求体。 */
export function findVideoChannelAdapter(modelId: string): VideoChannelAdapter | undefined {
  if (!owners) {
    const next = new Map<string, VideoChannelAdapter>();
    for (const { id: adapterId, adapter, enabled, modelIds } of registrations()) {
      const reject = () => invalid(`视频渠道 ${adapterId} 已移除，暂不接受新的生成请求`);
      const resolved = adapter ? enabled ? adapter : stopped(adapter) : {
        id: adapterId,
        models: Object.fromEntries(modelIds.map(id => [id, { label: id, modes: [], durationResolutionMap: [] }])),
        assertRequest: reject, buildPayload: reject, assertUpstreamBody: reject,
      };
      for (const id of modelIds) {
        if (next.has(id)) throw new Error(`视频渠道适配器模型重复登记：${id}`);
        next.set(id, resolved);
      }
    }
    owners = next;
  }
  return owners.get(modelId.trim());
}

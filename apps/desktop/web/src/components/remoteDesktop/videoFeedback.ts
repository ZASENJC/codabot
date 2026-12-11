import type { VideoFeedback } from "./remoteDesktopApi";

// Safari 与不同版本 WebView 暴露的 RTCStats 字段不同。未提供的数据不作为质量信号。
export type VideoCounters = {
  id: string;
  timestamp: number;
  lastPacketReceivedTimestamp?: number;
  bytesReceived?: number;
  packetsReceived?: number;
  packetsLost?: number;
  framesDecoded?: number;
  framesDropped?: number;
  totalDecodeTime?: number;
  frameWidth?: number;
  frameHeight?: number;
};

function delta(current?: number, previous?: number) {
  if (current === undefined || previous === undefined || !Number.isFinite(current) || !Number.isFinite(previous)) {
    return undefined;
  }
  return current >= previous ? current - previous : undefined;
}

export function videoWindow(current: VideoCounters, previous: VideoCounters | undefined) {
  if (!previous || current.id !== previous.id) return;
  const elapsed = current.timestamp - previous.timestamp;
  if (!Number.isFinite(elapsed) || elapsed < 400 || elapsed > 3000) return;

  const bytes = delta(current.bytesReceived, previous.bytesReceived);
  const received = delta(current.packetsReceived, previous.packetsReceived);
  // 迟到的包可令累计丢包数回落；接收计数回退则是流重置，整个采样作废。
  if (received === undefined && current.packetsReceived !== undefined && previous.packetsReceived !== undefined) return;
  const lossKnown = Number.isFinite(current.packetsLost) && Number.isFinite(previous.packetsLost);
  const lost = lossKnown ? Math.max(0, current.packetsLost! - previous.packetsLost!) : undefined;
  const decoded = delta(current.framesDecoded, previous.framesDecoded);
  const dropped = delta(current.framesDropped, previous.framesDropped);
  const decodeTime = delta(current.totalDecodeTime, previous.totalDecodeTime);
  const decodeMs = decoded && decodeTime !== undefined ? (1000 * decodeTime) / decoded : undefined;
  const packets = received !== undefined && lost !== undefined ? received + lost : 0;
  const feedback: VideoFeedback | undefined = packets > 0 && lost !== undefined
    ? { packets, lost, decoded, dropped, decodeMs }
    : undefined;
  return {
    bitrateBps: bytes !== undefined ? Math.round(bytes * 8000 / elapsed) : null,
    lossPct: feedback ? 100 * feedback.lost / feedback.packets : null,
    decoded,
    decodeMs: decodeMs ?? null,
    // 只在视频包持续到达却没有任何新解码帧时判为卡顿，静止桌面不请求刷新。
    stalled: decoded === 0 && (received ?? 0) >= 20 && (bytes ?? 0) >= 16_384,
    feedback,
  };
}

// 只读取本机 Offer 的同一条接收视频轨，不合并不同 m= 行或借用其他 PT 的 fmtp。
function desktopOfferCodecs(sdp: string) {
  const codecs = new Set<string>();
  for (const section of sdp.split(/^m=/im)) {
    if (!/^video[ \t]+[1-9]/i.test(section) || /^a=(inactive|sendonly)\b/im.test(section)) continue;
    const payloads = new Set(section.split(/[\r\n]/, 1)[0].trim().split(/\s+/).slice(3));
    const parameters = new Map<string, URLSearchParams>();
    for (const match of section.matchAll(/^a=fmtp:(\d+)[ \t]+([^\r\n]+)/gim)) {
      const fields = new URLSearchParams(match[2].toLowerCase().replace(/\s/g, "").replaceAll(";", "&"));
      parameters.set(match[1], fields);
    }
    for (const [, pt, name] of section.matchAll(/^a=rtpmap:(\d+)[ \t]+(H264|H265|AV1)\/90000[ \t]*$/gim)) {
      if (!payloads.has(pt) || Number(pt) > 127) continue;
      const fields = parameters.get(pt);
      // 与 str0m 的 Baseline / Constrained Baseline、Main profile 和 Main tier 对齐。
      switch (name.toLowerCase()) {
        case "h264": {
          const profile = fields?.get("profile-level-id") ?? "42001f";
          if (fields?.get("packetization-mode") === "1" &&
              /^(42[\da-f]|(?:4d|58)[89a-f])0[\da-f]{2}$/.test(profile) &&
              [0, 10, 11, 12, 13, 20, 21, 22, 30, 31, 32, 40, 41, 42, 50, 51, 52].includes(parseInt(profile.slice(4), 16))) {
            codecs.add("h264");
          }
          break;
        }
        case "av1":
          if ((fields?.get("profile") ?? "0") === "0" &&
              (fields?.get("tier") ?? "0") === "0" &&
              ["5", "8", "9", "12", "13", "14", "16"].includes(fields?.get("level-idx") ?? "5")) {
            codecs.add("av1");
          }
          break;
        case "h265":
          if ((fields?.get("profile-id") ?? "1") === "1" &&
              (fields?.get("tier-flag") ?? "0") === "0" &&
              (fields?.get("tx-mode") ?? "srst") === "srst" &&
              ["30", "60", "63", "90", "93", "120", "123", "150", "153", "156", "180", "183", "186"]
                .includes(fields?.get("level-id") ?? "93")) {
            codecs.add("hevc");
          }
          break;
      }
    }
    break;
  }
  return codecs;
}

export function supportsDesktopVideo(sdp: string) {
  return desktopOfferCodecs(sdp).has("h264");
}

// H.264 始终作为回退路径。未声明高级硬编的旧宿主不启用新格式。
export function desktopVideoCodecs(sdp: string, hostCodecs: string[]): string[] {
  const offered = desktopOfferCodecs(sdp);
  if (!offered.has("h264")) return [];
  return ["av1", "hevc"].filter(codec => offered.has(codec) && hostCodecs.includes(codec));
}

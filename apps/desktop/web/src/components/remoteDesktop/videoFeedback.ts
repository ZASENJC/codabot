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

// 只检查浏览器自己生成的视频 Offer，不改写 SDP。缺省 profile-level-id 按约束基线处理。
export function supportsDesktopVideo(sdp: string) {
  for (const section of sdp.split(/^m=/im)) {
    if (!/^video\s+[1-9]/i.test(section)) continue;
    const payloads = new Set(Array.from(section.matchAll(/^a=rtpmap:(\d+)[ \t]+H264\/90000\b/gim), m => m[1]));
    for (const match of section.matchAll(/^a=fmtp:(\d+)[ \t]+([^\r\n]+)/gim)) {
      if (!payloads.has(match[1])) continue;
      const fields = new URLSearchParams(match[2]!.toLowerCase().replace(/\s/g, "").replaceAll(";", "&"));
      const profile = fields.get("profile-level-id") ?? "42e01f";
      if (fields.get("packetization-mode") === "1" && /^(42[0-9a-f]{4}|4d[89ab][0-9a-f]{3}|58[89abcdef][0-9a-f]{3})$/.test(profile)) return true;
    }
  }
  return false;
}

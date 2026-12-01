// 纯 TypeScript 音频魔数识别与常见容器（WAV / FLAC / OGG / M4A / MP3 / ADTS AAC）轻量时长解析。
// 不依赖外部 ffmpeg/ffprobe 二进制；严格拒绝空文件、超大小、视频容器、加密容器与超 600 秒音频。

export const maxDirectSourceBytes = 20 * 1024 * 1024;
export const maxDirectSourceDurationMs = 600_000;

export type InspectedAudio = {
  mimeType: "audio/wav" | "audio/flac" | "audio/ogg" | "audio/opus" | "audio/mp4" | "audio/mpeg" | "audio/aac";
  durationMs: number | null;
};

function failAudio(message: string, status: number, code: string): never {
  throw Object.assign(new Error(message), { status, code, noCharge: true, upstreamNotAccepted: true });
}

function asciiAt(buf: Uint8Array, offset: number, length: number): string {
  if (offset < 0 || offset + length > buf.byteLength) return "";
  let out = "";
  for (let i = 0; i < length; i++) out += String.fromCharCode(buf[offset + i]!);
  return out;
}

function u16le(buf: Uint8Array, o: number): number {
  return buf[o]! | (buf[o + 1]! << 8);
}

function u32le(buf: Uint8Array, o: number): number {
  return (buf[o]! | (buf[o + 1]! << 8) | (buf[o + 2]! << 16) | (buf[o + 3]! << 24)) >>> 0;
}

function u32be(buf: Uint8Array, o: number): number {
  return ((buf[o]! << 24) | (buf[o + 1]! << 16) | (buf[o + 2]! << 8) | buf[o + 3]!) >>> 0;
}

function u64be(buf: Uint8Array, o: number): number {
  return u32be(buf, o) * 4294967296 + u32be(buf, o + 4);
}

function u64le(buf: Uint8Array, o: number): number {
  return u32le(buf, o) + u32le(buf, o + 4) * 4294967296;
}

function inspectWav(buf: Uint8Array): InspectedAudio {
  if (buf.byteLength < 44) failAudio("WAV 音频文件不完整", 422, "invalid_audio");
  let offset = 12;
  let byteRate = 0;
  let channels = 0;
  let sampleRate = 0;
  let dataBytes = 0;
  let hasFmt = false;
  let hasData = false;
  for (let steps = 0; steps < 1024 && offset + 8 <= buf.byteLength; steps++) {
    const id = asciiAt(buf, offset, 4);
    const size = u32le(buf, offset + 4);
    const body = offset + 8;
    if (body + size > buf.byteLength && id !== "data") {
      failAudio("WAV 音频结构损坏", 422, "invalid_audio");
    }
    if (id === "fmt ") {
      if (size < 16 || body + 16 > buf.byteLength) failAudio("WAV 格式头损坏", 422, "invalid_audio");
      const audioFormat = u16le(buf, body);
      channels = u16le(buf, body + 2);
      sampleRate = u32le(buf, body + 4);
      byteRate = u32le(buf, body + 8);
      let validFormat = audioFormat === 1 || audioFormat === 3;
      if (audioFormat === 0xfffe && size >= 40 && body + 40 <= buf.byteLength) {
        const subFormat = u16le(buf, body + 24);
        validFormat = subFormat === 1 || subFormat === 3;
      }
      if (!validFormat || channels < 1 || channels > 8 || sampleRate < 8000 || sampleRate > 384000 || byteRate <= 0) {
        failAudio("仅支持 PCM 或浮点编码的 WAV 音频", 422, "invalid_audio");
      }
      hasFmt = true;
    } else if (id === "data") {
      dataBytes = Math.min(size, buf.byteLength - body);
      hasData = true;
    }
    const next = body + size + (size & 1);
    if (next <= offset) break;
    offset = next;
  }
  if (!hasFmt || !hasData || dataBytes <= 0) {
    failAudio("WAV 音频缺少有效数据", 422, "invalid_audio");
  }
  const durationMs = Math.round((dataBytes / byteRate) * 1000);
  if (!Number.isFinite(durationMs) || durationMs <= 0) failAudio("WAV 音频时长无效", 422, "invalid_audio");
  return { mimeType: "audio/wav", durationMs };
}

function inspectFlac(buf: Uint8Array): InspectedAudio {
  if (buf.byteLength < 42) failAudio("FLAC 音频文件不完整", 422, "invalid_audio");
  const header = buf[4]!;
  const blockType = header & 0x7f;
  const blockLength = (buf[5]! << 16) | (buf[6]! << 8) | buf[7]!;
  if (blockType !== 0 || blockLength < 34 || 8 + blockLength > buf.byteLength) {
    failAudio("FLAC 元数据块损坏", 422, "invalid_audio");
  }
  const b = buf.subarray(8, 8 + 34);
  const sampleRate = (b[10]! << 12) | (b[11]! << 4) | (b[12]! >> 4);
  const channels = ((b[12]! >> 1) & 0x07) + 1;
  const totalSamples = ((b[13]! & 0x0f) * 4294967296) + u32be(b, 14);
  if (sampleRate < 8000 || sampleRate > 655350 || channels < 1 || channels > 8) {
    failAudio("FLAC 音频参数无效", 422, "invalid_audio");
  }
  if (totalSamples === 0) {
    return { mimeType: "audio/flac", durationMs: null };
  }
  const durationMs = Math.round((totalSamples / sampleRate) * 1000);
  if (!Number.isFinite(durationMs) || durationMs <= 0) failAudio("FLAC 音频时长无效", 422, "invalid_audio");
  return { mimeType: "audio/flac", durationMs };
}

type OggPage = {
  offset: number;
  nextOffset: number;
  serial: number;
  granuleLo: number;
  granuleHi: number;
  payload: Uint8Array;
};

function readOggPage(buf: Uint8Array, offset: number): OggPage | null {
  if (offset + 27 > buf.byteLength || asciiAt(buf, offset, 4) !== "OggS") return null;
  if (buf[offset + 4] !== 0) return null;
  const segCount = buf[offset + 26]!;
  const headerEnd = offset + 27 + segCount;
  if (headerEnd > buf.byteLength) return null;
  let bodyLen = 0;
  for (let i = 0; i < segCount; i++) bodyLen += buf[offset + 27 + i]!;
  const nextOffset = headerEnd + bodyLen;
  if (nextOffset > buf.byteLength) return null;
  return {
    offset,
    nextOffset,
    serial: u32le(buf, offset + 14),
    granuleLo: u32le(buf, offset + 6),
    granuleHi: u32le(buf, offset + 10),
    payload: buf.subarray(headerEnd, nextOffset),
  };
}

function inspectOgg(buf: Uint8Array): InspectedAudio {
  const first = readOggPage(buf, 0);
  if (!first) failAudio("OGG 音频文件损坏", 422, "invalid_audio");
  let mimeType: "audio/ogg" | "audio/opus";
  let sampleRate = 0;
  let preSkip = 0;
  if (first.payload.byteLength >= 30 && first.payload[0] === 1 && asciiAt(first.payload, 1, 6) === "vorbis") {
    mimeType = "audio/ogg";
    sampleRate = u32le(first.payload, 12);
    if (sampleRate < 8000 || sampleRate > 192000) failAudio("OGG Vorbis 采样率无效", 422, "invalid_audio");
  } else if (first.payload.byteLength >= 19 && asciiAt(first.payload, 0, 8) === "OpusHead") {
    mimeType = "audio/opus";
    sampleRate = 48000;
    preSkip = u16le(first.payload, 10);
  } else {
    failAudio("仅支持单音轨 OGG Vorbis 或 Opus 音频", 415, "unsupported_media_type");
  }

  // 检查前若干页，拒绝包含额外逻辑流（例如视频流或复合多轨 OGG）。
  let cursor = first.nextOffset;
  for (let i = 0; i < 16 && cursor < Math.min(buf.byteLength, 131072); i++) {
    const page = readOggPage(buf, cursor);
    if (!page) break;
    if (page.serial !== first.serial) {
      failAudio("不支持多轨道或含视频的 OGG 文件", 415, "unsupported_media_type");
    }
    cursor = page.nextOffset;
  }

  // 从末尾向前扫描最后一个合法 OggS 页，读取 granule position 推算时长。
  const scanStart = Math.max(0, buf.byteLength - 65536);
  let lastGranule: number | null = null;
  for (let pos = buf.byteLength - 27; pos >= scanStart; pos--) {
    if (buf[pos] === 0x4f && buf[pos + 1] === 0x67 && buf[pos + 2] === 0x67 && buf[pos + 3] === 0x53) {
      const page = readOggPage(buf, pos);
      if (page && page.serial === first.serial && !(page.granuleLo === 0xffffffff && page.granuleHi === 0xffffffff)) {
        lastGranule = page.granuleLo + page.granuleHi * 4294967296;
        break;
      }
    }
  }
  if (lastGranule === null) return { mimeType, durationMs: null };
  const samples = Math.max(0, lastGranule - preSkip);
  if (samples <= 0) failAudio("OGG 音频时长无效", 422, "invalid_audio");
  return { mimeType, durationMs: Math.round((samples / sampleRate) * 1000) };
}

type Mp4Box = { type: string; dataStart: number; end: number };

function iterMp4Boxes(buf: Uint8Array, start: number, end: number): Mp4Box[] {
  const boxes: Mp4Box[] = [];
  let offset = start;
  for (let steps = 0; steps < 512 && offset + 8 <= end; steps++) {
    let size = u32be(buf, offset);
    const type = asciiAt(buf, offset + 4, 4);
    let dataStart = offset + 8;
    if (size === 1) {
      if (offset + 16 > end) failAudio("MP4/M4A 容器结构损坏", 422, "invalid_audio");
      size = u64be(buf, offset + 8);
      dataStart = offset + 16;
    } else if (size === 0) {
      size = end - offset;
    }
    if (size < dataStart - offset || offset + size > end) {
      failAudio("MP4/M4A 容器边界无效", 422, "invalid_audio");
    }
    boxes.push({ type, dataStart, end: offset + size });
    offset += size;
  }
  return boxes;
}

function inspectMp4Audio(buf: Uint8Array): InspectedAudio {
  const topBoxes = iterMp4Boxes(buf, 0, buf.byteLength);
  const ftyp = topBoxes.find(box => box.type === "ftyp");
  if (!ftyp || ftyp.end - ftyp.dataStart < 4) failAudio("无效的 MP4/M4A 音频", 415, "unsupported_media_type");
  const majorBrand = asciiAt(buf, ftyp.dataStart, 4);
  if (majorBrand === "avif" || majorBrand === "avis" || majorBrand === "heic" || majorBrand === "qt  ") {
    failAudio("不支持图片或视频容器作为音乐来源", 415, "unsupported_media_type");
  }
  const moov = topBoxes.find(box => box.type === "moov");
  if (!moov) failAudio("M4A 音频缺少 moov 元数据", 422, "invalid_audio");

  let durationMs: number | null = null;
  let audioTracks = 0;
  for (const child of iterMp4Boxes(buf, moov.dataStart, moov.end)) {
    if (child.type === "mvhd" && child.end - child.dataStart >= 20) {
      const version = buf[child.dataStart]!;
      if (version === 0 && child.end - child.dataStart >= 20) {
        const timescale = u32be(buf, child.dataStart + 12);
        const duration = u32be(buf, child.dataStart + 16);
        if (timescale > 0 && duration > 0) durationMs = Math.round((duration / timescale) * 1000);
      } else if (version === 1 && child.end - child.dataStart >= 32) {
        const timescale = u32be(buf, child.dataStart + 20);
        const duration = u64be(buf, child.dataStart + 24);
        if (timescale > 0 && duration > 0) durationMs = Math.round((duration / timescale) * 1000);
      }
    } else if (child.type === "trak") {
      const mdia = iterMp4Boxes(buf, child.dataStart, child.end).find(b => b.type === "mdia");
      if (!mdia) continue;
      const mdiaChildren = iterMp4Boxes(buf, mdia.dataStart, mdia.end);
      const hdlr = mdiaChildren.find(b => b.type === "hdlr");
      const handler = hdlr && hdlr.end - hdlr.dataStart >= 12 ? asciiAt(buf, hdlr.dataStart + 8, 4) : "";
      if (handler === "vide") {
        failAudio("不支持视频文件作为音乐来源，请先提取音频", 415, "unsupported_media_type");
      }
      if (handler === "soun") {
        audioTracks++;
        const minf = mdiaChildren.find(b => b.type === "minf");
        const stbl = minf ? iterMp4Boxes(buf, minf.dataStart, minf.end).find(b => b.type === "stbl") : undefined;
        const stsd = stbl ? iterMp4Boxes(buf, stbl.dataStart, stbl.end).find(b => b.type === "stsd") : undefined;
        if (stsd && stsd.end - stsd.dataStart >= 16) {
          for (const sampleEntry of iterMp4Boxes(buf, stsd.dataStart + 8, stsd.end)) {
            if (sampleEntry.type === "enca" || sampleEntry.type === "encv" || sampleEntry.type === "sinf") {
              failAudio("不支持加密的 M4A 音频", 422, "invalid_audio");
            }
          }
        }
      }
    }
  }
  if (audioTracks !== 1) {
    failAudio("仅支持单音轨纯音频 M4A 文件", 415, "unsupported_media_type");
  }
  return { mimeType: "audio/mp4", durationMs };
}

function skipId3v2(buf: Uint8Array): number {
  let offset = 0;
  for (let i = 0; i < 4 && offset + 10 <= buf.byteLength && asciiAt(buf, offset, 3) === "ID3"; i++) {
    const flags = buf[offset + 5]!;
    const size = ((buf[offset + 6]! & 0x7f) << 21) | ((buf[offset + 7]! & 0x7f) << 14) | ((buf[offset + 8]! & 0x7f) << 7) | (buf[offset + 9]! & 0x7f);
    const footer = (flags & 0x10) ? 10 : 0;
    const next = offset + 10 + size + footer;
    if (next >= buf.byteLength) failAudio("音频标签后缺少有效音频帧", 422, "invalid_audio");
    offset = next;
  }
  return offset;
}

const mpeg1L3Bitrates = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
const mpeg2L3Bitrates = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
const mpeg1L2Bitrates = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0];
const mpeg1L1Bitrates = [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 0];
const mpeg2L1Bitrates = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256, 0];
const mpegSampleRates: Record<number, readonly number[]> = {
  3: [44100, 48000, 32000], // MPEG 1
  2: [22050, 24000, 16000], // MPEG 2
  0: [11025, 12000, 8000],  // MPEG 2.5
};

type MpegFrame = { length: number; sampleRate: number; samples: number; versionId: number; layer: number; channelMode: number };

function parseMpegFrameHeader(buf: Uint8Array, offset: number): MpegFrame | null {
  if (offset + 4 > buf.byteLength) return null;
  const b0 = buf[offset]!;
  const b1 = buf[offset + 1]!;
  const b2 = buf[offset + 2]!;
  const b3 = buf[offset + 3]!;
  if (b0 !== 0xff || (b1 & 0xe0) !== 0xe0) return null;
  const versionId = (b1 >> 3) & 0x03;
  const layer = (b1 >> 1) & 0x03;
  const bitrateIdx = (b2 >> 4) & 0x0f;
  const sampleIdx = (b2 >> 2) & 0x03;
  const padding = (b2 >> 1) & 0x01;
  const channelMode = (b3 >> 6) & 0x03;
  if (versionId === 1 || layer === 0 || bitrateIdx === 0 || bitrateIdx === 15 || sampleIdx === 3) return null;
  const sampleRate = mpegSampleRates[versionId]?.[sampleIdx] ?? 0;
  if (!sampleRate) return null;
  const table = versionId === 3
    ? (layer === 3 ? mpeg1L1Bitrates : layer === 2 ? mpeg1L2Bitrates : mpeg1L3Bitrates)
    : (layer === 3 ? mpeg2L1Bitrates : mpeg2L3Bitrates);
  const bitrateKbps = table[bitrateIdx] ?? 0;
  if (!bitrateKbps) return null;
  const samples = layer === 3 ? 384 : (layer === 1 && versionId !== 3 ? 576 : 1152);
  const length = layer === 3
    ? (Math.floor((12 * bitrateKbps * 1000) / sampleRate) + padding) * 4
    : Math.floor(((samples / 8) * bitrateKbps * 1000) / sampleRate) + padding;
  if (length < 4) return null;
  return { length, sampleRate, samples, versionId, layer, channelMode };
}

function inspectMp3(buf: Uint8Array): InspectedAudio {
  const start = skipId3v2(buf);
  const scanLimit = Math.min(buf.byteLength - 4, start + 4096);
  let firstOffset = -1;
  let first: MpegFrame | null = null;
  for (let pos = start; pos <= scanLimit; pos++) {
    const frame = parseMpegFrameHeader(buf, pos);
    if (!frame) continue;
    if (pos + frame.length <= buf.byteLength) {
      // 如果后面还有数据，核验紧随其后的下一帧同步头或尾部 ID3v1 标签，避免误判随机字节。
      const after = pos + frame.length;
      if (after + 4 > buf.byteLength || parseMpegFrameHeader(buf, after) !== null || asciiAt(buf, after, 3) === "TAG") {
        firstOffset = pos;
        first = frame;
        break;
      }
    }
  }
  if (!first || firstOffset < 0) failAudio("无法解析有效的 MP3 音频帧", 422, "invalid_audio");

  // 优先解析 Xing / Info / VBRI 头中的总帧数。
  const sideInfo = first.versionId === 3 ? (first.channelMode === 3 ? 17 : 32) : (first.channelMode === 3 ? 9 : 17);
  const xingOffset = firstOffset + 4 + sideInfo;
  if (xingOffset + 12 <= buf.byteLength) {
    const tag = asciiAt(buf, xingOffset, 4);
    if (tag === "Xing" || tag === "Info") {
      const flags = u32be(buf, xingOffset + 4);
      if (flags & 0x01) {
        const totalFrames = u32be(buf, xingOffset + 8);
        if (totalFrames > 0) {
          return { mimeType: "audio/mpeg", durationMs: Math.round((totalFrames * first.samples / first.sampleRate) * 1000) };
        }
      }
    }
  }
  const vbriOffset = firstOffset + 36;
  if (vbriOffset + 18 <= buf.byteLength && asciiAt(buf, vbriOffset, 4) === "VBRI") {
    const totalFrames = u32be(buf, vbriOffset + 14);
    if (totalFrames > 0) {
      return { mimeType: "audio/mpeg", durationMs: Math.round((totalFrames * first.samples / first.sampleRate) * 1000) };
    }
  }

  // 顺帧累加精确时长（上限 200000 帧防极端畸形）。
  let offset = firstOffset;
  let totalSec = 0;
  let frameCount = 0;
  const end = buf.byteLength >= 128 && asciiAt(buf, buf.byteLength - 128, 3) === "TAG" ? buf.byteLength - 128 : buf.byteLength;
  while (offset + 4 <= end && frameCount < 200_000) {
    const frame = parseMpegFrameHeader(buf, offset);
    if (!frame || offset + frame.length > buf.byteLength) break;
    totalSec += frame.samples / frame.sampleRate;
    frameCount++;
    offset += frame.length;
  }
  return {
    mimeType: "audio/mpeg",
    durationMs: frameCount > 0 ? Math.round(totalSec * 1000) : null,
  };
}

const adtsSampleRates = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

function parseAdtsFrame(buf: Uint8Array, offset: number): { length: number; sampleRate: number } | null {
  if (offset + 7 > buf.byteLength) return null;
  if (buf[offset] !== 0xff || (buf[offset + 1]! & 0xf6) !== 0xf0) return null;
  const srIdx = (buf[offset + 2]! >> 2) & 0x0f;
  const sampleRate = adtsSampleRates[srIdx] ?? 0;
  if (!sampleRate) return null;
  const length = ((buf[offset + 3]! & 0x03) << 11) | (buf[offset + 4]! << 3) | ((buf[offset + 5]! >> 5) & 0x07);
  if (length < 7) return null;
  return { length, sampleRate };
}

function inspectAdtsAac(buf: Uint8Array): InspectedAudio {
  const start = skipId3v2(buf);
  const first = parseAdtsFrame(buf, start);
  if (!first) failAudio("无法解析有效的 AAC 音频帧", 422, "invalid_audio");
  let offset = start;
  let totalSec = 0;
  let frameCount = 0;
  while (offset + 7 <= buf.byteLength && frameCount < 200_000) {
    const frame = parseAdtsFrame(buf, offset);
    if (!frame || offset + frame.length > buf.byteLength) break;
    totalSec += 1024 / frame.sampleRate;
    frameCount++;
    offset += frame.length;
  }
  return {
    mimeType: "audio/aac",
    durationMs: frameCount > 0 ? Math.round(totalSec * 1000) : null,
  };
}

export function inspectDirectMusicAudio(bytes: Uint8Array): InspectedAudio {
  if (bytes.byteLength === 0) {
    failAudio("不能上传空音频文件", 400, "invalid_audio");
  }
  if (bytes.byteLength > maxDirectSourceBytes) {
    failAudio("来源音频大小不能超过 20 MiB", 413, "payload_too_large");
  }

  let result: InspectedAudio;
  if (bytes.byteLength >= 12 && asciiAt(bytes, 0, 4) === "RIFF" && asciiAt(bytes, 8, 4) === "WAVE") {
    result = inspectWav(bytes);
  } else if (bytes.byteLength >= 4 && asciiAt(bytes, 0, 4) === "fLaC") {
    result = inspectFlac(bytes);
  } else if (bytes.byteLength >= 4 && asciiAt(bytes, 0, 4) === "OggS") {
    result = inspectOgg(bytes);
  } else if (bytes.byteLength >= 12 && asciiAt(bytes, 4, 4) === "ftyp") {
    result = inspectMp4Audio(bytes);
  } else if (bytes.byteLength >= 3 && asciiAt(bytes, 0, 3) === "ID3") {
    const payloadOffset = skipId3v2(bytes);
    result = parseAdtsFrame(bytes, payloadOffset) ? inspectAdtsAac(bytes) : inspectMp3(bytes);
  } else if (parseAdtsFrame(bytes, 0)) {
    result = inspectAdtsAac(bytes);
  } else if (parseMpegFrameHeader(bytes, 0)) {
    result = inspectMp3(bytes);
  } else {
    failAudio("仅支持 MP3、WAV、FLAC、M4A、AAC、OGG 音频文件", 415, "unsupported_media_type");
  }

  if (result.durationMs !== null) {
    if (result.durationMs <= 0) {
      failAudio("来源音频时长无效", 422, "invalid_audio");
    }
    if (result.durationMs > maxDirectSourceDurationMs) {
      failAudio("来源音频时长不能超过 600 秒（10 分钟）", 422, "audio_too_long");
    }
  }
  return result;
}

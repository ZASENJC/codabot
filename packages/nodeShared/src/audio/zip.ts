import type { AudioFileOutput } from "./types";

const crcTable = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let value = i;
    for (let bit = 0; bit < 8; bit++) {
      value = (value & 1) ? (0xedb88320 ^ (value >>> 1)) : (value >>> 1);
    }
    table[i] = value >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array) {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    crc = crcTable[(crc ^ bytes[i]!) & 0xff]! ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

const maxZipBytes = 128 * 1024 * 1024;
const maxZipFiles = 16;

/** 无压缩存储型 ZIP 打包（音频格式大多已压缩，无需二次 deflate）。 */
export function createZipArchive(files: AudioFileOutput[]): Uint8Array {
  if (!files.length || files.length > maxZipFiles) throw new Error("打包文件数量必须在 1 至 16 个之间");
  const encoder = new TextEncoder();
  const entries: { nameBytes: Uint8Array; data: Uint8Array; crc: number; offset: number }[] = [];
  let totalData = 0;
  let offset = 0;
  for (const file of files) {
    if (!file.name || file.name.length > 512 || /[\\/]/.test(file.name)) throw new Error("下载文件名无效");
    totalData += file.bytes.byteLength;
    if (totalData > maxZipBytes) throw new Error("打包结果超过 128 MiB 限制");
    const nameBytes = encoder.encode(file.name);
    entries.push({ nameBytes, data: file.bytes, crc: crc32(file.bytes), offset });
    offset += 30 + nameBytes.length + file.bytes.byteLength;
  }

  let centralSize = 0;
  for (const entry of entries) centralSize += 46 + entry.nameBytes.length;
  const totalSize = offset + centralSize + 22;
  if (totalSize > maxZipBytes) throw new Error("打包结果超过 128 MiB 限制");

  const output = new Uint8Array(totalSize);
  const view = new DataView(output.buffer);
  let pos = 0;

  for (const entry of entries) {
    view.setUint32(pos, 0x04034b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 0x0800, true);
    view.setUint16(pos + 8, 0, true);
    view.setUint16(pos + 10, 0, true);
    view.setUint16(pos + 12, 0x0021, true);
    view.setUint32(pos + 14, entry.crc, true);
    view.setUint32(pos + 18, entry.data.byteLength, true);
    view.setUint32(pos + 22, entry.data.byteLength, true);
    view.setUint16(pos + 26, entry.nameBytes.length, true);
    view.setUint16(pos + 28, 0, true);
    pos += 30;
    output.set(entry.nameBytes, pos);
    pos += entry.nameBytes.length;
    output.set(entry.data, pos);
    pos += entry.data.byteLength;
  }

  const centralOffset = pos;
  for (const entry of entries) {
    view.setUint32(pos, 0x02014b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 20, true);
    view.setUint16(pos + 8, 0x0800, true);
    view.setUint16(pos + 10, 0, true);
    view.setUint16(pos + 12, 0, true);
    view.setUint16(pos + 14, 0x0021, true);
    view.setUint32(pos + 16, entry.crc, true);
    view.setUint32(pos + 20, entry.data.byteLength, true);
    view.setUint32(pos + 24, entry.data.byteLength, true);
    view.setUint16(pos + 28, entry.nameBytes.length, true);
    view.setUint16(pos + 30, 0, true);
    view.setUint16(pos + 32, 0, true);
    view.setUint16(pos + 34, 0, true);
    view.setUint16(pos + 36, 0, true);
    view.setUint32(pos + 38, 0, true);
    view.setUint32(pos + 42, entry.offset, true);
    pos += 46;
    output.set(entry.nameBytes, pos);
    pos += entry.nameBytes.length;
  }

  view.setUint32(pos, 0x06054b50, true);
  view.setUint16(pos + 4, 0, true);
  view.setUint16(pos + 6, 0, true);
  view.setUint16(pos + 8, entries.length, true);
  view.setUint16(pos + 10, entries.length, true);
  view.setUint32(pos + 12, centralSize, true);
  view.setUint32(pos + 16, centralOffset, true);
  view.setUint16(pos + 20, 0, true);
  return output;
}

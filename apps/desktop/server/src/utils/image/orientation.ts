// JPEG APP1 和 WebP EXIF 都指向 TIFF 的首个目录。只读取当前段内的方向，不跟随其他偏移。
export function imageOrientation(input: Uint8Array): number {
  const bytes = Buffer.from(input.buffer, input.byteOffset, input.byteLength);
  const hasExif = (start: number) => bytes.toString("latin1", start, start + 6) === "Exif\0\0";
  function tiff(start: number, end: number) {
    if (start + 8 > end) return 1;
    const order = bytes.readUInt16BE(start);
    if (order !== 0x4949 && order !== 0x4d4d) return 1;
    const view = new DataView(bytes.buffer, bytes.byteOffset + start, end - start);
    const le = order === 0x4949;
    const directory = view.getUint32(4, le);
    if (directory + 2 > view.byteLength) return 1;
    const count = view.getUint16(directory, le);
    for (let i = 0, pos = directory + 2; i < count && pos + 12 <= view.byteLength; i++, pos += 12) {
      if (view.getUint16(pos, le) !== 0x112) continue;
      const orientation = view.getUint16(pos + 8, le);
      return orientation >= 1 && orientation <= 8 ? orientation : 1;
    }
    return 1;
  }
  if (bytes[0] === 0xff && bytes[1] === 0xd8) {
    for (let pos = 2; pos + 4 <= bytes.length && bytes[pos] === 0xff;) {
      const marker = bytes[pos + 1];
      if (marker === 0xff) { pos++; continue; }
      if (marker === 0xda || marker === 0xd9) break;
      const length = bytes.readUInt16BE(pos + 2);
      const end = pos + 2 + length;
      if (length < 2 || end > bytes.length) break;
      if (marker === 0xe1 && length >= 8 && hasExif(pos + 4)) return tiff(pos + 10, end);
      pos = end;
    }
  } else if (bytes.toString("latin1", 0, 4) === "RIFF" && bytes.toString("latin1", 8, 12) === "WEBP") {
    for (let pos = 12; pos + 8 <= bytes.length;) {
      const start = pos + 8;
      const size = bytes.readUInt32LE(pos + 4);
      const end = start + size;
      if (end > bytes.length) break;
      if (bytes.toString("latin1", pos, pos + 4) === "EXIF") return tiff(hasExif(start) ? start + 6 : start, end);
      pos = end + size % 2;
    }
  }
  return 1;
}

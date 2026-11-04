type Atom = { kind: string; start: number; body: Uint8Array; raw: Uint8Array };
type Sample = { start: number; end: number; duration: number };
type Track = { mvhd: Atom; tkhd: Atom; mdhd: Atom; hdlr: Atom; smhd: Atom; dinf: Atom; stsd: Atom; id: number; scale: number };

const maxSamples = 120000;
const invalid = (): never => { throw new Error("Unsupported or invalid audio"); };

function u32(bytes: Uint8Array, at: number): number {
  if (at < 0 || at + 4 > bytes.length) return invalid();
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(at);
}

function u64(bytes: Uint8Array, at: number): number {
  const value = u32(bytes, at) * 4294967296 + u32(bytes, at + 4);
  if (!Number.isSafeInteger(value)) return invalid();
  return value;
}

function atoms(bytes: Uint8Array, origin = 0): Atom[] {
  const out: Atom[] = [];
  for (let at = 0; at < bytes.length;) {
    if (out.length >= maxSamples || at + 8 > bytes.length) return invalid();
    const short = u32(bytes, at);
    const header = short === 1 ? 16 : 8;
    const size = short === 0 ? bytes.length - at : short === 1 ? u64(bytes, at + 8) : short;
    if (size < header || size > bytes.length - at) return invalid();
    const raw = bytes.subarray(at, at + size);
    out.push({ kind: String.fromCharCode(...raw.subarray(4, 8)), start: origin + at, body: raw.subarray(header), raw });
    at += size;
  }
  return out;
}

function one(list: Atom[], kind: string): Atom {
  const found = list.filter((atom) => atom.kind === kind);
  if (found.length !== 1) return invalid();
  return found[0]!;
}

function children(atom: Atom): Atom[] {
  return atoms(atom.body, atom.start + atom.raw.length - atom.body.length);
}

function concat(parts: Uint8Array[]): Uint8Array {
  const length = parts.reduce((sum, part) => sum + part.length, 0);
  if (!Number.isSafeInteger(length) || length > 0xffffffff) return invalid();
  const result = new Uint8Array(length);
  let at = 0;
  for (const part of parts) { result.set(part, at); at += part.length; }
  return result;
}

function words(values: number[]): Uint8Array {
  const out = new Uint8Array(values.length * 4);
  const view = new DataView(out.buffer);
  values.forEach((value, index) => {
    if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) return invalid();
    view.setUint32(index * 4, value);
  });
  return out;
}

function box(kind: string, parts: Uint8Array[]): Uint8Array {
  const body = concat(parts);
  if (body.length > 0xffffffff - 8) return invalid();
  return concat([words([body.length + 8]), Uint8Array.from(kind, (c) => c.charCodeAt(0)), body]);
}

function table(kind: string, count: number, values: number[]): Uint8Array {
  return box(kind, [words([0, count, ...values])]);
}

function validateHeader(atom: Atom, size0: number, size1: number, flags = 0): void {
  const version = atom.body[0];
  const size = version === 0 ? size0 : version === 1 ? size1 : invalid();
  if (atom.body.length !== size || (u32(atom.body, 0) & 0xffffff) !== flags) return invalid();
}

function timescale(atom: Atom): number {
  const version = atom.body[0];
  const scale = u32(atom.body, version === 0 ? 12 : version === 1 ? 20 : invalid());
  if (!scale) return invalid();
  return scale;
}

function withDuration(atom: Atom, track: boolean, duration: number): Uint8Array {
  const body = atom.body.slice();
  const version = body[0];
  const offset = version === 0 ? (track ? 20 : 16) : version === 1 ? (track ? 28 : 24) : invalid();
  if (!Number.isSafeInteger(duration) || duration < 0 || offset + (version === 0 ? 4 : 8) > body.length) return invalid();
  const view = new DataView(body.buffer);
  if (version === 0) {
    if (duration > 0xffffffff) return invalid();
    view.setUint32(offset, duration);
  } else {
    view.setUint32(offset, Math.floor(duration / 4294967296));
    view.setUint32(offset + 4, duration % 4294967296);
  }
  return box(atom.kind, [body]);
}

function validateEsds(esds: Atom): void {
  const bytes = esds.body;
  if (u32(bytes, 0) !== 0) return invalid();
  function descriptor(at: number, end: number, tag: number): { start: number; end: number } {
    if (at >= end || bytes[at++] !== tag) return invalid();
    let size = 0;
    let done = false;
    for (let i = 0; i < 4; i++) {
      if (at >= end) return invalid();
      const b = bytes[at++]!;
      size = size * 128 + (b & 127);
      if (!(b & 128)) { done = true; break; }
    }
    if (!done || size > end - at) return invalid();
    return { start: at, end: at + size };
  }
  const es = descriptor(4, bytes.length, 3);
  if (es.end - es.start < 3) return invalid();
  const flags = bytes[es.start + 2]!;
  let at = es.start + 3;
  if (flags & 128) at += 2;
  if (flags & 64) { if (at >= es.end) return invalid(); at += 1 + bytes[at]!; }
  if (flags & 32) at += 2;
  const decoder = descriptor(at, es.end, 4);
  if (decoder.end - decoder.start < 13 || bytes[decoder.start] !== 0x40 || (bytes[decoder.start + 1]! >> 2) !== 5) return invalid();
  const config = descriptor(decoder.start + 13, decoder.end, 5);
  if (config.end - config.start < 2) return invalid();
  const first = bytes[config.start]!;
  const second = bytes[config.start + 1]!;
  const objectType = first >> 3;
  const frequencyIndex = ((first & 7) << 1) | (second >> 7);
  const channels = (second >> 3) & 15;
  if (objectType !== 2 || frequencyIndex > 12 || channels < 1 || channels > 7 || (second & 7) !== 0) return invalid();
}

function getTrack(moov: Atom): Track {
  const movie = children(moov);
  const mvhd = one(movie, "mvhd");
  validateHeader(mvhd, 100, 112);
  timescale(mvhd);
  const trak = children(one(movie, "trak"));
  if (trak.some((atom) => atom.kind === "edts")) return invalid();
  const tkhd = one(trak, "tkhd");
  if (tkhd.body.length < 4 || (u32(tkhd.body, 0) & 0xfffff0) !== 0) return invalid();
  validateHeader(tkhd, 84, 96, u32(tkhd.body, 0) & 15);
  const id = u32(tkhd.body, tkhd.body[0] === 0 ? 12 : tkhd.body[0] === 1 ? 20 : invalid());
  if (!id) return invalid();
  const mdia = children(one(trak, "mdia"));
  const mdhd = one(mdia, "mdhd");
  validateHeader(mdhd, 24, 36);
  const scale = timescale(mdhd);
  const hdlr = one(mdia, "hdlr");
  if (hdlr.body.length < 24 || u32(hdlr.body, 0) !== 0 || String.fromCharCode(...hdlr.body.subarray(8, 12)) !== "soun") return invalid();
  const minf = children(one(mdia, "minf"));
  const smhd = one(minf, "smhd");
  if (smhd.body.length !== 8 || u32(smhd.body, 0) !== 0) return invalid();
  const dinf = one(minf, "dinf");
  const dref = one(children(dinf), "dref");
  if (u32(dref.body, 0) !== 0 || u32(dref.body, 4) !== 1) return invalid();
  const refs = atoms(dref.body.subarray(8));
  const url = one(refs, "url ");
  if (refs.length !== 1 || url.body.length !== 4 || u32(url.body, 0) !== 1) return invalid();
  const stsd = one(children(one(minf, "stbl")), "stsd");
  if (u32(stsd.body, 0) !== 0 || u32(stsd.body, 4) !== 1) return invalid();
  const entries = atoms(stsd.body.subarray(8));
  const aac = one(entries, "mp4a");
  if (entries.length !== 1 || aac.body.length < 28 || aac.body[6] !== 0 || aac.body[7] !== 1 || aac.body[8] !== 0 || aac.body[9] !== 0) return invalid();
  const config = atoms(aac.body.subarray(28));
  validateEsds(one(config, "esds"));
  if (config.some((atom) => atom.kind !== "esds" && atom.kind !== "btrt")) return invalid();
  return { mvhd, tkhd, mdhd, hdlr, smhd, dinf, stsd, id, scale };
}

function getSamples(top: Atom[], moov: Atom, track: Track): Sample[] {
  const mvex = children(one(children(moov), "mvex"));
  const trex = one(mvex, "trex");
  if (u32(trex.body, 0) !== 0 || u32(trex.body, 4) !== track.id || u32(trex.body, 8) !== 1 || trex.body.length !== 24) return invalid();
  const media = top.filter((atom) => atom.kind === "mdat").map((atom) => ({ start: atom.start + atom.raw.length - atom.body.length, end: atom.start + atom.raw.length }));
  const samples: Sample[] = [];
  let clock = 0;
  let lastEnd = 0;
  let mediaIndex = 0;
  for (const fragment of top.filter((atom) => atom.kind === "moof")) {
    const traf = children(one(children(fragment), "traf"));
    if (traf.some((atom) => ["senc", "saiz", "saio", "sbgp", "sgpd"].includes(atom.kind))) return invalid();
    const tfhd = one(traf, "tfhd");
    const flags = u32(tfhd.body, 0);
    if ((flags & ~0x02003b) !== 0 || u32(tfhd.body, 4) !== track.id) return invalid();
    let at = 8;
    const base = flags & 1 ? u64(tfhd.body, (at += 8) - 8) : fragment.start;
    if (flags & 2) { if (u32(tfhd.body, at) !== 1) return invalid(); at += 4; }
    const defaultDuration = flags & 8 ? u32(tfhd.body, (at += 4) - 4) : u32(trex.body, 12);
    const defaultSize = flags & 16 ? u32(tfhd.body, (at += 4) - 4) : u32(trex.body, 16);
    if (flags & 32) { u32(tfhd.body, at); at += 4; }
    if (at !== tfhd.body.length) return invalid();
    const tfdt = one(traf, "tfdt");
    const version = u32(tfdt.body, 0);
    const timestamp = version === 0 ? u32(tfdt.body, 4) : version === 0x01000000 ? u64(tfdt.body, 4) : invalid();
    if (tfdt.body.length !== (version === 0 ? 8 : 12) || timestamp !== clock) return invalid();
    let cursor = base;
    const runs = traf.filter((atom) => atom.kind === "trun");
    if (!runs.length) return invalid();
    for (const run of runs) {
      const runFlags = u32(run.body, 0);
      if ((runFlags & ~0x01000f05) !== 0) return invalid();
      const count = u32(run.body, 4);
      if (!count || samples.length + count > maxSamples) return invalid();
      let pos = 8;
      if (runFlags & 1) { const value = u32(run.body, pos); cursor = base + (value > 0x7fffffff ? value - 4294967296 : value); pos += 4; }
      if (runFlags & 4) { u32(run.body, pos); pos += 4; }
      for (let i = 0; i < count; i++) {
        const duration = runFlags & 0x100 ? u32(run.body, (pos += 4) - 4) : defaultDuration;
        const size = runFlags & 0x200 ? u32(run.body, (pos += 4) - 4) : defaultSize;
        if (runFlags & 0x400) { u32(run.body, pos); pos += 4; }
        if (runFlags & 0x800) { if (u32(run.body, pos) !== 0) return invalid(); pos += 4; }
        const end = cursor + size;
        while (media[mediaIndex] && media[mediaIndex]!.end <= cursor) mediaIndex++;
        const range = media[mediaIndex];
        if (!size || !duration || !Number.isSafeInteger(end) || cursor < lastEnd || !range || cursor < range.start || end > range.end) return invalid();
        clock += duration;
        if (!Number.isSafeInteger(clock)) return invalid();
        samples.push({ start: cursor, end, duration });
        cursor = lastEnd = end;
      }
      if (pos !== run.body.length) return invalid();
    }
  }
  if (!samples.length) return invalid();
  return samples;
}

function getFlatSamples(top: Atom[], moov: Atom): Sample[] {
  const trak = children(one(children(moov), "trak"));
  const mdia = children(one(trak, "mdia"));
  const minf = children(one(mdia, "minf"));
  const stbl = children(one(minf, "stbl"));
  if (stbl.some((atom) => ["senc", "saiz", "saio", "ctts", "stz2"].includes(atom.kind))) return invalid();
  const groups = stbl.filter((item) => item.kind === "sbgp" || item.kind === "sgpd");
  if (groups.length && groups.length !== 2) return invalid();
  const stsz = one(stbl, "stsz").body;
  if (u32(stsz, 0) !== 0) return invalid();
  const fixedSize = u32(stsz, 4);
  const count = u32(stsz, 8);
  if (!count || count > maxSamples || stsz.length !== 12 + (fixedSize ? 0 : count * 4)) return invalid();
  if (groups.length) {
    const description = one(groups, "sgpd").body;
    const association = one(groups, "sbgp").body;
    if (description.length !== 18 || u32(description, 0) !== 0x01000000 || u32(description, 4) !== 0x726f6c6c || u32(description, 8) !== 2 || u32(description, 12) !== 1 || u32(association, 0) !== 0 || u32(association, 4) !== 0x726f6c6c) return invalid();
    const entries = u32(association, 8);
    if (!entries || entries > count || association.length !== 12 + entries * 8) return invalid();
    let grouped = 0;
    for (let i = 0; i < entries; i++) {
      const n = u32(association, 12 + i * 8);
      const index = u32(association, 16 + i * 8);
      if (!n || index > 1 || grouped + n > count) return invalid();
      grouped += n;
    }
    if (grouped !== count) return invalid();
  }
  const sizes = Array.from({ length: count }, (_, i) => fixedSize || u32(stsz, 12 + i * 4));
  if (sizes.some((size) => !size)) return invalid();
  const stts = one(stbl, "stts").body;
  if (u32(stts, 0) !== 0) return invalid();
  const timeCount = u32(stts, 4);
  if (!timeCount || timeCount > count || stts.length !== 8 + timeCount * 8) return invalid();
  const durations: number[] = [];
  for (let i = 0; i < timeCount; i++) {
    const n = u32(stts, 8 + i * 8);
    const duration = u32(stts, 12 + i * 8);
    if (!n || !duration || durations.length + n > count) return invalid();
    for (let j = 0; j < n; j++) durations.push(duration);
  }
  if (durations.length !== count) return invalid();
  const stsc = one(stbl, "stsc").body;
  if (u32(stsc, 0) !== 0) return invalid();
  const mappingCount = u32(stsc, 4);
  if (!mappingCount || mappingCount > count || stsc.length !== 8 + mappingCount * 12) return invalid();
  const mapping = Array.from({ length: mappingCount }, (_, i) => ({ first: u32(stsc, 8 + i * 12), count: u32(stsc, 12 + i * 12), index: u32(stsc, 16 + i * 12) }));
  if (mapping[0]!.first !== 1 || mapping.some((entry, i) => !entry.count || entry.index !== 1 || (i > 0 && entry.first <= mapping[i - 1]!.first))) return invalid();
  const offsets = stbl.filter((atom) => atom.kind === "stco" || atom.kind === "co64");
  if (offsets.length !== 1) return invalid();
  const offsetBox = offsets[0]!;
  const offsetData = offsetBox.body;
  if (u32(offsetData, 0) !== 0) return invalid();
  const chunks = u32(offsetData, 4);
  const width = offsetBox.kind === "stco" ? 4 : 8;
  if (!chunks || chunks > count || offsetData.length !== 8 + chunks * width || mapping[mapping.length - 1]!.first > chunks) return invalid();
  const media = top.filter((atom) => atom.kind === "mdat").map((atom) => ({ start: atom.start + atom.raw.length - atom.body.length, end: atom.start + atom.raw.length }));
  const samples: Sample[] = [];
  let mapIndex = 0;
  let mediaIndex = 0;
  let lastEnd = 0;
  for (let chunk = 1; chunk <= chunks; chunk++) {
    if (mapIndex + 1 < mapping.length && mapping[mapIndex + 1]!.first === chunk) mapIndex++;
    let cursor = width === 4 ? u32(offsetData, 8 + (chunk - 1) * width) : u64(offsetData, 8 + (chunk - 1) * width);
    for (let i = 0; i < mapping[mapIndex]!.count; i++) {
      const index = samples.length;
      if (index >= count) return invalid();
      const end = cursor + sizes[index]!;
      while (media[mediaIndex] && media[mediaIndex]!.end <= cursor) mediaIndex++;
      const range = media[mediaIndex];
      if (!Number.isSafeInteger(end) || cursor < lastEnd || !range || cursor < range.start || end > range.end) return invalid();
      samples.push({ start: cursor, end, duration: durations[index]! });
      cursor = lastEnd = end;
    }
  }
  if (samples.length !== count) return invalid();
  return samples;
}

function parse(input: Uint8Array): { track: Track; samples: Sample[]; fragmented: boolean } {
  const top = atoms(input);
  const ftyp = one(top, "ftyp");
  if (ftyp.body.length < 8 || ftyp.body.length % 4 !== 0) return invalid();
  const moov = one(top, "moov");
  const track = getTrack(moov);
  const fragmented = top.some((atom) => atom.kind === "moof");
  if (!fragmented && children(moov).some((atom) => atom.kind === "mvex")) return invalid();
  const samples = fragmented ? getSamples(top, moov, track) : getFlatSamples(top, moov);
  return { track, samples, fragmented };
}

export function readM4aDurationSeconds(input: Uint8Array): number {
  try {
    const { track, samples } = parse(input);
    const duration = samples.reduce((sum, sample) => sum + sample.duration, 0);
    if (!Number.isSafeInteger(duration)) return invalid();
    return duration / track.scale;
  } catch {
    return invalid();
  }
}

export function remuxFragmentedAacToM4a(input: Uint8Array): Uint8Array {
  try {
    const { track, samples, fragmented } = parse(input);
    if (!fragmented) return input;
    const duration = samples.reduce((sum, sample) => sum + sample.duration, 0);
    const movieScale = timescale(track.mvhd);
    const product = duration * movieScale;
    if (!Number.isSafeInteger(product)) return invalid();
    const movieDuration = Math.ceil(product / track.scale);
    const ftyp = box("ftyp", [new TextEncoder().encode("M4A \0\0\0\0M4A isommp42")]);
    const payload = concat(samples.map((sample) => input.subarray(sample.start, sample.end)));
    const times: number[] = [];
    for (const sample of samples) {
      if (times.length && times[times.length - 1] === sample.duration) times[times.length - 2]!++;
      else times.push(1, sample.duration);
    }
    const stts = table("stts", times.length / 2, times);
    const stsc = table("stsc", 1, [1, samples.length, 1]);
    const stco = table("stco", 1, [ftyp.length + 8]);
    const stsz = table("stsz", 0, [samples.length, ...samples.map((sample) => sample.end - sample.start)]);
    const stbl = box("stbl", [track.stsd.raw, stts, stsc, stsz, stco]);
    const minf = box("minf", [track.smhd.raw, track.dinf.raw, stbl]);
    const mdia = box("mdia", [withDuration(track.mdhd, false, duration), track.hdlr.raw, minf]);
    const trak = box("trak", [withDuration(track.tkhd, true, movieDuration), mdia]);
    return concat([ftyp, box("mdat", [payload]), box("moov", [withDuration(track.mvhd, false, movieDuration), trak])]);
  } catch {
    return invalid();
  }
}

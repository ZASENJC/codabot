import { z } from "zod";

const maxBodyBytes = 1024 * 1024;
const maxLyricChars = 100000;
const maxId = 18446744073709551615n;
const countChars = (value: string) => Array.from(value).length;
const songIdSchema = z.string().trim().refine((value) => {
  if (!/^\d{1,20}$/.test(value)) return false;
  const id = BigInt(value);
  return id > 0n && id <= maxId;
});

export const neteaseSearchInputSchema = z.object({
  q: z.string().trim().refine((value) => countChars(value) > 0 && countChars(value) <= 80),
}).strict();
export const neteasePrepareInputSchema = z.object({ songId: songIdSchema }).strict();

const upstreamSongSchema = z.object({
  id: z.number().int().positive().safe(),
  name: z.string().trim().refine((value) => countChars(value) > 0 && countChars(value) <= 200),
  artists: z.array(z.object({ name: z.string() })).optional(),
  album: z.object({ name: z.string().optional() }).optional(),
  duration: z.number().int().nonnegative().safe().optional(),
});
const upstreamSearchSchema = z.object({ result: z.object({ songs: z.array(z.unknown()) }) });
const lyricFieldSchema = z.object({ lyric: z.string() }).optional();
const upstreamLyricSchema = z.object({
  code: z.literal(200).optional(),
  nolyric: z.boolean().optional(),
  lrc: lyricFieldSchema,
  tlyric: lyricFieldSchema,
}).refine((value) => value.nolyric === true || value.lrc !== undefined || value.tlyric !== undefined);

export const neteaseSongSchema = z.object({
  id: songIdSchema,
  name: z.string().min(1).refine((value) => countChars(value) <= 200),
  artists: z.string().refine((value) => countChars(value) <= 400),
  album: z.string().refine((value) => countChars(value) <= 200),
  durationMilliseconds: z.number().int().nonnegative().safe(),
}).strict();
export const neteaseSearchResponseSchema = z.object({ songs: z.array(neteaseSongSchema).max(20) }).strict();
const outputLyricSchema = z.string().refine((value) => countChars(value) <= maxLyricChars);
export const neteasePreparedLyricsSchema = z.object({
  song: z.object({ name: z.string().refine((value) => countChars(value) <= 200) }).strict(),
  lyrics: outputLyricSchema,
  translationLyrics: outputLyricSchema,
  rawLrc: outputLyricSchema,
  rawTranslationLrc: outputLyricSchema,
}).strict();

export type NeteaseScope = object;
export type NeteaseConfig = { enabled?: boolean; baseUrl?: string; fetch?: typeof fetch; scope?: NeteaseScope };
const scopeNames = new WeakMap<NeteaseScope, Map<string, Map<string, string>>>();
const userScopes = new Map<string, NeteaseScope>();

function scopeFor(issuer: string, userId: string) {
  const key = JSON.stringify([issuer, userId]);
  let scope = userScopes.get(key);
  if (!scope) {
    if (userScopes.size >= 200) userScopes.delete(userScopes.keys().next().value!);
    scope = createNeteaseScope();
    userScopes.set(key, scope);
  }
  return scope;
}

// 按身份签发方与用户隔离歌词搜索作用域；本机与轻量端各自完成鉴权后调用。
export function neteaseConfig(issuer: string, userId: string): NeteaseConfig {
  if (process.env.CODA_SIFENG_ENABLED !== "1" || !process.env.CODA_NETEASE_API_BASE?.trim()) throw new NeteaseError("disabled");
  return { enabled: true, baseUrl: process.env.CODA_NETEASE_API_BASE.trim(), scope: scopeFor(issuer, userId) };
}

export function neteaseHttpError(cause: unknown): never {
  if (!(cause instanceof NeteaseError)) throw cause;
  const status = cause.code === "disabled" ? 501 : cause.code === "invalid_input" ? 400 : cause.code === "not_found" ? 404 : 502;
  throw Object.assign(new Error(cause.message), { status });
}

export function createNeteaseScope(): NeteaseScope {
  return {};
}

function namesFor(config: NeteaseConfig): Map<string, string> | undefined {
  if (!config.scope) return undefined;
  let bases = scopeNames.get(config.scope);
  if (!bases) {
    bases = new Map();
    scopeNames.set(config.scope, bases);
  }
  const base = endpoint(config, "", {}).href;
  let names = bases.get(base);
  if (!names) {
    if (bases.size >= 4) bases.clear();
    names = new Map();
    bases.set(base, names);
  }
  return names;
}
export class NeteaseError extends Error {
  constructor(public readonly code: "disabled" | "invalid_input" | "not_found" | "upstream_unavailable" | "invalid_response") {
    super(code === "disabled" ? "网易云取词暂未开放" : code === "invalid_input" ? "请求参数无效" : code === "not_found" ? "这首歌曲没有可用歌词" : "歌词服务暂时不可用");
    this.name = "NeteaseError";
  }
}

function endpoint(config: NeteaseConfig, path: string, params: Record<string, string>): URL {
  if (config.enabled !== true) throw new NeteaseError("disabled");
  try {
    const base = new URL(config.baseUrl ?? "");
    if ((base.protocol !== "https:" && !(base.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(base.hostname))) || base.username || base.password || base.search || base.hash) throw new Error();
    base.pathname = `${base.pathname.replace(/\/+$/, "")}/`;
    const url = new URL(path, base);
    for (const [key, value] of Object.entries(params)) url.searchParams.set(key, value);
    return url;
  } catch {
    throw new NeteaseError("upstream_unavailable");
  }
}

async function getJson(config: NeteaseConfig, path: string, params: Record<string, string>, timeout: number): Promise<unknown> {
  const url = endpoint(config, path, params);
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      (async () => {
        const response = await (config.fetch ?? fetch)(url, { redirect: "error", signal: controller.signal });
        if (!response.ok || response.redirected || (response.status >= 300 && response.status < 400)) {
          await response.body?.cancel().catch(() => {});
          throw new NeteaseError("upstream_unavailable");
        }
        const declared = response.headers.get("content-length");
        if (declared && (!/^\d+$/.test(declared) || Number(declared) > maxBodyBytes)) {
          await response.body?.cancel().catch(() => {});
          throw new NeteaseError("invalid_response");
        }
        if (!response.body) throw new NeteaseError("invalid_response");
        const reader = response.body.getReader();
        const chunks: Uint8Array[] = [];
        let size = 0;
        try {
          while (true) {
            const { value, done } = await reader.read();
            if (done) break;
            size += value.byteLength;
            if (size > maxBodyBytes) {
              controller.abort();
              throw new NeteaseError("invalid_response");
            }
            chunks.push(value);
          }
        } finally {
          reader.releaseLock();
        }
        const bytes = new Uint8Array(size);
        let offset = 0;
        for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
        try {
          return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
        } catch {
          throw new NeteaseError("invalid_response");
        }
      })(),
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => { controller.abort(); reject(new NeteaseError("upstream_unavailable")); }, timeout);
      }),
    ]);
  } catch (error) {
    if (error instanceof NeteaseError) throw error;
    throw new NeteaseError("upstream_unavailable");
  } finally {
    if (timer) clearTimeout(timer);
  }
}

function plainLrc(raw: string): string {
  return raw.replace(/\r\n?/g, "\n").split("\n").map((line) => {
    let row = line.trim();
    if (/^\[\s*(?:ti|ar|al|by|offset|re|ve)\s*:[^\]]*\]\s*$/i.test(row)) return null;
    while (/^\[[0-9:.]*:[0-9:.]*\]/.test(row)) row = row.replace(/^\[[0-9:.]*:[0-9:.]*\]\s*/, "");
    return row.trimEnd();
  }).filter((line): line is string => line !== null).join("\n").trim();
}

export async function searchNeteaseLyrics(input: unknown, config: NeteaseConfig = {}) {
  const parsed = neteaseSearchInputSchema.safeParse(input);
  if (!parsed.success) throw new NeteaseError("invalid_input");
  const value = await getJson(config, "api/search/get", { s: parsed.data.q, type: "1", limit: "20", offset: "0" }, 10000);
  const result = upstreamSearchSchema.safeParse(value);
  if (!result.success) throw new NeteaseError("invalid_response");
  const songs = result.data.result.songs.slice(0, 20).flatMap((item) => {
    const song = upstreamSongSchema.safeParse(item);
    if (!song.success) return [];
    return [{
      id: String(song.data.id),
      name: song.data.name,
      artists: Array.from((song.data.artists ?? []).map((artist) => artist.name.trim()).filter(Boolean).join(" / ")).slice(0, 400).join(""),
      album: Array.from((song.data.album?.name ?? "").trim()).slice(0, 200).join(""),
      durationMilliseconds: song.data.duration ?? 0,
    }];
  });
  const reply = neteaseSearchResponseSchema.parse({ songs });
  const names = namesFor(config);
  if (names) {
    for (const song of reply.songs) {
      if (names.size >= 200 && !names.has(song.id)) names.clear();
      names.set(song.id, song.name);
    }
  }
  return reply;
}

export async function prepareNeteaseLyrics(input: unknown, config: NeteaseConfig = {}) {
  const parsed = neteasePrepareInputSchema.safeParse(input);
  if (!parsed.success) throw new NeteaseError("invalid_input");
  const value = await getJson(config, "api/song/lyric", { id: parsed.data.songId, lv: "-1", kv: "-1", tv: "-1" }, 15000);
  const result = upstreamLyricSchema.safeParse(value);
  if (!result.success) throw new NeteaseError("invalid_response");
  const rawLrc = (result.data.lrc?.lyric ?? "").trim();
  const rawTranslationLrc = (result.data.tlyric?.lyric ?? "").trim();
  if (countChars(rawLrc) > maxLyricChars || countChars(rawTranslationLrc) > maxLyricChars) throw new NeteaseError("invalid_response");
  const prepared = { song: { name: namesFor(config)?.get(parsed.data.songId) ?? "" }, lyrics: plainLrc(rawLrc), translationLyrics: plainLrc(rawTranslationLrc), rawLrc, rawTranslationLrc };
  if (![prepared.rawLrc, prepared.rawTranslationLrc, prepared.lyrics, prepared.translationLyrics].some((text) => text.trim())) throw new NeteaseError("not_found");
  return neteasePreparedLyricsSchema.parse(prepared);
}

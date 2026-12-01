import { z } from "zod";
import { getDirectMusicCapabilities, musicBoundVersions as boundVersions, musicModelCapabilitiesSchema, musicOperations, musicProfiles as profiles, type MusicModelCapabilities, type MusicOperation } from "@coda/music";
import type { IdentitySession } from "@coda/identity/types";
import type { MediaModel } from "@coda/media/types";
import { getPublicMusicConfig } from "./config";

const actionSchema = z.object({
  action: z.string(), model: z.string(), enabled: z.boolean(), source_kinds: z.array(z.string()),
  params: z.array(z.object({ name: z.string(), only_routes: z.array(z.string()) })),
  versions: z.array(z.object({ id: z.string(), price: z.string().nullable() })),
  price: z.string().nullable(),
});
const catalogSchema = z.object({
  actions: z.array(actionSchema),
  routes: z.array(z.object({ id: z.string() })),
  models: z.array(z.object({ id: z.string(), actions: z.array(z.string()), price: z.string().nullable() })),
  source_upload: z.object({ service_enabled: z.boolean(), max_bytes: z.number(), max_duration_seconds: z.number(), allowed_mime_types: z.array(z.string()), retention_seconds: z.number(), max_concurrent_uploads: z.number() }).optional(),
});
const settingsSchema = z.object({
  features: z.record(z.string(), z.unknown()),
  public: z.object({ sifeng: z.unknown().optional(), ops: z.record(z.string(), z.object({
    model: z.string().nullable().optional(), versions: z.array(z.string()).optional(),
    versionConfigs: z.array(z.object({ id: z.string(), label: z.string().optional(), model: z.string().nullable().optional(), enabled: z.boolean() })).optional(),
    routePreference: z.string().nullable().optional(), defaultVersion: z.string().nullable().optional(),
  })).optional() }).passthrough(),
});
type Catalog = z.infer<typeof catalogSchema>;
type Settings = z.infer<typeof settingsSchema>;
export type MusicCatalogSnapshot = { catalog: Catalog; settings: Settings; status: { configured: boolean; connected: boolean; expiresAt?: number } } | null;
type Partner = {
  configured(session: Pick<IdentitySession, "profile">): boolean;
  status(session: IdentitySession): Promise<{ configured: boolean; connected: boolean; expiresAt?: number }>;
  publicRequest(session: IdentitySession, path: string): Promise<Response>;
};

const unversioned = new Set(["lyrics", "boost_style", "vocal_separation", "stem_separation", "stem_extract", "speech"]);
const workOperations = new Set<MusicOperation>(["extend", "cover", "add_vocals", "add_instrumental", "replace_section", "vocal_separation", "stem_separation", "stem_extract", "mashup"]);
const paramNames: Record<string, string> = { custom_mode: "mode", tags: "style", start_s: "infillStartS", end_s: "infillEndS" };
const camel = (name: string) => paramNames[name] ?? name.replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase());
const priced = (price: string | null | undefined) => typeof price === "string" && /^(?:\d+)(?:\.\d{1,6})?$/.test(price);

async function readPublic<T>(partner: Partner, session: IdentitySession, path: string, schema: z.ZodType<T>): Promise<T> {
  const response = await partner.publicRequest(session, path);
  if (!response.ok) throw Object.assign(new Error("音乐目录暂时不可用"), { status: 503 });
  let value: unknown;
  try { value = await response.json(); } catch { throw Object.assign(new Error("音乐目录响应无效"), { status: 502 }); }
  const parsed = schema.safeParse(value);
  if (!parsed.success) throw Object.assign(new Error("音乐目录响应无效"), { status: 502 });
  return parsed.data;
}

function uploadAvailable(catalog: Catalog, settings: Settings) {
  const c = catalog.source_upload;
  return settings.features.source_upload === true && !!c && c.service_enabled && Number.isSafeInteger(c.max_bytes) && c.max_bytes > 0 && c.max_bytes <= 20 * 1024 * 1024 && Number.isSafeInteger(c.max_duration_seconds) && c.max_duration_seconds > 0 && c.max_duration_seconds <= 600 && Number.isSafeInteger(c.retention_seconds) && c.retention_seconds > 0 && Number.isSafeInteger(c.max_concurrent_uploads) && c.max_concurrent_uploads > 0 && c.allowed_mime_types.some(m => typeof m === "string" && m.startsWith("audio/"));
}

function candidates(catalog: Catalog, settings: Settings, modelId: string, op: MusicOperation, declaration?: MusicModelCapabilities) {
  const action = catalog.actions.find(a => a.action === op && a.enabled);
  const model = catalog.models.find(m => m.id === modelId && m.actions.includes(op) && priced(m.price));
  if (!action || !model || settings.features[op] !== true) return [];
  const config = settings.public.ops?.[op];
  const selected = config?.model || action.model;
  if (unversioned.has(op)) return selected === modelId && priced(modelId === action.model ? action.price : model.price) ? [{ action, config, variant: undefined }] : [];
  const versions = config?.versionConfigs?.length
    ? config.versionConfigs.filter(v => v.enabled).map(v => ({ id: v.id, label: v.label || v.id, model: v.model || selected }))
    : (config?.versions ?? []).filter(id => id.trim() === id && id.length > 0).map(id => ({ id, label: id, model: selected }));
  return versions.flatMap(v => {
    const profile = profiles[modelId];
    const declaredVersion = declaration?.variants
      ? declaration.variants.find(variant => variant.id === v.id)?.version
      : declaration?.version === v.id ? declaration.version : undefined;
    const version = profile ? (profile.modelBound ? undefined : v.id) : declaredVersion;
    const upstreamVersion = action.versions.find(a => a.id === (version ?? v.id));
    const validString = (value: string) => value.length > 0 && value === value.trim() && !/[\u0000-\u001f\u007f]/.test(value);
    if (!validString(v.id) || !validString(v.label) || v.model !== modelId || (!profile && (!version || !upstreamVersion)) || (boundVersions[modelId] && upstreamVersion && v.id !== boundVersions[modelId]) || !priced(v.model === action.model && upstreamVersion ? upstreamVersion.price : model.price)) return [];
    return [{ action, config, variant: { id: v.id, label: v.label, ...(version && upstreamVersion ? { version } : {}) } }];
  });
}

export function createMusicCatalog(partner: Partner) {
  async function upstream(session: IdentitySession) {
    const [catalog, settings] = await Promise.all([
      readPublic(partner, session, "/api/partner/coda/v1/catalog", catalogSchema),
      readPublic(partner, session, "/api/partner/coda/v1/settings/public", settingsSchema),
    ]);
    return { catalog, settings };
  }
  function projectModels(existing: MediaModel[], catalog: Catalog, settings: Settings, status: { connected: boolean }): MediaModel[] {
      const upload = status.connected && uploadAvailable(catalog, settings);
      return existing.flatMap(model => {
        if (model.protocol !== "newApiMusicAsync") return [model];
        const profile = profiles[model.modelId];
        const declaration = model.music;
        if (!profile && !declaration) return [];
        const operations = profile ? [profile.op] : declaration!.operations;
        const matches = operations.flatMap(op => candidates(catalog, settings, model.modelId, op, declaration).map(item => ({ op, ...item })));
        if (!matches.length) return [];
        const variantMatches = matches.filter(m => m.variant);
        const variants = variantMatches.flatMap(m => {
          const variant = m.variant!;
          const matching = variantMatches.filter(other => other.variant!.id === variant.id);
          if (matching.some(other => other.variant!.version !== variant.version || other.variant!.label !== variant.label)) return [];
          if (matches.some(other => other.op !== m.op && !matching.some(item => item.op === other.op))) return [];
          return [variant];
        }).filter((variant, index, all) => all.findIndex(item => item.id === variant.id) === index);
        if (variantMatches.length && !variants.length) return [];
        const defaultVariantId = variants.find(variant => variant.id === matches[0]?.config?.defaultVersion)?.id ?? variants[0]?.id;
        const sourceKinds = matches.map(m => m.action.source_kinds);
        const routes = matches.map(m => m.config?.routePreference).map(route => route && catalog.routes.some(r => r.id === route) ? route : undefined);
        if (new Set(routes.map(route => route ?? "")).size > 1) return [];
        const routePreference = routes[0];
        const limited = new Set(matches.flatMap(m => m.action.params.filter(p => p.only_routes.length > 0 && (!routePreference || !p.only_routes.includes(routePreference))).map(p => camel(p.name))));
        const params = (profile?.params ?? declaration!.supportedParams).filter(p => !limited.has(p) && (!declaration || declaration.supportedParams.includes(p)));
        const permittedOps = matches.map(m => m.op).filter((op, i, all) => all.indexOf(op) === i && musicOperations.some(o => o.op === op));
        const bounds = permittedOps.map(op => profile?.maxSources !== undefined ? [0, profile.maxSources] : op === "mashup" ? [2, 2] : op === "inspire" ? [1, 4] : ["generate", "lyrics", "boost_style", "sounds", "speech"].includes(op) ? [0, 0] : [1, 1]);
        const min = Math.max(...bounds.map(b => b[0]!));
        const max = Math.min(...bounds.map(b => b[1]!));
        if (min > max) return [];
        const capability = musicModelCapabilitiesSchema.safeParse({
          ...(declaration ?? {}), modelId: model.modelId, modelFamily: profile?.family ?? declaration!.modelFamily,
          operations: permittedOps, supportedParams: params,
          sources: { min, max, upload: max > 0 && upload && sourceKinds.every(k => k.includes("upload")) && (profile ? true : declaration!.sources.upload), work: max > 0 && status.connected && permittedOps.every(op => workOperations.has(op)) && (profile ? true : declaration!.sources.work) },
          ...(profile?.durationMax ? { durationMax: profile.durationMax, durationInteger: true } : {}),
          ...(profile?.customOnly ? { customOnly: true } : {}), ...(profile?.instrumentalOnly ? { instrumentalOnly: true } : {}),
          ...(profile?.simpleMode !== undefined ? { simpleMode: profile.simpleMode } : {}),
          ...(profile?.promptMax ? { promptMax: profile.promptMax } : {}),
          ...(profile?.titleMax ? { titleMax: profile.titleMax } : {}),
          ...(profile?.continueAt ? { continueAt: profile.continueAt } : {}),
          ...(profile?.soundKeys ? { soundKeys: params.includes("soundKey") ? profile.soundKeys : [] } : {}),
          ...(profile?.grabLyrics !== undefined ? { grabLyrics: profile.grabLyrics && params.includes("grabLyrics") } : {}),
          ...(routePreference ? { routePreference } : { routePreference: undefined }),
          version: undefined,
          variants: variants.length ? variants : undefined, defaultVariantId,
        });
        return capability.success ? [{ ...model, music: capability.data as MusicModelCapabilities }] : [];
      });
  }
  async function read(session: IdentitySession): Promise<MusicCatalogSnapshot> {
    if (!partner.configured(session)) return null;
    const [{ catalog, settings }, status] = await Promise.all([upstream(session), partner.status(session)]);
    return { catalog, settings, status };
  }
  function directModels(existing: MediaModel[]): MediaModel[] {
    return existing.flatMap(model => {
      if (model.protocol !== "newApiMusicAsync") return [model];
      const music = model.music ?? getDirectMusicCapabilities(model.modelId);
      return music ? [{ ...model, music: { ...music, sources: { ...music.sources, upload: false, work: false } } }] : [];
    });
  }
  function project(existing: MediaModel[], snapshot: MusicCatalogSnapshot) {
    if (!snapshot) return {
      models: directModels(existing),
      config: getPublicMusicConfig(),
    };
    const { catalog, settings, status } = snapshot;
    const models = projectModels(existing, catalog, settings, status);
    const music = models.flatMap(model => model.music ? [model.music] : []);
    const sourceUpload = status.connected && uploadAvailable(catalog, settings) && music.some(model => model.sources.upload);
    const workSources = status.connected && music.some(model => model.sources.work);
    const setting = settings.public.sifeng;
    const enabled = setting === true || (typeof setting === "object" && setting !== null && "enabled" in setting && setting.enabled === true);
    const sifeng = process.env.CODA_SIFENG_ENABLED === "1" && (setting === undefined ? true : enabled);
    const cover = music.some(a => a.operations.includes("generate") && !a.instrumentalOnly && music.some(b => b.operations.includes("cover") && b.modelFamily === a.modelFamily && !b.instrumentalOnly && !b.customOnly && b.sources.upload));
    return { models, config: { sifeng, neteaseLyrics: sifeng && Boolean(process.env.CODA_NETEASE_API_BASE?.trim()), bilibiliAudio: process.env.CODA_BILIBILI_ENABLED === "1" && sifeng && sourceUpload && cover, sourceUpload, workSources } };
  }
  return {
    read, project,
    async models(session: IdentitySession, existing: MediaModel[]): Promise<MediaModel[]> {
      return project(existing, await read(session)).models;
    },
    async config(session: IdentitySession, existingModels: MediaModel[] = []) {
      return project(existingModels, await read(session)).config;
    },
  };
}

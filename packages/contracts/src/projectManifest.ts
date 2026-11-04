export type ProjectOrigin = "cloud" | "desktop";
export type TenantId = "coda" | "siteA" | "siteB";
export type SiteId = TenantId;
export type AssetKind = "input" | "generated" | "export";
export type ManifestAsset = {
  id: string;
  path: string;
  name: string;
  mimeType: string;
  size: number;
  kind: AssetKind;
  clientRef?: string;
  // state 为 pending 时表示只登记了清单占位；complete 为 true 表示字节已下载并通过大小核对。
  // 缺省 state 按 ready 处理（旧清单兼容）；pending 且未 complete 的文件不能被认领为云端素材。
  state?: "ready" | "pending";
  complete?: boolean;
  // 最近一次本机下载实例，用于核对和清理对应凭据；不是授权或防篡改签名。
  transferId?: string;
};
export type ProjectManifest = {
  formatVersion: 1;
  projectId: string;
  origin: ProjectOrigin;
  // siteId/userId 只用于错站提示，不构成授权；离线新建的桌面工程在首次联网绑定前为 null。
  siteId: TenantId | null;
  userId: string | null;
  canvas: string;
  assets: ManifestAsset[];
};

// 与云端素材归一化后的 MIME 对应；不支持的类型不能进入本地副本。
const mediaExtensions: Record<string, string> = {
  "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif",
  "image/avif": "avif", "image/bmp": "bmp", "image/tiff": "tiff",
  "video/mp4": "mp4", "video/webm": "webm", "video/quicktime": "mov", "video/ogg": "ogv",
  "audio/mpeg": "mp3", "audio/wav": "wav", "audio/webm": "webm", "audio/ogg": "ogg",
  "audio/flac": "flac", "audio/aac": "aac", "audio/mp4": "m4a", "audio/opus": "opus", "audio/pcm": "pcm",
};

// 与云端 z.uuid() 一致：version 1–8、variant [89ab]，另接受 Nil 与全 f 两个特例。
const uuidPattern = /^([0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}|00000000-0000-0000-0000-000000000000|ffffffff-ffff-ffff-ffff-ffffffffffff)$/i;
const assetKinds = new Set(["input", "generated", "export"]);

export function assetExtension(mimeType: string) {
  const extension = mediaExtensions[mimeType];
  if (!extension) throw new Error(`不支持的素材类型：${mimeType}`);
  return extension;
}

export function assetPath(id: string, mimeType: string, kind: AssetKind = "input") {
  return `${kind === "generated" ? "assets/generated" : "assets"}/${id}.${assetExtension(mimeType)}`;
}

function fail(message: string): never {
  throw new Error(message);
}

// 严格对象：未知字段直接拒绝，不做静默裁剪或补默认值。
function strictRecord(value: unknown, keys: readonly string[], label: string, message: string) {
  if (!value || typeof value !== "object" || Array.isArray(value)) fail(message);
  const record = value as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (!keys.includes(key)) fail(`项目清单的${label} 包含未知字段：${key}`);
  }
  return record;
}

// 只接受工作区内的相对路径：绝对路径、盘符、反斜杠、`.`/`..`、空段与控制字符都视为非法。
function assertRelativePath(value: string, field: string) {
  if (!value || value.length > 1024 || value.startsWith("/") || value.includes("\\") || /^[a-z]:/i.test(value) || /[\u0000-\u001f\u007f]/.test(value)) {
    fail(`项目清单的${field}必须是工作区内的相对路径`);
  }
  if (value.split("/").some(part => !part || part === "." || part === ".." || /[<>:"|?*]/.test(part))) {
    fail(`项目清单的${field}包含非法路径段`);
  }
}

function assertAsset(value: unknown, index: number): ManifestAsset {
  const label = `素材 ${index + 1}`;
  const asset = strictRecord(value, ["id", "path", "name", "mimeType", "size", "kind", "clientRef", "state", "complete", "transferId"], label, `项目清单的${label} 结构无效`);
  if (typeof asset.id !== "string" || !uuidPattern.test(asset.id)) fail(`项目清单的${label} 标识无效`);
  if (typeof asset.path !== "string" || !asset.path) fail(`项目清单的${label} 路径无效`);
  assertRelativePath(asset.path, `${label} 的 path`);
  if (!asset.path.startsWith("assets/")) fail(`项目清单的${label} 必须位于 assets 目录`);
  if (typeof asset.name !== "string" || !asset.name || asset.name.length > 255 || /[\\/\u0000-\u001f\u007f]/.test(asset.name)) {
    fail(`项目清单的${label} 名称无效`);
  }
  if (typeof asset.kind !== "string" || !assetKinds.has(asset.kind)) fail(`项目清单的${label} 分类无效`);
  if (typeof asset.mimeType !== "string" || asset.path !== assetPath(asset.id, asset.mimeType, asset.kind as AssetKind)) {
    fail(`项目清单的${label} 类型、分类或路径不受支持`);
  }
  if (typeof asset.size !== "number" || !Number.isSafeInteger(asset.size) || asset.size < 0) fail(`项目清单的${label} 大小无效`);
  if (asset.clientRef !== undefined && (typeof asset.clientRef !== "string" || !uuidPattern.test(asset.clientRef))) {
    fail(`项目清单的${label} 引用标识无效`);
  }
  if (asset.state !== undefined && asset.state !== "ready" && asset.state !== "pending") fail(`项目清单的${label} 同步状态无效`);
  if (asset.complete !== undefined && typeof asset.complete !== "boolean") fail(`项目清单的${label} 完成标记无效`);
  if (asset.transferId !== undefined && (typeof asset.transferId !== "string" || !uuidPattern.test(asset.transferId))) {
    fail(`项目清单的${label} 下载实例无效`);
  }
  return {
    id: asset.id, path: asset.path, name: asset.name, mimeType: asset.mimeType, size: asset.size,
    kind: asset.kind as AssetKind,
    ...(asset.clientRef === undefined ? {} : { clientRef: asset.clientRef as string }),
    ...(asset.state === undefined ? {} : { state: asset.state as "ready" | "pending" }),
    ...(asset.complete === undefined ? {} : { complete: asset.complete as boolean }),
    ...(asset.transferId === undefined ? {} : { transferId: asset.transferId as string }),
  };
}

// 严格解析：未知字段、非法路径、逃逸、重复标识和非受支持素材都直接拒绝，不做静默修正。
export function parseProjectManifest(value: unknown): ProjectManifest {
  const manifest = strictRecord(value, ["formatVersion", "projectId", "origin", "siteId", "userId", "canvas", "assets"], "根结构", "项目清单结构无效");
  if (manifest.formatVersion !== 1) fail("项目清单版本不受支持");
  if (typeof manifest.projectId !== "string" || !uuidPattern.test(manifest.projectId)) fail("项目清单的工程标识无效");
  if (manifest.origin !== "cloud" && manifest.origin !== "desktop") fail("项目清单的工程来源无效");
  if (manifest.siteId !== null && manifest.siteId !== "coda" && manifest.siteId !== "siteA" && manifest.siteId !== "siteB") fail("项目清单的站点标识无效");
  if (manifest.userId !== null && (typeof manifest.userId !== "string" || !uuidPattern.test(manifest.userId))) {
    fail("项目清单的用户标识无效");
  }
  // siteId/userId 必须同时为空（仅离线桌面工程）或同时有效；半绑定属于损坏，不能等首次绑定才报“其他账号”。
  if ((manifest.siteId === null) !== (manifest.userId === null)) fail("项目清单的站点与用户绑定不完整");
  if (typeof manifest.canvas !== "string") fail("项目清单的工作台路径无效");
  assertRelativePath(manifest.canvas, "canvas");
  if (!Array.isArray(manifest.assets)) fail("项目清单的素材列表无效");
  const assets = manifest.assets.map(assertAsset);
  if (new Set(assets.map(asset => asset.id)).size !== assets.length) fail("项目清单包含重复的素材标识");
  if (new Set(assets.map(asset => asset.path)).size !== assets.length) fail("项目清单包含重复的素材路径");
  return {
    formatVersion: 1,
    projectId: manifest.projectId,
    origin: manifest.origin,
    siteId: manifest.siteId as TenantId | null,
    userId: manifest.userId as string | null,
    canvas: manifest.canvas,
    assets,
  };
}

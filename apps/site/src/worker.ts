// 官网 Worker：静态页面交给 Assets，只处理两个动态路径，安装包信息一律现读 R2 桶 coda-updates，不写死版本号。
//   GET /api/latest              → 各平台最新安装包的版本、大小与下载地址
//   GET /download/<平台>          → 302 到 dl.codabot.app 上该平台的最新安装包
// 版本来源与 apps/desktop/shell/scripts/releaseShared.ts 的平台表一致：桌面平台读 stable-*-update.json，
// Android 没有更新清单，按 coda-<版本>-android-arm64.apk 的文件名取最高版本。

// ACT: 只声明用到的 R2 与 Assets 接口，避免为一个文件引入 600 KB 的生成类型；用到更多接口时改用 `wrangler types`。
interface R2Object { key: string; size: number; uploaded: Date }
interface R2ObjectBody extends R2Object { text(): Promise<string> }
interface R2Objects { objects: R2Object[]; truncated: boolean; cursor?: string }
interface R2Bucket {
  get(key: string): Promise<R2ObjectBody | null>;
  head(key: string): Promise<R2Object | null>;
  list(options: { prefix: string; cursor?: string }): Promise<R2Objects>;
}
interface Env { UPDATES: R2Bucket; ASSETS: { fetch(request: Request): Promise<Response> } }

type PlatformId = "macArm64" | "windowsX64" | "linuxX64" | "androidArm64";
type LinuxPackageFormat = "deb" | "rpm" | "flatpak";
type Installer = { version: string; size: number; uploaded: string; file: string; url: string; formats?: Partial<Record<LinuxPackageFormat, Installer>> };
const linuxPackageFormats: LinuxPackageFormat[] = ["deb", "rpm", "flatpak"];

const prefix = "desktop/";
const publicBase = "https://dl.codabot.app/desktop/";
const versionPattern = /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/;
const platforms: Record<PlatformId, { manifest?: string; installer: (version: string) => string }> = {
  macArm64: { manifest: "stable-macos-arm64-update.json", installer: () => "macos-arm64-CodaBot.dmg" },
  windowsX64: { manifest: "stable-win-x64-update.json", installer: v => `coda-${v}-Setup.exe` },
  linuxX64: { manifest: "stable-linux-x64-update.json", installer: v => `coda-${v}-linux-x64.deb` },
  androidArm64: { installer: v => `coda-${v}-android-arm64.apk` },
};
const androidPattern = /^desktop\/coda-(.+)-android-arm64\.apk$/;

// 与发布脚本相同的排序：dev 视为 0，dev < alpha < beta < rc < 正式版。
function compareVersions(a: string, b: string): number {
  const parse = (version: string) => {
    const [core = "", pre] = version.replace("-dev.", "-0.").split("-");
    return { core: core.split(".").map(Number), pre: pre?.split(".") };
  };
  const left = parse(a);
  const right = parse(b);
  for (let i = 0; i < 3; i += 1) {
    const diff = (left.core[i] ?? 0) - (right.core[i] ?? 0);
    if (diff) return diff;
  }
  if (!left.pre || !right.pre) return left.pre ? -1 : right.pre ? 1 : 0;
  const rank = (part: string) => (/^\d+$/.test(part) ? [0, Number(part)] : [1, part]) as [number, number | string];
  const [lk, lv] = rank(left.pre[0]!);
  const [rk, rv] = rank(right.pre[0]!);
  if (lk !== rk) return lk - rk;
  if (lv !== rv) return lv < rv ? -1 : 1;
  return Number(left.pre[1] ?? 0) - Number(right.pre[1] ?? 0);
}

async function manifestVersion(bucket: R2Bucket, name: string): Promise<string | undefined> {
  const object = await bucket.get(prefix + name);
  if (!object) return undefined;
  const version = (JSON.parse(await object.text()) as { version?: unknown }).version;
  return typeof version === "string" && versionPattern.test(version) ? version : undefined;
}

async function latestAndroid(bucket: R2Bucket): Promise<string | undefined> {
  let latest: string | undefined;
  let cursor: string | undefined;
  do {
    const page = await bucket.list({ prefix: `${prefix}coda-`, cursor });
    for (const { key } of page.objects) {
      const version = androidPattern.exec(key)?.[1];
      if (version && versionPattern.test(version) && (!latest || compareVersions(version, latest) > 0)) latest = version;
    }
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
  return latest;
}

// 清单里的版本对应的安装包必须真的在桶里：清单先于安装包消失或文件名规则变化时，宁可不给按钮也不给坏链接。
async function installer(bucket: R2Bucket, id: PlatformId, format: LinuxPackageFormat = "deb"): Promise<Installer | undefined> {
  const platform = platforms[id];
  const version = platform.manifest ? await manifestVersion(bucket, platform.manifest) : await latestAndroid(bucket);
  if (!version) return undefined;
  const file = id === "linuxX64" ? `coda-${version}-linux-x64.${format}` : platform.installer(version);
  const object = await bucket.head(prefix + file);
  if (!object) return undefined;
  return { version, size: object.size, uploaded: object.uploaded.toISOString(), file, url: publicBase + file };
}

async function latest(bucket: R2Bucket): Promise<Partial<Record<PlatformId, Installer>>> {
  const ids = Object.keys(platforms) as PlatformId[];
  const found = await Promise.all(ids.map(id => installer(bucket, id)));
  const linux = found[ids.indexOf("linuxX64")];
  if (linux) {
    const formats = await Promise.all(linuxPackageFormats.map(async format => {
      if (format === "deb") return [format, { ...linux }] as const;
      const file = `coda-${linux.version}-linux-x64.${format}`;
      const object = await bucket.head(prefix + file);
      return object ? [format, { version: linux.version, size: object.size, uploaded: object.uploaded.toISOString(), file, url: publicBase + file }] as const : undefined;
    }));
    linux.formats = Object.fromEntries(formats.filter(format => format !== undefined));
  }
  return Object.fromEntries(ids.flatMap((id, i) => (found[i] ? [[id, found[i]]] : [])));
}

function json(status: number, body: unknown, maxAge = 0): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": maxAge ? `public, max-age=${maxAge}` : "no-store" },
  });
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const { pathname, searchParams } = new URL(request.url);
    if (pathname !== "/api/latest" && !pathname.startsWith("/download/")) return env.ASSETS.fetch(request);
    if (request.method !== "GET" && request.method !== "HEAD") return json(405, { message: "只支持 GET" });
    try {
      if (pathname === "/api/latest") return json(200, { platforms: await latest(env.UPDATES) }, 60);
      const id = pathname.slice("/download/".length) as PlatformId;
      if (!(id in platforms)) return json(404, { message: "没有这个平台的安装包" });
      const format = searchParams.get("format");
      if (format !== null && (id !== "linuxX64" || !linuxPackageFormats.includes(format as LinuxPackageFormat))) {
        return json(400, { message: "不支持的安装包格式" });
      }
      const found = await installer(env.UPDATES, id, (format ?? "deb") as LinuxPackageFormat);
      if (!found) return json(404, { message: "这个平台暂时没有可下载的安装包" });
      return new Response(null, { status: 302, headers: { Location: found.url, "Cache-Control": "no-store" } });
    } catch (error) {
      console.error("读取 R2 安装包信息失败", error);
      return json(503, { message: "服务暂时不可用，请稍后再试" });
    }
  },
};

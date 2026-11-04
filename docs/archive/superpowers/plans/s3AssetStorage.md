# S3 云端素材存储实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 cloud 素材字节从服务器本地目录迁移到 S3 兼容私有 Bucket，保留现有上传、预览、下载和生成存储流程，并严格执行首版大小、配额和恢复限制。

**Architecture:** SQLite 继续保存用户、项目、素材、配额和任务元数据，`apps/desktop/server` 新增唯一的 S3 对象操作入口。上传始终经过工具服务端，预览与模型引用使用 10 分钟签名地址，下载由服务端从 S3 转发以保留文件名和 Range 行为；旧本地文件只有在校验 S3 内容一致后才可删除。

**Tech Stack:** Bun 1.3.14、TypeScript、Express 5、Zod、bun:sqlite、Bun 原生 `S3Client`、Vue 3、现有 `@coda/file`。

**Spec:** `docs/videoSaasArchitecture.md` 第 8–15 节；`docs/siteApiWhitepaper.md` 第 6、10、14 节。两份文档都要阅读，本计划只实施其中的 S3 子项目。

**Plan series:** 第一阶段为本计划；后续分别编写单站点身份/权益/模型协议、工程来源与跨端接手、旧模型路径清理与 Agent 统一、全端收尾验收计划。每个子项目独立评审和执行，不在本计划提前实现。

## Global Constraints

- 使用仓库指定的 Bun 1.3.14，优先使用已确认存在的原生 `S3Client`，不新增 S3 SDK、测试框架或产品依赖。
- 所有新文件和目录使用 lowerCamelCase；服务端一接口一文件，路由文件变化后在 `apps/desktop/server` 执行 `bun run routes`，不手改 `cloudRouter.ts`。
- 不创建 `.test.ts`、`.spec.ts`、`check*.ts`、临时自检脚本、mock 或 fixture；验证使用类型检查、标准构建、隔离真实 S3、真实 HTTP 和浏览器操作。
- 只修改 cloud 素材及其直接调用方，桌面本地文件、本地媒体上限和本地生成路径不改变。
- S3 Bucket 必须私有，对象键固定为 `users/<userId>/projects/<projectId>/assets/<assetId>`；原始文件名不得进入对象键。私有性不依赖对象 ACL，代码不设置对象级 ACL。主要目标 Cloudflare R2 使用默认私有 Bucket 与限定 Bucket 的 `Object Read & Write` API Token；AWS 兼容服务的 Bucket Policy 需允许限定 `users/` 前缀的 `s3:ListBucket`，否则 AWS 对不存在的键返回 403。
- 每用户总量默认 `1073741824` 字节（1 GiB）；图片 `20971520` 字节（20 MB），音频和视频 `209715200` 字节（200 MB）；每用户最多 10000 条素材、1000 个活动工程、3 个并发上传。另有进程级 3 个活动上传上限，与每用户 3 个并存，满载返回 429。
- 上传必须经过 `/api/cloud/assets/upload`，同时检查声明长度和实际字节数；不做浏览器或桌面直传 S3，不新增直传创建/完成接口。
- 预览和模型引用签名有效期为 600 秒；未完成上传 24 小时后清理，已完成素材不自动过期。
- `reserved`、清理失败和 `deleting` 记录继续占用配额；只有对象清理成功且数据库记录删除后才释放。
- 旧本地文件必须先迁移并核对 SHA-256；只有本地大小等于记录、远端大小不等于记录时才允许覆盖，其他哈希冲突保留两端并阻止启动，交由人工判定。
- 所有验证使用隔离数据目录和隔离 Bucket，不读取或修改生产数据；真实付费模型调用只有在用户明确授权后才能执行。
- 每个任务只提交该任务文件，不推送远端；推送需要用户另行明确要求。

## Review Focus

- **伪造声明长度或实际超限上传**：必须在 Task 2 的真实 HTTP 验收中证明上传被中止、对象被清理且不会变成 `ready`。
- **同大小但内容不同的迁移文件**：两端大小都等于记录大小时必须阻止启动并保留两端；只有本地大小等于记录、远端大小不符时才能用本地覆盖并复核。远端大小无法确定（缺少 `content-length`、403 或 5xx）时不得进入覆盖分支。
- **跨用户读取或删除素材**：必须在 Task 1 的双账号验收中返回 404，且不返回签名地址或对象内容。
- **S3 删除或写入失败**：必须在 Task 1、Task 2 的故障验收中证明记录和配额不提前释放，服务恢复后能够继续清理。
- **伪造 MIME 或不可识别内容**：必须在 Task 2 验收中返回 415，不能把 HTML、脚本或伪装的视频变成可预览素材。

## File Structure

- Create `apps/lite/server/src/utils/cloud/limits.ts`：集中声明首版限制与媒体类型判断。
- Create `apps/lite/server/src/utils/cloud/objectStorage.ts`：唯一的 S3 配置、对象键、写入、读取、签名、流式写入和删除入口。
- Rewrite `apps/lite/server/src/utils/cloud/assets.ts`：保留项目归属和配额逻辑，改为协调数据库状态与 S3 对象，不再把云端字节写入本地目录。
- Modify `packages/media/src/assets.ts`：允许宿主为单次生成指定输出上限，默认保持现有 100 MB 行为。
- Modify `packages/media/src/generation.ts`：把宿主输出上限传入结果解码，不改变其他调用方。
- Modify `apps/lite/server/src/utils/cloud/media.ts`：为云端生成传入当前媒体类型上限。
- Modify `apps/lite/server/src/utils/cloud/index.ts`：装配 S3、限制启动顺序并接入迁移与恢复。
- Modify `apps/desktop/server/src/routes/cloud/assets/read.ts`：预览签名重定向，下载保留文件名和 Range。
- Modify `apps/desktop/server/src/routes/cloud/assets/upload.ts`：从缓冲上传改为限量流式上传。
- Modify `apps/desktop/server/src/app.ts`：删除 cloud 上传的 100 MB 缓冲中间件，保留其他请求解析。
- Modify `apps/lite/web/src/api.ts`：按媒体类型限制文件，并区分预览和下载地址。
- Modify `apps/lite/web/src/assetsPanel.vue`：下载链接使用显式下载地址。
- Modify `apps/desktop/server/src/cloudRouter.ts`：只由 `bun run routes` 生成。
- Modify `AGENTS.md`、`README.md`、`docs/development.md`、`docs/moduleBoundaries.md`、`docs/cloudRuntime.md`、`docs/videoSaasArchitecture.md`：实现完成后同步真实边界和验证范围。

---

### Task 1: S3 对象适配、旧素材迁移与现有读取链路

**Files:**
- Create: `apps/lite/server/src/utils/cloud/limits.ts`
- Create: `apps/lite/server/src/utils/cloud/objectStorage.ts`
- Modify: `packages/media/src/assets.ts`
- Modify: `packages/media/src/generation.ts`
- Modify: `apps/lite/server/src/utils/cloud/assets.ts`
- Modify: `apps/lite/server/src/utils/cloud/media.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Modify: `apps/desktop/server/src/routes/cloud/assets/read.ts`
- Modify: `apps/lite/web/src/api.ts`
- Modify: `apps/lite/web/src/assetsPanel.vue`

**Interfaces:**
- Consumes: 当前 `CloudDatabase`、`createCloudProjects`、`CloudAsset`、`MediaStorage`、Bun 原生 `S3Client`。
- Produces: `cloudAssetLimits`、`createCloudObjects()`，以及 `createCloudAssets(database, projects, objects, quotaBytes, isBusy)`。Task 2 复用 `objects.writer()`、`objects.stat()`、`objects.remove()` 和素材预留/清理函数。

- [x] **Step 1: 建立唯一的首版限制入口**

创建 `apps/lite/server/src/utils/cloud/limits.ts`，不得在各路由和组件重复写数值：

```ts
import type { MediaType } from "@coda/media/types";

export const cloudAssetLimits = {
  defaultQuotaBytes: 1024 * 1024 * 1024,
  bytesByType: {
    image: 20 * 1024 * 1024,
    video: 200 * 1024 * 1024,
    audio: 200 * 1024 * 1024,
  } satisfies Record<MediaType, number>,
  maxAssetsPerUser: 10000,
  maxUploadsPerUser: 3,
  signedUrlSeconds: 600,
  unfinishedUploadMs: 24 * 60 * 60 * 1000,
};

export function mediaTypeFromMime(mimeType: string): MediaType {
  const type = mimeType.split("/", 1)[0];
  if (type === "image" || type === "video" || type === "audio") return type;
  throw Object.assign(new Error("只支持图片、视频和音频素材"), { status: 415 });
}
```

- [x] **Step 2: 实现 S3 配置和对象操作入口**

创建 `apps/lite/server/src/utils/cloud/objectStorage.ts`。配置必须来自 `CODA_S3_ENDPOINT`、`CODA_S3_BUCKET`、`CODA_S3_ACCESS_KEY_ID`、`CODA_S3_SECRET_ACCESS_KEY`；可选 `CODA_S3_REGION`、`CODA_S3_SESSION_TOKEN`、`CODA_S3_VIRTUAL_HOSTED_STYLE=1`。缺失配置直接阻止 cloud 启动，不打印密钥，不回退本地目录。

核心实现保持下列结构和公开函数签名：

```ts
import type { CloudAsset } from "@/utils/cloud/types";
import { cloudAssetLimits } from "@/utils/cloud/limits";

export function createCloudObjects(env = process.env) {
  function required(name: string) {
    const value = env[name]?.trim();
    if (!value) throw new Error(`缺少配置 ${name}`);
    return value;
  }

  const endpoint = new URL(required("CODA_S3_ENDPOINT"));
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(endpoint.hostname);
  if (endpoint.username || endpoint.password || endpoint.search || endpoint.hash || endpoint.pathname !== "/" ||
    (endpoint.protocol !== "https:" && !(endpoint.protocol === "http:" && local))) {
    throw new Error("S3 Endpoint 必须是可信 HTTPS 根地址");
  }

  const client = new Bun.S3Client({
    endpoint: endpoint.origin,
    bucket: required("CODA_S3_BUCKET"),
    accessKeyId: required("CODA_S3_ACCESS_KEY_ID"),
    secretAccessKey: required("CODA_S3_SECRET_ACCESS_KEY"),
    ...(env.CODA_S3_REGION?.trim() ? { region: env.CODA_S3_REGION.trim() } : {}),
    ...(env.CODA_S3_SESSION_TOKEN?.trim() ? { sessionToken: env.CODA_S3_SESSION_TOKEN.trim() } : {}),
    virtualHostedStyle: env.CODA_S3_VIRTUAL_HOSTED_STYLE === "1",
  });

  function objectKey(asset: Pick<CloudAsset, "userId" | "projectId" | "id">) {
    return `users/${asset.userId}/projects/${asset.projectId}/assets/${asset.id}`;
  }
  function file(key: string, mimeType?: string) {
    return client.file(key, mimeType ? { type: mimeType } : {});
  }
  function stat(key: string) { return file(key).stat(); }
  function read(key: string) { return file(key).bytes(); }
  function presign(key: string) {
    return file(key).presign({ method: "GET", expiresIn: cloudAssetLimits.signedUrlSeconds });
  }
  function download(key: string, range?: string) {
    return fetch(presign(key), { redirect: "error", headers: range ? { Range: range } : undefined });
  }
  function writer(key: string, mimeType: string) {
    const target = file(key, mimeType);
    const sink = target.writer({ type: mimeType });
    return {
      write: (chunk: Uint8Array) => sink.write(chunk),
      end: (error?: Error) => sink.end(error),
      stat: () => target.stat(),
    };
  }
  async function write(key: string, bytes: Uint8Array, mimeType: string) {
    const target = file(key, mimeType);
    try {
      await target.write(bytes);
      const info = await target.stat();
      if (info.size !== bytes.byteLength) throw new Error("S3 对象大小不一致");
    } catch (error) {
      await target.delete().catch(() => {});
      throw error;
    }
  }
  async function remove(key: string) { await file(key).delete(); }

  return { objectKey, stat, read, presign, download, writer, write, remove };
}
```

不得把这些 S3 调用复制到路由、生成适配或其他工具模块。

- [x] **Step 3: 让生成结果上限可由云端宿主注入**

修改 `packages/media/src/assets.ts`：`downloadAsset` 和 `decodeMediaAsset` 新增位于参数末尾的 `maxBytes = maxMediaSize`，所有大小判断和错误文案使用该值。默认值不变，因此桌面本地路径仍保持 100 MB。

同时新增并复用统一的格式白名单，`decodeMediaAsset` 和云端上传/保存都必须调用它，不能只检查 MIME 前缀：

```ts
export function isSupportedMediaMime(mimeType: string, mediaType: MediaType) {
  return mimeType.startsWith(`${mediaType}/`) && Boolean(mediaExtensions[mimeType]);
}
```

`decodeMediaAsset` 的最终格式判断改用该函数；`apps/lite/server/src/utils/cloud/assets.ts` 也用它拒绝 SVG、HTML、脚本和未声明支持的格式。

修改 `packages/media/src/generation.ts` 的配置和结果解码：

```ts
export function createMediaGenerator<TProvider extends MediaProvider>({
  loadProvider, storage, getPrice, beginGeneration, translateMessage = translate, fetchAsset = fetch, outputSizeLimit,
}: {
  loadProvider(request: MediaGenerationRequest, mediaType: MediaType, signal?: AbortSignal): Promise<TProvider>;
  storage?: MediaStorage;
  getPrice?(provider: TProvider, request: ProviderPriceRequest): Promise<ProviderPrice | null>;
  beginGeneration?(provider: TProvider): void | (() => void);
  translateMessage?: (message: string | MessageDescriptor) => string;
  fetchAsset?: typeof fetch;
  outputSizeLimit?: number;
}) {
```

在 `createMediaGenerator.generate` 中把调用改为：

```ts
const decoded = await decodeMediaAsset(asset, mediaType, signal, translateMessage, fetchAsset, outputSizeLimit);
```

在 `apps/lite/server/src/utils/cloud/media.ts` 的 `createMediaGenerator` 配置中增加：

```ts
outputSizeLimit: cloudAssetLimits.bytesByType[task.mediaType],
```

同时从 `@/utils/cloud/limits` 导入 `cloudAssetLimits`。

- [x] **Step 4: 将 cloud 素材协调器切换到 S3**

重写 `apps/lite/server/src/utils/cloud/assets.ts`，签名改为：

```ts
export async function createCloudAssets(
  database: CloudDatabase,
  projects: ReturnType<typeof createCloudProjects>,
  objects: ReturnType<typeof createCloudObjects>,
  quotaBytes: number,
  isBusy: (projectId: string) => boolean,
) {
```

保留现有 `get`、`list`、`usage`、项目归属校验和任务占用校验，并完成以下替换：

- 用 `objects.objectKey(asset)` 替代本地 `path(asset)`。
- `save` 继续先创建 `reserved` 记录并预占配额，再调用 `objects.write`，`stat` 核对后转为 `ready`；失败沿用 `erase` 清理。
- `read` 返回 `{ asset, url: objects.presign(objects.objectKey(asset)) }`，不再返回本地路径。
- 新增 `download(userId, projectId, id, range?)`，先调用 `get` 验证归属，再返回 `{ asset, response: await objects.download(key, range) }`。
- `storage.read` 返回 `{ type: "url", url, mimeType, name }`，签名 URL 必须来自已授权素材；`storage.inspect` 使用 `objects.stat()` 返回真实大小和 MIME。
- `storage.createOutput` 继续只回滚本批生成的对象，不删除既有素材。
- 上传与保存的图片、音频、视频分别使用 `cloudAssetLimits.bytesByType`，素材数量使用 `maxAssetsPerUser`。
- `erase` 先把记录改为 `deleting`，再删除 S3 对象，最后删除数据库记录；任何失败都保留记录和配额。

本步骤暂保留现有 `upload(userId, projectId, name, mimeType, bytes: Buffer)` 形状，以便先验证迁移和读取；Task 2 再改为流式输入。

- [x] **Step 5: 在素材协调器中加入可恢复的旧文件迁移**

在同一个 `assets.ts` 中新增 `migrateLocalFiles()`，旧路径只用于迁移和清理：

```ts
const legacyRoot = resolve(database.directory, "assets");
const legacyPath = (asset: CloudAsset) => resolve(legacyRoot, `${asset.projectId}/${asset.id}`);
```

迁移必须顺序处理每个 `ready` 记录，避免同时把多个大文件读入内存：

1. 旧文件不存在时，检查 S3 是否已有该对象；不存在则启动失败（首次迁移到空 Bucket 依赖 404 判定，403 视为配置故障）。
2. 读取旧文件并计算 SHA-256，同时取得远端对象大小；大小只接受明确字节数，HEAD 失败时用 `Range: bytes=0-0` 的 `Content-Range`，无法确定则抛错。
3. S3 对象存在时，也读取并计算 SHA-256；一致才允许删除旧文件，不能只比较大小。
4. 哈希不一致时，只有本地大小等于 `asset.size` 且远端大小不等于 `asset.size` 才调用 `objects.write` 覆盖，再次读取 S3 内容并比较 SHA-256。
5. 其他哈希冲突（尤其两端都等于记录大小）抛出错误，保留本地文件与远端对象并阻止启动，不能自动覆盖权威副本。
6. 只有一致后才用 `@coda/file` 的 `unlink` 删除旧文件。
7. 任一读写或校验失败都保留旧文件并抛错，禁止带着部分不可读素材继续启动。

`recover()` 同时支持旧文件和 S3：`reserved`、`deleting` 的清理必须重试对象删除，24 小时规则在 Task 2 完整接入。

- [x] **Step 6: 调整 cloud 启动顺序并装配限制**

修改 `apps/lite/server/src/utils/cloud/index.ts`：

- 从 `@/utils/cloud/objectStorage` 导入并创建唯一 `objects`。
- 默认配额改用 `cloudAssetLimits.defaultQuotaBytes`。
- 在创建任务调度器之前完成素材迁移，避免任务在素材不可读时执行。
- 用惰性 `isBusy` 保留素材删除对任务状态的检查。

装配顺序使用：

```ts
const objects = createCloudObjects();
let tasks: ReturnType<typeof createCloudTasks> | undefined;
const assets = await createCloudAssets(database, projects, objects, quotaBytes, projectId => tasks?.isBusy(projectId) ?? false);
await assets.migrateLocalFiles();
await assets.recover();
tasks = createCloudTasks(database, projects, identity, generationEnabled);
stopTasks = tasks.stop;
const media = createCloudMedia({ providersRoot, providerIds, downloadOrigins, assets, settings });
tasks.setMedia(media);
```

`runtime` 中的 `tasks` 必须是完成初始化后的实例；启动失败的 `catch` 必须停止已创建的资源和数据库。

- [x] **Step 7: 保留预览、下载和文件名行为**

修改 `apps/desktop/server/src/routes/cloud/assets/read.ts`，查询增加可选 `download=1`：

- 无 `download`：调用 `assets.read`，设置 `Cache-Control: no-store`，以 302 返回签名地址。
- 有 `download=1`：调用 `assets.download`，接受上游 200 或 206，向客户端转发 `Content-Length`、`Content-Range`、`Accept-Ranges`、`ETag`，并设置 `res.attachment(asset.name)`、`res.type(asset.mimeType)` 和 `Cache-Control: no-store`。
- 透传请求的 `Range`，无效范围返回上游 416 和 `Content-Range`；其他状态先取消响应体再抛错，HEAD 请求不转发响应体。

先明确取得 `asset` 和 `upstream`，再使用 Web Stream 转 Node Stream，不把 200 MB 文件读入内存：

```ts
import { Readable } from "node:stream";

const { asset, response: upstream } = await u.cloud.runtime(req).assets.download(
  u.cloud.session(req).userId,
  input.projectId,
  input.id,
  req.get("range"),
);
if (upstream.status === 416) {
  await upstream.body?.cancel();
  const contentRange = upstream.headers.get("content-range");
  if (contentRange) res.setHeader("Content-Range", contentRange);
  res.status(416).end();
  return;
}
if (![200, 206].includes(upstream.status)) {
  await upstream.body?.cancel();
  throw Object.assign(new Error("S3 下载未完成"), { status: 502 });
}
res.status(upstream.status);
for (const name of ["content-length", "content-range", "accept-ranges", "etag"]) {
  const value = upstream.headers.get(name);
  if (value) res.setHeader(name, value);
}
res.attachment(asset.name).type(asset.mimeType).set("Cache-Control", "no-store");
if (req.method === "HEAD") { res.end(); return; }
if (!upstream.body) throw new Error("S3 下载响应为空");
const body = Readable.fromWeb(upstream.body as import("node:stream/web").ReadableStream<Uint8Array>);
body.on("error", next);
body.pipe(res);
```

修改 `apps/lite/web/src/api.ts`：

```ts
export function assetUrl(projectId: string, id: string, download = false) {
  return `/api/cloud/assets/read?${new URLSearchParams({ projectId, id, ...(download ? { download: "1" } : {}) })}`;
}
```

修改 `apps/lite/web/src/assetsPanel.vue` 的下载链接为 `assetUrl(projectId, asset.id, true)`，图片、视频、音频预览仍使用默认参数。

- [x] **Step 8: 运行路由生成和受影响包类型检查**

Run:

```bash
cd apps/desktop/server && bun run routes
cd ../..
bun run --cwd packages/media typecheck
bun run --cwd apps/desktop/server typecheck
bun run --cwd apps/lite/web typecheck
```

Expected: 全部退出码为 0；`cloudRouter.ts` 只由生成器更新，没有新增依赖或测试文件。

- [x] **Step 9: 用隔离真实 S3 验证迁移、隔离和读取**

前置条件：准备真实 S3 兼容服务、隔离 Bucket、现有隔离 cloud 数据副本和站点登录能力。关闭媒体生成与文本生成，避免本任务产生模型费用。若这些条件缺失，记录阻塞并停止，不得用 mock 或生产数据代替。

按顺序验证：

1. 启动后，旧 `ready` 文件与 S3 对象 SHA-256 一致，旧文件才删除；停止并重启服务，迁移可重复执行且不重复覆盖一致对象。
2. 在隔离副本中准备两种冲突：本地大小等于记录、远端大小不符时允许覆盖并复核；两端大小都等于记录但内容不同时启动失败，且本地文件与 S3 对象都保留。
3. 账号 A 的素材预览返回 302 和 600 秒签名地址；账号 B 请求同一 `projectId/assetId` 返回 404，且没有签名地址。
4. 下载返回正确文件名、MIME、长度；带 `Range: bytes=0-63` 时返回 206 和正确前 64 字节。
5. 暂停隔离 S3 服务后执行删除，记录保持 `deleting` 且配额不释放；恢复 S3 和服务后清理成功。
6. 检查日志和 HTTP 响应，不出现 S3 密钥、站点令牌、服务器本地路径或完整签名 URL 日志。

- [x] **Step 10: 提交 S3 核心迁移**

Run:

```bash
git diff --check
git add packages/media/src/assets.ts packages/media/src/generation.ts apps/lite/server/src/utils/cloud/limits.ts apps/lite/server/src/utils/cloud/objectStorage.ts apps/lite/server/src/utils/cloud/assets.ts apps/lite/server/src/utils/cloud/media.ts apps/lite/server/src/utils/cloud/index.ts apps/desktop/server/src/routes/cloud/assets/read.ts apps/desktop/server/src/cloudRouter.ts apps/lite/web/src/api.ts apps/lite/web/src/assetsPanel.vue
git commit -m "feat: 将云端素材迁移到 S3"
```

---

### Task 2: 限量流式上传、并发控制与 24 小时恢复

**Files:**
- Modify: `apps/lite/server/src/utils/cloud/assets.ts`
- Modify: `apps/desktop/server/src/routes/cloud/assets/upload.ts`
- Modify: `apps/desktop/server/src/app.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Modify: `apps/lite/web/src/api.ts`

**Interfaces:**
- Consumes: Task 1 的 `cloudAssetLimits`、`objects.writer/stat/remove`、`reserved/deleting/erase` 和惰性 `isBusy`。
- Produces: `assets.upload(userId, projectId, name, mimeType, stream, declaredBytes)`、`assets.stop()`；cloud 运行时必须在上传与清理期间保持配额一致。

- [x] **Step 1: 把上传接口改为声明长度 + 实际流输入**

修改 `apps/desktop/server/src/routes/cloud/assets/upload.ts`：

- 保持 `PUT /api/cloud/assets/upload` 和现有查询字段，不新增上传路径。
- 要求 `Content-Type: application/octet-stream` 和正整数 `Content-Length`；缺失返回 411，超出类型上限返回 413。
- 用 `mediaTypeFromMime` 取得类型上限，再把 `req` 作为 `AsyncIterable<Uint8Array>` 传给素材协调器。
- 路由不先把请求读成 Buffer；`Connection: close` 由 cloud 上传路由前的中间件统一设置，覆盖成功、失败和鉴权错误。

调用形状固定为：

```ts
if (!req.is("application/octet-stream")) {
  throw Object.assign(new Error("请使用二进制文件上传"), { status: 415 });
}
const declaredBytes = Number(req.get("content-length"));
if (!Number.isSafeInteger(declaredBytes) || declaredBytes <= 0) {
  throw Object.assign(new Error("上传必须包含有效的 Content-Length"), { status: 411 });
}
const limit = cloudAssetLimits.bytesByType[mediaTypeFromMime(input.mimeType)];
if (declaredBytes > limit) {
  throw Object.assign(new Error("文件超过当前类型的大小限制"), { status: 413 });
}
const result = await u.cloud.runtime(req).assets.upload(
  u.cloud.session(req).userId,
  input.projectId,
  input.name,
  input.mimeType,
  req,
  declaredBytes,
);
res.status(201).json(success(result));
```

从 `apps/desktop/server/src/app.ts` 删除 `/api/cloud/assets/upload` 的 `express.raw` 行。`application/octet-stream` 不应再被 100 MB 缓冲中间件读取；其他 JSON 和本地文件上传规则不变。

- [x] **Step 2: 实现并发限制、配额预留和流式字节检查**

修改 `assets.upload`，输入改为：

```ts
async function upload(
  userId: string,
  projectId: string,
  name: string,
  mimeType: string,
  stream: AsyncIterable<Uint8Array>,
  declaredBytes: number,
) {
  const limit = cloudAssetLimits.bytesByType[mediaTypeFromMime(mimeType)];
```

实现要求：

- 在 `createCloudAssets` 外层使用 `Map<string, Set<string>>` 按用户保存活动素材 ID；集合大小已达到 `maxUploadsPerUser` 时返回 429。
- 同时维护进程级活动上传计数，达到 `maxActiveUploads = 3` 时所有用户的上传都返回 429；计数与集合在同一 `finally` 中释放，恢复期也能据此跳过活动对象。
- 预留后、首次 `await` 前加入计数与 `asset.id`，整个上传在 `finally` 中移除并清理空集合。
- 先验证项目、名称、MIME、声明大小和配额，再创建 `reserved` 记录。
- 使用 `objects.writer(key, mimeType)` 写入；累计实际字节，任何一块使总数超过声明值或类型上限都立即抛错。
- 前 64 字节仅用于 `detectMimeType`，不额外复制完整文件。
- 完成后要求实际字节数等于声明值，调用 `writer.stat()` 核对 S3 大小，再用 `detectMimeType` 和 `isSupportedMediaMime` 验证实际格式，最后更新为 `ready`。
- 任何失败都先调用 `writer.end(error)` 中止写入，再调用既有 `erase`；清理失败保留 `deleting` 和配额，不得返回成功。

核心流循环按下列形式实现，不能使用完整文件 Buffer：

```ts
let received = 0;
const header: number[] = [];
for await (const chunk of stream) {
  received += chunk.byteLength;
  if (received > declaredBytes || received > limit) {
    throw Object.assign(new Error("实际上传内容超过声明大小"), { status: 413 });
  }
  if (header.length < 64) header.push(...chunk.subarray(0, 64 - header.length));
  await writer.write(chunk);
}
if (received !== declaredBytes) {
  throw Object.assign(new Error("实际上传内容与 Content-Length 不一致"), { status: 400 });
}
await writer.end();
```

`header` 只保存 64 字节；上传完成后使用 `Uint8Array.from(header)` 做内容识别。

- [x] **Step 3: 实现 24 小时未完成上传清理与运行停止**

在 `assets.ts` 中使用活动素材 ID 集合防止清理正在上传的记录，并让恢复操作串行执行：

```ts
let timer: ReturnType<typeof setInterval> | undefined;
let recovering: Promise<void> | undefined;

async function cleanupIncomplete() {
  const cutoff = Date.now() - cloudAssetLimits.unfinishedUploadMs;
  const rows = db.query<CloudAsset, [number]>(
    "SELECT * FROM assets WHERE state='deleting' OR (state='reserved' AND createdAt<?)",
  ).all(cutoff);
  for (const asset of rows) {
    if (activeUploads.get(asset.userId)?.has(asset.id)) continue;
    await erase(asset).catch(() => console.warn("素材清理未完成", asset.id));
  }
}

function recover() {
  if (!recovering) recovering = (async () => {
    await cleanupIncomplete();
    if (!timer) {
      timer = setInterval(() => void recover().catch(() => console.warn("素材定时清理失败")), 60 * 60 * 1000);
      timer.unref();
    }
  })().finally(() => { recovering = undefined; });
  return recovering;
}

async function stop() {
  if (timer) clearInterval(timer);
  await recovering?.catch(() => {});
}
```

`reserved` 只有超过 `unfinishedUploadMs` 才清理，`deleting` 每次都重试；单个对象清理失败保留记录和配额，并在下一次恢复时重试。`createCloudAssets()` 的返回对象中同时导出 `stop`，`apps/lite/server/src/utils/cloud/index.ts` 的 runtime `close` 按 `tasks.stop()`、`assets.stop()`、`chat.stop()`、`database.close()` 顺序释放，启动失败路径也调用已经创建的 `assets.stop()`。

- [x] **Step 4: 更新轻量网页的类型限制和上传提示**

修改 `apps/lite/web/src/api.ts` 的上传前置校验：

```ts
const limits = { image: 20 * 1024 * 1024, video: 200 * 1024 * 1024, audio: 200 * 1024 * 1024 };
const type = file.type.split("/", 1)[0] as keyof typeof limits;
const limit = limits[type];
if (!file.size || !limit) throw new Error("请选择图片、视频或音频文件");
if (file.size > limit) throw new Error(type === "image" ? "图片不能超过 20 MB" : "音频和视频不能超过 200 MB");
```

这里只保留客户端体验校验，服务端仍是最终边界。上传继续使用同一 `PUT` 和 `sessionFetch`，不得改成直接请求 S3。删除上传请求中的 `signal: AbortSignal.timeout(120000)`，不让 200 MB 文件被固定的 120 秒客户端超时截断；浏览器中断由请求流取消，未完成记录由服务端恢复规则处理。

- [x] **Step 5: 运行受影响检查与真实上传边界验收**

Run:

```bash
cd apps/desktop/server && bun run routes
cd ../..
bun run --cwd apps/desktop/server typecheck
bun run --cwd apps/lite/web typecheck
bun run --cwd apps/lite/web build
```

随后使用隔离真实 S3、两个真实站点账号和实际媒体文件验证：

1. 合法图片、音频、视频上传后均为 `ready`，S3 大小与数据库一致，网页可预览和下载。
2. 超过 20 MB 的图片和超过 200 MB 的音频/视频返回 413；伪造 `Content-Length` 或实际字节超出时同样失败，不出现 `ready` 对象。
3. 用图片字节声明 `video/mp4`，以及上传 HTML 内容，均返回 415；数据库没有可见素材，对象清理后配额释放。
4. 同时发起 4 个足够大的真实上传，第 4 个返回 429，前 3 个完成后可继续上传。
5. 在隔离环境把配额调到一个小于目标文件的值，返回配额错误；恢复默认配置后确认页面显示总量为 1 GiB。
6. 中断上传并在隔离数据库把该 `reserved.createdAt` 调整为 25 小时前，重启后清理记录和对象；未完成上传未超过 24 小时时不提前删除。
7. 清理期间暂停 S3，记录保持 `deleting` 和配额；恢复后重试成功。

所有验证数据只放在隔离目录和 Bucket，不提交媒体或数据库文件。

- [x] **Step 6: 提交上传限制与恢复**

Run:

```bash
git diff --check
git add apps/lite/server/src/utils/cloud/assets.ts apps/desktop/server/src/routes/cloud/assets/upload.ts apps/desktop/server/src/app.ts apps/lite/server/src/utils/cloud/index.ts apps/desktop/server/src/cloudRouter.ts apps/lite/web/src/api.ts
git commit -m "feat: 限制云端流式上传与恢复"
```

---

### Task 3: 运行文档、全量构建与交付验收

**Files:**
- Modify: `AGENTS.md`
- Modify: `README.md`
- Modify: `docs/development.md`
- Modify: `docs/moduleBoundaries.md`
- Modify: `docs/cloudRuntime.md`
- Modify: `docs/videoSaasArchitecture.md`
- Modify: `docs/siteApiWhitepaper.md`（已同步的服务端上传约束，最终复核后一并提交）
- Add: `docs/archive/superpowers/plans/s3AssetStorage.md`（本计划，随阶段文档提交）

**Interfaces:**
- Consumes: Task 1、Task 2 的实际实现与验证结果。
- Produces: 可交接给下一位工程和维护人员的 S3 配置、运行、迁移、备份和已验证/未验证清单。

- [x] **Step 1: 同步真实配置和模块边界**

更新文档，内容必须与最终代码一致：

- `AGENTS.md`：新增云端对象存储边界，S3 只允许经 `apps/lite/server/src/utils/cloud/objectStorage.ts`，上传继续走工具服务端，不允许业务路由各自初始化 S3。
- `docs/cloudRuntime.md`：列出所有 `CODA_S3_*` 配置、1 GiB/20 MB/200 MB/3 并发/600 秒/24 小时限制、上传与下载行为、迁移和备份要求。
- `docs/development.md`：说明真实 S3 兼容服务是 cloud 开发前置条件，local 桌面开发不受影响；不暗示项目自动提供 MinIO。
- `docs/moduleBoundaries.md`：将“云端私有素材目录”改为“SQLite 元数据 + S3 对象”，记录签名预览和服务端下载边界。
- `README.md`：只把已经实际验证的 S3 项从待建移到已有基础，其他目标仍保持未完成。
- `docs/videoSaasArchitecture.md`：补充本阶段实际完成范围与未验证项，不把后续站点模型和跨端工程能力标成完成。

- [x] **Step 2: 运行全仓类型检查和标准构建**

Run:

```bash
bun run typecheck
bun run build:server
git diff --check
```

Expected: 命令退出码均为 0；若出现失败，修复后重新运行完整命令，不以局部成功代替。

- [x] **Step 3: 验收真实浏览器闭环**

在隔离真实 cloud、S3 和站点账号环境中，用 `bun run dev:cloudWeb` 或构建后的 cloudWeb 完成：

1. 登录账号 A，创建项目并上传图片、音频、视频，列表显示正确大小和 1 GiB 配额。
2. 三种素材分别预览，下载保留原文件名，视频 Range 请求正常。
3. 删除素材后列表、S3 对象和配额一致；刷新和重启服务后状态一致。
4. 账号 B 看不到账号 A 的项目、素材、任务结果和签名地址。
5. 检查浏览器网络请求，上传只访问 `/api/cloud/assets/upload`，没有浏览器直传 S3 或暴露 S3 密钥。
6. 检查服务端日志，不记录签名 URL、S3 密钥、站点令牌或服务器本地路径。

- [x] **Step 4: 明确生成验证边界并执行全仓收尾检查**

只有用户明确授权真实付费生成时，才使用最低成本参数验证“模型结果写入 S3 并回流项目”；未授权时在交付记录写明“未验证真实付费生成”，不得以其他上传结果代替。

Run:

```bash
git diff --check
git status --short
```

核对只包含本计划的代码与文档，不包含验证媒体、数据库、S3 配置、密钥、临时脚本或构建产物。

- [x] **Step 5: 提交文档与阶段验收记录**

Run:

```bash
git add AGENTS.md README.md docs/development.md docs/moduleBoundaries.md docs/cloudRuntime.md docs/videoSaasArchitecture.md docs/siteApiWhitepaper.md docs/archive/superpowers/plans/s3AssetStorage.md
git commit -m "docs: 更新 S3 运行与验收说明"
```

向用户报告实际提交、构建结果、真实 S3/HTTP/浏览器验证范围，以及任何未执行的付费生成或平台验证。不要推送远端，等待用户审阅本阶段后再进入下一份实施计划。

## 阶段执行记录

Task 1、Task 2 分别提交 `67dbf04`（S3 对象适配与迁移）和 `6fb5a24`、`219e2df`（流式上传与恢复）。Task 3 在 Bun 1.3.14 下重跑全仓 `typecheck`、`build:server` 和 `git diff --check`，并以构建产物启动 cloud，在隔离 MinIO、两个真实账号和真实浏览器上完成上传、预览、下载、Range、删除、配额、重启、跨用户隔离和迁移验证。

未验证真实付费生成；200 MB 上传实测 RSS 增量约 434–654 MB、S3 挂起时活动上传槽长期占用、`runtime.close` 无调用方、启动失败日志只有固定文案，均已写入 [多用户后端](../../../cloudRuntime.md#云端素材存储) 的运行边界，不视为已解决。

cloud 必须显式以 `CODA_SERVER_MODE=cloud` 启动（缺省为 `local`）；开发时 `CODA_SERVER_MODE=cloud bun run dev:server` 与 `bun run dev:cloudWeb` 同时运行，否则轻量网页没有云端 API。

cloud 首页只对已知的 `build/cloudWeb/index.html` 放开 dotfiles，`/assets/*` 仍为 `deny`。仓库位于 `.worktrees` 等含点号目录段的路径时，`GET /` 也能正常返回云网页，不再需要把 `build/` 复制到无点号路径。

Cloudflare R2 定向修正（提交 `fix: 完善 R2 配置与权限说明`）：运行文档以 R2 的限定 Bucket `Object Read & Write` API Token、默认私有、`CODA_S3_REGION=auto`、默认 path-style 为主要配置，并附 Cloudflare 官方链接；AWS Bucket Policy 降为兼容参考并补 `s3:AbortMultipartUpload`（写入中止必需；刻意不加的是 `ListMultipartUploads`、`ListParts`、`GetBucketLocation` 等当前代码不使用的权限，R2 的 Token 覆盖范围不与 AWS 最小权限示例混同）；`s3:prefix` 的 403/404 兼容性标注未在真实 AWS 验证；迁移“未知大小”改为按存储故障阻止启动；`AGENTS.md` 补齐对象大小的第三来源（200 + 有效 `content-length`）；重命名内部长度解析函数消除遮蔽；架构文档已验证清单补存储故障 503。

终审残留定向修复（提交 `fix: 处理 S3 终审残余问题`）补齐：Bucket Policy 文档增加限定 `users/` 前缀的 `s3:ListBucket`；预览与下载只在明确不存在或大小不符时返回 409，其他存储错误以 503 上抛并保留 cause，使 5xx 日志生效；对象大小查询改为 `Range: bytes=0-0` 并优先解析 `Content-Range`，`content-length` 缺失不再按 0 处理；上传路由与协调器共用 `normalizeMediaMime`；local 的 MCP/设备互联动态 import 改为受控失败处理，不再产生监听后的未处理 rejection；文档把“始终单次 PUT”改为“按阈值单次 PUT 或 multipart”，并把 cloud 表述收窄为“不初始化、不监听”，说明共享 barrel 仍可能评估这些模块。

全分支终审后的修复浪潮（提交见 git 历史）完成以下收紧：所有 S3 调用移除对象级 ACL；迁移只在本地大小等于记录且远端大小不符时覆盖，其他冲突阻止启动并保留两端；新增进程级 `maxActiveUploads = 3`，与每用户 3 并存，满载返回 429；`storage.read/inspect` 统一使用 `isSupportedMediaMime`，补齐 MIME 别名与 BMP/TIFF；预览与下载前核对对象存在与大小，缺失返回 409；上传 `Connection: close` 移到路由前中间件；cloudWeb 首页按已知文件放开 dotfiles；MCP 与设备互联 import 移入 local 分支。未新增进程信号、任务等待、S3 闲置超时或启动错误白名单。

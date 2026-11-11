import { createHash } from "node:crypto";
import { lstat, readFile, realpath, unlink } from "@coda/file";
import { resolve } from "node:path";
import { detectMimeType, isSupportedMediaMime, normalizeMediaMime } from "@coda/media/assets";
import type { MediaStorage } from "@coda/media/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { CloudAsset, CloudAssetKind, ProjectAccess } from "@/utils/cloud/types";
import type { createCloudProjects } from "@/utils/cloud/projects";
import type { createCloudObjects } from "@/utils/cloud/objectStorage";
import { cloudAssetLimits, mediaTypeFromMime } from "@/utils/cloud/limits";
import { resolveWorkspacePath } from "@coda/server-kit/files";

type AssetOptions = { kind?: CloudAssetKind; clientRef?: string; access?: ProjectAccess };

export async function createCloudAssets(
  database: CloudDatabase,
  projects: ReturnType<typeof createCloudProjects>,
  objects: ReturnType<typeof createCloudObjects>,
  quotaBytes: number,
  isBusy: (projectId: string) => boolean,
) {
  const { db } = database;
  const activeUploads = new Map<string, Set<string>>();
  let activeUploadCount = 0;
  const legacyDirectory = resolve(database.directory, "assets");
  const legacyRootInfo = await lstat(legacyDirectory).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw new Error("旧素材读取失败");
  });
  if (legacyRootInfo?.isSymbolicLink()) throw new Error("私有素材目录不能是符号链接");
  const legacyRoot = legacyRootInfo ? await realpath(legacyDirectory) : legacyDirectory;

  async function openLegacy(asset: CloudAsset) {
    let path: string;
    try {
      path = (await resolveWorkspacePath(legacyRoot, `${asset.projectId}/${asset.id}`)).path;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      const status = (error as { status?: number }).status;
      if (code === "ENOENT") return null;
      if (status === 400 || status === 403) throw new Error("旧素材路径无效");
      throw new Error("旧素材读取失败");
    }
    const info = await lstat(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return null;
      throw new Error("旧素材读取失败");
    });
    if (!info) return null;
    if (!info.isFile() || info.isSymbolicLink()) throw new Error("旧素材不是普通文件");
    return path;
  }

  // 每次素材访问都先经过工程能力闸门：网页对 desktop 工程只能读，写与生产由 projects.get 拒绝。
  function get(userId: string, projectId: string, id: string, access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    const asset = db.query<CloudAsset, [string, string, string]>("SELECT * FROM assets WHERE id=? AND userId=? AND projectId=? AND state='ready'").get(id, userId, projectId);
    if (!asset) throw Object.assign(new Error("素材不存在"), { status: 404 });
    return asset;
  }

  function usage(userId: string) {
    const size = db.query<{ size: number }, [string]>("SELECT coalesce(sum(size),0) AS size FROM assets WHERE userId=?").get(userId)!.size;
    return { usedBytes: size, quotaBytes };
  }

  function list(userId: string, projectId: string, limit: number, offset: number, access?: ProjectAccess) {
    projects.get(userId, projectId, access);
    const entries = db.query<Omit<CloudAsset, "userId" | "state">, [string, string, number, number]>("SELECT id,projectId,name,mimeType,size,kind,clientRef,createdAt FROM assets WHERE userId=? AND projectId=? AND state='ready' ORDER BY createdAt DESC,id LIMIT ? OFFSET ?")
      .all(userId, projectId, limit, offset);
    return { entries, ...usage(userId) };
  }

  function existingRef(userId: string, projectId: string, clientRef: string) {
    return db.query<CloudAsset, [string, string, string]>("SELECT * FROM assets WHERE userId=? AND projectId=? AND clientRef=?").get(userId, projectId, clientRef);
  }

  // 幂等键只接受同一份声明的重放：仍在写入/删除中、名称/大小/MIME 不同都按状态冲突拒绝，不覆盖也不重复占配额。
  function replay(asset: CloudAsset | null, name: string, size: number, mimeType: string) {
    if (!asset) return null;
    if (asset.state !== "ready") throw Object.assign(new Error("该上传标识正在处理或清理中，请稍后重试"), { status: 409 });
    if (asset.name !== name || asset.size !== size || asset.mimeType !== mimeType) {
      throw Object.assign(new Error("该上传标识已用于其他文件"), { status: 409 });
    }
    return asset;
  }

  function digest(bytes: Uint8Array) {
    return createHash("sha256").update(bytes).digest("hex");
  }

  // 只接受明确的字节数：缺失 content-length 时不能按 0 处理，否则未知大小会进入覆盖分支。
  function declaredLength(value: string | null) {
    if (value === null) return null;
    const size = Number(value);
    return Number.isSafeInteger(size) && size >= 0 ? size : null;
  }

  function contentRangeTotal(value: string | null) {
    const match = value ? /^bytes (?:0-0|\*)\/(\d+)$/i.exec(value.trim()) : null;
    if (!match) return null;
    const size = Number(match[1]);
    return Number.isSafeInteger(size) && size >= 0 ? size : null;
  }

  // 部分 S3 兼容服务对 HEAD 的限制较多，stat 失败时用单字节 Range 兜底；返回 null 表示对象不存在。
  // ACT: 只读 0–0 字节，避免为确认大小拉取完整对象；不支持 Range 的服务回退到 200 的 content-length，仍不读正文。
  async function objectSize(key: string, signal?: AbortSignal) {
    try {
      return (await objects.stat(key, signal)).size;
    } catch (error) {
      signal?.throwIfAborted();
      const status = (error as { status?: number }).status;
      if (status === 403 || (status !== undefined && status >= 500)) throw error;
      const response = await objects.download(key, "bytes=0-0", signal).catch(() => null);
      if (!response) { signal?.throwIfAborted(); throw error; }
      try {
        signal?.throwIfAborted();
        if (response.status === 404) return null;
        // 对象为空时 S3 对 bytes=0-0 返回 416 和 Content-Range: bytes */0。
        const ranged = [206, 416].includes(response.status) ? contentRangeTotal(response.headers.get("content-range")) : null;
        if (ranged !== null) return ranged;
        if (response.status === 200) {
          const length = declaredLength(response.headers.get("content-length"));
          if (length !== null) return length;
        }
      } finally { await response.body?.cancel(); }
      // 403、5xx 或其他无法确定大小的响应都不是“对象不存在”，保留原始错误交由调用方按故障处理。
      throw error;
    }
  }
  async function objectExists(key: string) { return (await objectSize(key)) !== null; }

  async function erase(asset: CloudAsset) {
    db.query("UPDATE assets SET state='deleting' WHERE id=?").run(asset.id);
    const key = objects.objectKey(asset);
    try { await objects.remove(key); }
    catch (error) { if (await objectExists(key)) throw error; }
    const legacy = await openLegacy(asset);
    if (legacy) {
      try { await unlink(legacy); }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw new Error("旧素材清理失败"); }
    }
    db.query("DELETE FROM assets WHERE id=?").run(asset.id);
  }

  function insertAsset(asset: CloudAsset) {
    db.query("INSERT INTO assets(id,userId,projectId,name,mimeType,size,state,kind,clientRef,createdAt) VALUES(?,?,?,?,?,?,?,?,?,?)")
      .run(asset.id, asset.userId, asset.projectId, asset.name, asset.mimeType, asset.size, asset.state, asset.kind, asset.clientRef, asset.createdAt);
  }

  type UploadSlot = { track(assetId: string): void; release(): void };

  // 槽位在预留事务内同步占用、失败同步释放：429 不能留下 reserved 记录、配额或 clientRef 锁。
  function acquireUploadSlot(userId: string): UploadSlot {
    const uploads = activeUploads.get(userId) ?? new Set<string>();
    if (uploads.size >= cloudAssetLimits.maxUploadsPerUser) throw Object.assign(new Error("同时上传数量已达到上限"), { status: 429 });
    // ACT: 进程级并发上限，避免多用户同时上传把内存打满；槽位从预留到写入结束一直占用。
    if (activeUploadCount >= cloudAssetLimits.maxActiveUploads) throw Object.assign(new Error("服务器上传并发已满，请稍后再试"), { status: 429 });
    activeUploads.set(userId, uploads);
    activeUploadCount++;
    let tracked: string | undefined;
    let released = false;
    return {
      track(assetId) { tracked = assetId; uploads.add(assetId); },
      release() {
        if (released) return;
        released = true;
        activeUploadCount--;
        if (tracked) uploads.delete(tracked);
        if (uploads.size === 0 && activeUploads.get(userId) === uploads) activeUploads.delete(userId);
      },
    };
  }

  // 配额与记录上限只在真正新建时检查；幂等重放返回原记录，不重复计数，也不占用上传槽位。
  // claim 在重复校验之后、插入之前调用，其异常让同一事务回滚，计数在 catch 中同步归还。
  function reserve(userId: string, projectId: string, name: string, mimeType: string, size: number, options: AssetOptions, access: ProjectAccess, claim?: () => UploadSlot) {
    let slot: UploadSlot | undefined;
    try {
      const asset = db.transaction(() => {
        projects.get(userId, projectId, access);
        if (options.clientRef) {
          const previous = replay(existingRef(userId, projectId, options.clientRef), name, size, mimeType);
          if (previous) return previous;
        }
        if (db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM assets WHERE userId=?").get(userId)!.count >= cloudAssetLimits.maxAssetsPerUser) {
          throw Object.assign(new Error("素材数量已达到上限"), { status: 413 });
        }
        if (usage(userId).usedBytes + size > quotaBytes) throw Object.assign(new Error("素材存储空间不足"), { status: 413 });
        slot = claim?.();
        const asset: CloudAsset = { id: crypto.randomUUID(), userId, projectId, name, mimeType, size, state: "reserved",
          kind: options.kind ?? "input", clientRef: options.clientRef ?? null, createdAt: Date.now() };
        insertAsset(asset);
        return asset;
      })();
      return { asset, slot };
    } catch (error) {
      slot?.release();
      throw error;
    }
  }

  function view(asset: CloudAsset) {
    return { id: asset.id, projectId: asset.projectId, name: asset.name, mimeType: asset.mimeType, size: asset.size, kind: asset.kind, clientRef: asset.clientRef, createdAt: asset.createdAt };
  }

  async function save(userId: string, projectId: string, name: string, mimeType: string, bytes: Uint8Array,
    options: AssetOptions & { signal?: AbortSignal } = {}) {
    options.signal?.throwIfAborted();
    const declaredMime = normalizeMediaMime(mimeType);
    const mediaType = mediaTypeFromMime(declaredMime);
    if (!isSupportedMediaMime(declaredMime, mediaType)) throw Object.assign(new Error("只支持可识别的图片、视频和音频文件"), { status: 415 });
    const limit = cloudAssetLimits.bytesByType[mediaType];
    if (!bytes.byteLength || bytes.byteLength > limit) throw Object.assign(new Error(`素材须为不超过 ${limit / 1024 / 1024} MB 的非空文件`), { status: 413 });
    const access: ProjectAccess = options.access ?? { channel: "device", action: "produce" };
    // 内存写入不占上传并发槽，保持原有 save 语义。
    const { asset } = reserve(userId, projectId, name, declaredMime, bytes.byteLength, options, access);
    if (asset.state === "ready") return { asset: view(asset), created: false };
    const key = objects.objectKey(asset);
    try {
      options.signal?.throwIfAborted();
      await objects.write(key, bytes, declaredMime);
      const info = await objects.stat(key);
      if (info.size !== bytes.byteLength) throw new Error("S3 对象大小不一致");
      options.signal?.throwIfAborted();
      if (db.query("UPDATE assets SET state='ready' WHERE id=? AND state='reserved'").run(asset.id).changes !== 1) throw new Error("素材状态更新失败");
      return { asset: view({ ...asset, state: "ready" }), created: true };
    } catch (error) {
      // 清理失败继续占用配额；启动恢复再次清理，不把未完成上传暴露给用户。
      try { await erase(asset); }
      catch { console.warn("私有素材清理未完成", asset.id); }
      throw error;
    }
  }

  async function upload(userId: string, projectId: string, name: string, mimeType: string, stream: AsyncIterable<Uint8Array>, declaredBytes: number, options: AssetOptions = {}) {
    const declaredMime = normalizeMediaMime(mimeType);
    const mediaType = mediaTypeFromMime(declaredMime);
    if (!isSupportedMediaMime(declaredMime, mediaType)) throw Object.assign(new Error("只支持可识别的图片、视频和音频文件"), { status: 415 });
    const limit = cloudAssetLimits.bytesByType[mediaType];
    if (!name || name.length > 255 || /[\\/\u0000-\u001f\u007f]/.test(name)) throw Object.assign(new Error("文件名无效"), { status: 400 });
    if (!Number.isSafeInteger(declaredBytes) || declaredBytes <= 0) throw Object.assign(new Error("上传必须包含有效的 Content-Length"), { status: 411 });
    if (declaredBytes > limit) throw Object.assign(new Error("文件超过当前类型的大小限制"), { status: 413 });
    const access: ProjectAccess = options.access ?? { channel: "device", action: "produce" };
    const { asset, slot } = reserve(userId, projectId, name, declaredMime, declaredBytes, options, access, () => acquireUploadSlot(userId));
    // 同一上传标识完成过时直接返回原记录，不再写 S3、不重复占配额，也不占上传槽。
    if (asset.state === "ready") {
      slot?.release();
      return view(asset);
    }
    let writer: ReturnType<typeof objects.writer> | undefined;
    let closed = false;
    try {
      // 槽位已在预留事务内占用，这里只登记本次资产，避免失败时留下未归属的计数。
      slot!.track(asset.id);
      writer = objects.writer(objects.objectKey(asset), declaredMime);
      let received = 0;
      const header: number[] = [];
      const iterator = stream[Symbol.asyncIterator]();
      try {
        while (true) {
          let step: IteratorResult<Uint8Array>;
          try {
            step = await iterator.next();
          } catch (cause) {
            throw Object.assign(new Error("实际上传内容与 Content-Length 不一致", { cause }), { status: 400 });
          }
          if (step.done) break;
          const chunk = step.value;
          received += chunk.byteLength;
          // ACT: HTTP 解析器可能按 Content-Length 截断，此分支保护直接传入的流和其他传输形态；成功响应关闭连接，避免尾随字节被当成下一请求。
          if (received > declaredBytes || received > limit) {
            throw Object.assign(new Error("实际上传内容超过声明大小"), { status: 413 });
          }
          if (header.length < 64) header.push(...chunk.subarray(0, 64 - header.length));
          await writer.write(chunk);
        }
      } finally {
        // 提前退出时释放请求体，避免慢清理期间连接不排水；失败不覆盖原错误。
        await Promise.resolve(iterator.return?.()).catch(() => {});
      }
      if (received !== declaredBytes) {
        throw Object.assign(new Error("实际上传内容与 Content-Length 不一致"), { status: 400 });
      }
      await writer.end();
      closed = true;
      const info = await writer.stat();
      if (info.size !== received) throw new Error("S3 对象大小不一致");
      const headerBytes = Uint8Array.from(header);
      const sniffed = detectMimeType(headerBytes, "application/octet-stream");
      const detected = detectMimeType(headerBytes, declaredMime);
      if (sniffed === "application/octet-stream" || detected !== declaredMime || !isSupportedMediaMime(detected, mediaType)) {
        throw Object.assign(new Error("只支持可识别的图片、视频和音频文件"), { status: 415 });
      }
      if (db.query("UPDATE assets SET mimeType=?,state='ready' WHERE id=? AND state='reserved'").run(detected, asset.id).changes !== 1) {
        throw new Error("素材状态更新失败");
      }
      return { id: asset.id, projectId, name, mimeType: detected, size: asset.size, kind: asset.kind, clientRef: asset.clientRef, createdAt: asset.createdAt };
    } catch (error) {
      if (writer && !closed) {
        const cause = error instanceof Error ? error : new Error("上传失败");
        await Promise.resolve(writer.end(cause)).catch(() => {});
      }
      try { await erase(asset); }
      catch { console.warn("私有素材清理未完成", asset.id); }
      throw error;
    } finally {
      slot?.release();
    }
  }

  // 预览与下载前核对已授权对象：只有明确不存在或记录大小不符返回 409；
  // 403、5xx 等存储故障保留 cause 并以 503 上抛，让统一错误处理记录日志，避免伪装成“素材不存在”。
  async function requireObject(asset: CloudAsset, signal?: AbortSignal) {
    let size: number | null;
    try {
      size = await objectSize(objects.objectKey(asset), signal);
    } catch (cause) {
      signal?.throwIfAborted();
      throw Object.assign(new Error("素材存储暂时不可用，请稍后再试", { cause }), { status: 503 });
    }
    if (size === null) throw Object.assign(new Error("素材文件不可用，请联系管理员检查存储"), { status: 409 });
    if (size !== asset.size) throw Object.assign(new Error("素材文件与记录不一致，请联系管理员检查存储"), { status: 409 });
  }

  async function read(userId: string, projectId: string, id: string, access?: ProjectAccess) {
    const asset = get(userId, projectId, id, access);
    await requireObject(asset);
    return { asset, url: objects.presign(objects.objectKey(asset)) };
  }

  async function download(userId: string, projectId: string, id: string, range?: string, access?: ProjectAccess, signal?: AbortSignal) {
    signal?.throwIfAborted();
    const asset = get(userId, projectId, id, access);
    await requireObject(asset, signal);
    signal?.throwIfAborted();
    return { asset, response: await objects.download(objects.objectKey(asset), range, signal) };
  }

  async function remove(userId: string, projectId: string, id: string, access?: ProjectAccess) {
    const asset = get(userId, projectId, id, access);
    if (isBusy(projectId) || db.query("SELECT id FROM tasks WHERE projectId=? AND state IN ('queued','running') LIMIT 1").get(projectId)) {
      throw Object.assign(new Error("项目仍有生成任务，请待任务结束后删除素材"), { status: 409 });
    }
    await erase(asset);
  }

  function storage(userId: string, projectId: string, access?: ProjectAccess, clientRef?: string): MediaStorage {
    return {
      async read(reference, mediaType, signal) {
        signal?.throwIfAborted();
        const asset = get(userId, projectId, reference.path, access);
        if (!isSupportedMediaMime(asset.mimeType, mediaType)) throw Object.assign(new Error("参考素材类型不匹配"), { status: 400 });
        await requireObject(asset, signal);
        signal?.throwIfAborted();
        let data: Uint8Array;
        try { data = await objects.read(objects.objectKey(asset), signal); }
        catch (cause) {
          signal?.throwIfAborted();
          console.error("读取对象存储素材失败", asset.id, cause);
          throw Object.assign(new Error("素材存储暂时不可用，请稍后再试", { cause }), { status: 503 });
        }
        signal?.throwIfAborted();
        if (data.byteLength !== asset.size) throw Object.assign(new Error("素材文件与记录不一致，请联系管理员检查存储"), { status: 409 });
        return { type: "binary", data, mimeType: asset.mimeType, name: asset.name };
      },
      async createOutput(_target, signal) {
        signal?.throwIfAborted();
        projects.get(userId, projectId, access);
        const written: CloudAsset[] = [];
        return {
          async save(asset, signal) {
            let artifactRef = clientRef;
            if (asset.artifactId && clientRef) {
              const bytes = createHash("sha256").update(JSON.stringify([clientRef, asset.artifactId])).digest().subarray(0, 16);
              bytes[6] = (bytes[6]! & 15) | 128;
              bytes[8] = (bytes[8]! & 63) | 128;
              const hex = bytes.toString("hex");
              artifactRef = `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
            }
            const saved = await save(userId, projectId, `${asset.mediaType}-${artifactRef ?? crypto.randomUUID()}.${asset.extension}`, asset.mimeType, asset.bytes,
              { kind: "generated", clientRef: artifactRef, access, signal });
            // 幂等重放返回的既有素材不属于本批，后续失败不能把它回滚删除。
            if (saved.created) written.push(get(userId, projectId, saved.asset.id, access));
            return { path: saved.asset.id, mimeType: saved.asset.mimeType, mediaType: asset.mediaType };
          },
          async rollback() {
            let failure: unknown;
            for (const asset of written) {
              try { await erase(asset); }
              catch (error) { failure ??= error; console.warn("生成素材回滚未完成", asset.id); }
            }
            if (failure) throw failure;
          },
        };
      },
    };
  }

  async function migrateLocalFiles() {
    const ready = db.query<CloudAsset, []>("SELECT * FROM assets WHERE state='ready' ORDER BY createdAt,id").all();
    for (const asset of ready) {
      const source = await openLegacy(asset);
      const key = objects.objectKey(asset);
      if (!source) {
        if (!(await objectExists(key))) throw new Error(`旧素材不可读且对象存储中不存在：${asset.id}`);
        continue;
      }
      const localBytes = await readFile(source).catch(() => { throw new Error(`旧素材读取失败：${asset.id}`); });
      const localHash = digest(localBytes);
      const remoteSize = await objectSize(key);
      if (remoteSize !== null) {
        if (digest(await objects.read(key)) === localHash) {
          await unlink(source).catch(() => { throw new Error(`旧素材清理失败：${asset.id}`); });
          continue;
        }
        // 只有本地大小与记录一致、远端大小不符时，才认定远端是未完成的中间产物并允许重写；
        // 其余冲突（尤其是两端都等于记录大小）保留两端并阻止启动，交由人工判定，不能自动覆盖权威副本。
        if (!(localBytes.byteLength === asset.size && remoteSize !== asset.size)) {
          throw new Error(`旧素材与对象存储内容冲突，已保留两端：${asset.id}`);
        }
      }
      await objects.write(key, localBytes, asset.mimeType);
      if (digest(await objects.read(key)) !== localHash) throw new Error(`素材迁移校验失败：${asset.id}`);
      await unlink(source).catch(() => { throw new Error(`旧素材清理失败：${asset.id}`); });
    }
  }

  let timer: ReturnType<typeof setInterval> | undefined;
  let recovering: Promise<void> | undefined;
  let stopped = false;

  async function cleanupIncomplete() {
    const cutoff = Date.now() - cloudAssetLimits.unfinishedUploadMs;
    const rows = db.query<CloudAsset, [number]>(
      "SELECT * FROM assets WHERE state='deleting' OR (state='reserved' AND createdAt<?)",
    ).all(cutoff);
    for (const asset of rows) {
      if (activeUploads.get(asset.userId)?.has(asset.id)) continue;
      await erase(asset).catch(() => console.warn("素材清理未完成", asset.id));
    }
    // 中继素材（参考素材与生成结果）超过保留期即删除；工程仍有排队或运行中的任务时留到下一轮，避免任务读不到参考素材。
    const relayRows = db.query<CloudAsset, [number]>(
      "SELECT * FROM assets WHERE state='ready' AND kind IN ('input','generated') AND createdAt<? AND projectId NOT IN (SELECT projectId FROM tasks WHERE state IN ('queued','running'))",
    ).all(Date.now() - cloudAssetLimits.relayRetentionMs);
    for (const asset of relayRows) {
      if (isBusy(asset.projectId)) continue;
      await erase(asset).catch(() => console.warn("中继素材清理未完成", asset.id));
    }
  }

  function recover() {
    if (!recovering) recovering = (async () => {
      await cleanupIncomplete();
      if (!stopped && !timer) {
        timer = setInterval(() => void recover().catch(() => console.warn("素材定时清理失败")), 60 * 60 * 1000);
        timer.unref();
      }
    })().finally(() => { recovering = undefined; });
    return recovering;
  }

  async function stop() {
    stopped = true;
    if (timer) clearInterval(timer);
    timer = undefined;
    await recovering?.catch(() => {});
  }

  return { get, list, upload, read, download, remove, storage, recover, stop, usage, migrateLocalFiles };
}

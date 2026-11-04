type SyncHandle = { read(buffer: Uint8Array, options: { at: number }): number; write(buffer: Uint8Array, options: { at: number }): number; close(): void };
type SyncFile = FileSystemFileHandle & { createSyncAccessHandle(): Promise<SyncHandle> };
type Directory = FileSystemDirectoryHandle & { entries(): AsyncIterableIterator<[string, FileSystemHandle]> };

export async function createCache(name: string) {
  if (!navigator.storage?.getDirectory || !navigator.locks) return null;
  let root: Directory;
  try {
    root = await (await navigator.storage.getDirectory()).getDirectoryHandle("coda-audio-temporary", { create: true }) as Directory;
  } catch {
    return null;
  }
  for await (const [name] of root.entries()) {
    if (!/^worker-[a-f0-9-]{36}$/.test(name)) continue;
    await navigator.locks.request(`coda-audio-cache-${name}`, { ifAvailable: true }, async lock => {
      if (lock) {
        try { await root.removeEntry(name, { recursive: true }); }
        catch (error) { if (!(error instanceof DOMException && error.name === "NotFoundError")) throw error; }
      }
    });
  }
  if (!/^worker-[a-f0-9-]{36}$/.test(name)) throw new Error("音频缓存目录无效。");
  let release!: () => void;
  let locked!: () => void;
  let failed!: (error: unknown) => void;
  const acquired = new Promise<void>((resolve, reject) => { locked = resolve; failed = reject; });
  const held = new Promise<void>(resolve => { release = resolve; });
  const lockTask = navigator.locks.request(`coda-audio-cache-${name}`, async () => {
    locked();
    await held;
  }).catch(failed);
  await acquired;
  let access: SyncHandle;
  try {
    const directory = await root.getDirectoryHandle(name, { create: true });
    const file = await directory.getFileHandle("pcm.blocks", { create: true }) as SyncFile;
    access = await file.createSyncAccessHandle();
  } catch (error) {
    let cleanupError: unknown;
    try {
      await root.removeEntry(name, { recursive: true });
    } catch (failure) {
      if (!(failure instanceof DOMException && failure.name === "NotFoundError")) cleanupError = failure;
    } finally {
      release();
      await lockTask;
    }
    const failure = new Error("临时磁盘缓存不可用，请选择内存模式后重试。", { cause: error });
    if (cleanupError) Object.defineProperty(failure, "cleanupError", { value: cleanupError });
    throw failure;
  }
  const blocks = new Map<number, number>();
  const free: number[] = [];
  let nextId = 0;
  let nextSlot = 0;
  const blockBytes = 16384 * 4;
  return {
    write(values: Float32Array) {
      if (values.length > 16384) throw new Error("音频缓存块过大。");
      const slot = free.pop() ?? nextSlot++;
      const bytes = new Uint8Array(values.buffer, values.byteOffset, values.byteLength);
      try {
        let offset = 0;
        while (offset < bytes.length) {
          const count = access.write(bytes.subarray(offset), { at: slot * blockBytes + offset });
          if (!count) throw new Error("音频缓存写入失败。");
          offset += count;
        }
      } catch (error) { free.push(slot); throw error; }
      const id = ++nextId;
      blocks.set(id, slot);
      return id;
    },
    read(id: number, length: number) {
      const slot = blocks.get(id);
      if (slot === undefined || length < 0 || length > 16384) throw new Error("音频缓存块无效。");
      const values = new Float32Array(length);
      const bytes = new Uint8Array(values.buffer);
      let offset = 0;
      while (offset < bytes.length) {
        const count = access.read(bytes.subarray(offset), { at: slot * blockBytes + offset });
        if (!count) throw new Error("音频缓存读取失败。");
        offset += count;
      }
      return values;
    },
    release(id: number) {
      const slot = blocks.get(id);
      if (slot !== undefined) { blocks.delete(id); free.push(slot); }
    },
    async close() {
      try {
        access.close();
        await root.removeEntry(name, { recursive: true });
      } finally {
        release();
        await lockTask;
      }
    },
  };
}

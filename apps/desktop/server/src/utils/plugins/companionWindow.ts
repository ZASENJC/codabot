import { join } from "node:path";
import { mkdir, readFile, writeAtomic } from "@coda/file";
import {
  broadcastOverlayState,
  closeOverlayServer,
  ensureOverlayServer,
  isOverlayRunning,
} from "@coda/tool-fish-pet/companion";
import type { FishPetConfig, FishPetState } from "@coda/tool-fish-pet/types";
import type { ToolFiles } from "@coda/tools-scaffold/runtime";
import { toolDataDirectory } from "@/utils/plugins/tools";
import type { CompanionWindowOpenInput } from "./serviceRouter";

const stateDirRelative = ".fishPet";
const stateFileRelative = ".fishPet/state.json";

function createPetDataFiles(dataDirectory: string): ToolFiles {
  const resolveSafe = (rel: string) => join(dataDirectory, rel.replace(/^[\\/]+/, ""));
  return {
    readFile: async path => Buffer.from(await readFile(resolveSafe(path))),
    access: async () => {},
    stat: async () => { throw new Error("不支持"); },
    readdir: async () => [],
    detectImageMimeType: async () => null,
    writeFile: async (path, content) => {
      await writeAtomic(resolveSafe(path), content);
    },
    mkdir: async (path, recursive) => {
      await mkdir(resolveSafe(path), { recursive: Boolean(recursive) });
    },
    rename: async () => {},
    remove: async () => {},
    copyFile: async () => {},
    importImage: async () => { throw new Error("不支持"); },
  };
}

/**
 * 宿主側 `companionWindow` 服務實作。
 * 狀態儲存於 `toolData/fishPet/.fishPet/state.json`（絕不寫入工程目錄），
 * 浮窗資產 `petSprites.json` 留在宿主側，監聽位址嚴格限定 `127.0.0.1`。
 */
export function createCompanionWindowService() {
  async function getFiles() {
    const dir = await toolDataDirectory("fishPet");
    return { dir, files: createPetDataFiles(dir) };
  }

  return {
    async loadState(signal: AbortSignal): Promise<{ state: FishPetState | null }> {
      signal.throwIfAborted();
      const { dir } = await getFiles();
      const target = join(dir, stateFileRelative);
      try {
        const raw = await readFile(target, "utf8");
        const parsed: unknown = JSON.parse(raw);
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return { state: null };
        return { state: parsed as FishPetState };
      } catch (err) {
        if ((err as NodeJS.ErrnoException)?.code === "ENOENT") return { state: null };
        return { state: null };
      }
    },

    async saveState(state: FishPetState, signal: AbortSignal): Promise<{ ok: true }> {
      signal.throwIfAborted();
      const { dir } = await getFiles();
      await mkdir(join(dir, stateDirRelative), { recursive: true });
      await writeAtomic(join(dir, stateFileRelative), JSON.stringify(state, null, 2));
      return { ok: true };
    },

    async open(input: CompanionWindowOpenInput, signal: AbortSignal): Promise<{
      running: boolean;
      url: string;
      port: number;
      nativeWindow: boolean;
    }> {
      signal.throwIfAborted();
      const { files } = await getFiles();
      const config: FishPetConfig = {
        petName: input.petName,
        appetiteRate: input.appetiteRate,
        autoOverlay: true,
        overlayPort: input.port,
      };
      const stateCopy: FishPetState = { ...input.state, recentLogs: [...input.state.recentLogs] };
      const info = await ensureOverlayServer(files, config, stateCopy);
      return {
        running: isOverlayRunning(),
        url: info.url,
        port: info.port,
        nativeWindow: info.nativeWindow,
      };
    },

    async close(signal: AbortSignal): Promise<{ running: false; closed: boolean }> {
      signal.throwIfAborted();
      const closed = await closeOverlayServer();
      return { running: false, closed };
    },

    async sync(state: FishPetState, signal: AbortSignal): Promise<{ running: boolean }> {
      signal.throwIfAborted();
      broadcastOverlayState(state);
      return { running: isOverlayRunning() };
    },

    async status(signal: AbortSignal): Promise<{ running: boolean }> {
      signal.throwIfAborted();
      return { running: isOverlayRunning() };
    },
  };
}

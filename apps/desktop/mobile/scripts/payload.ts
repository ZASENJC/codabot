import { $ } from "bun";
import { cp } from "@coda/file";
import { join, resolve } from "node:path";
import copyDocumentPackages from "../../server/scripts/copyDocumentPackages";
import copyImageRuntime from "../../server/scripts/copyImageRuntime";

const projectRoot = resolve(import.meta.dir, "../../../..");

export async function buildMobileWeb() {
  await $`${process.execPath} run build:musicAudio`.cwd(projectRoot);
  await $`${process.execPath} run build`.cwd(join(projectRoot, "apps/desktop/web"));
}

export async function copyMobilePayload(directory: string) {
  const nodeModules = join(directory, "node_modules");
  await cp(join(projectRoot, "build/web"), join(directory, "web"), { recursive: true });
  await copyImageRuntime(directory, join(nodeModules, "@silvia-odwyer/photon-node"));
  // 手机使用 anydoc WASM，构建机的原生包不能在目标设备加载。
  await copyDocumentPackages(nodeModules, false);
}

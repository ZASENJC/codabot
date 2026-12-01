import { $ } from "bun";
import { cp } from "@coda/file";
import { join, resolve } from "node:path";

const projectRoot = resolve(import.meta.dir, "../../../..");

export async function buildMobileWeb() {
  await $`${process.execPath} run build:musicAudio`.cwd(projectRoot);
  await $`${process.execPath} run build`.cwd(join(projectRoot, "apps/desktop/web"));
}

export async function copyMobilePayload(directory: string) {
  await cp(join(projectRoot, "build/web"), join(directory, "web"), { recursive: true });
}

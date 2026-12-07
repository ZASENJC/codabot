import { $ } from "bun";
import { cp } from "@coda/file";
import { join, resolve } from "node:path";

const projectRoot = resolve(import.meta.dir, "../../../..");

// Android 的前端单独输出到 build/mobile/web：发布时与同一工作树里的桌面构建（输出 build/web）同时进行也互不覆盖。
export const mobileWebDir = join(projectRoot, "build/mobile/web");

export async function buildMobileWeb() {
  await $`${process.execPath} run build`.cwd(join(projectRoot, "apps/desktop/web")).env({ ...process.env, CODA_WEB_OUT_DIR: mobileWebDir });
}

export async function copyMobilePayload(directory: string, source = join(projectRoot, "build/web")) {
  await cp(source, join(directory, "web"), { recursive: true });
}

import { $ } from "bun";
import { resolve } from "node:path";
import { appVersion } from "../../../../appVersion";

const projectDir = resolve(import.meta.dirname, "../../../..");
const liteServerDir = resolve(projectDir, "apps/lite/server");

await $`${process.execPath} build src/index.ts --target=bun --minify --define ${`process.env.appVersion:${JSON.stringify(appVersion)}`} --outdir ../../../build/liteServer`.cwd(liteServerDir);

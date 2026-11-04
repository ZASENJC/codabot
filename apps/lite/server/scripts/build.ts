import { $ } from "bun";
import { cp, rm } from "@coda/file";
import { resolve } from "node:path";
import config from "../../../../electrobun.config";

const projectDir = resolve(import.meta.dirname, "../../../..");
const liteServerDir = resolve(projectDir, "apps/lite/server");
const outDir = resolve(projectDir, "build/liteServer");

await $`${process.execPath} build src/index.ts --target=bun --minify --define ${`process.env.appVersion:${JSON.stringify(config.app.version)}`} --outdir ../../../build/liteServer`.cwd(liteServerDir);
const lyricsOutput = resolve(outDir, "lyrics");
await rm(lyricsOutput, { recursive: true, force: true });
await cp(resolve(projectDir, "packages/music/assets/lyrics"), lyricsOutput, { recursive: true });

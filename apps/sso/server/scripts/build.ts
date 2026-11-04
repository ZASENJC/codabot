import { $ } from "bun";
import { cp, rm } from "@coda/file";
import { resolve } from "node:path";
import config from "../../../../electrobun.config";

const projectDir = resolve(import.meta.dirname, "../../../..");
const ssoDir = resolve(projectDir, "apps/sso/server");
const outDir = resolve(projectDir, "build/cloudSso");

await $`${process.execPath} build src/index.ts --target=bun --minify --define ${`process.env.appVersion:${JSON.stringify(config.app.version)}`} --outdir ../../../build/cloudSso`.cwd(ssoDir);
await $`${process.execPath} build scripts/bootstrap.ts --target=bun --minify --outdir ../../../build/cloudSso`.cwd(ssoDir);
const migrationsOut = resolve(outDir, "migrations");
await rm(migrationsOut, { recursive: true, force: true });
await cp(resolve(ssoDir, "src/migrations"), migrationsOut, { recursive: true });

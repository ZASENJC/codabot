import { $ } from "bun";
import { resolve } from "node:path";

const gatewayDir = resolve(import.meta.dirname, "..");

await $`${process.execPath} build src/index.ts --target=bun --minify --outdir ../../build/gateway`.cwd(gatewayDir);

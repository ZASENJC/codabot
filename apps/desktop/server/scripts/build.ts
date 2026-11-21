import { $ } from "bun";
import { cp, mkdir, rm } from "@coda/file";
import { resolve } from "node:path";
import config from "../../../../electrobun.config";
import copyDocumentPackages from "./copyDocumentPackages";
import copyImageRuntime from "./copyImageRuntime";

const projectDir = resolve(import.meta.dirname, "../../../..");
// ACT: 团队暂不打包，恢复时取消注释。
// await $`${process.execPath} run build:teams`.cwd(projectDir);
await $`${process.execPath} run build`.cwd(resolve(projectDir, "packages/mcp"));
// ACT: Photon 与 anydoc 保留完整包及相邻的 WASM/原生文件，运行时不依赖源码目录或启动位置。
const defineFlags = [
  ["process.env.appVersion", config.app.version],
  ["process.env.codaAccountOrigin", process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? "https://auth.codabot.app"],
  ["process.env.codaGatewayOrigin", process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? "https://gateway.codabot.app"],
  ["process.env.codaWorkbenchOrigin", process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? "https://web.codabot.app"],
].flatMap(([key, value]) => ["--define", `${key}:${JSON.stringify(value)}`]);
await rm(resolve(projectDir, "build/server"), { recursive: true, force: true });
// bun build 在 Windows 上对不存在的多级 --outdir 报 ENOENT（不递归建父目录），先显式建好。
await mkdir(resolve(projectDir, "build/server"), { recursive: true });
await $`${process.execPath} build src/index.ts --target=bun --minify --external @silvia-odwyer/photon-node --external @firecrawl/anydoc --external @firecrawl/anydoc-wasm ${defineFlags} --outdir ../../../build/server`.cwd(resolve(projectDir, "apps/desktop/server"));
await $`${process.execPath} build scripts/remotePair.ts --target=bun --minify --outdir ../../../build/server`.cwd(resolve(projectDir, "apps/desktop/server"));
await copyImageRuntime(resolve(projectDir, "build/server"), resolve(projectDir, "build/server/node_modules/@silvia-odwyer/photon-node"));
await copyDocumentPackages(resolve(projectDir, "build/server/node_modules"));
const lyricsOutput = resolve(projectDir, "build/server/lyrics");
await rm(lyricsOutput, { recursive: true, force: true });
await cp(resolve(projectDir, "packages/music/assets/lyrics"), lyricsOutput, { recursive: true });
const skillsOutput = resolve(projectDir, "build/skills");
await rm(skillsOutput, { recursive: true, force: true });
await cp(resolve(projectDir, "packages/skills"), skillsOutput, { recursive: true });

import { $ } from "bun";
import { cp, mkdir, realpath, rm } from "@coda/file";
import { dirname, resolve } from "node:path";
import config from "../../../../electrobun.config";
import copyDocumentPackages from "./copyDocumentPackages";

const projectDir = resolve(import.meta.dirname, "../../../..");
const agentDirectory = dirname(await realpath(Bun.resolveSync("@earendil-works/pi-coding-agent", resolve(projectDir, "apps/desktop/server"))));
const photonDirectory = dirname(Bun.resolveSync("@silvia-odwyer/photon-node", agentDirectory));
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
const photonOutput = resolve(projectDir, "build/server/node_modules/@silvia-odwyer/photon-node");
await rm(photonOutput, { recursive: true, force: true });
await cp(photonDirectory, photonOutput, { recursive: true });
await copyDocumentPackages(resolve(projectDir, "build/server/node_modules"));
const lyricsOutput = resolve(projectDir, "build/server/lyrics");
await rm(lyricsOutput, { recursive: true, force: true });
await cp(resolve(projectDir, "packages/music/assets/lyrics"), lyricsOutput, { recursive: true });
const skillsOutput = resolve(projectDir, "build/skills");
await rm(skillsOutput, { recursive: true, force: true });
await cp(resolve(projectDir, "packages/skills"), skillsOutput, { recursive: true });

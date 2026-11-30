import { access, constants, cp, lstat, mkdir, realpath, rm, writeAtomic } from "@coda/file";
import { basename, isAbsolute, relative, resolve, sep } from "node:path";
import { $ } from "bun";
import config from "./desktopConfig";
import { bunLayout } from "./releaseShared";

export default async function stage(repo: string) {
  const root = resolve(repo, "build/tauri");
  const assets = resolve(root, "app");
  const helper = process.env.CODA_DESKTOP_UPDATE_HELPER;
  const helperName = process.platform === "win32" ? "codaUpdate.exe" : "codaUpdate";
  if (helper !== undefined) {
    if (!isAbsolute(helper) || basename(helper) !== helperName || !(await lstat(helper)).isFile()) throw new Error("更新助手須為本平台已編譯的一般檔案");
    if (process.platform !== "win32") await access(helper, constants.X_OK);
    const location = relative(root, await realpath(helper));
    if (!isAbsolute(location) && location !== ".." && !location.startsWith(`..${sep}`)) throw new Error("請勿將更新助手預放在即將重建的 stage");
  }
  await rm(root, { recursive: true, force: true });
  await mkdir(resolve(root, "bin"), { recursive: true });
  await mkdir(assets, { recursive: true });
  {
    const suffix = process.platform === "win32" ? ".exe" : "";
    const target = process.env.CARGO_TARGET_DIR || resolve(repo, "target");
    await $`cargo build --release --locked -p coda-desktop --features forwarder --bin coda-job`.cwd(repo).env({
      ...process.env, CARGO_TARGET_DIR: target, TAURI_CONFIG: JSON.stringify({ version: config.app.version }),
    });
    await cp(resolve(target, `release/coda-job${suffix}`), resolve(assets, `shellJob${suffix}`));
  }
  const bundle = await Bun.build({
    entrypoints: [resolve(repo, "apps/desktop/shell/src/sidecar.ts")],
    tsconfig: resolve(repo, "apps/desktop/shell/tsconfig.json"), outdir: assets,
    target: "bun", minify: true, define: config.build.bun.define, external: config.build.bun.external,
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, "Bun 桌面服務未能打包");
  const copy = (source: string, target: string) => cp(resolve(repo, source), resolve(assets, target), { recursive: true, dereference: true });
  await Promise.all([
    ...(helper ? [cp(helper, resolve(assets, helperName))] : []),
    cp(process.execPath, resolve(root, "bin", process.platform === "win32" ? "bun.exe" : "bun"), { dereference: true }),
    ...["web", "mcp", "nodes", "tools", "toolsV2", "agents", "ext", "modules"].map(name => copy(`build/${name}`, name)),
    copy("packages/skills", "skills"), copy("packages/music/assets/lyrics", "lyrics"),
    copy("build/desktop/photon", "node_modules/@silvia-odwyer/photon-node"),
    copy("build/desktop/imageWorker.cjs", "imageWorker.cjs"),
    copy("build/desktop/node_modules/@firecrawl", "node_modules/@firecrawl"),
    ...(process.platform === "darwin" ? ["audioTranscriber", "systemAudioTap"].map(name => copy(`build/desktop/native/${name}`, name)) : []),
  ]);
  const hash = process.env.CODA_DESKTOP_BUILD_HASH ?? crypto.randomUUID().replaceAll("-", "");
  if (!/^[a-zA-Z0-9]{1,64}$/.test(hash)) throw new Error("桌面建置識別無效");
  await writeAtomic(resolve(root, "version.json"), JSON.stringify({
    identifier: config.app.identifier, channel: process.env.CODA_DESKTOP_BUILD_HASH ? "stable" : "dev",
    version: config.app.version, hash, name: "CodaBot", updateTrack: "tauri", layoutVersion: bunLayout, baseUrl: config.release.baseUrl,
  }));
}

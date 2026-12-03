import { access, constants, cp, lstat, mkdir, realpath, rm, writeAtomic } from "@coda/file";
import { basename, isAbsolute, relative, resolve, sep } from "node:path";
import config from "./desktopConfig";
import { nativeLayout } from "./releaseShared";

export default async function stage(repo: string) {
  const root = resolve(repo, "build/tauri");
  const assets = resolve(root, "app");
  const profile = config.app;
  const helper = process.env.CODA_DESKTOP_UPDATE_HELPER;
  const helperName = process.platform === "win32" ? "codaUpdate.exe" : "codaUpdate";
  if (helper !== undefined) {
    if (!isAbsolute(helper) || basename(helper) !== helperName || !(await lstat(helper)).isFile()) throw new Error("更新助手須為本平台已編譯的一般檔案");
    if (process.platform !== "win32") await access(helper, constants.X_OK);
    const location = relative(root, await realpath(helper));
    if (!isAbsolute(location) && location !== ".." && !location.startsWith(`..${sep}`)) throw new Error("請勿將更新助手預放在即將重建的 stage");
  }
  await rm(root, { recursive: true, force: true });
  await mkdir(assets, { recursive: true });
  const copy = (source: string, target: string) => cp(resolve(repo, source), resolve(assets, target), { recursive: true, dereference: true });
  const directories = [
    "web",
    ...(profile.copyWorkAssets ? ["nodes", "agents", "ext"] : []),
  ];
  await Promise.all([
    ...(helper ? [cp(helper, resolve(assets, helperName))] : []),
    ...directories.map(name => copy(`build/${name}`, name)),
    ...(profile.copySkills ? [copy("packages/skills", "skills")] : []),
    copy("packages/music/assets/lyrics", "lyrics"),
    ...(process.platform === "darwin" ? ["audioTranscriber", "systemAudioTap", "systemOcr"].map(name => copy(`build/desktop/native/${name}`, name)) : []),
  ]);
  const hash = process.env.CODA_DESKTOP_BUILD_HASH ?? crypto.randomUUID().replaceAll("-", "");
  if (!/^[a-zA-Z0-9]{1,64}$/.test(hash)) throw new Error("桌面建置識別無效");
  await writeAtomic(resolve(root, "version.json"), JSON.stringify({
    identifier: profile.identifier,
    channel: process.env.CODA_DESKTOP_BUILD_HASH ? "stable" : "dev",
    version: profile.version,
    hash,
    name: profile.topDirOther,
    product: profile.product,
    updateTrack: "tauri",
    layoutVersion: nativeLayout,
    baseUrl: config.release.baseUrl,
  }), { mode: 0o644 });
}

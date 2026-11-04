import { resolve } from "node:path";

const assets = new Set(["jaHomophones.txt", "jaReadingsV1.txt", "jaCostsV1.bin"]);
const fromSource = import.meta.path.endsWith(".ts");
// 源码位于 packages/musicServer/src，构建产物位于 build/server 或 build/liteServer。
const root = process.env.CODA_LYRICS_ROOT
  || (fromSource ? resolve(import.meta.dirname, "../../../packages/music/assets/lyrics") : resolve(import.meta.dirname, "lyrics"));

export function lyricsAssetPath(asset: string) {
  if (!assets.has(asset)) throw Object.assign(new Error("歌词资源不存在"), { status: 404 });
  return resolve(root, asset);
}

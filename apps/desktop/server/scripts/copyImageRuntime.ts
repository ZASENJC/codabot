import { cp, rm } from "@coda/file";
import { dirname, resolve } from "node:path";

// 每种宿主都将独立 worker 放在主 bundle 旁边，Photon 按包位置读取相邻 WASM。
export default async function copyImageRuntime(outdir: string, photonOutput: string) {
  const source = dirname(Bun.resolveSync("@silvia-odwyer/photon-node", import.meta.dir));
  const result = await Bun.build({
    entrypoints: [resolve(import.meta.dir, "../src/utils/image/imageWorker.ts")], outdir,
    target: "node", format: "cjs", naming: "imageWorker.cjs", minify: true, external: ["@silvia-odwyer/photon-node"],
  });
  if (!result.success) throw new AggregateError(result.logs, "图片处理线程打包失败");
  await rm(photonOutput, { recursive: true, force: true });
  await cp(source, photonOutput, { recursive: true });
}

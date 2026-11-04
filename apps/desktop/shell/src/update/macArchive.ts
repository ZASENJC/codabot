import { t } from "@coda/server-kit/i18n";
import { createHash } from "node:crypto";
import { lstatSync, rmSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { join } from "node:path";

type macUpdater = { updateInfo(): { hash?: string } | undefined; appDataFolder(): Promise<string> };

// 2.0 与 Intel 1.18.1 的 SDK 都把待安装包放在 appDataFolder/self-extraction/<hash>.tar，并直接从该文件安装。
export default function createMacArchiveVerifier(updater: macUpdater) {
  return async function verifyPrepared(tarSha256: string) {
    const hash = updater.updateInfo()?.hash;
    if (!hash || !/^[a-zA-Z0-9]{1,64}$/.test(hash)) throw new Error(t`请先下载当前版本的更新包`);
    const archivePath = join(await updater.appDataFolder(), "self-extraction", `${hash}.tar`);
    if (!lstatSync(archivePath, { throwIfNoEntry: false })?.isFile()) throw new Error(t`请先下载当前版本的更新包`);
    const digest = createHash("sha256");
    for await (const chunk of file(archivePath).stream()) digest.update(chunk);
    if (digest.digest("hex") === tarSha256) return;
    // SDK 只凭文件名复用缓存，删除后重试才会真正重新下载。
    rmSync(archivePath, { force: true });
    throw new Error(t`更新包与签名不一致，已丢弃，请重新下载`);
  };
}

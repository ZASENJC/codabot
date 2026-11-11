import { t } from "@coda/server-kit/i18n";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, rmSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { join } from "node:path";

type macUpdater = {
  getLocalInfo(): Promise<{ hash: string }>;
  updateInfo(): { hash?: string } | undefined;
  appDataFolder(): Promise<string>;
};

// Electrobun SDK 把待安装包放在 appDataFolder/self-extraction/<hash>.tar，并直接从该文件安装。
export default function createMacArchiveVerifier(updater: macUpdater) {
  return async function verifyPrepared(tarSha256: string) {
    const hash = updater.updateInfo()?.hash;
    if (!hash || !/^[a-zA-Z0-9]{1,64}$/.test(hash)) {
      throw Object.assign(new Error(t`请先下载当前版本的更新包`), { status: 400 });
    }
    const extractionDir = join(await updater.appDataFolder(), "self-extraction");
    const archivePath = join(extractionDir, `${hash}.tar`);
    if (!lstatSync(archivePath, { throwIfNoEntry: false })?.isFile()) {
      throw Object.assign(new Error(t`请先下载当前版本的更新包`), { status: 400 });
    }
    const digest = createHash("sha256");
    for await (const chunk of file(archivePath).stream()) digest.update(chunk);
    if (digest.digest("hex") === tarSha256) return;
    // 清理不匹配的归档、prepared 记录与本地旧基线 tar（使同源重试绕过可能失配的补丁链改走完整包）；删除失败保留原文件系统错误。
    const preparedPath = join(extractionDir, ".electrobun-prepared-update.json");
    rmSync(archivePath, { force: true });
    rmSync(preparedPath, { force: true });
    if (existsSync(archivePath) || existsSync(preparedPath)) {
      throw Object.assign(new Error(t`无法清理损坏的更新包缓存，请检查目录权限后重试`), { status: 409, localFailure: true });
    }
    const localHash = (await updater.getLocalInfo()).hash;
    if (localHash && localHash !== hash && /^[a-zA-Z0-9]{1,64}$/.test(localHash)) {
      const baselinePath = join(extractionDir, `${localHash}.tar`);
      rmSync(baselinePath, { force: true });
      if (existsSync(baselinePath)) {
        throw Object.assign(new Error(t`无法清理旧版本补丁基线缓存，请检查目录权限后重试`), { status: 409, localFailure: true });
      }
    }
    throw Object.assign(new Error(t`更新包与签名不一致，已丢弃，请重新下载`), {
      status: 409,
      code: "UPDATE_ARCHIVE_MISMATCH",
    });
  };
}

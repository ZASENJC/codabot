import { createHash, createPublicKey, verify } from "node:crypto";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { createZstdDecompress } from "node:zlib";
import { constants, copyFileSync, createWriteStream, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { compareVersions } from "./releaseShared";

// 兩種外殼的清單格式相同，不能只信任環境變數或可省略的快照標記。
export async function archiveRuntime(path: string, platform: string, signedSha?: string) {
  const scratch = mkdtempSync(join(tmpdir(), "codaBridge-"));
  const tar = join(scratch, "app.tar");
  try {
    const sha = createHash("sha256");
    let size = 0;
    await pipeline(Readable.from(file(path).stream()), createZstdDecompress(), new Transform({
      transform(bytes: Buffer, _encoding, next) {
        size += bytes.length;
        if (signedSha && size > 1024 ** 3) return next(new Error("橋接歸檔過大"));
        if (signedSha) sha.update(bytes);
        next(null, bytes);
      },
    }), createWriteStream(tar, { flags: "wx", mode: 0o600 }));
    if (!size || (signedSha && sha.digest("hex") !== signedSha)) throw new Error("凍結歸檔不符已簽摘要");
    const resources = platform === "macos" ? "Coda Bot.app/Contents/Resources" : "CodaBot/Resources";
    const tool = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
    const names = new Set(execFileSync(tool, ["-tf", tar], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: 60000, maxBuffer: 16 * 1024 ** 2 }).split(/\r?\n/));
    if (names.has(`${resources}/app/sidecar.js`)) return "tauri";
    if (!names.has(`${resources}/main.js`)) throw new Error("無法辨識候選歸檔的外殼，拒絕發布");
    return names.has(`${resources}/app/codaUpdate${platform === "win" ? ".exe" : ""}`) ? "bridge" : "electrobun";
  } finally { rmSync(scratch, { recursive: true, force: true }); }
}

// 來源可被別的建置刷新。先複製到本次私有目錄，之後只驗、只使用該副本。
export default async function bridgeAssets(source: string, directory: string, bridgeVersion: string, nextVersion: string, manifests: string[], keys: string) {
  if (compareVersions(bridgeVersion, nextVersion) >= 0) throw new Error("最後橋接版本須低於 Tauri 版本");
  mkdirSync(directory, { mode: 0o700 });
  const names = readdirSync(source, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
  const output: string[] = [];
  const read = (name: string, limit: number) => {
    const path = join(directory, name);
    if (!names.includes(name) || lstatSync(path).size > limit) throw new Error(`凍結的橋接檔遺失或過大：${name}`);
    return JSON.parse(readFileSync(path, "utf8"));
  };
  for (const manifestName of manifests) {
    const match = /^stable-(macos-arm64|win-x64|linux-x64)-update\.json$/.exec(manifestName);
    if (!match) throw new Error("橋接資產只能使用已選平台原有的 stable 前綴");
    const [platform, arch] = match[1]!.split("-");
    const prefix = `stable-${platform}-${arch}-`;
    const archive = `${prefix}CodaBot${platform === "macos" ? ".app" : ""}.tar.zst`;
    const signature = `${prefix}update.sig.json`;
    const group = [archive, ...names.filter(n => n.startsWith(prefix) && /^[a-zA-Z0-9]{1,64}\.patch$/.test(n.slice(prefix.length))), signature, manifestName];
    for (const name of group) copyFileSync(join(source, name), join(directory, name), constants.COPYFILE_EXCL);
    const manifest = read(manifestName, 65536);
    const envelope = read(signature, 16384);
    if (envelope.schemaVersion !== 1 || typeof envelope.payload !== "string" || typeof envelope.signature !== "string" ||
      !keys.split(",").map(k => k.trim()).filter(Boolean).some(x => verify(null, Buffer.from(envelope.payload),
        createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" }), Buffer.from(envelope.signature, "base64")))) {
      throw new Error(`橋接版簽名不符：${signature}`);
    }
    const payload = JSON.parse(envelope.payload);
    if (!names.includes(archive) || manifest.artifact?.file !== archive || payload.version !== bridgeVersion ||
      payload.identifier !== "local.coda.desktop" || payload.channel !== "stable" || payload.platform !== platform || payload.arch !== arch ||
      typeof payload.hash !== "string" || !/^[A-Za-z0-9]{1,64}$/.test(payload.hash) ||
      ["version", "identifier", "channel", "platform", "arch", "hash"].some(key => payload[key] !== manifest[key])) {
      throw new Error(`清單並非已選平台的指定最後橋接版：${manifestName}`);
    }
    if (typeof payload.tarSha256 !== "string" || !/^[a-f0-9]{64}$/.test(payload.tarSha256) ||
      await archiveRuntime(join(directory, archive), platform!, payload.tarSha256) !== "bridge") throw new Error("不是含更新助手的已簽橋接版");
    output.push(...group.map(n => join(directory, n)));
  }
  return output;
}

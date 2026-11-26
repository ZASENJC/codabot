import { execFileSync } from "node:child_process";
import { createHash, generateKeyPairSync } from "node:crypto";
import { createWriteStream, mkdtempSync, readdirSync, readFileSync, rmSync, writeAtomicSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { parseArgs } from "node:util";
import { createZstdDecompress } from "node:zlib";
import type { desktopReleasePayload } from "@coda/contracts/desktop";
import desktopConfig from "./desktopConfig";
import { releaseArchive, targets, versionPattern } from "./releaseShared";
import { loadSigningKey, signPayload } from "./updateSigning";

const { values, positionals } = parseArgs({ allowPositionals: true, options: { generate: { type: "boolean" } } });
if (positionals.length !== 1) throw new Error("用法：bun run sign:update <产物目录>；生成密钥：bun run sign:update --generate <私钥文件>");

if (values.generate) {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  // ACT: 私钥只新建不覆盖，避免误删正在使用的签名密钥。
  writeAtomicSync(resolve(positionals[0]!), privateKey.export({ type: "pkcs8", format: "pem" }).toString(), { exclusive: true, mode: 0o600 });
  console.log(`私钥已写入 ${resolve(positionals[0]!)}，请保存到 CODA_UPDATE_SIGNING_KEY Secret 后妥善离线备份。`);
  console.log(`公钥（追加到 CODA_DESKTOP_UPDATE_PUBLIC_KEYS，多把用英文逗号分隔）：${publicKey.export({ format: "jwk" }).x}`);
  process.exit(0);
}

const privateKey = loadSigningKey();

// 签名前核对归档本身。相同的 Ed25519 信任根也曾用于旧端，单改文件名不能使旧程序成为 Tauri 更新包。
async function tarSha256(path: string, manifest: Omit<desktopReleasePayload, "tarSha256">) {
  const limit = 1024 ** 3;
  const archive = file(path);
  if (!archive.size || archive.size > limit) throw new Error("Tauri 完整包为空或超过 1 GiB");
  const scratch = mkdtempSync(join(tmpdir(), "codaSign-"));
  const tar = join(scratch, "app.tar");
  const digest = createHash("sha256");
  let size = 0;
  try {
    await pipeline(Readable.from(archive.stream()), createZstdDecompress(), new Transform({
      transform(chunk: Buffer, _encoding, callback) {
        size += chunk.length;
        if (size > limit) return callback(new Error("未压缩的 Tauri 完整包超过 1 GiB"));
        digest.update(chunk);
        callback(null, chunk);
      },
    }), createWriteStream(tar, { flags: "wx", mode: 0o600 }));
    const resources = manifest.platform === "macos" ? "Coda Bot.app/Contents/Resources" : "CodaBot/Resources";
    const helper = manifest.platform === "win" ? "codaUpdate.exe" : "codaUpdate";
    const tool = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe") : "tar";
    execFileSync(tool, ["-tf", "app.tar", `${resources}/app/sidecar.js`, `${resources}/app/${helper}`], { cwd: scratch });
    const built = JSON.parse(execFileSync(tool, ["-xOf", "app.tar", `${resources}/version.json`], { cwd: scratch, encoding: "utf8", maxBuffer: 65536 }));
    if (built.updateTrack !== "tauri" || built.identifier !== manifest.identifier || built.channel !== manifest.channel ||
        built.version !== manifest.version || built.hash !== manifest.hash) throw new Error("归档内 Tauri 版本信息与发布清单不一致");
    return digest.digest("hex");
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

const directory = resolve(positionals[0]!);
const names = readdirSync(directory, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
const manifests = Object.values(targets).flatMap(target => target.manifest && names.includes(target.manifest) ? [target.manifest] : []);
if (!manifests.length) throw new Error("产物目录缺少 Tauri 更新清单。");
for (const name of manifests) {
  const manifest = JSON.parse(readFileSync(join(directory, name), "utf8"));
  const [, platform, arch] = name.split("-");
  if (manifest.schemaVersion !== 1 || manifest.platform !== platform || manifest.arch !== arch || manifest.channel !== "stable" ||
      manifest.identifier !== desktopConfig.app.identifier || typeof manifest.version !== "string" || !versionPattern.test(manifest.version) ||
      typeof manifest.hash !== "string" || !/^[a-zA-Z0-9]{1,64}$/.test(manifest.hash)) throw new Error(`Tauri 更新清单无效：${name}`);
  const archiveName = releaseArchive(name);
  if (manifest.artifact?.file !== archiveName || !names.includes(archiveName)) throw new Error(`更新清单的归档无效：${name}`);
  const release = { identifier: manifest.identifier, channel: manifest.channel, platform: manifest.platform, arch: manifest.arch, version: manifest.version, hash: manifest.hash };
  const payload: desktopReleasePayload = { ...release, tarSha256: await tarSha256(join(directory, archiveName), release) };
  const signature = name.replace(/\.json$/, ".sig.json");
  writeAtomicSync(join(directory, signature), JSON.stringify(signPayload(payload, privateKey)), { mode: 0o644 });
  console.log(`已签名 ${signature}：${payload.version}，hash=${payload.hash}，tar sha256=${payload.tarSha256}`);
}

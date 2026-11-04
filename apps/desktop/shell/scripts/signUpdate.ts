import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from "node:crypto";
import { readdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { join, resolve } from "node:path";
import { Readable, Writable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { parseArgs } from "node:util";
import { createZstdDecompress } from "node:zlib";
import type { desktopReleasePayload, desktopReleaseSignature } from "@coda/contracts/desktop";
import desktopConfig from "../../../../electrobun.config";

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

const signingKey = process.env.CODA_UPDATE_SIGNING_KEY?.trim();
if (!signingKey) throw new Error("请通过 CODA_UPDATE_SIGNING_KEY 提供 PEM 格式的 Ed25519 私钥。");
const privateKey = createPrivateKey(signingKey);
if (privateKey.asymmetricKeyType !== "ed25519") throw new Error("更新签名私钥必须是 Ed25519。");
const publicKey = createPublicKey(privateKey).export({ format: "jwk" }).x!;
const trustedKeys = (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(key => key.trim()).filter(Boolean);
// 构建与签名读取同一配置，提前拦下客户端无法验证的签名。
if (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS !== undefined && !trustedKeys.includes(publicKey)) {
  throw new Error("签名私钥对应的公钥不在 CODA_DESKTOP_UPDATE_PUBLIC_KEYS 中，客户端将拒绝此签名。");
}

async function tarSha256(path: string) {
  const digest = createHash("sha256");
  await pipeline(Readable.from(file(path).stream()), createZstdDecompress(), new Writable({
    write(chunk: Buffer, encoding, callback) {
      digest.update(chunk);
      callback();
    },
  }));
  return digest.digest("hex");
}

const directory = resolve(positionals[0]!);
const names = readdirSync(directory, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
const manifests = names.filter(name => name.endsWith("-update.json"));
if (!manifests.length) throw new Error("产物目录中没有 *-update.json。");
for (const manifestName of manifests) {
  const parts = /^([a-z]+)-(win|macos)-(x64|arm64)-update\.json$/.exec(manifestName);
  const manifest = JSON.parse(readFileSync(join(directory, manifestName), "utf8"));
  if (!parts || manifest.platform !== parts[2] || manifest.arch !== parts[3]
    || (manifest.channel ?? parts[1]) !== parts[1] || (manifest.identifier ?? desktopConfig.app.identifier) !== desktopConfig.app.identifier
    || typeof manifest.version !== "string" || !/^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/.test(manifest.version)
    || typeof manifest.hash !== "string" || !/^[a-zA-Z0-9]{1,64}$/.test(manifest.hash)) {
    throw new Error(`更新清单的应用标识、渠道、平台、版本或 Hash 无效：${manifestName}`);
  }
  const prefix = manifestName.slice(0, -"update.json".length);
  // ACT: 与发布器一致，仅 Intel Mac 1.18.1 旧清单从同前缀 .app.tar.zst 推断归档。
  const archives = manifest.artifact === undefined && manifest.platform === "macos" && manifest.arch === "x64"
    ? names.filter(name => name.startsWith(prefix) && name.endsWith(".app.tar.zst")) : [manifest.artifact?.file];
  const archiveName = archives[0];
  if (archives.length !== 1 || typeof archiveName !== "string" || !archiveName.startsWith(prefix) || !archiveName.endsWith(".tar.zst") || !names.includes(archiveName)) {
    throw new Error(`更新清单引用的完整更新包不存在：${manifestName}`);
  }
  const payload: desktopReleasePayload = {
    identifier: desktopConfig.app.identifier, channel: parts[1]!, platform: manifest.platform, arch: manifest.arch,
    version: manifest.version, hash: manifest.hash, tarSha256: await tarSha256(join(directory, archiveName)),
  };
  const text = JSON.stringify(payload);
  const signed: desktopReleaseSignature = { schemaVersion: 1, payload: text, signature: sign(null, Buffer.from(text), privateKey).toString("base64") };
  writeAtomicSync(join(directory, `${prefix}update.sig.json`), JSON.stringify(signed), { mode: 0o644 });
  console.log(`已签名 ${prefix}update.sig.json：${payload.version}，hash=${payload.hash}，tar sha256=${payload.tarSha256}`);
}

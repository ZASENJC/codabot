// 本地全链路发布：归集各平台已构建产物 → 逐目录签名 → 按 CI 顺序上传 R2 → 创建 GitHub Release。
// 用法：bun run apps/desktop/shell/scripts/releaseLocal.ts <版本号> [target,...]
//   target 子集：macArm64 windowsX64 linuxX64 androidArm64；缺省为 releases/ 下已有的全部平台。
// 环境：CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE、CODA_DESKTOP_UPDATE_PUBLIC_KEYS、
//   CODA_UPDATE_S3_ACCESS_KEY_ID、CODA_UPDATE_S3_SECRET_ACCESS_KEY、CODA_UPDATE_S3_ENDPOINT、
//   CODA_UPDATE_S3_TARGET=s3://<桶>/<目录>、gh 已登录或 GH_TOKEN、rclone（用于带 Cache-Control 的上传）。
// 分工（本地发布固定编排）：macOS 与 Android 在本机 macOS 构建，Windows 在 Windows 构建机 构建，
//   Linux 在 Linux 构建机（原生 x64，scripts/linuxRelease.sh）构建；详见 docs/development.md「自构建链路发布」；各平台把 build/desktop/releases/<target>/<version>/
//   放回本机对应位置后统一在本机执行本脚本签名、上传与建 Release。
// GitHub Release 只带安装包（dmg/exe/deb/apk）；stable-* 更新清单/签名/补丁/完整包只传 R2 主源，不进 Release。

import { $ } from "bun";
import { existsSync, mkdirSync, readdirSync, readFileSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { execFileSync } from "node:child_process";
import { createPrivateKey, createPublicKey } from "node:crypto";

const { positionals } = parseArgs({ allowPositionals: true });
const version = positionals[0];
const targetArg = positionals[1];
if (!version || !/^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/.test(version)) {
  throw new Error("用法：bun run apps/desktop/shell/scripts/releaseLocal.ts <版本号> [macArm64,windowsX64,...]");
}

const projectDir = resolve(import.meta.dirname, "../../../..");
const releasesRoot = join(projectDir, "build/desktop/releases");
const S3_ENDPOINT = (process.env.CODA_UPDATE_S3_ENDPOINT ?? "https://<R2 账号 ID>.r2.cloudflarestorage.com").replace(/\/+$/, "");
const S3_TARGET = (process.env.CODA_UPDATE_S3_TARGET ?? "s3://coda-updates/desktop").replace(/\/+$/, "");
const bucketMatch = /^s3:\/\/([^/]+)\/?(.*)$/.exec(S3_TARGET);
if (!bucketMatch) throw new Error("CODA_UPDATE_S3_TARGET 须为 s3://<桶>/<目录>");
const bucket = bucketMatch[1]!;
const s3Dir = bucketMatch[2] ? `${bucketMatch[2].replace(/\/+$/, "")}/` : "";

const accessKeyId = process.env.CODA_UPDATE_S3_ACCESS_KEY_ID ?? process.env.AWS_ACCESS_KEY_ID;
const secretAccessKey = process.env.CODA_UPDATE_S3_SECRET_ACCESS_KEY ?? process.env.AWS_SECRET_ACCESS_KEY;
if (!accessKeyId || !secretAccessKey) throw new Error("缺少 CODA_UPDATE_S3_ACCESS_KEY_ID / CODA_UPDATE_S3_SECRET_ACCESS_KEY（或 AWS_*）。");

const signingKey = process.env.CODA_UPDATE_SIGNING_KEY?.trim()
  ?? (process.env.CODA_UPDATE_SIGNING_KEY_FILE ? readFileSync(resolve(process.env.CODA_UPDATE_SIGNING_KEY_FILE), "utf8").trim() : "");
if (!signingKey) throw new Error("缺少 CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE。");
const publicKeys = (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(k => k.trim()).filter(Boolean);
const privateKey = createPrivateKey(signingKey);
const publicKey = createPublicKey(privateKey).export({ format: "jwk" }).x!;
if (publicKeys.length && !publicKeys.includes(publicKey)) {
  throw new Error("签名私钥对应的公钥不在 CODA_DESKTOP_UPDATE_PUBLIC_KEYS 中。");
}

const targetMap: Record<string, { label: string; installer: (n: string) => boolean }> = {
  windowsX64: { label: "Windows", installer: n => n === `coda-${version}-Setup.exe` },
  macArm64: { label: "macOS ARM64", installer: n => n === "macos-arm64-CodaBot.dmg" },
  linuxX64: { label: "Linux x64", installer: n => n === `coda-${version}-linux-x64.deb` },
  androidArm64: { label: "Android ARM64", installer: n => n === `coda-${version}-android-arm64.apk` },
};

// 归集平台产物目录。
const requested = targetArg ? targetArg.split(",").map(s => s.trim()).filter(Boolean) : undefined;
const dirs: { target: string; dir: string; files: string[] }[] = [];
for (const [target, info] of Object.entries(targetMap)) {
  if (requested && !requested.includes(target)) continue;
  const dir = join(releasesRoot, target, version);
  if (!existsSync(dir)) {
    if (requested) throw new Error(`平台 ${target} 的产物目录不存在：${dir}`);
    continue;
  }
  const files = readdirSync(dir, { withFileTypes: true }).filter(e => e.isFile()).map(e => e.name);
  if (!files.length) continue;
  const installerCount = files.filter(info.installer).length;
  if (installerCount !== 1) throw new Error(`${info.label} 安装包应为 1 个，实际 ${installerCount}：${dir}`);
  dirs.push({ target, dir, files });
}
if (!dirs.length) throw new Error(`没有找到 ${version} 的任何平台产物（${releasesRoot}/<target>/${version}/）。`);
console.log(`发布 ${version}：${dirs.map(d => `${d.target}(${d.files.length})`).join(" + ")}`);

// 逐目录签名（sign:update 只认单个 *-update.json 的目录）。
// 桌面平台逐目录签名（Android 只有 APK、无更新清单，跳过签名；CI 同样不签）。
for (const { dir, files } of dirs) {
  const manifests = files.filter(n => n.endsWith("-update.json"));
  if (!manifests.length) continue; // androidArm64 等无清单平台
  if (manifests.length !== 1) throw new Error(`${dir} 须恰好包含一个 *-update.json，实际 ${manifests.length}`);
  if (!files.some(n => n.endsWith("-update.sig.json"))) {
    await $`bun run ${resolve(projectDir, "apps/desktop/shell/scripts/signUpdate.ts")} ${dir}`
      .env({ ...process.env, CODA_UPDATE_SIGNING_KEY: signingKey });
  }
}

// rclone 上传：按 CI 顺序——先安装包/完整包/补丁（no-cache）→ 签名（no-store）→ 清单（no-store）。
function rcloneDest(name: string) {
  return `:s3:${bucket}/${s3Dir}${name}`;
}
async function upload(localPath: string, cacheControl: string) {
  const name = basename(localPath);
  const args = [
    "copyto", localPath, rcloneDest(name),
    "--s3-provider", "Cloudflare",
    "--s3-access-key-id", accessKeyId,
    "--s3-secret-access-key", secretAccessKey,
    "--s3-endpoint", S3_ENDPOINT,
    "--s3-no-check-bucket",
    "--header-upload", `Cache-Control: ${cacheControl}`,
    "--quiet",
  ];
  const result = Bun.spawn(["rclone", ...args], { stdout: "inherit", stderr: "inherit" });
  if (await result.exited !== 0) throw new Error(`rclone 上传失败：${name}`);
  console.log(`已上传 ${name}`);
}
const all = dirs.flatMap(({ dir, files }) => files.map(n => ({ path: join(dir, n), name: n })));
for (const { path, name } of all.filter(x => !x.name.endsWith("-update.json") && !x.name.endsWith("-update.sig.json"))) await upload(path, "no-cache");
for (const { path } of all.filter(x => x.name.endsWith("-update.sig.json"))) await upload(path, "no-store");
for (const { path } of all.filter(x => x.name.endsWith("-update.json"))) await upload(path, "no-store");

// 生成 GitHub Release 正文（沿用 CI 逻辑：取最近一个含所选平台安装包的非草稿 release 作上一版）。
const allInstallers = dirs.map(d => targetMap[d.target]!.installer);
const releasesJson = execFileSync("gh", ["api", "repos/{owner}/{repo}/releases?per_page=100", "--jq", "[.[] | {tag_name, draft, created_at, assets: [.assets[].name]}]"], { cwd: projectDir, encoding: "utf8" });
const releases: { tag_name: string; draft: boolean; created_at: string; assets: string[] }[] = JSON.parse(releasesJson);
const currentTag = `v${version}`;
let previousRef = "";
const previous = releases
  .filter(r => !r.draft && r.tag_name !== currentTag)
  .find(r => allInstallers.some(fn => r.assets.some(a => fn(a))));
if (previous) previousRef = execFileSync("git", ["rev-list", "-n", "1", previous.tag_name], { cwd: projectDir, encoding: "utf8" }).trim();
const range = previousRef ? `${previousRef}..HEAD` : "HEAD";
const subjects = execFileSync("git", ["log", "--no-merges", "--reverse", "--format=%s", range], { cwd: projectDir, encoding: "utf8" })
  .split("\n").map(s => s.replace(/[\p{Extended_Pictographic}️‍]/gu, "").replace(/[ \t]{2,}/g, " ").trim()).filter(Boolean);
const features: string[] = [], fixes: string[] = [], fallbacks: string[] = [];
for (const raw of subjects) {
  const bump = /^chore(?:\([^)]*\))?:\s*推进版本至\s+\S+(?:\s*并(.+))?$/i.exec(raw);
  if (bump) { if (bump[1]) fallbacks.push(bump[1].trim()); continue; }
  const m = /^([a-z]+)(?:\([^)]*\))?!?:\s*(.+)$/i.exec(raw);
  const type = m ? m[1].toLowerCase() : "feat";
  const text = (m ? m[2] : raw).trim();
  if (!text || type === "docs" || type === "test") continue;
  if (type === "fix") fixes.push(text); else if (["feat", "perf", "refactor"].includes(type)) features.push(text); else fallbacks.push(text);
}
if (!features.length && !fixes.length) features.push(...fallbacks);
const bodyLines = [`## ${version}`];
if (features.length) bodyLines.push("", "### Features", ...features.map(x => `- ${x}`));
if (fixes.length) bodyLines.push("", "### Bug Fixes", ...fixes.map(x => `- ${x}`));
mkdirSync(join(projectDir, "build"), { recursive: true });
const bodyPath = join(projectDir, "build", `releaseBody-${version}.md`);
await file(bodyPath).write(bodyLines.join("\n") + "\n");

// 组装 Release 资产：只带安装包（dmg/exe/deb/apk）；stable-* 更新清单/签名/补丁/完整包只传 R2，不进 Release。
const isInstaller = dirs.map(d => targetMap[d.target]!.installer);
const assetFiles = all.filter(x => isInstaller.some(fn => fn(x.name))).map(x => x.path);
const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: projectDir, encoding: "utf8" }).trim();
const isComplete = Object.keys(targetMap).every(t => dirs.some(d => d.target === t));
const args = ["release", "create", currentTag,
  "--target", head,
  "--title", `Coda Bot v${version}`,
  "--notes-file", bodyPath,
  "--verify-tag",
  ...(version.includes("-") ? ["--prerelease"] : []),
  ...(version.includes("-") || !isComplete ? ["--latest=false"] : ["--latest"]),
  ...assetFiles];
execFileSync("gh", args, { cwd: projectDir, stdio: "inherit" });
console.log(`\n完成：GitHub Release ${currentTag}（${dirs.map(d => d.target).join(" + ")}），${all.length} 个文件已上传 ${S3_TARGET}`);

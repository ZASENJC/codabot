// 发布：校验产物 → 版本闸门 → 签名清单与工作台包 → 草稿 Release（安装包 + SHA256SUMS）→ 上传 R2 → 公开 Release
// → 核对 latest → GitHub 备源 → 说明缺中英文时写提醒 issue。CI 与自构建两条链路都只经这里发布。
// 用法：bun apps/desktop/shell/scripts/publishRelease.ts <版本号> [平台,...] [--source ci|selfBuild] [--artifacts <目录>] [--commit <提交>]
//   产物默认读 build/desktop/releases/<平台>/<版本号>/；CI 用 --artifacts 指向下载目录（<目录>/coda-<版本号>-<平台>/）。
// 环境：CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE、CODA_DESKTOP_UPDATE_PUBLIC_KEYS、
//   CODA_UPDATE_S3_ACCESS_KEY_ID、CODA_UPDATE_S3_SECRET_ACCESS_KEY、可选 CODA_UPDATE_S3_ENDPOINT / CODA_UPDATE_S3_TARGET；
//   可选 CODA_UPDATE_GITHUB_REPOSITORY + CODA_UPDATE_GITHUB_TOKEN（GitHub 备源）；可选 DEEPSEEK_API_KEY（发布说明）；
//   gh 已登录或 GH_TOKEN；rclone。
import { $ } from "bun";
import { execFileSync } from "node:child_process";
import { createPrivateKey, createPublicKey, generateKeyPairSync } from "node:crypto";
import { constants, copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import officialKeys from "../updateKeys.json";
import bridgeAssets, { archiveRuntime } from "./bridgeAssets";
import { reportMissingNotes, writeNotes } from "./releaseNotes";
import {
  assertRemoteNotNewer, desktopRuntime, gh, git, keepLatestOnNewest, parseTargets, parseVersion, projectDir, publishConfig, releaseManifest,
  remoteFileExists, sha256File, shouldBeLatest, targetNames, targets, type TargetName,
} from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { source: { type: "string", default: "selfBuild" }, artifacts: { type: "string" }, commit: { type: "string" }, dryRun: { type: "string" }, previewKey: { type: "string" }, bridgeAssets: { type: "string" }, bridgeVersion: { type: "string" } },
});
if (positionals.length < 1 || positionals.length > 2) throw new Error("用法：publishRelease.ts <版本> [平台,...] [--dryRun <新目錄> [--previewKey <測試私鑰>]]");
const version = parseVersion(positionals[0]);
const selected = parseTargets(positionals[1]);
const source = values.source!;
if (source !== "ci" && source !== "selfBuild") throw new Error("--source 只能是 ci 或 selfBuild");
const tag = `v${version}`;
const commit = values.commit ?? git("rev-parse", "HEAD");
const complete = targetNames.every(name => selected.includes(name));

// 預演一律停在新的本機目錄；不讀正式發布設定、不呼叫 gh/rclone，也不把測試簽名寫回原快照。
const preview = values.dryRun === undefined ? undefined : resolve(values.dryRun);
// 新舊客戶端的實機遷移與 GitHub latest 的橋接資產尚未簽收；不得先把正式清單切過去。
if (!preview && desktopRuntime() !== "electrobun") throw new Error("橋接與 Tauri 發布尚未啟用；請使用 --dryRun 預演");
if ((values.bridgeAssets !== undefined || values.bridgeVersion !== undefined) &&
  (desktopRuntime() !== "tauri" || !values.bridgeAssets || !values.bridgeVersion)) throw new Error("只有 Tauri 可用 --bridgeAssets <平面目錄> 與 --bridgeVersion <最後橋接版>，兩項須同時傳入");
if (values.previewKey !== undefined && !preview) throw new Error("--previewKey 只能用於 --dryRun");
const dirOf = (target: TargetName) => values.artifacts ? resolve(values.artifacts, `coda-${version}-${target}`) : join(projectDir, "build/desktop/releases", target, version);
// 不讀憑據先核對實物：從新終端遺漏 runtime 或只改清單檔名，均不能把橋接版當正式 Electrobun 發布。
if (!preview) for (const target of selected) {
  const manifest = targets[target].manifest;
  if (!manifest) continue;
  const dir = dirOf(target);
  if (existsSync(join(dir, manifest.replace("-update.json", "-tauri-update.json")))) throw new Error("Tauri 候選快照禁止正式發布");
  const name = JSON.parse(readFileSync(join(dir, manifest), "utf8")).artifact?.file;
  const prefix = manifest.slice(0, -"update.json".length);
  if (typeof name !== "string" || !name.startsWith(prefix) || !/^[\w.-]+\.tar\.zst$/.test(name) ||
    await archiveRuntime(join(dir, name), manifest.split("-")[1]!) !== "electrobun") throw new Error("候選快照禁止正式發布；請用 --dryRun");
}
const config = preview ? undefined : publishConfig(commit);
const repo = config?.repo;
const signingEnv = (() => {
  if (config) return { CODA_UPDATE_SIGNING_KEY: config.signingKey, CODA_DESKTOP_UPDATE_PUBLIC_KEYS: process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS };
  const key = values.previewKey ? createPrivateKey(readFileSync(resolve(values.previewKey))) : generateKeyPairSync("ed25519").privateKey;
  const publicKey = createPublicKey(key).export({ format: "jwk" }).x!;
  const productionKeys = `${officialKeys},${process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? ""}`.split(",").map(value => value.trim());
  if (key.asymmetricKeyType !== "ed25519" || productionKeys.includes(publicKey)) throw new Error("預演只允許隔離用 Ed25519 密鑰");
  mkdirSync(preview!, { mode: 0o700 }); // EEXIST：不碰已有資料。
  writeAtomicSync(join(preview!, "publicKey.txt"), `${publicKey}\n`, { exclusive: true });
  return { CODA_UPDATE_SIGNING_KEY: key.export({ type: "pkcs8", format: "pem" }).toString(), CODA_DESKTOP_UPDATE_PUBLIC_KEYS: publicKey };
})();

// 标签已存在时必须指向本次构建的提交。
let tagCommit = "";
if (repo) try {
  tagCommit = gh(["api", `repos/${repo}/commits/${tag}`, "-q", ".sha"]);
} catch {
  // 远端还没有标签，建 Release 时按提交创建。
}
if (tagCommit && tagCommit !== commit) throw new Error(`${tag} 指向 ${tagCommit.slice(0, 8)}，不是本次构建的 ${commit.slice(0, 8)}；请使用新版本号。`);

const platforms = selected.map(target => {
  let dir = dirOf(target);
  if (!existsSync(dir)) throw new Error(`${target} 的产物目录不存在：${dir}`);
  let files = readdirSync(dir, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
  const installers = targets[target].installers(version);
  for (const installer of installers) {
    if (!files.includes(installer)) throw new Error(`${targets[target].label} 缺少安装包 ${installer}：${dir}`);
  }
  const legacy = targets[target].manifest;
  const manifest = legacy && releaseManifest(legacy);
  if (manifest && !files.includes(manifest)) throw new Error(`${targets[target].label} 缺少更新清单 ${manifest}：${dir}`);
  if (manifest) {
    const built = JSON.parse(readFileSync(join(dir, manifest), "utf8"));
    if (built.version !== version) throw new Error(`${manifest} 的版本是 ${built.version}，不是 ${version}`);
    const prefix = manifest.slice(0, -"update.json".length);
    if (typeof built.artifact?.file !== "string" || !built.artifact.file.startsWith(prefix)
      || !/^[\w.-]+\.tar\.zst$/.test(built.artifact.file) || !files.includes(built.artifact.file)) throw new Error(`${manifest} 的完整包無效`);
    files = [...installers, manifest, built.artifact.file, ...files.filter(name =>
      name.startsWith(prefix) && /^[a-zA-Z0-9]{1,64}\.patch$/.test(name.slice(prefix.length)))];
  } else {
    files = installers;
  }
  if (preview) {
    const copy = join(preview, target);
    mkdirSync(copy);
    for (const name of files) copyFileSync(join(dir, name), join(copy, name), constants.COPYFILE_EXCL);
    dir = copy;
  }
  return { target, dir, files, installers, manifest };
});
const manifests = platforms.flatMap(p => p.manifest ?? []);
const frozen = values.bridgeAssets ? await bridgeAssets(resolve(values.bridgeAssets), join(preview ?? join(projectDir, "build/desktop/publish", version), "frozen"), parseVersion(values.bridgeVersion), version,
  selected.flatMap(target => targets[target].manifest ?? []), signingEnv.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "") : [];
if (!preview && desktopRuntime() === "tauri" && complete && !frozen.length) throw new Error("缺少已核對的最後橋接版，禁止切換備源 latest");
if (!preview) await assertRemoteNotNewer(version, manifests);
console.log(`发布 ${tag}（${source}）：${selected.join(", ")}${complete ? "" : "（部分平台）"}`);

for (const p of platforms.filter(p => p.manifest)) {
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/signUpdate.ts")} ${p.dir}`
    .env({ ...process.env, ...signingEnv });
  p.files.push(p.manifest!.replace(/\.json$/, ".sig.json"));
}

// 工作台包与平台无关：每个版本只构建签名一次，客户端按自己的版本号下载。补发平台时线上已有该版本的签名就跳过，不覆盖已发布的工作台。
const workbenchName = `workbench-${version}`;
const staging = preview ? join(preview, "release") : join(projectDir, "build/desktop/publish", version);
const workbenchDir = join(preview ?? staging, "workbench");
const workbenchFiles = !preview && await remoteFileExists(`${workbenchName}.sig.json`) ? [] : [".js", ".css", ".sig.json"].map(suffix => join(workbenchDir, `${workbenchName}${suffix}`));
if (workbenchFiles.length) {
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/packWorkbench.ts")} ${workbenchDir}`
    .env({ ...process.env, ...signingEnv, appVersion: version });
} else {
  console.log(`线上已有 ${workbenchName}，本次不重新上传工作台。`);
}

// SHA256SUMS 覆盖 Release 里的全部安装包，格式与 sha256sum -c 兼容；补发平台时保留已有条目。
mkdirSync(staging, { recursive: true });
const sumsPath = join(staging, "SHA256SUMS");
const installers = platforms.flatMap(platform => platform.installers.map(installer => join(platform.dir, installer)));
const sums = new Map<string, string>();
if (repo) try {
  const previous = execFileSync("gh", ["release", "download", tag, "--pattern", "SHA256SUMS", "--output", "-", "--repo", repo], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  for (const line of previous.split("\n")) {
    const match = /^([0-9a-f]{64}) {2}(\S+)$/.exec(line);
    if (match) sums.set(match[2]!, match[1]!);
  }
} catch {
  // 新发布或旧发布没有 SHA256SUMS。
}
for (const path of installers) sums.set(basename(path), await sha256File(path));
writeAtomicSync(sumsPath, [...sums].map(([name, hash]) => `${hash}  ${name}`).join("\n") + "\n");

const all = platforms.flatMap(p => p.files.map(name => join(p.dir, name)));
const isManifest = (path: string) => path.endsWith("-update.json");
const isSignature = (path: string) => path.endsWith("-update.sig.json");
const beforeManifest = [
  ...all.filter(path => !isManifest(path) && !isSignature(path)), ...workbenchFiles.filter(path => !path.endsWith(".sig.json")),
  ...workbenchFiles.filter(path => path.endsWith(".sig.json")), ...all.filter(isSignature),
];
if (preview) {
  const desktop = join(preview, "desktop");
  mkdirSync(desktop);
  for (const path of [...beforeManifest, ...all.filter(isManifest)]) copyFileSync(path, join(desktop, basename(path)), constants.COPYFILE_EXCL);
  for (const path of frozen) copyFileSync(path, join(desktop, basename(path)), constants.COPYFILE_EXCL);
  for (const path of installers) copyFileSync(path, join(staging, basename(path)), constants.COPYFILE_EXCL);
  console.log(`本機預演完成：更新源 ${desktop}，安裝包及 SHA256SUMS 在 ${staging}；未發布。`);
  process.exit(0);
}
if (!config || !repo) throw new Error("缺少發布設定");
const { accessKeyId, secretAccessKey, s3Endpoint, bucket, prefix, mirrorRepo } = config;
const notes = await writeNotes({ repo, version, commit, selected, buildMarker: `<!-- build:${source} -->` });
const notesPath = join(staging, "releaseNotes.md");
writeAtomicSync(notesPath, notes.body);
// 安卓没有更新清单，应用内更新弹窗读取 APK 旁的同名说明；只进 R2，不进 Release 附件。
const androidNotesPath = selected.includes("androidArm64") ? join(staging, `coda-${version}-android-arm64.md`) : undefined;
if (androidNotesPath) writeAtomicSync(androidNotesPath, `${notes.body.replace(/<!--[\s\S]*?-->/g, "").trim()}\n`);

// 先建草稿：R2 上传失败时不会出现缺文件的公开发布。
const existing = (() => {
  try {
    return JSON.parse(gh(["release", "view", tag, "--json", "isDraft"], { repo })) as { isDraft: boolean };
  } catch {
    return undefined;
  }
})();
if (existing) {
  if (!existing.isDraft && complete) throw new Error(`${tag} 已公开发布；全平台重发请使用新版本号。`);
  gh(["release", "upload", tag, ...installers, sumsPath, "--clobber"], { repo });
  gh(["release", "edit", tag, "--notes-file", notesPath], { repo });
} else {
  gh(["release", "create", tag, ...installers, sumsPath, "--draft", "--target", commit, "--title", `Coda Bot ${tag}`,
    "--notes-file", notesPath, ...(version.includes("-") ? ["--prerelease"] : [])], { repo });
}

// 主更新源：先安装包、完整包、补丁与工作台包，再签名，最后切换清单；旧补丁保留供多跳升级。
// 工作台签名先于平台清单就位，升级到这个版本的客户端总能下载到对应的工作台；GitHub 备源不含工作台。
function upload(path: string, cacheControl: string) {
  execFileSync("rclone", ["copyto", path, `:s3:${bucket}/${prefix}${basename(path)}`,
    "--s3-provider", "Cloudflare", "--s3-access-key-id", accessKeyId, "--s3-secret-access-key", secretAccessKey,
    "--s3-endpoint", s3Endpoint, "--s3-no-check-bucket", "--header-upload", `Cache-Control: ${cacheControl}`,
    "--retries", "3", "--low-level-retries", "10", "--quiet"], { stdio: "inherit" });
  console.log(`已上传 ${basename(path)}`);
}
// 官网按 APK 文件名发现安卓新版，说明须先于 APK 就位。
if (androidNotesPath) upload(androidNotesPath, "no-cache");
for (const path of beforeManifest) upload(path, path.endsWith(".sig.json") ? "no-store" : "no-cache");
// 上传前最后核对一次，防止另一路发布在构建期间已推上更高版本。
await assertRemoteNotNewer(version, manifests);
for (const path of all.filter(isManifest)) upload(path, "no-store");

const makeLatest = shouldBeLatest(repo, version, complete, { stableOnly: true });
gh(["release", "edit", tag, "--draft=false", `--latest=${makeLatest}`], { repo });
keepLatestOnNewest(repo);
console.log(`GitHub Release ${tag} 已公开${makeLatest ? "并设为 latest" : ""}`);

// GitHub 备源经 releases/latest/download 读取，只同步全平台版本，latest 只给最高版本。
if (!mirrorRepo) {
  console.warn("::warning::未配置 CODA_UPDATE_GITHUB_REPOSITORY，本次不发布 GitHub 备源。");
} else if (!complete) {
  console.warn("::warning::本次只发布部分平台，GitHub 备源不更新。");
} else {
  const mirrorEnv = { ...process.env, GH_TOKEN: process.env.CODA_UPDATE_GITHUB_TOKEN! };
  const mirrorGh = (args: string[]) => execFileSync("gh", [...args, "--repo", mirrorRepo], { env: mirrorEnv, stdio: "inherit" });
  mirrorGh(["release", "create", tag, ...all, ...frozen, "--title", `Coda Bot ${tag}`, "--notes-file", notesPath, "--draft"]);
  const mirrorLatest = withToken(mirrorEnv.GH_TOKEN, () => shouldBeLatest(mirrorRepo, version, true, { stableOnly: false }));
  mirrorGh(["release", "edit", tag, "--draft=false", `--latest=${mirrorLatest}`]);
  withToken(mirrorEnv.GH_TOKEN, () => keepLatestOnNewest(mirrorRepo));
}

if (!notes.complete) reportMissingNotes(repo, tag, notes.reason ?? "未知原因");
console.log(`完成：${tag}，${all.length} 个文件已上传 s3://${bucket}/${prefix}`);

function withToken<T>(token: string, run: () => T) {
  const previous = process.env.GH_TOKEN;
  process.env.GH_TOKEN = token;
  try {
    return run();
  } finally {
    if (previous === undefined) delete process.env.GH_TOKEN;
    else process.env.GH_TOKEN = previous;
  }
}

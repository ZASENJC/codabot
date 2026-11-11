// 发布：校验产物 → 版本闸门 → 签名清单 → 草稿 Release（安装包 + SHA256SUMS）→ 上传 R2 → 公开 Release
// → 核对 latest → GitHub 备源 → 说明缺中英文时写提醒 issue。CI 与自构建两条链路都只经这里发布。
// 用法：bun apps/desktop/shell/scripts/publishRelease.ts <版本号> [平台,...] [--source ci|selfBuild] [--artifacts <目录>] [--commit <提交>]
//   产物默认读 build/desktop/releases/<平台>/<版本号>/；CI 用 --artifacts 指向下载目录（<目录>/coda-<版本号>-<平台>/）。
// 环境：CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE、CODA_DESKTOP_UPDATE_PUBLIC_KEYS、
//   CODA_UPDATE_S3_ACCESS_KEY_ID、CODA_UPDATE_S3_SECRET_ACCESS_KEY、可选 CODA_UPDATE_S3_ENDPOINT / CODA_UPDATE_S3_TARGET；
//   可选 CODA_UPDATE_GITHUB_REPOSITORY + CODA_UPDATE_GITHUB_TOKEN（GitHub 备源）；可选 DEEPSEEK_API_KEY（发布说明）；
//   gh 已登录或 GH_TOKEN；rclone。
import { $ } from "bun";
import { execFileSync } from "node:child_process";
import { createPrivateKey, createPublicKey } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { reportMissingNotes, writeNotes } from "./releaseNotes";
import {
  assertRemoteNotNewer, currentRepo, gh, git, keepLatestOnNewest, parseTargets, parseVersion, projectDir,
  sha256File, shouldBeLatest, targetNames, targets, type TargetName,
} from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { source: { type: "string", default: "selfBuild" }, artifacts: { type: "string" }, commit: { type: "string" } },
});
const version = parseVersion(positionals[0]);
const selected = parseTargets(positionals[1]);
const source = values.source!;
if (source !== "ci" && source !== "selfBuild") throw new Error("--source 只能是 ci 或 selfBuild");
const tag = `v${version}`;
const repo = currentRepo();
const commit = values.commit ?? git("rev-parse", "HEAD");
const complete = targetNames.every(name => selected.includes(name));

// 配置一次检查完，避免发出一半。
const signingKey = process.env.CODA_UPDATE_SIGNING_KEY?.trim()
  || (process.env.CODA_UPDATE_SIGNING_KEY_FILE ? readFileSync(resolve(process.env.CODA_UPDATE_SIGNING_KEY_FILE), "utf8").trim() : "");
const publicKeys = (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(key => key.trim()).filter(Boolean);
const accessKeyId = process.env.CODA_UPDATE_S3_ACCESS_KEY_ID ?? process.env.AWS_ACCESS_KEY_ID;
const secretAccessKey = process.env.CODA_UPDATE_S3_SECRET_ACCESS_KEY ?? process.env.AWS_SECRET_ACCESS_KEY;
const s3Endpoint = (process.env.CODA_UPDATE_S3_ENDPOINT || "https://<R2 账号 ID>.r2.cloudflarestorage.com").replace(/\/+$/, "");
const s3Target = /^s3:\/\/([^/]+)\/?(.*)$/.exec((process.env.CODA_UPDATE_S3_TARGET || "s3://coda-updates/desktop").replace(/\/+$/, ""));
const mirrorRepo = process.env.CODA_UPDATE_GITHUB_REPOSITORY?.trim();
const missing = [
  !signingKey && "CODA_UPDATE_SIGNING_KEY",
  !publicKeys.length && "CODA_DESKTOP_UPDATE_PUBLIC_KEYS",
  !accessKeyId && "CODA_UPDATE_S3_ACCESS_KEY_ID",
  !secretAccessKey && "CODA_UPDATE_S3_SECRET_ACCESS_KEY",
  !s3Target && "CODA_UPDATE_S3_TARGET（s3://<桶>/<目录>）",
  mirrorRepo && !process.env.CODA_UPDATE_GITHUB_TOKEN && "CODA_UPDATE_GITHUB_TOKEN",
].filter(Boolean);
if (missing.length) throw new Error(`缺少发布配置：${missing.join("、")}（见 docs/development.md「发布配置」）`);
const signingPublicKey = createPublicKey(createPrivateKey(signingKey)).export({ format: "jwk" }).x!;
if (!publicKeys.includes(signingPublicKey)) throw new Error("签名私钥对应的公钥不在 CODA_DESKTOP_UPDATE_PUBLIC_KEYS 中，客户端将拒绝此签名。");
for (const tool of ["gh", "rclone"]) if (!Bun.which(tool)) throw new Error(`缺少命令：${tool}`);

// 标签已存在时必须指向本次构建的提交。
let tagCommit = "";
try {
  tagCommit = gh(["api", `repos/${repo}/commits/${tag}`, "-q", ".sha"]);
} catch {
  // 远端还没有标签，建 Release 时按提交创建。
}
if (tagCommit && tagCommit !== commit) throw new Error(`${tag} 指向 ${tagCommit.slice(0, 8)}，不是本次构建的 ${commit.slice(0, 8)}；请使用新版本号。`);

const dirOf = (target: TargetName) => values.artifacts ? resolve(values.artifacts, `coda-${version}-${target}`) : join(projectDir, "build/desktop/releases", target, version);
const platforms = selected.map(target => {
  const dir = dirOf(target);
  if (!existsSync(dir)) throw new Error(`${target} 的产物目录不存在：${dir}`);
  const files = readdirSync(dir, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
  const installers = targets[target].installers(version);
  for (const installer of installers) {
    if (!files.includes(installer)) throw new Error(`${targets[target].label} 缺少安装包 ${installer}：${dir}`);
  }
  const manifest = targets[target].manifest;
  if (manifest && !files.includes(manifest)) throw new Error(`${targets[target].label} 缺少更新清单 ${manifest}：${dir}`);
  if (manifest) {
    const built = JSON.parse(readFileSync(join(dir, manifest), "utf8"));
    if (built.version !== version) throw new Error(`${manifest} 的版本是 ${built.version}，不是 ${version}`);
  }
  return { target, dir, files, installers, manifest };
});
const manifests = platforms.flatMap(p => p.manifest ?? []);
await assertRemoteNotNewer(version, manifests);
console.log(`发布 ${tag}（${source}）：${selected.join(", ")}${complete ? "" : "（部分平台）"}`);

for (const p of platforms.filter(p => p.manifest)) {
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/signUpdate.ts")} ${p.dir}`
    .env({ ...process.env, CODA_UPDATE_SIGNING_KEY: signingKey });
  p.files = readdirSync(p.dir, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
}

// SHA256SUMS 覆盖 Release 里的全部安装包，格式与 sha256sum -c 兼容；补发平台时保留已有条目。
const staging = join(projectDir, "build/desktop/publish", version);
mkdirSync(staging, { recursive: true });
const sumsPath = join(staging, "SHA256SUMS");
const installers = platforms.flatMap(platform => platform.installers.map(installer => join(platform.dir, installer)));
const sums = new Map<string, string>();
try {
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

// 主更新源：先安装包、完整包与补丁，再签名，最后切换清单；旧补丁保留供多跳升级。
const bucket = s3Target![1]!;
const prefix = s3Target![2] ? `${s3Target![2]}/` : "";
function upload(path: string, cacheControl: string) {
  execFileSync("rclone", ["copyto", path, `:s3:${bucket}/${prefix}${basename(path)}`,
    "--s3-provider", "Cloudflare", "--s3-access-key-id", accessKeyId!, "--s3-secret-access-key", secretAccessKey!,
    "--s3-endpoint", s3Endpoint, "--s3-no-check-bucket", "--header-upload", `Cache-Control: ${cacheControl}`,
    "--retries", "3", "--low-level-retries", "10", "--quiet"], { stdio: "inherit" });
  console.log(`已上传 ${basename(path)}`);
}
const all = platforms.flatMap(p => p.files.map(name => join(p.dir, name)));
const isManifest = (path: string) => path.endsWith("-update.json");
const isSignature = (path: string) => path.endsWith("-update.sig.json");
// 官网按 APK 文件名发现安卓新版，说明须先于 APK 就位。
if (androidNotesPath) upload(androidNotesPath, "no-cache");
for (const path of all.filter(path => !isManifest(path) && !isSignature(path))) upload(path, "no-cache");
for (const path of all.filter(isSignature)) upload(path, "no-store");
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
  mirrorGh(["release", "create", tag, ...all, "--title", `Coda Bot ${tag}`, "--notes-file", notesPath, "--draft"]);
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

// 发布：校验产物 → 版本闸门 → 签名清单与工作台包 → 草稿 Release（安装包 + SHA256SUMS）→ 上传 R2 → 公开 Release
// → 核对 latest → GitHub 备源 → 说明缺中英文时写提醒 issue。自构建链路（selfBuild.ts）构建完成后只经这里发布。
// 用法：bun apps/desktop/shell/scripts/publishRelease.ts <版本号> [平台,...] [--product <bot|work|harness|science>] [--commit <提交>] [--requireCli]
//   [--dryRun <新目录> [--previewKey <测试私钥>]]；产物读 build/desktop/releases/<平台>/<版本号>/。
// 环境：CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE、CODA_DESKTOP_UPDATE_PUBLIC_KEYS、
//   CODA_UPDATE_S3_ACCESS_KEY_ID、CODA_UPDATE_S3_SECRET_ACCESS_KEY、可选 CODA_UPDATE_S3_ENDPOINT / CODA_UPDATE_S3_TARGET；
//   可选 CODA_UPDATE_GITHUB_REPOSITORY + CODA_UPDATE_GITHUB_TOKEN（GitHub 备源）；可选 DEEPSEEK_API_KEY（发布说明）；
//   gh 已登录或 GH_TOKEN；rclone。
import { $ } from "bun";
import { execFileSync } from "node:child_process";
import { createPrivateKey, createPublicKey, generateKeyPairSync } from "node:crypto";
import { constants, copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeAtomicSync } from "@coda/file";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import officialKeys from "../updateKeys.json";
import { cliArchiveName, cliSignatureName, isCliTarget, readKernelInfo } from "./cliRelease";
import { desktopProductProfiles, productEnv, resolveDesktopProduct } from "./desktopConfig";
import { manualReinstallMarker, pendingMarker, reportMissingNotes, writeNotes, type ReleaseNotes } from "./releaseNotes";
import { verifySignedPayload } from "./updateSigning";
import {
  assertRemoteNotNewer, buildEnvironment, gh, git, isStable, keepLatestOnNewest, nativeLayout, parseLayoutVersion, parseTargets, parseVersion, prebuiltCommitFile, productReleaseDir, projectDir, publishConfig, publishStagingDir, releaseArchive,
  remoteFileExists, sha256File, shouldBeLatest, fullReleaseTargets, targetsForProduct, type LayoutVersion, type TargetName,
} from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    product: { type: "string" },
    commit: { type: "string" },
    dryRun: { type: "string" },
    previewKey: { type: "string" },
    requireCli: { type: "boolean" },
  },
});
if (positionals.length < 1 || positionals.length > 2) throw new Error("用法：publishRelease.ts <版本> [平台,...] [--product <bot|work|harness|science>] [--commit <提交>] [--requireCli] [--dryRun <新目录> [--previewKey <测试私钥>]]");
const product = resolveDesktopProduct(values.product ?? process.env.CODA_APP_PRODUCT);
const profile = desktopProductProfiles[product];
const isStandalone = product !== "bot";
const productTargets = targetsForProduct(product);
const version = parseVersion(positionals[0]);
const selected = parseTargets(positionals[1], product);
const tag = isStandalone ? `${product}-v${version}` : `v${version}`;
const releaseTitle = `${profile.name} v${version}`;
const commit = values.commit ?? git("rev-parse", "HEAD");
// 桌面三端齐全即为全平台发布；Android 不计入（见 releaseShared.fullReleaseTargets）。
const complete = fullReleaseTargets.every(name => selected.includes(name));

// 預演一律停在新的本機目錄；不讀正式發布設定、不呼叫 gh/rclone，也不把測試簽名寫回原快照。
const preview = values.dryRun === undefined ? undefined : resolve(values.dryRun);
if (values.previewKey !== undefined && !preview) throw new Error("--previewKey 只能用於 --dryRun");
const dirOf = (target: TargetName) => productReleaseDir(target, version, product);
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

const kernel = readKernelInfo();
const platforms = selected.map(target => {
  let dir = dirOf(target);
  if (!existsSync(dir)) throw new Error(`${target} 的产物目录不存在：${dir}`);
  const allFiles = readdirSync(dir, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
  const installers = productTargets[target].installers(version);
  for (const installer of installers) {
    if (!allFiles.includes(installer)) throw new Error(`${productTargets[target].label} 缺少安装包 ${installer}：${dir}`);
  }
  const expectedCliArchive = !isStandalone && isCliTarget(target) ? cliArchiveName(target, kernel.version) : undefined;
  const cliArchive = expectedCliArchive && allFiles.includes(expectedCliArchive) ? expectedCliArchive : undefined;
  if (expectedCliArchive && !cliArchive) {
    if (values.requireCli) throw new Error(`${productTargets[target].label} 缺少 CLI 归档 ${expectedCliArchive}：${dir}`);
    console.warn(`${productTargets[target].label} 产物目录未包含 CLI 归档 ${expectedCliArchive}，跳过该平台 CLI 分发。`);
  }
  const manifest = productTargets[target].manifest;
  if (manifest && !allFiles.includes(manifest)) throw new Error(`${productTargets[target].label} 缺少更新清单 ${manifest}：${dir}`);
  let layoutVersion: LayoutVersion | undefined;
  let files: string[];
  if (manifest) {
    const built = JSON.parse(readFileSync(join(dir, manifest), "utf8"));
    if (built.version !== version) throw new Error(`${manifest} 的版本是 ${built.version}，不是 ${version}`);
    layoutVersion = parseLayoutVersion(built.layoutVersion);
    const prefix = manifest.slice(0, -"update.json".length);
    if (built.artifact?.file !== releaseArchive(manifest, product) || !allFiles.includes(built.artifact.file)) throw new Error(`${manifest} 的完整包無效`);
    files = [...installers, manifest, built.artifact.file, ...allFiles.filter(name =>
      name.startsWith(prefix) && /^[a-zA-Z0-9]{1,64}\.patch$/.test(name.slice(prefix.length)))];
  } else {
    files = installers;
  }
  if (preview) {
    const copy = join(preview, target);
    mkdirSync(copy);
    for (const name of [...files, ...(cliArchive ? [cliArchive] : [])]) copyFileSync(join(dir, name), join(copy, name), constants.COPYFILE_EXCL);
    dir = copy;
  }
  return { target, dir, files, installers, cliArchive, manifest, layoutVersion };
});
const manifests = platforms.flatMap(p => p.manifest ?? []);
const remoteLayouts = preview ? new Map<string, LayoutVersion | undefined>() : await assertRemoteNotNewer(version, manifests);
console.log(`发布 ${tag}（${profile.name}）：${selected.join(", ")}${complete ? "" : "（部分平台）"}`);

for (const p of platforms.filter(p => p.manifest)) {
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/signUpdate.ts")} ${p.dir}`
    .env({ ...buildEnvironment(), ...productEnv(profile), ...signingEnv });
  p.files.push(p.manifest!.replace(/\.json$/, ".sig.json"));
}

// 仅 Coda Bot 发布独立按需下载的 Workbench / Harness / Science 模块包；独立桌面 App 已内嵌对应前端且不含他模块。
const staging = preview ? join(preview, "release") : publishStagingDir(version, product);
// selfBuild.ts 会在各平台构建的同时提前打好模块包与远端助手：是本次提交打的、签名对得上本次私钥、版本与每个文件的大小和哈希都一致才复用，
// 否则照旧现场构建（签名载荷不含提交，同版本在别的提交上重跑时只靠提交标记区分）。
const signingPrivateKey = createPrivateKey(signingEnv.CODA_UPDATE_SIGNING_KEY);
async function prebuiltReady(kind: string, sigPath: string, files: Record<string, string>) {
  if (preview || !existsSync(sigPath) || Object.values(files).some(path => !existsSync(path))) return false;
  const marker = join(dirname(sigPath), prebuiltCommitFile);
  if (!existsSync(marker) || readFileSync(marker, "utf8").trim() !== commit) return false;
  const payload = verifySignedPayload(readFileSync(sigPath, "utf8"), signingPrivateKey);
  const signed = payload?.files as Record<string, { sha256?: unknown; size?: unknown } | undefined> | undefined;
  if (payload?.kind !== kind || payload.version !== version || !signed || typeof signed !== "object") return false;
  if (Object.keys(signed).length !== Object.keys(files).length) return false;
  for (const [key, path] of Object.entries(files)) {
    const entry = signed[key];
    if (!entry || entry.size !== statSync(path).size || entry.sha256 !== await sha256File(path)) return false;
  }
  return true;
}
async function prepareModuleBundle(kind: "workbench" | "harness" | "science", label: string, scriptName: string) {
  const name = `${kind}-${version}`;
  const dir = join(preview ?? staging, kind);
  const files = !preview && await remoteFileExists(`${name}.sig.json`) ? [] : [".js", ".css", ".sig.json"].map(suffix => join(dir, `${name}${suffix}`));
  if (files.length && await prebuiltReady(kind, join(dir, `${name}.sig.json`), { [`${kind}.js`]: files[0]!, [`${kind}.css`]: files[1]! })) {
    console.log(`复用提前构建的${label} ${name}。`);
  } else if (files.length) {
    await $`bun run ${join(projectDir, "apps/desktop/shell/scripts", scriptName)} ${dir}`
      .env({ ...buildEnvironment(), ...signingEnv, appVersion: version });
  } else {
    console.log(`线上已有 ${name}，本次不重新上传${label}。`);
  }
  return files;
}
const workbenchFiles = isStandalone ? [] : await prepareModuleBundle("workbench", "工作台", "packWorkbench.ts");
const harnessFiles = isStandalone ? [] : await prepareModuleBundle("harness", "Harness", "packHarness.ts");
const scienceFiles = isStandalone ? [] : await prepareModuleBundle("science", "Science", "packScience.ts");
// 可选远端助手（H2b）：两个 musl 静态二进制与一份签名声明，与模块包同样按需下载，随同版本发布。
async function prepareHarnessAgent() {
  const name = `harnessAgent-${version}`;
  const dir = join(preview ?? staging, "harnessAgent");
  const files = !preview && await remoteFileExists(`${name}.sig.json`) ? [] : [`${name}-linuxX64`, `${name}-linuxArm64`, `${name}.sig.json`].map(file => join(dir, file));
  if (files.length && await prebuiltReady("harnessAgent", files[2]!, { linuxX64: files[0]!, linuxArm64: files[1]! })) {
    console.log(`复用提前构建的远端助手 ${name}。`);
  } else if (files.length) {
    await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/packHarnessAgent.ts")} ${dir}`
      .env({ ...buildEnvironment(), ...signingEnv, appVersion: version });
  } else {
    console.log(`线上已有 ${name}，本次不重新上传远端助手。`);
  }
  return files;
}
const harnessAgentFiles = isStandalone ? [] : await prepareHarnessAgent();

const cliArchives = platforms.flatMap(platform => platform.cliArchive ? [join(platform.dir, platform.cliArchive)] : []);
const cliOutDir = join(preview ?? staging, "cli");
const cliNpmDir = join(preview ?? staging, "npm");
const cliSigPath = join(cliOutDir, cliSignatureName(kernel.version));
const cliFiles = cliArchives.length ? [...cliArchives, cliSigPath] : [];
if (cliArchives.length) {
  const remoteBase = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  const mergeSource = !preview && remoteBase ? `${remoteBase}/${cliSignatureName(kernel.version)}` : undefined;
  const packArgs = [
    "--outDir", cliOutDir, "--npmDir", cliNpmDir, "--appVersion", version,
    ...(mergeSource ? ["--mergeSig", mergeSource] : []),
    ...cliArchives,
  ];
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/packCli.ts")} pack ${packArgs}`
    .env({ ...buildEnvironment(), ...signingEnv });
}

// SHA256SUMS 覆盖 Release 里的全部安装包与 CLI 归档，格式与 sha256sum -c 兼容；补发平台时保留已有条目。
mkdirSync(staging, { recursive: true });
const sumsPath = join(staging, "SHA256SUMS");
const installers = platforms.flatMap(platform => platform.installers.map(installer => join(platform.dir, installer)));
const releaseAssets = [...installers, ...cliArchives];
// 先查询是否已有同版本 Release，补发平台时保留已写入的校验和与桌面手动重装说明。
const existing = (() => {
  if (!repo) return undefined;
  try {
    return JSON.parse(gh(["release", "view", tag, "--json", "isDraft,body,assets"], { repo })) as { isDraft: boolean; body?: string; assets: { name: string }[] };
  } catch (error) {
    if (/release not found/i.test(String((error as { stderr?: unknown }).stderr ?? ""))) return undefined;
    throw error;
  }
})();
const publishedSums = new Map<string, string>();
// 已有校验和却读不到时停止，不能用只含本次平台的文件盖掉其余平台的条目。
if (repo && existing?.assets.some(asset => asset.name === "SHA256SUMS")) {
  for (const line of gh(["release", "download", tag, "--pattern", "SHA256SUMS", "--output", "-"], { repo }).split("\n")) {
    const match = /^([0-9a-f]{64}) {2}(\S+)$/.exec(line);
    if (match) publishedSums.set(match[2]!, match[1]!);
  }
}
const sums = new Map(publishedSums);
for (const path of releaseAssets) sums.set(basename(path), await sha256File(path));
// 同一批产物公开后又重跑（例如收尾步骤中断）可以继续；换过产物的全平台重发必须用新版本号。
if (existing && !existing.isDraft && complete && releaseAssets.some(path => publishedSums.get(basename(path)) !== sums.get(basename(path)))) {
  throw new Error(`${tag} 已公开发布；全平台重发请使用新版本号。`);
}
writeAtomicSync(sumsPath, [...sums].map(([name, hash]) => `${hash}  ${name}`).join("\n") + "\n");

const all = platforms.flatMap(p => p.files.map(name => join(p.dir, name)));
const isManifest = (path: string) => path.endsWith("-tauri-update.json");
const isSignature = (path: string) => path.endsWith("-tauri-update.sig.json");
const moduleFiles = [...workbenchFiles, ...harnessFiles, ...scienceFiles, ...harnessAgentFiles];
const beforeManifest = [
  ...all.filter(path => !isManifest(path) && !isSignature(path)),
  ...moduleFiles.filter(path => !path.endsWith(".sig.json")),
  ...moduleFiles.filter(path => path.endsWith(".sig.json")),
  ...cliFiles.filter(path => !path.endsWith(".sig.json")),
  ...cliFiles.filter(path => path.endsWith(".sig.json")),
  ...all.filter(isSignature),
];
if (preview) {
  const desktop = join(preview, "desktop");
  mkdirSync(desktop);
  for (const path of [...beforeManifest, ...all.filter(isManifest)]) copyFileSync(path, join(desktop, basename(path)), constants.COPYFILE_EXCL);
  for (const path of releaseAssets) copyFileSync(path, join(staging, basename(path)), constants.COPYFILE_EXCL);
  console.log(`本機預演完成：更新源 ${desktop}，安裝包及 SHA256SUMS 在 ${staging}；未發布。`);
  process.exit(0);
}
if (!config || !repo) throw new Error("缺少發布設定");
const { accessKeyId, secretAccessKey, s3Endpoint, bucket, prefix, mirrorRepo } = config;
const existingHasManualReinstall = existing?.body?.includes(manualReinstallMarker) ?? false;
const manualReinstallNotice = existingHasManualReinstall
  || platforms.some(p => p.layoutVersion === nativeLayout && remoteLayouts.get(p.manifest ?? "") !== nativeLayout);
// 向已公开的版本追加平台时沿用现有说明：各平台分批发布不反复改写，人工更正过的内容也不被覆盖。
const publishedBody = existing && !existing.isDraft && !manualReinstallNotice && !existing.body?.includes(pendingMarker) ? existing.body?.trim() : undefined;
const notes: ReleaseNotes = publishedBody ? { body: `${publishedBody}\n`, bodyWithoutNotice: `${publishedBody}\n`, complete: true } : await writeNotes({
  repo, version, commit,
  // 其余桌面平台随后追加时沿用这份说明，起点要按全部桌面平台计算，漏过上一版的平台也不缺内容。
  selected: isStandalone || !platforms.some(p => p.manifest) ? selected : [...new Set([...selected, ...fullReleaseTargets])],
  buildMarker: "<!-- build:selfBuild -->", manualReinstallNotice, product, tag });
const notesPath = join(staging, "releaseNotes.md");
writeAtomicSync(notesPath, notes.body);
// 安卓没有更新清单，应用内更新弹窗读取 APK 旁的同名说明；只进 R2，不进 Release 附件，且不带桌面手动重装提示。
const androidNotesPath = !isStandalone && selected.includes("androidArm64") ? join(staging, `coda-${version}-android-arm64.md`) : undefined;
if (androidNotesPath) writeAtomicSync(androidNotesPath, `${notes.bodyWithoutNotice.replace(/<!--[\s\S]*?-->/g, "").trim()}\n`);
// 桌面“更新已就绪”弹窗读取同版本说明：各平台共用一份，只进 R2；保留中文分段标记，由宿主按界面语言取英文或中文部分。
const desktopNotesPath = platforms.some(p => p.manifest)
  ? join(staging, isStandalone ? `coda-${product}-${version}-notes.md` : `coda-${version}-notes.md`)
  : undefined;
if (desktopNotesPath) writeAtomicSync(desktopNotesPath, `${notes.bodyWithoutNotice.replace(/<!--(?! lang:zh -->)[\s\S]*?-->/g, "").trim()}\n`);

// 先建草稿：R2 上传失败时不会出现缺文件的公开发布。
if (existing) {
  gh(["release", "upload", tag, ...releaseAssets, sumsPath, "--clobber"], { repo });
  gh(["release", "edit", tag, "--notes-file", notesPath], { repo });
} else {
  gh(["release", "create", tag, ...releaseAssets, sumsPath, "--draft", "--target", commit, "--title", releaseTitle,
    "--notes-file", notesPath, ...(!isStable(version) ? ["--prerelease"] : [])], { repo });
}

// 主更新源：先安装包、完整包、补丁与模块包（工作台、Harness 与 Science），再签名，最后切换清单；旧补丁保留供多跳升级。
// 模块包签名先于平台清单就位，升级到这个版本的客户端总能下载到对应的模块包；GitHub 备源不含模块包。
function upload(path: string, cacheControl: string) {
  execFileSync("rclone", ["copyto", path, `:s3:${bucket}/${prefix}${basename(path)}`,
    "--s3-provider", "Cloudflare", "--s3-access-key-id", accessKeyId, "--s3-secret-access-key", secretAccessKey,
    "--s3-endpoint", s3Endpoint, "--s3-no-check-bucket", "--header-upload", `Cache-Control: ${cacheControl}`,
    "--retries", "3", "--low-level-retries", "10", "--quiet"], { stdio: "inherit" });
  console.log(`已上传 ${basename(path)}`);
}
// 官网按 APK 文件名发现安卓新版，说明须先于 APK 就位。
if (androidNotesPath) upload(androidNotesPath, "no-cache");
// 桌面说明先于清单就位，检查到新版的客户端总能读到。
if (desktopNotesPath) upload(desktopNotesPath, "no-cache");
for (const path of beforeManifest) upload(path, path.endsWith(".sig.json") ? "no-store" : "no-cache");
// 上传前最后核对一次，防止另一路发布在构建期间已推上更高版本。
await assertRemoteNotNewer(version, manifests);
for (const path of all.filter(isManifest)) upload(path, "no-store");

// 独立 App 不覆盖 Coda Bot 主线的 GitHub latest。
const makeLatest = isStandalone ? false : shouldBeLatest(repo, version, complete, { stableOnly: true });
gh(["release", "edit", tag, "--draft=false", `--latest=${makeLatest}`], { repo });
if (!isStandalone) keepLatestOnNewest(repo);
console.log(`GitHub Release ${tag} 已公开${makeLatest ? "并设为 latest" : ""}`);

// GitHub 备源经 releases/latest/download 读取，只同步全平台版本，latest 只给最高版本（独立 App 不设 latest）。
if (!mirrorRepo) {
  console.warn("未配置 CODA_UPDATE_GITHUB_REPOSITORY，本次不发布 GitHub 备源。");
} else if (!complete) {
  console.warn("本次只发布部分平台，GitHub 备源不更新。");
} else {
  const mirrorEnv = { ...process.env, GH_TOKEN: process.env.CODA_UPDATE_GITHUB_TOKEN! };
  const mirrorGh = (args: string[]) => execFileSync("gh", [...args, "--repo", mirrorRepo], { env: mirrorEnv, stdio: "inherit" });
  mirrorGh(["release", "create", tag, ...all, "--title", releaseTitle, "--notes-file", notesPath, "--draft"]);
  const mirrorLatest = isStandalone ? false : withToken(mirrorEnv.GH_TOKEN, () => shouldBeLatest(mirrorRepo, version, true, { stableOnly: false }));
  mirrorGh(["release", "edit", tag, "--draft=false", `--latest=${mirrorLatest}`]);
  if (!isStandalone) withToken(mirrorEnv.GH_TOKEN, () => keepLatestOnNewest(mirrorRepo));
}

if (!notes.complete) reportMissingNotes(repo, tag, notes.reason ?? "未知原因");
const uploadedCount = beforeManifest.length + all.filter(isManifest).length + (androidNotesPath ? 1 : 0) + (desktopNotesPath ? 1 : 0);
console.log(`完成：${tag}，${uploadedCount} 个文件已上传 s3://${bucket}/${prefix}`);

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

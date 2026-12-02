import { $ } from "bun";
import { readFileSync, writeAtomicSync } from "@coda/file";
import { resolve } from "node:path";
import { parseArgs } from "node:util";

const stageOrder = { dev: 0, alpha: 1, beta: 2, rc: 3, stable: 4 } as const;
const stageLabels: Record<keyof typeof stageOrder, string> = {
  dev: "内测开发版 (dev)",
  alpha: "Alpha 内测版 (alpha)",
  beta: "Beta 公测版 (beta)",
  rc: "候选发布版 (rc)",
  stable: "正式版 (stable)",
};
type stageName = keyof typeof stageOrder;

const versionRegex = /^(\d+)\.(\d+)\.(\d+)(?:-(dev|alpha|beta|rc)\.([1-9]\d*))?$/;

function parseVersion(value: string) {
  const match = versionRegex.exec(value);
  if (!match) return null;
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  // 0.x.y 无后缀仍属 dev 阶段，后续迭代直接递增末位（0.1.0 → 0.1.1 → 0.1.2）。
  const stage = (match[4] ?? (major === 0 ? "dev" : "stable")) as stageName;
  const sequence = match[5] ? Number(match[5]) : 0;
  return { major, minor, patch, stage, sequence };
}

function formatVersion(major: number, minor: number, patch: number, stage: stageName, sequence = 1) {
  if (stage === "stable" || (stage === "dev" && major === 0 && sequence === 0)) {
    return `${major}.${minor}.${patch}`;
  }
  return `${major}.${minor}.${patch}-${stage}.${sequence}`;
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    tag: { type: "boolean" },
    force: { type: "boolean" },
  },
});

const packagePath = resolve(import.meta.dirname, "../../../../package.json");
const packageData = JSON.parse(readFileSync(packagePath, "utf8")) as { version: string; [key: string]: unknown };
const currentVersion = packageData.version;
const current = parseVersion(currentVersion);
if (!current) {
  throw new Error(`package.json 当前版本号格式无效：${currentVersion}`);
}

if (positionals.length === 0) {
  console.log(`当前版本：v${currentVersion}`);
  console.log(`当前阶段：${stageLabels[current.stage]}`);
  console.log("用法：bun run version <dev|alpha|beta|rc|stable|patch|minor|major|版本号> [阶段] [--tag]");
  process.exit(0);
}

const action = positionals[0]!;
const explicitStage = positionals[1] as stageName | undefined;
if (positionals.length > 2 || (explicitStage !== undefined && !(explicitStage in stageOrder))) {
  throw new Error("用法：bun run version <dev|alpha|beta|rc|stable|patch|minor|major|版本号> [dev|alpha|beta|rc|stable] [--tag]");
}

let nextVersion = "";
if (action in stageOrder) {
  if (explicitStage !== undefined) throw new Error("直接指定阶段时无需提供第二个阶段参数。");
  const targetStage = action as stageName;
  if (targetStage === "stable") {
    if (current.major === 0) {
      nextVersion = formatVersion(1, 0, 0, "stable");
    } else {
      nextVersion = current.stage === "stable"
        ? formatVersion(current.major, current.minor, current.patch + 1, "stable")
        : formatVersion(current.major, current.minor, current.patch, "stable");
    }
  } else if (current.sequence === 0) {
    // 当前无预发布后缀（如 0.1.0 或 1.0.0），任何新版本均须递增末位避免 semver 倒退。
    const nextSequence = targetStage === "dev" && current.major === 0 ? 0 : 1;
    nextVersion = formatVersion(current.major, current.minor, current.patch + 1, targetStage, nextSequence);
  } else if (current.stage === targetStage) {
    nextVersion = formatVersion(current.major, current.minor, current.patch, targetStage, current.sequence + 1);
  } else if (stageOrder[targetStage] > stageOrder[current.stage]) {
    nextVersion = formatVersion(current.major, current.minor, current.patch, targetStage, 1);
  } else {
    const nextSequence = targetStage === "dev" && current.major === 0 ? 0 : 1;
    nextVersion = formatVersion(current.major, current.minor, current.patch + 1, targetStage, nextSequence);
  }
} else if (action === "patch" || action === "minor" || action === "major") {
  const targetStage = explicitStage ?? "dev";
  const nextMajor = action === "major" ? current.major + 1 : current.major;
  if (nextMajor === 0 && explicitStage === "stable") {
    throw new Error("0.x.y 均为开发版，正式版请使用 1.0.0 及以上版本号（如 bun run version major stable）。");
  }
  const nextMinor = action === "major" ? 0 : action === "minor" ? current.minor + 1 : current.minor;
  const nextPatch = action === "patch" ? current.patch + 1 : 0;
  const nextSequence = targetStage === "dev" && nextMajor === 0 ? 0 : 1;
  nextVersion = formatVersion(nextMajor, nextMinor, nextPatch, targetStage, nextSequence);
} else {
  if (explicitStage !== undefined) throw new Error("显式指定版本号时不能同时提供阶段参数。");
  const normalized = action.replace(/^v/, "");
  if (!parseVersion(normalized)) {
    throw new Error("版本号格式必须为 X.Y.Z 或 X.Y.Z-(dev|alpha|beta|rc).N");
  }
  nextVersion = normalized;
}

const nextParsed = parseVersion(nextVersion)!;
const normalizeSemver = (value: string) => value.replace("-dev.", "-0.");
if (!values.force && nextVersion !== currentVersion && Bun.semver.order(normalizeSemver(nextVersion), normalizeSemver(currentVersion)) <= 0) {
  throw new Error(`新版本 ${nextVersion} 必须高于当前版本 ${currentVersion}（如需强制设置请加 --force）。`);
}

packageData.version = nextVersion;
writeAtomicSync(packagePath, JSON.stringify(packageData, null, 2) + "\n");
console.log(`版本已更新：v${currentVersion} → v${nextVersion}（${stageLabels[nextParsed.stage]}）`);

if (values.tag) {
  const tagName = `v${nextVersion}`;
  await $`git tag -a ${tagName} -m ${`Release ${tagName}`}`.cwd(resolve(import.meta.dirname, "../../../.."));
  console.log(`已创建 Git 标签：${tagName}`);
  console.log(`推送标签触发构建发布：git push --no-follow-tags origin refs/tags/${tagName}:refs/tags/${tagName}`);
}
